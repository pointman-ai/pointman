import SwiftUI

// A board pane's card in full (James, 5179 [6062]: "our view nonetheless allowing full control of the remote
// boards"; the inputs are patchbay's, [6065]): opening it sends `open {item}`, and its description, comments
// and sub-issues fill in as the node's patch lands. Every field is the tool's: a change goes out as
// `edit {item, fields}`, shows at once, and settles where the tool puts it, or goes back with its reason.
// A comment is `comment {item, body}`, a new card `create {fields}`. All of it by keyboard, with Linear's
// own keys where it has them: S state, A owner, P priority, L labels, D date, E estimate, Y sprint, T title,
// B description, M comment, Esc to put it away. Shared with the Mac.

/// Which of a card's fields a picker is open for.
enum PaneCardPick: String, Identifiable {
    case state, owner, priority, labels, date, estimate, sprint
    var id: String { rawValue }
}

struct PaneCardView: View {
    @Environment(\.openURL) private var openURL
    let source: PaneBoardSource
    let id: String
    let close: () -> Void
    @State private var title = ""
    @State private var editingBody = false
    @State private var bodyText = ""
    @State private var reply = ""
    @State private var picking: PaneCardPick?
    @State private var parent = ""
    /// the detail was asked for a while ago and hasn't come: the extension doesn't send it (yet)
    @State private var waited = false
    @FocusState private var focus: Focus?

    enum Focus: Hashable { case card, title, body, comment, parent }

    private var board: PaneBoard? { source.board }
    private var item: BoardV1.Item? { board?.items.first { $0.id == id } }
    private var detail: PaneBoard.Detail? { board?.details[id] }

