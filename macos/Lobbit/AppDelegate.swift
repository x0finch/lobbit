import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate {
    private let pasteboard = PasteboardBridge()
    private lazy var model = IslandModel(pasteboard: pasteboard)
    private var island: IslandController?
    private var coreDelegate: CoreDelegate?

    func applicationDidFinishLaunching(_ notification: Notification) {
        coreDelegate = CoreDelegate(model: model, pasteboard: pasteboard)
        startCore()
        pasteboard.onLocalCopy = { [weak self] text in self?.model.app?.localCopy(text: text) }
        pasteboard.startWatching()
        island = IslandController(model: model)
        island?.onResetIdentity = { [weak self] in self?.resetIdentity() }
    }

    func applicationWillTerminate(_ notification: Notification) {
        model.app?.stop()
    }

    private func startCore() {
        do {
            let config = try makeConfig()
            model.app = try LobbitApp.start(config: config, delegate: coreDelegate!)
        } catch {
            model.show("Lobbit could not start: \(error)")
        }
    }

    /// For a cloned machine: new key, so peers see a new device that must be trusted again.
    private func resetIdentity() {
        model.app?.stop()
        model.app = nil
        Keychain.delete("identity")
        startCore()
        model.show("This Mac has a new identity. Other devices must trust it again.")
    }

    private func makeConfig() throws -> FfiConfig {
        let identity: String
        if let data = Keychain.read("identity"), let pem = String(data: data, encoding: .utf8) {
            identity = pem
        } else {
            identity = try generateIdentityPem()
            Keychain.write("identity", Data(identity.utf8))
        }
        let key: Data
        if let stored = Keychain.read("storage-key"), stored.count == 32 {
            key = stored
        } else {
            key = generateStorageKey()
            Keychain.write("storage-key", key)
        }

        let fm = FileManager.default
        let support = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Lobbit", isDirectory: true)
        let downloads = fm.urls(for: .downloadsDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Lobbit", isDirectory: true)
        let pending = fm.temporaryDirectory.appendingPathComponent("Lobbit-pending", isDirectory: true)

        return FfiConfig(
            alias: Host.current().localizedName ?? "Mac",
            deviceModel: Self.hardwareModel(),
            identityPem: identity,
            storageKey: key,
            dataDir: support.path,
            inboxDir: downloads.path,
            pendingDir: pending.path,
            port: 53317,
            multicast: true
        )
    }

    private static func hardwareModel() -> String {
        var size = 0
        sysctlbyname("hw.model", nil, &size, nil, 0)
        var buffer = [CChar](repeating: 0, count: size)
        sysctlbyname("hw.model", &buffer, &size, nil, 0)
        return String(cString: buffer)
    }
}
