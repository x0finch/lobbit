import AppKit
import XCTest

/// End-to-end: the real app, launched in e2e mode, talking over the network to the scripted
/// Rust peer (`lobbit-e2e-peer`), which CI starts before the tests.
final class LobbitUITests: XCTestCase {
    private let inbox = FileManager.default.homeDirectoryForCurrentUser
        .appendingPathComponent("Downloads/Lobbit-e2e", isDirectory: true)

    override func setUp() {
        continueAfterFailure = false
        try? FileManager.default.removeItem(at: inbox)
    }

    func testReceiveTrustAndClipboard() throws {
        let app = XCUIApplication()
        app.launchArguments = ["--e2e"]
        app.launch()

        // 1. A file from the untrusted peer waits in Pending; nothing is on disk yet.
        let pending = app.descendants(matching: .any)["pending-hello.txt"]
        XCTAssertTrue(pending.waitForExistence(timeout: 90), "hello.txt never reached Pending")
        attachScreenshot(app, "1-pending")
        let landed = inbox.appendingPathComponent("hello.txt")
        XCTAssertFalse(FileManager.default.fileExists(atPath: landed.path))

        // 2. Accept it: it lands in the inbox.
        app.descendants(matching: .any)["accept-hello.txt"].click()
        try waitFor(30, "hello.txt in Downloads/Lobbit-e2e") {
            FileManager.default.fileExists(atPath: landed.path)
        }
        XCTAssertEqual(try String(contentsOf: landed, encoding: .utf8), "hello from the e2e peer\n")

        // 3. Trust the peer with the short code.
        app.descendants(matching: .any)["device-E2E Peer"].click()
        app.buttons["trust-begin"].click()
        XCTAssertTrue(app.descendants(matching: .any)["trust-code"].waitForExistence(timeout: 20))
        attachScreenshot(app, "2-short-code")
        app.buttons["trust-confirm"].click()
        XCTAssertTrue(app.staticTexts["trust-state"].waitForExistence(timeout: 10))

        // 4. Texts from a trusted peer go straight to the pasteboard.
        NSPasteboard.general.clearContents()
        try waitFor(30, "peer text on the pasteboard") {
            NSPasteboard.general.string(forType: .string)?.hasPrefix("e2e-text-") == true
        }
        attachScreenshot(app, "3-trusted")
    }

    private func waitFor(_ seconds: TimeInterval, _ what: String, _ check: () -> Bool) throws {
        let deadline = Date().addingTimeInterval(seconds)
        while Date() < deadline {
            if check() { return }
            RunLoop.current.run(until: Date().addingTimeInterval(0.5))
        }
        XCTFail("timed out waiting for \(what)")
        throw XCTSkip("timed out")
    }

    private func attachScreenshot(_ app: XCUIApplication, _ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }
}
