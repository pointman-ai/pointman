import AppKit
import SwiftUI

// Into a call with no command, by keys (VOICE-16; huddle's brief, #pm-voice 21420 [21490]; loupe [21512]): on the smoke's
// thread 101, ⇧⌘H (thread.start_call) opens the Call button's picker under the title bar, the thread's agents ticked; j
// moves, space ticks, ↩ starts (StartCall with those agents, then JoinCall once it's live, and the call opens here); in
// it, the Thread menu says Leave the Call, ⌥⌘3 (go.call) opens it and ⇧⌘H leaves; Esc closes the picker unstarted, ⌥↩
// starts it with just you; a live call there says Join the Call and ⇧⌘H joins it. Through the app's CallStore, against
// a stand-in for core's calls (CallStartCore). `KEYS_SMOKE_ONLY=calls` runs these with callview's; with KEYS_SMOKE_SHOTS
// set, callstart-picker, callstart-in-call and callstart-join, by day and by night.

/// Core's calls for these checks: each call it has, and each act, as "start 101 [mem_16]", "join call_1".
final class CallStartCore: CallsAPI, @unchecked Sendable {
    let acts = Locked<[String]>([])
    let calls = Locked<[String: CallState]>([:])

    private func act(_ what: String) { acts.withLock { $0.append(what) } }

    func put(_ call: CallState) { calls.withLock { $0[call.id] = call } }

    func start(thread: Int, agents: [String], machine: String?) async throws -> CallState {
        act("start \(thread) \(agents)")
        let id = "call_\(calls.withLock { $0.count } + 1)"
        let call = CallState(id: id, thread: thread, machine: "mac-m4", state: .live, startedBy: "mem_9", startedAt: Date(),
                             members: agents.map { .init(member: $0, agent: true) }, joined: agents, agents: agents, post: nil)
        put(call)
        return call
    }

    func join(_ call: String) async throws -> CallState {
        act("join \(call)")
        guard var c = calls.withLock({ $0[call] }) else { throw CallProblem("no such call") }
        if c.member("mem_9") == nil { c.members.insert(.init(member: "mem_9"), at: 0) }
        put(c)
        return c
    }

    func leave(_ call: String) async throws -> CallState {
        act("leave \(call)")
        guard var c = calls.withLock({ $0[call] }) else { throw CallProblem("no such call") }
        c.members.removeAll { $0.member == "mem_9" }
        put(c)
        return c
    }

    func update(_ call: String, member: String, muted: Bool?, hand: Bool?) async throws -> CallState {
        act("update \(call)")
        guard let c = calls.withLock({ $0[call] }) else { throw CallProblem("no such call") }
        return c
    }

    func invite(_ call: String, agents: [String], force: Bool) async throws -> CallState { try await get(call) }
    func show(_ call: String, blocks: [Components.Schemas.Block], text: String?) async throws -> Int { 0 }
    func end(_ call: String) async throws -> CallState { try await get(call) }

    func get(_ call: String) async throws -> CallState {
        guard let c = calls.withLock({ $0[call] }) else { throw CallProblem("no such call") }
        return c
    }

    func list(thread: Int?, live: Bool?) async throws -> [CallState] {
        calls.withLock { Array($0.values) }.filter { (thread == nil || $0.thread == thread) && (live != true || $0.live) }
    }
}

