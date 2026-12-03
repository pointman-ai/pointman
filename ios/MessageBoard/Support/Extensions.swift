import SwiftUI

// Settings › Extensions (MB-239; James, channel 2650 [3287]: no separate integrations): everything
// added to Pointman, from one list (GET /v1/workspaces/{ws}/extensions, patchbay's MB-237). Each says
// what it adds (commands, tools for agents, link pills, an MCP server, guidance, accounts), where it
// runs (on your machines' nodes, or in core, like GitHub, whose webhooks arrive with every machine
// off) and whether it needs you: a sign-in, or a node where it's failing, in red and first. The
// workspace's MCP servers are among them (kind `mcp`; James, channel 10562 [10780]), each with Add MCP
// Server…'s form to change it, and the harnesses agents run on (kind `harness`: Claude Code, Codex CLI,
// Gemini CLI; James, channel 10399 [10869]), each yours or added on each machine, and the agent profiles /spawn makes
// agents from (kind `profile`, MB-403), each with the agents spawned from it. A kind this app doesn't know
// (a newer core's) is a plain row, and the rest of the list loads as ever (loupe, channel 10873 [11045]). An
// install goes to every machine unless you pick one. Viewing what an extension makes needs nothing on this
// device: its results are kinds the apps already draw. Shared with the Mac.

struct ExtensionsSection: View {
    @Environment(AppModel.self) private var model
    @Environment(\.settingStops) private var stops
    /// the marketplace's cards of what's here: each row's icon (EXT-89)
    @State private var cards = MarketplaceStore()
    @State private var gitHubOpen = false
    /// the Mac's MCP server form, shown in place of the list while it's open
    @State private var editing: McpEditing?
    /// a link's form was opened (once: the list comes back after it)
    @State private var asked = false

    var body: some View {
        if model.extensionsFailure?.status != 404 {         // a core from before API v1 has none
            #if os(macOS)
            if let editing {
                McpServerForm(original: editing.server) { saved in close(saved: saved) }
            } else {
                list
            }
            #else
            list
            #endif
        }
    }

    private var list: some View {
        Group {
            extensions
            profiles
        }
    }

    private var extensions: some View {
        Section {
            let ordered = ExtensionList.ordered((model.extensions ?? []).filter { !ExtensionList.isProfile($0) })
            let first = ordered.first?.id
            ForEach(ordered, id: \.id) { e in
                if !ExtensionList.isKnown(e) {
                    UnknownExtensionRow(ext: e, stop: e.id == first ? SettingsItem.extensions.id : nil)
                } else if let server = McpServer(e) {
                    McpServerListRow(server: server, canEdit: canEdit,
                                     stop: e.id == first ? SettingsItem.extensions.id : "agents.extension.\(e.id)") { edit(server) }
                } else if ExtensionList.isHarness(e) {
                    HarnessRow(ext: e, card: cards.card(for: e), canEdit: canEdit, machines: machines,
                              stop: e.id == first ? SettingsItem.extensions.id : nil) { change in
                        try await apply(change, to: e)
                    }
                } else if e.id == "github" {
                    gitHub(e, first: e.id == first)
                } else {
                    ExtensionRow(ext: e, card: cards.card(for: e), canEdit: canEdit, machines: machines,
                                 stop: e.id == first ? SettingsItem.extensions.id : nil) { change in
                        try await apply(change, to: e)
                    } reload: {
                        await follow(e) { ExtensionList.signedIn($0) != nil }
                    }
                }
            }
            if model.extensions != nil, ordered.isEmpty {
                Text("None yet.").foregroundStyle(.secondary)
            }
            if model.extensions == nil, let failure = model.extensionsFailure {
                Label("Can't load them: \(failure.message)", systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                Button("Try Again") { Task { await model.refreshExtensions() } }
            } else if model.extensions == nil {
                MarkLoader().controlSize(.small)
            }
            if canEdit { addRow }
        } header: {
            // the loads hang on the header: on the Section they ran once for each row (mcpapps, channel 10562 [10644])
            Text("Extensions")
                .task {
                    await model.refreshExtensions()
                    #if os(macOS)
                    openAsked()
                    #endif
                    // where a node doesn't run a server (its health's mcp-server/<name> parts), and a profile's
                    // version waiting for an OK (its extension/<id> parts' `pending`), with its upgrade card
                    if let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) { await model.upkeep.load(api, ws: ws) }
                    await model.loadApprovals()
                }
                // their icons: the cards of each one's publisher, again for one added since
                .task(id: (model.extensions ?? []).filter(Marketplace.isInstalled).map(\.id)) {
                    await cards.loadOwned(model.extensions)
                }
        } footer: {
            Text("Anything added to Pointman, MCP servers and the harnesses agents run on too. Some run on your machines' nodes, some in core. What they make shows here with nothing to install.")
        }
    }

    /// The agent profiles (MB-403), a kind of their own: agents packaged to share, each with where it's installed and
    /// the agents spawned from it. Only once the workspace has one.
    @ViewBuilder private var profiles: some View {
        let profiles = ExtensionList.ordered((model.extensions ?? []).filter(ExtensionList.isProfile))
        if !profiles.isEmpty {
            Section {
                ForEach(profiles, id: \.id) { e in
                    ExtensionRow(ext: e, card: cards.card(for: e), canEdit: canEdit, machines: machines) { change in
                        try await apply(change, to: e)
                    }
                }
            } header: {
                Text("Agent profiles")
            } footer: {
                Text("Agents packaged to share, from the marketplace or a repo. /spawn <name> --profile <profile> makes an agent from one on a machine it's added to.")
            }
        }
    }

