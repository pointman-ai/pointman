import SwiftUI

/// The Machines tab: what's wrong first (one offline, failed runs, files that didn't publish, a disk
/// filling up, a machine waiting for approval), then each machine; the Mac opens its details.
struct MachinesView: View {
    @Environment(AppModel.self) private var model
    @State private var onScreen = false

    var body: some View {
        List {
            Section {
                if model.machineProblems.isEmpty {
                    if model.status != nil {
                        AllGoodRow(machines: model.machines.count)
                    } else if let error = model.statusError {
                        LoadFailedView(failure: error) { await model.refreshStatus() }
                    } else {
                        LoadingView()
                    }
                }
                ForEach(model.machineProblems) { p in
                    Group {
                        if let route = p.route {
                            RouteLink(route: route) { MachineProblemRow(problem: p) }
                        } else if p.kind == .keys {          // approved in Settings › Privacy & Security
                            Button { SettingsNav.shared.open(.security, item: SettingsItem.machineKeys.id) } label: {
                                MachineProblemRow(problem: p)
                            }
                            .tint(.primary)
                        } else if p.machineLink, let machine = p.machine {    // the machine it names, not always this Mac (MB-660)
                            NavigationLink { MachinePage(machine: machine) } label: { MachineProblemRow(problem: p) }
                        } else {
                            MachineProblemRow(problem: p)
                        }
                    }
                    .contextMenu { if !p.refs.isEmpty { RefMenuItems(p.refs) } }    // a failed run, and its agent
                }
            } header: {
                Text(model.machineProblems.isEmpty ? "Status" : "Needs attention")
            }
            UpkeepSection()
            Section("Machines") {
                if model.machines.isEmpty && model.status != nil {
                    Text("No machine has checked in yet.").foregroundStyle(.secondary)
                }
                ForEach(model.machines) { m in
                    if let a = m.agent, a.id == model.agent?.id {
                        NavigationLink { MacView() } label: { MachineNodesRow(machine: m) }
                            .accessibilityIdentifier("open-mac")
                    } else {
                        NavigationLink { MachinePartsPage(machine: m.machine) } label: { MachineNodesRow(machine: m) }
                    }
                    MachineUsageRows(machine: m)                 // what its agents use (resources.md §1)
                }
            }
            NewAgentsSection { model.open(.channel($0)) }
            Section {
                NavigationLink { TelemetryView() } label: {
                    Label("Telemetry", systemImage: "chart.bar.xaxis")
                }
            } footer: {
                Text("Tokens, working time and woken runs across the agents, and each machine's CPU, memory, GPU and temperature.")
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {    // what's shown is from the last status that loaded
            if model.status != nil, let error = model.statusError {
                StaleBanner(failure: error) { await model.refreshStatus() }
            }
        }
        .lookSky()
        .navigationTitle("Machines")
        .toolbar { if !model.columns { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } } }   // the iPad's sidebar has it
        .refreshable { await model.refreshStatus() }
        .onAppear { onScreen = true; model.sawMachines() }
        .onDisappear { onScreen = false; model.sawMachines() }
        .task {
            while !Task.isCancelled {
                await model.untilBack()
                if onScreen { await model.refreshStatus(); await model.refreshNewAgents() }
                try? await Task.sleep(for: .seconds(5))
            }
        }
    }
}

/// The Mac's side of things: is it online, what's it working on, Resolve, and
/// requests that run on the Mac (renders, stills, publishing old files).
struct MacView: View {
    @Environment(AppModel.self) private var model
    @State private var requests: [ReviewRequest] = []
    @State private var runs: [AgentRun] = []
    @State private var toast: String?
    @State private var renderTimeline: String?
    /// Resolve on the Mac: its node's latest status, from the integrations list
    @State private var resolveStatus: ResolveStatus?

