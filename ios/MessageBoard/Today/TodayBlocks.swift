import SwiftUI

// The blocks Today is made of, drawn in Today's look wherever they are (docs/dev/today.md, "The look stays
// Today's"; James, channel 7945 [7955]): a `ring` is TodayRing, in Today's row of rings; a `cards` list is
// Waiting on you's cards (NeedsYouRow on LookSurface, swiped for Done); a `lines` list is Done today's rows
// (TodayDoneRow, TodayClosedRow) with "Show all N"; a `checklist` is your todos. PaneBlockView draws these
// for every pane, Today's sections included, so there's no second look. What's done in them goes out
// through `paneSend`, and shows at once: here until the content moves or the input is refused (in panes),
// or in Today's own page (TodayStore). Shared with the Mac.

extension PaneBlock {
    /// A stack Today draws as its row of rings: every child a ring.
    var isRingRow: Bool {
        guard case .stack(let children, .h, _) = kind, !children.isEmpty else { return false }
        return children.allSatisfy { if case .ring = $0.kind { true } else { false } }
    }
}

/// Today's rings side by side, top-aligned (stacked at the accessibility sizes), each a button to its link.
struct PaneRingRow: View {
    let rings: [PaneBlock]
    let gap: CGFloat
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: gap)) : AnyLayout(HStackLayout(alignment: .top, spacing: gap))
        layout {
            ForEach(rings) { block in
                if case .ring(let ring) = block.kind { PaneRing(ring: ring) }
            }
        }
        .buttonStyle(.plain)
    }
}

/// A ring: TodayRing, opening its link.
struct PaneRing: View {
    let ring: PaneBlock.Ring
    @Environment(\.openURL) private var openURL

    var body: some View {
        let face = TodayRing(value: ring.value, of: ring.of, fill: ring.fill, tone: ring.tone?.color ?? Tone.working,
                             title: ring.title, detail: ring.detail)
        if let link = ring.link.flatMap(URL.init(string:)) {
            Button { openURL(link) } label: { face }
                .buttonStyle(.plain)
                .accessibilityHint(TodayText.hint(link))
        } else {
            face
        }
    }
}

/// What a row does when it's tapped: opens its link, else sends `tap` if the list takes taps.
private struct RowOpen {
    let block: String
    let tap: Bool
    let send: (PaneInput) -> Void
    let openURL: OpenURLAction

    func callAsFunction(_ item: PaneBlock.Item) {
        if let link = item.link.flatMap(URL.init(string:)) { openURL(link) }
        else if tap { send(.tap(block: block, value: .string(item.id))) }
    }

    func opens(_ item: PaneBlock.Item) -> Bool { item.link != nil || tap }
}

/// A face by handle: whoever the board knows by it.
struct HandleAvatar: View {
    @Environment(AppModel.self) private var model: AppModel?
    let handle: String?
    let size: CGFloat

    var body: some View { Avatar(member: TodayText.member(handle, in: model), size: size) }
}

/// Waiting on you's cards: each item a NeedsYouRow on the theme's surface, opening its link, swiped (iOS),
/// right-clicked or long-pressed for what it offers. A swiped card leaves at once. Today's own (`needs_you`, a post
/// each) offer Needs you's Mark Complete and Dismiss instead (MB-616), done as everywhere else, with Undo.
struct PaneCardList: View {
    let id: String
    let items: [PaneBlock.Item]
    let tap: Bool
    let limit: Int?
    @Environment(\.paneSend) private var send
    @Environment(\.paneRefused) private var refused
    @Environment(\.openURL) private var openURL
    @Environment(AppModel.self) private var model: AppModel?
    @Environment(\.isEnabled) private var enabled
    /// swiped here, until the content moves or core says no
    @State private var gone: (basis: [PaneBlock.Item], ids: Set<String>)?
    @State private var all = false

