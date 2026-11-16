import SwiftUI

// MCP servers in Settings › Extensions (thread 10562; James, [10780]: MCP servers are extensions, on every node by
// default). Each is an extension of kind `mcp`: owners and admins add one by its URL (or the command that starts
// it), signing in with a header whose value is a vault secret, or with OAuth, once for every node it's on; it
// goes on every machine unless they pick some, and the agents picked get it by a grant. A change restarts each
// agent it's for once that agent is idle. On the Mac the form opens in place of the list, every field a stop
// (SettingStop.swift); on the iPhone and iPad it's pushed. `extension.updated` keeps the list current. Shared with
// the Mac.

/// A server among the extensions: tapped (or Return on the Mac) it opens its form; Sign In on it when yours isn't
/// on every node it's for; Remove from its menu (⌫ on the Mac), asking first.
struct McpServerListRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let server: McpServer
    var canEdit = false
    /// its stop on the Mac's page
    let stop: String
    /// the Mac: open its form in place of the list
    var edit: () -> Void = {}
    @State private var removing = false
    @State private var signingIn = false
    @State private var problem: String?

    var body: some View {
        content
            .confirmationDialog("Remove \(server.name)?", isPresented: $removing, titleVisibility: .visible) {
                Button("Remove", role: .destructive) { Task { await remove() } }
            } message: {
                Text("It goes from every machine, and the agents it's for lose its tools, each once it's next idle. Its secrets stay in the vault.")
            }
            .accessibilityIdentifier("mcp-server-\(server.name)")
    }

    private var machines: [String] { model.machines.map(\.machine) }

    @ViewBuilder private var content: some View {
        #if os(macOS)
        row
            .contentShape(Rectangle())
            .onTapGesture { if canEdit { edit() } }
            .settingStop(stop, activate: canEdit ? edit : signInAction, delete: canEdit ? { removing = true } : nil)
            .contextMenu { menu }
        #else
        if canEdit {
            NavigationLink { McpServerScreen(original: server) } label: { row }
                .swipeActions { Button("Remove", role: .destructive) { removing = true } }
                .contextMenu { menu }
        } else {
            row.contextMenu { menu }
        }
        #endif
    }

    private var row: some View {
        HStack(alignment: .top, spacing: Space.m) {
            VStack(alignment: .leading, spacing: 2) {
                McpServerRow(server: server, machines: machines, notRunning: McpText.notRunning(server, health: model.upkeep.machines),
                             stop: stop)
                if let problem {
                    Text(problem).font(.caption).foregroundStyle(Tone.needsYou).padding(.leading, ExtensionIcon.settingsSize + Space.m)
                }
            }
            if McpText.needsSignIn(server, machines: machines) {
                if signingIn {
                    MarkLoader().controlSize(.small)
                } else {
                    Button("Sign In") { Task { await signIn() } }
                        .buttonStyle(.borderless)
                        .accessibilityLabel("Sign in to \(server.name)")
                        .accessibilityIdentifier("mcp-sign-in-\(server.name)")
                }
            }
        }
    }

    @ViewBuilder private var menu: some View {
        #if os(macOS)
        if canEdit { Button("Edit…", action: edit) }
        #endif
        if McpText.needsSignIn(server, machines: machines) {
            Button("Sign In") { Task { await signIn() } }
        }
        if canEdit { Button("Remove…", role: .destructive) { removing = true } }
        RefMenuItems(McpServerRow(server: server, machines: machines,
                                  notRunning: McpText.notRunning(server, health: model.upkeep.machines)).names)
    }

    private var signInAction: (() -> Void)? {
        McpText.needsSignIn(server, machines: machines) && !signingIn ? { Task { await signIn() } } : nil
    }

    private func signIn() async {
        signingIn = true
        defer { signingIn = false }
        problem = await McpSignIn.start(server.name, model: model, open: { openURL($0) })
    }

    private func remove() async {
        guard let api = model.api else { return }
        do {
            try await api.removeMcpServer(server.name)
            problem = nil
            model.notice = "Removed \(server.name): its agents drop it once they're idle"
        } catch {
            problem = "Couldn't remove it: \(LoadFailure(error).message)"
        }
        await model.refreshExtensions()
    }
}

