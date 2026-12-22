import SwiftUI

// An extension's answer in a channel (MB-276; patchbay's core 86ce5b4, docs/dev/extensions.md "Slash
// commands and blocks"): `/rota usage` posts from the machine the extension runs on, and its blocks
// draw here natively: text, a chart (chart/v1, as a posted chart is drawn) and buttons that run the
// extension's own commands as the person who taps them. The apps know nothing about any one
// extension: a block they don't know leaves the post's text in its place. Shared with the Mac.

/// Which command answered, who asked, how it's going (`extension` on a post).
struct ExtensionAnswer: Codable, Hashable {
    let id: String
    let name: String?
    let command: String?
    let machine: String?
    let askedBy: String?
    /// running | done | failed
    let status: String
    let error: String?
    /// blocks core left out, and why (for the extension's author)
    let problems: [JSONValue]?
    let tappedBy: String?
    /// given up by whoever ran it, or nobody finished it in time (MB-1190): status stays "failed" for apps before them
    var cancelled: Bool? = nil
    var expired: Bool? = nil
    /// a form verb's card (MB-1190, `/gdrive add aurelio`): the form's id, the account's label, the command as typed
    var form: String? = nil
    var label: String? = nil
    var text: String? = nil
    /// the sign-in it started, once there is one (sgn_N), and how that's going from Linked: waiting | finishing | done | …
    var signIn: String? = nil
    var signInState: String? = nil
    /// done: the account it was stored as
    var account: String? = nil
    /// the job it runs as (job_N), if it has one: what Cancel stops
    var job: String? = nil

    enum CodingKeys: String, CodingKey {
        case id, name, command, machine, status, error, problems, cancelled, expired, form, label, text, account, job
        case askedBy = "asked_by", tappedBy = "tapped_by", signIn = "sign_in", signInState = "sign_in_state"
    }

    var isRunning: Bool { status == "running" }
    /// Something core can stop (loupe, 649 [116122]): a job, a form, or a sign-in. `/add` and the like leave cards
    /// with none of them, which can't be cancelled.
    var cancellable: Bool { isRunning && (job != nil || form != nil || signIn != nil) }
    /// failed, and neither cancelled nor expired
    var failed: Bool { phase == .failed }
    /// "Rota", or its id
    var title: String { name ?? id.capitalized }

    /// How it stands, as its status row says (MB-1190).
    enum Phase: String { case running, done, failed, cancelled, expired }
    var phase: Phase {
        switch status {
        case "running": return .running
        case "done": return .done
        default: return cancelled == true ? .cancelled : expired == true ? .expired : .failed
        }
    }
}

/// One block of an extension's answer (version 1).
enum PostBlock: Hashable {
    static let version = 1

    case text(String)
    /// a chart/v1 spec, as a chart block's
    case chart(JSONValue)
    case actions([Button])

    struct Button: Hashable {
        let title: String
        /// asked before it runs
        let confirm: String?
        /// the extension's command it runs (`linear.open`)
        var command: String? = nil
    }

    init?(_ value: JSONValue) {
        guard case .object(let o) = value, let type = o["type"]?.string else { return nil }
        switch type {
        case "text":
            guard let markdown = o["markdown"]?.string else { return nil }
            self = .text(markdown)
        case "chart":
            guard let spec = o["spec"] else { return nil }
            self = .chart(spec)
        case "actions":
            guard case .array(let list)? = o["buttons"] else { return nil }
            self = .actions(list.compactMap { b in
                guard case .object(let x) = b, let title = x["title"]?.string else { return nil }
                return Button(title: title, confirm: x["confirm"]?.string, command: x["command"]?.string)
            })
        default:
            return nil
        }
    }

    /// The chart to draw, decoded as a chart post's is.
    var spec: ChartSpec? {
        guard case .chart(let raw) = self, let data = try? JSONEncoder().encode(raw) else { return nil }
        return try? JSONDecoder().decode(ChartSpec.self, from: data)
    }
}

