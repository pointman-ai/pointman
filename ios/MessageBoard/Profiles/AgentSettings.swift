import SwiftUI

// How an agent runs, on its profile (core's agent registry on API v1, channel 1809 [1865]): the agent
// profile it was spawned from (MB-403), the machine whose node runs it, its folder, harness and model, its
// tools, whether it's resident, its limits, and where those came from; then the workspace's notes for it
// (MB-404), which its runs get after its persona, and its voice in calls (VOICE-8, Profiles/VoicePicker.swift). Owners
// and admins edit them here;
// the agent's machine still checks every wake against its own allowed folders and harnesses, so an edit
// can't make a machine run anything it hasn't allowed. Shared with the Mac.

struct AgentSettingsSection: View {
    @Environment(AppModel.self) private var model
    let handle: String
    @State private var agent: BoardV1.Agent?
    @State private var canEdit = false
    @State private var failure: String?
    @State private var missing = false
    /// the notes' editor, open with its draft
    @State private var notesDraft: NotesDraft?
    /// the voice picker, open
    @State private var pickingVoice = false

    var body: some View {
        if !missing {
            settings
            if let agent { notes(agent) }
        }
    }

    private var settings: some View {
        Section {
            if let agent {
                if let profile = agent.profile {
                    AgentProfileRow(id: profile)
                }
                ForEach(AgentSettings.rows(agent, catalogue: model.extensions ?? []), id: \.0) { label, value in
                    if label == "Machine", let machine = agent.machine, !machine.isEmpty {
                        LabeledContent(label) {                         // its machine, with its state (MB-660)
                            RefChip(model.look(machine: machine), url: Ref.machine(machine))
                        }
                    } else if label == "Harness" {
                        LabeledContent(label) {                         // its harness is an extension: its page (MB-691)
                            HStack(spacing: Space.xs) {
                                let harness = AgentSettings.harnessExtension(agent.harness)
                                RefChip(model.look(extension: harness), url: Ref.ext(harness))
                                if let m = agent.model, !m.isEmpty { Text("model \(m)").foregroundStyle(.secondary) }
                            }
                        }
                    } else {
                        LabeledContent(label, value: value)
                    }
                }
                AgentVoiceRow(agent: agent, canEdit: canEdit) { pickingVoice = true }
                if agent.resident == true, let machine = agent.machine, model.canOpenTerminals {
                    Button {
                        Task { await model.openTerminal(.session(handle, on: machine)) }
                    } label: {
                        TerminalButtonLabel(title: "Open session", symbol: "apple.terminal")
                    }
                    .accessibilityIdentifier("profile-open-session")
                }
                if canEdit {
                    NavigationLink {
                        AgentSettingsEditor(agent: agent, machines: model.machines.map(\.machine)) { changes in
                            try await save(changes)
                        }
                    } label: {
                        #if os(macOS)
                        // a Mac list draws a link as plain text, like the rows above it: in the tint, with its chevron,
                        // it reads as something to open
                        HStack {
                            Text("Edit how it runs").foregroundStyle(Tone.new)
                            Spacer()
                            Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                        }
                        .contentShape(Rectangle())
                        #else
                        Text("Edit how it runs")
                        #endif
                    }
                }
            } else if let failure {
                Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                Button("Try Again") { Task { await load() } }
            } else {
                MarkLoader()
            }
        } header: {
            Text("How it runs")
                // ⌥⌘L on the Mac: its machine, its profile, who last edited it and the extensions it has (MB-660)
                .refTargets("How @\(handle) runs", (agent.map(AgentSettings.targets) ?? [])
                            + AgentExtensions.granted(to: handle, in: model.extensions ?? []).map { RefTarget(model.look(extension: $0.id), Ref.ext($0.id)) },
                            level: .header)
        } footer: {
            if let agent {
                if let by = agent.updatedBy, agent.source == "core" {     // who edited it opens their profile (MB-660)
                    RefWords(AgentSettings.sourceParts(agent, by: by))
                } else {
                    Text(AgentSettings.source(agent))
                }
            }
        }
        .task(id: handle) { await load() }
        .onChange(of: model.agentUpdated) { _, a in if let a, a.handle == handle { agent = a } }
        .onReceive(NotificationCenter.default.publisher(for: .chooseVoice)) { note in      // the Mac's Choose Voice…
            if note.object as? String == handle, agent != nil, canEdit { pickingVoice = true }
        }
        .sheet(isPresented: $pickingVoice) {
            if let agent, let api = model.api {
                VoicePicker(agent: agent, desk: VoiceDesk.make(api, agent), saved: { self.agent = $0 }, close: { pickingVoice = false })
            }
        }
    }

