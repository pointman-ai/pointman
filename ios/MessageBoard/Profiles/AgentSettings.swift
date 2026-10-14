import SwiftUI

// How an agent runs, on its profile (core's agent registry on API v1, thread 1809 [1865]): the
// machine whose node runs it, its folder, client and model, its tools, whether it's resident, its
// limits, and where those came from. Owners and admins edit them here; the agent's machine still
// checks every wake against its own allowed folders and clients, so an edit can't make a machine
// run anything it hasn't allowed. Shared with the Mac.

struct AgentSettingsSection: View {
    @Environment(AppModel.self) private var model
    let handle: String
    @State private var agent: BoardV1.Agent?
    @State private var canEdit = false
    @State private var failure: String?
    @State private var missing = false

    var body: some View {
        if !missing {
            Section {
                if let agent {
                    ForEach(AgentSettings.rows(agent), id: \.0) { label, value in
                        LabeledContent(label, value: value)
                    }
                    AgentMcpServersRow(handle: handle, machine: agent.machine)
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
                                Text("Edit how it runs").foregroundStyle(.tint)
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
            } footer: {
                if let agent { Text(AgentSettings.source(agent)) }
            }
            .task(id: handle) { await load() }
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
            // the servers it gets, from the list owners and admins can read (asked once, then `mcp.updated` keeps it)
            if canEdit, model.mcpServers == nil, model.mcpServersFailure == nil { await model.refreshMcpServers() }
        } catch let e as BoardV1.Failure where e.status == 404 {
            missing = true                          // not in the registry, or a core without it
        } catch {
            failure = "Can't load its settings: \(error.localizedDescription)"
        }
    }

    private func save(_ changes: BoardV1.AgentChanges) async throws {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        guard let ws = try await model.workspaceID(v1) else { return }
        agent = try await v1.editAgent(handle, in: ws, changes)
    }
}

/// The workspace's MCP servers this agent gets (Settings › MCP servers, thread 10562): those for every agent or
/// naming it, on its machine. Only for those who can see the list (owners and admins); `mcp.updated` keeps it
/// current. Opens the page, where they're changed.
struct AgentMcpServersRow: View {
    @Environment(AppModel.self) private var model
    let handle: String
    let machine: String?