    var body: some View {
        let open = RowOpen(block: id, tap: tap, send: send, openURL: openURL)
        let shown = items.filter {
            !(gone?.basis == items && gone?.ids.contains($0.id) == true) && !(needs($0).map { model?.hidesNeeds($0) == true } ?? false)
        }
        VStack(alignment: .leading, spacing: Space.m) {
            ForEach(all ? shown : Array(shown.prefix(limit ?? shown.count))) { item in
                let target = enabled ? needs(item) : nil
                // Waiting on you's: Needs you's own two (MB-616), the swipe Mark Complete; any other list's, what it offers
                let actions = target != nil ? [Self.complete] : enabled ? item.swipe : []
                Button { open(item) } label: {
                    NeedsYouRow(face: TodayText.member(item.avatar, in: model), icon: item.icon ?? "questionmark.bubble.fill",
                                tint: item.tone?.color ?? Tone.needsYou, label: item.badge ?? "", context: item.context,
                                at: TodayText.date(item.at)?.timeIntervalSince1970, title: item.title, text: item.subtitle ?? "",
                                note: item.note)
                        .padding(Space.m)
                        .background { card(lit: needs(item) != nil) }
                }
                .buttonStyle(.plain)
                .disabled(!open.opens(item))
                // what it offers as Needs you's Done is (James, 649 [6608]): right-click or a long press, and a swipe on iOS
                .contextMenu {
                    if let target {
                        NeedsMenuItems(target: target)
                    } else {
                        ForEach(actions) { a in
                            Button { swipe(item, a) } label: { Label(a.title, systemImage: TodayText.symbol(a.id)) }
                        }
                    }
                    Section { RefMenuItems(Self.refs(item)) }     // who asked and what it names: the card's tap opens the post (MB-660)
                }
                .modifier(SwipeActions(item: item, actions: actions) { a in
                    if let target { model?.needs(.complete, target) } else { swipe(item, a) }
                })
                .accessibilityIdentifier("pane-card-\(id)-\(item.id)")
            }
            if let limit, shown.count > limit { ShowAll(count: shown.count, all: $all) }
        }
        .onChange(of: refused) { _, r in if r?.block == id { gone = nil } }
    }

    /// A card's ground: lit (NeedsYouLit) when it's Needs you's own, waiting on you; else the theme's surface.
    @ViewBuilder private func card(lit: Bool) -> some View {
        if lit {
            NeedsYouLit()
        } else {
            RoundedRectangle(cornerRadius: Radius.card).fill(LookSurface())
        }
    }

    /// What a card names, for its menu (MB-660): who it's from, then the links in its words.
    @MainActor
    static func refs(_ item: PaneBlock.Item) -> [RefTarget] {
        let who = item.avatar.map { [RefTarget.member($0)] } ?? []
        return who + RefTargets.links(inPost: [item.title, item.subtitle ?? ""].joined(separator: "\n"))
    }

    /// Today's Waiting on you card's post, in your Needs you (with an app to mark it on)
    private func needs(_ item: PaneBlock.Item) -> NeedsTarget? {
        id == "needs_you" && model != nil ? NeedsTarget(card: item.id) : nil
    }

    /// the swipe's: Mark Complete, as Needs you's own Done was
    private static let complete = PaneBlock.Swipe(id: "done", title: NeedsAct.complete.title, tone: .done)

    private func swipe(_ item: PaneBlock.Item, _ action: PaneBlock.Swipe) {
        var ids = gone?.basis == items ? gone?.ids ?? [] : []
        ids.insert(item.id)
        withAnimation { gone = (items, ids) }
        send(.swipe(block: id, item: item.id, action: action.id))
    }
}

/// Done today's rows: a line each, no box, the first `limit` then "Show all N". An item with an icon is a
/// task closed (TodayClosedRow), its title as it is; else a result (TodayDoneRow), its title shortened to a
/// headline as Today always has (no ✅, @mentions or markdown). In a post, a line is said in full (PostLine): a
/// call's transcript on its card (VOICE-16). Each opens its link.
struct PaneLines: View {
    let id: String
    let items: [PaneBlock.Item]
    let tap: Bool
    let limit: Int?
    @Environment(\.paneInPost) private var inPost
    @Environment(\.paneSend) private var send
    @Environment(\.openURL) private var openURL
    @Environment(AppModel.self) private var model: AppModel?
    @State private var all = false

