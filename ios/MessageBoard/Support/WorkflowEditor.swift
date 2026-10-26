import CoreGraphics
import Foundation
import Observation

// The Workflows screens' state (FLOW-4), the same on the Mac, the iPad and the iPhone: the list (WorkflowList) and one
// workflow open in the editor (WorkflowEditor) with its three pages, Make, Test and Log, as MB-596's mock has them.
// Views draw these and call their methods; nothing here draws.
//
// Who does what (docs/dev/workflows.md, "Who, and what stops it going wrong"): only a person switches a workflow on,
// and a person's save that leaves it on makes it run as them, so the save button says so. An agent's save is a draft
// beside the revision that runs: the editor shows the two as a diff, with Accept. Before anything is switched on, every
// step shows, each cut at 200 characters (Workflows.stepLine), as core's own card does.

@MainActor
@Observable
final class WorkflowList {
    private(set) var rows: [BoardV1.WorkflowListed] = []
    private(set) var loaded = false
    var problem: String?
    /// the filter typed after /
    var search = ""

    var shown: [BoardV1.WorkflowListed] {
        let q = search.trimmingCharacters(in: .whitespaces).lowercased()
        guard !q.isEmpty else { return rows }
        return rows.filter { $0.name.contains(q) || $0.title.lowercased().contains(q) || Workflows.triggerName($0.trigger).lowercased().contains(q) }
    }

    /// "6 in Pointman · 5 on · 1 draft waiting"
    var summary: String {
        var parts = ["\(rows.count) \(rows.count == 1 ? "workflow" : "workflows")", "\(rows.filter(\.on).count) on"]
        let drafts = rows.filter(Self.draftWaiting).count
        if drafts > 0 { parts.append("\(drafts) \(drafts == 1 ? "draft" : "drafts") waiting") }
        let failed = rows.filter { $0.lastRun == "failed" }.count
        if failed > 0 { parts.append("\(failed) failed last time") }
        return parts.joined(separator: " · ")
    }

    init(rows: [BoardV1.WorkflowListed] = []) {
        self.rows = rows
        loaded = !rows.isEmpty
    }

    func load(_ api: API?) async {
        guard let api else { return }
        do {
            let (v1, ws) = try await api.workflowsV1()
            rows = try await v1.workflows(in: ws)
            WorkflowStates.shared.learn(rows.map(WorkflowLook.init))     // what their pills show too (MB-657)
            problem = nil
        } catch {
            problem = LoadFailure(error).message
        }
        loaded = true
    }

    /// An agent's draft waits beside the revision that runs (`live_revision` isn't `revision`), until a person turns it
    /// down (`rejected_revision`).
    nonisolated static func draftWaiting(_ w: BoardV1.WorkflowListed) -> Bool {
        guard let live = w.liveRevision else { return false }
        return live != w.revision && w.rejectedRevision != w.revision
    }

    /// The row's last run in words: "Done · 14 min ago", "Never run".
    static func lastRun(_ w: BoardV1.WorkflowListed) -> String {
        guard let state = w.lastRun else { return "Never run" }
        return "\(Workflows.runState(state)) · \(Fmt.ago(w.lastRunAt))"
    }

    /// A row's line under its name: its trigger, and whether a draft waits.
    static func detail(_ w: BoardV1.WorkflowListed) -> String {
        [Workflows.triggerName(w.trigger), draftWaiting(w) ? "draft waiting" : nil].compactMap { $0 }.joined(separator: " · ")
    }
}

@MainActor
@Observable
final class WorkflowEditor {
    enum Page: String, CaseIterable, Identifiable {
        case make = "Make", test = "Test", log = "Log"
        var id: String { rawValue }
    }

    /// its id in routes (`canary`): fixed once it's saved
    var name: String
    /// a new one's id follows its title until it's typed itself
    var slugFollows = true
    private(set) var isNew: Bool
    var page: Page = .make
    /// a run a link asked for (pointman://workflow/…?run=flowrun_3, MB-657): the Log opens on it, unfolded and marked
    var runShown: Int?

