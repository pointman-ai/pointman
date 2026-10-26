import SwiftUI

// Workflows as references (MB-657; James, thread 22216 [22626]: "workflows … linkable with their current state visualised
// like github links with their state"). A workflow's id (flow_12) or link (pointman://workflow/flow_12, or a run's
// ?run=flowrun_3) reads as a pill, as a GitHub link does: the workflow glyph, its title, and what it is now: On green or
// Off grey, a draft waiting, and how its last run went (✓, ✗, or running). What it is comes in a response's Linked (core's
// half of MB-657), else from the Workflows list, asked again every minute while a pill shows; an older core that sends
// neither still shows the words as written. A pill opens the Workflows panel on its workflow (Route.workflow), a run's
// on its Log. The same chip stands alone in Needs you's cards from a workflow and in the Workflows list's rows.
// Shared with the Mac.

/// What a workflow reference shows: from a Linked's WorkflowSummary or the Workflows list's row.
struct WorkflowLook: Equatable, Sendable {
    /// flow_12; none from a list of an older core
    var id: String?
    /// canary: what the editor and the routes name it by
    var name: String?
    var title: String
    var on: Bool
    /// an agent's draft waits beside the revision that runs
    var draft = false
    /// queued, running, waiting, done or failed; none before its first run
    var lastRun: String?
    var lastRunAt: Double?

    /// only a run's summary said what it is (its workflow's title, not whether it's on): its tint is the link's own
    var runOnly = false

    /// The pill's tint (PillText.color): On green, Off grey; a run's alone, the link's own colour.
    var tone: String { runOnly ? "workflow" : on ? "open" : "off" }

    /// On or Off in a word beside the colour, as every reference's chip says its state (RefChip); a run's alone, none
    var stateWord: String? { runOnly ? nil : on ? "on" : "off" }

    /// The last run's mark: done ✓ green, failed ✗ red, queued or running a spinner, waiting an hourglass.
    var run: Mark? { lastRun.flatMap(Mark.run) }

    /// "on, draft waiting, last run failed": what VoiceOver and a pill's help say after its title.
    var words: String {
        var parts = runOnly ? [] : [on ? "on" : "off"]
        if draft { parts.append("draft waiting") }
        if let run { parts.append("last run " + run.words) }
        return parts.joined(separator: ", ")
    }

    struct Mark: Equatable, Sendable {
        let icon: String
        let tone: String
        let words: String
        /// it's still going: a spinner where it stands alone
        var spins = false

        static func run(_ state: String) -> Mark? {
            switch state {
            case "done", "passed": Mark(icon: "checkmark", tone: "open", words: "passed")
            case "failed": Mark(icon: "xmark", tone: "closed", words: "failed")
            case "queued", "running": Mark(icon: "progress.indicator", tone: "pending", words: "running", spins: true)
            case "waiting": Mark(icon: "hourglass", tone: "pending", words: "waiting")
            default: nil
            }
        }
    }

    /// The draft's mark, in the warm tone a draft has in the list.
    static let draftMark = Mark(icon: "pencil", tone: "pending", words: "draft waiting")
}

extension WorkflowLook {
    /// A Linked's summary (core's MB-657): its title, else its name (loupe, 22629 [22747]).
    init?(_ s: Components.Schemas.WorkflowSummary) {
        guard let id = s.id?.value else { return nil }
        self.init(id: id, name: s.name, title: Self.shown(s.title, s.name, id), on: s.on ?? false, draft: s.draft ?? false,
                  lastRun: BoardV1.word(s.lastRun, "STATE_"), lastRunAt: BoardV1.seconds(s.lastRunAt))
    }

    /// A run's summary alone: its workflow's title and that run's state.
    init(run r: Components.Schemas.WorkflowRunSummary, workflow: String) {
        self.init(id: workflow, title: Self.shown(r.title, nil, workflow), on: false, lastRun: BoardV1.word(r.state, "STATE_"),
                  lastRunAt: BoardV1.seconds(r.at), runOnly: true)
    }

    /// The first of these that isn't empty, as the apps show a name.
    private static func shown(_ title: String?, _ name: String?, _ id: String) -> String {
        Workflows.name([title, name].compactMap { $0 }.first { !$0.isEmpty } ?? id)
    }