    var body: some View {
        let open = RowOpen(block: id, tap: tap, send: send, openURL: openURL)
        VStack(alignment: .leading, spacing: Space.s) {
            ForEach(all ? items : Array(items.prefix(limit ?? items.count))) { item in
                if inPost, item.icon == nil, !open.opens(item), item.swipe.isEmpty {
                    // a line that opens nothing (a transcript's): read as it is, not a greyed-out button
                    PostLine(face: TodayText.member(item.avatar, in: model), title: item.title, at: TodayText.date(item.at))
                        .accessibilityIdentifier("pane-line-\(id)-\(item.id)")
                } else {
                    Button { open(item) } label: {
                        let at = TodayText.date(item.at)
                        if let icon = item.icon {
                            TodayClosedRow(icon: icon, tone: item.tone?.color ?? Tone.done, title: item.title,
                                           owner: item.avatar, at: at)
                        } else if inPost {
                            PostLine(face: TodayText.member(item.avatar, in: model), title: item.title, at: at)
                        } else {
                            TodayDoneRow(face: TodayText.member(item.avatar, in: model), title: TodayText.headline(item.title), at: at)
                        }
                    }
                    .buttonStyle(.plain)
                    .disabled(!open.opens(item))
                    .contextMenu {
                        ForEach(item.swipe) { a in
                            Button { send(.swipe(block: id, item: item.id, action: a.id)) } label: { Label(a.title, systemImage: TodayText.symbol(a.id)) }
                        }
                    }
                    .accessibilityIdentifier("pane-line-\(id)-\(item.id)")
                }
            }
            if let limit, items.count > limit { ShowAll(count: items.count, all: $all) }
        }
    }
}

/// "Show all N", and "Show fewer" back: the app's own, never an input.
struct ShowAll: View {
    let count: Int
    @Binding var all: Bool

    var body: some View {
        Button(all ? "Show fewer" : "Show all \(count)") { withAnimation(.snappy) { all.toggle() } }
            .font(.subheadline.weight(.semibold)).foregroundStyle(Tone.new)
            .frame(minHeight: 44)
            .hoverTarget()
    }
}

/// A card's swipe on iOS: the first thing it offers (Done's green tick), as Needs you's rows swipe; and
/// every one of them for VoiceOver.
private struct SwipeActions: ViewModifier {
    let item: PaneBlock.Item
    let actions: [PaneBlock.Swipe]
    let act: (PaneBlock.Swipe) -> Void

    func body(content: Content) -> some View {
        var out = AnyView(content)
        for a in actions {
            out = AnyView(out.accessibilityAction(named: a.title) { act(a) })
        }
        #if os(iOS)
        if let first = actions.first {
            out = AnyView(out.modifier(SwipeToDone(tint: first.tone?.color ?? Tone.done, symbol: TodayText.symbol(first.id)) { act(first) }))
        }
        #endif
        return out
    }
}

// MARK: - checklist

/// Rows with a tick (your todos): a tap on the circle ticks, on the text opens its link or edits it; with
/// `add`, a field at the end adds one; with `reorder`, rows drag. Delete and move are in each row's menu
/// (and a swipe on iOS). On the Mac it's all keys: ↑/↓ between rows, Space ticks, Return edits, ⌘⌫
/// deletes, ⌥⌘↑/↓ moves, and Tab reaches the add field.
struct PaneChecklist: View {
    let id: String
    let checklist: PaneBlock.Checklist
    @Environment(AppModel.self) private var model: AppModel?
    @Environment(\.paneSend) private var send
    @Environment(\.paneRefused) private var refused
    @Environment(\.openURL) private var openURL
    @Environment(\.isEnabled) private var enabled
    @Environment(\.checklistAdd) private var addAsked
    /// what's been done here, shown until the content moves or an input is refused
    @State private var pending: (basis: [PaneBlock.Check], items: [PaneBlock.Check])?
    @State private var editing: String?
    @State private var draft = ""
    @State private var adding = ""
    @FocusState private var focus: Place?

