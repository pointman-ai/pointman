import Foundation

// The iPhone's tabs (MB-972; James: the prototype's four, Home, Threads, Inbox and You, for him too): a setting of the
// phone's own, `app.phone.tabs`, so the Mac's and the iPad's sidebar stay as each person arranged them
// (`app.sidebar.items`, SidebarLayout). Its names are the sidebar's, and `threads` and `you`.

struct PhoneTabs: Equatable {
    static let key = "app.phone.tabs"
    static let standard = ["board", "threads", "inbox", "you"]

    /// the setting's names, in settings/app.toml's order
    static let names = SidebarLayout.Item.allCases.map(\.rawValue) + ["threads", "you"]

    /// as set, in your order; a name that isn't one, or comes twice, is left out
    let items: [String]

    init(_ config: AppConfig?) {
        guard case .array(let list)? = config?.values[Self.key] else {
            items = Self.standard
            return
        }
        var seen = Set<String>()
        items = list.compactMap(\.string).filter { Self.names.contains($0) && seen.insert($0).inserted }
    }

    var list: [JSONValue] { items.map(JSONValue.string) }
}

#if os(iOS)
extension PhoneTabs {
    /// The tabs: what's set, less what the phone hasn't (Telemetry); with nothing left, Home alone.
    var tabs: [Tab] {
        let tabs = items.compactMap(Self.tab)
        return tabs.isEmpty ? [.board] : tabs
    }

    static func tab(_ name: String) -> Tab? {
        switch name {
        case "threads": .threads
        case "you": .you
        default: SidebarLayout.Item(rawValue: name).flatMap(Tab.init)
        }
    }

    /// Home's rows over your groups: Today, Needs you and Threads, less those that are tabs.
    static func homeRows(_ tabs: [Tab]) -> [Tab] { [.today, .needsYou, .threads].filter { !tabs.contains($0) } }

    /// The tab whose page a list that isn't a tab is: Home's for its rows, You's for the rest; nil where neither has it.
    static func host(of list: Tab, in tabs: [Tab]) -> Tab? {
        if tabs.contains(list) { return nil }
        if tabs.contains(.board), homeRows(tabs).contains(list) { return .board }
        return tabs.contains(.you) && places(tabs).contains(list) ? .you : nil
    }

    /// You's places: every list that isn't a tab or one of Home's rows.
    static func places(_ tabs: [Tab]) -> [Tab] {
        let home = tabs.contains(.board) ? homeRows(tabs) : []
        return [.board, .today, .needsYou, .threads, .inbox, .projects, .mac, .workflows, .extensions, .pinned]
            .filter { !tabs.contains($0) && !home.contains($0) }
    }
}
#endif
