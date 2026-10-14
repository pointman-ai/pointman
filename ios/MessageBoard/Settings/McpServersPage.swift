import SwiftUI

// Settings › MCP servers (thread 10562; James, 9927 [10559]: set them up from inside the app). These are the
// workspace's servers from core, now the only place agents get them. Owners and admins add one by its URL
// (or the command that starts it). It signs in with a header whose value is a vault secret, or with OAuth,
// and the form says which agents and which machines get it. A change restarts each agent it's for once that
// agent is idle. On the Mac the form opens in place of the list, every field a stop (SettingStop.swift); on
// the iPhone and iPad it's pushed. `mcp.updated` keeps the list current. Shared with the Mac.

struct McpServersSections: View {
    @Environment(AppModel.self) private var model
    @Environment(\.settingStops) private var stops
    @Environment(\.openURL) private var openURL
    /// the Mac's form, shown in place of the list while it's open
    @State private var editing: McpEditing?
    @State private var removing: McpServer?
    @State private var signingIn: Set<String> = []
    @State private var problem: String?
    /// a link's form was opened (once: the list comes back after it)
    @State private var asked = false

    // (modifiers go on one section or row: on a view of several sections they'd apply to each, and a dialog hung on
    // a Section never presents)
    var body: some View {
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

    // MARK: the list

    @ViewBuilder private var list: some View {
        Section {
            if let servers = model.mcpServers {
                if servers.isEmpty {
                    Text("None yet").foregroundStyle(.secondary)
                        .settingStop(SettingsItem.mcpServers.id)
                }
                ForEach(servers) { s in
                    row(s, stop: s.id == servers.first?.id ? SettingsItem.mcpServers.id : "mcp.server.\(s.name)")
                    ForEach(McpText.needsSignIn(s), id: \.self) { machine in
                        signInRow(s, on: machine)
                    }
                }
                addRow
            } else if let failure = model.mcpServersFailure {
                Label(failure.message, systemImage: failure.status == 403 ? "lock" : "exclamationmark.triangle")
                    .foregroundStyle(failure.status == 403 ? Color.secondary : Tone.needsYou)
                    .settingStop(SettingsItem.mcpServers.id, activate: retry(failure))
                    .accessibilityIdentifier("mcp-failure")
                if let again = retry(failure) {
                    Button("Try Again", action: again)
                }
            } else {
                MarkLoader().controlSize(.small)
                    .settingStop(SettingsItem.mcpServers.id)
            }
            if let problem {
                Text(problem).font(.caption).foregroundStyle(Tone.needsYou)
            }
        } header: {
            // the page's loads on its header: on the Section they'd run once for each row
            Text("Servers")
                .task {
                    #if os(macOS)
                    openAsked()
                    #endif
                    await model.refreshMcpServers()
                    // where a node doesn't run a server (its health's mcp-server/<name> parts)
                    if let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) { await model.upkeep.load(api, ws: ws) }
                }
        } footer: {
            Text("Agents get MCP servers from here alone. A change restarts each agent it's for once that agent is idle. Headers and variables take their values from vault secrets; agents never see them.")
        }
    }

    /// Try Again, for a failure that might go away: not "you're not an owner", not "this core has none".
    private func retry(_ failure: BoardV1.Failure) -> (() -> Void)? {
        guard failure.status != 403, failure.code != "missing" else { return nil }
        return { Task { await model.refreshMcpServers() } }
    }