    enum Place: Hashable {
        case row(String), edit(String), add
    }

    private var items: [PaneBlock.Check] {
        pending?.basis == checklist.items ? pending?.items ?? checklist.items : checklist.items
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            ForEach(items) { item in row(item) }
            if let placeholder = checklist.add { addRow(placeholder) }
        }
        .onChange(of: refused) { _, r in if r?.block == id { pending = nil } }
        .onChange(of: addAsked) { _, _ in if checklist.add != nil { focus = .add } }
    }

    private func row(_ item: PaneBlock.Check) -> some View {
        HStack(spacing: Space.m) {
            Button { tick(item) } label: {
                Image(systemName: item.done ? "checkmark.circle.fill" : "circle")
                    .font(.system(size: 22)).foregroundStyle(item.done ? Tone.done : Color.secondary)
                    .frame(width: 28, height: 28)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(item.done ? "Done" : "Not done")
            .accessibilityIdentifier("pane-check-\(id)-\(item.id)")
            if editing == item.id {
                TextField(item.text, text: $draft)
                    .textFieldStyle(.plain).font(.subheadline)
                    .focused($focus, equals: .edit(item.id))
                    .onSubmit { commit(item) }
                    #if os(macOS)
                    .onExitCommand { editing = nil; focus = .row(item.id) }
                    #endif
            } else {
                let shown = TodoText.attributed(item.text, model: model)
                let text = Text(shown).font(.subheadline)
                    .foregroundStyle(item.done ? .secondary : .primary)
                    .strikethrough(item.done, color: .secondary)
                    .lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if TodoText.links(in: shown) {
                    text            // each link in it opens its own (MB-660): a tap took the first one for every one
                } else {
                    text.contentShape(Rectangle()).onTapGesture { openOrEdit(item, shown) }
                }
                if let own = item.link.flatMap(URL.init(string:)) {
                    TodoLinkMark(url: own)        // its own link, shown: a tap on the words opened it unseen
                }
            }
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .contextMenu {
            Button { tick(item) } label: { Label(item.done ? "Not done" : "Done", systemImage: item.done ? "circle" : "checkmark.circle") }
            Button { startEdit(item) } label: { Label("Edit", systemImage: "pencil") }
            if checklist.reorder {
                Button { move(item, by: -1) } label: { Label("Move up", systemImage: "arrow.up") }.disabled(item.id == items.first?.id)
                Button { move(item, by: 1) } label: { Label("Move down", systemImage: "arrow.down") }.disabled(item.id == items.last?.id)
            }
            Button(role: .destructive) { delete(item) } label: { Label("Delete", systemImage: "trash") }
            Section { RefMenuItems(TodoText.refs(item.link, in: TodoText.attributed(item.text, model: model))) }
        }
        .accessibilityElement(children: .combine)
        .accessibilityAction(named: item.done ? "Not done" : "Done") { tick(item) }
        .accessibilityAction(named: "Delete") { delete(item) }
        #if os(iOS)
        .modifier(SwipeToDone(on: enabled && editing != item.id, tint: Tone.needsYou, symbol: "trash") { delete(item) })
        #endif
        #if os(macOS)
        .focusable(editing != item.id)
        .focused($focus, equals: .row(item.id))
        .onKeyPress(keys: [.space, .return, .upArrow, .downArrow, .delete, .deleteForward], phases: .down) { press in
            keys(press, item)
        }
        #endif
        .modifier(Reorder(on: checklist.reorder && enabled, id: item.id) { dragged in place(dragged, before: item) })
    }

    private func addRow(_ placeholder: String) -> some View {
        HStack(spacing: Space.m) {
            Image(systemName: "plus.circle").font(.system(size: 22)).foregroundStyle(.secondary)
                .frame(width: 28, height: 28)
            TextField(placeholder, text: $adding)
                .textFieldStyle(.plain).font(.subheadline)
                .focused($focus, equals: .add)
                .onSubmit(add)
                .submitLabel(.done)
                .accessibilityIdentifier("pane-add-\(id)")
        }
        .padding(.vertical, Space.xs)
    }

    // MARK: inputs, each shown at once

    private func apply(_ input: PaneInput) {
        let now = PaneBlock.Checklist(items: items, add: checklist.add, reorder: checklist.reorder).applying(input)
        withAnimation(.snappy(duration: 0.2)) { pending = (checklist.items, now.items) }
        send(input)
    }

    private func tick(_ item: PaneBlock.Check) {
        apply(.check(block: id, item: item.id, done: !item.done))
    }

    private func add() {
        let text = adding.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return }
        adding = ""
        apply(.add(block: id, text: String(text.prefix(500))))
        focus = .add                                        // the next one
    }

    private func openOrEdit(_ item: PaneBlock.Check, _ shown: AttributedString) {
        if let link = TodoText.link(item.link, in: shown) { openURL(link) } else { startEdit(item) }
    }

    private func startEdit(_ item: PaneBlock.Check) {
        guard enabled else { return }
        draft = item.text
        editing = item.id
        focus = .edit(item.id)
    }

    private func commit(_ item: PaneBlock.Check) {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        editing = nil
        focus = .row(item.id)
        guard !text.isEmpty, text != item.text else { return }
        apply(.editText(block: id, item: item.id, text: String(text.prefix(500))))
    }

    private func delete(_ item: PaneBlock.Check) {
        apply(.delete(block: id, item: item.id))
    }

    /// One place up (-1) or down (1): just before the one above, or just after the one below.
    private func move(_ item: PaneBlock.Check, by step: Int) {
        guard checklist.reorder, let i = items.firstIndex(of: item), items.indices.contains(i + step) else { return }
        let other = items[i + step].id
        apply(step < 0 ? .reorder(block: id, item: item.id, before: other) : .reorder(block: id, item: item.id, after: other))
    }

    /// A row dropped on another: just before it.
    private func place(_ dragged: String, before target: PaneBlock.Check) {
        guard dragged != target.id, items.contains(where: { $0.id == dragged }) else { return }
        apply(.reorder(block: id, item: dragged, before: target.id))
    }

    #if os(macOS)
    private func keys(_ press: KeyPress, _ item: PaneBlock.Check) -> KeyPress.Result {
        let i = items.firstIndex(of: item) ?? 0
        switch press.key {
        case .space: tick(item)
        case .return: startEdit(item)
        case .delete, .deleteForward:
            guard press.modifiers.contains(.command) else { return .ignored }
            let next = items.indices.contains(i + 1) ? items[i + 1].id : i > 0 ? items[i - 1].id : nil
            delete(item)
            focus = next.map(Place.row) ?? (checklist.add != nil ? .add : nil)
        case .upArrow, .downArrow:
            let step = press.key == .upArrow ? -1 : 1
            if press.modifiers.contains(.command) && press.modifiers.contains(.option) {
                move(item, by: step)
                focus = .row(item.id)
            } else if items.indices.contains(i + step) {
                focus = .row(items[i + step].id)
            } else if step > 0, checklist.add != nil {
                focus = .add
            } else {
                return .ignored
            }
        default: return .ignored
        }
        return .handled
    }
    #endif
}

