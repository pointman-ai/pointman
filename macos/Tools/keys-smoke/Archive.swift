import AppKit
import SwiftUI

// Archiving a board on the Mac by keys (MB-537; James, thread 2141 [16315], [16335]; keyboard-only, 5179 [5994]): ⇧⌘A
// on a project's sidebar row asks once, Return archives it and it leaves the list, Esc leaves it; the Archived heading
// under Projects is folded, F unfolds it, J points at the archived board and Return opens it read-only; ⇧⌘A on that
// board restores it; an agent's refusal shows in core's words; an older core takes the key away.
// `KEYS_SMOKE_ONLY=archive` runs just these; with KEYS_SMOKE_SHOTS set, each step by day and by night as archive-*.png.

/// Core's archive routes for the checks, in this process: the archived boards it keeps, what was asked, and how it
/// answers (its own words for an agent on ERR, or an older core's 404).
final class ArchiveSmoke: URLProtocol, @unchecked Sendable {
    enum Core { case archives, refuses, older }

    static let live = Locked(["PFE", "ERR"])
    static let shelf = Locked<[String]>([])
    static let asked = Locked<[String]>([])
    static let core = Locked(Core.archives)
    static let refusal = "an agent can archive only a project it owns: ERR's owner is @cairn"

    static func name(_ key: String) -> String { key == "PFE" ? "Pointman for Editors" : "Errand" }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url else { return }
        let method = request.httpMethod ?? "GET"
        Self.asked.withLock { $0.append("\(method) \(url.path)\(url.query.map { "?\($0)" } ?? "")") }
        let parts = url.path.split(separator: "/").map(String.init)          // v1 workspaces ws_1 projects KEY verb
        var status = 404
        var body: Any = ["error": ["code": "not_found", "message": "Not Found"]]
        let core = Self.core.withLock { $0 }
        if method == "GET", parts.last == "projects" {
            status = 200
            body = core == .older
                ? Self.live.withLock { $0 }.map { ["key": $0, "name": Self.name($0), "source": "native"] as [String: Any] }
                : Self.shelf.withLock { $0 }.map { ["key": $0, "name": Self.name($0), "source": "native", "archived_at": "2026-10-21T02:30:00.000Z"] as [String: Any] }
        } else if method == "POST", parts.count == 6, core != .older {
            let key = parts[4], verb = parts[5]
            if core == .refuses || key == "ERR" {
                status = 403
                body = ["error": ["code": "forbidden", "message": Self.refusal]]
            } else if verb == "archive" {
                Self.live.withLock { $0.removeAll { $0 == key } }
                Self.shelf.withLock { $0.append(key) }
                status = 200
                body = ["key": key, "name": Self.name(key), "source": "native", "archived_at": "2026-10-21T02:30:00.000Z"]
            } else if verb == "restore" {
                Self.shelf.withLock { $0.removeAll { $0 == key } }
                Self.live.withLock { $0.insert(key, at: 0) }
                status = 200
                body = ["key": key, "name": Self.name(key), "source": "native", "archived_at": NSNull()]
            }
        }
        let data = (try? JSONSerialization.data(withJSONObject: body)) ?? Data()
        let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
}

