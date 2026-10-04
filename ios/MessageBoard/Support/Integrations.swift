import SwiftUI

// Settings › Integrations (James, 868 [1760]; the shape in [1763]): everything the workspace can
// use, from API v1 (GET /v1/workspaces/{ws}/integrations, patchbay's one list): extensions on the
// nodes (Blender, Resolve), services (GitHub), login features (Claude Design) and MCP servers
// (Spacesheep), with where each is and whether it's working. Viewing what an integration makes needs
// nothing on this device: its results are kinds the apps already draw. What needs you (not
// connected, failing on a node) is what stands out, in red, first. No pop-ups: integrations are suggested here and when you open a file that
// needs one. Shared with the Mac.

struct IntegrationsSection: View {
    @Environment(AppModel.self) private var model
    @State private var integrations: [BoardV1.Integration] = []
    @State private var failure: String?
    @State private var missing = false
    @State private var canEdit = false
    @State private var gitHubOpen = false

    var body: some View {
        if !missing {
            Section {
                ForEach(Integrations.ordered(integrations), id: \.id) { i in
                    if i.id == "github" {
                        gitHub(i)
                    } else {
                        IntegrationRow(integration: i, canEdit: canEdit) { change in
                            try await apply(change, to: i)
                        }
                    }
                }
                if integrations.isEmpty && failure == nil {
                    Text("None yet.").foregroundStyle(.secondary)
                }
                if let failure {
                    Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                    Button("Try Again") { Task { await load() } }
                }
            } header: {
                Text("Integrations")
            } footer: {
                Text("Added on a machine's node, and used by its agents. What they make shows here with nothing to install.")
            }
            .task { await load() }
            #if os(macOS)
            .sheet(isPresented: $gitHubOpen, onDismiss: { Task { await load() } }) {
                NavigationStack {
                    GitHubSettingsView()
                        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { gitHubOpen = false } } }
                }
                .frame(minWidth: 460, minHeight: 520)
            }
            #endif
        }
    }

    /// GitHub opens its own screen: accounts to connect, and which channel follows which repo.
    @ViewBuilder private func gitHub(_ i: BoardV1.Integration) -> some View {
        #if os(iOS)
        NavigationLink {
            GitHubSettingsView().onDisappear { Task { await load() } }
        } label: {
            IntegrationRow(integration: i).accessibilityElement(children: .combine)
        }
        #else
        IntegrationRow(integration: i, manage: { gitHubOpen = true })
        #endif
    }

    private func load() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            integrations = try await v1.integrations(in: ws)
            canEdit = model.canEditAgents
            failure = nil
        } catch let e as BoardV1.Failure where e.status == 404 {
            missing = true                              // a core from before API v1
        } catch {
            failure = "Can't load them: \(error.localizedDescription)"
        }
    }
}

extension IntegrationsSection {
    /// Adds or removes it on a machine, then follows the list until the node says so (up to a minute).
    func apply(_ change: Integrations.Change, to i: BoardV1.Integration) async throws {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        guard let ws = try await model.workspaceID(v1) else { return }
        switch change {
        case .add(let machine): try await v1.install(i.id, on: machine, in: ws)
        case .remove(let machine): try await v1.remove(i.id, from: machine, in: ws)
        }
        for _ in 0..<20 {
            try? await Task.sleep(for: .seconds(3))
            guard let fresh = try? await v1.integrations(in: ws) else { continue }
            integrations = fresh
            if let now = fresh.first(where: { $0.id == i.id }), Integrations.done(change, now) { return }
        }
    }
}

enum Integrations {
    /// What an owner can do to an extension on a machine.
    enum Change: Equatable {
        case add(String)
        case remove(String)
    }

    /// Whether the list shows a change through: running there, or gone from there.
    static func done(_ change: Change, _ i: BoardV1.Integration) -> Bool {
        let running = Set((i.nodes ?? []).filter { $0.state == "running" }.compactMap(\.machine))
        switch change {
        case .add(let m): return running.contains(m)
        case .remove(let m): return !running.contains(m)
        }
    }

    /// Machines with the app it drives but not the extension: "Blender is installed on studio".
    static func couldAdd(_ i: BoardV1.Integration) -> [String] { i.couldAdd ?? [] }

    /// Machines it runs on, to remove it from.
    static func installedOn(_ i: BoardV1.Integration) -> [String] {
        var seen = Set<String>()
        return (i.nodes ?? []).compactMap(\.machine).filter { seen.insert($0).inserted }
    }