// Messages are kept on disk (the channel cache), so a block is Codable, as its JSON.
extension PostBlock: Codable {
    init(from decoder: Decoder) throws {
        guard let block = PostBlock(try JSONValue(from: decoder)) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "not a block this app knows"))
        }
        self = block
    }

    func encode(to encoder: Encoder) throws { try json.encode(to: encoder) }

    var json: JSONValue {
        switch self {
        case .text(let markdown):
            return .object(["type": .string("text"), "markdown": .string(markdown)])
        case .chart(let spec):
            return .object(["type": .string("chart"), "spec": spec])
        case .actions(let buttons):
            return .object(["type": .string("actions"), "buttons": .array(buttons.map { b in
                var o: [String: JSONValue] = ["title": .string(b.title)]
                if let c = b.confirm { o["confirm"] = .string(c) }
                if let c = b.command { o["command"] = .string(c) }
                return .object(o)
            })])
        }
    }
}

/// A post from an extension: its blocks (or, before it has any, its text and chart), whether it's
/// still answering, and what went wrong.
struct ExtensionPostBody: View {
    @Environment(AppModel.self) private var model
    let message: Message
    @State private var asking: (n: Int, button: PostBlock.Button)?
    @State private var tapping: Int?
    @State private var failure: String?
    @State private var actions = CommandCardActions()

    var body: some View {
        if let answer = message.extensionAnswer, answer.form != nil {
            CommandCardView(message: message, answer: answer)      // a form verb's card: it says what the text does (MB-1190)
        } else {
            answerBody
        }
    }

    private var answerBody: some View {
        let answer = message.extensionAnswer
        return VStack(alignment: .leading, spacing: Space.s) {
            if let blocks = message.blocks, !blocks.isEmpty {
                ForEach(Array(blocks.enumerated()), id: \.offset) { i, block in
                    switch block {
                    case .text(let markdown):
                        MessageText(text: markdown)
                    case .chart:
                        if let spec = block.spec { ChartCard(spec: spec) }
                    case .actions(let buttons):
                        actions(buttons, first: Self.buttonsBefore(i, in: blocks))
                    }
                }
            } else if let spec = message.chart {
                ChartCard(spec: spec)
            } else if !message.body.isEmpty {
                PostBody(message: message)
            }
            if let answer {
                // how it's going, as a form's card shows it (MB-1190): In progress until it's done, failed or cancelled
                CommandStatusRow(row: CommandCard.answerRow(answer, me: model.me?.handle), what: answer.title,
                                 busy: actions.busy) { _ in Task { await actions.cancel(message.id, model: model) } }
            }
            if let failure = failure ?? actions.problem {
                Text(failure).font(.caption).foregroundStyle(Tone.needsYou)
            }
            if let by = answer?.tappedBy, answer?.isRunning == false {
                Text(PeopleLinks.linked("Updated by @\(by)", [("@\(by)", by)])).font(.caption2).foregroundStyle(.tertiary)
            }
            if let problems = answer?.problems, !problems.isEmpty {
                Text("\(problems.count) block\(problems.count == 1 ? "" : "s") couldn't be shown")
                    .font(.caption2).foregroundStyle(.tertiary)
                    .help(problems.map(Self.describe).joined(separator: "\n"))
            }
        }
        .confirmationDialog(asking?.button.confirm ?? "", isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }),
                            titleVisibility: .visible) {
            if let asking { Button(asking.button.title) { tap(asking.n, asking.button) } }
            Button("Cancel", role: .cancel) {}
        }
    }

    private func actions(_ buttons: [PostBlock.Button], first: Int) -> some View {
        FlowRow(spacing: Space.s) {
            ForEach(Array(buttons.enumerated()), id: \.offset) { j, button in
                let n = first + j
                Button {
                    if button.confirm != nil { asking = (n, button) } else { tap(n, button) }
                } label: {
                    HStack(spacing: Space.xs) {
                        if tapping == n { MarkLoader().controlSize(.small) }
                        Text(button.title)
                    }
                }
                .buttonStyle(.bordered)
                .disabled(tapping != nil || message.extensionAnswer?.isRunning == true)
                .accessibilityIdentifier("extension-button-\(n)")
            }
        }
    }

    /// A button's number: every actions block's buttons, counted in order (core's n).
    static func buttonsBefore(_ index: Int, in blocks: [PostBlock]) -> Int {
        var n = 0
        for block in blocks.prefix(index) { if case .actions(let b) = block { n += b.count } }
        return n
    }

    private static func describe(_ problem: JSONValue) -> String {
        if let s = problem.string { return s }
        if case .object(let o) = problem { return o.map { "\($0.key): \($0.value.string ?? "")" }.sorted().joined(separator: ", ") }
        return ""
    }

    /// Runs the button as you; the post shows it running at once, and its answer arrives as an edit.
    private func tap(_ n: Int, _ button: PostBlock.Button) {
        guard let api = model.api else { return }
        tapping = n
        failure = nil
        Task {
            do {
                let running = try await api.tapAction(message: message.id, n: n)
                model.showEdited(running)
            } catch {
                failure = LoadFailure.line("Couldn't run that", error)
            }
            tapping = nil
        }
    }
}

