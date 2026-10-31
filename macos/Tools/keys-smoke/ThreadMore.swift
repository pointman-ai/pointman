import AppKit
import SwiftUI

// The thread's More menu in the main window's toolbar (VEL-2). It's declared over the thread (PanelBody's ThreadMenuAbove),
// not in ThreadView, which is a new view for each thread, so the toolbar keeps its one item from thread to thread and
// only the menu changes: Copy Link, Rename… while the thread is yours and open, then Archive or Unarchive (MB-638), as the
// open thread says. Rename… from it asks the open thread for its title. These run after the archived threads' checks, on
// their stand-in core (`KEYS_SMOKE_ONLY=threadarchive`). Not checked here: Stop Auto-Sync, which needs a thread that syncs.

@MainActor private final class SeenMoreMenu { var menu: NSMenu? }

/// The window's toolbar item named More, and its menu's titles ("—" a divider): from the item's own menu where AppKit
/// has one, else from the menu a press on it opens (closed again at once).
@MainActor func toolbarMore(_ window: NSWindow) async -> (item: NSToolbarItem?, titles: [String], menu: NSMenu?) {
    let item = window.toolbar?.items.first { item in
        [item.label, item.paletteLabel, item.toolTip ?? ""].contains("More")
            || item.view.map { allViews($0).contains { $0.accessibilityLabel() == "More" } } == true
    }
    guard let item else { return (nil, [], nil) }
    func titles(_ menu: NSMenu) -> [String] { menu.items.filter { !$0.isHidden }.map { $0.isSeparatorItem ? "—" : $0.title } }
    if let menu = (item as? NSMenuToolbarItem)?.menu {
        menu.delegate?.menuNeedsUpdate?(menu)
        menu.update()
        if !titles(menu).isEmpty { return (item, titles(menu), menu) }
    }
    guard let view = item.view, view.window === window else { return (item, [], nil) }
    let seen = SeenMoreMenu()
    let began = NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: nil, queue: nil) { note in
        MainActor.assumeIsolated {
            guard seen.menu == nil, let menu = note.object as? NSMenu, menu.supermenu == nil else { return }
            seen.menu = menu
            RunLoop.main.add(Timer(timeInterval: 0.3, repeats: false) { _ in MainActor.assumeIsolated { menu.cancelTracking() } },
                             forMode: .eventTracking)
        }
    }
    defer { NotificationCenter.default.removeObserver(began) }
    let r = view.convert(view.bounds, to: nil)
    for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
        if let e = NSEvent.mouseEvent(with: type, location: NSPoint(x: r.midX, y: r.midY), modifierFlags: [],
                                      timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
                                      eventNumber: 0, clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1) {
            NSApp.postEvent(e, atStart: false)
        }
        await settle(0.15)
    }
    for _ in 0..<10 where seen.menu == nil { await settle(0.1) }
    await settle(0.3)
    return (item, seen.menu.map(titles) ?? [], seen.menu)
}

/// The main window's More menu: there over a thread, the same item from thread to thread, its menu the open thread's,
/// and its Rename… the open thread's.
@MainActor func threadMoreChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    guard let api = model.api else { check("threadmore: an API", false); return }
    ArchivedThreadsCore.threads.withLock {
        $0 = Dictionary(uniqueKeysWithValues: (0..<6).map { (100 + $0, ArchivedThreadsCore.Thread(title: "Thread \($0)", ago: Double($0 * 60))) })
    }
    ArchivedThreadsCore.asked.withLock { $0 = [] }
    BoardV1.answer(api, with: StubTransport { method, path, _ in ArchivedThreadsCore.answer(method, path) })
    _ = try? await model.workspaceID(BoardV1(api))
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    model.archives.forget()
    nav.sidebar = .channel(3)
    nav.show(thread: 100)
    nav.detailPath = []
    model.notice = nil
    window.makeFirstResponder(nil)
    NotificationCenter.default.post(name: .refresh, object: nil)            // the open thread from this core
    @MainActor func until(_ done: () -> Bool) async { for _ in 0..<40 where !done() { await settle(0.15) } }
    await until { model.archives.knows(100) }
    await settle(0.6)
    func toolbar() -> String {
        (window.toolbar?.items ?? []).map { "\(type(of: $0)) \($0.itemIdentifier.rawValue) '\($0.label)'" }.joined(separator: ", ")
    }

    // 1. over a thread of yours, open: Copy Link, Rename…, Archive
    let first = await toolbarMore(window)
    check("threadmore: over a thread of yours the toolbar's More has Copy Link, Rename… and Archive",
          first.titles == ["Copy Link", "Rename…", "Archive"], "More \(first.item == nil ? "not found" : "\(first.titles)"); toolbar: \(toolbar())")

    // 2. archived (⌃⌘E): the same item, its menu Copy Link and Unarchive, no Rename…
    await press("ctrl+cmd+e", window: window, gap: 0.6)
    await until { model.archives.state(of: 100) != nil && !model.archives.isGoing(100) }
    await settle(0.6)
    let archived = await toolbarMore(window)
    check("threadmore: archived, the same More item has Copy Link and Unarchive, and no Rename…",
          archived.item != nil && archived.item === first.item && archived.titles == ["Copy Link", "Unarchive"],
          "same item \(archived.item != nil && archived.item === first.item), More \(archived.titles); toolbar: \(toolbar())")
    await press("ctrl+cmd+e", window: window, gap: 0.6)
    await until { model.archives.state(of: 100) == nil && !model.archives.isGoing(100) }

    // 3. another thread opened: still the one item (the toolbar isn't made again for each thread), its menu that thread's
    nav.show(thread: 101)
    await until { model.archives.knows(101) }
    await settle(0.8)
    let next = await toolbarMore(window)
    check("threadmore: another thread opened keeps the toolbar's More item, its menu now that thread's",
          next.item != nil && next.item === first.item && next.titles == ["Copy Link", "Rename…", "Archive"]
          && (next.menu?.items.contains { $0.title == "Rename…" } ?? false),
          "same item \(next.item != nil && next.item === first.item), More \(next.titles), thread \(nav.thread ?? 0); toolbar: \(toolbar())")

    // 4. its Rename… asks the open thread for a new title (its alert, over the window)
    if let menu = next.menu, let i = menu.items.firstIndex(where: { $0.title == "Rename…" }) { menu.performActionForItem(at: i) }
    for _ in 0..<10 where window.attachedSheet == nil { await settle(0.15) }
    let sheet = window.attachedSheet
    check("threadmore: Rename… from the More menu opens the open thread's Rename",
          sheet != nil, "sheet \(sheet.map { "\(type(of: $0))" } ?? "none"), notice \(model.notice ?? "-")")
    if let sheet { await press("escape", window: sheet, gap: 0.4) }        // its Cancel
    if let left = window.attachedSheet { window.endSheet(left) }
    await settle(0.4)
    model.archives.forget()
    model.notice = nil
    nav.show(thread: 100)
    await settle(0.6)
}