    private func string(_ name: String) -> String? { source.field(id, name)?.string }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: Space.m) {
                header
                TextField("Title", text: $title, axis: .vertical)
                    .font(.title3.weight(.semibold))
                    .textFieldStyle(.plain)
                    .focused($focus, equals: .title)
                    .onSubmit(saveTitle)
                    .onKeyPress(.escape) { saveTitle(); focus = .card; return .handled }
                    .accessibilityIdentifier("card-title")
                fields
                Divider()
                description
                if let children = detail?.children, !children.isEmpty { subIssues(children) }
                Divider()
                comments
            }
            .padding(Space.l)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .focusable()
        .focusEffectDisabled()
        .focused($focus, equals: .card)
        .onKeyPress(phases: .down) { press in keys(press) }
        .onAppear {
            title = string("title") ?? item?.title ?? ""
            parent = string("parent") ?? ""
            focus = .card
        }
        .onChange(of: string("title")) { _, now in if focus != .title { title = now ?? "" } }
        .onChange(of: string("parent")) { _, now in if focus != .parent { parent = now ?? "" } }
        .sheet(item: $picking) { pick in
            PaneCardPicker(source: source, id: id, pick: pick) { picking = nil; focus = .card }
        }
        .task(id: id) {
            waited = false
            try? await Task.sleep(for: .seconds(8))
            waited = true
        }
    }

    // MARK: keys

    private func keys(_ press: KeyPress) -> KeyPress.Result {
        guard focus == .card, press.modifiers.subtracting(.shift).isEmpty else { return .ignored }
        if press.key == .escape { close(); return .handled }
        switch press.characters.lowercased() {
        case "s": picking = .state
        case "a": picking = .owner
        case "p": picking = .priority
        case "l": picking = .labels
        case "d": picking = .date
        case "e": picking = .estimate
        case "y": picking = .sprint
        case "t": focus = .title
        case "b": startBody()
        case "m": focus = .comment
        default: return .ignored
        }
        return .handled
    }

    // MARK: header and fields

    private var header: some View {
        HStack(spacing: Space.s) {
            if let ref = item?.ref { Text(ref).font(.callout.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary) }
            if let kind = item?.kind { KindMark(kind: kind) }
            Spacer()
            if let url = detail?.url ?? item?.linkStrings.first.flatMap(URL.init(string:)) {
                Button { openURL(url) } label: {
                    Label("Open in \(PaneBoardSource.toolName(board?.project.leadingTool))", systemImage: "arrow.up.right.square")
                }
                .buttonStyle(.borderless)
            }
            Button(action: close) { Image(systemName: "xmark.circle.fill").font(.title3).foregroundStyle(.secondary) }
                .buttonStyle(.plain)
                .help("Put the card away (Esc)")
                .accessibilityLabel("Put the card away")
        }
    }

    private var fields: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            row("State", key: "S", pick: .state) {
                if let item { StateChip(state: item.state, column: ProjectColumn(rawValue: item.category)) }
            }
            row("Owner", key: "A", pick: .owner) {
                if let handle = string("owner"), let p = board?.person(handle) {
                    HStack(spacing: 6) { PersonAvatar(person: p, size: 18); Text(p.name) }
                } else if let handle = string("owner") {
                    Text(handle)
                } else {
                    Text("No one").foregroundStyle(.secondary)
                }
            }
            row("Priority", key: "P", pick: .priority) {
                Text(PaneCardPicker.priorityTitle(string("priority"))).foregroundStyle(string("priority") == nil ? .secondary : .primary)
            }
            row("Labels", key: "L", pick: .labels) {
                let names = source.field(id, "labels").map(PaneCardPicker.names) ?? detail?.labels ?? []
                if names.isEmpty { Text("None").foregroundStyle(.secondary) } else { labelChips(names) }
            }
            row("Due", key: "D", pick: .date) {
                Text(string("target") ?? "No date").foregroundStyle(string("target") == nil ? .secondary : .primary)
            }
            row("Estimate", key: "E", pick: .estimate) {
                let e = source.field(id, "estimate")?.double
                Text(e.map(Self.estimate) ?? "None").foregroundStyle(e == nil ? .secondary : .primary)
            }
            if !(board?.sprints.isEmpty ?? true) {
                row("Sprint", key: "Y", pick: .sprint) {
                    let s = string("sprint")
                    Text(board?.sprints.first { $0.id == s }?.name ?? s ?? "None").foregroundStyle(s == nil ? .secondary : .primary)
                }
            }
            HStack(spacing: Space.s) {
                Text("Parent").font(.callout).foregroundStyle(.secondary).frame(width: 84, alignment: .leading)
                TextField("A ref, like ALA-1767", text: $parent)
                    .textFieldStyle(.plain)
                    .focused($focus, equals: .parent)
                    .onSubmit {
                        let ref = parent.trimmingCharacters(in: .whitespaces).uppercased()
                        source.edit(id, "parent", ref.isEmpty ? .null : .string(ref))
                        focus = .card
                    }
                    .onKeyPress(.escape) { parent = string("parent") ?? ""; focus = .card; return .handled }
            }
            if let created = detail?.createdAt {
                Text("Made \(created.prefix(10))" + (detail?.updatedAt.map { " · changed \($0.prefix(10))" } ?? ""))
                    .font(.caption).foregroundStyle(.tertiary)
            }
        }
    }

    private func row<V: View>(_ name: String, key: String, pick: PaneCardPick, @ViewBuilder value: () -> V) -> some View {
        Button { picking = pick } label: {
            HStack(spacing: Space.s) {
                Text(name).font(.callout).foregroundStyle(.secondary).frame(width: 84, alignment: .leading)
                value().font(.callout)
                Spacer(minLength: Space.s)
                Text(key).font(.caption2.monospaced().weight(.semibold)).foregroundStyle(.tertiary)
                    .frame(width: 18, height: 18)
                    .background(RoundedRectangle(cornerRadius: 4).fill(Color.primary.opacity(0.06)))
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!source.takesInput)
        .accessibilityIdentifier("card-field-\(pick.rawValue)")
    }

    private func labelChips(_ names: [String]) -> some View {
        HStack(spacing: 4) {
            ForEach(names, id: \.self) { name in
                let color = board?.labels.first { $0.name == name }?.color.flatMap(Color.init(hex:)) ?? .secondary
                Text(name).font(.caption)
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(color.opacity(0.18), in: Capsule())
                    .overlay(Capsule().strokeBorder(color.opacity(0.5)))
            }
        }
    }

    // MARK: description

    private var description: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            HStack {
                Text("Description").font(.headline)
                Spacer()
                if editingBody {
                    Button("Cancel") { editingBody = false; focus = .card }.keyboardShortcut(.cancelAction)
                    Button("Save", action: saveBody).keyboardShortcut(.return, modifiers: .command)
                } else {
                    Button("Edit (B)", action: startBody).disabled(!source.takesInput)
                }
            }
            if editingBody {
                TextEditor(text: $bodyText)
                    .font(.body)
                    .frame(minHeight: 140)
                    .focused($focus, equals: .body)
                    .scrollContentBackground(.hidden)
                    .padding(6)
                    .background(RoundedRectangle(cornerRadius: Radius.control).fill(Color.primary.opacity(0.05)))
                Text("⌘Return saves it to \(PaneBoardSource.toolName(board?.project.leadingTool)), Esc puts it back.")
                    .font(.caption).foregroundStyle(.tertiary)
            } else if let text = string("body") ?? detail?.body, !text.isEmpty {
                Text((try? AttributedString(markdown: text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(text))
                    .textSelection(.enabled)
            } else if detail?.body == nil && detail?.comments == nil && !waited {
                HStack(spacing: 6) { MarkLoader().controlSize(.small); Text("Asking \(PaneBoardSource.toolName(board?.project.leadingTool))…") }
                    .font(.callout).foregroundStyle(.secondary)
            } else if detail?.body == nil && detail?.comments == nil {
                Text("\(PaneBoardSource.toolName(board?.project.leadingTool)) didn't send this card's description.")
                    .font(.callout).foregroundStyle(.secondary)
            } else {
                Text("No description").foregroundStyle(.secondary)
            }
        }
    }

    private func startBody() {
        guard source.takesInput else { return }
        bodyText = string("body") ?? detail?.body ?? ""
        editingBody = true
        focus = .body
    }

    private func saveBody() {
        source.edit(id, "body", .string(bodyText))
        editingBody = false
        focus = .card
    }

    private func saveTitle() {
        let t = title.trimmingCharacters(in: .whitespacesAndNewlines)
        if !t.isEmpty, t != (string("title") ?? item?.title) { source.edit(id, "title", .string(t)) }
    }

    private func subIssues(_ refs: [String]) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Sub-issues").font(.headline)
            ForEach(refs, id: \.self) { ref in
                let child = board?.items.first { $0.ref == ref }
                Button { if let child { source.open(child.id) } } label: {
                    HStack(spacing: 6) {
                        Text(ref).font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                        Text(child?.title ?? "").font(.callout).lineLimit(1)
                    }
                }
                .buttonStyle(.plain)
                .disabled(child == nil)
            }
        }
    }

    // MARK: comments

    private var comments: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text("Comments").font(.headline)
            ForEach(Array((detail?.comments ?? []).enumerated()), id: \.offset) { _, c in
                comment(author: c.author, body: c.body, at: c.at, sending: false)
            }
            ForEach(Array(source.saying(on: id).enumerated()), id: \.offset) { _, body in
                comment(author: nil, body: body, at: nil, sending: true)
            }
            if detail?.comments?.isEmpty ?? false, source.saying(on: id).isEmpty {
                Text("No comments yet").font(.callout).foregroundStyle(.secondary)
            }
            HStack(alignment: .bottom, spacing: Space.s) {
                TextField("Comment in \(PaneBoardSource.toolName(board?.project.leadingTool)) (M)", text: $reply, axis: .vertical)
                    .lineLimit(1...6)
                    .textFieldStyle(.plain)
                    .padding(8)
                    .background(RoundedRectangle(cornerRadius: Radius.control).fill(Color.primary.opacity(0.05)))
                    .focused($focus, equals: .comment)
                    .onKeyPress(.return, phases: .down) { press in
                        guard press.modifiers.contains(.command) else { return .ignored }
                        send()
                        return .handled
                    }
                    .onKeyPress(.escape) { focus = .card; return .handled }
                    .accessibilityIdentifier("card-comment")
                Button("Send", action: send)
                    .disabled(reply.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !source.takesInput)
                    .help("Send (⌘Return)")
            }
        }
    }

    private func comment(author: String?, body: String, at: String?, sending: Bool) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                if let p = board?.person(author) { PersonAvatar(person: p, size: 18) }
                Text(sending ? "You" : board?.person(author)?.name ?? author ?? "Someone").font(.callout.weight(.semibold))
                if let at { Text(at.prefix(16).replacingOccurrences(of: "T", with: " ")).font(.caption).foregroundStyle(.tertiary) }
                if sending { Text("Sending…").font(.caption).foregroundStyle(.tertiary) }
            }
            Text((try? AttributedString(markdown: body, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(body))
                .font(.callout)
                .textSelection(.enabled)
        }
        .opacity(sending ? 0.6 : 1)
    }

    private func send() {
        source.comment(id, reply)
        reply = ""
    }
}