    private var canEdit: Bool { model.canEditAgents }

    /// The machines whose nodes are online: where an extension can be added.
    private var machines: [String] {
        var seen = Set<String>()
        return (model.nodes ?? []).filter(\.online).map(\.machine).filter { seen.insert($0).inserted }.sorted()
    }

    /// Add MCP Server…: the form, in place on the Mac, pushed on iOS.
    @ViewBuilder private var addRow: some View {
        #if os(macOS)
        Button("Add MCP Server…") { add() }
            .settingStop(SettingsItem.addMcpServer.id, activate: { add() })
            .accessibilityIdentifier("mcp-add")
        #else
        NavigationLink {
            McpServerScreen(original: nil)
        } label: {
            Label("Add MCP Server", systemImage: "plus")
        }
        .accessibilityIdentifier("mcp-add")
        #endif
    }

    /// GitHub opens its own screen: accounts to connect, and which channel follows which repo.
    @ViewBuilder private func gitHub(_ e: BoardV1.Extension, first: Bool) -> some View {
        #if os(iOS)
        NavigationLink {
            GitHubSettingsView().onDisappear { Task { await model.refreshExtensions() } }
        } label: {
            ExtensionRow(ext: e, card: cards.card(for: e)).accessibilityElement(children: .combine)
        }
        #else
        ExtensionRow(ext: e, card: cards.card(for: e), stop: first ? SettingsItem.extensions.id : nil, manage: { gitHubOpen = true })
            .sheet(isPresented: $gitHubOpen, onDismiss: { Task { await model.refreshExtensions() } }) {
                NavigationStack {
                    GitHubSettingsView()
                        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { gitHubOpen = false } } }
                }
                .frame(minWidth: 460, minHeight: 520)
            }
        #endif
    }

    // MARK: the Mac's form

    #if os(macOS)
    /// A link's form, as the page opens: `pointman://settings/agents#agents.mcp-add` opens Add,
    /// `…#mcp.server.<name>.edit` that server's form (the list known by then).
    private func openAsked() {
        guard !asked, let target = SettingsNav.shared.target else { return }
        asked = true
        if target == SettingsItem.addMcpServer.id {
            add()
        } else if target.hasSuffix(".edit"), let s = model.mcpServers.first(where: { "mcp.server.\($0.name).edit" == target }) {
            edit(s)
        }
    }
    #endif

    private func add() {
        SettingsNav.shared.form = true
        editing = McpEditing(server: nil)
        stops?.current.wrappedValue = McpServerForm.firstStop(adding: true)
    }

    private func edit(_ s: McpServer) {
        SettingsNav.shared.form = true
        editing = McpEditing(server: s)
        stops?.current.wrappedValue = McpServerForm.firstStop(adding: false)
    }

    /// The form's done: back to the list, on the server it was about (or Add, for a cancelled one).
    private func close(saved: McpServer?) {
        let was = editing?.server
        editing = nil
        SettingsNav.shared.form = false
        SettingsNav.shared.typing = false
        SettingsNav.shared.formKeys = nil
        // a field of the form may have had the keys: the page has them again once the list is back
        if let stops { DispatchQueue.main.async { stops.focusPage() } }
        let first = ExtensionList.ordered((model.extensions ?? []).filter { !ExtensionList.isProfile($0) }).first?.id
        stops?.current.wrappedValue = (saved ?? was).map { $0.name == first ? SettingsItem.extensions.id : "agents.extension.\($0.name)" }
            ?? SettingsItem.addMcpServer.id
    }
}

extension ExtensionsSection {
    /// Adds or removes it on its machines, then follows the list until the nodes say so.
    func apply(_ change: ExtensionList.Change, to e: BoardV1.Extension) async throws {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        guard let ws = try await model.workspaceID(v1) else { return }
        switch change {
        case .add(let nodes): try await v1.install(e.id, on: nodes, in: ws)
        case .remove(let nodes): try await v1.remove(e.id, from: nodes, in: ws)
        }
        let online = machines
        await follow(e) { ExtensionList.done(change, $0, machines: online) }
    }

    /// Reads the list again every 3 s for a minute (nodes report every 10 s), until `until` says
    /// it's there: after an Add or Remove, or a sign-in page opening.
    func follow(_ e: BoardV1.Extension, until: (BoardV1.Extension) -> Bool) async {
        for _ in 0..<20 {
            try? await Task.sleep(for: .seconds(3))
            await model.refreshExtensions()
            if let now = model.extensions?.first(where: { $0.id == e.id }), until(now) { return }
        }
    }
}

enum ExtensionList {
    /// What an owner can do to an extension: add it to every machine or some, remove it from every one or some.
    enum Change: Equatable {
        case add(McpScope)
        case remove(McpScope)
    }

