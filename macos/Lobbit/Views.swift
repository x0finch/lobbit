import AppKit
import SwiftUI

private let islandBlack = Color.black
private let ink = Color.white
private let muted = Color.white.opacity(0.6)
private let line = Color.white.opacity(0.15)

struct CollapsedView: View {
    @ObservedObject var model: IslandModel

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "dot.radiowaves.left.and.right")
            Text("\(model.onlineCount)")
            Spacer(minLength: 0)
            if model.availableUpdate != nil {
                Image(systemName: "arrow.down.circle.fill").foregroundColor(.green)
                    .accessibilityLabel("Update available")
            }
            if model.pendingCount > 0 {
                Text("\(model.pendingCount)")
                    .padding(.horizontal, 6)
                    .background(Capsule().fill(Color.orange))
            }
        }
        .font(.system(size: 11, weight: .semibold))
        .foregroundColor(ink)
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(UnevenRoundedRectangle(bottomLeadingRadius: 12, bottomTrailingRadius: 12).fill(islandBlack))
        .accessibilityLabel("\(model.onlineCount) devices online, \(model.pendingCount) pending")
    }
}

struct ExpandedView: View {
    @ObservedObject var model: IslandModel
    var onResetIdentity: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let notice = model.notice {
                Text(notice).font(.caption).foregroundColor(.yellow).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("notice")
            }
            if let version = model.availableUpdate {
                HStack {
                    Text("Lobbit \(version) is available.").font(.caption)
                    Spacer()
                    Button("Install…") { model.onCheckForUpdates?() }
                        .accessibilityIdentifier("install-update")
                }
                .padding(8)
                .background(RoundedRectangle(cornerRadius: 8).fill(Color.green.opacity(0.25)))
            }
            if model.state?.selfConflict == true {
                Text("Another machine uses this Mac's key, probably a cloned VM. Reset the identity on one of them.")
                    .font(.caption).foregroundColor(.orange)
            }
            if let incoming = model.incomingCode {
                IncomingCodeView(model: model, name: incoming.name, code: incoming.code)
            }
            DevicesSection(model: model)
            if let fp = model.selected, let peer = model.peer(fp) {
                DeviceDetail(model: model, peer: peer)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 12) {
                    PendingSection(model: model)
                    QueuedSection(model: model)
                    FilesSection(model: model)
                    ClipsSection(model: model)
                }
            }
            Footer(model: model, onResetIdentity: onResetIdentity)
        }
        .padding(14)
        .foregroundColor(ink)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(UnevenRoundedRectangle(bottomLeadingRadius: 22, bottomTrailingRadius: 22).fill(islandBlack))
    }
}

struct SectionTitle: View {
    let title: String
    var trailing: String? = nil
    var body: some View {
        HStack {
            Text(title).font(.system(size: 11, weight: .semibold)).foregroundColor(muted)
            Spacer()
            if let trailing = trailing {
                Text(trailing).font(.system(size: 11)).foregroundColor(muted)
            }
        }
    }
}

// MARK: Devices

struct DevicesSection: View {
    @ObservedObject var model: IslandModel

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            SectionTitle(title: "Devices", trailing: "Drop files on a device · hover and press ⌘V")
            if model.peers.isEmpty {
                Text("Looking for devices on this network…").font(.caption).foregroundColor(muted)
            }
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(model.peers, id: \.fingerprint) { peer in
                        DeviceChip(model: model, peer: peer)
                    }
                }
            }
        }
    }
}

struct DeviceChip: View {
    @ObservedObject var model: IslandModel
    let peer: FfiPeer
    @State private var targeted = false

    private var dot: Color {
        switch peer.trust {
        case "trusted": return .green
        case "blocked": return .red
        default: return .yellow
        }
    }

