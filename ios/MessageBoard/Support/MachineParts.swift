import SwiftUI

// Node health in the apps (James, thread 2255 [2265]; core's GET/POST …/health, shipwright 7e1ed1d;
// MB-51, MB-32): what each machine runs (the node, its clients, extensions and MCP servers), and
// what needs an update, a sign-in or a restart, fixed one at a time or all at once. A fix is a job on
// the machine; its progress shows on the row until it's done. Who can do what is core's rule: a
// sign-in is its own person's, updates and restarts are owners' and admins'. Shared with the Mac.

extension BoardV1 {
    /// A machine's parts as its node last said (core's Health): kinds and states as their words.
    struct NodeHealth: Hashable, Sendable {
        var machine: String
        var parts: [Part]
        var reportedAt: Date?
        var stale: Bool
        var summary: String
    }

    /// One part: the node, a client, an extension, an MCP server or a credential.
    struct Part: Hashable, Sendable {
        var id: String
        /// `node`, `client`, `extension`, `mcp`, `credential`…
        var kind: String
        var latest: String? = nil
        var name: String? = nil
        /// what it needs: `update`, `auth`, `restart`, `check`
        var needs: [String]? = nil
        var parent: String? = nil
        var pending: String? = nil
        /// whose sign-in it is, by handle: theirs alone to do
        var person: String? = nil
        /// `ok`, `failing`, `stopped`
        var state: String? = nil
        var version: String? = nil
        var want: String? = nil
        var why: String? = nil
    }

    /// A fix's or a check's job on a machine.
    struct HealthJob: Hashable, Sendable {
        var action: String
        var job: String
        var machine: String
        var part: String?
    }

    /// Each machine's parts: only what needs something (or is failing), unless `all`.
    func health(machine: String? = nil, all: Bool = false, in ws: String) async throws -> [NodeHealth] {
        try await Self.everyPage { after in
            switch try await client.listHealth(path: .init(workspace: ws),
                                               query: .init(machine: machine, all: all ? true : nil, after: after, limit: Self.most)) {
            case .ok(let ok):
                let got = try ok.body.json, linked = Linked(got.linked)
                return ((got.health ?? []).compactMap { NodeHealth($0, linked: linked) }, got.page?.next)
            case .undocumented(let status, let payload): throw await Failure(status, payload)
            }
        }
    }

