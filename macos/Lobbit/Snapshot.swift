import AppKit
import SwiftUI

/// `Lobbit --snapshot` renders each island state with sample data to PNG files and exits.
/// Used by CI to publish screenshots; nothing here talks to the network.
enum Snapshot {
    static func fp(_ c: Character) -> String { String(repeating: String(c), count: 64) }

    static func peer(
        _ name: String, _ c: Character, native: Bool = true, trust: String = "untrusted",
        online: Bool = true, connection: String = "LAN", send: Bool = false, receive: Bool = false
    ) -> FfiPeer {
        FfiPeer(
            fingerprint: fp(c), name: name, isNative: native, trust: trust, online: online,
            connection: connection, autoSend: send, autoReceive: receive,
            canAutoSync: native && trust == "trusted", conflict: false)
    }

    static func sampleState() -> FfiState {
        let now = Int64(Date().timeIntervalSince1970)
        return FfiState(
            meName: "MacBook Pro", meFingerprint: fp("a"), visibleToAll: true, selfConflict: false,
            peers: [
                peer("macOS VM", "b"),
                peer("Mac mini", "c", trust: "trusted", connection: "Added by address", send: true, receive: true),
                peer("iPhone", "d", native: false, trust: "trusted"),
                peer("Unknown Mac", "e", online: false),
            ],
            pending: [
                FfiPending(id: 1, senderName: "macOS VM", sender: fp("b"), isFile: true, label: "screenshot.png", size: 482_113),
                FfiPending(id: 2, senderName: "macOS VM", sender: fp("b"), isFile: false, label: "ssh deploy@10.0.0.4", size: 18),
            ],
            files: [
                FfiHistory(incoming: true, peerName: "Mac mini", isFile: true, text: "contract-draft.pdf", path: "/tmp/contract-draft.pdf", atUnix: now - 60),
                FfiHistory(incoming: false, peerName: "iPhone", isFile: true, text: "installer.dmg", path: "/tmp/installer.dmg", atUnix: now - 300),
            ],
            clips: [
                FfiHistory(incoming: true, peerName: "Mac mini", isFile: false, text: "build 2418", path: "", atUnix: now - 30),
                FfiHistory(incoming: false, peerName: "Mac mini", isFile: false, text: "git checkout -b phase1/net", path: "", atUnix: now - 90),
            ],
            queued: [FfiQueued(peerName: "Unknown Mac", label: "notes.txt")])
    }

    struct Scene {
        let name: String
        let size: CGSize
        let configure: (IslandModel) -> Void
        let expanded: Bool
    }

    static let scenes: [Scene] = [
        Scene(name: "01-collapsed", size: CGSize(width: 300, height: 32), configure: { _ in }, expanded: false),
        Scene(name: "02-expanded", size: IslandController.expandedSize, configure: { _ in }, expanded: true),
        Scene(name: "03-device-detail", size: IslandController.expandedSize, configure: { m in
            m.selected = fp("c")
        }, expanded: true),
        Scene(name: "04-trust-short-code", size: IslandController.expandedSize, configure: { m in
            m.selected = fp("b")
            m.confirming = (fp("b"), "4821")
        }, expanded: true),
        Scene(name: "05-trust-localsend", size: IslandController.expandedSize, configure: { m in
            m.state?.peers[2].trust = "untrusted"
            m.selected = fp("d")
            m.confirming = (fp("d"), nil)
        }, expanded: true),
        Scene(name: "06-incoming-short-code", size: IslandController.expandedSize, configure: { m in
            m.incomingCode = ("macOS VM", "4821")
        }, expanded: true),
        Scene(name: "08-update-available", size: IslandController.expandedSize, configure: { m in
            m.availableUpdate = "0.1.0 (6)"
            m.canCheckForUpdates = true
        }, expanded: true),
        Scene(name: "07-notice-and-conflict", size: IslandController.expandedSize, configure: { m in
            m.notice = "Could not send \"notes.txt\"."
            m.state?.selfConflict = true
        }, expanded: true),
    ]

    /// Render every scene into a fresh folder in the app's temporary directory and print its path
    /// as the last line of output.
    static func run() {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("lobbit-snapshots", isDirectory: true)
        try? FileManager.default.removeItem(at: dir)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        for scene in scenes {
            let model = IslandModel(pasteboard: PasteboardBridge())
            model.state = sampleState()
            model.discovery = FfiDiscovery(
                port: 53318, preferredPort: 53318, multicast: true, visibleToAll: true,
                interfaces: ["en0 192.168.1.20", "bridge100 192.168.64.1"],
                heard: ["macOS VM (192.168.64.3) 4s ago", "iPhone (192.168.1.31) 12s ago"])
            model.expanded = scene.expanded
            model.forcedOpen = true
            scene.configure(model)
            let root = IslandView(model: model, onResetIdentity: {})
                .frame(width: scene.size.width, height: scene.size.height)
                .background(Color(white: 0.85))
            if let png = render(root, size: scene.size) {
                try? png.write(to: dir.appendingPathComponent("\(scene.name).png"))
            }
        }
        print(dir.path)
    }

    /// Render through a real (off-screen) window so AppKit-backed controls draw too.
    static func render<V: View>(_ view: V, size: CGSize) -> Data? {
        let hosting = NSHostingView(rootView: view)
        hosting.frame = NSRect(origin: .zero, size: size)
        let window = NSWindow(
            contentRect: NSRect(x: -20000, y: -20000, width: size.width, height: size.height),
            styleMask: [.borderless], backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: .darkAqua)
        window.contentView = hosting
        window.orderFrontRegardless()
        hosting.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        guard let rep = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds) else { return nil }
        hosting.cacheDisplay(in: hosting.bounds, to: rep)
        window.orderOut(nil)
        return rep.representation(using: .png, properties: [:])
    }
}
