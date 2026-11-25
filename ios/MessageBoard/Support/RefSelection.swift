import SwiftUI

// Open a Reference… (⌥⌘L) on whatever has the keys (MB-660; James, channel 22216 [22626]: "every place in the ui that
// references an object, including in chat messages, should be clickable to go to that thing", and he drives the Mac by
// keys alone). A chip or a name is a click; by keys, what the selection names is a picker, as a task's references are
// (ReferencePicker, MB-610). Not a Tab stop on every chip: a channel would have hundreds, and one with the focus would
// take j/k and Return from the posts (loupe, channel 22629 [22787], [22789]). Each surface that draws references says
// which ones it names (`refTargets`): the selected post, row or card; the open channel's or panel's header around it; a
// page on top of them. The Mac's ⌥⌘L lists those of the place with the keys (MacActions.selectionRefs).

/// How near the keys a surface's references are: a header around the selection, the selection, a page over both.
enum RefLevel: Int, Comparable, Sendable {
    case header = 1, selection = 2, page = 3

    static func < (a: RefLevel, b: RefLevel) -> Bool { a.rawValue < b.rawValue }
}

/// Where in the Mac's window the keys can be: the sidebar, the channel list, or a panel (each its own: the focused one's
/// count). Views say theirs through the environment; a panel's is the default.
enum RefScope: Hashable, Sendable {
    case sidebar, list, panel
}

/// What each surface on screen names, for ⌥⌘L, and the picker it asked for.
@MainActor
@Observable
final class RefSelection {
    static let shared = RefSelection()

    struct Entry: Equatable, Identifiable {
        /// what the picker says it's of: "#board-eng", "Loupe's post", "Channel 22629"
        var title: String
        var targets: [RefTarget]
        var level: RefLevel
        var scope: RefScope
        /// in the focused panel (always, outside the panels)
        var focused = true

        var id: String { title + targets.map(\.url.absoluteString).joined(separator: " ") }
    }

    /// the picker up now (MainWindow's sheet)
    var asked: Entry?

    /// every surface's, by the view that said it; read only on a key press, so drawing them never redraws anything
    @ObservationIgnored private(set) var entries: [UUID: Entry] = [:]
    /// when each was said, so of two at the same level the latest wins (a row selected after the other)
    @ObservationIgnored private var said: [UUID: Int] = [:]
    @ObservationIgnored private var clock = 0

    /// A surface's references now; nil or none: it names nothing (or isn't the selected one).
    func set(_ id: UUID, _ entry: Entry?) {
        guard let entry, !entry.targets.isEmpty else {
            entries[id] = nil
            said[id] = nil
            return
        }
        guard entries[id] != entry else { return }
        clock += 1
        entries[id] = entry
        said[id] = clock
    }

    /// The references the keys are on in `scope`: the nearest level there (a panel's: the focused one's), the latest said.
    func current(in scope: RefScope) -> Entry? {
        let here = entries.filter { $0.value.scope == scope && $0.value.focused }
        return here.max { a, b in (a.value.level, said[a.key] ?? 0) < (b.value.level, said[b.key] ?? 0) }?.value
    }

    /// Forgets every surface's (tests).
    func clear() {
        entries = [:]
        said = [:]
        asked = nil
    }
}

extension EnvironmentValues {
    /// where a surface's references count for ⌥⌘L: a panel's, unless the sidebar or the channel list says it's theirs
    @Entry var refScope: RefScope = .panel
}

extension View {
    /// What this surface names, for Open a Reference… (⌥⌘L) on the Mac: `live` while it's the selected one (a row, a
    /// post); a header's always is. Nothing on iOS, where each name is its own tap.
    func refTargets(_ title: String, _ targets: [RefTarget], level: RefLevel = .selection, live: Bool = true) -> some View {
        modifier(RefTargetsSaid(title: title, targets: live ? targets : [], level: level))
    }
}

private struct RefTargetsSaid: ViewModifier {
    let title: String
    let targets: [RefTarget]
    let level: RefLevel
    @Environment(\.refScope) private var scope
    @State private var id = UUID()