    /// The Workflows list's row.
    init(_ w: BoardV1.WorkflowListed) {
        self.init(id: w.id, name: w.name, title: Self.shown(w.title, w.name, w.name), on: w.on,
                  draft: WorkflowList.draftWaiting(w), lastRun: w.lastRun, lastRunAt: w.lastRunAt)
    }
}

/// A workflow's references in text, and what its links open.
enum WorkflowRefs {
    /// What a link to a workflow names: the workflow (its id, flow_12, or its name) and a run of it (flowrun_3's 3).
    struct Link: Equatable, Hashable {
        let workflow: String
        var run: Int? = nil
    }

    /// pointman://workflow/flow_12, …/canary, …/flow_12?run=flowrun_3 (or run=3); nil for anything else.
    static func link(_ url: URL) -> Link? {
        guard AppModel.schemes.contains(url.scheme ?? ""), url.host == "workflow" else { return nil }
        let ref = url.lastPathComponent
        guard !ref.isEmpty, ref != "/" else { return nil }
        let run = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "run" }?.value
        return Link(workflow: ref, run: run.flatMap(number(run:)))
    }

    /// A run's number from its id (flowrun_3) or the number alone.
    static func number(run: String) -> Int? {
        Int(run.hasPrefix("flowrun_") ? String(run.dropFirst("flowrun_".count)) : run).flatMap { $0 > 0 ? $0 : nil }
    }

    /// A workflow's link (pointman://workflow/flow_12), and a run's (…?run=flowrun_3).
    static func url(_ workflow: String, run: Int? = nil) -> URL {
        var c = URLComponents()
        c.scheme = "pointman"
        c.host = "workflow"
        c.percentEncodedPath = "/" + (workflow.addingPercentEncoding(withAllowedCharacters: .alphanumerics.union(.init(charactersIn: "_-"))) ?? workflow)
        if let run { c.queryItems = [URLQueryItem(name: "run", value: "flowrun_\(run)")] }
        return c.url ?? URL(string: "pointman://workflow")!
    }

    private static let address = try! NSRegularExpression(
        pattern: #"(?<![\w<\[/])(?:pointman|messageboard)://workflow/[^\s)\]>"'`]+"#)     // "(" too: a [link](…)'s is skipped
    // an id as core writes it (ids.proto's WorkflowId and WorkflowRunId), not inside a word, a path or a query
    private static let id = try! NSRegularExpression(pattern: #"(?<![\w/\[#=?&.:-])flow(run)?_([1-9]\d{0,11})(?![\w-])"#)
    // left alone: `code`, text that's already a [link](…), and any URL with a scheme
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern + #"|[A-Za-z][A-Za-z0-9+.-]*://[^\s)\]>]*"#)
    private static let skipLinks = try! NSRegularExpression(pattern: LinkSkip.pattern)

    /// Workflows' links and ids as links: a bare pointman://workflow/… reads as its id (the pill draws its title), flow_12
    /// links to its workflow, and flowrun_3 to its workflow's Log at that run when the app knows whose run it is (`run`).
    static func linkify(_ text: String, run: (Int) -> String? = { _ in nil }) -> String {
        guard text.contains("flow") else { return text }
        var out = replace(text, address, skip: skipLinks) { written in
            var s = written
            while let last = s.last, ".,;:!?".contains(last) { s.removeLast() }     // the sentence's, not the link's
            guard let url = URL(string: s), let link = WorkflowRefs.link(url) else { return nil }
            let label = link.workflow + (link.run.map { " · run \($0)" } ?? "")
            return (s, "[\(label)](\(s))")
        }
        out = replace(out, id, skip: skip) { written in
            if written.hasPrefix("flowrun_") {
                guard let n = number(run: written), let workflow = run(n) else { return nil }
                return (written, "[\(written)](\(url(workflow, run: n).absoluteString))")
            }
            return (written, "[\(written)](\(url(written).absoluteString))")
        }
        return out
    }

    /// The same, as plain text for one-line previews: a bare address reads as its id ("flow_12 · run 9").
    static func shorten(_ text: String) -> String {
        guard text.contains("://workflow/") else { return text }
        return replace(text, address, skip: skipLinks) { written in
            var s = written
            while let last = s.last, ".,;:!?".contains(last) { s.removeLast() }
            guard let url = URL(string: s), let link = WorkflowRefs.link(url) else { return nil }
            return (s, link.workflow + (link.run.map { " · run \($0)" } ?? ""))
        }
    }

    /// Each match, last first, that's outside `skip`'s: `make` gives what of it to replace and with what (nil: left).
    private static func replace(_ text: String, _ re: NSRegularExpression, skip: NSRegularExpression,
                                make: (String) -> (String, String)?) -> String {
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        var out = text
        for m in re.matches(in: text, range: whole).reversed()
        where !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) {
            guard let (written, with) = make(ns.substring(with: m.range)),
                  let range = Range(NSRange(location: m.range.location, length: (written as NSString).length), in: out)
            else { continue }
            out.replaceSubrange(range, with: with)
        }
        return out
    }

    /// A workflow's or a run's link on the pasteboard, to paste in a post, where it reads as its chip.
    static func copy(_ url: URL) {
        #if os(iOS)
        UIPasteboard.general.string = url.absoluteString
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(url.absoluteString, forType: .string)
        #endif
    }

    /// The workflows a text links, in order, each once: what a post's W key opens first (post.workflow).
    static func links(in attributed: AttributedString) -> [URL] {
        var seen = Set<String>()
        return attributed.runs[\.link].compactMap { url, _ in url }
            .filter { link($0) != nil && seen.insert($0.absoluteString).inserted }
    }

    /// A Needs you record from a workflow (core's `workflows/<name>`, `…/draft`, a run's card): its workflow's name.
    static func workflow(of record: NeedRecord) -> String? {
        let parts = record.id.split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count > 1, parts[0] == "workflows", record.app == "workflows" || record.app == nil, !parts[1].isEmpty
        else { return nil }
        return String(parts[1])
    }
}

