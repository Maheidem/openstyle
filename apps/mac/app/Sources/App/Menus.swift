import AppKit

/// The menu of macOS. Without it, ⌘C and ⌘V do not work in a text field.
@MainActor enum Menus {
    static func make(_ target: AppDelegate) -> NSMenu {
        func item(_ title: String, _ action: Selector?, _ key: String, _ more: NSEvent.ModifierFlags = [], tag: Int = 0, _ target: AnyObject? = nil) -> NSMenuItem {
            let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
            item.keyEquivalentModifierMask = key.isEmpty ? [] : more.union(.command)
            (item.tag, item.target) = (tag, target)
            return item
        }
        func menu(_ title: String, _ items: [NSMenuItem]) -> NSMenuItem {
            let (holder, menu) = (NSMenuItem(), NSMenu(title: title))
            menu.items = items
            holder.submenu = menu
            return holder
        }
        let main = NSMenu()
        main.items = [
            menu("Openstyle", [
                item("Hide Openstyle", #selector(NSApplication.hide), "h"),
                item("Quit Openstyle", #selector(NSApplication.terminate), "q"),
            ]),
            menu("Edit", [
                item("Undo", Selector(("undo:")), "z"), item("Redo", Selector(("redo:")), "z", .shift), .separator(),
                item("Cut", #selector(NSText.cut), "x"), item("Copy", #selector(NSText.copy(_:)), "c"),
                item("Paste", #selector(NSText.paste), "v"), item("Select All", #selector(NSText.selectAll), "a"),
            ]),
            menu("Go", Page.allCases.filter { $0 != .help }.map { item($0.title, #selector(AppDelegate.go), $0.key ?? "", tag: $0.rawValue, target) }),
            menu("Window", [item("Close", #selector(NSWindow.performClose), "w"), item("Minimize", #selector(NSWindow.performMiniaturize), "m")]),
            menu("Help", [item("Openstyle Help", #selector(AppDelegate.go), "", tag: Page.help.rawValue, target)]),
        ]
        return main
    }
}