    /// what's being edited
    var file = WorkflowFile()
    /// the file as text: when the editor can't show what it says (`unreadable`), or the person chose to edit it so
    var text = ""
    var asText = false
    private(set) var unreadable: String?

    // what core has
    private(set) var revision: Int?
    /// whether it's on now, as saved
    private(set) var savedOn = false
    private(set) var liveRevision: Int?
    /// who saved the newest revision (an agent, for a draft)
    private(set) var savedBy: String?
    private(set) var loadedText = ""
    /// the file as read, in the model: what "changed" compares the fields with (the text written back isn't the
    /// text as written, so comparing texts would call every file changed)
    private(set) var loadedFile: WorkflowFile?
    /// the revision that runs, beside an agent's draft
    private(set) var liveText: String?
    /// the revision that runs as a graph, beside an agent's draft: what a changed node was
    private(set) var liveGraph: WorkflowGraph?
    /// the newest revision's diff against the one that runs, as core gave it
    private(set) var coreDiff: WorkflowGraphDiff?
    /// a draft a person turned down
    private(set) var rejectedRevision: Int?
    private(set) var liveProblem: String?

    private(set) var schema = WorkflowSchema()
    private(set) var events: [WorkflowEvent] = []
    private(set) var runs: [WorkflowRun] = []
    private(set) var loading = false
    /// the event the Filter shows and clicks build `where` from: the last real one, else one picked
    var sampleIndex = 0

    // Test
    /// the event to try: nil, the one the Filter shows (else core's sample)
    var testEvent: JSONValue?
    var pasted = ""
    private(set) var dryRun: WorkflowCalls.DryRun?

    // saving
    private(set) var problems: [WorkflowCalls.Refused.Problem] = []
    var message: String?
    private(set) var busy = false
    /// before a save that leaves it on: what each step would do, for the person to read first
    private(set) var summary: [WorkflowCalls.DryRun.Step]?
    /// the save being asked for is Accept, of an agent's draft
    private(set) var accepting = false
    /// it has a webhook secret: a new one replaces it, and its old address stops working
    private(set) var hasSecret = false
    /// the webhook's address and secret, kept in the vault under these names once made
    private(set) var vaultURL: String?
    /// how the editor can't make its address now (unsaved, or not a webhook)
    var secretNote: String?

    // the graph (FLOW-12): core's parse of the newest revision, the schema's node kinds, where its nodes were put, and
    // each run's trace on it; none from a core without graphs, and then Make shows the steps as before
    private(set) var graph: WorkflowGraph?
    private(set) var kinds = WorkflowKinds()
    private(set) var layout: [String: CGPoint] = [:]
    /// each run's trace, by the run's number
    var traces: [Int: WorkflowGraphRun] {
        Dictionary(runs.compactMap { r in r.trace.map { (r.id, $0) } }, uniquingKeysWith: { a, _ in a })
    }
    /// the keys go to the graph each time this changes (the Mac's ⌥⌘G)
    var graphAsk = 0
    /// the graph on the page has the keys: ⌥⌘G then turns Make to its steps
    var graphHasKeys = false
    /// Make's graph takes the keys as it shows again (⌥⌘G from the steps), until it has them
    var graphKeysOnShow = false

    /// Make's graph or its step cards, kept on each device (UserDefaults): the cards still edit until FLOW-13's graph does.
    enum MakeShows: String { case graph, steps }
    static let makeShowsKey = "workflows.make_shows"

    /// Whether core takes Reject of an agent's draft (RejectWorkflow, FLOW-11: it does since core 3abeab4d).
    nonisolated(unsafe) static var rejects = true

    /// core's problems as the graph marks them
    var graphProblems: [WorkflowProblem] { problems.map(\.onGraph) }

    init(name: String, isNew: Bool = false) {
        self.name = name
        self.isNew = isNew
        if isNew {
            file = WorkflowFile(name: "", on: false, trigger: .init(kind: "webhook"), steps: [])
            loadedText = ""
        }
    }

