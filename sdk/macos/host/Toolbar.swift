import AppKit
import WebKit

extension Browser: NSToolbarDelegate, NSToolbarItemValidation {
    private static let buttons: [(id: NSToolbarItem.Identifier, name: String, symbol: String, action: Selector)] = [
        (.init("back"), String(localized: "Back"), "chevron.left", #selector(back)),
        (.init("forward"), String(localized: "Forward"), "chevron.right", #selector(forward)),
        (.init("home"), String(localized: "Home"), "house", #selector(goHome)),
        (.init("reload"), String(localized: "Reload"), "arrow.clockwise", #selector(refresh)),
        (.init("open"), String(localized: "Open Home in Browser"), "safari", #selector(openInBrowser))
    ]

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        var items = Self.buttons.map(\.id)
        items.insert(.flexibleSpace, at: 2)
        return items
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        toolbarDefaultItemIdentifiers(toolbar)
    }

    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier,
                 willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        guard let button = Self.buttons.first(where: { $0.id == id }) else { return nil }
        let item = NSToolbarItem(itemIdentifier: id)
        item.label = button.name
        item.toolTip = button.name
        item.image = NSImage(systemSymbolName: button.symbol, accessibilityDescription: button.name)
        item.target = self
        item.action = button.action
        return item
    }

    func validateToolbarItem(_ item: NSToolbarItem) -> Bool {
        switch item.action {
        case #selector(back): return web.canGoBack
        case #selector(forward): return web.canGoForward
        default: return true
        }
    }
}