    var body: some View {
        List {
            agentSection
            if model.canOpenTerminals, TerminalTyping.allowed, let m = model.machines.first(where: { $0.agent?.id == model.agent?.id }) {
                Section("Terminal") { OpenTerminalRow(machine: m) }
            }
            if let machine = model.machines.first(where: { $0.agent?.id == model.agent?.id })?.machine {
                Section {
                    NavigationLink { MachinePartsPage(machine: machine) } label: {
                        Label("What it runs", systemImage: "shippingbox")
                    }
                    NavigationLink { MachinePermissionsPage(machine: machine) } label: {   // MB-337: its settings.json rules
                        Label("Permissions", systemImage: "lock.shield")
                    }
                } footer: {
                    Text("The node, Claude Code and the other clients, extensions and MCP servers, with what needs an update or a sign-in.")
                }
            }
            resolveSection
            Section {
                if runs.isEmpty {
                    Text("No agent has been started from the board yet.").foregroundStyle(.secondary)
                }
                ForEach(runs.prefix(10)) { run in RunRow(run: run) { Task { _ = try? await model.api?.cancelRun(run.id); await refresh() } } }
            } header: {
                Text("Agents")
            } footer: {
                Text("When an agent that wakes (⚡) is mentioned, DMed or replied to, the Mac starts a Claude Code session for it in its project folder.")
            }
            Section("Requests") {
                if requests.isEmpty {
                    Text("Nothing asked of the Mac yet.").foregroundStyle(.secondary)
                }
                ForEach(requests.prefix(8)) { r in RequestRow(request: r) }
                if requests.count > 8 {
                    RouteLink(route: .requests) { Text("All requests") }
                }
            }
            Section {
                RouteLink(route: .folder("")) {
                    Label("Files on the Mac", systemImage: "folder")
                }
                Button {
                    Task { await ask("rescan", [:], "Rescan requested") }
                } label: {
                    Label("Rescan for new files", systemImage: "arrow.triangle.2.circlepath")
                }
            } footer: {
                Text("Browse everything in the watched folder, including files from before dailies was set up, and ask the Mac to publish them.")
            }
            serverSection
        }
        .navigationTitle(model.agent?.info.hostname ?? "Mac")
        .toolbar { if !model.columns { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } } }   // the iPad's sidebar has it
        .refreshable { await refresh() }
        .task {
            while !Task.isCancelled {
                await model.untilBack()
                await refresh()
                try? await Task.sleep(for: .seconds(3))
            }
        }
        .overlay(alignment: .bottom) {
            if let toast {
                Text(toast).font(.footnote.weight(.medium)).padding(.horizontal, 14).padding(.vertical, 10)
                    .background(.regularMaterial, in: Capsule()).padding(.bottom, 20)
            }
        }
    }

    // MARK: sections