    /// For tests and renders: an editor on a file as core gave it.
    init(name: String, file f: BoardV1.WorkflowFileOut, live: String? = nil, schema: WorkflowSchema = WorkflowSchema(),
         events: [WorkflowEvent] = [], runs: [WorkflowRun] = [], dryRun: WorkflowCalls.DryRun? = nil,
         graph: WorkflowGraph? = nil, kinds: WorkflowKinds = WorkflowKinds(), liveGraph: WorkflowGraph? = nil) {
        self.name = name
        isNew = false
        self.schema = schema
        self.events = events
        self.runs = runs
        self.dryRun = dryRun
        self.kinds = kinds.isEmpty ? schema.kinds : kinds
        took(f)
        if let graph { self.graph = graph }
        liveText = live
        self.liveGraph = liveGraph
    }

    // MARK: what it is now

    /// An agent's draft waits beside the revision that runs, until a person turns it down.
    var draftWaiting: Bool {
        guard let liveRevision, let revision else { return false }
        return liveRevision != revision && rejectedRevision != revision
    }

    /// A draft's nodes and wires against the revision that runs (core's `diff`); none from an older core, which leaves
    /// the file's text diff.
    var graphDiff: WorkflowGraphDiff? { draftWaiting ? coreDiff.flatMap { $0.isEmpty ? nil : $0 } : nil }

    /// The file as it would be saved.
    var currentText: String { asText ? text : file.toml }

    /// Something's changed since it was read: the text, or what the fields say.
    var changed: Bool {
        if isNew { return true }
        return asText ? text != loadedText : file != loadedFile
    }

    /// The title as the apps show it (Workflows.name: one line, no mentions).
    var title: String {
        let t = asText ? ((try? WorkflowFile(toml: text))?.name ?? name) : file.name
        return Workflows.name(t.isEmpty ? name : t)
    }

    /// the On switch was changed here: from then on it shows what a save makes it
    private(set) var onTouched = false

    /// What the On switch shows: whether it runs now (core's `on`, which only a person's save sets), until it's changed
    /// here; then what saving makes it. A file that says `on = true` that an agent saved is off, and shows off.
    var onShown: Bool { onTouched || isNew ? savesOn : savedOn }

    /// The switch, changed: the file then says so.
    func setOn(_ on: Bool) {
        if asText { text = WorkflowFile.setting(on: on, in: text) } else { file.on = on }
        onTouched = true
    }

    /// The words under the switch: what it is now, and what saving does to that.
    var onWords: String {
        if isNew { return savesOn ? "Saving switches it on, and it runs as you." : "Off: saved, it runs nothing until it's switched on." }
        switch (savedOn, savesOn) {
        case (false, true): return "Off now. Saving switches it on, and it runs as you."
        case (true, true): return "On now. Saving keeps it on, and it runs as you."
        case (true, false): return "On now. Saving switches it off."
        case (false, false): return "Off now, and saving keeps it off."
        }
    }

    /// whether the file, saved, says on
    var savesOn: Bool { asText ? ((try? TOML.parse(text))?["on"] == .bool(true)) : file.on }

    /// The save button's words: a person's save that leaves it on makes it run as them, so it says so.
    var saveWords: String {
        switch (savesOn, savedOn) {
        case (true, false): "Save and switch on · runs as you"
        case (true, true): "Save · runs as you"
        case (false, true): "Save and switch off"
        case (false, false): "Save, off"
        }
    }

    /// Accept's words for an agent's draft: it then runs as the person, or switches it off if the draft says off.
    var acceptWords: String { savesOnDraft ? "Accept · runs as you" : "Accept · switches it off" }
    private var savesOnDraft: Bool { (try? TOML.parse(loadedText))?["on"] == .bool(true) }

    /// The draft's lines against the revision that runs.
    var diff: [WorkflowDiff.Line]? {
        guard draftWaiting, let liveText else { return nil }
        return WorkflowDiff.lines(from: liveText, to: loadedText)
    }