    /// The workspace's notes for it (AP6, MB-404; patchbay, channel 7431 [13456]): its runs get them after its persona,
    /// under "Notes from your workspace", and an upgrade of its profile leaves them alone. Owners and admins edit them.
    private func notes(_ agent: BoardV1.Agent) -> some View {
        Section {
            if let text = agent.notes, !text.isEmpty {
                Text(text).textSelection(.enabled).accessibilityIdentifier("agent-notes")
            } else {
                Text("None yet.").foregroundStyle(.secondary)
            }
            if canEdit {
                Button(agent.notes?.isEmpty == false ? "Edit notes" : "Add notes") {
                    notesDraft = NotesDraft(text: agent.notes ?? "")
                }
                .accessibilityIdentifier("agent-notes-edit")
            }
        } header: {
            Text("Notes from your workspace")
        } footer: {
            Text("What @\(agent.handle) should know here, added to every run after its persona. Upgrades of its profile leave them alone.")
        }
        .sheet(item: $notesDraft) { draft in
            AgentNotesEditor(handle: agent.handle, original: draft.text) { text in
                try await save(AgentNotes.changes(text))
            }
        }
    }

    private func load() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            agent = try await v1.agent(handle, in: ws)
            canEdit = model.canEditAgents
            failure = nil
        } catch let e as BoardV1.Failure where e.status == 404 {
            missing = true                          // not in the registry, or a core without it
        } catch {
            failure = LoadFailure.line("Can't load its settings", error)
        }
    }

    private func save(_ changes: BoardV1.AgentChanges) async throws {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        guard let ws = try await model.workspaceID(v1) else { return }
        agent = try await v1.editAgent(handle, in: ws, changes)
    }
}

/// The notes' editor, as it opens: what's there now.
struct NotesDraft: Identifiable {
    let id = UUID()
    let text: String
}

enum AgentNotes {
    /// core's limit (agent_settings.notes)
    static let limit = 4000

    /// What Save sends: the notes as typed, trimmed; empty clears them.
    static func changes(_ text: String) -> BoardV1.AgentChanges {
        var c = BoardV1.AgentChanges()
        c.notes = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return c
    }

    /// "120/4000"; over the limit, Save is off.
    static func count(_ text: String) -> String { "\(text.count)/\(limit)" }
    static func fits(_ text: String) -> Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).count <= limit }
}

/// The notes' editor, in a sheet (as a description's is): Cancel, or Save (⌘↩ on the Mac, where Return types a line),
/// which sends them and closes. Empty clears them.
struct AgentNotesEditor: View {
    @Environment(\.dismiss) private var dismiss
    let handle: String
    let original: String
    let save: (String) async throws -> Void
    @State private var draft = ""
    @State private var saving = false
    @State private var failure: String?
    @FocusState private var focused: Bool

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextEditor(text: $draft)
                        .frame(minHeight: 180)
                        .focused($focused)
                        .accessibilityIdentifier("agent-notes-field")
                } footer: {
                    Text("Added to @\(handle)'s runs after its persona, under “Notes from your workspace”. Empty clears them. "
                         + AgentNotes.count(draft))
                        .foregroundStyle(AgentNotes.fits(draft) ? AnyShapeStyle(.secondary) : AnyShapeStyle(Tone.needsYou))
                }
                if let failure {
                    Section { Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou) }
                }
            }
            .formStyle(.grouped)
            .navigationTitle("Notes for @\(handle)")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") { Task { await commit() } }
                        .keyboardShortcut(.return, modifiers: .command)
                        .disabled(saving || !AgentNotes.fits(draft) || draft == original)
                        .accessibilityIdentifier("agent-notes-save")
                }
            }
        }
        #if os(macOS)
        .frame(minWidth: 460, minHeight: 340)
        #endif
        .onAppear {
            draft = original
            focused = true
        }
    }

    private func commit() async {
        saving = true
        defer { saving = false }
        do {
            try await save(draft)
            dismiss()
        } catch {
            failure = "Not saved: \(LoadFailure(error).message)"
        }
    }
}

