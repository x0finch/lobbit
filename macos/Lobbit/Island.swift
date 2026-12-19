import AppKit
import Combine
import SwiftUI

/// Borderless panel that floats over the menu bar at the top center of the screen.
final class IslandPanel: NSPanel {
    init() {
        super.init(
            contentRect: .zero,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false)
        isFloatingPanel = true
        level = .statusBar
        backgroundColor = .clear
        isOpaque = false
        hasShadow = false
        isMovable = false
        hidesOnDeactivate = false
        collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary, .ignoresCycle]
    }

    // Text fields (add device) need key status; the panel never activates the app.
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

struct NotchGeometry {
    let hasNotch: Bool
    let collapsed: CGSize

    static func of(_ screen: NSScreen) -> NotchGeometry {
        let top = screen.safeAreaInsets.top
        if top > 0,
           let left = screen.auxiliaryTopLeftArea,
           let right = screen.auxiliaryTopRightArea {
            let notchWidth = screen.frame.width - left.width - right.width
            // Leave room on both sides of the notch for the device count and the badge.
            return NotchGeometry(hasNotch: true, collapsed: CGSize(width: notchWidth + 120, height: top))
        }
        return NotchGeometry(hasNotch: false, collapsed: CGSize(width: 200, height: 26))
    }
}

final class IslandController {
    private let panel = IslandPanel()
    private let model: IslandModel
    private var bag = Set<AnyCancellable>()
    var onResetIdentity: (() -> Void)?

    static let expandedSize = CGSize(width: 460, height: 600)

    init(model: IslandModel) {
        self.model = model
        let root = IslandView(model: model, onResetIdentity: { [weak self] in self?.onResetIdentity?() })
        let panel = self.panel
        model.panelFrame = { panel.frame }
        panel.contentView = NSHostingView(rootView: root)
        model.$expanded
            .removeDuplicates()
            .receive(on: RunLoop.main)
            .sink { [weak self] expanded in
                if !expanded { self?.model.hover(device: nil) }
                self?.layout(expanded: expanded)
            }
            .store(in: &bag)
        NotificationCenter.default.publisher(for: NSApplication.didChangeScreenParametersNotification)
            .sink { [weak self] _ in self?.layout(expanded: self?.model.expanded ?? false) }
            .store(in: &bag)
        if model.forcedOpen { model.expanded = true }
        layout(expanded: model.expanded)
        panel.orderFrontRegardless()
    }

    private var screen: NSScreen {
        NSScreen.screens.first { $0.safeAreaInsets.top > 0 } ?? NSScreen.main ?? NSScreen.screens[0]
    }

    private func layout(expanded: Bool) {
        let screen = self.screen
        let geometry = NotchGeometry.of(screen)
        let size = expanded ? Self.expandedSize : geometry.collapsed
        let frame = NSRect(
            x: screen.frame.midX - size.width / 2,
            y: screen.frame.maxY - size.height,
            width: size.width,
            height: size.height)
        panel.setFrame(frame, display: true, animate: false)
        model.objectWillChange.send()
    }
}

/// Root view: collapsed pill or expanded island.
struct IslandView: View {
    @ObservedObject var model: IslandModel
    var onResetIdentity: () -> Void
    @State private var collapseTask: DispatchWorkItem?

    var body: some View {
        Group {
            if model.expanded {
                ExpandedView(model: model, onResetIdentity: onResetIdentity)
            } else {
                CollapsedView(model: model)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .onHover { inside in
            collapseTask?.cancel()
            if inside {
                model.expanded = true
            } else {
                // Small delay so moving across the edge does not flicker.
                let task = DispatchWorkItem {
                    if !model.pinned { model.expanded = false; model.selected = nil }
                }
                collapseTask = task
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.4, execute: task)
            }
        }
        .onDrop(of: [.fileURL], isTargeted: Binding(
            get: { model.dragging },
            set: { targeted in
                model.dragging = targeted
                if targeted { model.expanded = true }
            })
        ) { providers in
            // Dropped on the island but not on a device: fine when there is only one device.
            let online = model.peers.filter { $0.online && $0.trust != "blocked" }
            guard online.count == 1 else {
                model.show("Drop onto a device to choose where it goes.")
                return false
            }
            loadPaths(providers) { model.send(paths: $0, to: online[0].fingerprint) }
            return true
        }
    }
}

/// Resolve dropped item providers to file paths, on the main thread.
func loadPaths(_ providers: [NSItemProvider], completion: @escaping ([String]) -> Void) {
    var paths: [String] = []
    let lock = NSLock()
    let group = DispatchGroup()
    for provider in providers where provider.hasItemConformingToTypeIdentifier("public.file-url") {
        group.enter()
        _ = provider.loadObject(ofClass: URL.self) { url, _ in
            if let url = url {
                lock.lock()
                paths.append(url.path)
                lock.unlock()
            }
            group.leave()
        }
    }
    group.notify(queue: .main) { completion(paths) }
}