/// A row that drags onto another to go just before it.
private struct Reorder: ViewModifier {
    let on: Bool
    let id: String
    let drop: (String) -> Void

    func body(content: Content) -> some View {
        if on {
            content
                .draggable(id)
                .dropDestination(for: String.self) { ids, _ in
                    guard let first = ids.first else { return false }
                    drop(first)
                    return true
                }
        } else {
            content
        }
    }
}

extension PaneBlock.Checklist {
    /// The list as it is once `input` is done to it, as its owner will do it (today.md's table): ticked or
    /// not, added (a new row, its id `new:` and the text, until the owner names it), edited, moved, deleted.
    /// An input for another block, or a row that isn't here, changes nothing.
    func applying(_ input: PaneInput) -> PaneBlock.Checklist {
        var items = self.items
        switch input {
        case .check(_, let item, let done):
            // ticked where it is: the owner's answer puts it among the done ones
            guard let i = items.firstIndex(where: { $0.id == item }) else { return self }
            items[i] = PaneBlock.Check(id: items[i].id, text: items[i].text, done: done, link: items[i].link)
        case .add(_, let text, let after):
            let new = PaneBlock.Check(id: "new:\(text)", text: text, done: false)
            if let after, let i = items.firstIndex(where: { $0.id == after }) { items.insert(new, at: i + 1) }
            else { items.insert(new, at: (items.lastIndex { !$0.done }).map { $0 + 1 } ?? 0) }      // after the open ones
        case .editText(_, let item, let text):
            guard let i = items.firstIndex(where: { $0.id == item }) else { return self }
            items[i] = PaneBlock.Check(id: items[i].id, text: text, done: items[i].done, link: items[i].link)
        case .reorder(_, let item, let before, let after):
            guard let i = items.firstIndex(where: { $0.id == item }) else { return self }
            let moving = items.remove(at: i)
            if let before, let j = items.firstIndex(where: { $0.id == before }) { items.insert(moving, at: j) }
            else if let after, let j = items.firstIndex(where: { $0.id == after }) { items.insert(moving, at: j + 1) }
            else { items.insert(moving, at: i) }
        case .delete(_, let item):
            items.removeAll { $0.id == item }
        default:
            return self
        }
        return PaneBlock.Checklist(items: items, add: add, reorder: reorder)
    }
}