@MainActor func archiveChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("archive: an API", false); return }
    let configBefore = model.config
    ArchiveSmoke.live.withLock { $0 = ["PFE", "ERR"] }
    ArchiveSmoke.shelf.withLock { $0 = [] }
    ArchiveSmoke.asked.withLock { $0 = [] }
    ArchiveSmoke.core.withLock { $0 = .archives }
    let hold = Locked(false)
    // the boards' list as core has it now (archived ones left out); the rest as the project checks' core answers
    BoardV1.answer(api, with: StubTransport { method, path, _ in
        if method == "GET", path.contains("/items"), path.contains("level=project") {
            let rows = ArchiveSmoke.live.withLock { $0 }.map { key in
                #"{"id": "item_\#(key == "PFE" ? 1 : 2)", "ref": "\#(key)", "level": "project", "kind": "project", "title": "\#(ArchiveSmoke.name(key))", "state": "Active", "category": "active", "rank": "\#(key == "PFE" ? "a" : "b")", "ready": true, "revision": 1, "created_at": "2026-10-19T14:00:00Z", "updated_at": "2026-10-19T14:00:00Z", "auto": false}"#
            }
            return (200, Data(#"{"items": [\#(rows.joined(separator: ", "))]}"#.utf8))
        }
        return await projectAnswer(method, path, hold: hold)
    })
    let wireBefore = model.connectedProjects.wire
    model.connectedProjects.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [ArchiveSmoke.self] }
    _ = try? await model.workspaceID(BoardV1(api))
    var own = configBefore ?? AppConfig()
    own.values[SidebarLayout.itemsKey] = .array([.string("today"), .string("projects"), .string("board")])
    model.config = own
    await model.reloadProjects()
    await model.connectedProjects.loadArchived(api)
    UserDefaults.standard.set(ProjectView.board.rawValue, forKey: "projectView")
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    window.makeFirstResponder(nil)
    await settle(1.0)
    func posts() -> [String] { ArchiveSmoke.asked.withLock { $0 }.filter { $0.hasPrefix("POST") } }
    func said() -> String {
        "live \(model.projects.projects.compactMap(\.ref)), archived \(model.connectedProjects.archived.map(\.key)), row \(nav.sidebarProject ?? "-"), "
            + "asked \(model.archiveAsked?.key ?? "-"), sheet \(window.attachedSheet != nil), notice \(model.notice ?? "-"), "
            + "panel \(nav.panels.focusedPanel?.content?.project ?? "-"), keys in \(String(describing: nav.keysIn)), posts \(posts())"
    }
    @MainActor func toSidebar() async {
        for _ in 0..<3 {
            await press("opt+cmd+1", window: window, gap: 0.6)
            for _ in 0..<8 where nav.keysIn != .sidebar { await settle(0.25) }
            if nav.keysIn == .sidebar { return }
        }
    }
    /// K from where the keys are until they're on `key`'s row (a few rows up from c3)
    @MainActor func up(to key: String) async {
        for _ in 0..<8 where nav.sidebarProject != key { await press("k", window: window, gap: 0.3) }
    }
    @MainActor func shoot(_ name: String) async {
        await projectShoot("archive-\(name)", window)
        if let sheet = window.attachedSheet { await projectShoot("archive-\(name)-sheet", sheet) }
    }

    // ⇧⌘A on PFE's row: one confirm; Esc leaves it; again and Return archives it, out of the list at once
    await toSidebar()
    await up(to: "PFE")
    let onPFE = nav.sidebarProject == "PFE"
    await press("shift+cmd+a", window: window, gap: 0.8)
    let askedPFE = model.archiveAsked?.key == "PFE" && window.attachedSheet != nil
    await shoot("confirm")
    await press("escape", window: window, gap: 0.8)
    let leftAlone = model.archiveAsked == nil && window.attachedSheet == nil && posts().isEmpty
    check("⇧⌘A on a project's sidebar row asks once (\"Archive PFE?\"), and Esc leaves it", onPFE && askedPFE && leftAlone, said())
    await toSidebar()
    await up(to: "PFE")
    await press("shift+cmd+a", window: window, gap: 0.8)
    await press("enter", window: window, gap: 0.8)
    for _ in 0..<20 where model.connectedProjects.archived.isEmpty { await settle(0.25) }
    await settle(0.5)
    check("Return archives it: core asked once, out of the list at once, in Archived",
          posts() == ["POST /v1/workspaces/ws_1/projects/PFE/archive"] && model.projects.projects.compactMap(\.ref) == ["ERR"]
          && model.connectedProjects.archived.map(\.key) == ["PFE"] && model.notice == "Archived PFE. Restore brings it back.", said())
    await shoot("archived-folded")

    // Archived is folded: J from ERR's row goes to its heading, then Board's, never onto an archived board; K back,
    // F unfolds it, J points at PFE there, and Return opens its board read-only
    await toSidebar()
    await up(to: "ERR")
    var passed: [String?] = []
    for _ in 0..<2 {
        await press("j", window: window, gap: 0.3)
        passed.append(nav.sidebarProject)
    }
    await press("k", window: window, gap: 0.3)
    await press("f", window: window, gap: 0.5)
    await press("j", window: window, gap: 0.4)
    let onArchived = nav.sidebarProject
    check("Archived under Projects is folded: J goes past its heading to Board's; F unfolds it and J points at PFE",
          passed == [nil, nil] && onArchived == "PFE", "passed \(passed), then \(onArchived ?? "-"); \(said())")
    await shoot("archived-open")
    await press("enter", window: window, gap: 1.0)
    for _ in 0..<20 where model.projects.boards["PFE"] == nil { await settle(0.25) }
    await settle(0.8)
    let openedArchived = nav.panels.focusedPanel?.content == PanelContent(kind: .project, project: "PFE")
        && MacActions(model: model, nav: nav).archiveTarget == "PFE" && model.canRestore("PFE")
    check("Return on an archived board opens it in a Project panel, read-only with its Restore", openedArchived
          && model.projects.boards["PFE"] != nil, said())
    await shoot("board")

    // ⇧⌘A on the archived board: back in the lists as it was, no confirm
    await press("shift+cmd+a", window: window, gap: 0.8)
    for _ in 0..<20 where !model.connectedProjects.archived.isEmpty || !model.projects.projects.contains(where: { $0.ref == "PFE" }) {
        await settle(0.25)
    }
    await settle(0.5)
    check("⇧⌘A on the archived board restores it at once: out of Archived, back in the list",
          posts().last == "POST /v1/workspaces/ws_1/projects/PFE/restore" && window.attachedSheet == nil
          && model.connectedProjects.archived.isEmpty && Set(model.projects.projects.compactMap(\.ref)) == ["PFE", "ERR"]
          && model.notice == "Restored PFE", said())
    await shoot("restored")

    // an agent on a board it doesn't own: core's words, the board where it was
    await toSidebar()
    await up(to: "ERR")
    await press("shift+cmd+a", window: window, gap: 0.8)
    await press("enter", window: window, gap: 0.8)
    for _ in 0..<20 where posts().last != "POST /v1/workspaces/ws_1/projects/ERR/archive" { await settle(0.25) }
    await settle(0.5)
    check("a refusal shows in core's words and leaves the board in the list",
          model.notice == "Couldn't archive ERR: \(ArchiveSmoke.refusal)" && model.projects.projects.contains { $0.ref == "ERR" }
          && model.connectedProjects.archived.isEmpty, said())
    await shoot("refused")

    // an older core: archived=true lists the live boards, with no archived_at; the key does nothing, its menus are off
    ArchiveSmoke.core.withLock { $0 = .older }
    await model.connectedProjects.loadArchived(api)
    let before = posts().count
    await toSidebar()
    await up(to: "PFE")
    await press("shift+cmd+a", window: window, gap: 0.8)
    check("an older core: no Archived, and ⇧⌘A asks nothing",
          model.connectedProjects.archived.isEmpty && !MacActions(model: model, nav: nav).can("project.archive")
          && model.archiveAsked == nil && window.attachedSheet == nil && posts().count == before, said())

    model.connectedProjects.wire = wireBefore
    model.notice = nil
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.first(where: { $0.content?.kind != .thread }) { nav.panels.close(other.id) }
    if nav.panels.focusedPanel?.content?.kind == .project { nav.show(thread: 100) }
    model.config = configBefore
    await settle(0.6)
}
