import SwiftUI

// An extension's answer in a thread (MB-276; patchbay's core 86ce5b4, docs/dev/extensions.md "Slash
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

    enum CodingKeys: String, CodingKey {
        case id, name, command, machine, status, error, problems
        case askedBy = "asked_by", tappedBy = "tapped_by"
    }

    var isRunning: Bool { status == "running" }
    var failed: Bool { status == "failed" }
    /// "Rota", or its id
    var title: String { name ?? id.capitalized }
}

/// One block of an extension's answer (version 1).
enum PostBlock: Hashable {
    static let version = 1

    case text(String)
    /// a chart/v1 spec, as post_chart's
    case chart(JSONValue)
    case actions([Button])

    struct Button: Hashable {
        let title: String
        /// asked before it runs
        let confirm: String?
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
                return Button(title: title, confirm: x["confirm"]?.string)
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

// Messages are kept on disk (the thread cache), so a block is Codable, as its JSON.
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

    var body: some View {
        let answer = message.extensionAnswer
        VStack(alignment: .leading, spacing: Space.s) {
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
            if let answer, answer.isRunning {
                HStack(spacing: Space.s) {
                    ProgressView().controlSize(.small)
                    Text("\(answer.title) is answering…").font(.caption).foregroundStyle(.secondary)
                }
                .accessibilityIdentifier("extension-running")
            }
            if let answer, answer.failed {
                Label(answer.error ?? "\(answer.title) couldn't answer", systemImage: "exclamationmark.triangle.fill")
                    .font(.caption).foregroundStyle(Tone.needsYou)
            }
            if let failure {
                Text(failure).font(.caption).foregroundStyle(Tone.needsYou)
            }
            if let by = answer?.tappedBy, answer?.isRunning == false {
                Text("Updated by @\(by)").font(.caption2).foregroundStyle(.tertiary)
            }
            if let problems = answer?.problems, !problems.isEmpty {
                Text("\(problems.count) block\(problems.count == 1 ? "" : "s") couldn't be shown")
                    .font(.caption2).foregroundStyle(.tertiary)
                    .help(problems.map(Self.describe).joined(separator: "\n"))
            }
        }
        .confirmationDialog(asking?.button.confirm ?? "", isPresented: Binding(get: { asking != nil }, set: { if !$0 { asking = nil } }),
                            titleVisibility: .visible) {
            if let asking { Button(asking.button.title) { tap(asking.n) } }
            Button("Cancel", role: .cancel) {}
        }
    }

    private func actions(_ buttons: [PostBlock.Button], first: Int) -> some View {
        FlowRow(spacing: Space.s) {
            ForEach(Array(buttons.enumerated()), id: \.offset) { j, button in
                let n = first + j
                Button {
                    if button.confirm != nil { asking = (n, button) } else { tap(n) }
                } label: {
                    HStack(spacing: Space.xs) {
                        if tapping == n { ProgressView().controlSize(.small) }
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
    private func tap(_ n: Int) {
        guard let api = model.api else { return }
        tapping = n
        failure = nil
        Task {
            do {
                let running = try await api.tapAction(message: message.id, n: n)
                model.showEdited(running)
            } catch {
                failure = "Couldn't run that: \(error.localizedDescription)"
            }
            tapping = nil
        }
    }
}

extension AppModel {
    /// A post that changed, shown in its thread as an edit is (an extension's button just ran).
    func showEdited(_ m: Message) {
        let thread = m.threadId ?? m.id
        var list = edited[thread] ?? []
        list.removeAll { $0.id == m.id }
        list.append(m)
        edited[thread] = Array(list.suffix(LivePosts.keep))
    }
}