    var body: some View {
        VStack(spacing: 4) {
            ZStack(alignment: .bottomTrailing) {
                Image(systemName: peer.isNative ? "laptopcomputer" : "iphone")
                    .font(.system(size: 20))
                    .frame(width: 44, height: 44)
                    .background(Circle().fill(Color.white.opacity(targeted || model.hoveredDevice == peer.fingerprint ? 0.3 : 0.12)))
                    .opacity(peer.online ? 1 : 0.4)
                Circle().fill(dot).frame(width: 10, height: 10)
            }
            Text(peer.name).font(.system(size: 10)).lineLimit(1).frame(width: 72)
            Text([peer.isNative ? nil : "LocalSend", peer.connection == "Added by address" ? "Remote" : nil]
                    .compactMap { $0 }.joined(separator: " · "))
                .font(.system(size: 8)).foregroundColor(muted)
            if peer.conflict {
                Text("Key in use twice").font(.system(size: 8)).foregroundColor(.orange)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture {
            model.selected = model.selected == peer.fingerprint ? nil : peer.fingerprint
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("device-\(peer.name)")
        .accessibilityAction { model.selected = model.selected == peer.fingerprint ? nil : peer.fingerprint }
        .background(GeometryReader { geometry in
            Color.clear
                .onAppear { model.chipFrames[peer.fingerprint] = geometry.frame(in: .global) }
                .onChange(of: geometry.frame(in: .global)) { _, frame in
                    model.chipFrames[peer.fingerprint] = frame
                }
        })
        .onHover { inside in
            if inside {
                model.hover(device: peer.fingerprint)
            } else if model.hoveredDevice == peer.fingerprint {
                model.hover(device: nil)
            }
        }
        .onDrop(of: [.fileURL], isTargeted: $targeted) { providers in
            loadPaths(providers) { model.send(paths: $0, to: peer.fingerprint) }
            return true
        }
        .help(peer.online ? "Drop files here, or hover and press ⌘V" : "Offline: items are queued")
    }
}

struct DeviceDetail: View {
    @ObservedObject var model: IslandModel
    let peer: FfiPeer

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(peer.name).font(.headline)
                Text(peer.isNative ? "Lobbit" : "LocalSend").font(.caption).foregroundColor(muted)
                Text(peer.online ? "Online" : "Offline").font(.caption).foregroundColor(muted)
                if !peer.connection.isEmpty {
                    Text(peer.connection).font(.caption).foregroundColor(muted)
                }
                Spacer()
                Text(peer.trust.capitalized).font(.caption).foregroundColor(muted)
                    .accessibilityIdentifier("trust-state")
            }
            HStack {
                Button("Send clipboard") { model.pasteTo(peer.fingerprint) }
                switch peer.trust {
                case "trusted":
                    Button("Untrust") { model.untrust(peer.fingerprint) }
                    Button("Block") { model.block(peer.fingerprint) }
                case "blocked":
                    Button("Unblock") { model.unblock(peer.fingerprint) }
                default:
                    Button("Trust…") { model.beginTrust(peer.fingerprint) }
                        .accessibilityIdentifier("trust-begin")
                    Button("Block") { model.block(peer.fingerprint) }
                }
            }
            if let confirming = model.confirming, confirming.peer == peer.fingerprint {
                TrustConfirm(model: model, peer: peer, code: confirming.code)
            }
            Toggle("Auto-send my clipboard to it", isOn: Binding(
                get: { peer.autoSend },
                set: { model.setAutoSync(peer.fingerprint, send: $0, receive: peer.autoReceive) }))
                .disabled(!peer.canAutoSync)
            Toggle("Auto-receive its clipboard", isOn: Binding(
                get: { peer.autoReceive },
                set: { model.setAutoSync(peer.fingerprint, send: peer.autoSend, receive: $0) }))
                .disabled(!peer.canAutoSync)
            if !peer.canAutoSync {
                Text(peer.isNative ? "Auto-sync is available for trusted devices." : "LocalSend devices do not support auto-sync.")
                    .font(.caption).foregroundColor(muted)
            }
            Text("Manually sent text from a trusted device always goes to the clipboard; these switches only control automatic sync.")
                .font(.caption2).foregroundColor(muted)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 10).stroke(line))
        .toggleStyle(.switch)
        .controlSize(.small)
    }
}