/// Sign In to an OAuth server, once for every node it's on: core gets the link (waiting up to 20 s for it), which
/// opens here; then the list is read again every 3 s for a minute, until your token's on a node.
@MainActor
enum McpSignIn {
    /// What went wrong, in words, or nil once the page is open.
    static func start(_ name: String, model: AppModel, open: (URL) -> Void) async -> String? {
        guard let api = model.api else { return nil }
        do {
            let started = try await api.startSignIn(name)
            if let link = started.url.flatMap(URL.init(string:)) {
                SignInPages.opened(link, by: name)
                open(link)
                let before = model.mcpServers.first { $0.name == name }?.signedIn ?? []
                Task { await follow(name, from: before, model: model) }
                return nil
            }
            if started.state == "failed" { return started.error ?? "No sign-in link came back. Is a node that runs it online?" }
            return "Still waiting for the sign-in link: try again in a moment."
        } catch {
            return "Couldn't start signing in: \(LoadFailure(error).message)"
        }
    }

    private static func follow(_ name: String, from before: [String], model: AppModel) async {
        for _ in 0..<20 {
            try? await Task.sleep(for: .seconds(3))
            await model.refreshExtensions()
            let now = model.mcpServers.first { $0.name == name }?.signedIn ?? []
            if Set(now) != Set(before) && !now.isEmpty { return }
        }
    }
}

/// The Mac's form, open in place: for a server (Edit) or none (Add).
struct McpEditing: Identifiable {
    let id = UUID()
    let server: McpServer?
}

/// One server: its name, where it points, how it signs in, and who and where gets it.
struct McpServerRow: View {
    let server: McpServer
    /// the workspace's machines: where a server that's on every node is
    var machines: [String] = []
    /// machines whose nodes don't give it to their agents, and why: red when it's failing, grey when it's off there
    var notRunning: [(text: String, failing: Bool, machine: String)] = []
    /// its row's stop on the Mac's page: each secret, agent and machine it names is a stop after it (MB-660)
    var stop: String? = nil

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            // its monogram, as every row of Settings › Extensions has the marketplace's icon or one (EXT-89)
            ExtensionIcon(url: nil, monogram: Marketplace.monogram(server.name, id: server.name), size: ExtensionIcon.settingsSize)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(server.name)
                    Text("MCP server").font(.caption).foregroundStyle(.tertiary)
                }
                Text(McpText.target(server)).font(.mono(.caption)).foregroundStyle(.secondary)
                    .lineLimit(1).truncationMode(.middle)
                Label { RefWords(McpText.authParts(server, machines: machines), stop: stop.map { $0 + ".auth" }) } icon: { Image(systemName: authSymbol) }
                    .font(.caption)
                    .foregroundStyle(McpText.needsSignIn(server, machines: machines) ? Tone.needsYou : Color.secondary)
                RefWords(McpText.whoParts(server), stop: stop.map { $0 + ".who" })
                    .font(.caption).foregroundStyle(.secondary)
                ForEach(notRunning, id: \.text) { line in
                    RefWords(McpText.notRunningParts(line), stop: stop.map { $0 + ".down" }).font(.caption).foregroundStyle(line.failing ? Tone.needsYou : Color.secondary)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    /// what its lines name, for its row's menu
    var names: [RefTarget] {
        RefWords.targets(McpText.authParts(server, machines: machines) + McpText.whoParts(server) + notRunning.flatMap(McpText.notRunningParts))
    }

    private var authSymbol: String {
        switch server.auth {
        case .none: server.env.isEmpty ? "lock.open" : "key"
        case .header: "key"
        case .oauth: McpText.needsSignIn(server, machines: machines) ? "person.badge.key" : "person.badge.key.fill"
        }
    }
}