    private func row(_ s: McpServer, stop: String) -> some View {
        serverRow(s, stop: stop)
            .confirmationDialog("Remove \(s.name)?", isPresented: Binding(
                get: { removing?.name == s.name }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
                Button("Remove", role: .destructive) { Task { await remove(s) } }
            } message: {
                Text("The agents it's for lose its tools, each once it's next idle. Its secrets stay in the vault.")
            }
    }

    @ViewBuilder private func serverRow(_ s: McpServer, stop: String) -> some View {
        #if os(macOS)
        McpServerRow(server: s, notRunning: McpText.notRunning(s, health: model.upkeep.machines))
            .contentShape(Rectangle())
            .onTapGesture { edit(s) }
            .settingStop(stop, activate: { edit(s) }, delete: { removing = s })
            .contextMenu {
                Button("Edit…") { edit(s) }
                ForEach(McpText.needsSignIn(s), id: \.self) { m in
                    Button("Sign In on \(m)") { Task { await signIn(s, on: m) } }
                }
                Button("Remove…", role: .destructive) { removing = s }
            }
            .accessibilityIdentifier("mcp-server-\(s.name)")
        #else
        NavigationLink {
            McpServerScreen(original: s)
        } label: {
            McpServerRow(server: s, notRunning: McpText.notRunning(s, health: model.upkeep.machines))
        }
        .swipeActions {
            Button("Remove", role: .destructive) { removing = s }
        }
        .contextMenu {
            ForEach(McpText.needsSignIn(s), id: \.self) { m in
                Button("Sign In on \(m)") { Task { await signIn(s, on: m) } }
            }
            Button("Remove…", role: .destructive) { removing = s }
        }
        .accessibilityIdentifier("mcp-server-\(s.name)")
        #endif
    }

    /// Under an OAuth server: Sign In, once for each machine it's on that you haven't signed in on yet.
    private func signInRow(_ s: McpServer, on machine: String) -> some View {
        let key = "\(s.name)@\(machine)"
        return HStack(spacing: Space.s) {
            Image(systemName: "person.badge.key").foregroundStyle(Tone.needsYou).frame(width: 24)
                .accessibilityHidden(true)
            Text("Sign in on \(machine) so your agents there can use it")
                .font(.callout)
            Spacer(minLength: Space.s)
            if signingIn.contains(key) {
                MarkLoader().controlSize(.small)
            } else {
                Button("Sign In") { Task { await signIn(s, on: machine) } }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Sign in to \(s.name) on \(machine)")
            }
        }
        .settingStop("mcp.sign-in.\(s.name).\(machine)", activate: { Task { await signIn(s, on: machine) } })
        .accessibilityIdentifier("mcp-sign-in-\(s.name)-\(machine)")
    }

    @ViewBuilder private var addRow: some View {
        #if os(macOS)
        Button("Add Server…") { add() }
            .settingStop(SettingsItem.mcpAdd.id, activate: { add() })
            .accessibilityIdentifier("mcp-add")
        #else
        NavigationLink {
            McpServerScreen(original: nil)
        } label: {
            Label("Add Server", systemImage: "plus")
        }
        .accessibilityIdentifier("mcp-add")
        #endif
    }

    // MARK: doing

    #if os(macOS)
    /// A link's form, as the page opens: `pointman://settings/mcp#mcp.add` opens Add, `…#mcp.server.<name>.edit`
    /// that server's form (the list known by then).
    private func openAsked() {
        guard !asked, let target = SettingsNav.shared.target else { return }
        asked = true
        if target == SettingsItem.mcpAdd.id {
            add()
        } else if target.hasSuffix(".edit"), let s = model.mcpServers?.first(where: { "mcp.server.\($0.name).edit" == target }) {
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
        let on = saved ?? was
        let first = model.mcpServers?.first?.name
        stops?.current.wrappedValue = on.map { $0.name == first ? SettingsItem.mcpServers.id : "mcp.server.\($0.name)" } ?? SettingsItem.mcpAdd.id
    }

    private func remove(_ s: McpServer) async {
        guard let api = model.api else { return }
        do {
            try await api.removeMcpServer(s.name)
            problem = nil
            model.notice = "Removed \(s.name): its agents drop it once they're idle"
        } catch {
            problem = "Couldn't remove \(s.name): \(LoadFailure(error).message)"
        }
        await model.refreshMcpServers()
    }

    private func signIn(_ s: McpServer, on machine: String) async {
        let key = "\(s.name)@\(machine)"
        signingIn.insert(key)
        defer { signingIn.remove(key) }
        problem = await McpSignIn.start(s.name, on: machine, model: model, open: { openURL($0) })
    }
}

/// Sign In to an OAuth server on a machine: its node makes the link (core waits up to 20 s for it), which opens
/// here; then the list is read again every 3 s for a minute, until that machine says you're in.
@MainActor
enum McpSignIn {
    /// What went wrong, in words, or nil once the page is open.
    static func start(_ name: String, on machine: String, model: AppModel, open: (URL) -> Void) async -> String? {
        guard let api = model.api else { return nil }
        do {
            let started = try await api.signInMcpServer(name, machine: machine)
            if let link = started.url.flatMap(URL.init(string:)) {
                SignInPages.opened(link, by: name)
                open(link)
                Task { await follow(name, on: machine, model: model) }
                return nil
            }
            if started.state == "failed" { return started.error ?? "\(machine) didn't make a sign-in link. Is its node running?" }
            return "Still waiting for \(machine)'s sign-in link: try again in a moment."
        } catch {
            return "Couldn't start signing in: \(LoadFailure(error).message)"
        }
    }

    private static func follow(_ name: String, on machine: String, model: AppModel) async {
        for _ in 0..<20 {
            try? await Task.sleep(for: .seconds(3))
            await model.refreshMcpServers()
            if model.mcpServers?.first(where: { $0.name == name })?.signedIn[machine] == true { return }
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
    /// machines whose nodes don't give it to their agents, and why: red when it's failing, grey when it's off there
    var notRunning: [(text: String, failing: Bool)] = []

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            Image(systemName: server.transport == .stdio ? "terminal" : "globe")
                .foregroundStyle(.secondary).frame(width: 24)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(server.name).fontWeight(.medium)
                Text(McpText.target(server)).font(.caption.monospaced()).foregroundStyle(.secondary)
                    .lineLimit(1).truncationMode(.middle)
                Label(McpText.auth(server), systemImage: authSymbol)
                    .font(.caption)
                    .foregroundStyle(McpText.needsSignIn(server).isEmpty ? Color.secondary : Tone.needsYou)
                Text("\(McpText.agents(server.agents)) · \(McpText.nodes(server.nodes))")
                    .font(.caption).foregroundStyle(.secondary)
                ForEach(notRunning, id: \.text) { Text($0.text).font(.caption).foregroundStyle($0.failing ? Tone.needsYou : Color.secondary) }
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }

    private var authSymbol: String {
        switch server.auth {
        case .none: server.env.isEmpty ? "lock.open" : "key"
        case .header: "key"
        case .oauth: McpText.needsSignIn(server).isEmpty ? "person.badge.key.fill" : "person.badge.key"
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

/// Adding or editing a server: what it is, how it signs in, which agents and which machines get it. Save sends
/// the whole server for an Add, only what changed for an Edit. A header's or variable's value is picked from the
/// vault, or made there with the secret form, never typed here.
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
    /// the machine a sign-in is starting on
    @State private var signingIn: String?
    /// the secret being made for a header or variable (its row), with the form it opens
    @State private var newSecretFor: UUID?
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
                        Text("The agents it's for lose its tools, each once it's next idle. Its secrets stay in the vault.")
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

    private var canSave: Bool { !saving && draft.problem == nil && (adding || original.flatMap { draft.changes(from: $0) } != nil) }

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
                    .font(.body.monospaced())
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .modifier(McpField(stop: "mcp.edit.command", field: .command, focus: $field, keys: formKeys))
                    .accessibilityIdentifier("mcp-command") }
                labeled("Arguments") { TextField("Arguments", text: $draft.args, prompt: Text("-y @scope/server"))
                    .font(.body.monospaced())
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
                Text("Each machine's node starts it for the agents there, if that machine allows it (`pointman allow --mcp-stdio on` there). Quote an argument with spaces in it.")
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
                let signedIn = model.mcpServers?.first { $0.name == original.name }?.signedIn ?? original.signedIn
                ForEach(signedIn.keys.sorted(), id: \.self) { m in
                    // a plain row: a Label as LabeledContent's value made iOS's row tall and empty
                    HStack(spacing: Space.s) {
                        Text(m)
                        Spacer(minLength: Space.s)
                        if signedIn[m] == true {
                            Image(systemName: "checkmark.circle.fill").foregroundStyle(Tone.done).accessibilityHidden(true)
                            Text("Signed in").foregroundStyle(Tone.done)
                        } else if signingIn == m {
                            MarkLoader().controlSize(.small)
                        } else {
                            Button("Sign In") { Task { await signIn(on: m) } }
                                .buttonStyle(.borderless)
                                .accessibilityLabel("Sign in to \(original.name) on \(m)")
                        }
                    }
                    .settingStop("mcp.edit.sign-in.\(m)", activate: signedIn[m] == true ? nil : { Task { await signIn(on: m) } }, key: formKeys)
                }
            }
        } header: {
            Text("Sign-in")
        } footer: {
            switch draft.auth {
            case .none: Text("For a server that needs no account.")
            case .header: Text("Each header's whole value comes from its secret, \"Bearer …\" included. Core seals it to the machines that run the server, whose nodes read it; agents never see it.")
            case .oauth:
                Text(original?.auth == .oauth
                     ? "Your agents use your sign-in, on each machine you sign in on."
                     : "Save it, then Sign In from the list: the server's page opens, and your agents use your sign-in on that machine.")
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
                    .font(.body.monospaced())
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .labelsHidden()
                    .modifier(McpField(stop: "mcp.edit.secret.\(id).key", field: .key(id), focus: $field, keys: formKeys,
                                       delete: { removeSecret(id) }))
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
                }, delete: { removeSecret(id) }, key: formKeys)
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
            Toggle("Every agent", isOn: $draft.allAgents)
                .settingStop("mcp.edit.agents.all", activate: { draft.allAgents.toggle() }, key: formKeys)
                .accessibilityIdentifier("mcp-all-agents")
            if !draft.allAgents {
                ForEach(agentChoices, id: \.self) { handle in
                    Toggle("@" + handle, isOn: picked(handle, in: \.agents))
                        .settingStop("mcp.edit.agent.\(handle)", activate: { flip(handle, in: \.agents) }, key: formKeys)
                }
                if agentChoices.isEmpty {
                    Text("No agents on this board yet.").foregroundStyle(.secondary)
                }
            }
        } header: {
            Text("Agents")
        } footer: {
            Text("Each one it's for restarts to pick up a change once it's idle.")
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
            Text("Its agents get it from these machines' nodes.")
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
                            Text("The agents it's for lose its tools, each once it's next idle. Its secrets stay in the vault.")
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
                        .buttonStyle(.borderedProminent)
                        .foregroundStyle(canSave ? Tone.ink : Color.secondary)     // ink on the accent's fill, not on a disabled one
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
            let saved: McpServer
            if let original {
                guard let changes = draft.changes(from: original) else { close(original); return }
                saved = try await api.editMcpServer(original.name, changes)
            } else {
                saved = try await api.addMcpServer(draft.body)
            }
            await model.refreshMcpServers()
            model.notice = adding
                ? "Added \(saved.name)" + (saved.auth == .oauth ? ": sign in to it from the list" : "")
                : "Saved \(saved.name): its agents pick it up once they're idle"
            close(saved)
        } catch {
            problem = LoadFailure(error).message
        }
    }

    private func signIn(on machine: String) async {
        guard let original else { return }
        signingIn = machine
        defer { signingIn = nil }
        problem = await McpSignIn.start(original.name, on: machine, model: model, open: { openURL($0) })
    }

    private func remove() async {
        guard let original, let api = model.api else { return }
        do {
            try await api.removeMcpServer(original.name)
            model.notice = "Removed \(original.name): its agents drop it once they're idle"
            await model.refreshMcpServers()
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