    /// Ones that need you first, then ready ones, then the rest, each by name.
    static func ordered(_ list: [BoardV1.Integration]) -> [BoardV1.Integration] {
        func rank(_ i: BoardV1.Integration) -> Int {
            if needsYou(i) { return 0 }
            switch i.state { case "ready": return 1; case "available": return 2; default: return 3 }
        }
        return list.sorted { (rank($0), $0.name) < (rank($1), $1.name) }
    }

    /// Not connected, or failing on a node.
    static func needsYou(_ i: BoardV1.Integration) -> Bool { problem(i) != nil }

    /// Where it is or how it's set up: "On studio and nixos", "Connected", "Not on a machine yet".
    static func place(_ i: BoardV1.Integration) -> String {
        if let gitHub = GitHub.place(i) { return gitHub }
        var seen = Set<String>()                    // a machine with two nodes (Python and Rust) once
        let at = (i.nodes ?? []).compactMap { $0.machine ?? $0.node }.filter { seen.insert($0).inserted }
        if i.kind == "extension" || !at.isEmpty {
            switch at.count {
            case 0: return "Not on a machine yet"
            case 1: return "On \(at[0])"
            default: return "On " + at.dropLast().joined(separator: ", ") + " and " + at.last!
            }
        }
        switch i.state {
        case "ready": return i.kind == "login" ? "Comes with your claude.ai login" : "Connected"
        case "available": return "Available"
        case "not_connected": return "Not connected"
        default: return "Not known yet"
        }
    }

    /// What needs you, if anything: "Not connected", "Not working on studio".
    static func problem(_ i: BoardV1.Integration) -> String? {
        if i.state == "not_connected" { return "Not connected" }
        let failing = (i.nodes ?? []).filter { $0.state == "failed" }.compactMap { $0.machine ?? $0.node }
        return failing.isEmpty ? nil : "Not working on " + failing.joined(separator: ", ")
    }

    /// Where to ask for a sign-in link (POST /v1/workspaces/{ws}/integrations/{id}/sign-in), for one
    /// that signs in per person (Spacesheep), else nil.
    static func signInPath(_ i: BoardV1.Integration) -> String? {
        i.detail?.additionalProperties.value["sign_in"] as? String
    }

    /// The machines a sign-in can happen on: those whose node runs it.
    static func signInMachines(_ i: BoardV1.Integration) -> [String] {
        var seen = Set<String>()
        return (i.nodes ?? []).filter { $0.state == "running" }.compactMap(\.machine).filter { seen.insert($0).inserted }
    }

    /// A symbol for a known integration, else one for its kind.
    static func icon(_ i: BoardV1.Integration) -> String {
        switch i.id {
        case "blender": return "cube"
        case "resolve": return "film"
        case "github": return "chevron.left.forwardslash.chevron.right"
        case "spacesheep": return "doc.richtext"
        case "claude-design", "claude_design", "design": return "paintpalette"
        default:
            switch i.kind {
            case "service": return "link"
            case "login": return "person.badge.key"
            case "mcp": return "server.rack"
            default: return "puzzlepiece.extension"
            }
        }
    }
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
        .buttonStyle(.borderless)
        .accessibilityIdentifier("work-link")
        #if os(macOS)
        .clickable()
        .help(url.absoluteString)
        #endif
    }
}

/// "Can make designs": beside an agent in the @ list and on its profile (Claude Design, [1763]).
struct DesignerMark: View {
    var label = false

    var body: some View {
        if label {
            HStack(spacing: Space.xs) {
                Image(systemName: "paintpalette")
                Text("Can make designs")
            }
            .font(.caption).foregroundStyle(.secondary)
            .accessibilityElement(children: .combine)
        } else {
            Image(systemName: "paintpalette").font(.caption2).foregroundStyle(.secondary)
                .accessibilityLabel("can make designs")
                .help("Can make designs with Claude Design")
        }
    }
}