/// The agent profile an agent was spawned from (MB-403): its name and version, opening its page in the extensions
/// manager. One the workspace's catalogue doesn't have any more shows its id and says so.
struct AgentProfileRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let id: String

    var body: some View {
        let e = model.extensions?.first { $0.id == id && ExtensionList.isProfile($0) }
        LabeledContent("Profile") {
            if let e, let path = Marketplace.path(of: e), let url = URL(string: "pointman://extensions/\(path)") {
                Button { openURL(url) } label: {
                    Text(e.version.isEmpty ? e.name : "\(e.name) \(e.version)")
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("The \(e.name) profile: open its page")
                #if os(macOS)
                .clickable()
                #endif
            } else {
                Text(model.extensions == nil ? id : "\(id), not in the catalogue now")
            }
        }
        .accessibilityIdentifier("agent-profile")
    }
}

/// The extensions an agent has, on its profile (channel 10562 [10787]): each granted it, of any kind (an MCP
/// server, a behaviour, a packaged one), and its claude.ai connectors. Owners and admins add one from the
/// workspace's (PUT …/extensions/{name}/agents/{handle}) or take one away (DELETE); its session restarts to
/// pick that up once it's idle. `extension.updated` keeps it current. Shared with the Mac.
struct AgentExtensionsSection: View {
    @Environment(AppModel.self) private var model
    let handle: String
    /// claude.ai connectors granted it (the agent's own `mcp_servers`)
    @State private var connectors: [String] = []
    @State private var working: String?
    @State private var removing: String?
    @State private var problem: String?

    var body: some View {
        if model.extensionsFailure?.status != 404 {
            Section {
                let have = AgentExtensions.granted(to: handle, in: model.extensions ?? [])
                ForEach(have, id: \.id) { e in
                    row(e.id, name: e.name, kind: AgentExtensions.kind(e), symbol: ExtensionList.icon(e))
                }
                ForEach(connectors, id: \.self) { c in
                    row(c, name: String(c.dropFirst(AgentExtensions.connector.count)), kind: "claude.ai connector", symbol: "link")
                }
                if model.extensions != nil, have.isEmpty, connectors.isEmpty {
                    Text("None yet.").foregroundStyle(.secondary)
                } else if model.extensions == nil, model.extensionsFailure == nil {
                    MarkLoader().controlSize(.small)
                }
                if let failure = model.extensionsFailure {
                    Label("Can't load them: \(failure.message)", systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                }
                if model.canEditAgents { addMenu }
                if let problem {
                    Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
                }
            } header: {
                Text("Extensions")
                    .task(id: handle) { await load() }
            } footer: {
                Text("MCP servers, behaviours and other extensions it gets, besides those every agent on its machine has. A change restarts it once it's idle.")
            }
            .confirmationDialog("Take \(removing ?? "") from @\(handle)?", isPresented: Binding(
                get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
                if let id = removing {
                    Button("Take Away", role: .destructive) { Task { await change(id, add: false) } }
                }
            } message: {
                Text("It loses what that adds once it's next idle. It can be given again here.")
            }
        }
    }

    private func row(_ id: String, name: String, kind: String, symbol: String) -> some View {
        HStack(spacing: Space.m) {
            Image(systemName: symbol).foregroundStyle(.secondary).frame(width: 24).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                if id.hasPrefix(AgentExtensions.connector) {
                    Text(name)                                          // a claude.ai connector: nothing here to open
                } else {
                    RefLink(name, Ref.ext(id))                          // the workspace's extension, on its page (MB-660)
                }
                Text(kind).font(.caption).foregroundStyle(.secondary)
            }
            Spacer(minLength: Space.s)
            if working == id {
                MarkLoader().controlSize(.small)
            } else if model.canEditAgents {
                Button("Remove") { removing = id }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Take \(name) from @\(handle)")
            }
        }
        .accessibilityIdentifier("agent-extension-\(id)")
    }

    /// Add Extension: the workspace's it doesn't have yet, MCP servers first.
    @ViewBuilder private var addMenu: some View {
        let offered = AgentExtensions.offered(to: handle, in: model.extensions ?? [])
        if !offered.isEmpty {
            Menu {
                ForEach(offered, id: \.id) { e in
                    Button("\(e.name) (\(AgentExtensions.kind(e)))") { Task { await change(e.id, add: true) } }
                }
            } label: {
                Label("Add Extension", systemImage: "plus")
            }
            #if os(macOS)
            .menuStyle(.button).buttonStyle(.borderless).fixedSize()
            #endif
            .disabled(working != nil)
            .accessibilityIdentifier("agent-extension-add")
        }
    }

    private func load() async {
        if model.extensions == nil { await model.refreshExtensions() }
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)),
              let agent = try? await BoardV1(api).agent(handle, in: ws) else { return }
        connectors = (agent.mcpServers ?? []).filter { $0.hasPrefix(AgentExtensions.connector) }
    }

    private func change(_ id: String, add: Bool) async {
        guard let api = model.api else { return }
        working = id
        defer { working = nil }
        do {
            if add { try await api.grant(id, to: handle) } else { try await api.revoke(id, from: handle) }
            problem = nil
            if !add { connectors.removeAll { $0 == id } }
            model.notice = add ? "Gave @\(handle) \(id): it picks it up once it's idle" : "Took \(id) from @\(handle)"
        } catch {
            problem = "Didn't go through: \(LoadFailure(error).message)"
        }
        await model.refreshExtensions()
    }
}

