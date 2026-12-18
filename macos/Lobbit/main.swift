import AppKit

// Menu-bar-less accessory app: the island is the whole UI.
let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