#if os(iOS)
/// The form, pushed on the iPhone and iPad.
struct McpServerScreen: View {
    @Environment(\.dismiss) private var dismiss
    let original: McpServer?

    var body: some View {
        McpServerForm(original: original) { _ in dismiss() }
            .navigationTitle(original?.name ?? "Add Server")
        .navigationBarTitleDisplayMode(.inline)
    }
}
#endif

/// Adding or editing a server: what it is, how it signs in, which machines it's on and which agents get it. Save
/// sends the whole server (PUT …/extensions/{name}), then a grant or revoke for each agent picked or unpicked. A
/// header's or variable's value is picked from the vault, or made there with the secret form, never typed here.
struct McpServerForm: View {
    @Environment(AppModel.self) private var model
    @Environment(\.settingStops) private var stops
    @Environment(\.openURL) private var openURL
    let original: McpServer?
    /// done: the server as saved, or nil when cancelled or removed
    let close: (McpServer?) -> Void
    @State private var draft: McpServerDraft
    @State private var vault: [String] = []
    @State private var saving = false
    @State private var problem: String?
    @State private var removing = false
    /// a sign-in is starting
    @State private var signingIn = false
    /// the secret being made for a header or variable (its row), with the form it opens
    @State private var newSecretFor: UUID?
    /// the header or variable whose removal's question is up (⌫ on its rows)
    @State private var removingSecret: UUID?
    @State private var newSecret: SecretDraft?
    /// the name it was opened with (a new version of one that's there already isn't a new name in the list)
    @State private var newSecretName: String?
    @FocusState private var field: Field?

    enum Field: Hashable {
        case name, url, command, args
        case key(UUID)
    }

    /// The row the keys land on as the form opens.
    static func firstStop(adding: Bool) -> String { adding ? "mcp.edit.name" : "mcp.edit.transport" }

    private var adding: Bool { original == nil }

    init(original: McpServer?, close: @escaping (McpServer?) -> Void) {
        self.original = original
        self.close = close
        _draft = State(initialValue: original.map(McpServerDraft.init) ?? McpServerDraft())
    }