enum AgentExtensions {
    /// claude.ai connectors' names start with this (`claude.ai Gmail`)
    static let connector = "claude.ai "

    /// The workspace's extensions granted `handle`, MCP servers first, each by name. Not its profile: a profile's
    /// `agents` are those spawned from it, not granted it, and it shows under How it runs.
    static func granted(to handle: String, in all: [BoardV1.Extension]) -> [BoardV1.Extension] {
        sorted(all.filter { has($0, handle) && !ExtensionList.isProfile($0) })
    }

    /// Those it could be given: not granted yet, and not in core (GitHub is everyone's). Not a harness, which is for
    /// whole machines (`pm add codex`), nor a profile (an agent is spawned from one), nor a configuration that's only
    /// settings (no guidance to give), nor a kind this app doesn't know.
    static func offered(to handle: String, in all: [BoardV1.Extension]) -> [BoardV1.Extension] {
        sorted(all.filter {
            !has($0, handle) && !ExtensionList.runsInCore($0) && ExtensionList.isKnown($0) && !ExtensionList.isHarness($0)
                && !ExtensionList.isProfile($0) && !($0.kind == "configuration" && !ExtensionList.isBehaviour($0))
        })
    }

    /// "MCP server", "Behaviour", "Extension".
    static func kind(_ e: BoardV1.Extension) -> String {
        switch e.kind {
        case "mcp": "MCP server"
        case "behaviour": "Behaviour"
        case "configuration": "Configuration"
        default: "Extension"
        }
    }

    private static func has(_ e: BoardV1.Extension, _ handle: String) -> Bool {
        (e.agents ?? []).contains { $0.caseInsensitiveCompare(handle) == .orderedSame }
    }

    private static func sorted(_ list: [BoardV1.Extension]) -> [BoardV1.Extension] {
        func rank(_ e: BoardV1.Extension) -> Int { e.kind == "mcp" ? 0 : e.kind == "behaviour" || e.kind == "configuration" ? 1 : 2 }
        return list.sorted { (rank($0), $0.name.lowercased()) < (rank($1), $1.name.lowercased()) }
    }
}

enum AgentSettings {
    /// The catalogue defines the choices. Keep the current value visible while loading or if it was removed.
    static func harnesses(in catalogue: [BoardV1.Extension], current: String) -> [(id: String, name: String)] {
        var choices = catalogue.filter(ExtensionList.isHarness).map { (id: $0.id, name: $0.name) }
        if !choices.contains(where: { $0.id == current }) { choices.append((id: current, name: current)) }
        return choices.sorted { ($0.name.lowercased(), $0.id) < ($1.name.lowercased(), $1.id) }
    }

    /// Each setting as a label and its value in words.
    static func rows(_ a: BoardV1.Agent, catalogue: [BoardV1.Extension] = []) -> [(String, String)] {
        [("Machine", a.machine ?? "Not set"),
         ("Folder", a.folder ?? "Not set"),
         ("Harness", [harness(a.harness, catalogue: catalogue), a.model.map { "model \($0)" }].compactMap { $0 }.joined(separator: " · ")),
         ("Tools", tools(a.mcp)),
         ("Session", a.resident == true ? "Stays open between posts" : "A new run each time it's woken"),
         ("Limits", limits(a.limits))]
    }

    /// The extension an agent runs in: its harness's id (James, 24195 [24198]: "the agent's harness is always an extension").
    static func harnessExtension(_ c: String?) -> String { (c?.isEmpty == false ? c : nil) ?? "claude" }

