import SwiftUI

// The sidebar as you arrange it (James, thread 649 [11146]): its items in your order, some left out (app.sidebar.items;
// 9921 [12920]), Projects and Board fold, channels go in groups of your own that fold too, and a channel is renamed or
// deleted from it. Every action by keys (keys.toml's sidebar.*, while the sidebar has the focus) as well as the context
// menu, and channels dragged into a group and along it. The layout is SidebarLayout, in your settings, the same on
// every device of yours; a rename or a delete is core's, for everyone.

/// A row of the sidebar: something that opens in the middle column, a panel it opens, or a heading that folds. The
/// headings are rows, so the keys reach them.
enum SidebarRow: Hashable {
    case item(SidebarItem)
    case panel(SidebarPanel)
    case heading(SidebarHeading)
}

/// What the sidebar opens as a panel (James, thread 5179 [12954]): Inbox, Needs you, Machines or Telemetry in the one
/// Inbox panel, the extensions manager in its own, and a project's board or the Roadmap in a Project panel (James,
/// thread 2141 [15646], [16126]); an archived board too, read-only (MB-537).
enum SidebarPanel: Hashable {
    case list(PanelList)
    case extensions
    case project(String)
    case roadmap
    case archived(String)

    /// the board the archive key acts on with the keys on this row
    var project: String? {
        switch self {
        case .project(let key), .archived(let key): key
        default: nil
        }
    }
}

enum SidebarHeading: Hashable {
    /// Board is what was Channels: the groups, the channels and the direct messages
    case projects, board
    /// one of your groups, by its name
    case group(String)
    /// the archived boards, under Projects (MB-537): folded each time the app starts
    case archived

    /// the section it folds, for Projects and Board
    var section: SidebarLayout.Section? {
        switch self {
        case .projects: .projects
        case .board: .board
        case .group, .archived: nil
        }
    }
}

/// A name being changed in place: a group's, or a channel's for everyone.
struct SidebarRename: Equatable {
    enum Target: Equatable {
        case group(String)
        case channel(Int)
    }

    let target: Target
    var text: String
}

/// What the notice at the foot of the sidebar can undo: a channel deleted, a group taken away.
struct SidebarUndo: Identifiable {
    let id = UUID()
    let text: String
    let run: @MainActor () async -> Void
}

/// The channels under Board, a group's (with its heading) or the plain list's: what shows of them, and all of
/// them for a folded group's count.
struct SidebarBlock: Identifiable {
    let group: SidebarLayout.Group?
    let shown: [Channel]
    let all: [Channel]

    var id: String { group.map { "group:\($0.name)" } ?? "rest" }
}

/// A heading: a section's (Projects, Board), small and quiet with its chevron at the end as the system's
/// section headings, or a group's, a row with a folder. A click folds or unfolds it, as F does with it selected.
struct SidebarHeadingRow: View {
    let title: String
    let folded: Bool
    var group = false
    /// a folded group's channels, for its count
    var channels: [Channel] = []
    /// its own symbol, for a heading that isn't a group of yours (Archived's box)
    var symbol: String? = nil
    /// how many it holds, said while it's folded, for one with no channels (the archived boards)
    var count: Int? = nil
    /// the target of a channel being dragged here
    var dropping = false
    let toggle: () -> Void