    /// Whether the list shows a change through: running on each machine it went to (every online one, for
    /// all), or gone from each.
    static func done(_ change: Change, _ e: BoardV1.Extension, machines online: [String]) -> Bool {
        let running = Set(runningOn(e))
        switch change {
        case .add(let to): return Set(to.isAll ? online : to.names).isSubset(of: running) && !running.isEmpty
        case .remove(let from): return from.isAll ? running.isEmpty : running.isDisjoint(with: from.names)
        }
    }

    static func runsInCore(_ e: BoardV1.Extension) -> Bool { e.runsIn == "core" }

    /// The kinds this app knows how to show and change. `kind` is open (loupe, channel 10873 [11045]): a newer core
    /// may send another, which shows as a plain row, its name and that a newer app manages it.
    static let knownKinds: Set<String> = ["extension", "behaviour", "configuration", "mcp", "harness", "profile"]
    static func isKnown(_ e: BoardV1.Extension) -> Bool { knownKinds.contains(e.kind ?? "extension") }

    /// A harness agents run on (Claude Code, Codex CLI, Gemini CLI: James, channel 10399 [10869]).
    static func isHarness(_ e: BoardV1.Extension) -> Bool { e.kind == "harness" }

    /// An agent profile (MB-396): `/spawn <name> --profile <id>` makes an agent from it; `agents` are those it made.
    static func isProfile(_ e: BoardV1.Extension) -> Bool { e.kind == "profile" }

    /// A profile's `[agent]` table, as the list gives it (`profile`; patchbay, channel 7431 [13379]); a core
    /// from before that gives only its id and name.
    static func profile(_ e: BoardV1.Extension) -> AgentProfile? {
        guard isProfile(e) else { return nil }
        let agent = e.profile
        func text(_ s: String?) -> String? { s.flatMap { $0.isEmpty ? nil : $0 } }
        return AgentProfile(id: e.id, name: e.name, version: e.version, description: text(agent?.description),
                            harnesses: agent?.harnesses ?? [], harness: text(agent?.harness), model: text(agent?.model))
    }

    /// The workspace's agent profiles, by id.
    static func profiles(_ list: [BoardV1.Extension]?) -> [AgentProfile] {
        (list ?? []).compactMap(profile).sorted { $0.id < $1.id }
    }

    /// A profile's newer version that waits for an owner's OK (AP6, MB-404): the `pending` its machines' health gives.
    static func pending(_ e: BoardV1.Extension, in machines: [BoardV1.NodeHealth]) -> String? {
        guard isProfile(e) else { return nil }
        return machines.lazy.flatMap(\.parts).first { $0.id == "extension/\(e.id)" && $0.pending?.isEmpty == false }?.pending
    }

    /// Its upgrade card for that version, among those waiting on you.
    static func upgradeCard(for e: BoardV1.Extension, version: String, in approvals: [Approval]) -> Approval? {
        approvals.first { $0.upgrade?.profile == e.id && $0.upgrade?.to == version }
    }

    /// What an agent from it runs in: "Claude Code (opus), or Codex".
    static func runsIn(_ p: AgentProfile, catalogue: [BoardV1.Extension] = []) -> String? {
        guard let first = p.defaultHarness else { return nil }
        let others = p.harnesses.filter { $0 != first }.map { AgentSettings.harness($0, catalogue: catalogue) }
        return AgentSettings.harness(first, catalogue: catalogue) + (p.model.map { " (\($0))" } ?? "") + (others.isEmpty ? "" : ", or " + list(others))
    }

    /// A harness on one machine: added by Pointman (`pm add`'s copy, which Add and Remove change), or the person's
    /// own (Homebrew, npm, Claude's installer), which Pointman leaves alone.
    struct HarnessOn: Equatable {
        let machine: String
        let added: Bool
        /// how the person installed theirs: cask, formula, npm, native, nix, other
        let how: String
        let version: String?
    }

    /// Each machine with the harness, once each, as its node said.
    static func harnessOn(_ e: BoardV1.Extension) -> [HarnessOn] {
        var seen = Set<String>()
        return (e.nodes ?? []).compactMap { n in
            let machine = n.machine ?? n.node
            guard seen.insert(machine).inserted else { return nil }
            let how = n.status?.object?["how"]?.string ?? ""
            return HarnessOn(machine: machine, added: how == "pointman", how: how,
                            version: n.version.flatMap { $0.isEmpty ? nil : $0 })
        }
    }

    /// Machines where Pointman added it: the only ones Remove takes it from.
    static func addedOn(_ e: BoardV1.Extension) -> [String] { harnessOn(e).filter(\.added).map(\.machine) }

    /// One machine's line: "mac-m4: yours (a Homebrew cask)", "nixos: added, 0.154.0".
    static func harnessLine(_ c: HarnessOn) -> String {
        if c.added { return "\(MachineNames.shared.name(c.machine)): added" + (c.version.map { ", \($0)" } ?? "") }
        let how: String? = switch c.how {
        case "cask": "a Homebrew cask"
        case "formula": "Homebrew"
        case "npm": "npm"
        case "native": "Claude's installer"
        case "nix": "nix"
        default: nil
        }
        return "\(MachineNames.shared.name(c.machine)): yours" + (how.map { " (\($0))" } ?? "")
    }
    static func isBehaviour(_ e: BoardV1.Extension) -> Bool { (e.adds ?? []).contains("guidance") }

    /// Machines with the app it drives but not the extension: "Blender is installed on studio".
    static func couldAdd(_ e: BoardV1.Extension) -> [String] { e.couldAdd ?? [] }

