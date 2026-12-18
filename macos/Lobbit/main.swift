import AppKit

let arguments = CommandLine.arguments
let app = NSApplication.shared

if arguments.contains("--snapshot") {
    // Render screenshots for CI and exit; no window stays open, nothing touches the network.
    app.setActivationPolicy(.accessory)
    Snapshot.run()
    exit(0)
}

// Menu-bar-less accessory app: the island is the whole UI.
let delegate = AppDelegate(e2e: arguments.contains("--e2e"))
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