/// A card's field picked by keyboard (KeyPicker): its state, owner, priority, labels (several), due date,
/// estimate or sprint. Return picks, Esc goes back to the card.
extension PaneCardView {
    /// An item's estimate as its card shows it: a whole number without its ".0", else as it is (Int() of an
    /// estimate of 1e19 an extension sent trapped; iobugs, thread 7376).
    static func estimate(_ e: Double) -> String { Int(exactly: e).map(String.init) ?? String(e) }
}

struct PaneCardPicker: View {
    let source: PaneBoardSource
    let id: String
    let pick: PaneCardPick
    let done: () -> Void
    @State private var chosen: Set<String> = []

    static let priorities: [(value: String?, title: String)] = [("urgent", "Urgent"), ("high", "High"), ("normal", "Normal"),
                                                                  ("low", "Low"), (nil, "No priority")]

    static func priorityTitle(_ value: String?) -> String {
        priorities.first { $0.value == value }?.title ?? value?.capitalized ?? "No priority"
    }

    static func names(_ v: JSONValue) -> [String] {
        if case .array(let a) = v { return a.compactMap(\.string) }
        return []
    }

    private var board: PaneBoard? { source.board }

    var body: some View {
        VStack(spacing: Space.m) {
            KeyPicker(title: title, prompt: prompt, rows: rows, typed: typed, pick: { r, typed in choose(r, typed: typed) }, back: done)
            if pick == .labels {
                Text("Return ticks a label; Done (or Esc) sends them.").font(.caption).foregroundStyle(.tertiary)
            }
        }
        .padding(Space.l)
        #if os(macOS)
        .frame(minWidth: 380, minHeight: 360)
        #endif
        .onAppear {
            if pick == .labels { chosen = Set(source.field(id, "labels").map(Self.names) ?? board?.details[id]?.labels ?? []) }
        }
    }

