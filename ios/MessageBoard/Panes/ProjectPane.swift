import SwiftUI

// The Project pane (MB-377; James, thread 5179 [5880]/[5881]; core MB-376, Linear MB-378): one kind of
// panel for any project you've connected, drawn with the board we already have. A native project (MB)
// is core's items, its board and timeline as in Projects; one an extension serves (a Linear team) is
// that extension's board pane, opened by its target, and drawn by the same kanban, its moves going back
// through the node. A panel with no project yet lists the connected ones, and Add a project board makes
// a native one or connects what an extension offers: each board pane with `targets` names the command
// that lists what it opens (patchbay, 5179 [5894]), run as a job. Shared with the Mac.

/// A project in the workspace (GET /v1/workspaces/{ws}/projects): core's own, or an extension's board
/// by its target, once connected.
struct ConnectedProject: Hashable, Identifiable {
    enum Source: Hashable {
        case native
        case ext(name: String, open: String, target: JSONValue)

        /// as core takes it: "native", or {extension, open, target}
        var json: JSONValue {
            switch self {
            case .native: .string("native")
            case .ext(let name, let open, let target):
                .object(["extension": .string(name), "open": .string(open), "target": target])
            }
        }
    }

    let key: String
    let name: String
    let source: Source
    /// when it was archived (MB-537): out of the lists until it's restored, still read by its key; nil while live
    var archivedAt: Date? = nil
    /// core said `archived_at`, even as null: a core that archives (an older one's rows don't have it)
    var archives = false

    var id: String { key }

    init(key: String, name: String, source: Source, archivedAt: Date? = nil) {
        self.key = key
        self.name = name
        self.source = source
        self.archivedAt = archivedAt
        archives = archivedAt != nil
    }

    init?(_ json: JSONValue) {
        guard let o = json.object, let key = o["key"]?.string else { return nil }
        self.key = key
        name = o["name"]?.string ?? key
        if let s = o["source"]?.object, let ext = s["extension"]?.string, let open = s["open"]?.string {
            source = .ext(name: ext, open: open, target: s["target"] ?? .object([:]))
        } else {
            source = .native
        }
        archives = o["archived_at"] != nil
        archivedAt = BoardV1.seconds(o["archived_at"]?.string).map(Date.init(timeIntervalSince1970:))
    }

    /// A project as the typed API answers it: its key and title, where its board comes from, and when it was archived.
    /// Standard JSON leaves an unset time out, so `archives` is whether it has one: in the archived list, one without is
    /// a core that listed the live ones instead.
    init?(_ p: Components.Schemas.Project) {
        guard let key = p.key else { return nil }
        self.key = key
        name = p.work?.title ?? key
        if let s = p.source, let ext = s._extension {
            source = .ext(name: ext, open: s.open ?? "board", target: s.target.flatMap { V1Models.json($0) } ?? .object([:]))
        } else {
            source = .native
        }
        archivedAt = p.archivedAt
        archives = p.archivedAt != nil
    }

    /// the extension that serves it; nil for core's own
    var ext: String? {
        if case .ext(let name, _, _) = source { return name }
        return nil
    }

    /// what to open for an extension's project: its board pane, by its target
    var request: PaneRequest? {
        guard case .ext(let name, let open, let target) = source else { return nil }
        return PaneRequest(ext: name, open: open, target: target)
    }
}

/// The workspace's projects, as core lists them: read when a Project panel first shows, and again on
/// `project.updated`, `project.archived` and `project.restored`. The archived ones (MB-537) are their own list.
@MainActor @Observable
final class ConnectedProjects {
    private(set) var list: [ConnectedProject] = []
    private(set) var loaded = false
    private(set) var failure: String?
    /// the archived boards (`…/projects?archived=true`), the latest archived first
    private(set) var archived: [ConnectedProject] = []
    /// when core last said it can't archive (an older core: ProjectArchive.missing), so the menus leave it out
    private(set) var archiveMissing: Date?
    /// where the archive's requests go (tests: a stand-in core)
    @ObservationIgnored var wire: Wire = .shared

