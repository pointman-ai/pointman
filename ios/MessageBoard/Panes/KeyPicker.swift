import SwiftUI

// Pickers driven by the keyboard (James, 5179 [5994]: "always allow everything to be driven by the
// keyboard"): type to narrow the list, ↑/↓ to move, Return to pick, Esc to clear what's typed and then
// to back out, and the first nine rows' numbers while nothing's typed. A click or a tap works as before.
// Every panel picker uses it: "What goes here?", which project, Add a project board, open a terminal.
// Shared with the Mac.

/// One row of a KeyPicker.
struct KeyPick: Identifiable, Hashable {
    enum Mark: Hashable {
        case symbol(String)
        /// a project's key, in its colour (ProjectKey)
        case key(String)
    }

    let id: String
    let title: String
    var detail: String? = nil
    var mark: Mark? = nil
    /// what typing also matches besides the title (a key, a machine)
    var also: String = ""
    /// why it can't be picked now (shown greyed, with this beside it, and skipped by ↑/↓)
    var unavailable: String? = nil
    /// an action rather than a thing (Add a project board): in the accent colour
    var action = false
    /// the thing it names (a task, a project): its menu opens it without picking it, or copies its link (MB-660)
    var link: URL? = nil
    /// the title gives way last: its detail shortens first (a task's reason or state)
    var titleFirst = false
}

enum KeyPicks {
    /// A row's link opened from a picker's sheet, the sheet already put away. On iOS the pickers' sheets hang off the
    /// window's root, outside RootView's openURL, so the board's links go to the app's routes from here, as the
    /// references picker's do (ProjectItem.swift).
    @MainActor static func open(_ url: URL, model: AppModel, openURL: OpenURLAction, closeCardSheet: (() -> Void)? = nil) {
        #if os(iOS)
        guard let route = AppModel.route(for: url) else { return openURL(url) }
        closeCardSheet?()
        model.openLink(route)
        #else
        openURL(url)
        #endif
    }

    /// How well a row matches what's typed: its title's start, a word's start, anywhere; nil when not at all.
    static func score(_ pick: KeyPick, _ query: String) -> Int? {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        if q.isEmpty { return 0 }
        func s(_ text: String) -> Int? {
            let t = text.lowercased()
            if t.hasPrefix(q) { return 3 }
            if t.split(whereSeparator: { !$0.isLetter && !$0.isNumber }).contains(where: { $0.hasPrefix(q) }) { return 2 }
            return t.contains(q) ? 1 : nil
        }
        return [s(pick.title), s(pick.also), pick.detail.flatMap(s)].compactMap { $0 }.max()
    }

    /// The rows for what's typed, best first (the list's own order among equals); actions stay last.
    static func filtered(_ rows: [KeyPick], _ query: String) -> [KeyPick] {
        if query.trimmingCharacters(in: .whitespaces).isEmpty { return rows }
        let scored = rows.enumerated().compactMap { i, r in score(r, query).map { (r, $0, i) } }
        return scored.sorted { a, b in
            if a.0.action != b.0.action { return !a.0.action }
            return (a.1, -a.2) > (b.1, -b.2)
        }.map(\.0)
    }

    /// The next row ↑/↓ lands on from `from`, skipping ones that can't be picked; nil when there's none.
    static func step(_ rows: [KeyPick], from: Int, by: Int) -> Int? {
        var i = from
        for _ in rows.indices {
            i += by
            guard rows.indices.contains(i) else { return nil }
            if rows[i].unavailable == nil { return i }
        }
        return nil
    }
}

/// Each numbered picker's numbers, by the panel it's in, for the Mac's key monitor (PanelKeys): a digit pressed while
/// that panel has the keys picks its row, whether or not the picker's field has the caret. Left to the field, a digit
/// did nothing: with the caret elsewhere in the panel nothing heard it, and in the field it wasn't a key SwiftUI's
/// onKeyPress hears (James, channel 1018 [6652], [9944]). Each with the picker that set it: when a panel swaps one picker
/// for another (What goes here? → Terminal), the old one's onDisappear runs after the new one has set its numbers, and
/// cleared them, so 1 to 9 did nothing there until the panel was left and entered again (James, channel 1018 [16781]).
@MainActor
enum KeyPickerNumbers {
    static var pickers: [UUID: (picker: UUID, pick: (Int) -> Bool)] = [:]
}

struct KeyPicker: View {
    let title: String?
    /// the field's words while it's empty
    let prompt: String
    let rows: [KeyPick]
    /// the first nine rows show their numbers, which pick them while nothing's typed
    var numbered = false
    /// it takes the keys when this turns true (its panel got the focus), and when it shows with it true
    var focusWhen = true
    /// rows made from what's typed, before the ones it matches (a folder to open a terminal in)
    var typed: ((String) -> [KeyPick])? = nil
    /// the row Return picks while nothing's typed or moved to (else the first that can be picked)
    var preferred: String? = nil
    let pick: (KeyPick, String) -> Void
    /// Esc with nothing typed
    var back: (() -> Void)? = nil
    /// the panel it's in, whose keys its numbers take (KeyPickerNumbers)
    var numbersIn: UUID? = nil
    /// opens a row's link from its menu (its sheet put away first: KeyPicks.open); nil: its menu only copies the link
    var open: ((URL) -> Void)? = nil
    /// told what's typed as it changes, for a picker that searches elsewhere (`typed` shows what it found)
    var onQuery: ((String) -> Void)? = nil
    /// what's typed when it shows (the renders'), as if it were typed
    var startWith = ""