    // A modifier on a Section, or on several, applies to each of their rows (Save showed four times), so the form's
    // own go on its Form on iOS and on its one Connects by row on the Mac.
    var body: some View {
        #if os(iOS)
        Form { sections }
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    if saving { MarkLoader() } else {
                        Button(adding ? "Add" : "Save") { Task { await save() } }
                            .disabled(!canSave)
                            .accessibilityIdentifier("mcp-save")
                    }
                }
            }
            .onChange(of: draft) { problem = nil }          // what core said was about the server as it was
            .task { await loadChoices() }
        #else
        sections
        #endif
    }

    @ViewBuilder private var sections: some View {
        serverSection
        if draft.transport == .http { signInSection } else { envSection }
        agentsSection
        machinesSection
        #if os(macOS)
        actionsSection
        #else
        // why Add or Save is off, or what core said (the Mac's are under its buttons)
        if let p = problem ?? (draft.name.isEmpty ? nil : draft.problem) {
            Section {} footer: { Text(p).foregroundStyle(problem != nil ? Tone.needsYou : Color.secondary) }
        }
        if !adding {
            Section {
                Button("Remove Server", role: .destructive) { removing = true }
                    .confirmationDialog("Remove \(original?.name ?? "")?", isPresented: $removing, titleVisibility: .visible) {
                        Button("Remove", role: .destructive) { Task { await remove() } }
                    } message: {
                        Text("It goes from every machine, and the agents it's for lose its tools, each once it's next idle. Its secrets stay in the vault.")
                    }
                    .accessibilityIdentifier("mcp-remove")
            }
        }
        #endif
    }

    /// The vault's secrets to pick from, and the machines (once, if nothing's loaded them).
    private func loadChoices() async {
        await loadVault()
        if model.nodes == nil { await model.refreshStatus() }
    }

    private var canSave: Bool { !saving && draft.problem == nil && (adding || original.map { draft.differs(from: $0) } == true) }

    // MARK: sections

    private var serverSection: some View {
        Section {
            if adding {
                labeled("Name") { TextField("Name", text: $draft.name, prompt: Text("like linear"))
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .onChange(of: draft.name) { _, now in if now != now.lowercased() { draft.name = now.lowercased() } }
                    .modifier(McpField(stop: "mcp.edit.name", field: .name, focus: $field, keys: formKeys))
                    .accessibilityIdentifier("mcp-name") }
            } else {
                LabeledContent("Name", value: draft.name)
            }
            Picker("Connects by", selection: $draft.transport) {
                Text("URL").tag(McpServer.Transport.http)
                Text("Command").tag(McpServer.Transport.stdio)
            }
            .settingStop("mcp.edit.transport", change: { by in
                if let next = cycled(draft.transport, in: McpServer.Transport.allCases, by: by) { draft.transport = next }
            }, key: formKeys)
            #if os(macOS)
            // the form's own, on one row that's always there (see body)
            .onChange(of: draft) { problem = nil }
            .onChange(of: field) { _, now in
                SettingsNav.shared.typing = now != nil
                if let now { stops?.current.wrappedValue = stop(for: now) }
            }
            // Esc and ⌘Return wherever the keys are on the page: the window asks the open form first
            .onAppear { SettingsNav.shared.formKeys = formKeys }
            .onChange(of: newSecret == nil) { _, closed in
                // the secret form stored or cancelled: the keys back on its row
                guard closed, let id = newSecretFor, let stops else { return }
                newSecretFor = nil
                stops.focusPage()
                stops.current.wrappedValue = "mcp.edit.secret.\(id).value"
            }
            .task { await loadChoices() }
            #endif
            .accessibilityIdentifier("mcp-transport")
            switch draft.transport {
            case .http:
                labeled("URL") { TextField("URL", text: $draft.url, prompt: Text("https://…/mcp"))
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    .keyboardType(.URL)
                    #endif
                    .modifier(McpField(stop: "mcp.edit.url", field: .url, focus: $field, keys: formKeys))
                    .accessibilityIdentifier("mcp-url") }
            case .stdio:
                labeled("Command") { TextField("Command", text: $draft.command, prompt: Text("npx"))
                    .font(.mono(.body))
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .modifier(McpField(stop: "mcp.edit.command", field: .command, focus: $field, keys: formKeys))
                    .accessibilityIdentifier("mcp-command") }
                labeled("Arguments") { TextField("Arguments", text: $draft.args, prompt: Text("-y @scope/server"))
                    .font(.mono(.body))
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .modifier(McpField(stop: "mcp.edit.args", field: .args, focus: $field, keys: formKeys))
                    .accessibilityIdentifier("mcp-args") }
            }
        } header: {
            #if os(macOS)
            Text(adding ? "Add an MCP server" : "Edit \(draft.name)")
            #else
            Text("Server")
            #endif
        } footer: {
            if let p = draft.nameProblem ?? draft.urlProblem {
                Text(p).foregroundStyle(Tone.needsYou)
            } else if draft.transport == .stdio {
                Text("Each machine's node starts it for the agents there. Quote an argument with spaces in it.")
            } else if adding {
                Text("Agents see its tools under this name.")
            }
        }
    }

    private var signInSection: some View {
        Section {
            Picker("Signs in with", selection: $draft.auth) {
                Text("Nothing").tag(McpServer.Auth.none)
                Text("A header").tag(McpServer.Auth.header)
                Text("OAuth").tag(McpServer.Auth.oauth)
            }
            .settingStop("mcp.edit.auth", change: { by in
                if let next = cycled(draft.auth, in: McpServer.Auth.allCases, by: by) { setAuth(next) }
            }, key: formKeys)
            .onChange(of: draft.auth) { _, now in if now == .header && draft.secrets.isEmpty { draft.secrets = [McpServerDraft.header()] } }
            .accessibilityIdentifier("mcp-auth")
            if draft.auth == .header {
                secretRows(adding: "Add Header")
            }
            if draft.auth == .oauth, let original, original.auth == .oauth {
                // as the list has it now: a sign-in finishing while the form's open shows here
                let now = model.mcpServers.first { $0.name == original.name } ?? original
                let machines = model.machines.map(\.machine)
                // a plain row: a Label as LabeledContent's value made iOS's row tall and empty
                HStack(spacing: Space.s) {
                    Text(McpText.auth(now, machines: machines))
                        .foregroundStyle(McpText.needsSignIn(now, machines: machines) ? Tone.needsYou : Tone.done)
                    Spacer(minLength: Space.s)
                    if signingIn {
                        MarkLoader().controlSize(.small)
                    } else if McpText.needsSignIn(now, machines: machines) {
                        Button("Sign In") { Task { await signIn() } }
                            .buttonStyle(.borderless)
                            .accessibilityLabel("Sign in to \(original.name)")
                    } else {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(Tone.done).accessibilityHidden(true)
                    }
                }
                .settingStop("mcp.edit.sign-in", activate: McpText.needsSignIn(now, machines: machines) ? { Task { await signIn() } } : nil, key: formKeys)
            }
        } header: {
            Text("Sign-in")
        } footer: {
            switch draft.auth {
            case .none: Text("For a server that needs no account.")
            case .header: Text("Each header's whole value comes from its secret, \"Bearer …\" included. Core seals it to the machines that run the server, whose nodes read it; agents never see it.")
            case .oauth:
                Text(original?.auth == .oauth
                     ? "You sign in once: core seals your token to every machine it's on, and your agents there use it."
                     : "Save it, then Sign In from the list, once: the server's page opens, and your agents use your sign-in on every machine it's on.")
            }
        }
    }

    private var envSection: some View {
        Section {
            secretRows(adding: "Add Variable")
        } header: {
            Text("Environment")
        } footer: {
            Text("Variables the command starts with, each from a vault secret. The machine's node reads it; agents never see it.")
        }
    }

    /// The headers' or variables' rows: a name and the secret its value comes from, then Add.
    @ViewBuilder private func secretRows(adding label: String) -> some View {
        let http = draft.transport == .http
        ForEach($draft.secrets) { $s in
            let id = s.id
            secretRow {
                TextField(http ? "Header" : "Variable", text: $s.key, prompt: Text(http ? "Authorization" : "API_KEY"))
                    .font(.mono(.body))
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .labelsHidden()
                    .modifier(McpField(stop: "mcp.edit.secret.\(id).key", field: .key(id), focus: $field, keys: formKeys,
                                       delete: { removingSecret = id }))
                    .accessibilityIdentifier("mcp-secret-key")
            } value: {
                Picker("Secret", selection: Binding(get: { s.secret }, set: { pick($0, for: id) })) {
                    Text("Pick a secret").tag("")
                    ForEach(choices(s.secret), id: \.self) { Text($0).tag($0) }
                    Divider()
                    Text("New Secret…").tag(Self.newTag)
                }
                .labelsHidden()
                .fixedSize()
                .settingStop("mcp.edit.secret.\(id).value", activate: { newSecret(for: id) }, change: { by in
                    if let next = cycled(s.secret, in: choices(s.secret), by: by) { s.secret = next }
                }, delete: { removingSecret = id }, key: formKeys)
                .accessibilityIdentifier("mcp-secret-value")
                Button { removeSecret(id) } label: {
                    Image(systemName: "minus.circle.fill").foregroundStyle(.secondary)
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("Remove \(s.key.isEmpty ? (http ? "this header" : "this variable") : s.key)")
            }
            .secretForm(newSecretFor == id ? $newSecret : .constant(nil)) { Task { await stored(for: id) } }
            if let p = draft.keyProblem(s) {
                Text(p).font(.caption).foregroundStyle(Tone.needsYou)
            }
        }
        Button(label) { addSecret() }
            .settingStop("mcp.edit.secret.add", activate: { addSecret() }, key: formKeys)
            .accessibilityIdentifier("mcp-add-secret")
            // ⌫ on a header's or variable's rows: its question first, as Remove Server…'s
            .confirmationDialog(McpText.removeSecretTitle(key: draft.secrets.first { $0.id == removingSecret }?.key ?? "", http: http),
                                isPresented: Binding(get: { removingSecret != nil }, set: { if !$0 { removingSecret = nil } }),
                                titleVisibility: .visible, presenting: removingSecret) { id in
                Button("Remove", role: .destructive) { removeSecret(id) }
            } message: { _ in
                Text(McpText.removeSecretWhy)
            }
    }

    /// A field with its name beside it: the Mac's form draws a TextField's title as its label; iOS's doesn't.
    @ViewBuilder private func labeled<F: View>(_ label: String, @ViewBuilder _ field: () -> F) -> some View {
        #if os(iOS)
        LabeledContent(label) { field().multilineTextAlignment(.trailing) }
        #else
        field()
        #endif
    }

    /// A header's or variable's row: its name, its secret and Remove side by side on the Mac; on the iPhone, where
    /// that cut the name short, the name above.
    @ViewBuilder private func secretRow<K: View, V: View>(@ViewBuilder _ key: () -> K, @ViewBuilder value: () -> V) -> some View {
        #if os(iOS)
        VStack(alignment: .leading, spacing: Space.s) {
            key()
            HStack(spacing: Space.s) {
                Text("From").foregroundStyle(.secondary)
                Spacer(minLength: 0)
                value()
            }
        }
        #else
        HStack(spacing: Space.s) {
            key()
            value()
        }
        #endif
    }

    private var agentsSection: some View {
        Section {
            ForEach(agentChoices, id: \.self) { handle in
                Toggle("@" + handle, isOn: picked(handle, in: \.agents))
                    .settingStop("mcp.edit.agent.\(handle)", activate: { flip(handle, in: \.agents) }, key: formKeys)
            }
            if agentChoices.isEmpty {
                Text("No agents on this board yet.").foregroundStyle(.secondary)
            }
        } header: {
            Text("Agents")
        } footer: {
            Text("The agents it's for, each also on its own page. Each restarts to pick up a change once it's idle.")
        }
    }

    private var machinesSection: some View {
        Section {
            Toggle("Every machine", isOn: $draft.allNodes)
                .settingStop("mcp.edit.nodes.all", activate: { draft.allNodes.toggle() }, key: formKeys)
                .accessibilityIdentifier("mcp-all-nodes")
            if !draft.allNodes {
                ForEach(machineChoices, id: \.self) { m in
                    Toggle(m, isOn: picked(m, in: \.nodes))
                        .settingStop("mcp.edit.node.\(m)", activate: { flip(m, in: \.nodes) }, key: formKeys)
                }
                if machineChoices.isEmpty {
                    Text("No machines have a node yet.").foregroundStyle(.secondary)
                }
            }
        } header: {
            Text("Machines")
        } footer: {
            Text(draft.allNodes ? "Every machine's node gives it to its agents, a machine that joins later included." : "Its agents get it from these machines' nodes.")
        }
    }

    #if os(macOS)
    /// Save and Cancel, each a stop; ⌘Return saves and Esc cancels from any row of the form.
    private var actionsSection: some View {
        Section {
            HStack(spacing: Space.m) {
                if !adding {
                    Button("Remove Server…", role: .destructive) { removing = true }
                        .settingStop("mcp.edit.remove", activate: { removing = true }, key: formKeys)
                        .confirmationDialog("Remove \(original?.name ?? "")?", isPresented: $removing, titleVisibility: .visible) {
                            Button("Remove", role: .destructive) { Task { await remove() } }
                        } message: {
                            Text("It goes from every machine, and the agents it's for lose its tools, each once it's next idle. Its secrets stay in the vault.")
                        }
                        .accessibilityIdentifier("mcp-remove")
                }
                Spacer()
                Button("Cancel") { close(nil) }
                    .settingStop("mcp.edit.cancel", activate: { close(nil) }, key: formKeys)
                    .help("Cancel (Esc)")
                    .accessibilityIdentifier("mcp-cancel")
                if saving { MarkLoader().controlSize(.small) } else {
                    Button(adding ? "Add" : "Save") { Task { await save() } }
                        .inkButton()
                        .disabled(!canSave)
                        .settingStop("mcp.edit.save", activate: { Task { await save() } }, key: formKeys)
                        .help("\(adding ? "Add" : "Save") (⌘Return)")
                        .accessibilityIdentifier("mcp-save")
                }
            }
        } footer: {
            if let problem {
                Text(problem).foregroundStyle(Tone.needsYou)
            } else if let p = draft.problem, !draft.name.isEmpty {
                Text(p)
            }
        }
    }
    #endif

    // MARK: choices

    static let newTag = "\u{1}new"

    /// The vault's secrets to pick from, and the one picked even if it's gone from there.
    private func choices(_ picked: String) -> [String] {
        picked.isEmpty || vault.contains(picked) ? vault : [picked] + vault
    }

    /// The board's agents (not sessions), and any the server names that aren't on it.
    private var agentChoices: [String] {
        let known = model.members.filter { $0.isAgent && !$0.isSession }.map(\.handle)
        return Array(Set(known + draft.agents)).sorted()
    }

    private var machineChoices: [String] {
        Array(Set(model.machines.map(\.machine) + draft.nodes)).sorted()
    }

    private func picked(_ name: String, in list: WritableKeyPath<McpServerDraft, [String]>) -> Binding<Bool> {
        Binding(get: { draft[keyPath: list].contains(name) }, set: { on in
            if on != draft[keyPath: list].contains(name) { flip(name, in: list) }
        })
    }

    private func flip(_ name: String, in list: WritableKeyPath<McpServerDraft, [String]>) {
        if let i = draft[keyPath: list].firstIndex(of: name) { draft[keyPath: list].remove(at: i) } else { draft[keyPath: list].append(name) }
    }

    private func setAuth(_ auth: McpServer.Auth) {
        draft.auth = auth
    }

    // MARK: secrets

    private func addSecret() {
        let row = draft.transport == .http ? McpServerDraft.header() : McpServerDraft.Secret(key: "", secret: "")
        draft.secrets.append(row)
        if draft.transport == .stdio || draft.secrets.count > 1 { field = .key(row.id) }
    }

    private func removeSecret(_ id: UUID) {
        draft.secrets.removeAll { $0.id == id }
        if draft.transport == .http && draft.auth == .header && draft.secrets.isEmpty { draft.auth = .none }
        stops?.current.wrappedValue = "mcp.edit.secret.add"
    }

    private func pick(_ value: String, for id: UUID) {
        guard let i = draft.secrets.firstIndex(where: { $0.id == id }) else { return }
        if value == Self.newTag { newSecret(for: id) } else { draft.secrets[i].secret = value }
    }

    /// The secret form, for a new vault item this row's value comes from, named for the server and its header.
    private func newSecret(for id: UUID) {
        guard let s = draft.secrets.first(where: { $0.id == id }) else { return }
        newSecretFor = id
        let name = McpServerDraft.suggestedSecret(server: draft.name, key: s.key, stdio: draft.transport == .stdio)
        newSecretName = name
        newSecret = SecretDraft(name: name)
    }

    /// Once it's in the vault: the list again, and the new one picked for its row.
    private func stored(for id: UUID) async {
        let before = Set(vault)
        let asked = newSecretName
        await loadVault()
        let made = vault.first { !before.contains($0) } ?? asked.flatMap { vault.contains($0) ? $0 : nil }
        if let made, let i = draft.secrets.firstIndex(where: { $0.id == id }) { draft.secrets[i].secret = made }
        #if os(iOS)
        newSecretFor = nil
        #endif
    }

    private func loadVault() async {
        guard let api = model.api, let items = try? await api.vault() else { return }
        vault = items.filter { $0.revokedAt == nil }.map(\.name).sorted()
    }

    // MARK: keys (the Mac)

    /// Any row of the form: Esc cancels, ⌘Return saves.
    private func formKeys(_ press: KeyPress) -> KeyPress.Result {
        #if os(macOS)
        if press.key == .escape, press.modifiers.isEmpty {
            close(nil)
            return .handled
        }
        if press.key == .return, press.modifiers == .command {
            if canSave { Task { await save() } }
            return .handled
        }
        #endif
        return .ignored
    }

    private func stop(for f: Field) -> String {
        switch f {
        case .name: "mcp.edit.name"
        case .url: "mcp.edit.url"
        case .command: "mcp.edit.command"
        case .args: "mcp.edit.args"
        case .key(let id): "mcp.edit.secret.\(id).key"
        }
    }

    // MARK: saving

    private func save() async {
        guard canSave, let api = model.api else { return }
        saving = true
        problem = nil
        defer { saving = false }
        do {
            let saved = try await api.saveMcpServer(draft, adding: adding)
            let grants = draft.grants(from: original)
            for handle in grants.add { try await api.grant(saved.name, to: handle) }
            for handle in grants.remove { try await api.revoke(saved.name, from: handle) }
            await model.refreshExtensions()
            let server = model.mcpServers.first { $0.name == saved.name } ?? saved
            model.notice = adding
                ? "Added \(saved.name)" + (draft.auth == .oauth ? ": sign in to it from the list" : "")
                : "Saved \(saved.name): its agents pick it up once they're idle"
            close(server)
        } catch {
            problem = LoadFailure(error).message
            await model.refreshExtensions()               // a save that went through before a grant didn't
        }
    }

    private func signIn() async {
        guard let original else { return }
        signingIn = true
        defer { signingIn = false }
        problem = await McpSignIn.start(original.name, model: model, open: { openURL($0) })
    }

    private func remove() async {
        guard let original, let api = model.api else { return }
        do {
            try await api.removeMcpServer(original.name)
            model.notice = "Removed \(original.name): its agents drop it once they're idle"
            await model.refreshExtensions()
            close(nil)
        } catch {
            problem = "Couldn't remove it: \(LoadFailure(error).message)"
        }
    }
}

