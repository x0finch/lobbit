import AppKit
import Sparkle

/// Software updates through Sparkle. Checks on launch and daily; asks before installing.
/// The island shows a notice when an update is found in the background.
final class Updater: NSObject, SPUStandardUserDriverDelegate {
    private var controller: SPUStandardUpdaterController?
    private weak var model: IslandModel?

    /// Off when the build has no update key (pull request and test builds) or in e2e mode.
    static var isConfigured: Bool {
        guard let key = Bundle.main.object(forInfoDictionaryKey: "SUPublicEDKey") as? String else {
            return false
        }
        return !key.isEmpty && key != "SPARKLE_PUBLIC_KEY"
    }

    init(model: IslandModel, enabled: Bool) {
        self.model = model
        super.init()
        guard enabled, Self.isConfigured else { return }
        controller = SPUStandardUpdaterController(
            startingUpdater: true, updaterDelegate: nil, userDriverDelegate: self)
        model.canCheckForUpdates = true
    }

    /// Show Sparkle's update window. Accessory apps must come to the front for it to be seen.
    func checkForUpdates() {
        NSApp.activate(ignoringOtherApps: true)
        controller?.checkForUpdates(nil)
    }

    // MARK: Gentle reminders for an app without a Dock icon

    var supportsGentleScheduledUpdateReminders: Bool { true }

    func standardUserDriverShouldHandleShowingScheduledUpdate(
        _ update: SUAppcastItem, andInImmediateFocus immediateFocus: Bool
    ) -> Bool {
        // Only interrupt when the user is already looking at us; otherwise show it on the island.
        immediateFocus
    }

    func standardUserDriverWillHandleShowingUpdate(
        _ handleShowingUpdate: Bool, forUpdate update: SUAppcastItem, state: SPUUserUpdateState
    ) {
        guard !handleShowingUpdate else { return }
        DispatchQueue.main.async {
            self.model?.availableUpdate = "\(update.displayVersionString) (\(update.versionString))"
        }
    }

    func standardUserDriverDidReceiveUserAttention(forUpdate update: SUAppcastItem) {
        DispatchQueue.main.async { self.model?.availableUpdate = nil }
    }

    func standardUserDriverWillFinishUpdateSession() {
        DispatchQueue.main.async { self.model?.availableUpdate = nil }
    }
}