    func project(_ key: String) -> ConnectedProject? {
        list.first { $0.key.caseInsensitiveCompare(key) == .orderedSame }
    }

    /// an archived board, by its key (an old link, a panel left open on it)
    func archivedProject(_ key: String) -> ConnectedProject? {
        archived.first { $0.key.caseInsensitiveCompare(key) == .orderedSame }
    }

    /// a board a panel shows, live or archived: its name in the panel's title
    func shown(_ key: String) -> ConnectedProject? { project(key) ?? archivedProject(key) }

    /// under a Project panel's title: "archived", or the extension that serves it
    func subtitle(_ key: String) -> String? { archivedProject(key) != nil ? "archived" : project(key)?.ext }

    func load(_ api: API?) async {
        guard let api else {                        // signed in nowhere: nothing but core's own boards to show
            loaded = true
            return
        }
        async let shelf: Void = loadArchived(api)
        do {
            list = try await api.connectedProjects()
            failure = nil
        } catch is CancellationError {
            return
        } catch let error as URLError where error.code == .cancelled {   // its panel went: not a failure, the next one asks
            return
        } catch {
            failure = LoadFailure(error).message
        }
        await shelf
        loaded = true
    }

    /// core's list as a launch brought it (AppModel.launchAnswer)
    func take(_ list: [ConnectedProject]) {
        if list != self.list { self.list = list }
        failure = nil
        loaded = true
    }

    /// one just connected here, before core's event says so
    func adopt(_ p: ConnectedProject) {
        list.removeAll { $0.key == p.key }
        list.append(p)
    }

    // MARK: archived boards (MB-537; James, thread 2141 [16315], [16335])

    /// Whether the menus offer Archive and Restore: not for a while after core said it can't (ProjectArchive.retry).
    var canArchive: Bool { archiveMissing.map { Date().timeIntervalSince($0) > ProjectArchive.retry } ?? true }

    /// The archived boards. A core that lists the live ones instead (none of them archived) has nothing archived, and
    /// nothing to archive with.
    func loadArchived(_ api: API) async {
        do {
            let got = try await api.archivedProjects(wire: wire)
            if got.contains(where: { !$0.archives }) {
                archiveMissing = .now
                archived = []
            } else {
                archived = ProjectArchive.ordered(got)
            }
        } catch {
            if ProjectArchive.missing(error) { archiveMissing = .now }  // else what was listed stays
        }
    }

    /// Archives a board: out of the list into the archived ones at once, as core's answer has it.
    @discardableResult func archive(_ key: String, api: API) async throws -> ConnectedProject {
        do {
            let p = try await api.archiveProject(key, wire: wire)
            list.removeAll { $0.key == p.key }
            archived = ProjectArchive.ordered(archived.filter { $0.key != p.key } + [p])
            return p
        } catch {
            if ProjectArchive.missing(error) { archiveMissing = .now }
            throw error
        }
    }

    /// Restores an archived board: back in the list, out of the archived ones.
    @discardableResult func restore(_ key: String, api: API) async throws -> ConnectedProject {
        do {
            let p = try await api.restoreProject(key, wire: wire)
            archived.removeAll { $0.key == p.key }
            adopt(p)
            return p
        } catch {
            if ProjectArchive.missing(error) { archiveMissing = .now }
            throw error
        }
    }
}

/// Archiving a board (MB-537): it leaves the project lists, task search and auto mode, and stays readable by its key,
/// with Restore, until it's restored. Core's calls: ArchiveProject and RestoreProject, and ListProjects' `archived`.
enum ProjectArchive {
    /// how long the menus leave Archive out after core said it can't
    static let retry: TimeInterval = 3600
    static let olderCore = "This board's core can't archive projects yet"

