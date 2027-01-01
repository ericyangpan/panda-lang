import AppKit

@main
@MainActor
final class Application: NSObject, NSApplicationDelegate {
    private var browser: Browser?

    static func main() {
        let delegate = Application()
        let app = NSApplication.shared
        app.setActivationPolicy(.regular)
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        Task {
            do {
                let core = Panda()
                let setup = try await core.launch()
                let page = try Browser(setup: setup, core: core)
                browser = page
                installMenus(title: setup.title, browser: page)
                page.window.makeKeyAndOrderFront(nil)
                page.window.makeFirstResponder(page.web)
                NSApp.activate(ignoringOtherApps: true)
                page.goHome()
            } catch {
                let alert = NSAlert()
                alert.messageText = String(localized: "The app could not start.")
                alert.informativeText = String(localized: "Check that the complete app bundle is installed.")
                alert.runModal()
                NSApp.terminate(nil)
            }
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows visible: Bool) -> Bool {
        browser?.window.makeKeyAndOrderFront(nil)
        return true
    }

    private func installMenus(title: String, browser: Browser) {
        let bar = NSMenu()
        func group(_ name: String) -> NSMenu {
            let menu = NSMenu(title: name)
            let item = NSMenuItem()
            bar.addItem(item)
            item.submenu = menu
            return menu
        }
        let app = group(title)
        app.addItem(withTitle: String(localized: "About \(title)"),
                    action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: String(localized: "Hide \(title)"), action: #selector(NSApplication.hide(_:)),
                    keyEquivalent: "h")
        app.addItem(withTitle: String(localized: "Hide Others"), action: #selector(NSApplication.hideOtherApplications(_:)),
                    keyEquivalent: "h").keyEquivalentModifierMask = [.command, .option]
        app.addItem(withTitle: String(localized: "Show All"),
                    action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: String(localized: "Quit \(title)"), action: #selector(NSApplication.terminate(_:)),
                    keyEquivalent: "q")

        let edit = group(String(localized: "Edit"))
        edit.addItem(withTitle: String(localized: "Undo"), action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: String(localized: "Redo"), action: Selector(("redo:")), keyEquivalent: "Z")
        edit.addItem(.separator())
        edit.addItem(withTitle: String(localized: "Cut"), action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: String(localized: "Copy"), action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: String(localized: "Paste"), action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: String(localized: "Select All"), action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")

        let view = group(String(localized: "View"))
        func command(_ label: String, _ action: Selector, _ shortcut: String) {
            view.addItem(withTitle: label, action: action, keyEquivalent: shortcut).target = browser
        }
        command(String(localized: "Back"), #selector(Browser.back), "[")
        command(String(localized: "Forward"), #selector(Browser.forward), "]")
        command(String(localized: "Home"), #selector(Browser.goHome), "H")
        command(String(localized: "Reload"), #selector(Browser.refresh), "r")
        command(String(localized: "Open Home in Browser"), #selector(Browser.openInBrowser), "")
        view.addItem(.separator())
        command(String(localized: "Actual Size"), #selector(Browser.actualSize), "0")
        command(String(localized: "Zoom In"), #selector(Browser.zoomIn), "=")
        command(String(localized: "Zoom Out"), #selector(Browser.zoomOut), "-")

        let window = group(String(localized: "Window"))
        window.addItem(withTitle: String(localized: "Minimize"), action: #selector(NSWindow.performMiniaturize(_:)),
                       keyEquivalent: "m")
        window.addItem(withTitle: String(localized: "Zoom"), action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        window.addItem(withTitle: String(localized: "Close"), action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        NSApp.windowsMenu = window
        NSApp.mainMenu = bar
    }
}