    /// The event the Filter shows: the trigger's last real one (or the one picked), else core's sample once a dry run gave it.
    var sample: JSONValue? {
        if events.indices.contains(sampleIndex) { return events[sampleIndex].event }
        return dryRun?.event
    }

    /// "The last real one, 10:58"
    var sampleLabel: String {
        guard events.indices.contains(sampleIndex) else { return dryRun == nil ? "No event yet" : "A sample event" }
        let at = Fmt.time(Date(timeIntervalSince1970: events[sampleIndex].at))
        return sampleIndex == 0 ? "The last real one, \(at)" : "Event \(sampleIndex + 1) of \(events.count), \(at)"
    }

    /// Events its trigger saw that didn't match: the ones a filter is built to tell apart.
    var unmatched: Int { events.filter { !$0.matched }.count }

    /// The fields `{{ }}` can read in the step tagged `tag`.
    func picks(for tag: UUID) -> [WorkflowSchema.Pick] {
        schema.picks(trigger: file.trigger.kind, before: file.steps(before: tag), sample: sample)
    }

    /// A step's field labels: the schema's for its kind, then any others the file has.
    func fields(for step: WorkflowFile.Step) -> [WorkflowSchema.Field] {
        var out = schema.steps[step.kind]?.fields ?? []
        for key in step.fields.order where !out.contains(where: { $0.name == key }) {
            out.append(.init(name: key, required: false, help: ""))
        }
        return out
    }

    /// The trigger's own fields (verify, cron, event…), as the schema has them.
    var triggerFields: [WorkflowSchema.Field] { schema.triggers[file.trigger.kind]?.fields ?? [] }

    /// Every step on one line each, for the summary before switching on and the list's preview.
    var stepLines: [String] {
        (summary ?? dryRun?.steps)?.map { Workflows.stepLine($0.would) } ?? []
    }

    // MARK: reading it

    func load(_ api: API?) async {
        guard let api else { return }
        loading = true
        defer { loading = false }
        do {
            let (v1, ws) = try await api.workflowsV1()
            schema = (try? await v1.workflowSchema(in: ws)) ?? schema
            if !schema.kinds.isEmpty { kinds = schema.kinds }
            guard !isNew else { return }
            took(try await v1.workflowFile(name, in: ws))
            events = (try? await v1.workflowEvents(name, in: ws)) ?? []
            runs = (try? await v1.workflowRuns(name, in: ws)) ?? []
            if draftWaiting, let live = liveRevision {
                do {
                    let running = try await v1.workflowFile(name, revision: live, in: ws)
                    liveText = running.text
                    liveGraph = running.graph
                    liveProblem = nil
                } catch {
                    liveProblem = "Revision \(live), the one that runs, couldn't be read: \(LoadFailure(error).message)"
                }
            }
            // the graph came with the file and the node kinds with the schema; where its nodes were put is its own record
            if graph != nil { layout = (try? await v1.workflowLayout(name, in: ws)) ?? [:] }
            vaultURL = await vaultItem(api)
        } catch {
            message = LoadFailure(error).message
        }
    }

    /// The run the Log's graph shows: the one picked, else the newest with a trace.
    func traced(_ picked: Int?) -> (run: WorkflowRun, trace: WorkflowGraphRun)? {
        if let picked, let run = runs.first(where: { $0.id == picked }), let trace = traces[picked] { return (run, trace) }
        return runs.lazy.compactMap { r in self.traces[r.id].map { (r, $0) } }.first
    }

    /// Takes the file as core has it now, into the model (or as text, when the editor can't show it).
    func took(_ f: BoardV1.WorkflowFileOut) {
        revision = f.revision
        graph = f.graph
        coreDiff = f.diff
        rejectedRevision = f.rejectedRevision
        savedOn = f.on
        liveRevision = f.liveRevision
        savedBy = f.savedBy
        hasSecret = f.hasSecret ?? false
        onTouched = false
        loadedText = f.text
        text = f.text
        do {
            file = try WorkflowFile(toml: f.text)
            loadedFile = file
            unreadable = nil
            asText = false
        } catch {
            loadedFile = nil
            unreadable = WorkflowFile.why(error)
            asText = true
        }
    }

