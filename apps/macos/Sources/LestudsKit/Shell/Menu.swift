// The main menu. Settings and Search send the same key Rust would have seen; the Edit
// menu gives native fields Cut/Copy/Paste/Select All.
import AppKit

@MainActor
enum MainMenu {
    static func build(target: AppDelegate, appName: String) -> NSMenu {
        let main = NSMenu()

        let app = submenu(main, appName)
        app.addItem(item("About \(appName)", #selector(NSApplication.orderFrontStandardAboutPanel(_:)), "", target: NSApp))
        app.addItem(.separator())
        app.addItem(item("Settings…", #selector(AppDelegate.openSettings), ",", target: target))
        app.addItem(item("Search", #selector(AppDelegate.openSearch), "k", target: target))
        app.addItem(.separator())
        app.addItem(item("Hide \(appName)", #selector(NSApplication.hide(_:)), "h", target: NSApp))
        let others = item("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", target: NSApp)
        others.keyEquivalentModifierMask = [.command, .option]
        app.addItem(others)
        app.addItem(item("Show All", #selector(NSApplication.unhideAllApplications(_:)), "", target: NSApp))
        app.addItem(.separator())
        app.addItem(item("Quit \(appName)", #selector(NSApplication.terminate(_:)), "q", target: NSApp))

        let edit = submenu(main, "Edit")
        edit.addItem(item("Cut", #selector(NSText.cut(_:)), "x"))
        edit.addItem(item("Copy", #selector(NSText.copy(_:)), "c"))
        edit.addItem(item("Paste", #selector(NSText.paste(_:)), "v"))
        edit.addItem(item("Select All", #selector(NSText.selectAll(_:)), "a"))

        // ⌘1–⌘4 jump between the main screens from anywhere, even from inside a text field:
        // the key monitor leaves ⌘-digits native, so the menu answers them.
        let go = submenu(main, "Go")
        go.addItem(item("Bench", #selector(AppDelegate.goToBench), "1", target: target))
        go.addItem(item("Inbox", #selector(AppDelegate.goToInbox), "2", target: target))
        go.addItem(item("Library", #selector(AppDelegate.goToLibrary), "3", target: target))
        go.addItem(item("Review", #selector(AppDelegate.goToReview), "4", target: target))

        let window = submenu(main, "Window")
        window.addItem(item("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m"))
        window.addItem(item("Zoom", #selector(NSWindow.performZoom(_:)), ""))
        window.addItem(item("Close", #selector(NSWindow.performClose(_:)), "w"))
        NSApp.windowsMenu = window

        let help = submenu(main, "Help")
        let shortcuts = item("Keyboard Shortcuts", #selector(AppDelegate.openShortcuts), "/", target: target)
        shortcuts.keyEquivalentModifierMask = [.command]
        help.addItem(shortcuts)
        help.addItem(item("How the Bench Works", #selector(AppDelegate.openBenchGuide), "", target: target))
        NSApp.helpMenu = help
        return main
    }

    private static func submenu(_ main: NSMenu, _ title: String) -> NSMenu {
        let entry = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        let menu = NSMenu(title: title)
        entry.submenu = menu
        main.addItem(entry)
        return menu
    }

    private static func item(_ title: String, _ action: Selector, _ key: String, target: AnyObject? = nil) -> NSMenuItem {
        let entry = NSMenuItem(title: title, action: action, keyEquivalent: key)
        entry.target = target
        return entry
    }
}