    /// Whether a failure says core hasn't the routes: an older core answers an unknown route 404 "Not Found" (or, past a
    /// proxy, with no words). Core's own 404s for these say which project ("no project ZZ …").
    static func missing(_ error: Error) -> Bool {
        if let f = error as? BoardV1.Failure {
            return f.status == 405 || (f.status == 404 && (f.code == "http_404" || f.message == "Not Found"))
        }
        guard case APIError.http(let status, let said) = error else { return false }
        return status == 405 || (status == 404 && (said.isEmpty || said == "Not Found"))
    }

    /// the latest archived first
    static func ordered(_ list: [ConnectedProject]) -> [ConnectedProject] {
        list.sorted { ($0.archivedAt ?? .distantPast) > ($1.archivedAt ?? .distantPast) }
    }

    /// "Archive MB?" asks this under it
    static let confirmLine = "It leaves the project lists, task search and auto mode until you restore it."

    /// "Archived 21 Oct", for its row and its banner
    static func archived(_ p: ConnectedProject) -> String {
        guard let at = p.archivedAt else { return "Archived" }
        return "Archived \(at.formatted(.dateTime.day().month(.abbreviated)))"
    }
}

/// Archive… asked on a board: the confirm shows while this is set (AppModel.archiveAsked).
struct ArchiveAsk: Identifiable, Equatable {
    let key: String
    let name: String
    var id: String { key }
}

/// An archived board opened by its key (an old link, a panel left on it): a quiet line over it, when it was archived and
/// that it's read-only, with Restore (the archive key on the Mac, ⇧⌘A).
struct ArchivedBanner: View {
    @Environment(AppModel.self) private var model
    let project: ConnectedProject
    @State private var restoring = false

    /// what a replan of its bars says instead
    static func unchanged(_ p: ConnectedProject) -> String { "\(p.key) is archived: restore it to change it." }