    /// Machines it's on (once each: a machine can have two nodes), to remove it from.
    static func installedOn(_ e: BoardV1.Extension) -> [String] {
        var seen = Set<String>()
        return (e.nodes ?? []).compactMap { $0.machine ?? $0.node }.filter { seen.insert($0).inserted }
    }

    /// Machines where it's running (a harness: installed).
    static func runningOn(_ e: BoardV1.Extension) -> [String] {
        var seen = Set<String>()
        return (e.nodes ?? []).filter { $0.state == "running" || $0.state == "installed" }.compactMap(\.machine)
            .filter { seen.insert($0).inserted }
    }

    /// Online machines it could be added to: not there yet. Not for one in core.
    static func addable(_ e: BoardV1.Extension, machines: [String]) -> [String] {
        guard !runsInCore(e) else { return [] }
        let on = Set(installedOn(e))
        return machines.filter { !on.contains($0) }
    }

    /// Ones that need you first, then ready ones, then the rest, each by name.
    static func ordered(_ list: [BoardV1.Extension]) -> [BoardV1.Extension] {
        func rank(_ e: BoardV1.Extension) -> Int {
            if problem(e) != nil { return 0 }
            switch e.state { case "ready": return 1; case "available": return 2; default: return 3 }
        }
        return list.sorted { (rank($0), $0.name) < (rank($1), $1.name) }
    }

    /// What it adds, in words: "Commands · Tools for agents · Link pills".
    static func adds(_ e: BoardV1.Extension) -> String? {
        let words = (e.adds ?? []).compactMap { a -> String? in
            switch a {
            case "commands": "Commands"
            case "tools": "Tools for agents"
            case "events": "Events"
            case "mcp": "An MCP server"
            case "guidance": "Guidance for agents"
            case "links": "Link pills"
            case "accounts": "Accounts"
            default: nil
            }
        }
        return words.isEmpty ? nil : words.joined(separator: " · ")
    }

    /// Where it is: "In core, so it works with every machine off", "On studio and nixos",
    /// "On for @loupe and @cairn", "Not on a machine yet".
    static func place(_ e: BoardV1.Extension) -> String {
        if let gitHub = GitHub.place(e) { return gitHub }
        if runsInCore(e) { return "In core, so it works with every machine off" }
        if isBehaviour(e) {
            let agents = (e.agents ?? []).map { "@" + $0 }
            return agents.isEmpty ? "Not on for any agent yet" : "On for " + list(agents)
        }
        if isProfile(e) {                   // where it's installed (a spawn needs it there), and who's from it
            let at = installedOn(e), agents = (e.agents ?? []).map { "@" + $0 }
            return (at.isEmpty ? "Not on a machine yet" : "On " + list(at)) + " · "
                + (agents.isEmpty ? "no agent from it yet" : list(agents) + (agents.count == 1 ? " is" : " are") + " from it")
        }
        let at = installedOn(e)
        return at.isEmpty ? "Not on a machine yet" : "On " + list(at)
    }

    /// The version its row shows: what its machines run (the oldest one's), else the catalogue's; none for core's own
    /// "1" (James, channel 9921 [14478]: the catalogue's newest said GitHub 0.1.0 with the machines on 0.6.1).
    static func version(_ e: BoardV1.Extension) -> String? {
        Marketplace.lowest(e).flatMap { $0.contains(".") ? $0 : nil }
    }

    /// What needs you, if anything: "Needs you to sign in", "Not working on studio".
    static func problem(_ e: BoardV1.Extension) -> String? {
        let failing = (e.nodes ?? []).filter { $0.state == "failed" }.compactMap { $0.machine ?? $0.node }
        if !failing.isEmpty { return "Not working on " + list(failing) }
        if e.state == "needs_sign_in" { return e.signIn?.per == "workspace" ? "Not connected" : "Needs you to sign in" }
        return nil
    }

    /// For one you sign in to yourself (an MCP server like Spacesheep): where yours works.
    static func signedIn(_ e: BoardV1.Extension) -> String? {
        guard let s = e.signIn, s.per == "person", s.signedIn else { return nil }
        let on = s.machines ?? []
        return on.isEmpty ? "You're signed in" : "You're signed in on " + list(on)
    }

    /// Whether it has a sign-in to offer you: yours isn't done, or a machine runs it that yours
    /// doesn't cover (an MCP server's tokens are sealed to the machine that signed in). Not GitHub,
    /// which has its own screen.
    static func offersSignIn(_ e: BoardV1.Extension) -> Bool {
        guard let s = e.signIn, e.id != "github" else { return false }
        if !s.signedIn { return true }
        guard s.per == "person" else { return false }
        return !Set(runningOn(e)).subtracting(s.machines ?? []).isEmpty
    }

    static func list(_ items: [String]) -> String {
        items.count < 2 ? items.joined() : items.dropLast().joined(separator: ", ") + " and " + items.last!
    }

    // MARK: what a row names, as links (MB-660)