    var body: some View {
        Button(action: toggle) {
            HStack(spacing: 6) {
                if group {
                    Image(systemName: symbol ?? (folded ? "folder" : "folder.fill")).foregroundStyle(.secondary).frame(width: 18)
                    Text(title).fontWeight(.medium).lineLimit(1)
                    Spacer(minLength: 4)
                    if folded, let count {
                        Text("\(count)").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                    } else if folded {
                        CountBadge(unread: channels.reduce(0) { $0 + $1.unread }, mentions: channels.reduce(0) { $0 + $1.mentions })
                    }
                    chevron
                } else {
                    Text(title).typeStyle(.label).foregroundStyle(.secondary)     // CHANNELS, AGENTS, MACHINES
                    Spacer(minLength: 4)
                    chevron
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .overlay {
            if dropping { RoundedRectangle(cornerRadius: Radius.control).strokeBorder(Tone.new, lineWidth: 2).padding(.horizontal, -6) }
        }
        .accessibilityLabel("\(title), \(folded ? "folded" : "unfolded")")
        .help(folded ? "Unfold \(title)" : "Fold \(title)")
    }

    private var chevron: some View {
        Image(systemName: "chevron.right")
            .font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
            .rotationEffect(.degrees(folded ? 0 : 90))
            .animation(.snappy(duration: 0.2), value: folded)
    }
}

/// A heading inside a section, that doesn't fold or take the keys: Board's Direct messages.
struct SidebarSubheading: View {
    let title: String

    var body: some View {
        Text(title)
            .font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
            .padding(.top, 6)
            .accessibilityAddTraits(.isHeader)
    }
}

/// A name typed in place of a row's: Return keeps it, Esc puts the old one back, and so does clicking away.
struct SidebarRenameField: View {
    @Binding var text: String
    let keep: () -> Void
    let cancel: () -> Void
    @FocusState private var typing: Bool

    var body: some View {
        TextField("Name", text: $text)
            .textFieldStyle(.plain)
            .autocorrectionDisabled()
            .focused($typing)
            .onSubmit(keep)
            .onExitCommand(perform: cancel)
            .onAppear { DispatchQueue.main.async { typing = true } }   // once it's in the window
            .onChange(of: typing) { was, now in if was && !now { cancel() } }
    }
}

/// Move a channel to one of your groups, out of them, or into a new one (M), by keys (KeyPicker).
struct MoveToGroupSheet: View {
    @Environment(\.dismiss) private var dismiss
    let channel: Channel
    let layout: SidebarLayout
    /// to the group named, or nil: out of every group
    let move: (String?) -> Void
    let newGroup: () -> Void

    private var rows: [KeyPick] {
        let here = layout.group(of: channel.id)
        var rows = layout.groups.map { g in
            KeyPick(id: "group:\(g.name)", title: g.name, mark: .symbol("folder"), unavailable: g.name == here ? "it's in it" : nil)
        }
        if here != nil {
            rows.append(KeyPick(id: "none", title: "No group", detail: "the plain list under Board", mark: .symbol("number")))
        }
        rows.append(KeyPick(id: "new", title: "New group", mark: .symbol("folder.badge.plus"), action: true))
        return rows
    }

    var body: some View {
        KeyPicker(title: "Move #\(channel.name ?? channel.title) to", prompt: "Find a group", rows: rows, numbered: true,
                  pick: { r, _ in
                      dismiss()
                      switch r.id {
                      case "new": newGroup()
                      case "none": move(nil)
                      default: move(String(r.id.dropFirst("group:".count)))
                      }
                  },
                  back: { dismiss() })
            .padding(Space.l)
            .frame(width: 400, height: 360)
    }
}

/// The notice at the sidebar's foot after a delete: what went, and Undo (U in the sidebar). It goes after 10 s.
struct SidebarUndoNotice: View {
    let undo: SidebarUndo
    let run: () -> Void
    let close: () -> Void

    var body: some View {
        HStack(spacing: 8) {
            Text(undo.text).font(.callout).lineLimit(2)
            Spacer(minLength: 4)
            Button("Undo", action: run).help("Put it back (U in the sidebar)")
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        .padding(.horizontal, 8).padding(.bottom, 6)
        .transition(.move(edge: .bottom).combined(with: .opacity))
        .task(id: undo.id) {
            try? await Task.sleep(for: .seconds(10))
            if !Task.isCancelled { close() }
        }
    }
}

// MARK: - what the sidebar lists, and the actions on it

extension Sidebar {
    var layout: SidebarLayout { model.sidebarLayout }

    /// the channel open now, if it's one (not a DM)
    var openChannel: Int? {
        if case .channel(let id)? = nav.sidebar, channels.contains(where: { $0.id == id }) { return id }
        return nil
    }

    /// Projects' rows: all of them, or none folded (each opens in a panel, so none is open here to keep in sight)
    var shownProjects: [BoardV1.Item] {
        layout.isFolded(.projects) ? [] : model.projects.projects
    }

    var showsRoadmap: Bool { !layout.isFolded(.projects) }

    /// the archived boards under Projects' own heading, the latest first: its rows only while it's unfolded
    var archivedProjects: [ConnectedProject] { layout.isFolded(.projects) ? [] : model.connectedProjects.archived }
    var shownArchived: [ConnectedProject] { archivedOpen ? archivedProjects : [] }
    /// Projects shows while there's a board, live or archived
    var hasProjects: Bool { !model.projects.projects.isEmpty || !model.connectedProjects.archived.isEmpty }

    /// Board's groups and its plain list, as they show. Folded, a section or a group shows only the channel open
    /// (as Slack's sections do), so what's open is never out of sight.
    var channelBlocks: [SidebarBlock] {
        let open = openChannel
        if layout.isFolded(.board) {
            let shown = channels.filter { $0.id == open }
            return [SidebarBlock(group: nil, shown: shown, all: shown)]
        }
        let a = layout.arrange(channels, id: \.id)
        return a.groups.map { g in SidebarBlock(group: g.group, shown: g.group.folded ? g.channels.filter { $0.id == open } : g.channels, all: g.channels) }
            + [SidebarBlock(group: nil, shown: a.rest, all: a.rest)]
    }

    /// Board's direct messages, after its channels: all of them, or folded only the one open.
    var shownDMs: [Channel] {
        guard layout.isFolded(.board) else { return dms }
        return dms.filter { nav.sidebar == .channel($0.id) }
    }

    /// what it lists, top to bottom, headings among them, as `part` draws them: J/K go through these
    var rows: [SidebarRow] { layout.shown.flatMap(rows(of:)) }

    func rows(of item: SidebarLayout.Item) -> [SidebarRow] {
        switch item {
        case .today: return [.item(.today)]
        case .workflows: return [.panel(.list(.workflows))]
        case .needsYou: return [.panel(.list(.needsYou))]
        case .inbox: return [.panel(.list(.inbox))]
        case .extensions: return [.panel(.extensions)]
        case .usage: return [.panel(.list(.usage))]
        case .machines: return [.panel(.list(.machines))]
        case .pinned: return [.panel(.list(.pinned))]
        case .projects:
            guard hasProjects else { return [] }
            return [.heading(.projects)] + (showsRoadmap ? [.panel(.roadmap)] : []) + shownProjects.map { .panel(.project($0.ref ?? $0.id)) }
                + (archivedProjects.isEmpty ? [] : [.heading(.archived)]) + shownArchived.map { .panel(.archived($0.key)) }
        case .board:
            var out: [SidebarRow] = [.heading(.board)]
            for b in channelBlocks {
                if let g = b.group { out.append(.heading(.group(g.name))) }
                out += b.shown.map { .item(.channel($0.id)) }
            }
            return out + shownDMs.map { .item(.channel($0.id)) }
        }
    }

    /// where the keys are: a heading, a panel's row, or what's open
    var cursor: SidebarRow? { heading.map(SidebarRow.heading) ?? pointed.map(SidebarRow.panel) ?? nav.sidebar.map(SidebarRow.item) }

    /// The list's selection: a row that opens opens; a panel's is pointed at (the keys: `pick`, and a click opens it
    /// without the list, panelRow); a heading only takes the keys, what's open stays.
    var selection: Binding<SidebarRow?> {
        Binding(get: { cursor }, set: { row in
            switch row {
            case .heading(let h)?:
                heading = h
                pointed = nil
            case .panel(let p)?:                       // ↑↓ (the list's own) point at it as J and K do
                heading = nil
                pointed = p
            case .item(let item)?:
                heading = nil
                pointed = nil
                nav.sidebar = item
            case nil:
                heading = nil
                pointed = nil
            }
        })
    }

    /// Its panel, brought forward or opened where there's room, with the keys (the manager's in its search); a project's
    /// or the Roadmap where a thread picked in the list goes, the keys on its cards.
    func openPanel(_ p: SidebarPanel) {
        pointed = nil
        switch p {
        case .list(let list): nav.openList(list)
        case .extensions: nav.openExtensions()
        case .project(let key), .archived(let key): nav.show(project: key)
        case .roadmap: nav.showRoadmap()
        }
    }

    /// the channel the keys are on, if it's one (not a DM, which can't be renamed, deleted or grouped)
    var selectedChannel: Channel? {
        guard heading == nil, pointed == nil, let id = openChannel else { return nil }
        return channels.first { $0.id == id }
    }

    func isFolded(_ h: SidebarHeading) -> Bool {
        if h == .archived { return !archivedOpen }
        if let s = h.section { return layout.isFolded(s) }
        if case .group(let name) = h, let i = layout.group(named: name) { return layout.groups[i].folded }
        return false
    }

    func toggle(_ h: SidebarHeading) {
        if h == .archived { return archivedOpen.toggle() }
        arrange { l in
            if let s = h.section { l.toggle(s) } else if case .group(let name) = h { l.toggleGroup(name) }
        }
    }

    /// F (and Space): the heading selected folds or unfolds; on a row, the section or group it's in folds, and the
    /// keys go to its heading.
    func foldKey() {
        if let heading { return toggle(heading) }
        let h: SidebarHeading
        switch (pointed, nav.sidebar) {
        case (.project?, _), (.roadmap?, _): h = .projects
        case (.archived?, _): h = .archived
        case (nil, .channel(let id)?) where channels.contains(where: { $0.id == id }):
            h = layout.group(of: id).map(SidebarHeading.group) ?? .board
        case (nil, .channel(let id)?) where dms.contains(where: { $0.id == id }): h = .board
        default: return                                           // another panel's row is in no section
        }
        if !isFolded(h) { toggle(h) }
        heading = h
        pointed = nil
    }

    /// N: a new group at the end, the selected channel in it, its name ready to type.
    func newGroup(with channel: Int? = nil) {
        let name = layout.freeName()
        arrange { l in
            if l.isFolded(.board) { l.toggle(.board) }
            try l.addGroup(name, with: channel)
        }
        heading = .group(name)
        renaming = SidebarRename(target: .group(name), text: name)
    }

    /// R: the selected group's or channel's name, in place.
    func startRename() {
        if case .group(let name)? = heading {
            renaming = SidebarRename(target: .group(name), text: name)
        } else if let c = selectedChannel {
            renaming = SidebarRename(target: .channel(c.id), text: c.name ?? c.title)
        }
    }

    func keepRename() {
        guard let r = renaming else { return }
        renaming = nil
        restoreFocus()
        switch r.target {
        case .group(let old):
            let new = r.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard new != old else { return }
            var l = layout
            do { try l.renameGroup(old, to: new) } catch {
                model.notice = "Couldn't rename it: \((error as? ConfigRefused)?.message ?? LoadFailure(error).message)"
                return
            }
            heading = .group(new)                                         // the keys stay on it
            arrange { try $0.renameGroup(old, to: new) }
        case .channel(let id):
            let name = r.text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard let api = model.api, !name.isEmpty, name != channels.first(where: { $0.id == id })?.name else { return }
            Task {
                do {
                    let c = try await api.renameChannel(id, to: name)
                    model.keep(channel: c)
                } catch {
                    model.notice = "Couldn't rename it: \(Self.said(error))"
                }
            }
        }
    }

    func cancelRename() {
        guard renaming != nil else { return }
        renaming = nil
        restoreFocus()
    }

    /// D D (or ⌫): the selected group goes, its channels back to the plain list; a channel asks first.
    func deleteKey() {
        if case .group(let name)? = heading { return deleteGroup(name) }
        if let c = selectedChannel { deleting = c }
    }

    func deleteGroup(_ name: String) {
        guard let i = layout.group(named: name) else { return }
        let gone = layout.groups[i]
        arrange { $0.deleteGroup(name) }
        heading = .board
        undo = SidebarUndo(text: "Took away the group \(gone.name)") { [model] in
            await model.arrangeSidebar { l in
                guard l.group(named: gone.name) == nil else { return }
                for id in gone.channels { try? l.move(id, to: nil) }
                l.groups.insert(gone, at: min(i, l.groups.count))
            }
        }
    }

    /// After you said yes: core hides it and its threads from everyone, and Undo brings it back.
    func deleteChannel(_ c: Channel) {
        guard let api = model.api else { return }
        let name = "#\(c.name ?? c.title)"
        Task {
            do {
                try await api.deleteChannel(c.id)
            } catch {
                model.notice = "Couldn't delete \(name): \(Self.said(error))"
                return
            }
            if nav.sidebar == .channel(c.id) { nav.sidebar = neighbour(of: c.id) }
            model.forget(channel: c.id)
            undo = SidebarUndo(text: "Deleted \(name) and its threads") { [model] in
                do {
                    model.keep(channel: try await api.restoreChannel(c.id))
                } catch {
                    model.notice = "Couldn't bring back \(name): \(Self.said(error))"
                }
            }
        }
    }

    /// The channel after it in the sidebar, else the one before, else Today: where you go when it's deleted.
    func neighbour(of id: Int) -> SidebarItem {
        let order = model.sidebarChannels
        guard let i = order.firstIndex(where: { $0.id == id }) else { return .today }
        let next = order.indices.contains(i + 1) ? order[i + 1] : (i > 0 ? order[i - 1] : nil)
        return next.map { .channel($0.id) } ?? .today
    }

    /// ⇧J ⇧K: the selected channel down or up, past a group's edge into the next; a group heading among the groups.
    func moveKey(_ by: Int) {
        if case .group(let name)? = heading {
            arrange { $0.stepGroup(name, by: by) }
        } else if let c = selectedChannel {
            let present = Set(channels.map(\.id))
            arrange { try $0.step(c.id, by: by, present: present) }
        }
    }

    func moveChannel(_ id: Int, to group: String?, before: Int? = nil) {
        arrange { try $0.move(id, to: group, before: before) }
    }

    /// A channel dragged here (its link, pointman://channel/<id>): onto a channel, before it in its group or into the
    /// plain list; onto a group's heading, to its end; onto Board, out of every group.
    func drop(_ urls: [URL], on row: SidebarRow) -> Bool {
        guard let url = urls.first, case .channel(let id, _)? = AppModel.route(for: url),
              channels.contains(where: { $0.id == id }) else { return false }
        switch row {
        case .item(.channel(let target)):
            guard target != id else { return false }
            let group = layout.group(of: target)
            moveChannel(id, to: group, before: group == nil ? nil : target)
        case .heading(.group(let name)): moveChannel(id, to: name)
        case .heading(.board): moveChannel(id, to: nil)
        default: return false
        }
        return true
    }

    /// The layout changed and saved (setConfig shows a refusal in the notice).
    func arrange(_ change: @escaping (inout SidebarLayout) throws -> Void) {
        Task { await model.arrangeSidebar(change) }
    }

    /// Back to the sidebar's keys after typing a name.
    func restoreFocus() {
        nav.sidebarFocus = true
    }

    static func said(_ error: any Error) -> String {
        if case APIError.http(_, let message) = error, !message.isEmpty { return message }
        return LoadFailure(error).message
    }
}

extension AppModel {
    /// A channel as core now has it (renamed, brought back), in the list at once: its event says the same.
    func keep(channel c: Channel) {
        var list = channels
        if let i = list.firstIndex(where: { $0.id == c.id }) { list[i] = c } else { list.append(c) }
        if list != channels {
            channels = list
            Directory.shared.learn(channels: list)
        }
    }

    /// A channel deleted: out of the list at once.
    func forget(channel id: Int) {
        if channels.contains(where: { $0.id == id }) { channels.removeAll { $0.id == id } }
    }
}