    static func harness(_ c: String?, catalogue: [BoardV1.Extension] = []) -> String {
        let id = harnessExtension(c)
        if let entry = catalogue.first(where: { ExtensionList.isHarness($0) && $0.id == id }), !entry.name.isEmpty {
            return entry.name
        }
        return fallbackHarness(id)
    }

    /// Names kept for older servers and while the catalogue loads; other harnesses keep their id.
    private static func fallbackHarness(_ id: String) -> String {
        switch id {
        case "claude": "Claude Code"
        case "codex": "Codex"
        case "gemini": "Gemini CLI"
        case let other: other
        }
    }

    static func tools(_ mcp: String?) -> String {
        switch mcp ?? "board" {
        case "all": "Every connector"
        case "board": "The board's only (starts faster)"
        case let other: other
        }
    }

    /// "No limits", or "Stops after 90 min · 10 runs an hour · $5 a run"; 0 is no limit.
    static func limits(_ l: BoardV1.AgentLimits?) -> String {
        var bits: [String] = []
        if let m = l?.maxMinutes, m > 0 { bits.append("Stops after \(Int(m)) min") }
        if let r = l?.maxRunsPerHour, r > 0 { bits.append("\(Int(r)) runs an hour") }
        if let b = l?.maxBudgetUsd, b > 0 { bits.append(String(format: "$%g a run", b)) }
        return bits.isEmpty ? "No limits" : bits.joined(separator: " · ")
    }

    /// `source` for one edited here, "@who" opening their profile.
    static func sourceParts(_ a: BoardV1.Agent, by: String) -> [RefWords.Part] {
        let words = source(a), who = "@\(by)"
        guard let at = words.range(of: who) else { return [.words(words)] }
        return [.words(String(words[..<at.lowerBound])), .ref(who, Ref.member(by)), .words(String(words[at.upperBound...]))]
    }

    /// What "How it runs" names: its machine, its profile and who edited it last.
    static func targets(_ a: BoardV1.Agent) -> [RefTarget] {
        var out: [RefTarget] = []
        if let m = a.machine, !m.isEmpty { out.append(RefTarget(m, Ref.machine(m), symbol: RefKind.machine.glyph)) }
        if let p = a.profile, !p.isEmpty { out.append(RefTarget(p, Ref.ext(p), symbol: RefKind.ext.glyph)) }
        if a.source == "core", let by = a.updatedBy { out.append(.member(by)) }
        return out
    }

    /// Where its settings came from.
    static func source(_ a: BoardV1.Agent) -> String {
        switch a.source {
        case "core":
            let who = a.updatedBy.map { "@\($0)" } ?? "someone"
            let when = BoardV1.seconds(a.updatedAt).map { " \(Fmt.ago($0))" } ?? ""
            return "Edited by \(who)\(when). Its machine still checks every wake against the folders and harnesses it allows."
        case "node": return "As its machine's wake.toml says, until someone edits it here."
        default: return "Not set up to wake yet."
        }
    }

    /// What changed between the agent and the form, as the registry takes it (only those fields).
    static func changes(from a: BoardV1.Agent, machine: String, folder: String, harness: String, model: String,
                        mcp: String, resident: Bool, minutes: Double, runsPerHour: Double, budget: Double) -> BoardV1.AgentChanges? {
        var c = BoardV1.AgentChanges()
        var any = false
        func text(_ new: String, _ old: String?) -> String? {
            let t = new.trimmingCharacters(in: .whitespaces)
            return t == (old ?? "") ? nil : t
        }
        if let v = text(machine, a.machine) { c.machine = v; any = true }
        if let v = text(folder, a.folder) { c.folder = v; any = true }
        if harness != (a.harness ?? "claude") { c.harness = harness; any = true }
        if let v = text(model, a.model) { c.model = v; any = true }
        if mcp != (a.mcp ?? "board") { c.mcp = mcp; any = true }
        if resident != (a.resident ?? false) { c.resident = resident; any = true }
        let old = a.limits
        if minutes != (old?.maxMinutes ?? 0) || runsPerHour != (old?.maxRunsPerHour ?? 0) || budget != (old?.maxBudgetUsd ?? 0) {
            c.limits = .init(maxBudgetUsd: budget, maxMinutes: minutes, maxRunsPerHour: runsPerHour)
            any = true
        }
        return any ? c : nil
    }
}

