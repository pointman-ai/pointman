import SwiftUI

// The Projects tab on the iPhone, and the Projects section of the iPad's sidebar (design: channel 2141,
// the options page [2149]): My work on top, then the projects, each opening its board. Colours keep
// their meanings (ui-rules.md): red only for what waits on you or failed, the accent for work going
// on, green for done.

struct ProjectsView: View {
    @Environment(AppModel.self) private var model
    /// Archived unfolded (MB-537): folded each time (renders open it)
    @State var archivedOpen = false

    var body: some View {
        let projects = model.projects
        List {
            Section {
                RouteLink(route: .myWork) { MyWorkRow() }
                    .listRowBackground(Color.clear)
            }
            Section("Projects") {
                if UIDevice.current.userInterfaceIdiom == .pad {     // every project's plan; no Roadmap on the iPhone (MB-81)
                    RouteLink(route: .roadmap) {
                        Label {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("Roadmap").font(.body.weight(.semibold))
                                Text("Every project's epics on one timeline").font(.subheadline).foregroundStyle(.secondary)
                            }
                        } icon: {
                            Image(systemName: "chart.bar.doc.horizontal").font(.title2).foregroundStyle(Tone.new)
                        }
                        .padding(.vertical, Space.xs)
                    }
                    .listRowBackground(Color.clear)
                    .accessibilityIdentifier("projects-roadmap")
                }
                ForEach(projects.projects, id: \.id) { p in
                    let key = p.ref ?? p.id
                    RouteLink(route: .project(key)) { ProjectRow(project: p) }
                        .listRowBackground(Color.clear)
                        .contextMenu {                        // the long-press (MB-537)
                            Button("Archive Project…", systemImage: "archivebox") { model.askArchive(key) }
                                .disabled(!model.canArchive(key))
                        }
                }
            }
            let archived = model.connectedProjects.archived
            if !archived.isEmpty {
                Section {
                    DisclosureGroup(isExpanded: $archivedOpen) {
                        ForEach(archived) { p in
                            HStack(spacing: Space.s) {
                                RouteLink(route: .project(p.key)) { ArchivedProjectRow(project: p) }
                                Button("Restore") { Task { await model.restoreProject(p.key) } }
                                    .buttonStyle(.borderless)
                                    .disabled(!model.canRestore(p.key))
                                    .accessibilityIdentifier("project-restore-\(p.key)")
                            }
                            .listRowBackground(Color.clear)
                            .contextMenu {
                                Button("Restore Project", systemImage: "arrow.uturn.backward") { Task { await model.restoreProject(p.key) } }
                                    .disabled(!model.canRestore(p.key))
                            }
                        }
                    } label: {
                        Label { Text("Archived \(Text("\(archived.count)").foregroundStyle(.secondary))") } icon: {
                            Image(systemName: "archivebox").foregroundStyle(.secondary)
                        }
                    }
                    .accessibilityIdentifier("projects-archived")
                    .listRowBackground(Color.clear)
                }
            }
        }
        .overlay {
            if projects.projects.isEmpty && model.connectedProjects.archived.isEmpty {
                if let failure = projects.failure {
                    LoadFailedView(failure: failure) { await load() }
                } else if !projects.loadedOnce {
                    LoadingView()
                } else {
                    ContentUnavailableView("No projects yet", systemImage: "rectangle.split.3x1",
                                           description: Text("A project made with `pointman projects apply` or by an agent shows here."))
                }
            }
        }
        .lookSky()
        .navigationTitle("Projects")
        // the gear, as every other tab has (Projects had none: Settings was a tab away; iobugs, channel 7376)
        .toolbar { if !model.columns { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } } }   // the iPad's sidebar has it
        .task { await load() }
        .refreshable { await load() }
    }

    private func load() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        async let shelf: Void = model.connectedProjects.loadArchived(api)
        await model.projects.loadProjects(api, ws: ws)
        await shelf
    }
}

/// An archived board under Projects' Archived (MB-537): its key, name and when it was archived. It opens read-only.
struct ArchivedProjectRow: View {
    let project: ConnectedProject

    var body: some View {
        HStack(spacing: Space.m) {
            ProjectKey(key: project.key).opacity(0.7)
            VStack(alignment: .leading, spacing: 2) {
                Text(project.name).font(.body.weight(.semibold)).foregroundStyle(.secondary).lineLimit(1)
                Text(ProjectArchive.archived(project)).font(.subheadline).foregroundStyle(.tertiary).lineLimit(1)
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, Space.xs)
        .accessibilityElement(children: .combine)
    }
}

/// A project: its key, name, state and lead.
struct ProjectRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let project: BoardV1.Item

