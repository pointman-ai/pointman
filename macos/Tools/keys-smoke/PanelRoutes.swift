import AppKit
import Foundation

// What `nav.detailPath` was to the checks (MB-737): no page fills the window now, so a profile, a task's card, a post's files
// and a file are panels. These read the window's panels as the routes that opened them.
extension Navigator {
    /// the routes the panels show, left to right
    @MainActor var routes: [Route] { panels.tree.leaves.compactMap { Self.route(of: $0.content) } }

    /// the route of the panel with the keys, else the last one on screen
    @MainActor var lastRoute: Route? { Self.route(of: panels.focusedPanel?.content) ?? routes.last }

    /// closes the panels that show a route, as the checks reset the window between cases; as ⌘W does, the panel that
    /// takes the focus takes the keys (a board's cards after its card's panel goes)
    @MainActor func closeRoutes() {
        let was = panels.focused
        for leaf in panels.tree.leaves where Self.route(of: leaf.content) != nil { panels.close(leaf.id) }
        if panels.focused != was { enterPanel() }
    }

    static func route(of content: PanelContent?) -> Route? {
        guard let content else { return nil }
        switch content.kind {
        case .profile: return content.handle.map { .profile($0) }
        case .item: return content.item.map { .item($0) }
        case .attachments: return content.message.map { .message($0) }
        case .file: return content.asset.map { .asset($0, seek: content.seek, version: content.version, thread: content.thread) }
        default: return nil
        }
    }
}

/// No page fills the window (MB-737; James, thread 649 [27860]): a profile opened by a link (a name or face in a post, the
/// agents list's rows, ⌘K) is a panel beside the thread, the window's other panels still there; it takes the keys, and
/// closes like any panel.
@MainActor func profilePanelChecks(model: AppModel, nav: Navigator, window: NSWindow) async {
    let layout = nav.panels.tree, wasFocused = nav.panels.focused
    nav.closeRoutes()
    nav.panels.adopt(.leaf(Panel(content: .thread(100))))
    await settle(0.5)
    nav.panels.split(.h, content: .thread(101))
    await settle(0.8)
    let before = nav.panels.count
    // a link to a member, as a name or a face in a post and a row of the agents list make it
    let opened = nav.handle(Ref.member("loupe"))
    await settle(1.0)
    let profile = nav.panels.tree.leaves.first { $0.content == .profile("loupe") }
    let threads = nav.panels.tree.leaves.filter { $0.content?.kind == .thread }.count
    check("a link to a member opens their profile in a panel, the window's other panels still there",
          opened && profile != nil && nav.panels.count == before + 1 && threads == 2 && nav.panels.focused == profile?.id,
          "handled \(opened), panels \(before) → \(nav.panels.count), threads \(threads), focused profile \(nav.panels.focused == profile?.id)")
    nav.open(.profile("loupe"))
    await settle(0.4)
    check("the same profile again takes the focus, with no second panel", nav.panels.count == before + 1, "panels \(nav.panels.count)")
    if let profile { nav.panels.close(profile.id) }
    await settle(0.4)
    check("a profile panel closes like any panel", nav.panels.count == before && nav.routes.isEmpty, "panels \(nav.panels.count), routes \(nav.routes)")
    await pagePanelShots(nav: nav, window: window)
    nav.panels.adopt(layout)
    nav.panels.focus(wasFocused)
    await settle(0.5)
}

/// With KEYS_SMOKE_SHOTS set: a profile, a task's card and a doc page, each in a panel beside a thread, by day and by night
/// (pages-profile, pages-task and pages-doc).
@MainActor func pagePanelShots(nav: Navigator, window: NSWindow) async {
    guard ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] != nil else { return }
    let readme = URL(string: "https://github.com/\(Docs.repo)/blob/main/\(Docs.index)")!
    for (name, route) in [("profile", Route.profile("loupe")), ("task", .item("PFE-12")), ("doc", .doc(Docs.page(for: readme) ?? readme))] {
        nav.closeRoutes()
        for leaf in nav.panels.tree.leaves where leaf.content?.kind == .page { nav.panels.close(leaf.id) }
        nav.panels.adopt(.leaf(Panel(content: .thread(100))))
        nav.show(thread: 100)
        await settle(0.8)
        nav.open(route)
        await settle(name == "doc" ? 4 : 1.5)
        await projectShoot("pages-\(name)", window)
    }
    nav.closeRoutes()
    for leaf in nav.panels.tree.leaves where leaf.content?.kind == .page { nav.panels.close(leaf.id) }
}