/// The form, pushed from the profile: each setting; Save sends only what changed and goes back.
struct AgentSettingsEditor: View {
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss
    let agent: BoardV1.Agent
    let machines: [String]
    let save: (BoardV1.AgentChanges) async throws -> Void
    @State private var machine = ""
    @State private var folder = ""
    @State private var harness = "claude"
    @State private var harnessCards = MarketplaceStore()
    @State private var model = ""
    @State private var mcp = "board"
    @State private var resident = false
    @State private var minutes = 0.0
    @State private var runsPerHour = 0.0
    @State private var budget = 0.0
    @State private var saving = false
    @State private var failure: String?

    private var changes: BoardV1.AgentChanges? {
        AgentSettings.changes(from: agent, machine: machine, folder: folder, harness: harness, model: model, mcp: mcp,
                              resident: resident, minutes: minutes, runsPerHour: runsPerHour, budget: budget)
    }

    var body: some View {
        Form {
            Section {
                Picker("Machine", selection: $machine) {
                    ForEach(Array(Set(machines + [agent.machine ?? ""]).filter { !$0.isEmpty }).sorted(), id: \.self) {
                        Text($0).tag($0)
                    }
                }
                field("Folder", $folder, prompt: "~/Documents/project")
            } footer: {
                Text("The machine has to allow this folder; it refuses anything else and says why.")
            }
            Section {
                Picker("Harness", selection: $harness) {
                    ForEach(AgentSettings.harnesses(in: app.extensions ?? [], current: harness), id: \.id) {
                        let choice = $0
                        HStack {
                            if let ext = app.extensions?.first(where: { ExtensionList.isHarness($0) && $0.id == choice.id }) {
                                ExtensionIcon(ext, card: harnessCards.card(for: ext), size: 16)
                            }
                            Text(choice.name)
                        }.tag(choice.id)
                    }
                }
                field("Model", $model, prompt: "its default")
                Picker("Tools", selection: $mcp) {
                    Text(AgentSettings.tools("board")).tag("board")
                    Text(AgentSettings.tools("all")).tag("all")
                }
                Toggle("Keep its session open", isOn: $resident)
            } footer: {
                Text("An open session answers later posts without starting again, and is put away after 30 minutes idle.")
            }
            Section {
                limit("Stop a run after (min)", $minutes)
                limit("Runs an hour", $runsPerHour)
                limit("Budget a run ($)", $budget)
            } header: {
                Text("Limits")
            } footer: {
                Text("0 means no limit.")
            }
            if let failure {
                Section { Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou) }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("How @\(agent.handle) runs")
        .toolbar {
            ToolbarItem(placement: .confirmationAction) {
                Button("Save") { Task { await commit() } }.disabled(saving || changes == nil)
            }
        }
        .task(id: app.extensions) { await harnessCards.loadOwned(app.extensions?.filter(ExtensionList.isHarness)) }
        .onAppear(perform: fill)
        .task { if app.extensions == nil { await app.refreshExtensions() } }
    }

    /// A labelled text field: the label stays in view, as Settings does it.
    private func field(_ title: String, _ text: Binding<String>, prompt: String) -> some View {
        LabeledContent(title) {
            TextField(title, text: text, prompt: Text(prompt))
                .multilineTextAlignment(.trailing)
                .labelsHidden()
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
        }
    }

    private func limit(_ title: String, _ value: Binding<Double>) -> some View {
        LabeledContent(title) {
            TextField(title, value: value, format: .number)
                .multilineTextAlignment(.trailing)
                .labelsHidden()
                #if os(iOS)
                .keyboardType(.decimalPad)
                #endif
                .frame(maxWidth: 120)
        }
    }

    private func fill() {
        machine = agent.machine ?? machines.first ?? ""
        folder = agent.folder ?? ""
        harness = agent.harness ?? "claude"
        model = agent.model ?? ""
        mcp = agent.mcp ?? "board"
        resident = agent.resident ?? false
        minutes = agent.limits?.maxMinutes ?? 0
        runsPerHour = agent.limits?.maxRunsPerHour ?? 0
        budget = agent.limits?.maxBudgetUsd ?? 0
    }

    private func commit() async {
        guard let changes else { return }
        saving = true
        defer { saving = false }
        do {
            try await save(changes)
            dismiss()
        } catch {
            failure = LoadFailure.line("Not saved", error)
        }
    }
}