    /// One job per fix. Core refuses the lot if any isn't yours to do.
    func fix(_ items: [(machine: String, part: String, action: String)], force: Bool = false, in ws: String) async throws -> [HealthJob] {
        let fixes = items.map {
            Components.Schemas.FixHealthRequestFix(action: BoardV1.enumValue($0.action, "ACTION_"), force: force, machine: .init($0.machine),
                                                   part: $0.part)
        }
        switch try await client.fixHealth(path: .init(workspace: ws), body: .json(.init(fixes: fixes))) {
        case .ok(let ok): return (try ok.body.json.jobs ?? []).compactMap(HealthJob.init)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    /// Asks machines to look again now (all of them, or one).
    func checkHealth(machine: String? = nil, in ws: String) async throws -> [HealthJob] {
        switch try await client.checkHealth(path: .init(workspace: ws), body: .json(.init(machine: machine.map { .init($0) }))) {
        case .ok(let ok): return (try ok.body.json.jobs ?? []).compactMap(HealthJob.init)
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }

    func job(_ id: String, in ws: String) async throws -> ReviewRequest {
        switch try await client.getJob(path: .init(workspace: ws, job: id)) {
        case .ok(let ok):
            let got = try ok.body.json
            return try got.job.flatMap { V1Models.job($0, linked: Linked(got.linked)) }.orThrow()
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension BoardV1.NodeHealth {
    /// core's Health; nil without its machine.
    init?(_ h: Components.Schemas.Health, linked: Linked) {
        guard let machine = h.machine?.value else { return nil }
        self.init(machine: machine, parts: (h.parts ?? []).compactMap { BoardV1.Part($0, linked: linked) }, reportedAt: h.reportedAt,
                  stale: h.stale ?? false, summary: h.summary ?? "")
    }
}

extension BoardV1.Part {
    /// core's HealthPart; nil without its id.
    init?(_ p: Components.Schemas.HealthPart, linked: Linked) {
        guard let id = p.id else { return nil }
        self.init(id: id, kind: p.kind ?? "", latest: p.latest, name: p.name, needs: p.needs?.compactMap { BoardV1.word($0, "ACTION_") },
                  parent: p.parent, pending: p.pending, person: p.person?.handle ?? linked.member(p.person?.id)?.handle, state: BoardV1.word(p.state, "STATE_"),
                  version: p.version, want: p.want, why: p.why)
    }
}

extension BoardV1.HealthJob {
    /// core's HealthJob; nil without its job or machine.
    init?(_ j: Components.Schemas.HealthJob) {
        guard let job = j.job?.value, let machine = j.machine?.value else { return nil }
        self.init(action: BoardV1.word(j.action, "ACTION_") ?? "", job: job, machine: machine, part: j.part)
    }
}

/// What one part on one machine needs: its fix does all of it (an update and the restart after it
/// are one row and one tap). `action` is the one that names the button.
struct PartNeed: Identifiable, Hashable {
    let machine: String
    let part: BoardV1.Part
    let actions: [String]

    var id: String { "\(machine)/\(part.id)" }
    var action: String { ["auth", "update", "restart"].first(where: actions.contains) ?? actions.first ?? "" }

    /// something a person fills in (an extension's [[credentials]], MB-154): Add opens its form
    var isForm: Bool { part.kind == "credential" }

    var verb: String {
        if isForm { return "Add" }
        return switch action {
        case "update": "Update"
        case "auth": "Sign in"
        case "restart": "Restart"
        default: action.capitalized
        }
    }

    /// "Node", or the part's own name
    var title: String { part.kind == "node" ? "Node" : (part.name ?? part.id) }
}

@MainActor
@Observable
final class UpkeepModel {
    /// every machine's parts (all of them, so a machine's page can show what it runs)
    private(set) var machines: [BoardV1.NodeHealth] = []
    private(set) var failure: LoadFailure?
    private(set) var loadedOnce = false
    /// fixes under way or just finished, by part ("machine/part"): "Updating…", "Done", or what went wrong
    private(set) var progress: [String: FixProgress] = [:]
    private(set) var checking = false

    struct FixProgress: Equatable {
        var words: String
        var running: Bool
        var failed = false
    }

    /// Everything that needs something, across machines, sign-ins first (they wait on a person).
    var needs: [PartNeed] {
        machines.flatMap { m in m.parts.compactMap { p in
            (p.needs ?? []).isEmpty && p.state != "failing" ? nil : PartNeed(machine: m.machine, part: p, actions: p.needs ?? [])
        } }
            .sorted { ($0.action == "auth" ? 0 : 1, $0.machine, $0.part.id) < ($1.action == "auth" ? 0 : 1, $1.machine, $1.part.id) }
    }

    func parts(on machine: String) -> [BoardV1.Part] {
        machines.first { $0.machine == machine }?.parts ?? []
    }

    /// Core's rule: a sign-in that's someone's is theirs alone; the rest is owners' and admins'.
    /// Something failing with nothing to do about it here has no fix.
    static func canFix(_ need: PartNeed, me: String?, role: String?) -> Bool {
        if need.actions.isEmpty { return false }
        if need.action == "auth", let person = need.part.person { return person == me }
        return ["owner", "admin"].contains(role ?? "")
    }

    func load(_ api: API, ws: String) async {
        do {
            machines = try await BoardV1(api).health(all: true, in: ws).sorted { $0.machine < $1.machine }
            failure = nil
        } catch {
            failure = LoadFailure(error)
        }
        loadedOnce = true
    }

    /// the fixes under way, each owned here rather than by the page that asked for it: Machines
    /// reloads every few seconds, and a fix must outlive that (thread 1018 [3594])
    @ObservationIgnored private var fixing: [String: Task<Void, Never>] = [:]

    /// Starts fixing these (a row's button, or Fix all) and follows them, whatever the page does.
    func start(_ needs: [PartNeed], api: API, ws: String, open: @escaping (URL) -> Void) {
        let todo = needs.filter { fixing[$0.id] == nil }
        guard !todo.isEmpty else { return }
        Perf.mark("fix asked: \(todo.map(\.id).joined(separator: ", "))")
        for n in todo { progress[n.id] = FixProgress(words: Self.doing(n.action), running: true) }   // the tap shows at once
        let task = Task { [weak self] in
            await self?.fix(todo, api: api, ws: ws, open: open)
            for n in todo { self?.fixing[n.id] = nil }
        }
        for n in todo { fixing[n.id] = task }
    }

    /// The row a job is for: its machine and part, else its part alone (a job can name the machine
    /// by its node), else the only one asked.
    static func row(for job: BoardV1.HealthJob, in needs: [PartNeed]) -> PartNeed? {
        needs.first { $0.machine == job.machine && $0.part.id == job.part }
            ?? needs.first { $0.part.id == job.part }
            ?? (needs.count == 1 ? needs.first : nil)
    }

    /// Fixes these (one or all), then follows each job until it's done. A sign-in's job answers with
    /// the page to open (`open`); one that's done with words instead ("run /mcp in Claude Code")
    /// says them on its row.
    func fix(_ needs: [PartNeed], api: API, ws: String, open: @escaping (URL) -> Void) async {
        guard !needs.isEmpty else { return }
        for n in needs { progress[n.id] = FixProgress(words: Self.doing(n.action), running: true) }
        do {
            let items = needs.flatMap { n in n.actions.map { (machine: n.machine, part: n.part.id, action: $0) } }
            let jobs = try await BoardV1(api).fix(items, in: ws)
            Perf.mark("fix: core made \(jobs.count) job\(jobs.count == 1 ? "" : "s"): \(jobs.map(\.job).joined(separator: ", "))")
            var followed = Set<String>()
            await withTaskGroup(of: Void.self) { group in
                for job in jobs {
                    guard let row = Self.row(for: job, in: needs), followed.insert(row.id).inserted else { continue }
                    group.addTask { await self.follow(job.job, key: row.id, api: api, ws: ws, open: open) }
                }
            }
            for n in needs where !followed.contains(n.id) {              // core made no job for it
                progress[n.id] = FixProgress(words: "Core didn't start a fix for it", running: false, failed: true)
            }
            await load(api, ws: ws)
        } catch {
            let cut = error is CancellationError || (error as? URLError)?.code == .cancelled
            Perf.mark("fix failed: \(cut ? "cancelled" : LoadFailure(error).message)")
            let words = cut ? "It was cut off before core had it: try again" : LoadFailure(error).message
            for n in needs { progress[n.id] = FixProgress(words: words, running: false, failed: true) }
        }
    }

    /// A fix's job, every 2 s for up to 5 min, until it's done, failed or cancelled.
    private func follow(_ job: String, key: String, api: API, ws: String, open: @escaping (URL) -> Void) async {
        let v1 = BoardV1(api)
        for _ in 0..<150 {
            guard let j = try? await v1.job(job, in: ws) else { try? await Task.sleep(for: .seconds(2)); continue }
            switch j.status {
            case "done":
                Perf.mark("fix \(job) done: \(j.message ?? "")")
                if let link = j.result?["url"]?.string, let url = URL(string: link) {
                    open(url)
                    progress[key] = FixProgress(words: "Finish signing in, in the page that opened", running: false)
                } else {
                    progress[key] = FixProgress(words: j.message ?? "Done", running: false)
                }
                return
            case "failed", "cancelled":
                Perf.mark("fix \(job) \(j.status): \(j.message ?? "")")
                progress[key] = FixProgress(words: j.message ?? "It didn't work", running: false, failed: true)
                return
            default:
                if let words = j.message, !words.isEmpty { progress[key]?.words = words }
                try? await Task.sleep(for: .seconds(2))
            }
        }
        progress[key] = FixProgress(words: "Still going: check back soon", running: false)
    }

    /// Asks every machine to look again, then reloads once they've had a moment.
    func check(api: API, ws: String) async {
        checking = true
        defer { checking = false }
        _ = try? await BoardV1(api).checkHealth(in: ws)
        try? await Task.sleep(for: .seconds(8))
        await load(api, ws: ws)
    }

    static func doing(_ action: String) -> String {
        switch action {
        case "update": "Updating…"
        case "auth": "Getting the sign-in page…"
        case "restart": "Restarting…"
        default: "Working…"
        }
    }

    /// "2.1.2 → 2.1.4", "2d8a17f → 88ae50f, then a restart", or the part's own words
    static func line(_ p: BoardV1.Part, action: String) -> String {
        let then = action == "update" && (p.needs ?? []).contains("restart") ? ", then a restart" : ""
        if action == "update", let v = p.version, let latest = p.latest, v != latest { return "\(v) → \(latest)\(then)" }
        if let why = p.why, !why.isEmpty { return why }
        switch action {
        case "auth": return p.person.map { "Needs @\($0) to sign in" } ?? "Needs a sign-in"
        case "restart": return "Needs a restart"
        case "": return "Not answering"
        default: return "Out of date"
        }
    }

    static func icon(_ kind: String) -> String {
        switch kind {
        case "node": "cpu"
        case "client": "terminal"
        case "extension": "puzzlepiece.extension"
        case "behavior": "sparkles"
        case "profile": "person.text.rectangle"
        case "credential": "key"
        case "mcp": "server.rack"
        default: "shippingbox"
        }
    }

    static func kindTitle(_ kind: String) -> String {
        switch kind {
        case "node": "Node"
        case "client": "Clients"
        case "extension": "Extensions"
        case "behavior": "Behaviours"
        case "profile": "Agent profiles"
        case "mcp": "MCP servers"
        default: kind.capitalized
        }
    }
}

/// What needs looking after across the machines, at the top of Machines: a row each with its fix,
/// and Fix all for everything that's yours to do. All good: when they last checked, and Check now.
struct UpkeepSection: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL

    private var upkeep: UpkeepModel { model.upkeep }
    /// what Fix all does: not a form, which needs someone to fill it in
    private var mine: [PartNeed] {
        upkeep.needs.filter { !$0.isForm && UpkeepModel.canFix($0, me: model.me?.handle, role: model.workspaceRole)
            && upkeep.progress[$0.id]?.running != true }
    }

    var body: some View {
        Section {
            if upkeep.needs.isEmpty {
                if let failure = upkeep.failure, !upkeep.loadedOnce || upkeep.machines.isEmpty {
                    Label(failure.message, systemImage: failure.icon).foregroundStyle(.secondary)
                } else if upkeep.loadedOnce {
                    HStack {
                        Label(upkeep.machines.isEmpty ? "No machine has reported its parts yet" : "Everything's up to date",
                              systemImage: upkeep.machines.isEmpty ? "clock" : "checkmark.circle.fill")
                            .foregroundStyle(upkeep.machines.isEmpty ? Color.secondary : Tone.done)
                        Spacer()
                        checkButton
                    }
                } else {
                    LoadingRow()
                }
            }
            ForEach(upkeep.needs) { need in UpkeepRow(need: need) }
        } header: {
            HStack {
                Text("Updates and sign-ins")
                Spacer()
                if mine.count > 1 {
                    Button("Fix all \(mine.count)") { fix(mine) }
                        .font(.subheadline.weight(.semibold)).textCase(nil)
                        .hoverTarget()
                        .accessibilityIdentifier("upkeep-fix-all")
                }
            }
        }
        .task {
            while !Task.isCancelled {
                await model.untilBack()
                if let (api, ws) = await session() { await upkeep.load(api, ws: ws) }
                try? await Task.sleep(for: .seconds(30))
            }
        }
    }

    private var checkButton: some View {
        Button {
            Task { if let (api, ws) = await session() { await upkeep.check(api: api, ws: ws) } }
        } label: {
            if upkeep.checking { MarkLoader().controlSize(.small) } else { Text("Check now") }
        }
        .buttonStyle(.borderless)
        .disabled(upkeep.checking)
        .hoverTarget()
    }

    private func fix(_ needs: [PartNeed]) {
        let open = openURL
        Task {
            guard let (api, ws) = await session() else { return }
            upkeep.start(needs, api: api, ws: ws) { url in open(url) }
        }
    }

    private func session() async -> (API, String)? {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return nil }
        return (api, ws)
    }
}

/// One part that needs something: what and where, why, and its fix (or whose it is).
struct UpkeepRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let need: PartNeed
    @State private var form: SecretDraft?

    var body: some View {
        let progress = model.upkeep.progress[need.id]
        let mayFix = UpkeepModel.canFix(need, me: model.me?.handle, role: model.workspaceRole)
        HStack(spacing: Space.m) {
            Image(systemName: UpkeepModel.icon(need.part.kind)).font(.body).foregroundStyle(.secondary)
                .frame(width: 28)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                PartName(part: need.part, machine: need.machine, title: need.title, font: .body.weight(.semibold))
                Text(progress.map { AttributedString($0.words) }
                     ?? NamedLinks.linked("\(need.machine) · \(UpkeepModel.line(need.part, action: need.action))",
                                          [(need.machine, Ref.machine(need.machine))]))
                    .font(.subheadline)
                    .foregroundStyle(progress?.failed == true ? Tone.needsYou : Color.secondary)
                    .lineLimit(2)
            }
            Spacer(minLength: Space.s)
            if progress?.running == true {
                MarkLoader().controlSize(.small).accessibilityLabel(progress?.words ?? "Working")
            } else if mayFix {
                Button(need.verb) { fix() }
                    .buttonStyle(.bordered).controlSize(.small)
                    .hoverTarget()
                    .accessibilityIdentifier("upkeep-\(need.action)-\(need.part.id)")
            } else if let person = need.part.person, need.action == "auth" {
                RefLink(Ref.member(person)) { Text("@\(person)'s").font(.caption).foregroundColor(Tone.new) }
            } else if need.actions.isEmpty {
                Text("Failing").font(.caption.weight(.semibold)).foregroundStyle(Tone.needsYou)
            }
        }
        .padding(.vertical, Space.xs)
        .accessibilityElement(children: .contain)
        .secretForm($form)
    }

    private func fix() {
        if need.isForm {
            if let f = ExtensionForms.form(part: need.part.id, machine: need.machine, in: model.extensionForms) {
                form = SecretDraft(form: f)
            } else {
                model.notice = "\(need.machine) hasn't said what \(need.title) needs yet: try again in a minute"
            }
            return
        }
        let open = openURL
        Task {
            guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else {
                Perf.mark("fix not asked: no board or workspace")
                return
            }
            model.upkeep.start([need], api: api, ws: ws) { url in open(url) }
        }
    }
}

/// Everything one machine runs, by kind: the node, clients, extensions, behaviours, agent profiles and MCP servers, each
/// with its version and how it's doing (MB-32).
struct MachinePartsList: View {
    @Environment(AppModel.self) private var model
    let machine: String

    var body: some View {
        let parts = model.upkeep.parts(on: machine)
        if parts.isEmpty {
            Text(model.upkeep.loadedOnce ? "\(machine) hasn't reported what it runs yet." : "Loading…")
                .foregroundStyle(.secondary)
        }
        ForEach(["node", "client", "extension", "behavior", "profile", "mcp"], id: \.self) { kind in
            let some = parts.filter { $0.kind == kind && $0.parent == nil }
            if !some.isEmpty {
                Section(UpkeepModel.kindTitle(kind)) {
                    ForEach(some, id: \.id) { p in
                        PartRow(part: p)
                        ForEach(parts.filter { $0.parent == p.id }, id: \.id) { PartRow(part: $0).padding(.leading, Space.xl) }
                    }
                }
            }
        }
        if parts.contains(where: { $0.id == "extension/rota" }) {
            Section("Claude accounts") { MachineAccountsPane(machine: machine) }   // its accounts and their limits (MB-44)
        }
    }
}

/// A machine's Claude accounts: rota's accounts pane there, the one version of them (P5; James, 5179
/// [5635], shipwright [5755]), or the line saying no node runs rota. A list row has no height of its
/// own, so the pane gets one and scrolls inside it.
struct MachineAccountsPane: View {
    let machine: String
    @State private var slot = UUID()

    var body: some View {
        ExtensionPane(slot: slot, request: .accounts(source: "rota/accounts@\(machine)"), isGone: { true })
            .frame(height: 380)
            .listRowInsets(EdgeInsets())
    }
}

/// One part: its name and version, and its state in the board's colours (failing red, needing
/// something warm, fine quiet). An agent profile's newer version waiting for an owner's OK says so (AP6, MB-404).
struct PartRow: View {
    let part: BoardV1.Part

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: UpkeepModel.icon(part.kind)).foregroundStyle(.secondary).frame(width: 24)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                PartName(part: part, title: part.name ?? part.id, font: .body)
                if let line = detail { Text(line).font(.caption).foregroundStyle(.secondary).lineLimit(2) }
            }
            Spacer(minLength: Space.s)
            Text(status.words).font(.caption.weight(.semibold)).foregroundStyle(status.tone)
        }
        .accessibilityElement(children: .combine)
    }

    private var detail: String? { Self.detail(part) }
    private var status: (words: String, tone: Color) { Self.status(part) }

    /// Its version and why; with a version waiting for an OK, its version alone (the status on the right says the rest:
    /// loupe, thread 7431 [13530]).
    static func detail(_ part: BoardV1.Part) -> String? {
        var bits: [String] = []
        if let v = part.version { bits.append(v) }
        if pending(part) == nil, let why = part.why, !why.isEmpty {
            bits.append(why)
        }
        return bits.isEmpty ? nil : bits.joined(separator: " · ")
    }

    /// A newer version held for an OK, unless it's failing (then why it fails says more).
    static func pending(_ part: BoardV1.Part) -> String? {
        guard part.state != "failing", let p = part.pending, !p.isEmpty else { return nil }
        return p
    }

    static func status(_ part: BoardV1.Part) -> (words: String, tone: Color) {
        if part.state == "failing" { return ("Failing", Tone.needsYou) }
        if let first = part.needs?.first {
            return (first == "update" ? "Update" : first == "auth" ? "Sign in" : "Restart", Tone.warm)
        }
        if let pending = pending(part) { return ("\(pending) waits for OK", Tone.warm) }
        switch part.state {
        case "stopped": return ("Stopped", .secondary)
        case "unknown": return ("Unknown", .secondary)
        default: return ("OK", Tone.done)
        }
    }
}

