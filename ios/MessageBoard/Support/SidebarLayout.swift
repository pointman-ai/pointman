import Foundation

// Your sidebar as you arrange it (James, channel 649 [11146]; docs/dev/config.md): its items, in your order (James,
// thread 9921 [12920], [12928]: Today, Needs you, Extensions and Board by default), Projects and Board folding, and channels in groups
// of your own, each folding too. It's yours alone and the same on every device of yours: three settings,
// `app.sidebar.items`, `app.sidebar.folded` and `app.sidebar.groups` (app.toml's `[sidebar]` and
// `[[sidebar.groups]]`). Channels in no group stay in the plain list under Board, in the board's order.
// Shared with the Mac, whose sidebar arranges it; the iPhone's tabs are the items too.

struct SidebarLayout: Equatable {
    static let itemsKey = "app.sidebar.items"
    static let foldedKey = "app.sidebar.folded"
    static let groupsKey = "app.sidebar.groups"
    /// what core and the node keep of a group (settings/app.toml's `channel_groups`)
    static let mostGroups = 64
    static let oldMostChannels = 64
    static let longestName = 64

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

    struct Group: Equatable {
        var name: String
        /// channel ids in your order: names change, ids don't. One that isn't there now (deleted, or not
        /// yours to see) is kept, so a channel brought back comes back to its group, but never shown
        var oldChannels: [Int]
        var folded = false
    }

    /// the sidebar's items, in your order, as set (`shown` is what the sidebar draws)
    var items: [Item] = SidebarLayout.defaultItems
    var folded: Set<Section> = []
    var groups: [Group] = []

    init(items: [Item] = SidebarLayout.defaultItems, folded: Set<Section> = [], groups: [Group] = []) {
        self.items = items
        self.folded = folded
        self.groups = groups
    }