    @ViewBuilder
    private var agentSection: some View {
        Section("Mac") {
            if let agent = model.agent {
                HStack(spacing: 10) {
                    StatusDot(online: agent.online)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(agent.info.hostname ?? agent.name).font(.mono(.headline))
                        Text(agent.online ? "Online · checked in \(Fmt.ago(agent.lastSeen))" : "Offline · last seen \(Fmt.ago(agent.lastSeen))")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    if let gb = agent.info.diskFreeGb {
                        Text("\(Int(gb)) GB free").font(.mono(.caption)).foregroundStyle(gb < 20 ? Tone.warm : .secondary)
                    }
                }
                if let q = agent.info.queue {
                    ForEach(Array((q.active ?? []).enumerated()), id: \.offset) { _, job in
                        VStack(alignment: .leading, spacing: 4) {
                            HStack {
                                Text((job.path ?? "").split(separator: "/").last.map(String.init) ?? "…").lineLimit(1)
                                Spacer()
                                Text(job.stage ?? "").font(.caption).foregroundStyle(.secondary)
                            }
                            if let p = job.progress { DotProgress(value: p) } else { DotProgress(value: nil) }
                        }
                    }
                    HStack {
                        stat("\(q.waiting ?? 0)", "settling")
                        stat("\(q.queued ?? 0)", "queued")
                        stat("\(q.published ?? 0)", "published")
                        stat("\(q.failed ?? 0)", "failed", warn: (q.failed ?? 0) > 0)
                    }
                }
                if let failures = agent.info.failures, !failures.isEmpty {
                    DisclosureGroup("Recent failures") {
                        ForEach(failures, id: \.path) { f in
                            VStack(alignment: .leading, spacing: 2) {
                                Text(f.path).font(.caption.weight(.medium))
                                Text(f.error ?? "").font(.caption2).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
            } else if let error = model.statusError {
                Label(error.offline ? error.title : error.message, systemImage: error.icon).foregroundStyle(.secondary)
            } else {
                Text("The Mac agent hasn't checked in yet. On the Mac, run `pointman node service install`.")
                    .foregroundStyle(.secondary)
            }
        }
    }

    @ViewBuilder
    private var resolveSection: some View {
        let resolve = resolveStatus
        Section {
            if let r = resolve, r.connected {
                LabeledContent("Project", value: r.project ?? "–")
                if let tl = r.timeline {
                    LabeledContent("Timeline", value: tl.name)
                    LabeledContent("Playhead", value: "\(tl.timecode ?? "–") of \(Fmt.timecode(tl.duration))")
                    LabeledContent("Tracks", value: "\(tl.videoTracks ?? 0) video · \(tl.audioTracks ?? 0) audio · \(tl.markers ?? 0) markers")
                }
                LabeledContent("Page", value: (r.page ?? "–").capitalized)
                if r.rendering == true { Label("Rendering…", systemImage: "gearshape.2").foregroundStyle(Tone.working) }
            } else {
                Label(resolve?.reason ?? (model.macOnline ? "Not connected" : "Mac offline"), systemImage: "exclamationmark.circle")
                    .foregroundStyle(.secondary)
            }
            if let timelines = resolve?.timelines, timelines.count > 1 {
                Picker("Render", selection: $renderTimeline) {
                    Text("Current timeline").tag(String?.none)
                    ForEach(timelines, id: \.self) { Text($0).tag(Optional($0)) }
                }
            }
            Button {
                var params: [String: JSONValue] = [:]
                if let t = renderTimeline { params["timeline"] = .string(t) }
                Task { await ask("resolve_render", params, "Render queued") }
            } label: {
                Label("Render a preview", systemImage: "play.rectangle.on.rectangle")
            }
            Button {
                Task { await ask("resolve_still", [:], "Frame grab queued") }
            } label: {
                Label("Grab the current frame", systemImage: "camera.viewfinder")
            }
        } header: {
            Text("DaVinci Resolve")
        } footer: {
            Text("A preview render is a 720p copy of the whole timeline, published as a new version with the timeline layout. Notes on it become markers in Resolve. Resolve is busy while it renders.")
        }
    }

    /// The server's plumbing, folded away: Settings has the address and version too.
    private var serverSection: some View {
        Section {
            if let s = model.status {
                DisclosureGroup("Details") {
                    LabeledContent("Address", value: model.api?.baseURL.absoluteString ?? "–")
                    LabeledContent("Storage", value: "\(s.server.storage) · \(Fmt.bytes(s.counts.storedBytes))")
                    LabeledContent("Library", value: "\(s.counts.assets) items · \(s.counts.versions) versions")
                    LabeledContent("Version", value: s.server.version)
                }
            } else if let e = model.statusError {
                Text(e.offline ? e.title : e.message).foregroundStyle(Tone.needsYou)
            }
        } header: {
            Text("Server")
        }
    }

    private func stat(_ value: String, _ label: String, warn: Bool = false) -> some View {
        VStack(spacing: 1) {
            Text(value).font(.headline.monospacedDigit()).foregroundStyle(warn ? Tone.warm : .primary)
            Text(label).font(.caption2).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
    }

    // MARK: actions

    private func refresh() async {
        await model.refreshStatus()
        if let api = model.api, let r = try? await api.requests() { requests = r }
        if let api = model.api, let r = try? await api.recentRuns() { runs = r }
        if let api = model.api, let a = model.agent { resolveStatus = try? await api.resolve(on: a.info.hostname ?? a.name) }
    }

    private func ask(_ kind: String, _ params: [String: JSONValue], _ message: String) async {
        guard let api = model.api else { return }
        do {
            _ = try await api.createRequest(kind, params: params)
            flash(model.macOnline ? message : message + ": runs when the Mac is back")
            await refresh()
        } catch { flash(LoadFailure(error).message) }
    }

    private func flash(_ message: String) {
        withAnimation { toast = message }
        Task {
            try? await Task.sleep(for: .seconds(2.5))
            withAnimation { if toast == message { toast = nil } }
        }
    }
}

struct RequestRow: View {
    @Environment(AppModel.self) private var model
    let request: ReviewRequest

    var body: some View {
        let content = VStack(alignment: .leading, spacing: 4) {
            HStack {
                icon
                Text(request.title).lineLimit(1)
                Spacer()
                // which machine runs it, now that jobs run on several: its chip opens it (MB-660)
                if request.status == "running", let node = request.claimedBy {
                    let machine = model.machine(ofNode: node)
                    RefChip(model.look(machine: machine), url: Ref.machine(machine), small: true)
                }
                Text(Fmt.ago(request.createdAt)).font(.mono(.caption2)).foregroundStyle(.secondary)
            }
            if request.status == "running", let p = request.progress {
                DotProgress(value: p / 100)
            }
            if let m = request.message, !m.isEmpty {
                Text(m).font(.caption).foregroundStyle(request.status == "failed" ? Tone.needsYou : .secondary).lineLimit(2)
            }
        }
        Group {
            if let id = request.resultAssetId, request.status == "done" {
                NavigationLink(value: Route.asset(id)) { content }
            } else {
                content
            }
        }
        .swipeActions {
            if request.isOpen {
                Button("Cancel", role: .destructive) {
                    Task { _ = try? await model.api?.cancelRequest(request.id) }
                }
            }
        }
    }

    @ViewBuilder
    private var icon: some View {
        switch request.status {
        case "queued": Image(systemName: "clock").foregroundStyle(.secondary)
        case "running": MarkLoader().controlSize(.mini)
        case "done": Image(systemName: "checkmark.circle.fill").foregroundStyle(Tone.done)
        case "failed": Image(systemName: "xmark.octagon.fill").foregroundStyle(Tone.needsYou)
        default: Image(systemName: "minus.circle").foregroundStyle(.secondary)
        }
    }
}

struct RequestsView: View {
    @Environment(AppModel.self) private var model
    @State private var requests: [ReviewRequest] = []

    var body: some View {
        List(requests) { RequestRow(request: $0) }
            .navigationTitle("Requests")
            .task {
                while !Task.isCancelled {
                    await model.untilBack()
                    if let api = model.api, let r = try? await api.requests() { requests = r }
                    try? await Task.sleep(for: .seconds(3))
                }
            }
    }
}

struct FileBrowserView: View {
    @Environment(AppModel.self) private var model
    let path: String
    @State private var listing: FileListing?
    @State private var error: String?
    @State private var query = ""
    @State private var choosing: FileEntry?
    @State private var sharing: FileEntry?
    @State private var syncing: FileEntry?
    @State private var toast: String?

    var body: some View {
        List {
            if let listing {
                if path.isEmpty, let updated = listing.updatedAt {
                    Text("As of \(Fmt.ago(updated)) · \(listing.root ?? "")").font(.caption).foregroundStyle(.secondary)
                }
                ForEach(entries(listing)) { entry in
                    if entry.dir {
                        NavigationLink(value: Route.folder(entry.path)) {
                            row(entry, icon: "folder.fill", detail: "\(entry.count ?? 0) files · \(Fmt.bytes(entry.size))")
                        }
                        .contextMenu { menu(entry) }
                    } else if let id = entry.assetId {
                        NavigationLink(value: Route.asset(id)) {
                            row(entry, icon: Kind.icon(entry.kind ?? ""), detail: "\(Fmt.bytes(entry.size)) · on the board",
                                published: true)
                        }
                        .contextMenu { menu(entry) }
                    } else {
                        Button { choosing = entry } label: {
                            row(entry, icon: Kind.icon(entry.kind ?? ""), detail: "\(Fmt.bytes(entry.size)) · \(Fmt.ago(entry.mtime))")
                        }
                        .foregroundStyle(.primary)
                        .contextMenu { menu(entry) }
                    }
                }
            } else if let error {
                Text(error).foregroundStyle(Tone.needsYou)
            } else {
                MarkLoader()
            }
        }
        .navigationTitle(path.isEmpty ? "Files on the Mac" : String(path.split(separator: "/").last ?? ""))
        .searchable(text: $query, prompt: "Filter")
        .task { await load() }
        .refreshable { await load() }
        .confirmationDialog(choosing?.name ?? "", isPresented: Binding(
            get: { choosing != nil }, set: { if !$0 { choosing = nil } }), titleVisibility: .visible) {
            if let entry = choosing {
                Button("Share to a channel…") { sharing = entry }
                Button("Auto-sync to a channel…") { syncing = entry }
            }
        } message: {
            Text(model.macOnline ? "The Mac makes a phone-sized copy and posts it."
                                 : "The Mac is offline; it will do this when it's back.")
        }
        .sheet(item: $sharing) { entry in
            ShareToChannelSheet(item: .macFile(path: entry.path, name: entry.name))
        }
        .sheet(item: $syncing, onDismiss: { Task { await load() } }) { entry in
            SyncSheet(path: entry.path, isFolder: entry.dir)
        }
        .overlay(alignment: .bottom) {
            if let toast {
                Text(toast).font(.footnote.weight(.medium)).padding(.horizontal, 14).padding(.vertical, 10)
                    .background(.regularMaterial, in: Capsule()).padding(.bottom, 20)
            }
        }
    }

    @ViewBuilder
    private func menu(_ entry: FileEntry) -> some View {
        Button { sharing = entry } label: {
            Label(entry.dir ? "Share everything in here…" : "Share to a channel…", systemImage: "bubble.left.and.bubble.right")
        }
        if let sync = entry.sync, sync.path == entry.path {
            Button(role: .destructive) { Task { await stopSync(sync) } } label: {
                Label("Stop auto-sync", systemImage: "arrow.triangle.2.circlepath")
            }
        } else if entry.sync == nil {
            Button { syncing = entry } label: {
                Label("Auto-sync to a channel…", systemImage: "arrow.triangle.2.circlepath")
            }
        }
        if let sync = entry.sync, let channel = sync.channelId {     // the channel it syncs to (MB-660)
            Divider()
            RefMenuItems([.channel(channel, title: sync.channelTitle)])
        }
    }

    private func entries(_ listing: FileListing) -> [FileEntry] {
        query.isEmpty ? listing.entries : listing.entries.filter { $0.name.localizedCaseInsensitiveContains(query) }
    }

    private func row(_ e: FileEntry, icon: String, detail: String, published: Bool = false) -> some View {
        HStack(spacing: 12) {
            Image(systemName: icon).foregroundStyle(e.dir ? Color.accentColor : Kind.color(e.kind ?? "")).frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                Text(e.name).lineLimit(1)
                Text(detail).font(.caption).foregroundStyle(.secondary)
                if let sync = e.sync {
                    Label(sync.path == e.path ? "Auto-syncs to “\(sync.channelTitle ?? "a channel")”"
                                              : "Auto-synced (\(sync.path))",
                          systemImage: "arrow.triangle.2.circlepath")
                        .font(.caption2.weight(.medium)).foregroundStyle(.tint).lineLimit(1)
                        .accessibilityIdentifier("synced-file")
                } else if e.containsSync == true {
                    Label("Has auto-synced files inside", systemImage: "arrow.triangle.2.circlepath")
                        .font(.caption2).foregroundStyle(.secondary)
                }
            }
            Spacer()
            if published { Image(systemName: "checkmark.circle.fill").foregroundStyle(Tone.done) }
        }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            listing = try await api.files(path: path)
            error = nil
        } catch { self.error = LoadFailure(error).message }
    }

    private func stopSync(_ sync: SyncRef) async {
        try? await model.api?.deleteSync(sync.id)
        withAnimation { toast = "Stopped auto-syncing \(sync.path)" }
        await load()
        try? await Task.sleep(for: .seconds(2))
        withAnimation { toast = nil }
    }
}


struct RunRow: View {
    let run: AgentRun
    var onStop: () -> Void

    var body: some View {
        let content = HStack(spacing: 10) {
            icon
            VStack(alignment: .leading, spacing: 2) {
                // the agent's profile; the row opens the run's channel (MB-660)
                RefLink(Ref.member(run.handle)) { Text("@\(run.handle)").font(.subheadline.weight(.semibold)) }
                Text(detail).font(.caption).foregroundStyle(run.status == "failed" ? Tone.needsYou : .secondary).lineLimit(2)
            }
            Spacer()
            Text(Fmt.ago(run.startedAt)).font(.mono(.caption2)).foregroundStyle(.secondary)
        }
        Group {
            if let channel = run.channelId {         // at the post that started it, where a run's link opens (MB-610, MB-660)
                NavigationLink(value: Route.channel(channel, focus: run.triggerMessageId)) { content }
            } else {
                content
            }
        }
        .swipeActions {
            if run.status == "running" { Button("Stop", role: .destructive, action: onStop) }
        }
    }

    private var detail: String {
        switch run.status {
        case "running": return "Working for \(run.progress)"
        case "cancelling": return "Stopping…"
        case "done":
            let cost = run.costUsd.map { String(format: " · $%.2f", $0) } ?? ""
            return "Done in \(Fmt.timecode(run.elapsed))\(cost)"
        case "cancelled": return "Stopped"
        default: return run.error ?? "Failed"
        }
    }

    @ViewBuilder
    private var icon: some View {
        switch run.status {
        case "running", "cancelling": MarkLoader().controlSize(.small)
        case "done": Image(systemName: "checkmark.circle.fill").foregroundStyle(Tone.done)
        case "cancelled": Image(systemName: "stop.circle").foregroundStyle(.secondary)
        default: Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Tone.warm)
        }
    }
}

/// A machine's page, as its row in Machines opens it: this Mac's details for the app's own Mac, else what it runs.
struct MachinePage: View {
    @Environment(AppModel.self) private var model
    let machine: String

    var body: some View {
        if let a = model.machines.first(where: { $0.machine == machine })?.agent, a.id == model.agent?.id {
            MacView()
        } else {
            MachinePartsPage(machine: machine)
        }
    }
}

/// One machine's page of what it runs (MB-32): every part by kind, with its version and state.
struct MachinePartsPage: View {
    @Environment(AppModel.self) private var model
    let machine: String

    var body: some View {
        List {
            if model.canOpenTerminals, TerminalTyping.allowed, let m = model.machines.first(where: { $0.machine == machine }) {
                Section("Terminal") { OpenTerminalRow(machine: m) }
            }
            Section {
                NavigationLink { MachinePermissionsPage(machine: machine) } label: {
                    Label("Permissions", systemImage: "lock.shield")
                }
            }
            MachinePartsList(machine: machine)
        }
            .lookSky()
            .navigationTitle(machine)
            .refreshable { await load() }
            .task { await load() }
    }

    private func load() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        await model.upkeep.load(api, ws: ws)
    }
}