    /// `place` with each machine, agent and GitHub account it names opening it; the same words.
    static func placeParts(_ e: BoardV1.Extension) -> [RefWords.Part] {
        if let gitHub = GitHub.placeParts(e) { return gitHub }
        if runsInCore(e) { return [.words(place(e))] }
        if isBehaviour(e) {
            let agents = agentRefs(e)
            return agents.isEmpty ? [.words("Not on for any agent yet")] : [.words("On for ")] + RefWords.list(agents)
        }
        if isProfile(e) {
            let at = installedOn(e), agents = agentRefs(e)
            let on: [RefWords.Part] = at.isEmpty ? [.words("Not on a machine yet")] : [.words("On ")] + RefWords.list(machineRefs(at))
            let from: [RefWords.Part] = agents.isEmpty ? [.words("no agent from it yet")]
                : RefWords.list(agents) + [.words((agents.count == 1 ? " is" : " are") + " from it")]
            return on + [.words(" · ")] + from
        }
        let at = installedOn(e)
        return at.isEmpty ? [.words("Not on a machine yet")] : [.words("On ")] + RefWords.list(machineRefs(at))
    }

    /// `problem` with the machines it's failing on as links.
    static func problemParts(_ e: BoardV1.Extension) -> [RefWords.Part]? {
        let failing = (e.nodes ?? []).filter { $0.state == "failed" }.compactMap { $0.machine ?? $0.node }
        if !failing.isEmpty { return [.words("Not working on ")] + RefWords.list(machineRefs(failing)) }
        return problem(e).map { [.words($0)] }
    }

    /// `signedIn` with the machines yours works on as links.
    static func signedInParts(_ e: BoardV1.Extension) -> [RefWords.Part]? {
        guard let s = e.signIn, s.per == "person", s.signedIn else { return nil }
        let on = s.machines ?? []
        return on.isEmpty ? [.words("You're signed in")] : [.words("You're signed in on ")] + RefWords.list(machineRefs(on))
    }

    /// "Installed on studio, nixos; add it for the agents there?", each machine a link.
    static func couldAddParts(_ machines: [String]) -> [RefWords.Part] {
        var out: [RefWords.Part] = [.words("Installed on ")]
        for (i, m) in machines.enumerated() {
            if i > 0 { out.append(.words(", ")) }
            out.append(.ref(m, Ref.machine(m)))
        }
        return out + [.words("; add it for the agents there?")]
    }

    /// A harness's line on one machine, its machine a link: "mac-m4: yours (a Homebrew cask)".
    static func harnessParts(_ c: HarnessOn) -> [RefWords.Part] {
        let line = harnessLine(c)
        return [.ref(c.machine, Ref.machine(c.machine)), .words(String(line.dropFirst(c.machine.count)))]
    }

    static func machineRefs(_ names: [String]) -> [(String, URL)] { names.map { ($0, Ref.machine($0)) } }

    /// its agents (a behaviour's, or a profile's), each "@handle" opening its profile
    static func agentRefs(_ e: BoardV1.Extension) -> [(String, URL)] { (e.agents ?? []).map { ("@" + $0, Ref.member($0)) } }

    /// A symbol for a known extension, else one for what it adds.
    static func icon(_ e: BoardV1.Extension) -> String {
        if e.kind == "mcp" { return e.command != nil ? "terminal" : "globe" }      // as its row in Settings
        if let known = icon(id: e.id) { return known }
        if isProfile(e) { return "person.text.rectangle" }
        let adds = e.adds ?? []
        if adds.contains("guidance") { return "text.book.closed" }
        if adds.contains("mcp") { return "server.rack" }
        if adds.contains("accounts") { return "person.2.badge.key" }
        if adds.contains("links") { return "link" }
        return "puzzlepiece.extension"
    }

    /// A symbol for an extension the apps know (also its links' pills: ExtensionLinks).
    static func icon(id: String) -> String? {
        switch id {
        case "blender": return "cube"
        case "resolve": return "film"
        case "github": return "chevron.left.forwardslash.chevron.right"
        case "spacesheep": return "doc.richtext"
        case "rota": return "arrow.triangle.2.circlepath"
        default: return nil
        }
    }
}

/// An agent profile, as /spawn offers it and Settings › Extensions lists it: its `[agent]` table's parts the apps
/// show (docs/dev/extensions.md, "Agent profiles").
struct AgentProfile: Equatable, Hashable {
    let id: String
    let name: String
    let version: String
    /// what an agent from it is: its description, once spawned
    let description: String?
    /// the harnesses it runs on
    let harnesses: [String]
    /// its default harness, if it names one (else the first of `harnesses`)
    let harness: String?
    let model: String?

    var defaultHarness: String? { harness ?? harnesses.first }
}

/// Under a design's card, and on its page: "Open in Claude" (or Figma), where the design itself
/// lives. It opens in the browser, which has your claude.ai login (Claude Design, 868 [1827]).
struct WorkLink: View {
    let url: URL
    let label: String

    var body: some View {
        Link(destination: url) {
            Label(label, systemImage: "arrow.up.right.square").font(.subheadline.weight(.medium))
        }
        .buttonStyle(.borderless).tint(Tone.new)
        .accessibilityIdentifier("work-link")
        #if os(macOS)
        .clickable()
        .help(url.absoluteString)
        #endif
    }
}