/// What the app knows of each workflow now, for its pills and chips: from every response's Linked and the Workflows list,
/// by id and by name, and its runs by number. Asked again (one ListWorkflows) at most every minute while a pill shows,
/// every 10 seconds while one is running.
@MainActor
@Observable
final class WorkflowStates {
    static let shared = WorkflowStates()

    private(set) var looks: [String: WorkflowLook] = [:]
    /// a workflow a link asked to open (Route.workflow): the Workflows list showing takes it (`take`), on the Mac and
    /// the iPad, and opens it in its editor
    var asked: Ask?
    /// a run's summary by its number: its workflow (an id), that workflow's title, the run's state
    private(set) var runs: [Int: Components.Schemas.WorkflowRunSummary] = [:]
    @ObservationIgnored private var listedAt: Date?
    @ObservationIgnored private var asking = false

    /// A workflow by its id or name.
    func look(_ ref: String) -> WorkflowLook? { looks[ref] }

    /// What a link's pill shows: its workflow; a run's link, its workflow with that run's state as its last, or the run's
    /// summary alone (its workflow's title) when no workflow's came.
    func look(for url: URL) -> WorkflowLook? {
        guard let link = WorkflowRefs.link(url) else { return nil }
        let run = link.run.flatMap { runs[$0] }
        guard var look = looks[link.workflow] else {
            return run.map { WorkflowLook(run: $0, workflow: link.workflow) }
        }
        if let state = BoardV1.word(run?.state, "STATE_") { look.lastRun = state }
        return look
    }

    /// The workflow whose run this is, by its id, when a Linked has said: for the text's finder, which runs off the main
    /// actor's checks (MessageText.attributed), so kept beside `runs` as TaskRefs keeps its keys.
    nonisolated static func workflow(ofRun n: Int) -> String? { runWorkflows[n] }
    nonisolated(unsafe) private static var runWorkflows: [Int: String] = [:]

    func learn(_ new: [WorkflowLook]) {
        var changed = looks
        for l in new {
            for key in [l.id, l.name].compactMap({ $0 }) {
                var l = l
                // a list's row from an older core has no id; keep the one a Linked gave
                if l.id == nil { l.id = changed[key]?.id }
                changed[key] = l
            }
        }
        if changed != looks { looks = changed }
    }

    func learn(runs new: [Components.Schemas.WorkflowRunSummary]) {
        for r in new {
            guard let n = r.id?.number, let workflow = r.workflow?.value else { continue }
            runs[n] = r
            Self.runWorkflows[n] = workflow
        }
    }