    var body: some View {
        HStack(spacing: Space.s) {
            Image(systemName: "archivebox").foregroundStyle(.secondary)
            Text("\(ProjectArchive.archived(project)) · read-only")
                .font(.callout).foregroundStyle(.secondary).lineLimit(1)
            Spacer(minLength: Space.s)
            if restoring { MarkLoader().controlSize(.small) }
            Button("Restore", action: restore)
                .disabled(restoring)
                #if os(macOS)
                .help(Keys.shared.hint("Bring \(project.key) back into the lists", "project.archive"))
                #endif
                .accessibilityIdentifier("project-restore")
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .frame(maxWidth: 560, alignment: .leading)
        .background(Color.primary.opacity(0.06), in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("project-archived")
    }

    private func restore() {
        restoring = true
        Task {
            await model.restoreProject(project.key)
            restoring = false
        }
    }
}

/// Archive… asked anywhere (a project's menus, the Mac's key): "Archive MB?" and what it does, Archive (Return) or
/// Cancel (Esc). On the window's root, in both apps.
struct ArchiveConfirm: ViewModifier {
    @Environment(AppModel.self) private var model

    func body(content: Content) -> some View {
        content.alert(model.archiveAsked.map { "Archive \($0.key)?" } ?? "",
                      isPresented: Binding(get: { model.archiveAsked != nil }, set: { if !$0 { model.archiveAsked = nil } }),
                      presenting: model.archiveAsked) { ask in
            Button("Archive") { Task { await model.archiveProject(ask.key) } }.keyboardShortcut(.defaultAction)
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text(ProjectArchive.confirmLine)
        }
    }
}

extension AppModel {
    /// Whether a board can be archived from here: core's own or an extension's, live, on a core that archives.
    func canArchive(_ key: String) -> Bool {
        connectedProjects.canArchive && connectedProjects.archivedProject(key) == nil
            && (connectedProjects.project(key) != nil || projects.projects.contains { $0.ref == key })
    }

    func canRestore(_ key: String) -> Bool {
        connectedProjects.canArchive && connectedProjects.archivedProject(key) != nil
    }

    /// Archive… on a board: its confirm, or why there's none.
    func askArchive(_ key: String) {
        guard connectedProjects.canArchive else {
            notice = ProjectArchive.olderCore
            return
        }
        let name = connectedProjects.project(key)?.name ?? projects.projects.first { $0.ref == key }?.title ?? key
        archiveAsked = ArchiveAsk(key: key, name: name)
    }

    /// After you said yes: core archives it, it leaves the lists at once, and the notice says so (core's own words if
    /// it refuses: an agent on a board it doesn't own).
    func archiveProject(_ key: String) async {
        guard let api else { return }
        do {
            try await connectedProjects.archive(key, api: api)
            projects.forget(project: key)
            notice = "Archived \(key). Restore brings it back."
        } catch {
            notice = ProjectArchive.missing(error) ? ProjectArchive.olderCore : LoadFailure.line("Couldn't archive \(key)", error)
        }
    }

    /// Restore: back in the lists as it was.
    func restoreProject(_ key: String) async {
        guard let api else { return }
        do {
            try await connectedProjects.restore(key, api: api)
            notice = "Restored \(key)"
            await reloadProjects()
        } catch {
            notice = ProjectArchive.missing(error) ? ProjectArchive.olderCore : LoadFailure.line("Couldn't restore \(key)", error)
        }
    }
}

/// An extension's board that can open projects: its pane's `targets` command lists what it opens.
struct ProjectOffer: Hashable, Identifiable {
    let ext: String
    /// the extension's name, as the list shows it ("Linear")
    let title: String
    /// the board pane's id
    let pane: String
    /// the command that lists its targets (`linear.teams`)
    let command: String
    /// machines where a node runs it now
    let machines: [String]

    var id: String { ext + "/" + pane }

    /// Every board pane with `targets`, of the extensions a node runs now (GET …/extensions).
    static func offers(in extensions: JSONValue) -> [ProjectOffer] {
        guard case .array(let list) = extensions else { return [] }
        return list.flatMap { e -> [ProjectOffer] in
            guard let o = e.object, let id = o["id"]?.string else { return [] }
            let machines: [String] = Self.array(o["nodes"]).compactMap { n in
                guard let n = n.object, n["state"]?.string == "running" else { return nil }
                return n["machine"]?.string ?? n["node"]?.string
            }
            guard !machines.isEmpty else { return [] }
            return Self.array(o["panes"]).compactMap { p in
                guard let p = p.object, p["format"]?.string == "board", let pane = p["id"]?.string,
                      let command = p["targets"]?.string, !command.isEmpty else { return nil }
                return ProjectOffer(ext: id, title: o["name"]?.string ?? id.capitalized, pane: pane, command: command,
                                    machines: machines)
            }
        }
    }

    private static func array(_ v: JSONValue?) -> [JSONValue] {
        if case .array(let a)? = v { return a }
        return []
    }
}

/// One thing an offer opens: `{target, name, key}` from its `targets` command.
struct ProjectTarget: Hashable, Identifiable {
    let target: JSONValue
    let name: String
    /// the key it suggests
    let key: String?
    /// what it is in its tool (a Linear `team` or `project`), when the extension says
    var kind: String? = nil

    var id: String {
        let e = JSONEncoder()
        e.outputFormatting = .sortedKeys
        return (try? e.encode(target)).flatMap { String(data: $0, encoding: .utf8) } ?? name
    }

    /// The command's answer: `{targets: [...], text}`.
    static func list(_ answer: JSONValue) -> [ProjectTarget] {
        guard case .array(let list)? = answer.object?["targets"] else { return [] }
        return list.compactMap { t in
            guard let o = t.object, let target = o["target"], let name = o["name"]?.string else { return nil }
            return ProjectTarget(target: target, name: name, key: o["key"]?.string, kind: o["kind"]?.string)
        }
    }
}

enum ProjectKeys {
    /// What core takes as a project's key: 2–10 capitals and digits.
    static func valid(_ key: String) -> Bool {
        (2...10).contains(key.count) && key.allSatisfy { ("A"..."Z").contains($0) || ("0"..."9").contains($0) }
    }

    /// A key from a name: its words' first letters ("Alai Studios" → AS), or a one-word name's first three.
    static func suggested(_ name: String) -> String {
        let words = name.uppercased().split { !$0.isLetter && !$0.isNumber }.map { $0.filter(isKeyChar) }.filter { !$0.isEmpty }
        let initials = String(words.compactMap(\.first))
        if words.count > 1, initials.count >= 2 { return String(initials.prefix(10)) }
        return String((words.first ?? "").prefix(3))
    }

    private static func isKeyChar(_ c: Character) -> Bool {
        ("A"..."Z").contains(c) || ("0"..."9").contains(c)
    }
}

/// A Project panel: its project's board, the Roadmap, or (with neither yet) which project. The Mac's sidebar and the
/// iPad's Projects open a project or the Roadmap in one (James, thread 2141 [15646], [16126]). Its loading and what it
/// says draw on the panel's own sky.
struct ProjectPane: View {
    @Environment(AppModel.self) private var model
    /// the panel's id: an extension's board pane's slot
    let slot: UUID
    let key: String?
    /// every project's plan, not one project's (PanelContent.roadmap)
    var roadmap = false
    /// the panel is gone from the tiles, or shows another project now: an extension's board pane closes
    var isGone: () -> Bool = { false }
    /// puts a project in the panel (nil: back to asking which)
    let pick: (String?) -> Void
    /// Esc in the list of projects: back to "What goes here?"
    var back: (() -> Void)? = nil
    /// its panel has the focus: the list of projects takes the keys
    var focusWhen = true

    private var connected: ConnectedProjects { model.connectedProjects }

    var body: some View {
        Group {
            if roadmap {
                NativeProjectPane(home: nil)
            } else if let key {
                // an archived one (MB-537) as a live one, read-only under its banner: archiving it here keeps what's open
                if let project = connected.shown(key) {
                    if let request = project.request {
                        ExtensionPane(slot: slot, request: request, isGone: isGone)
                            .safeAreaInset(edge: .top, spacing: 0) {
                                if project.archivedAt != nil { ArchivedBanner(project: project).padding(Space.s) }
                            }
                    } else {
                        NativeProjectPane(home: project.key)
                    }
                } else if !connected.loaded {
                    LoadingView().frame(maxWidth: .infinity, maxHeight: .infinity)     // the board's own, so it doesn't jump
                } else if (connected.failure != nil && connected.list.isEmpty) || model.projects.projects.contains(where: { $0.ref == key }) {
                    // core's list couldn't be read, or doesn't have it yet: core's own board, which says if it can't load
                    NativeProjectPane(home: key)
                } else {
                    VStack(spacing: Space.m) {
                        Text("No project \(key) is connected.")
                            .font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        Button("Pick a project") { pick(nil) }
                    }
                    .padding(Space.xl)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            } else {
                ProjectChooser(pick: { pick($0) }, back: back, focusWhen: focusWhen)
            }
        }
        .task(id: connected.loaded) { if !connected.loaded { await connected.load(model.api) } }
    }
}

#if os(iOS)
/// A project's own screen in the iPhone's Projects (the iPad and the Mac open a Project panel): core's board, or, for a
/// project an extension serves, its board pane, as a Project panel shows it. Core's projects list says which.
struct ProjectScreen: View {
    @Environment(AppModel.self) private var model
    let key: String
    /// opens a card of core's own (its item's id)
    let open: (String) -> Void
    @State private var slot = UUID()

    private var connected: ConnectedProjects { model.connectedProjects }

    var body: some View {
        Group {
            if let project = connected.shown(key), let request = project.request {
                ExtensionPane(slot: slot, request: request, isGone: { true })
                    .navigationTitle(project.name)
                    .safeAreaInset(edge: .top, spacing: 0) {
                        if project.archivedAt != nil { ArchivedBanner(project: project).padding(Space.s) }
                    }
            } else if connected.loaded || connected.project(key) != nil {
                ProjectBoardView(key: key, open: open)
            } else {
                LoadingView().frame(maxWidth: .infinity, maxHeight: .infinity)     // the board's own, so it doesn't jump
            }
        }
        .background { SkyBackground() }        // loading on the theme's sky, as the board is, never the system's grey
        .task { if !connected.loaded { await connected.load(model.api) } }
    }
}
#endif

/// A native project in a panel: its board and timeline, as in Projects, or the Roadmap. A card opens beside the board
/// on the Mac, in a sheet on the iPhone and iPad (CardSheet).
private struct NativeProjectPane: View {
    /// the project (nil: the Roadmap)
    let home: String?
    /// the card open (its item's id)
    @State private var card: String?

    private func board(open: @escaping (String) -> Void) -> ProjectBoardView {
        guard let home else { return ProjectBoardView(roadmap: open, inPane: true) }
        return ProjectBoardView(key: home, open: open, inPane: true)
    }

    var body: some View {
        #if os(macOS)
        HStack(spacing: 0) {
            board(open: { id in withAnimation(.snappy(duration: 0.25)) { card = id } })
                .id(home)
            if let card {
                Divider()
                ProjectItemView(id: card)
                    .id(card)
                    .environment(\.besideBoard, true)
                    .frame(minWidth: 320, idealWidth: 420, maxWidth: 520)
                    .overlay(alignment: .topTrailing) {
                        Button { withAnimation(.snappy(duration: 0.25)) { self.card = nil } } label: {
                            Image(systemName: "xmark.circle.fill").font(.title3).foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain).padding(Space.s)
                        .keyboardShortcut(.cancelAction)
                        .help("Put the card away (Esc)")
                        .accessibilityLabel("Put the card away")
                    }
                    .transition(.move(edge: .trailing).combined(with: .opacity))
            }
        }
        .modifier(PutsAwayDeleted(card: $card))
        #else
        board(open: { card = $0 })
            .id(home)
            .modifier(CardSheet(card: $card))
        #endif
    }
}

/// A card deleted while it's open beside its board, or in its sheet (MB-576): put away.
struct PutsAwayDeleted: ViewModifier {
    @Environment(AppModel.self) private var model
    @Binding var card: String?

    func body(content: Content) -> some View {
        content.onChange(of: model.projects.deleted) { _, gone in
            if let card, gone.contains(card) {
                withAnimation(.snappy(duration: 0.25)) { self.card = nil }
            }
        }
    }
}

#if os(iOS)
/// A task's card in a sheet, Done to put it away. A post opened from its Posts puts the sheet away first, as a link
/// followed from a link's pane does, so the post never opens behind it (loupe, thread 14876 [15015]).
struct CardSheet: ViewModifier {
    @Binding var card: String?

    private struct Pick: Identifiable { let id: String }

    func body(content: Content) -> some View {
        content.modifier(PutsAwayDeleted(card: $card)).sheet(item: Binding(get: { card.map(Pick.init) }, set: { card = $0?.id })) { pick in
            NavigationStack {
                ProjectItemView(id: pick.id)
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { card = nil } } }
            }
            .modifier(TaskCloseAsks(sheet: true))           // its Duplicate of… and Delete…, over the sheet
            .environment(\.closeCardSheet) { card = nil }
        }
    }
}
#endif

/// A Project panel with no project yet: the connected ones, then Add a project board, all by keyboard
/// (KeyPicker; James, 5179 [5994]).
struct ProjectChooser: View {
    @Environment(AppModel.self) private var model
    let pick: (String) -> Void
    /// Esc with nothing typed: back to "What goes here?"
    var back: (() -> Void)? = nil
    /// its panel has the focus: the list takes the keys
    var focusWhen = true
    @State private var adding = false