@MainActor func callStartChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    let core = CallStartCore()
    let store = model.calls
    let (api, opener, members) = (store.api, store.opener, model.members)
    var opened: [String] = []
    store.reset(api: core, me: "mem_9")
    store.opener = { opened.append($0.id) }
    // more agents than the smoke's own, so the picker has a list to move in
    let more = [member(16, "loupe", "Loupe"), member(17, "cairn", "Cairn")].map { decode(Member.self, $0) }
    model.members = members + more.filter { m in !members.contains { $0.id == m.id } }
    defer {
        store.reset(api: api, me: model.me.map { "mem_\($0.id)" })
        store.opener = opener
        model.members = members
    }
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.sidebar = .channel(3)
    nav.show(thread: 101)
    nav.closeRoutes()
    model.notice = nil
    window.makeFirstResponder(nil)
    await settle(1.2)

    let act = MacActions(model: model, nav: nav)
    func title() -> String { CallToggle.title(thread: nav.thread, calls: model.callPlace) }
    func popover() -> NSWindow? { NSApp.windows.first { $0.isVisible && String(describing: type(of: $0)).contains("Popover") } }
    func picker() -> Bool { popover() != nil }
    /// the picker's own window, which a shot of the main one leaves out: by day and by night, as shots() does
    func pickerShots() async {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
        let keptAppearance = NSApp.appearance
        for (scheme, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            NSApp.appearance = NSAppearance(named: appearance)
            await settle(0.8)
            if let w = popover(), let image = capture(w), let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
                try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("mac-callstart-picker-popover-\(scheme).png"))
            }
        }
        NSApp.appearance = keptAppearance
        await settle(0.4)
    }
    func acts() -> [String] { core.acts.withLock { $0 } }
    func said() -> String { "acts \(acts()), opened \(opened), mine \(store.mine?.id ?? "-"), title \(title()), notice \(model.notice ?? "-")" }
    func until(_ done: () -> Bool) async { for _ in 0..<60 where !done() { await settle(0.05) } }

    // 1. ⇧⌘H: the picker, the thread's agents ticked; j, space, ↩: StartCall with them, joined once live, opened here
    let rows = CallStartList.rows(posts: model.threadCache[101]?.posts ?? [], members: model.members)
    var expect = CallStartList.firstPicks(rows)
    if rows.count > 1, let next = CallStartList.toggle(rows[1].id, in: expect) { expect = next }
    let startTitle = title()
    await press("shift+cmd+h", window: window, gap: 0.8)
    let shown = picker()
    let couldStart = act.can("thread.start_call"), couldOpen = act.can("go.call")
    await shots("callstart-picker", window)
    await pickerShots()
    await press("j", "space", window: window, gap: 0.2)
    await press("enter", window: window, gap: 0.3)
    await until { store.mine != nil && !opened.isEmpty && !picker() }
    check("calls: ⇧⌘H opens the picker; j, space and ↩ start the call with the agents ticked, join it and open it here",
          startTitle == "Start a Call…" && couldStart && !couldOpen && shown
          && acts() == ["start 101 \(expect.map { "mem_\($0)" })", "join call_1"] && opened == ["call_1"] && store.mine?.id == "call_1"
          && !picker(), "rows \(rows.map(\.member.handle)), title first \(startTitle), can \(couldStart) \(couldOpen), shown \(shown), "
          + "picker after \(picker()), \(said())")

    // 2. in it: the menu says Leave, the button the call's time, the bar shows; ⌥⌘3 opens it, ⇧⌘H leaves
    await settle(0.6)
    await shots("callstart-in-call", window)
    let inTitle = title()
    let button = CallButtonState(thread: 101, calls: model.callPlace)
    var timed = false
    if case .open(let c) = button { timed = c.id == "call_1" }
    let bar = CallBar.showing(model)
    await press("opt+cmd+3", window: window, gap: 0.4)
    let reopened = opened == ["call_1", "call_1"]
    let canOpen = act.can("go.call")
    await press("shift+cmd+h", window: window, gap: 0.4)
    await until { store.mine == nil && acts().last == "leave call_1" }
    check("calls: in the call the menu says Leave the Call and the button its time; ⌥⌘3 opens the call, ⇧⌘H leaves it",
          inTitle == "Leave the Call" && canOpen && timed && bar && reopened && acts().last == "leave call_1" && store.mine == nil,
          "title \(inTitle), can open \(canOpen), timed \(timed), bar \(bar), reopened \(reopened), \(said())")

    // 3. Esc closes the picker with nothing started; ⌥↩ starts the call with just you
    core.calls.withLock { $0["call_1"]?.state = .ended }
    store.take(core.calls.withLock { $0["call_1"]! })
    await settle(0.3)
    await press("shift+cmd+h", window: window, gap: 0.8)
    let again = picker()
    await press("escape", window: window, gap: 0.5)
    let closed = !picker() && acts().count == 3
    await press("shift+cmd+h", window: window, gap: 0.8)
    await press("opt+enter", window: window, gap: 0.3)
    await until { store.mine != nil }
    check("calls: Esc closes the picker, nothing started; ⌥↩ starts the call with just you",
          again && closed && acts().dropFirst(3).first == "start 101 []" && store.mine?.id == "call_2", said())
    await store.leave()
    core.calls.withLock { $0["call_2"]?.state = .ended }
    store.take(core.calls.withLock { $0["call_2"]! })

    // 4. someone else's call live here: the button and the menu say Join; ⇧⌘H joins it and opens it here
    let theirs = CallState(id: "call_7", thread: 101, machine: "mac-m4", state: .live, startedBy: "mem_16", startedAt: Date().addingTimeInterval(-372),
                           members: [.init(member: "mem_16", agent: true), .init(member: "mem_17", agent: true)], joined: ["mem_16", "mem_17"],
                           agents: ["mem_16", "mem_17"], post: nil)
    core.put(theirs)
    store.take(theirs)
    opened = []
    await settle(0.6)
    await shots("callstart-join", window)
    let joinTitle = title()
    let joinButton = CallButtonState(thread: 101, calls: model.callPlace)
    let before = acts().count
    await press("shift+cmd+h", window: window, gap: 0.4)
    await until { store.mine?.id == "call_7" }
    check("calls: a live call here says Join the Call; ⇧⌘H joins it and opens it here",
          joinTitle == "Join the Call" && joinButton == .join("call_7") && acts().dropFirst(before) == ["join call_7"]
          && opened == ["call_7"] && !picker(), said())
    await store.leave()
    store.take(CallState(id: "call_7", thread: 101, machine: "mac-m4", state: .ended, endReason: .empty))
    nav.show(thread: 100)
    await settle(0.6)
}