    /// A response's summaries, from wherever it was read (Linked's init).
    nonisolated static func note(_ l: Components.Schemas.Linked?) {
        let looks = (l?.workflows ?? []).compactMap(WorkflowLook.init), runs = l?.workflowRuns ?? []
        guard !looks.isEmpty || !runs.isEmpty else { return }
        Task { @MainActor in
            shared.learn(looks)
            shared.learn(runs: runs)
        }
    }

    /// The list again, unless it was asked lately: a minute, or 10 seconds while a workflow shown is running.
    func refresh(_ api: API?) async {
        guard let api, !asking else { return }
        let running = looks.values.contains { $0.run?.spins == true }
        if let listedAt, Date().timeIntervalSince(listedAt) < (running ? 10 : 60) { return }
        asking = true
        defer { asking = false }
        listedAt = Date()
        guard let (v1, ws) = try? await api.workflowsV1(), let rows = try? await v1.workflows(in: ws) else { return }
        learn(rows.map(WorkflowLook.init))
    }

    /// A workflow's name for the editor, from its id or name: what the app knows, else the list again.
    func name(of ref: String, api: API?) async -> String? {
        if let name = looks[ref]?.name { return name }
        if !ref.hasPrefix("flow_") { return ref }
        listedAt = nil
        await refresh(api)
        return looks[ref]?.name
    }

    /// A workflow a link asked to open, and a run of it.
    struct Ask: Equatable {
        let workflow: String
        var run: Int? = nil
        let at = UUID()
    }

    /// The ask, taken once: its workflow in an editor, on its Log at the run asked for, else on Make; nil when there's no
    /// ask, or the workflow isn't one you can see (`missing` says so).
    func take(_ api: API?, missing: (String) -> Void = { _ in }) async -> WorkflowEditor? {
        guard let ask = asked else { return nil }
        asked = nil
        guard let name = await self.name(of: ask.workflow, api: api) else {
            missing("That workflow isn't here, or isn't yours to see")
            return nil
        }
        let editor = WorkflowEditor(name: name)
        editor.page = ask.run == nil ? .make : .log
        editor.runShown = ask.run
        return editor
    }

    /// For tests: forget everything.
    func reset() {
        looks = [:]
        runs = [:]
        Self.runWorkflows = [:]
        listedAt = nil
        asked = nil
    }
}

/// A workflow as a chip on its own (Needs you's cards, the Workflows list's rows): as its pill in a post draws it, the
/// glyph, its title and its marks in a capsule of its tint. With a link it opens it.
struct WorkflowChip: View {
    @Environment(\.colorScheme) private var scheme
    let look: WorkflowLook?
    /// what to show when the app doesn't know it yet: its name or id as written
    let written: String
    /// what a tap opens; nil where the row it's in opens it
    var url: URL? = nil

    var body: some View {
        if let url {
            RefLink(url) { chip }
                .help(help)
        } else {
            chip
        }
    }

    private var chip: some View {
        let dark = scheme == .dark
        let tint = PillText.color(look?.tone ?? "workflow", dark: dark)
        return HStack(spacing: 4) {
            Image(systemName: "arrow.triangle.branch").font(.callout.weight(.semibold))
            Text(look?.title ?? written).font(.body.weight(.medium)).lineLimit(1)
            if let word = look?.stateWord {
                Text(word).font(.caption.weight(.semibold)).foregroundStyle(tint.opacity(0.8))
            }
            if look?.draft == true { mark(WorkflowLook.draftMark, dark: dark) }
            if let run = look?.run { mark(run, dark: dark) }
        }
        .foregroundStyle(tint)
        .padding(.horizontal, 8).padding(.vertical, 2)
        .background(Capsule().fill(tint.opacity(0.16)))
        .overlay(Capsule().stroke(tint.opacity(0.35), lineWidth: 0.75))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Workflow \(look?.title ?? written)" + (look.map { ", " + $0.words } ?? ""))
        .accessibilityIdentifier("workflow-chip-\(look?.name ?? written)")
    }

    @ViewBuilder private func mark(_ m: WorkflowLook.Mark, dark: Bool) -> some View {
        let image = Image(systemName: m.icon).font(.caption.weight(.heavy)).foregroundStyle(PillText.color(m.tone, dark: dark))
        if m.spins {
            image.symbolEffect(.variableColor.iterative, options: .repeating)
        } else {
            image
        }
    }

    private var help: String {
        guard let look else { return "Open the workflow" }
        return "\(look.title): \(look.words)"
    }
}