    private var connected: ConnectedProjects { model.connectedProjects }

    static let add = "+add"

    /// the connected projects, then Add
    static func rows(_ list: [ConnectedProject]) -> [KeyPick] {
        list.map { KeyPick(id: $0.key, title: $0.name, detail: $0.ext, mark: .key($0.key), also: $0.key) }
            + [KeyPick(id: add, title: "Add a project board", mark: .symbol("plus"), action: true)]
    }

    var body: some View {
        VStack(spacing: Space.m) {
            if !connected.loaded {
                MarkLoader()
            } else {
                if let failure = connected.failure, connected.list.isEmpty {
                    Text(failure).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                }
                KeyPicker(title: "Which project?", prompt: "Find a project", rows: Self.rows(connected.list),
                          focusWhen: focusWhen && !adding,
                          pick: { r, _ in if r.id == Self.add { adding = true } else { pick(r.id) } }, back: back)
            }
        }
        .padding(Space.xl)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .sheet(isPresented: $adding) {
            AddProjectSheet { key in
                adding = false
                pick(key)
            }
        }
    }
}

/// Add a project board: a new project of core's own, or one an extension offers (a Linear team). By
/// keyboard as well: the list (KeyPicker), then a new project's name and key, Return to make it, Esc back.
struct AddProjectSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    /// the project to show, once it's connected
    let added: (String) -> Void
    @State private var making = false
    @State private var name = ""
    @State private var key = ""
    @State private var keyTyped = false
    @State private var busy: String?
    @State private var problem: String?
    @State private var offers: [ProjectOffer]?
    @State private var targets: [String: Listed] = [:]
    @FocusState private var field: Field?