    var body: some View {
        HStack(spacing: Space.m) {
            ProjectKey(key: project.ref ?? "?")
            VStack(alignment: .leading, spacing: 2) {
                Text(project.title).font(.body.weight(.semibold)).lineLimit(1)
                Text(line).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 0)
            if let lead = project.leadHandle ?? project.ownerHandle {
                RefLink(Ref.member(lead)) { Avatar(member: model.members.first { $0.handle == lead }, size: 24) }   // MB-660
                    .accessibilityLabel("@\(lead)'s profile")
            }
            if project.progress != nil { ProgressRing(progress: project.progress) }
        }
        .padding(.vertical, Space.xs)
        .accessibilityElement(children: .combine)
        .accessibilityAction(named: "Open lead's profile") {
            if let lead = project.leadHandle ?? project.ownerHandle { openURL(Ref.member(lead)) }
        }
    }

    /// "Active · 6 open · team mb"
    private var line: String {
        var parts = [project.state]
        if let p = project.progress {
            let open = p.filter { !["done", "dropped"].contains($0.key) }.values.reduce(0, +)
            parts.append("\(open) open")
        }
        if let team = project.team { parts.append("team \(team)") }
        return parts.joined(separator: " · ")
    }
}

/// My work's row on top of Projects: what's waiting on you, and what you're doing.
struct MyWorkRow: View {
    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text("My work").font(.body.weight(.semibold))
                Text("What you own, do and review, in every project").font(.subheadline).foregroundStyle(.secondary)
            }
        } icon: {
            Image(systemName: "person.crop.circle.badge.checkmark").font(.title2).foregroundStyle(.tint)   // chrome, not a link (MB-803)
        }
        .padding(.vertical, Space.xs)
    }
}

/// My work, across projects: reviews waiting on you first, then what you own or do, by where it
/// stands. Held items get their own section, since a person holds them on purpose.
struct MyWorkView: View {
    @Environment(AppModel.self) private var model
    @State private var mine: [BoardV1.Item] = []
    @State private var reviews: [BoardV1.Item] = []
    @State private var failure: LoadFailure?
    @State private var loaded = false

    var body: some View {
        List {
            group("Waiting on you", reviews, tone: Tone.needsYou)
            group("Held", mine.filter { $0.held != nil })
            ForEach([ProjectColumn.review, .active, .todo, .triage, .backlog]) { column in
                group(column.title, mine.filter { $0.held == nil && $0.category == column.rawValue && !reviews.contains($0) })
            }
        }
        .overlay {
            if mine.isEmpty && reviews.isEmpty {
                if let failure { LoadFailedView(failure: failure) { await load() } }
                else if !loaded { LoadingView() }
                else { ContentUnavailableView("Nothing on your plate", systemImage: "checkmark.circle",
                                              description: Text("Items you own, do or review show here.")) }
            }
        }
        .lookSky()
        .navigationTitle("My work")
        .task { await load() }
        .refreshable { await load() }
    }

    @ViewBuilder private func group(_ title: String, _ listed: [BoardV1.Item], tone: Color? = nil) -> some View {
        let items = current(listed)
        if !items.isEmpty {
            Section {
                ForEach(items, id: \.id) { item in
                    RouteLink(route: .item(item.id), from: .list) { MyWorkItemRow(item: item) }
                        .listRowBackground(Color.clear)
                        .contextMenu { TaskCloseItems(item: item) }      // the long-press: Close as, Delete… (MB-576)
                }
            } header: {
                HStack {
                    Text(title)
                    Spacer()
                    if let tone { CountBadge(text: "\(items.count)", tone: tone) }
                }
            }
        }
    }

    /// As the board has them now: one closed or deleted from its menu (MB-576) leaves at once.
    private func current(_ items: [BoardV1.Item]) -> [BoardV1.Item] {
        let projects = model.projects
        return items.compactMap { projects.deleted.contains($0.id) ? nil : projects.items[$0.id] ?? $0 }
            .filter { !ProjectsModel.closed($0.category) }
    }

    private func load() async {
        guard let api = model.api, let ws = try? await model.workspaceID(BoardV1(api)) else { return }
        let v1 = BoardV1(api)
        do {
            async let own = v1.allItems(.init(level: "task", mine: true), in: ws)
            async let inReview = v1.allItems(.init(level: "task", category: "review"), in: ws)
            let me = model.me?.handle
            mine = try await own.filter { !["done", "dropped"].contains($0.category) }
            reviews = try await inReview.filter { item in me.map { item.reviewerHandles.contains($0) } ?? false }
            for item in mine + reviews { model.projects.took(item) }
            failure = nil
        } catch {
            failure = LoadFailure(error)
        }
        loaded = true
    }
}

struct MyWorkItemRow: View {
    let item: BoardV1.Item

    var body: some View {
        HStack(spacing: Space.m) {
            if let column = ProjectColumn(rawValue: item.category) { ColumnDot(column: column) }
            VStack(alignment: .leading, spacing: 2) {
                Text(item.title).font(.body.weight(.semibold)).lineLimit(2)
                Text([item.ref, item.state, item.held].compactMap { $0 }.joined(separator: " · "))
                    .font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
            }
        }
        .padding(.vertical, Space.xs)
        .accessibilityElement(children: .combine)
    }
}
