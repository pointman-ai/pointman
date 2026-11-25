import Foundation

// Your sidebar as you arrange it (James, channel 649 [11146]; docs/dev/config.md): its items, in your order (James,
// thread 9921 [12920], [12928]: Today, Needs you, Extensions and Board by default), and Projects and Board folding.
// It's yours alone and the same on every device of yours: two settings, `app.sidebar.items` and `app.sidebar.folded`
// (app.toml's `[sidebar]`). Your groups of channels are core's rows (AppModel.groups, GroupService), not settings.
// The iPhone's tabs are the items too.

struct SidebarLayout: Equatable {
    static let itemsKey = "app.sidebar.items"
    static let foldedKey = "app.sidebar.folded"

    /// What the sidebar can show, in settings/app.toml's order: `board` is your channels, their groups and your
    /// direct messages (what was Channels); `usage` is Telemetry. An app without one leaves it out.
    enum Item: String, CaseIterable {
        case today
        case needsYou = "needs_you"
        case inbox, extensions, board, projects, usage, machines
        /// a trigger, then saved steps (docs/dev/workflows.md, FLOW-4)
        case workflows
        /// your pinned posts and threads (MB-624, Support/PostPins.swift)
        case pinned
    }

    /// Pinned and Workflows before Board (MB-624: James asked for a Pinned panel, so it's there without a trip to
    /// Settings; FLOW-6: "a default sidebar item … before board", 21252 [21273])
    static let defaultItems: [Item] = [.today, .needsYou, .extensions, .pinned, .workflows, .board]

    /// The sections that fold.
    enum Section: String, CaseIterable {
        case projects, board
    }

    /// the sidebar's items, in your order, as set (`shown` is what the sidebar draws)
    var items: [Item] = SidebarLayout.defaultItems
    var folded: Set<Section> = []

    init(items: [Item] = SidebarLayout.defaultItems, folded: Set<Section> = []) {
        self.items = items
        self.folded = folded
    }

    /// As your settings have it. What can't be read is left out, as for any setting: a section that isn't one.
    init(_ config: AppConfig?) {
        let values = config?.values ?? [:]
        if case .array(let list)? = values[Self.itemsKey] {
            var seen = Set<Item>()
            let listed = list.compactMap { $0.string.flatMap(Item.init(rawValue:)) }.filter { seen.insert($0).inserted }
            items = listed
        }
        if case .array(let list)? = values[Self.foldedKey] {
            folded = Set(list.compactMap { $0.string.flatMap(Section.init(rawValue:)) })
        }
    }

    /// `app.sidebar.items` as it reads: the items in your order
    var itemsList: [JSONValue] { items.map { .string($0.rawValue) } }

    /// What the sidebar draws, and the iPhone's tabs: the items, or with none set, Today alone, so there's somewhere to be.
    var shown: [Item] { items.isEmpty ? [.today] : items }

    /// Whether the sidebar shows `item`.
    func shows(_ item: Item) -> Bool { shown.contains(item) }

    /// `app.sidebar.folded` as it reads: the sections folded, in settings/app.toml's order
    var foldedList: [JSONValue] { Section.allCases.filter(folded.contains).map { .string($0.rawValue) } }

    /// The settings an arrangement changes, to send as they are now (`.null`: back to the default, nothing folded).
    var values: [String: JSONValue] { [Self.foldedKey: foldedList.isEmpty ? .null : .array(foldedList)] }

    // MARK: changes

    func isFolded(_ s: Section) -> Bool { folded.contains(s) }

    mutating func toggle(_ s: Section) {
        if folded.contains(s) { folded.remove(s) } else { folded.insert(s) }
    }

}

extension AppConfig {
    /// Your sidebar's folds (James, channel 649 [11146]).
    var sidebar: SidebarLayout { SidebarLayout(self) }
}

extension AppModel {
    /// The sidebar as you've arranged it.
    var sidebarLayout: SidebarLayout { SidebarLayout(config) }

    /// Changes the sidebar: shown at once, then saved to your settings on every device (app.toml's layer, or the
    /// one each setting comes from). Nil when it's saved, else why not (shown in the notice).
    @discardableResult
    func arrangeSidebar(_ change: @escaping (inout SidebarLayout) throws -> Void) async -> String? {
        await setConfig { config in
            var layout = config.sidebar
            try change(&layout)
            let now = layout.values
            let before = config.sidebar.values
            return now.filter { before[$0.key] != $0.value }
        }
    }
}