    var body: some View {
        if let all = model.mcpServers {
            let names = McpText.servers(for: handle, on: machine, in: all).map(\.name)
            Button {
                SettingsNav.shared.open(.mcp, item: SettingsItem.mcpServers.id)
            } label: {
                LabeledContent("MCP servers") {
                    Text(names.isEmpty ? "None" : names.joined(separator: ", "))
                        .multilineTextAlignment(.trailing)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint("Opens Settings › MCP servers")
            .accessibilityIdentifier("profile-mcp-servers")
        }
    }
}

enum AgentSettings {
    static let clients = ["claude", "codex", "gemini"]

    /// Each setting as a label and its value in words.
    static func rows(_ a: BoardV1.Agent) -> [(String, String)] {
        [("Machine", a.machine ?? "Not set"),
         ("Folder", a.folder ?? "Not set"),
         ("Runs in", [client(a.client), a.model.map { "model \($0)" }].compactMap { $0 }.joined(separator: " · ")),
         ("Tools", tools(a.mcp)),
         ("Behaviours", behaviors(a.behaviors)),
         ("Session", a.resident == true ? "Stays open between posts" : "A new run each time it's woken"),
         ("Limits", limits(a.limits))]
    }

    static func client(_ c: String?) -> String {
        switch c ?? "claude" {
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

    /// "karpathy, youtube", or "None".
    static func behaviors(_ ids: [String]?) -> String {
        let on = ids ?? []
        return on.isEmpty ? "None" : on.joined(separator: ", ")
    }

    /// The behaviours to offer as switches (MB-95): those installed on its machine, as its node's
    /// health reports them (kind `behavior`, id `extension/<id>`), and any it has on already, by id.
    static func offered(installed parts: [BoardV1.Part], on: [String]?) -> [(id: String, name: String)] {
        var out: [(id: String, name: String)] = []
        for p in parts where p.kind == "behavior" {
            let id = p.id.hasPrefix("extension/") ? String(p.id.dropFirst("extension/".count)) : p.id
            if !out.contains(where: { $0.id == id }) { out.append((id, p.name ?? id)) }
        }
        for id in on ?? [] where !out.contains(where: { $0.id == id }) { out.append((id, id)) }
        return out.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }
    }

    /// "No limits", or "Stops after 90 min · 10 runs an hour · $5 a run"; 0 is no limit.
    static func limits(_ l: Components.Schemas.AgentLimits?) -> String {
        var bits: [String] = []
        if let m = l?.maxMinutes, m > 0 { bits.append("Stops after \(Int(m)) min") }
        if let r = l?.maxRunsPerHour, r > 0 { bits.append("\(Int(r)) runs an hour") }
        if let b = l?.maxBudgetUsd, b > 0 { bits.append(String(format: "$%g a run", b)) }
        return bits.isEmpty ? "No limits" : bits.joined(separator: " · ")
    }

    /// Where its settings came from.
    static func source(_ a: BoardV1.Agent) -> String {
        switch a.source {
        case "core":
            let who = a.updatedBy.map { "@\($0)" } ?? "someone"
            let when = BoardV1.seconds(a.updatedAt).map { " \(Fmt.ago($0))" } ?? ""
            return "Edited by \(who)\(when). Its machine still checks every wake against the folders and apps it allows."
        case "node": return "As its machine's wake.toml says, until someone edits it here."
        default: return "Not set up to wake yet."
        }
    }

    /// What changed between the agent and the form, as the registry takes it (only those fields).
    static func changes(from a: BoardV1.Agent, machine: String, folder: String, client: String, model: String,
                        mcp: String, resident: Bool, minutes: Double, runsPerHour: Double, budget: Double,
                        behaviors: Set<String>? = nil) -> BoardV1.AgentChanges? {
        var c = BoardV1.AgentChanges()
        var any = false
        func text(_ new: String, _ old: String?) -> String? {
            let t = new.trimmingCharacters(in: .whitespaces)
            return t == (old ?? "") ? nil : t
        }
        if let v = text(machine, a.machine) { c.machine = v; any = true }
        if let v = text(folder, a.folder) { c.folder = v; any = true }
        if client != (a.client ?? "claude") { c.client = client; any = true }
        if let v = text(model, a.model) { c.model = v; any = true }
        if mcp != (a.mcp ?? "board") { c.mcp = mcp; any = true }
        if resident != (a.resident ?? false) { c.resident = resident; any = true }
        if let behaviors, behaviors != Set(a.behaviors ?? []) { c.behaviors = behaviors.sorted(); any = true }   // the whole list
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
    @Environment(\.dismiss) private var dismiss
    @Environment(AppModel.self) private var appModel
    let agent: BoardV1.Agent
    let machines: [String]
    let save: (BoardV1.AgentChanges) async throws -> Void
    @State private var machine = ""
    @State private var folder = ""
    @State private var client = "claude"
    @State private var model = ""
    @State private var mcp = "board"
    @State private var resident = false
    @State private var minutes = 0.0
    @State private var runsPerHour = 0.0
    @State private var budget = 0.0
    @State private var behaviors: Set<String> = []
    @State private var saving = false
    @State private var failure: String?

    private var changes: BoardV1.AgentChanges? {
        AgentSettings.changes(from: agent, machine: machine, folder: folder, client: client, model: model, mcp: mcp,
                              resident: resident, minutes: minutes, runsPerHour: runsPerHour, budget: budget,
                              behaviors: behaviors)
    }

    private var offered: [(id: String, name: String)] {
        AgentSettings.offered(installed: appModel.upkeep.parts(on: machine), on: agent.behaviors)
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
                Picker("App", selection: $client) {
                    ForEach(AgentSettings.clients, id: \.self) { Text(AgentSettings.client($0)).tag($0) }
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
                if offered.isEmpty {
                    Text("\(machine.isEmpty ? "Its machine" : machine) has no behaviours installed.").foregroundStyle(.secondary)
                }
                ForEach(offered, id: \.id) { b in
                    Toggle(b.name, isOn: Binding(get: { behaviors.contains(b.id) },
                                                 set: { on in if on { behaviors.insert(b.id) } else { behaviors.remove(b.id) } }))
                }
            } header: {
                Text("Behaviours")
            } footer: {
                Text("Each one on is added to its instructions every time it wakes, if its machine has it installed.")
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
        .onAppear(perform: fill)
        .task {                                      // what its machine has installed, if Machines hasn't loaded it
            guard !appModel.upkeep.loadedOnce, let api = appModel.api,
                  let ws = try? await appModel.workspaceID(BoardV1(api)) else { return }
            await appModel.upkeep.load(api, ws: ws)
        }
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
        client = agent.client ?? "claude"
        model = agent.model ?? ""
        mcp = agent.mcp ?? "board"
        resident = agent.resident ?? false
        minutes = agent.limits?.maxMinutes ?? 0
        runsPerHour = agent.limits?.maxRunsPerHour ?? 0
        budget = agent.limits?.maxBudgetUsd ?? 0
        behaviors = Set(agent.behaviors ?? [])
    }

    private func commit() async {
        guard let changes else { return }
        saving = true
        defer { saving = false }
        do {
            try await save(changes)
            dismiss()
        } catch {
            failure = "Not saved: \(error.localizedDescription)"
        }
    }
}
