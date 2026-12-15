// A small AppKit window for the macOS recording acceptance (scripts/e2e-record.sh,
// batch 27): a text field "display", a password field "password" and the buttons
// 7 + 5 = C. Build and run:
//
//   swiftc -O tests/apps/macos-sample.swift -o /tmp/guiro-sample-mac && /tmp/guiro-sample-mac
//
// The password field is an NSSecureTextField: AX gives it the subrole
// AXSecureTextField, which guiro reports as `protected`.
import Cocoa

final class Delegate: NSObject, NSApplicationDelegate {
    var window: NSWindow!
    let display = NSTextField(frame: NSRect(x: 20, y: 200, width: 380, height: 24))
    let password = NSSecureTextField(frame: NSRect(x: 20, y: 160, width: 380, height: 24))

    func applicationDidFinishLaunching(_ note: Notification) {
        window = NSWindow(
            contentRect: NSRect(x: 240, y: 360, width: 420, height: 260),
            styleMask: [.titled, .closable],
            backing: .buffered,
            defer: false)
        window.title = "guiro sample"
        let content = window.contentView!
        display.setAccessibilityLabel("display")
        password.setAccessibilityLabel("password")
        content.addSubview(display)
        content.addSubview(password)
        var x = 20
        for title in ["7", "+", "5", "=", "C"] {
            let button = NSButton(title: title, target: self, action: #selector(pressed(_:)))
            button.frame = NSRect(x: x, y: 100, width: 60, height: 32)
            x += 70
            content.addSubview(button)
        }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }

    @objc func pressed(_ button: NSButton) {
        display.stringValue += button.title == "C" ? "" : button.title
        if button.title == "C" { display.stringValue = "" }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ app: NSApplication) -> Bool { true }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let delegate = Delegate()
app.delegate = delegate
app.run()