    /// The runs and events again (after a test fire, or on the Log's refresh).
    func refreshLog(_ api: API?) async {
        guard let api, !isNew else { return }
        guard let (v1, ws) = try? await api.workflowsV1() else { return }
        runs = (try? await v1.workflowRuns(name, in: ws)) ?? runs
        events = (try? await v1.workflowEvents(name, in: ws)) ?? events
    }

    /// Switches between the fields and the file's text, keeping what's been changed. Back to the fields only when the
    /// text reads as a workflow the editor can show.
    func toggleText() {
        if asText {
            do {
                file = try WorkflowFile(toml: text)
                unreadable = nil
                asText = false
            } catch {
                unreadable = WorkflowFile.why(error)
            }
        } else {
            text = file.toml
            asText = true
        }
    }

    // MARK: test

    /// A dry run of the file as it is now (saved or not) with the event picked: what each step would do, nothing done.
    func test(_ api: API?) async {
        guard let api else { return }
        busy = true
        defer { busy = false }
        do {
            let (_, ws) = try await api.workflowsV1()
            let event = testEvent ?? (events.indices.contains(sampleIndex) ? events[sampleIndex].event : nil)
            dryRun = try await WorkflowCalls.test(isNew ? "new" : name, text: currentText, event: event, api: api, ws: ws)
            problems = []
            message = nil
        } catch let r as WorkflowCalls.Refused {
            problems = r.problems
            message = r.message
        } catch {
            message = LoadFailure(error).message
        }
    }

    /// The Test page's pasted event, read: JSON, an object.
    func usePasted() -> Bool {
        guard let data = pasted.data(using: .utf8), let v = try? JSONDecoder().decode(JSONValue.self, from: data),
              case .object = v else {
            message = "That isn't a JSON object."
            return false
        }
        testEvent = v
        message = nil
        return true
    }

    // MARK: saving

    /// Step one of a save: when it'll leave the workflow on, a dry run for the summary every step shows in first
    /// (`summary`); else straight to `save`. True when it's saved.
    func askToSave(_ api: API?) async -> Bool {
        guard savesOn else { return await save(api) }
        await test(api)
        guard problems.isEmpty, message == nil, let steps = dryRun?.steps else { return false }
        summary = steps
        return false
    }

    func cancelSummary() {
        summary = nil
        accepting = false
    }

    /// Saves the file as a person: on, it runs as them from now.
    func save(_ api: API?) async -> Bool {
        guard let api else { return false }
        let text = currentText
        if isNew, !Workflows.validName(name) {
            message = "Its id: lowercase letters, digits and -, starting with a letter."
            return false
        }
        busy = true
        defer { busy = false }
        do {
            let (v1, ws) = try await api.workflowsV1()
            let saved = try await WorkflowCalls.save(name, text: text, revision: isNew ? 0 : revision, api: api, ws: ws)
            summary = nil
            accepting = false
            problems = []
            isNew = false
            took(try await v1.workflowFile(name, in: ws))
            liveText = nil
            message = saved.on ? "Saved: on, running as you." : "Saved: off."
            return true
        } catch let r as WorkflowCalls.Refused {
            summary = nil
            problems = r.problems
            message = r.status == 409 ? "It's changed since you opened it (revision \(r.revision.map(String.init) ?? "?")). Open it again to see what changed." : r.message
            return false
        } catch {
            summary = nil
            message = LoadFailure(error).message
            return false
        }
    }

    /// Rejects an agent's draft (RejectWorkflow, FLOW-11): it stays a revision but stops waiting, and the agent is told.
    func reject(_ api: API?) async -> Bool {
        guard let api, Self.rejects, draftWaiting, let revision else { return false }
        busy = true
        defer { busy = false }
        do {
            let (v1, ws) = try await api.workflowsV1()
            try await v1.rejectWorkflow(name, revision: revision, in: ws)
            took(try await v1.workflowFile(name, in: ws))
            message = "Rejected: revision \(revision) stays a revision, and doesn't run. Its agent is told."
            return true
        } catch {
            message = LoadFailure(error).message
            return false
        }
    }