    private var title: String {
        switch pick {
        case .state: "State"
        case .owner: "Owner"
        case .priority: "Priority"
        case .labels: "Labels"
        case .date: "Due date"
        case .estimate: "Estimate"
        case .sprint: "Sprint"
        }
    }

    private var prompt: String {
        switch pick {
        case .date: "Type a date, like 2026-10-15"
        case .estimate: "Type a number"
        default: "Find one"
        }
    }

    private var rows: [KeyPick] {
        guard let board else { return [] }
        switch pick {
        case .state:
            return board.states.map { KeyPick(id: $0.name, title: $0.name, detail: ProjectColumn(rawValue: $0.category)?.title) }
        case .owner:
            return board.people.map { KeyPick(id: $0.handle, title: $0.name, also: $0.handle) }
                + [KeyPick(id: "-", title: "No one", mark: .symbol("person.slash"))]
        case .priority:
            return Self.priorities.map { KeyPick(id: $0.value ?? "-", title: $0.title) }
        case .labels:
            return board.labels.map { KeyPick(id: $0.name, title: $0.name, mark: .symbol(chosen.contains($0.name) ? "checkmark.circle.fill" : "circle")) }
                + [KeyPick(id: "+done", title: "Done", mark: .symbol("return"), action: true)]
        case .date:
            let day = DateFormatter()
            day.dateFormat = "yyyy-MM-dd"
            let cal = Calendar.current, now = Date()
            func d(_ days: Int) -> String { day.string(from: cal.date(byAdding: .day, value: days, to: now) ?? now) }
            return [KeyPick(id: d(0), title: "Today", detail: d(0)), KeyPick(id: d(1), title: "Tomorrow", detail: d(1)),
                    KeyPick(id: d(7), title: "In a week", detail: d(7)), KeyPick(id: d(14), title: "In two weeks", detail: d(14)),
                    KeyPick(id: "-", title: "No date", mark: .symbol("calendar.badge.minus"))]
        case .estimate:
            return [1, 2, 3, 5, 8].map { KeyPick(id: String($0), title: String($0)) } + [KeyPick(id: "-", title: "None")]
        case .sprint:
            return board.sprints.map { KeyPick(id: $0.id, title: $0.name) } + [KeyPick(id: "-", title: "None")]
        }
    }

