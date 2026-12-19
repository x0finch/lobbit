import AppKit
import SwiftUI

/// UI state for the island. All mutation happens on the main thread.
final class IslandModel: ObservableObject {
    @Published var state: FfiState?
    @Published var expanded = false
    @Published var selected: String?
    /// Trust confirmation in progress on this side: peer fingerprint and code (nil for LocalSend).
    @Published var confirming: (peer: String, code: String?)?
    /// A peer asked us to show the short code.
    @Published var incomingCode: (name: String, code: String)?
    @Published var notice: String?
    @Published var hoveredDevice: String?
    @Published var dragging = false
    @Published var addHost = ""

    /// Version of an update found in the background, shown on the island until handled.
    @Published var availableUpdate: String?
    var canCheckForUpdates = false
    /// Discovery status line, refreshed while the island is open.
    @Published var discovery: FfiDiscovery?

    func refreshDiscovery() {
        guard let app = app else { return }
        discovery = app.discoveryStatus()
    }
    var onCheckForUpdates: (() -> Void)?

    /// Keep the island open regardless of hover (end-to-end tests, snapshots).
    var forcedOpen = false

    var app: LobbitApp?
    let pasteboard: PasteboardBridge
    private var hotKey: HotKey?
    private var noticeTimer: Timer?

    init(pasteboard: PasteboardBridge) {
        self.pasteboard = pasteboard
    }

    /// Keep the island open while the user is in the middle of something.
    var pinned: Bool {
        forcedOpen || confirming != nil || incomingCode != nil || !addHost.isEmpty || dragging
    }

    var peers: [FfiPeer] { state?.peers ?? [] }
    var onlineCount: Int { peers.filter { $0.online && $0.trust != "blocked" }.count }
    var pendingCount: Int { state?.pending.count ?? 0 }

    func peer(_ fp: String) -> FfiPeer? { peers.first { $0.fingerprint == fp } }

    // MARK: Notices

    func show(_ message: String) {
        notice = message
        noticeTimer?.invalidate()
        noticeTimer = Timer.scheduledTimer(withTimeInterval: 5, repeats: false) { [weak self] _ in
            self?.notice = nil
        }
    }

    private func attempt(_ body: () throws -> Void) {
        do { try body() } catch { show(Self.describe(error)) }
    }

    static func describe(_ error: Error) -> String {
        if case let FfiError.Failed(message) = error { return message }
        return error.localizedDescription
    }

    // MARK: Sending

    func send(paths: [String], to fp: String) {
        guard !paths.isEmpty else { return }
        app?.sendPaths(to: fp, paths: paths)
    }

    /// ⌘V while hovering a device.
    func pasteTo(_ fp: String) {
        switch pasteboard.currentContents() {
        case .files(let paths):
            app?.sendPaths(to: fp, paths: paths)
            show("Sending \(paths.count) file(s) to \(peer(fp)?.name ?? "device").")
        case .text(let text):
            app?.sendText(to: fp, text: text)
            show("Sent the clipboard to \(peer(fp)?.name ?? "device").")
        case .nothing:
            show("The clipboard is empty or hidden by a password manager.")
        }
    }

    /// Device chip frames in the island window (SwiftUI global space, top-left origin).
    var chipFrames: [String: CGRect] = [:]
    /// The island panel's frame on screen; set by the controller.
    var panelFrame: (() -> NSRect)?
    private var hoverWatch: Timer?

    /// Whether the pointer is over this device's chip right now, judged from the real pointer
    /// position rather than hover events, which are not delivered when the island collapses
    /// under the pointer.
    func pointerIsOver(_ fp: String) -> Bool {
        guard expanded, let rect = chipFrames[fp], let panel = panelFrame?() else { return false }
        let onScreen = NSRect(
            x: panel.minX + rect.minX, y: panel.maxY - rect.maxY,
            width: rect.width, height: rect.height)
        return onScreen.contains(NSEvent.mouseLocation)
    }

    /// ⌘V is captured only while the pointer is over a device. Three guards keep it from
    /// leaking: this method is called on hover changes and on collapse, a 0.1 s watch releases
    /// the key as soon as the pointer leaves the chip, and the key itself re-checks the pointer.
    func hover(device fp: String?) {
        hoverWatch?.invalidate()
        hoverWatch = nil
        hoveredDevice = fp
        guard let fp = fp else {
            hotKey = nil
            return
        }
        hotKey = HotKey.commandV { [weak self] in
            guard let self = self else { return }
            if self.pointerIsOver(fp) {
                self.pasteTo(fp)
            } else {
                self.hover(device: nil)
            }
        }
        hoverWatch = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { [weak self] _ in
            guard let self = self else { return }
            if !self.pointerIsOver(fp) { self.hover(device: nil) }
        }
    }

    // MARK: Trust

    func beginTrust(_ fp: String) {
        attempt {
            let code = try app?.beginTrust(peer: fp)
            confirming = (fp, code ?? nil)
        }
    }

    func confirmTrust() {
        guard let fp = confirming?.peer else { return }
        attempt { try app?.confirmTrust(peer: fp) }
        confirming = nil
    }

    func untrust(_ fp: String) { attempt { try app?.untrust(peer: fp) } }
    func block(_ fp: String) { attempt { try app?.block(peer: fp) } }
    func unblock(_ fp: String) { attempt { try app?.unblock(peer: fp) } }

    func setAutoSync(_ fp: String, send: Bool, receive: Bool) {
        attempt { try app?.setAutoSync(peer: fp, send: send, receive: receive) }
    }

    // MARK: Pending and history

    func accept(_ id: UInt64) { attempt { try app?.accept(id: id) } }
    func discard(_ id: UInt64) { attempt { try app?.discard(id: id) } }

    func copyBack(_ text: String) {
        _ = pasteboard.write(text)
        show("Copied.")
    }

    func clearClipboardHistory() { attempt { try app?.clearClipboardHistory() } }

    func reveal(_ path: String) {
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
    }

    // MARK: Settings

    func setVisibleToAll(_ visible: Bool) { app?.setVisibleToAll(visible: visible) }

    func addDevice() {
        let parts = addHost.trimmingCharacters(in: .whitespaces).split(separator: ":")
        guard let host = parts.first.map(String.init), !host.isEmpty else { return }
        // No port given: Lobbit's 53318, then LocalSend's 53317.
        let port = parts.count > 1 ? UInt16(parts[1]) ?? 0 : 0
        app?.addAddress(host: host, port: port)
        addHost = ""
        show("Looking for \(host)…")
    }
}

/// Receives callbacks from Rust on background threads and forwards them to the model.
final class CoreDelegate: ShellDelegate, @unchecked Sendable {
    private weak var model: IslandModel?
    private let pasteboard: PasteboardBridge

    init(model: IslandModel, pasteboard: PasteboardBridge) {
        self.model = model
        self.pasteboard = pasteboard
    }

    func render(state: FfiState) {
        DispatchQueue.main.async { self.model?.state = state }
    }

    func showShortCode(peerName: String, code: String) {
        DispatchQueue.main.async {
            self.model?.incomingCode = (peerName, code)
            self.model?.expanded = true
        }
    }

    func notice(message: String) {
        DispatchQueue.main.async { self.model?.show(message) }
    }

    func writeText(text: String) -> Bool {
        pasteboard.write(text)
    }
}