    @State private var query = ""
    @State private var highlighted: String?
    @FocusState private var focused: Bool
    /// this picker, in KeyPickerNumbers
    @State private var token = UUID()
    @Environment(\.dynamicTypeSize) private var typeSize

    #if os(macOS)
    private static let rowHeight: CGFloat = 30
    #else
    private static let rowHeight: CGFloat = 44
    #endif

    /// the rows made from what's typed, then the rows it matches
    private var shown: [KeyPick] {
        (typed?(query) ?? []) + KeyPicks.filtered(rows, query)
    }

    /// the highlighted row: the one moved to, while it's shown, else the first thing that can be picked. An
    /// action (Add, New) is never where Return lands unless moved to or typed for: Return with only that left
    /// does nothing (James, 5179 [6036]: it made a new project when he meant Linear's)
    private var current: KeyPick? {
        let list = shown
        if let id = highlighted, let r = list.first(where: { $0.id == id }), r.unavailable == nil { return r }
        if query.isEmpty, let id = preferred, let r = list.first(where: { $0.id == id }), r.unavailable == nil { return r }
        if let r = list.first(where: { $0.unavailable == nil && !$0.action }) { return r }
        return query.isEmpty ? nil : list.first { $0.unavailable == nil }
    }

    var body: some View {
        VStack(spacing: Space.m) {
            if let title { Text(title).font(.headline) }
            // as tall as its rows, up to 460, and never more than its panel leaves it: held at its full height
            // (fixedSize), it ran past a short panel's edge, under the panel below at 150% (macaudit, channel 9175)
            UpTo(most: 460, withinOffer: true) { VStack(spacing: Space.xs) {
                field
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(spacing: Space.xs) {
                            ForEach(Array(shown.enumerated()), id: \.element.id) { i, r in
                                row(r, number: numbered && query.isEmpty && i < 9 ? i + 1 : nil).id(r.id)
                            }
                        }
                    }
                    .scrollBounceBehavior(.basedOnSize)
                    .onChange(of: current?.id) { _, id in
                        if let id { withAnimation(.snappy(duration: 0.15)) { proxy.scrollTo(id, anchor: nil) } }
                    }
                }
            } }
            // wider at accessibility sizes, where 320 pt left a title ~170 pt beside the number and icon and broke "Terminal" (GTM-27)
            .frame(maxWidth: typeSize.isAccessibilitySize ? 640 : 320)
        }
        .onAppear {
            if focusWhen { focused = true }
            if !startWith.isEmpty, query.isEmpty { query = startWith }
        }
        // and again once it's in the window: shown in place of another picker in its panel (What goes here? →
        // Terminal), it appeared while the old one's field still had the keys, and with the panel focused all along
        // nothing else asked again, so ↑/↓ and Return went nowhere (James, channel 1018 [16781])
        .task {
            await Task.yield()
            if focusWhen, !focused { focused = true }
        }
        .onChange(of: focusWhen) { _, now in if now { focused = true } }
        .onChange(of: query) { _, now in highlighted = nil; onQuery?(now) }
        // again as its rows change (a terminal's machines come in later): what's kept is this picker as it was then
        .onChange(of: rows.map { "\($0.id) \($0.unavailable ?? "")" }, initial: true) { _, _ in
            if let numbersIn { KeyPickerNumbers.pickers[numbersIn] = (token, pickNumber) }
        }
        .onDisappear {
            if let numbersIn, KeyPickerNumbers.pickers[numbersIn]?.picker == token { KeyPickerNumbers.pickers[numbersIn] = nil }
        }
    }

    /// Row n (1 to 9, as its badge shows) picked, while nothing's typed: false if there's no such row to pick.
    private func pickNumber(_ n: Int) -> Bool {
        let list = shown
        guard numbered, query.isEmpty, n >= 1, n <= min(9, list.count), list[n - 1].unavailable == nil else { return false }
        pick(list[n - 1], "")
        return true
    }

    private var field: some View {
        HStack(spacing: Space.s) {
            Image(systemName: "magnifyingglass").foregroundStyle(.tertiary)
            TextField(prompt, text: $query)
                .textFieldStyle(.plain)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .focused($focused)
                .onSubmit { if let r = current { pick(r, query) } }
                .onKeyPress(.downArrow) { move(1) }
                .onKeyPress(.upArrow) { move(-1) }
                .onKeyPress(.escape) {
                    if !query.isEmpty { query = ""; return .handled }
                    guard let back else { return .ignored }
                    back()
                    return .handled
                }
                .onKeyPress(characters: .decimalDigits, phases: .down) { press in
                    // the rows' numbers, while nothing's typed (a number typed after a letter is typed)
                    guard press.modifiers.isEmpty, let n = Int(press.characters), pickNumber(n) else { return .ignored }
                    return .handled
                }
                .accessibilityIdentifier("key-picker-field")
        }
        .padding(.horizontal, Space.s).frame(height: Self.rowHeight)
        .background(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous).fill(Color.primary.opacity(0.05)))
    }

    private func move(_ by: Int) -> KeyPress.Result {
        let list = shown
        let from = current.flatMap { c in list.firstIndex { $0.id == c.id } } ?? (by > 0 ? -1 : list.count)
        guard let next = KeyPicks.step(list, from: from, by: by) else { return .handled }
        highlighted = list[next].id
        return .handled
    }

    private func row(_ r: KeyPick, number: Int?) -> some View {
        let on = r.id == current?.id
        return Button { if r.unavailable == nil { pick(r, query) } } label: {
            let big = typeSize.isAccessibilitySize
            HStack(spacing: Space.s) {
                // the number and the mark: side by side, and at accessibility sizes one above the other, since a
                // scaled number is wider than the 18 pt it had and sat on top of the icon (GTM-27)
                let badge = number.map { n in
                    Text("\(n)").font(.caption.monospacedDigit().weight(.semibold)).foregroundStyle(.secondary)
                        .padding(.horizontal, big ? 4 : 0)
                        .frame(width: big ? nil : 18, height: big ? nil : 18)       // as it was, and at accessibility sizes as wide as its digits
                        .frame(minWidth: big ? 18 : nil, minHeight: big ? 18 : nil)
                        .background(RoundedRectangle(cornerRadius: 4).fill(Color.primary.opacity(0.08)))
                }
                let mark = Group {
                    switch r.mark {
                    case .symbol(let s)?:
                        if big { Image(systemName: s).frame(minWidth: 18) } else { Image(systemName: s).frame(width: 18) }
                    case .key(let k)?: ProjectKey(key: k, size: 22)
                    case nil: EmptyView()
                    }
                }
                if big && number != nil && r.mark != nil {
                    VStack(spacing: Space.xs) { badge; mark }
                } else {
                    badge
                    mark
                }
                if r.titleFirst, !big, let why = r.unavailable ?? r.detail {
                    // the detail whole beside the title, else whole under it: never cut mid-word
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: Space.s) {
                            Text(r.title).lineLimit(1).fixedSize()
                            Spacer(minLength: Space.s)
                            Text(why).font(.caption).foregroundStyle(.tertiary).lineLimit(1).fixedSize()
                        }
                        VStack(alignment: .leading, spacing: 1) {
                            Text(r.title).lineLimit(1)
                            Text(why).font(.caption).foregroundStyle(.tertiary).lineLimit(1)
                        }
                        .padding(.vertical, 6)                      // two lines need room above and below: ~44 pt
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                } else {
                    if big {
                        // the largest sizes: the title, then its detail under it, each whole words on as many lines as it needs
                        VStack(alignment: .leading, spacing: 1) {
                            Text(r.title).fixedSize(horizontal: false, vertical: true)
                            if let why = r.unavailable ?? r.detail {
                                Text(why).font(.caption).foregroundStyle(.tertiary).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .padding(.vertical, 6).frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        Text(r.title).lineLimit(1)
                        Spacer(minLength: Space.s)
                        if let why = r.unavailable ?? r.detail {
                            Text(why).font(.caption).foregroundStyle(.tertiary).lineLimit(1)
                        }
                    }
                }
            }
            .foregroundStyle(r.action ? AnyShapeStyle(Tone.working) : AnyShapeStyle(.primary))
            .opacity(r.unavailable == nil ? 1 : 0.5)
            .padding(.horizontal, Space.s).frame(minHeight: Self.rowHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous)
            .fill(on ? AnyShapeStyle(Tone.working.opacity(0.22)) : AnyShapeStyle(Color.primary.opacity(r.action ? 0 : 0.05))))
        // the row Return picks: the theme's accent, which (unlike the system's) stays when the window isn't key
        .overlay(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous)
            .strokeBorder(on ? AnyShapeStyle(Tone.working.opacity(0.6)) : AnyShapeStyle(Color.clear), lineWidth: 1))
        #if os(macOS)
        .onHover { inside in if inside, r.unavailable == nil { highlighted = r.id } }
        #endif
        .contextMenu {                                  // what it names, to look at before picking it (MB-660)
            if let link = r.link {
                if let open { Button { open(link) } label: { Label("Open", systemImage: "arrow.up.forward.square") } }
                Button { ChannelMenuItems.copy(link.absoluteString) } label: { Label("Copy Link", systemImage: "link") }
            }
        }
        .disabled(r.unavailable != nil)
        .accessibilityIdentifier("key-pick-\(r.id)")
    }
}