/// A text field of the form as a stop on the Mac's page: Return on the row types in it; in it, Return and ↓ go
/// on to the next row, ↑ back to the one before, Esc back to its row, each with the keys on the page again.
/// On iOS, just the field.
struct McpField: ViewModifier {
    @Environment(\.settingStops) private var stops
    let stop: String
    let field: McpServerForm.Field
    let focus: FocusState<McpServerForm.Field?>.Binding
    let keys: (KeyPress) -> KeyPress.Result
    var delete: (() -> Void)? = nil

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .focused(focus, equals: field)
            // the page is asked before the field (its rows are hosted apart), so the row's stop takes the field's keys
            .settingStop(stop, activate: { focus.wrappedValue = field }, delete: delete, key: { press in
                guard focus.wrappedValue == field, press.modifiers.subtracting([.shift, .numericPad, .function]).isEmpty else {
                    return keys(press)
                }
                switch press.key {
                case .return, .downArrow: leave(by: 1)
                case .upArrow: leave(by: -1)
                case .escape: leave(by: 0)
                default: return .ignored
                }
                return .handled
            }, typing: { focus.wrappedValue == field })
        #else
        content
            .focused(focus, equals: field)
            .settingStop(stop)
        #endif
    }

    #if os(macOS)
    private func leave(by: Int) {
        guard let stops else { focus.wrappedValue = nil; return }
        let next = by == 0 ? stop : (stops.order.next(after: stop, by: by) ?? stop)
        focus.wrappedValue = nil
        stops.current.wrappedValue = next
        // the page takes the keys once the field has let them go (both focuses moved at once left neither)
        DispatchQueue.main.async { stops.focusPage() }
    }
    #endif
}