struct TrustConfirm: View {
    @ObservedObject var model: IslandModel
    let peer: FfiPeer
    let code: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let code = code {
                Text("\(peer.name) now shows a code. Trust it only if it matches:")
                    .font(.caption)
                Text(code).font(.system(size: 28, weight: .bold, design: .monospaced))
                    .accessibilityIdentifier("trust-code")
            } else {
                Text("LocalSend devices cannot show a code. Lobbit will remember this device's certificate fingerprint:")
                    .font(.caption)
                Text(String(peer.fingerprint.prefix(16)).uppercased())
                    .font(.system(size: 12, design: .monospaced))
            }
            HStack {
                Button("Trust") { model.confirmTrust() }
                    .accessibilityIdentifier("trust-confirm")
                Button("Cancel") { model.confirming = nil }
            }
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 8).fill(Color.white.opacity(0.08)))
    }
}

struct IncomingCodeView: View {
    @ObservedObject var model: IslandModel
    let name: String
    let code: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("\(name) wants to trust this Mac. Check that it shows:").font(.caption)
            HStack {
                Text(code).font(.system(size: 28, weight: .bold, design: .monospaced))
                Spacer()
                Button("Done") { model.incomingCode = nil }
            }
        }
        .padding(8)
        .background(RoundedRectangle(cornerRadius: 8).fill(Color.blue.opacity(0.25)))
    }
}

// MARK: Pending, queue, files, clips

struct PendingSection: View {
    @ObservedObject var model: IslandModel

    var body: some View {
        if let pending = model.state?.pending, !pending.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                SectionTitle(title: "Pending (\(pending.count))", trailing: "Nothing is saved until you accept")
                ForEach(pending, id: \.id) { item in
                    HStack {
                        VStack(alignment: .leading) {
                            Text(item.label).lineLimit(1)
                                .accessibilityIdentifier("pending-\(item.label)")
                            Text("\(item.senderName) · \(item.isFile ? "file" : "text")")
                                .font(.caption).foregroundColor(muted)
                        }
                        Spacer()
                        Button("Accept") { model.accept(item.id) }
                            .accessibilityIdentifier("accept-\(item.label)")
                        Button("Discard") { model.discard(item.id) }
                        Button("Block") { model.block(item.sender) }
                    }
                    .font(.system(size: 12))
                }
            }
        }
    }
}

struct QueuedSection: View {
    @ObservedObject var model: IslandModel

    var body: some View {
        if let queued = model.state?.queued, !queued.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                SectionTitle(title: "Waiting for devices (\(queued.count))")
                ForEach(Array(queued.enumerated()), id: \.offset) { _, item in
                    Text("\(item.label) → \(item.peerName)").font(.caption).lineLimit(1)
                }
            }
        }
    }
}

struct FilesSection: View {
    @ObservedObject var model: IslandModel
    /// Open by default: dragging a file out of here is how received files are used.
    @State private var open = true

    var body: some View {
        let files = model.state?.files ?? []
        DisclosureGroup(isExpanded: $open) {
            ForEach(Array(files.enumerated()), id: \.offset) { _, file in
                HStack {
                    Image(systemName: file.incoming ? "arrow.down" : "arrow.up")
                    Image(systemName: "line.3.horizontal").foregroundColor(muted)
                    Text(file.text).lineLimit(1)
                        .accessibilityIdentifier("file-\(file.text)")
                    Spacer()
                    Text(file.peerName).font(.caption).foregroundColor(muted)
                    if file.incoming {
                        Button("Show in Finder") { model.reveal(file.path) }
                    }
                }
                .font(.system(size: 12))
                .onDrag {
                    NSItemProvider(contentsOf: URL(fileURLWithPath: file.path)) ?? NSItemProvider()
                }
            }
        } label: {
            SectionTitle(title: "Files (\(files.count))", trailing: "Drag a file out to use it")
        }
    }
}