    enum Listed: Equatable {
        case asking
        case got([ProjectTarget])
        case failed(String)
    }

    enum Field: Hashable { case name, key }

    private var connected: ConnectedProjects { model.connectedProjects }

    static let new = "+new"

    var body: some View {
        NavigationStack {
            VStack(spacing: Space.m) {
                if making {
                    newProject
                } else {
                    KeyPicker(title: nil, prompt: "Find a Linear project or team", rows: rows, focusWhen: !making,
                              pick: { r, _ in choose(r) }, back: { dismiss() })
                }
                if let problem {
                    Text(problem).foregroundStyle(Tone.needsYou).font(.callout).multilineTextAlignment(.center)
                }
                Spacer(minLength: 0)
            }
            .padding(Space.l)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            .navigationTitle(making ? "A new Pointman project" : "Add a project board")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        #if os(macOS)
        .frame(minWidth: 420, minHeight: 440)
        #endif
        .task { await ask() }
    }

    /// What each extension offers (a Linear project or team), each with its state, then a new project of
    /// Pointman's own, last: a Linear project is what's usually meant (James, 5179 [6036])
    private var rows: [KeyPick] {
        var out: [KeyPick] = []
        for offer in offers ?? [] {
            switch targets[offer.id] ?? .asking {
            case .asking:
                out.append(KeyPick(id: "asking:\(offer.id)", title: "Asking \(offer.title)…", unavailable: "…"))
            case .failed(let why):
                out.append(KeyPick(id: "failed:\(offer.id)", title: offer.title, unavailable: why))
            case .got(let list) where list.isEmpty:
                out.append(KeyPick(id: "none:\(offer.id)", title: offer.title, unavailable: "nothing to open yet"))
            case .got(let list):
                for t in list {
                    let already = connected.list.first { $0.source == .ext(name: offer.ext, open: offer.pane, target: t.target) }
                    let key = already?.key ?? t.key ?? ProjectKeys.suggested(t.name)
                    let what = [offer.title, t.kind].compactMap { $0 }.joined(separator: " ")    // "Linear project"
                    out.append(KeyPick(id: "t:\(offer.id):\(t.id)", title: t.name,
                                       detail: busy == t.id ? "Connecting…" : already != nil ? "Connected" : what,
                                       mark: .key(key), also: key + " " + what))
                }
            }
        }
        if offers == nil { out.append(KeyPick(id: "asking", title: "Asking the extensions…", unavailable: "…")) }
        return out + [KeyPick(id: Self.new, title: "New Pointman project", detail: "Pointman's own", mark: .symbol("plus"),
                              action: true)]
    }

    private func choose(_ r: KeyPick) {
        guard busy == nil else { return }
        if r.id == Self.new {
            problem = nil
            making = true
            field = .name
            return
        }
        for offer in offers ?? [] {
            guard case .got(let list)? = targets[offer.id], let t = list.first(where: { "t:\(offer.id):\($0.id)" == r.id }) else { continue }
            let source = ConnectedProject.Source.ext(name: offer.ext, open: offer.pane, target: t.target)
            if let already = connected.list.first(where: { $0.source == source }) {
                added(already.key)
                return
            }
            Task { await connect(key: t.key ?? ProjectKeys.suggested(t.name), name: t.name, source: source, busy: t.id) }
            return
        }
    }

    /// A new project's name and key: Return makes it, Esc goes back to the list.
    private var newProject: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            TextField("Name", text: $name)
                .focused($field, equals: .name)
                .onChange(of: name) { _, now in if !keyTyped { key = ProjectKeys.suggested(now) } }
                .onSubmit { field = .key }
                .accessibilityIdentifier("project-new-name")
            TextField("Key", text: Binding(get: { key }, set: { key = $0.uppercased(); keyTyped = true }))
                .focused($field, equals: .key)
                .onSubmit(make)
                .accessibilityIdentifier("project-new-key")
            Text(connected.project(key) != nil ? "\(key) is taken." : "Its key is 2 to 10 capitals and digits, like MB. Return makes it, Esc goes back.")
                .font(.caption).foregroundStyle(.secondary)
            HStack {
                Button("Back") { making = false }
                Spacer()
                if busy == "native" { MarkLoader().controlSize(.small) }
                Button("Make the project", action: make)
                    .keyboardShortcut(.defaultAction)
                    .disabled(!canMake)
                    .accessibilityIdentifier("project-new-make")
            }
        }
        .textFieldStyle(.roundedBorder)
        .frame(maxWidth: 360)
        .onKeyPress(.escape) {
            making = false
            return .handled
        }
        .onAppear { field = .name }
    }

    private var canMake: Bool {
        busy == nil && !name.trimmingCharacters(in: .whitespaces).isEmpty && ProjectKeys.valid(key) && connected.project(key) == nil
    }

    private func make() {
        guard canMake else { return }
        Task { await connect(key: key, name: name.trimmingCharacters(in: .whitespaces), source: .native, busy: "native") }
    }

    /// The extensions' boards that open projects, and what each opens.
    private func ask() async {
        guard let api = model.api else { return }
        if !connected.loaded { await connected.load(api) }
        let found = ProjectOffer.offers(in: (try? await api.extensionsListed()) ?? .null)
        offers = found
        await withTaskGroup(of: (String, Listed).self) { group in
            for offer in found {
                group.addTask {
                    do {
                        let answer = try await api.runCommand(offer.command, machine: offer.machines.first)
                        return (offer.id, .got(ProjectTarget.list(answer)))
                    } catch {
                        return (offer.id, .failed(LoadFailure(error).message))
                    }
                }
            }
            for await (id, listed) in group { targets[id] = listed }
        }
    }

    private func connect(key: String, name: String, source: ConnectedProject.Source, busy what: String) async {
        guard let api = model.api else { return }
        busy = what
        defer { busy = nil }
        do {
            let made = try await api.connectProject(key: key, name: name, source: source)
            connected.adopt(made)
            problem = nil
            added(made.key)
        } catch {
            problem = LoadFailure(error).message          // core's own words for a 400, 403 or 409
        }
    }
}