/// A part's name: a link to the extension it is or belongs to, or to the machine for its node (MB-660); words for
/// the rest (a client, a behaviour, a profile, an MCP server have no page of their own).
struct PartName: View {
    let part: BoardV1.Part
    var machine: String? = nil
    let title: String
    let font: Font

    var body: some View {
        if let url = Self.url(part, machine: machine) {
            RefLink(url) { Text(title).font(font).foregroundColor(Tone.new).lineLimit(1) }
        } else {
            Text(title).font(font).lineLimit(1)
        }
    }

    /// "extension/rota" and "extension/rota/account" open rota; a node its machine, when the row isn't the machine's own
    static func url(_ part: BoardV1.Part, machine: String?) -> URL? {
        let bits = part.id.split(separator: "/")
        if bits.first == "extension", bits.count > 1 { return Ref.ext(String(bits[1])) }
        if part.kind == "node", let machine { return Ref.machine(machine) }
        return nil
    }
}

/// A line that names things (a machine, an extension, someone), each name a link to it the first time it's there,
/// tinted as a post's links are (MB-660; as PeopleLinks does for people). The rest stays as drawn.
enum NamedLinks {
    static func linked(_ text: String, _ names: [(String, URL)]) -> AttributedString {
        var out = AttributedString(text)
        for (name, url) in names where !name.isEmpty {
            guard let r = out.range(of: name), out[r].link == nil else { continue }
            out[r].link = url
            out[r].foregroundColor = Tone.new
        }
        return out
    }
}