struct ClipsSection: View {
    @ObservedObject var model: IslandModel
    @State private var open = false

    var body: some View {
        let clips = model.state?.clips ?? []
        DisclosureGroup(isExpanded: $open) {
            ForEach(Array(clips.enumerated()), id: \.offset) { _, clip in
                Button {
                    model.copyBack(clip.text)
                } label: {
                    HStack {
                        Image(systemName: clip.incoming ? "arrow.down" : "arrow.up")
                        Text(clip.text).lineLimit(1)
                        Spacer()
                        Text(clip.peerName).font(.caption).foregroundColor(muted)
                    }
                }
                .buttonStyle(.plain)
                .font(.system(size: 12))
            }
            if !clips.isEmpty {
                Button("Clear clipboard history") { model.clearClipboardHistory() }
                    .font(.caption)
            }
        } label: {
            SectionTitle(title: "Clipboard history (\(clips.count))", trailing: "Click to copy")
        }
    }
}

// MARK: Footer

struct Footer: View {
    @ObservedObject var model: IslandModel
    var onResetIdentity: () -> Void
    @State private var confirmReset = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Divider().background(line)
            HStack {
                Picker("Visible to", selection: Binding(
                    get: { model.state?.visibleToAll ?? true },
                    set: { model.setVisibleToAll($0) })
                ) {
                    Text("Everyone").tag(true)
                    Text("Added devices only").tag(false)
                }
                .pickerStyle(.menu)
                .frame(width: 230)
                Spacer()
                if confirmReset {
                    Button("Confirm reset") { confirmReset = false; onResetIdentity() }
                    Button("Cancel") { confirmReset = false }
                } else {
                    Button("Reset identity…") { confirmReset = true }
                    if model.canCheckForUpdates {
                        Button("Check for Updates…") { model.onCheckForUpdates?() }
                    }
                    Button("Quit Lobbit") { NSApp.terminate(nil) }
                        .accessibilityIdentifier("quit")
                }
            }
            HStack {
                TextField("Add device by address, e.g. 100.64.0.2", text: $model.addHost)
                    .textFieldStyle(.roundedBorder)
                    .onSubmit { model.addDevice() }
                Button("Add") { model.addDevice() }
            }
            if let state = model.state {
                Text("\(state.meName) · \(String(state.meFingerprint.prefix(8)).uppercased())")
                    .font(.caption2).foregroundColor(muted)
            }
            DiscoveryLine(model: model)
        }
        .controlSize(.small)
        .font(.system(size: 12))
    }
}

/// One or two lines on what discovery is doing, so "why can't I see it?" has an answer.
struct DiscoveryLine: View {
    @ObservedObject var model: IslandModel
    private let timer = Timer.publish(every: 3, on: .main, in: .common).autoconnect()

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let d = model.discovery {
                let port = d.port == d.preferredPort
                    ? "Port \(d.port)"
                    : "Port \(d.preferredPort) is in use, using \(d.port)"
                let lan = d.multicast ? (d.interfaces.isEmpty ? "no network" : d.interfaces.joined(separator: ", ")) : "LAN discovery off"
                Text("\(port) · \(lan)\(d.visibleToAll ? "" : " · hidden")")
                Text(d.heard.isEmpty ? "Heard no devices yet" : "Heard: " + d.heard.joined(separator: ", "))
                    .lineLimit(2)
            }
        }
        .font(.caption2)
        .foregroundColor(Color.white.opacity(0.5))
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityIdentifier("discovery-status")
        .onAppear { model.refreshDiscovery() }
        .onReceive(timer) { _ in model.refreshDiscovery() }
    }
}