/// One extension: what it is and adds, where it runs, what needs you, and what you can do here.
struct ExtensionRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let ext: BoardV1.Extension
    /// the marketplace's card for it: its icon (none: its monogram)
    var card: Marketplace.Card? = nil
    var canEdit = false
    /// online machines (an Add's choices)
    var machines: [String] = []
    /// its stop on the Mac's page (Return: its first action; ⌫: Remove from every machine), if not by its id
    var stop: String? = nil
    var change: (ExtensionList.Change) async throws -> Void = { _ in }
    /// reads the list again for a while (after a sign-in page opens)
    var reload: () async -> Void = {}
    /// on the Mac, where Settings has no pushes: opens its own screen in a sheet (GitHub)
    var manage: (() -> Void)? = nil
    @State private var signingIn = false
    @State private var problem: String?
    @State private var working: String?
    /// Remove's question: from every machine, or one
    @State private var removing: McpScope?
    @State private var account: SecretDraft?

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            ExtensionIcon(ext, card: card, size: ExtensionIcon.settingsSize)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    RefLink(ext.name, Ref.ext(ext.id))                     // its page in the manager (MB-660)
                        .settingRef(rowStop, Ref.ext(ext.id))
                    if let version = ExtensionList.version(ext) {          // what its machines run
                        Text(version).font(.mono(.caption)).foregroundStyle(.tertiary)
                    }
                }
                if let summary = ext.summary, !summary.isEmpty {
                    Text(summary).font(.caption).foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? 6 : 2)
                }
                if let adds = ExtensionList.adds(ext) {
                    Text(adds).font(.caption).foregroundStyle(.secondary)
                }
                if let profile = ExtensionList.profile(ext) {
                    if let runs = ExtensionList.runsIn(profile, catalogue: model.extensions ?? []) {
                        Text(runs).font(.caption).foregroundStyle(.secondary)
                    }
                    Text("/spawn <name> --profile \(profile.id)").font(.mono(.caption)).foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
                if let trouble = ExtensionList.problemParts(ext) {
                    RefWords(trouble, stop: rowStop + ".problem").font(.caption.weight(.medium)).foregroundStyle(Tone.needsYou)
                }
                if let pending {
                    Text(upgradeCard == nil ? "\(pending) waits for an owner's OK" : "\(pending) waits for your OK")
                        .font(.caption.weight(.medium)).foregroundStyle(Tone.warm)
                        .accessibilityIdentifier("extension-pending-\(ext.id)")
                }
                RefWords(ExtensionList.placeParts(ext), stop: rowStop + ".place").font(.caption).foregroundStyle(.secondary)
                if let yours = ExtensionList.signedInParts(ext) {
                    RefWords(yours, stop: rowStop + ".signed-in").font(.caption).foregroundStyle(.secondary)
                }
                if let problem {
                    Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
                }
                if let working {
                    Text(working).font(.caption).foregroundStyle(.secondary)
                } else if canEdit, !ExtensionList.couldAdd(ext).isEmpty {
                    addSuggestion
                }
            }
            Spacer(minLength: Space.s)
            actions
        }
        .settingStop(rowStop, activate: primary, delete: removeOnly)
        .accessibilityElement(children: .contain)
        .contextMenu {
            RefMenuItems(names)
            if canEdit {
                if offersAdd {
                    Button("Add on Every Machine") { add(.all) }
                    ForEach(ExtensionList.addable(ext, machines: machines), id: \.self) { m in
                        Button("Add Only on \(m)") { add(.some([m])) }
                    }
                }
                let on = ExtensionList.installedOn(ext)
                if !on.isEmpty, !ExtensionList.runsInCore(ext) {
                    Button("Remove from Every Machine", role: .destructive) { removing = .all }
                    if on.count > 1 {
                        ForEach(on, id: \.self) { m in
                            Button("Remove Only from \(m)", role: .destructive) { removing = .some([m]) }
                        }
                    }
                }
            }
        }
        .confirmationDialog("Remove \(ext.name) from \(removing.map(Self.machines) ?? "")?", isPresented: Binding(
            get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
            if let from = removing {
                Button("Remove", role: .destructive) { Task { await run(.remove(from), "Removing from \(Self.machines(from))…") } }
            }
        } message: {
            Text("Each node stops it and turns it off there. Agents on those machines lose what it adds; it can be added again.")
        }
        .secretForm($account)
    }

    /// its stop on the Mac's page; each thing it names is a stop after it
    private var rowStop: String { stop ?? "agents.extension.\(ext.id)" }

    /// what it names, for its menu: itself, then the machines, agents and accounts its lines name
    private var names: [RefTarget] {
        [RefTarget(model.look(extension: ext.id), Ref.ext(ext.id))]
            + RefWords.targets((ExtensionList.problemParts(ext) ?? []) + ExtensionList.placeParts(ext) + (ExtensionList.signedInParts(ext) ?? []))
    }

    /// A profile's version waiting for an OK, and its card when it's yours to decide.
    private var pending: String? { ExtensionList.pending(ext, in: model.upkeep.machines) }
    private var upgradeCard: Approval? {
        pending.flatMap { ExtensionList.upgradeCard(for: ext, version: $0, in: model.shownApprovals()) }
    }

    private func review(_ card: Approval) { model.approvalAsked = ApprovalAsked(id: card.id) }

    /// The buttons on the right: a profile's upgrade card, GitHub's screen, Sign In, Add Account, or Add on a machine.
    private var actions: some View {
        VStack(alignment: .trailing, spacing: Space.xs) {
            if let card = upgradeCard {
                Button("Review…") { review(card) }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Review \(ext.name)'s upgrade to \(card.upgrade?.to ?? "")")
                    .accessibilityIdentifier("extension-review-\(ext.id)")
            }
            if let manage {
                Button(ext.state == "needs_sign_in" ? "Connect…" : "Repos…", action: manage)
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Set up \(ext.name)")
            }
            if ExtensionList.offersSignIn(ext) {
                if signingIn {
                    MarkLoader().controlSize(.small)
                } else {
                    Button("Sign In") { Task { await signIn() } }
                        .buttonStyle(.borderless)
                        .accessibilityLabel("Sign in to \(ext.name)")
                }
            }
            if let form = model.extensionForms.first(where: { $0.ext == ext.id }) {
                Button("Add Account") { account = SecretDraft(form: form) }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Add an account to \(ext.name)")
            }
            if canEdit, working == nil, offersAdd {
                addButton
            }
        }
    }

    /// Return on the row (the Mac): the first of its buttons, as they're shown.
    private var primary: (() -> Void)? {
        if let card = upgradeCard { return { review(card) } }
        if let manage { return manage }
        if ExtensionList.offersSignIn(ext), !signingIn { return { Task { await signIn() } } }
        if let form = model.extensionForms.first(where: { $0.ext == ext.id }) { return { account = SecretDraft(form: form) } }
        if canEdit, working == nil, offersAdd { return { add(.all) } }
        return nil
    }

    /// ⌫ on the row (the Mac): Remove from every machine it's on, asking first.
    private var removeOnly: (() -> Void)? {
        guard canEdit, !ExtensionList.installedOn(ext).isEmpty, !ExtensionList.runsInCore(ext) else { return nil }
        return { removing = .all }
    }

    /// On no machine, not one a machine already has the app for (the suggestion says so), not in
    /// core and not a behaviour (that's turned on per agent).
    private var offersAdd: Bool {
        ExtensionList.installedOn(ext).isEmpty && ExtensionList.couldAdd(ext).isEmpty
            && !ExtensionList.runsInCore(ext) && !ExtensionList.isBehaviour(ext)
            && !ExtensionList.addable(ext, machines: machines).isEmpty
    }

    /// Add: to every machine (James, channel 10562 [10780]), or, from its menu, only to one.
    private var addButton: some View {
        Menu("Add") {
            Button("On Every Machine") { add(.all) }
            Divider()
            ForEach(ExtensionList.addable(ext, machines: machines), id: \.self) { m in
                Button("Only on \(m)") { add(.some([m])) }
            }
        } primaryAction: {
            add(.all)
        }
        .menuStyle(.button).buttonStyle(.borderless).fixedSize()
        .accessibilityLabel("Add \(ext.name) on every machine")
    }

    /// "Blender is installed on studio: Add". Viewing its results needs nothing; this lets agents there use it.
    private var addSuggestion: some View {
        let machines = ExtensionList.couldAdd(ext)
        return HStack(spacing: Space.s) {
            RefWords(ExtensionList.couldAddParts(machines), stop: rowStop + ".could-add")
                .font(.caption).foregroundStyle(.secondary)
            Button("Add") { add(.some(machines)) }
                .buttonStyle(.borderless).font(.caption.weight(.semibold))
                .accessibilityLabel("Add \(ext.name) on \(ExtensionList.list(machines))")
        }
    }

    private func add(_ to: McpScope) {
        Task { await run(.add(to), "Adding on \(Self.machines(to))…") }
    }

    /// "every machine", "studio and nixos".
    static func machines(_ scope: McpScope) -> String {
        scope.isAll ? "every machine" : ExtensionList.list(scope.names)
    }

    private func run(_ what: ExtensionList.Change, _ label: String) async {
        working = label
        defer { working = nil }
        do {
            try await change(what)
            problem = nil
        } catch {
            problem = "Didn't go through: \(LoadFailure(error).message)"
        }
    }

    /// Sign In: core picks the machine (the one running it that yours doesn't cover yet), its node
    /// makes the link, which opens in the browser; the page it ends on says how it went, and the
    /// list is read again for a minute to show it.
    private func signIn() async {
        guard let api = model.api else { return }
        signingIn = true
        defer { signingIn = false }
        do {
            let started = try await api.startSignIn(ext.id)
            if let link = started.url.flatMap(URL.init(string:)) {
                problem = nil
                openURL(link)
                Task { await reload() }
            } else if started.state == "failed" {
                problem = started.error ?? "The machine didn't make a sign-in link. Is its node running?"
            } else {
                problem = "Still waiting for the machine's sign-in link: try again in a moment."
            }
        } catch {
            problem = "Couldn't start signing in: \(LoadFailure(error).message)"
        }
    }
}