    func body(content: Content) -> some View {
        #if os(macOS)
        FocusedPanel { focused in
            let entry = RefSelection.Entry(title: title, targets: targets, level: level, scope: scope, focused: focused)
            content
                .onAppear { RefSelection.shared.set(id, entry) }
                .onChange(of: entry) { _, now in RefSelection.shared.set(id, now) }
                .onDisappear { RefSelection.shared.set(id, nil) }
        }
        #else
        content
        #endif
    }
}

#if os(macOS)
/// The Mac's panelFocused, read where the modifier's content is.
private struct FocusedPanel<Content: View>: View {
    @Environment(\.panelFocused) private var focused
    @ViewBuilder let content: (Bool) -> Content

    var body: some View { content(focused) }
}
#endif

/// Open a Reference… for what has the keys: what it names, to type to find one, ↑↓ and Return to open it (KeyPicker).
struct SelectionRefPicker: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    let entry: RefSelection.Entry

    var body: some View {
        // each with what it is now, where the app knows (AppModel.withStates)
        KeyPicker(title: Self.title(entry), prompt: "Find a reference", rows: Self.rows(model.withStates(entry.targets)), numbered: true,
                  pick: { row, _ in
                      guard let target = entry.targets.first(where: { $0.url.absoluteString == row.id }) else { return }
                      dismiss()
                      openURL(target.url)
                  }, back: { dismiss() })
            .padding(Space.xl)
            .frame(width: 460)
            .accessibilityIdentifier("selection-reference-picker")
    }

    /// "#board-eng refers to…", as a task's picker says it
    static func title(_ entry: RefSelection.Entry) -> String { "\(entry.title) refers to…" }

    /// One row a reference: its words, its kind's glyph, its state where the app knows it ("online"); typing finds it by
    /// its link too ("machine", "mac-m4").
    static func rows(_ targets: [RefTarget]) -> [KeyPick] {
        targets.map {
            KeyPick(id: $0.url.absoluteString, title: $0.title, detail: $0.state, mark: .symbol($0.symbol), also: $0.url.absoluteString)
        }
    }
}

extension RefTargets {
    /// What a post names, for ⌥⌘L on it (MB-660): who wrote it and the machine it came from, the post it answers, its
    /// tasks, what its words link, its files, its thread, and where it is (its thread and channel, when asked).
    @MainActor
    static func post(_ m: Message, channel: (id: Int, title: String?)? = nil, oldChannel: (id: Int, name: String)? = nil) -> [RefTarget] {
        var out: [RefTarget] = []
        if let a = m.author, !a.handle.isEmpty { out.append(.member(a.handle, name: a.name)) }
        if let machine = m.machine, !machine.isEmpty { out.append(RefTarget(machine, Ref.machine(machine), symbol: "desktopcomputer")) }
        if let to = m.replyTo, let t = m.channelId { out.append(RefTarget("The post it answers", Ref.post(to, channel: t), symbol: "arrowshape.turn.up.left")) }
        for t in m.tasks {
            if let url = t.link { out.append(RefTarget([t.ref, t.title].compactMap { $0 }.joined(separator: " "), url, symbol: "checklist")) }
        }
        for link in m.links ?? [] {                       // its pages outside Pointman, as its chips show them (EXT-83)
            if let url = URL(string: link) { out.append(RefTarget(PostLinkChip.fullWords(link), url, symbol: "safari")) }
        }
        out += links(inPost: m.body, limit: 12)
        for a in m.attachments { out.append(RefTarget(a.asset.title, Ref.asset(a.asset.id), symbol: "doc")) }
        if m.replyCount > 0, let t = m.channelId ?? channel?.id {
            out.append(RefTarget("Its side thread", URL(string: "pointman://thread/\(t)?post=\(m.id)&side=1")!, symbol: "bubble.left"))
        }
        if let channel { out.append(.channel(channel.id, title: channel.title)) }
        if let oldChannel { out.append(.oldChannel(oldChannel.id, name: oldChannel.name)) }
        var seen = Set<URL>()
        return out.filter { seen.insert($0.url).inserted }
    }
}