struct IntegrationRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let integration: BoardV1.Integration
    var canEdit = false
    var change: (Integrations.Change) async throws -> Void = { _ in }
    /// on the Mac, where Settings has no pushes: opens its own screen in a sheet (GitHub)
    var manage: (() -> Void)? = nil
    @State private var signingIn = false
    @State private var signInProblem: String?
    @State private var working: String?
    @State private var removing: String?

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            Image(systemName: Integrations.icon(integration)).foregroundStyle(.secondary).frame(width: 24)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(integration.name)
                Text(integration.summary).font(.caption).foregroundStyle(.secondary)
                    .lineLimit(typeSize.isAccessibilitySize ? 6 : 2)
                if let problem = Integrations.problem(integration) {
                    Text(problem).font(.caption.weight(.medium)).foregroundStyle(Tone.needsYou)
                } else {
                    Text(Integrations.place(integration)).font(.caption).foregroundStyle(.secondary)
                }
                if let signInProblem {
                    Text(signInProblem).font(.caption).foregroundStyle(Tone.needsYou)
                }
                if let working {
                    Text(working).font(.caption).foregroundStyle(.secondary)
                } else if canEdit, !Integrations.couldAdd(integration).isEmpty {
                    addSuggestion
                }
            }
            Spacer(minLength: Space.s)
            if Integrations.signInPath(integration) != nil, !Integrations.signInMachines(integration).isEmpty {
                signIn
            }
            if let manage {
                Button(integration.state == "not_connected" ? "Connect…" : "Repos…", action: manage)
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Set up \(integration.name)")
            }
        }
        .accessibilityElement(children: .contain)
        .contextMenu {
            if canEdit {
                ForEach(Integrations.installedOn(integration), id: \.self) { m in
                    Button("Remove from \(m)", role: .destructive) { removing = m }
                }
            }
        }
        .confirmationDialog("Remove \(integration.name) from \(removing ?? "")?", isPresented: Binding(
            get: { removing != nil }, set: { if !$0 { removing = nil } }), titleVisibility: .visible) {
            if let m = removing {
                Button("Remove", role: .destructive) { Task { await run(.remove(m), "Removing from \(m)…") } }
            }
        } message: {
            Text("Its node stops it and turns it off there. Agents on that machine lose its tools; it can be added again.")
        }
    }

    /// "Blender is installed on studio: Add". Viewing its results needs nothing; this lets agents there use it.
    private var addSuggestion: some View {
        let machines = Integrations.couldAdd(integration)
        return HStack(spacing: Space.s) {
            Text("Installed on \(machines.joined(separator: ", ")); add it for the agents there?")
                .font(.caption).foregroundStyle(.secondary)
            if machines.count == 1 {
                Button("Add") { Task { await run(.add(machines[0]), "Adding on \(machines[0])…") } }
                    .buttonStyle(.borderless).font(.caption.weight(.semibold))
                    .accessibilityLabel("Add \(integration.name) on \(machines[0])")
            } else {
                Menu("Add") {
                    ForEach(machines, id: \.self) { m in
                        Button("On \(m)") { Task { await run(.add(m), "Adding on \(m)…") } }
                    }
                }
                .menuStyle(.button).buttonStyle(.borderless).font(.caption.weight(.semibold)).fixedSize()
            }
        }
    }

    private func run(_ what: Integrations.Change, _ label: String) async {
        working = label
        defer { working = nil }
        do {
            try await change(what)
            signInProblem = nil
        } catch {
            signInProblem = "Didn't go through: \(error.localizedDescription)"
        }
    }

    /// Sign In: on the one machine running it, or a choice of them. The node makes the link, which
    /// opens in the browser; the page it ends on says how it went.
    @ViewBuilder private var signIn: some View {
        let machines = Integrations.signInMachines(integration)
        if signingIn {
            ProgressView().controlSize(.small)
        } else if machines.count == 1 {
            Button("Sign In") { Task { await start(on: machines[0]) } }
                .buttonStyle(.borderless)
                .accessibilityLabel("Sign in to \(integration.name)")
        } else {
            Menu("Sign In") {
                ForEach(machines, id: \.self) { m in Button("On \(m)") { Task { await start(on: m) } } }
            }
            .menuStyle(.button).buttonStyle(.borderless).fixedSize()
            .accessibilityLabel("Sign in to \(integration.name)")
        }
    }

    private func start(on machine: String) async {
        guard let api = model.api else { return }
        signingIn = true
        defer { signingIn = false }
        do {
            let started = try await api.startSignIn(integration.id, machine: machine)
            if let link = started.url.flatMap(URL.init(string:)) {
                signInProblem = nil
                openURL(link)
            } else {
                signInProblem = started.message ?? "\(machine) didn't make a sign-in link. Is its node running?"
            }
        } catch {
            signInProblem = "Couldn't start signing in: \(error.localizedDescription)"
        }
    }
}