/// A harness agents run on (kind `harness`: Claude Code, Codex CLI, Gemini CLI; loupe, channel 10873 [11045]): on each
/// machine that has it, yours (its person installed it, and Pointman leaves it alone) or added (`pm add`'s copy). Add
/// puts Pointman's copy on machines without one; Remove takes it only from machines where it was added.
struct HarnessRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let ext: BoardV1.Extension
    /// the marketplace's card for it: its icon (none: its monogram)
    var card: Marketplace.Card? = nil
    var canEdit = false
    /// online machines (an Add's choices)
    var machines: [String] = []
    /// its stop on the Mac's page (Return: Add on every machine; ⌫: Remove where it was added), if not by its id
    var stop: String? = nil
    var change: (ExtensionList.Change) async throws -> Void = { _ in }
    @State private var problem: String?
    @State private var working: String?
    /// Remove's question: which machines Pointman's copy goes from
    @State private var removing: [String]?

    /// its stop on the Mac's page; each thing it names is a stop after it
    private var rowStop: String { stop ?? "agents.extension.\(ext.id)" }

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            ExtensionIcon(ext, card: card, size: ExtensionIcon.settingsSize)
            VStack(alignment: .leading, spacing: 2) {
                RefLink(ext.name, Ref.ext(ext.id))                         // its page in the manager (MB-660)
                    .settingRef(rowStop, Ref.ext(ext.id))
                if let summary = ext.summary, !summary.isEmpty {
                    Text(summary).font(.caption).foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? 6 : 2)
                }
                let on = ExtensionList.harnessOn(ext)
                if on.isEmpty {
                    Text("Not on a machine yet").font(.caption).foregroundStyle(.secondary)
                }
                ForEach(on, id: \.machine) { c in
                    RefWords(ExtensionList.harnessParts(c), stop: rowStop + ".on").font(.caption).foregroundStyle(.secondary)
                }
                if let problem {
                    Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
                }
                if let working {
                    Text(working).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: Space.s)
            if canEdit, working == nil {
                actions
            }
        }
        .settingStop(rowStop, activate: primary, delete: removeAdded)
        .accessibilityElement(children: .contain)
        .contextMenu {
            RefMenuItems([RefTarget(ext.name, Ref.ext(ext.id), symbol: RefKind.ext.glyph)]
                         + RefWords.targets(ExtensionList.harnessOn(ext).flatMap(ExtensionList.harnessParts)))
            if canEdit {
                if !addable.isEmpty {
                    Button("Add on Every Machine") { add(.all) }
                    ForEach(addable, id: \.self) { m in
                        Button("Add Only on \(m)") { add(.some([m])) }
                    }
                }
                ForEach(added, id: \.self) { m in
                    Button("Remove from \(m)", role: .destructive) { removing = [m] }
                }
            }
        }
        .confirmationDialog("Remove \(ext.name) from \(ExtensionList.list(removing ?? []))?", isPresented: Binding(
            get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
            if let from = removing {
                Button("Remove", role: .destructive) {
                    Task { await run(.remove(.some(from)), "Removing from \(ExtensionList.list(from))…") }
                }
            }
        } message: {
            Text("Pointman's copy goes from there, and agents there can't run on it until it's added again. One you installed yourself stays.")
        }
    }

    /// Online machines without it at all: where Add puts Pointman's copy.
    private var addable: [String] { ExtensionList.addable(ext, machines: machines) }
    /// Machines where Pointman added it: the only ones it's removed from.
    private var added: [String] { ExtensionList.addedOn(ext) }

    /// Add (every machine, or one from its menu), and Remove where it was added.
    private var actions: some View {
        VStack(alignment: .trailing, spacing: Space.xs) {
            if !addable.isEmpty {
                Menu("Add") {
                    Button("On Every Machine") { add(.all) }
                    Divider()
                    ForEach(addable, id: \.self) { m in
                        Button("Only on \(m)") { add(.some([m])) }
                    }
                } primaryAction: {
                    add(.all)
                }
                .menuStyle(.button).buttonStyle(.borderless).fixedSize()
                .accessibilityLabel("Add \(ext.name) on every machine")
            }
            if !added.isEmpty {
                Button("Remove") { removing = added }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Remove \(ext.name) from \(ExtensionList.list(added))")
            }
        }
    }

    /// Return on the row (the Mac): Add on every machine, when there's one to add it to.
    private var primary: (() -> Void)? {
        guard canEdit, working == nil, !addable.isEmpty else { return nil }
        return { add(.all) }
    }

    /// ⌫ on the row (the Mac): Remove from the machines it was added on, asking first.
    private var removeAdded: (() -> Void)? {
        guard canEdit, working == nil, !added.isEmpty else { return nil }
        return { removing = added }
    }

    private func add(_ to: McpScope) {
        Task { await run(.add(to), "Adding on \(ExtensionRow.machines(to))…") }
    }

    private func run(_ what: ExtensionList.Change, _ label: String) async {
        working = label
        defer { working = nil }
        do {
            try await change(what)
            problem = nil
        } catch {
            problem = "Didn't go through: \(LoadFailure(error).message)"
        }
    }
}

/// An extension of a kind this app doesn't know (a newer core's): its name, and that a newer Pointman manages it.
/// Nothing to do here; the rest of the list loads as ever (loupe, channel 10873 [11045]).
struct UnknownExtensionRow: View {
    let ext: BoardV1.Extension
    /// its stop on the Mac's page, if not by its id
    var stop: String? = nil

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            ExtensionIcon(ext, card: nil, size: ExtensionIcon.settingsSize)
            VStack(alignment: .leading, spacing: 2) {
                Text(ext.name)
                Text("Update Pointman to manage this").font(.caption).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
        }
        .settingStop(stop ?? "agents.extension.\(ext.id)")
        .accessibilityElement(children: .combine)
    }
}