    /// a date or a number typed: a row of its own
    private func typed(_ text: String) -> [KeyPick] {
        let t = text.trimmingCharacters(in: .whitespaces)
        switch pick {
        case .date where t.range(of: #"^\d{4}-\d{2}-\d{2}$"#, options: .regularExpression) != nil:
            return [KeyPick(id: t, title: "Due \(t)", mark: .symbol("calendar"))]
        case .estimate where Double(t) != nil:
            return [KeyPick(id: t, title: "Estimate \(t)", mark: .symbol("number"))]
        default:
            return []
        }
    }

    private func choose(_ r: KeyPick, typed: String) {
        switch pick {
        case .state:
            if let s = board?.states.first(where: { $0.name == r.id }) {
                source.move(id, to: BoardTarget(title: s.name, to: s.name))
            }
        case .owner:
            source.edit(id, "owner", r.id == "-" ? .null : .string(r.id))
        case .priority:
            source.edit(id, "priority", r.id == "-" ? .string("none") : .string(r.id))
        case .labels:
            if r.id == "+done" {
                source.edit(id, "labels", .array(chosen.sorted().map(JSONValue.string)))
                break
            }
            if chosen.contains(r.id) { chosen.remove(r.id) } else { chosen.insert(r.id) }
            return                                                  // stays open: tick another
        case .date:
            source.edit(id, "target", r.id == "-" ? .null : .string(r.id))
        case .estimate:
            source.edit(id, "estimate", r.id == "-" ? .null : (Double(r.id).map(JSONValue.number) ?? .null))
        case .sprint:
            source.edit(id, "sprint", r.id == "-" ? .null : .string(r.id))
        }
        done()
    }
}

/// A new card in a column: its title, Return makes it in the tool, Esc puts it away.
struct PaneNewCard: View {
    let source: PaneBoardSource
    let column: ProjectColumn
    let done: () -> Void
    @State private var title = ""
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            Text("New card in \(column.title)").font(.headline)
            TextField("Title", text: $title, axis: .vertical)
                .lineLimit(1...4)
                .textFieldStyle(.roundedBorder)
                .focused($focused)
                .onSubmit(make)
                .onKeyPress(.escape) { done(); return .handled }
                .accessibilityIdentifier("board-new-title")
            Text("Return makes it in \(PaneBoardSource.toolName(source.board?.project.leadingTool)); open it to fill in the rest.")
                .font(.caption).foregroundStyle(.tertiary)
            HStack {
                Spacer()
                Button("Cancel", action: done).keyboardShortcut(.cancelAction)
                Button("Make it", action: make).keyboardShortcut(.defaultAction)
                    .disabled(title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .padding(Space.l)
        #if os(macOS)
        .frame(minWidth: 380)
        #endif
        .onAppear { focused = true }
    }

    private func make() {
        source.create(title, in: column)
        done()
    }
}

extension Color {
    /// `#rrggbb` (a tool's label colour)
    init?(hex: String) {
        var s = hex.trimmingCharacters(in: .whitespaces)
        if s.hasPrefix("#") { s.removeFirst() }
        guard s.count == 6, let n = UInt32(s, radix: 16) else { return nil }
        self.init(red: Double((n >> 16) & 0xFF) / 255, green: Double((n >> 8) & 0xFF) / 255, blue: Double(n & 0xFF) / 255)
    }
}