extension AppModel {
    /// A post that changed, shown in its channel as an edit is (an extension's button just ran).
    func showEdited(_ m: Message) {
        let channel = m.channelId
        var list = edited[channel] ?? []
        list.removeAll { $0.id == m.id }
        list.append(m)
        edited[channel] = Array(list.suffix(LivePosts.keep))
    }
}

// MARK: - components: blocks version 2 in any post

/// A post's components (James, channel 649 [16405]): blocks version 2's display blocks (docs/dev/panes.md), drawn under
/// its text with the panes' renderer, in the post's width. The text stays the summary that previews, notifications,
/// search and agents read. Nobody answers a tap on a post, so only links open: rows and tables send no `tap`, a list
/// asks for no more, and the blocks only panes use (tabs, checklists, buttons, forms, credentials, waterfalls) are drawn as
/// `empty` naming their type, as a type the app doesn't know is. Core refuses those, so they'd come from elsewhere.
struct PostComponents: Hashable {
    static let version = 2
    /// a list with no `limit` shows this many, then "Show all N"
    static let listLimit = 10

    /// as core sent them: what the channel cache keeps
    let raw: JSONValue
    let blocks: [PaneBlock]
    /// blocks left out, and why
    let problems: [String]

    init(_ raw: JSONValue) {
        self.raw = raw
        let read = PaneBlocks.decode(raw)
        blocks = read.blocks.map(Self.inPost)
        problems = read.problems
    }

    static func == (a: Self, b: Self) -> Bool { a.raw == b.raw }
    func hash(into hasher: inout Hasher) { hasher.combine(raw) }

    /// A block as a post draws it: no taps or swipes but links, a long list folded, a pane's own blocks named.
    static func inPost(_ block: PaneBlock) -> PaneBlock {
        let kind: PaneBlock.Kind
        switch block.kind {
        case .stack(let children, let axis, let gap):
            kind = .stack(children: children.map(inPost), axis: axis, gap: gap)
        case .table(let columns, let rows, _):
            kind = .table(columns: columns, rows: rows, tap: false)
        case .list(let items, _, _, let limit, let style, let page):
            kind = .list(items: items.map { var item = $0; item.swipe = []; return item }, tap: false, more: false,
                         limit: limit ?? (items.count > listLimit ? listLimit : nil), style: style, page: limit == nil ? nil : page)
        case .tabs, .checklist, .actions, .form, .credential, .waterfall, .traces:
            kind = .empty(title: "Can't show this in a post", note: "“\(block.type)” blocks work in panes.")
        default:
            kind = block.kind
        }
        return PaneBlock(id: block.id, type: block.type, kind: kind)
    }
}

// Kept with the post in the channel cache, as core sent it.
extension PostComponents: Codable {
    init(from decoder: Decoder) throws { self.init(try JSONValue(from: decoder)) }
    func encode(to encoder: Encoder) throws { try raw.encode(to: encoder) }
}

/// A post's components, under its text.
struct PostComponentsView: View {
    let components: PostComponents
    /// the post they're in, whose z opens their folded files (MB-685)
    var post: Int? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            ForEach(components.blocks) { PaneBlockView(block: $0) }
            if !components.problems.isEmpty { PaneProblems(problems: components.problems) }
        }
        .environment(\.paneInPost, true)
        .environment(\.panePost, post)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
