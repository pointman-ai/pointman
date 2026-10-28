import AppKit
import SwiftUI

// A thread's status lines folded into one pill above the reply box (MB-629; James, thread 649 [20276]: "when multiple agent
// actions / stuck / etc are in a single thread they all pile up making it hard to read"), and ⌥⌘S (keys.toml's
// thread.status) opening and folding it, as the Mac is used from the keyboard. Thread 101 of the smoke's own, with one
// late and two waiting: one pill, folded; ⌥⌘S opens it and folds it again; open, it stays open leaving the thread and
// coming back, and a new line folds it; with one line, ⌥⌘S says so. `KEYS_SMOKE_ONLY=statuspill` runs just these; with
// KEYS_SMOKE_SHOTS set, mac-statuspill-folded and mac-statuspill-open, by day and by night.

@MainActor func statusPillChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    let now = Date().timeIntervalSince1970
    func line(_ handle: String, _ state: String, waitingOn: [String] = [], late: Double = 0) -> StatusLine {
        StatusLine(handle: handle, name: handle.capitalized, state: state, since: now - 600, waitingOn: waitingOn,
                   expectBy: state == "overdue" ? now - late : nil)
    }
    let three = [line("typesinbox", "overdue", late: 353 * 60), line("loupe", "waiting", waitingOn: ["Typesapps"]),
                 line("shipwright", "waiting", waitingOn: ["Typesstream", "Typesjobs"])]
    guard var cached = model.threadCache[101] else { check("statuspill: the smoke's thread 101", false); return }
    cached.status = three
    model.threadCache[101] = cached
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    // closing panels and opening the channel land a moment later and can put thread 100 back over 101 as they do, so ⌥⌘S
    // went to 100's empty set ("No agent is at work here"; the gate's statuspill failed twice so on 9e3b7fb2): let them
    // land first, and press only once 101 is the thread shown
    await settle(0.8)
    for _ in 0..<8 where nav.thread != 101 {
        nav.show(thread: 101)
        await settle(0.4)
    }
    nav.detailPath = []
    model.notice = nil
    window.makeFirstResponder(nil)
    await settle(1.2)

    let pills = StatusPills.shared
    let set = ThreadStatusSet(status: three, runs: [])
    func open() -> Bool { pills.isOpen(101, set) }
    func said() -> String {
        "pill \(set.summary), open \(open()), notice \(model.notice ?? "-"); cached \(model.threadCache[101]?.status?.count ?? -1), "
            + "live \(model.threadStatus[101]?.count ?? -1), thread \(nav.thread ?? 0), panels \(nav.panels.count), "
            + "key \(window.isKeyWindow), app active \(NSApp.isActive)"
    }
    let act = MacActions(model: model, nav: nav)

    // 1. one pill, folded; ⌥⌘S opens it, ⌥⌘S again folds it
    let foldedFirst = !open()
    await shots("statuspill-folded", window)
    await press("opt+cmd+s", window: window, gap: 0.6)
    let opened = open()
    await shots("statuspill-open", window)
    await press("opt+cmd+s", window: window, gap: 0.6)
    check("statuspill: one late and two waiting are one pill, folded; ⌥⌘S opens it and ⌥⌘S again folds it",
          set.summary == "1 late · 2 waiting" && act.can("thread.status") && foldedFirst && opened && !open(), said())

    // 2. open, it stays open leaving the thread and coming back; a new line folds it
    await press("opt+cmd+s", window: window, gap: 0.6)
    nav.show(thread: 100)
    await settle(0.6)
    nav.show(thread: 101)
    await settle(1.2)
    let kept = open()
    let four = three + [line("cairn", "offline")]
    model.threadStatus[101] = four
    await settle(0.8)
    check("statuspill: open, it stays open leaving the thread and coming back; a line coming in folds it",
          kept && !open() && !pills.isOpen(101, ThreadStatusSet(status: four, runs: [])), "kept \(kept); \(said())")

    // 3. one line is its row, with nothing to open: ⌥⌘S says so
    model.threadStatus[101] = [line("loupe", "waiting", waitingOn: ["Typesapps"])]
    await settle(0.8)
    model.notice = nil
    await press("opt+cmd+s", window: window, gap: 0.6)
    check("statuspill: one line is its own row; ⌥⌘S says there's nothing to fold",
          model.notice == "Only one line here, already in full", said())

    model.threadStatus[101] = nil
    cached.status = nil
    model.threadCache[101] = cached
    model.notice = nil
    nav.show(thread: 100)
    await settle(0.6)
}