    /// As your settings have it. What can't be read is left out, as for any setting: a section that isn't one,
    /// a group with no name or one already used, a channel already in a group above.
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
        guard case .array(let list)? = values[Self.groupsKey] else { return }
        var placed = Set<Int>()
        for case .object(let g) in list.prefix(Self.mostGroups) {
            guard let name = g["name"]?.string.map(Self.trimmed), !name.isEmpty, group(named: name) == nil else { continue }
            var ids: [Int] = []
            if case .array(let cs)? = g["channels"] {
                for case .number(let n) in cs where n >= 1 && n == n.rounded() && n < 1e15 {
                    if placed.insert(Int(n)).inserted { ids.append(Int(n)) }
                }
            }
            groups.append(Group(name: name, oldChannels: ids, folded: g["folded"]?.bool ?? false))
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

    /// `app.sidebar.groups` as it reads: `[[sidebar.groups]]`'s tables
    var groupsList: [JSONValue] {
        groups.map { g in
            .object(["name": .string(g.name), "channels": .array(g.oldChannels.map { .number(Double($0)) }), "folded": .bool(g.folded)])
        }
    }

    /// The two settings, to send as they are now (`.null`: back to the default, nothing folded and no groups).
    var values: [String: JSONValue] {
        [Self.foldedKey: foldedList.isEmpty ? .null : .array(foldedList), Self.groupsKey: groupsList.isEmpty ? .null : .array(groupsList)]
    }

    // MARK: laid over the channels there are

    struct Arranged<C> {
        var groups: [(group: Group, oldChannels: [C])]
        /// the channels in no group, in the order they came
        var rest: [C]
    }

    /// `channels` as the sidebar lists them: each group's that are there now, in the group's order, then the
    /// rest in the order given (a new channel goes there).
    func arrange<C>(_ oldChannels: [C], id: (C) -> Int) -> Arranged<C> {
        var byID: [Int: C] = [:]
        for c in oldChannels { byID[id(c)] = c }
        var placed = Set<Int>()
        let grouped = groups.map { g in
            (group: g, oldChannels: g.oldChannels.compactMap { i -> C? in placed.insert(i).inserted ? byID[i] : nil })
        }
        return Arranged(groups: grouped, rest: oldChannels.filter { !placed.contains(id($0)) })
    }

    /// Every channel in the sidebar's order, groups first, folded ones too: ⌘1–9 and ⌥↑↓ go by it.
    func ordered<C>(_ oldChannels: [C], id: (C) -> Int) -> [C] {
        let a = arrange(oldChannels, id: id)
        return a.groups.flatMap(\.oldChannels) + a.rest
    }

    // MARK: changes

    func isFolded(_ s: Section) -> Bool { folded.contains(s) }

    mutating func toggle(_ s: Section) {
        if folded.contains(s) { folded.remove(s) } else { folded.insert(s) }
    }

    func group(named name: String) -> Int? {
        let key = Self.trimmed(name).lowercased()
        return groups.firstIndex { $0.name.lowercased() == key }
    }

    /// the group `channel` is in, by name; nil for the plain list
    func group(of oldChannel: Int) -> String? { groups.first { $0.oldChannels.contains(oldChannel) }?.name }

    mutating func toggleGroup(_ name: String) {
        if let i = group(named: name) { groups[i].folded.toggle() }
    }

    /// "New Group", or "New Group 2" and on when that's taken.
    func freeName(_ base: String = "New Group") -> String {
        if group(named: base) == nil { return base }
        var n = 2
        while group(named: "\(base) \(n)") != nil { n += 1 }
        return "\(base) \(n)"
    }

    /// A group at the end, named `name` (or a free "New Group"), with `channel` moved into it. Its name.
    @discardableResult
    mutating func addGroup(_ name: String? = nil, with oldChannel: Int? = nil) throws -> String {
        guard groups.count < Self.mostGroups else { throw ConfigRefused(message: "At most \(Self.mostGroups) groups") }
        let name = try checkedName(name ?? freeName(), renaming: nil)
        groups.append(Group(name: name, oldChannels: []))
        if let oldChannel { try move(oldChannel, to: name) }
        return name
    }

    mutating func renameGroup(_ old: String, to new: String) throws {
        guard let i = group(named: old) else { return }
        groups[i].name = try checkedName(new, renaming: i)
    }

    /// Takes the group away: its channels go back to the plain list.
    mutating func deleteGroup(_ name: String) {
        if let i = group(named: name) { groups.remove(at: i) }
    }

    /// Moves `channel` into the group `name` (nil: out of every group, to the plain list), before the channel
    /// `before` there or else at its end.
    mutating func move(_ oldChannel: Int, to name: String?, before: Int? = nil) throws {
        guard let name else {
            for i in groups.indices { groups[i].oldChannels.removeAll { $0 == oldChannel } }
            return
        }
        guard let to = group(named: name) else { return }
        var list = groups[to].oldChannels.filter { $0 != oldChannel }
        guard list.count < Self.oldMostChannels else { throw ConfigRefused(message: "At most \(Self.oldMostChannels) channels in a group") }
        for i in groups.indices { groups[i].oldChannels.removeAll { $0 == oldChannel } }
        list.insert(oldChannel, at: before.flatMap { list.firstIndex(of: $0) } ?? list.count)
        groups[to].oldChannels = list
    }

    /// Moves `channel` one up (-1) or down (1) among the channels there are (`present`), past a group's edge into
    /// the next: up from a group's first to the end of the group above, down from its last to the top of the
    /// group below, or out to the plain list from the last group's; up from the plain list to the end of the last
    /// group. The plain list keeps the board's order, so down there does nothing. False: it didn't move.
    @discardableResult
    mutating func step(_ oldChannel: Int, by: Int, present: Set<Int>) throws -> Bool {
        guard let g = groups.firstIndex(where: { $0.oldChannels.contains(oldChannel) }) else {
            guard by < 0, let last = groups.indices.last else { return false }
            try move(oldChannel, to: groups[last].name)
            return true
        }
        let shown = groups[g].oldChannels.filter { present.contains($0) || $0 == oldChannel }
        let at = shown.firstIndex(of: oldChannel)!
        let to = at + by
        if shown.indices.contains(to) {
            // swapped with its shown neighbour; the ones not there now keep their places around them
            var list = groups[g].oldChannels
            let (i, j) = (list.firstIndex(of: oldChannel)!, list.firstIndex(of: shown[to])!)
            list.swapAt(i, j)
            groups[g].oldChannels = list
            return true
        }
        if by < 0 {
            guard g > 0 else { return false }
            try move(oldChannel, to: groups[g - 1].name)
        } else if g + 1 < groups.count {
            try move(oldChannel, to: groups[g + 1].name, before: groups[g + 1].oldChannels.first { present.contains($0) })
        } else {
            try move(oldChannel, to: nil)
        }
        return true
    }

    /// Moves the group `name` one up (-1) or down (1) among the groups.
    @discardableResult
    mutating func stepGroup(_ name: String, by: Int) -> Bool {
        guard let i = group(named: name), groups.indices.contains(i + by) else { return false }
        groups.swapAt(i, i + by)
        return true
    }

    /// A group's name as typed, trimmed: refused when empty, too long, or another group's.
    private func checkedName(_ typed: String, renaming i: Int?) throws -> String {
        let name = Self.trimmed(typed)
        guard !name.isEmpty else { throw ConfigRefused(message: "A group needs a name") }
        guard name.count <= Self.longestName else { throw ConfigRefused(message: "A group's name is at most \(Self.longestName) characters") }
        if let other = group(named: name), other != i { throw ConfigRefused(message: "There's a group called \(groups[other].name) already") }
        return name
    }

    private static func trimmed(_ s: String) -> String { s.trimmingCharacters(in: .whitespacesAndNewlines) }
}

extension AppConfig {
    /// Your sidebar's folds and groups (James, channel 649 [11146]).
    var sidebar: SidebarLayout { SidebarLayout(self) }
}

extension AppModel {
    /// The sidebar as you've arranged it.
    var sidebarLayout: SidebarLayout { SidebarLayout(config) }

    /// The channels (not DMs) in the sidebar's order, groups first: ⌘1–9 and ⌥↑↓ go by it.
    var oldSidebarChannels: [oldChannel] { sidebarLayout.ordered(oldChannels.filter { !$0.isDM }, id: \.id) }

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