    /// Accepts an agent's draft as it is: the person's own save of that revision, which then runs as them.
    func accept(_ api: API?) async -> Bool {
        asText = true
        text = loadedText
        accepting = true
        return await askToSave(api)
    }

    // MARK: switching on or off from the list

    enum Switching { case on, off }

    /// the list's On/Off: what this editor's asked to do
    var switching: Switching?

    /// Reads it, then says on or off as asked; switching on, a dry run gives the summary every step shows in first.
    func prepareSwitch(_ api: API?) async {
        await load(api)
        guard let switching, message == nil else { return }
        let want = switching == .on
        if asText { text = WorkflowFile.setting(on: want, in: text) } else { file.on = want }
        if want { _ = await askToSave(api) }
    }

    // MARK: the webhook's address

    /// The vault's names for this workflow's address and secret.
    var vaultNames: (url: String, secret: String) {
        let stem = "WORKFLOW_" + name.uppercased().replacingOccurrences(of: "-", with: "_")
        return (stem + "_URL", stem + "_SECRET")
    }

    /// Makes its webhook's secret and puts it, and the address it's in, straight into the vault: the app never shows
    /// either (docs/dev/workflows.md: "the secret shown once"). Its old address, if it had one, stops working.
    func makeAddress(_ api: API?) async {
        guard let api else { return }
        guard !isNew, ["webhook", "canary"].contains(file.trigger.kind) else {
            secretNote = isNew ? "Save it first: its address comes with its first save." : "Only a webhook or a canary has an address."
            return
        }
        busy = true
        defer { busy = false }
        do {
            let (v1, ws) = try await api.workflowsV1()
            let made = try await v1.newWorkflowSecret(name, in: ws)
            let names = vaultNames
            _ = try await VaultWrite.store(SecretDraft(name: names.url, value: made.url), api: api, ws: ws, wire: WorkflowCalls.wire)
            _ = try await VaultWrite.store(SecretDraft(name: names.secret, value: made.secret), api: api, ws: ws, wire: WorkflowCalls.wire)
            vaultURL = names.url
            hasSecret = true
            secretNote = "In the vault as \(names.url) and \(names.secret). Give them to the sender from there."
        } catch let f as BoardV1.Failure where f.status == 409 {
            // an agent made its first one meanwhile (first come), or the trigger that runs has no webhook
            secretNote = "\(f.message). Nothing was replaced."
            vaultURL = await vaultItem(api)
        } catch {
            secretNote = LoadFailure(error).message
        }
    }

    /// The sender's own signing key (Stripe's whsec_…): to core, encrypted there, never shown again.
    func giveSenderKey(_ key: String, api: API?) async {
        guard let api, !isNew else { return }
        busy = true
        defer { busy = false }
        do {
            let (v1, ws) = try await api.workflowsV1()
            try await v1.putSenderKey(name, key: key.isEmpty ? nil : key, in: ws)
            secretNote = key.isEmpty ? "The sender's key is taken away." : "Core has the sender's key now. It isn't shown again."
        } catch {
            secretNote = LoadFailure(error).message
        }
    }

    /// The address button's words: a first one, or one that replaces it.
    var addressWords: String { hasSecret ? "New address · the old one stops working" : "Make its address" }

    private func vaultItem(_ api: API) async -> String? {
        let names = vaultNames
        return (try? await api.vault())?.first { $0.name == names.url }?.name
    }

    // MARK: deleting

    func delete(_ api: API?) async -> Bool {
        guard let api, !isNew else { return false }
        do {
            let (v1, ws) = try await api.workflowsV1()
            try await v1.deleteWorkflow(name, in: ws)
            return true
        } catch {
            message = LoadFailure(error).message
            return false
        }
    }
}