/// A todo's text drawn as a post's is (James, channel 649 [9103]): a channel's link as its title, a post's as [N], a
/// file's short, and task refs and web links as links. A tap on the text opens the todo's own link, else the first
/// in its text; Edit is in its menu.
@MainActor
enum TodoText {
    static func attributed(_ text: String, model: AppModel?) -> AttributedString {
        MessageText.attributed(text, channel: { model?.knownChannel($0)?.title ?? BoardLinks.channelTitle($0) }, links: model?.linkRules ?? ExtensionLinks.rules)
    }

    /// What a tap on the text opens: the todo's own link, else the first in its text.
    static func link(_ own: String?, in text: AttributedString) -> URL? {
        own.flatMap(URL.init(string:)) ?? text.runs.lazy.compactMap(\.link).first
    }

    /// whether its text has a link of its own to tap
    static func links(in text: AttributedString) -> Bool { text.runs.contains { $0.link != nil } }

    /// what a todo names, for its menu: its own link, then each one in its text (MB-660)
    static func refs(_ own: String?, in text: AttributedString) -> [RefTarget] {
        let mine = own.flatMap(URL.init(string:)).map { [RefTarget("its link", $0, symbol: RefTargets.symbol($0))] } ?? []
        return mine + RefTargets.links(in: text)
    }
}

/// A todo's own link (Todo.link), shown after its words as a link's mark, and opening it.
struct TodoLinkMark: View {
    let url: URL

    var body: some View {
        RefLink(url) {
            Image(systemName: RefTargets.symbol(url) == "safari" ? "arrow.up.right.square" : RefTargets.symbol(url))
                .font(.subheadline).foregroundStyle(Tone.new)
                .frame(minWidth: 22, minHeight: 22)
                .contentShape(Rectangle())
        }
        .accessibilityLabel("Open its link")
        #if os(macOS)
        .help(url.absoluteString)
        #endif
    }
}
