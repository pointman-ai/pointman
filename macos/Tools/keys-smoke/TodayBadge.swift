import AppKit
import SwiftUI

// Today's badge (MB-575; James, thread 649 [17188]: "if waiting on you section is active in the Today tab, ... we should
// see a notification number next to Today in the nav"): the sidebar's Today row shows how many things are in Today's
// Waiting on you, in Needs you's red, from needs_you.changed as core sends it; none once it's answered, or while your
// Today leaves Waiting on you out. The sidebar in a window of its own, with a core that answers nothing.
// `KEYS_SMOKE_ONLY=todaybadge` runs just these; with KEYS_SMOKE_SHOTS set, the sidebar with one waiting is kept as
// mac-today-badge-light.png and -dark.png.

@MainActor func todayBadgeChecks(model base: AppModel) async {
    let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
    model.me = base.me
    model.members = base.members
    model.channels = base.channels
    model.config = AppConfig(version: 1)            // the default sidebar (Today, Needs you, Extensions, Pinned, Board) and Today
    let nav = Navigator()
    nav.sidebar = .channel(3)                       // Today's row not picked: nothing of the accent in it
    let window = SmokeWindow(contentRect: NSRect(x: -9000, y: 300, width: 640, height: 520),
                             styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("today-badge-smoke")
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: NavigationSplitView {
        Sidebar().navigationSplitViewColumnWidth(260)
    } detail: { Color.clear }.environment(model).environment(nav).lookScheme())
    window.orderFrontRegardless()
    await settle(2.0)

    /// needs_you.changed with these waiting, as core sends it
    func changed(_ waiting: [[String: Any]], _ cursor: String) -> [BoardV1.Event] {
        let json: [String: Any] = ["type": "needs_you.changed", "needs_you": waiting, "cursor": cursor, "at": "2026-10-21T09:00:00Z",
                                   "workspace": "ws_1"]
        guard let data = try? JSONSerialization.data(withJSONObject: json),
              let event = try? JSONDecoder().decode(BoardV1.Event.self, from: data) else {
            check("Today's badge: needs_you.changed decodes", false, "\(waiting.count) waiting")
            return []
        }
        return [event]
    }
    let question: [String: Any] = [
        "kind": "question",
        "post": ["id": "post_812", "thread": "thr_101", "channel": "ch_3", "text": "@james which one?", "created_at": "2026-10-21T09:00:00Z",
                 "author": ["id": "mem_5", "handle": "configurate", "name": "Configurate", "kind": "agent"]],
        "thread": ["id": "thr_101", "channel": "ch_3", "created_at": "2026-10-21T08:00:00Z", "replies": 1, "title": "Thread 1"]]

    /// The red pixels at the right end of a row of the sidebar (Today's is the first, Needs you's the second), where a
    /// badge sits: Needs you's red is the only red there
    func red(_ row: Int = 0) -> Int {
        func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
        guard let root = window.contentView?.superview, let image = capture(window),
              let table = all(root).compactMap({ $0 as? NSTableView }).first, table.numberOfRows > row else { return -1 }
        let rep = NSBitmapImageRep(cgImage: image)
        let rect = table.convert(table.rect(ofRow: row), to: nil), scale = Double(image.width) / root.bounds.width
        var n = 0
        for y in stride(from: rect.minY + 2, to: rect.maxY - 2, by: 0.5) {
            for x in stride(from: rect.maxX - 70, to: rect.maxX, by: 0.5) {
                guard let c = rep.colorAt(x: Int(x * scale), y: Int((root.bounds.height - y) * scale))?.usingColorSpace(.sRGB) else { continue }
                if c.redComponent > 0.6 && c.redComponent - c.greenComponent > 0.3 && c.redComponent - c.blueComponent > 0.3 { n += 1 }
            }
        }
        return n
    }

    let before = red(), countBefore = model.todayWaiting
    model.apply(changed([question], "ev_2"))
    await settle(0.8)
    let one = red(), needsRow = red(1), countOne = model.todayWaiting
    check("Today's badge: one thing waiting on you (needs_you.changed) puts Needs you's red beside Today in the sidebar, as beside Needs you",
          before == 0 && countBefore == 0 && one > 40 && needsRow > 40 && countOne == 1 && model.needsYou == 1,
          "red pixels \(before) → \(one) (Needs you's row \(needsRow)), count \(countBefore) → \(countOne), Needs you \(model.needsYou)")
    await shots("today-badge", window)

    model.config = AppConfig(version: 2, values: [AppConfig.todayKey: .array([.string("rings"), .string("todos")])])
    await settle(0.6)
    let leftOut = red(), leftOutNeeds = red(1), countLeftOut = model.todayWaiting
    model.config = AppConfig(version: 3)
    await settle(0.6)
    let back = red()
    check("…none while your Today leaves Waiting on you out (app.today.sections), Needs you's staying; back when it has it again",
          leftOut == 0 && leftOutNeeds > 40 && countLeftOut == 0 && back > 40,
          "red pixels \(leftOut) (Needs you's row \(leftOutNeeds)), then \(back); count \(countLeftOut)")

    model.apply(changed([], "ev_3"))                // answered: core's list without it
    await settle(0.8)
    let answered = red(), answeredNeeds = red(1)
    check("…and it goes when it's answered (needs_you.changed without it), with Needs you's", answered == 0 && answeredNeeds == 0
          && model.todayWaiting == 0, "red pixels \(answered) (Needs you's row \(answeredNeeds)), count \(model.todayWaiting)")
    window.orderOut(nil)
}
