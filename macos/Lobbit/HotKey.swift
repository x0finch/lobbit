import Carbon
import Foundation

/// A system-wide hot key registered only while needed. Used for "hover a device and press ⌘V":
/// the key combination is captured without making the island the key window, so the app the
/// user is working in keeps its focus.
final class HotKey {
    private var ref: EventHotKeyRef?
    private var handler: EventHandlerRef?
    private let action: () -> Void

    private static var registry: [UInt32: HotKey] = [:]
    private static var nextID: UInt32 = 1
    private static var installed = false
    private let id: UInt32

    init(keyCode: UInt32, modifiers: UInt32, action: @escaping () -> Void) {
        self.action = action
        self.id = HotKey.nextID
        HotKey.nextID += 1
        HotKey.installHandler()
        let hotKeyID = EventHotKeyID(signature: OSType(0x4C424954), id: id)  // 'LBIT'
        RegisterEventHotKey(keyCode, modifiers, hotKeyID, GetApplicationEventTarget(), 0, &ref)
        HotKey.registry[id] = self
    }

    deinit {
        if let ref = ref {
            UnregisterEventHotKey(ref)
        }
        HotKey.registry[id] = nil
    }

    private static func installHandler() {
        guard !installed else { return }
        installed = true
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        InstallEventHandler(GetApplicationEventTarget(), { _, event, _ in
            var hotKeyID = EventHotKeyID()
            GetEventParameter(
                event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                nil, MemoryLayout<EventHotKeyID>.size, nil, &hotKeyID)
            if let key = HotKey.registry[hotKeyID.id] {
                DispatchQueue.main.async { key.action() }
            }
            return noErr
        }, 1, &spec, nil, nil)
    }

    /// ⌘V.
    static func commandV(_ action: @escaping () -> Void) -> HotKey {
        HotKey(keyCode: UInt32(kVK_ANSI_V), modifiers: UInt32(cmdKey), action: action)
    }
}