// MB-660 part C: stand-ins for refchip's Ref builders (the addresses of thread 22629 [22754]), so the places that
// name these kinds link now; they go when refchip's head is merged and its own builders take their place.
extension Ref {
    /// pointman://machine/mac-m4: a machine and its node, by name
    static func machine(_ name: String) -> URL { stand("machine", name) }
    /// pointman://project/MB: a project's board, by key
    static func project(_ key: String) -> URL { stand("project", key) }
    /// pointman://run/run_5611
    static func run(_ id: String) -> URL { stand("run", id) }
    /// pointman://extension/youtube: an extension, by its bare id
    static func ext(_ id: String) -> URL { stand("extension", id) }
    /// pointman://pane/pane_12: an open panel on a device
    static func pane(_ id: String) -> URL { stand("pane", id) }
    /// pointman://call/call_5
    static func call(_ id: String) -> URL { stand("call", id) }
    /// pointman://terminal/term_3
    static func terminal(_ id: String) -> URL { stand("terminal", id) }
    /// pointman://secret/sec_4: a vault item (its name is the label, never its value)
    static func secret(_ id: String) -> URL { stand("secret", id) }

    private static func stand(_ kind: String, _ id: String) -> URL {
        var c = URLComponents()
        c.scheme = "pointman"
        c.host = kind
        c.percentEncodedPath = "/" + (id.addingPercentEncoding(withAllowedCharacters: CharacterSet.urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))) ?? id)
        return c.url ?? URL(string: "pointman://\(kind)")!
    }
}
