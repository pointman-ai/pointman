import AppKit
import SwiftUI

// A call pane's keys (VOICE-10, VOICE-16, keys.toml's call.*): a call staged as if a node had said it (James, @loupe
// speaking, @cairn with a hand up, captions final, partial and cut, a table @loupe showed), in a window of its own off
// screen as a panel would hold it, taking real keyDowns. No node, no path and no sound card: the controls are kept for
// a path that never comes, and what the call would hear is read from the feed. Core is a stand-in CallsAPI the store
// is lent for the run. M mutes and unmutes, H raises the hand and lowers it, each on core too, and nothing's taken
// while the panel doesn't have the focus; ⌥⇧⌘H ends it for everyone. Once the call has ended, M and H do nothing.
// An agent asked in that's finishing a run (VOICE-40) shows busy after the faces; → and ← select a face, F on one that
// isn't busy says so, F on the busy one asks, Esc leaves it be, and F then Return sends InviteCall with force; once its
// run has ended and it's in, it's a face like the others.
// With KEYS_SMOKE_SHOTS set: the call wide (blocks beside the captions), busy, and narrow, by day and by night.
// `KEYS_SMOKE_ONLY=call` runs just these (`calls` with callstart's).

@MainActor func callChecks(model: AppModel) async {
    let me = model.me?.handle ?? "james"
    let keptMembers = model.members
    defer { model.members = keptMembers }
    func agent(_ id: Int, _ handle: String, _ name: String) -> Member {
        Member(id: id, handle: handle, name: name, kind: "agent", description: nil, lastSeen: nil, wake: true)
    }
    model.members = keptMembers.filter { !["loupe", "cairn", "scout"].contains($0.handle) }
        + [agent(16, "loupe", "Loupe"), agent(17, "cairn", "Cairn"), agent(18, "scout", "Scout")]
    let events: [[String: Any]] = [
        ["kind": "joined", "handle": me, "role": "person"],
        ["kind": "joined", "handle": "loupe", "role": "agent"],
        ["kind": "joined", "handle": "cairn", "role": "agent"],
        ["kind": "caption", "id": "j1", "handle": me, "text": "Loupe, which voice is quicker?", "final": true],
        ["kind": "caption", "id": "l1", "handle": "loupe", "text": "Kokoro, by a long way. I've put both on screen, with Orpheus", "final": false],
        ["kind": "caption", "id": "l1", "handle": "loupe", "text": "Kokoro, by a long way. I've put both on screen,", "final": true],
        ["kind": "caption", "id": "j2", "handle": me, "text": "And does it sound", "final": false],
        ["kind": "block", "handle": "loupe", "block": ["id": "ttfa", "type": "table", "columns": ["Voice", "First audio"],
                                                      "rows": [["id": "k", "cells": ["Kokoro", "0.1 s"]], ["id": "o", "cells": ["Orpheus", "0.2 s"]]]]],
        ["kind": "floor", "hands": ["cairn"]],
        ["kind": "speaking", "handle": "loupe", "on": true],
    ]
    // core, a stand-in, for the run: the store goes back as it was after (callstart's checks do the same)
    let core = SmokeCalls()
    let (keptAPI, keptMe, keptOpener) = (model.calls.api, model.calls.me, model.calls.opener)
    defer {
        model.calls.reset(api: keptAPI, me: keptMe)
        model.calls.opener = keptOpener
    }
    model.calls.opener = nil                                             // no panel in the main window
    model.calls.reset(api: core, me: model.me.map { "mem_\($0.id)" } ?? "mem_1")
    _ = try? await model.calls.join("call_7")
    func call(_ id: String) -> (PaneSession, CallFeed)? {
        var opened = PaneOpened(id: id, extension: "", machine: "mac-m4", state: "open", title: "Call in #board-eng")
        opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
        let pane = PaneSession(opened, request: .call("call_7", machine: "mac-m4"), link: nil)
        guard let feed = pane.call else { return nil }
        feed.stage(events, since: Date().addingTimeInterval(-372))
        return (pane, feed)
    }
    let wide = NSRect(x: -9000, y: 100, width: 920, height: 600), narrow = NSRect(x: -9000, y: 100, width: 420, height: 720)
    let window = SmokeWindow(contentRect: wide, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("call-smoke")          // not the main window: PanelKeys leaves it be
    window.isReleasedWhenClosed = false
    defer { window.orderOut(nil) }
    func show(_ pane: PaneSession, _ feed: CallFeed, focused: Bool = true, in rect: NSRect = wide) async {
        window.contentView = NSHostingView(rootView: PaneView(pane: pane)
            .environment(\.paneLeave, {})
            .environment(\.panelFocused, focused)
            .environment(model)
            .background(Color(nsColor: .windowBackgroundColor))
            .lookScheme())
        window.setFrame(rect, display: true)
        window.orderFrontRegardless()
        window.makeKey()
        await settle(1.2)
    }
    func keys(_ specs: String...) async {
        for s in specs { await press(s, window: window, gap: 0.15) }
        await settle(0.3)
    }
    func shots(_ name: String) async {
        guard let dir = ProcessInfo.processInfo.environment["KEYS_SMOKE_SHOTS"] else { return }
        let kept = UserDefaults.standard.string(forKey: Look.key)
        defer {
            UserDefaults.standard.set(kept, forKey: Look.key)
            ActiveLook.shared.reload()
            window.appearance = nil
        }
        for (look, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            UserDefaults.standard.set(look == "light" ? "day" : "night", forKey: Look.key)     // Pointman's Day and Night
            ActiveLook.shared.reload()
            window.appearance = NSAppearance(named: appearance)
            await settle(0.8)
            guard let image = capture(window) else { continue }
            let url = URL(fileURLWithPath: dir).appending(path: "mac-call-\(name)-\(look).png")
            try? NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(to: url)
            print("shot:", url.path)
        }
    }

    guard let (pane, feed) = call("pane_40") else {
        check("call: a call pane's session has its feed", false)
        return
    }
    await show(pane, feed)
    check("call: staged, it shows who's in, who's talking, a hand up and the captions",
          feed.room.members.map(\.handle) == [me, "loupe", "cairn"] && feed.room.speaking == ["loupe"]
            && feed.room.members.last?.hand == true && feed.room.captions.map(\.id) == ["j1", "l1", "j2"] && feed.room.captions[1].cut,
          "members \(feed.room.members.map(\.handle)), speaking \(feed.room.speaking), captions \(feed.room.captions.map(\.id))")
    await shots("wide")

    await keys("m")
    let muted = feed.muted
    await keys("m")
    let unmuted = !feed.muted
    await keys("h")
    let raised = feed.hand
    await keys("h")
    check("call: M mutes and unmutes, H raises the hand and lowers it, while its panel has the keys",
          muted && unmuted && raised && !feed.hand, "M → muted \(muted), M → unmuted \(unmuted), H → hand \(raised), H → hand \(feed.hand)")
    await settle(0.3)
    let told = await core.log.filter { $0.hasPrefix("update") }
    check("call: and core hears each (UpdateCallMember)",
          told == ["update muted true", "update muted false", "update hand true", "update hand false"], "\(told)")

    await show(pane, feed, focused: false)
    await keys("m", "h")
    check("call: another panel with the focus, M and H aren't the call's", !feed.muted && !feed.hand,
          "muted \(feed.muted), hand \(feed.hand)")

    await busyChecks(model: model, core: core, pane: pane, feed: feed, window: window, show: { await show(pane, feed) },
                     keys: { for s in $0 { await keys(s) } }, shots: shots)

    await show(pane, feed)
    await keys("opt+shift+cmd+h")
    await settle(0.3)
    let ended = await core.log.last
    check("call: ⌥⇧⌘H ends it for everyone (EndCall), and it's not this device's any more",
          ended == "end call_7" && model.calls.mine == nil, "core heard \(ended ?? "nothing"), mine \(model.calls.mine?.id ?? "none")")
    pane.close()

    guard let (narrowPane, narrowFeed) = call("pane_41") else { return }
    narrowFeed.setMuted(true)
    narrowFeed.setHand(true)
    await show(narrowPane, narrowFeed, in: narrow)
    await shots("narrow")
    narrowFeed.stage([["kind": "ended", "reason": "ended", "by": "cairn"]])
    await show(narrowPane, narrowFeed, in: narrow)
    await keys("m", "h")
    check("call: once it has ended, M and H do nothing", narrowFeed.muted && narrowFeed.hand && narrowFeed.ended,
          "muted \(narrowFeed.muted), hand \(narrowFeed.hand), ended \(narrowFeed.ended)")
    await shots("ended")
    narrowPane.close()
}

/// A busy agent in the call (VOICE-40): @scout asked in while finishing a run in #board-eng's thread 101, as core's
/// call.updated says it; then Force Invite by keys, asked first; then its run ends and it's in.
@MainActor func busyChecks(model: AppModel, core: SmokeCalls, pane: PaneSession, feed: CallFeed, window: SmokeWindow,
                           show: () async -> Void, keys: ([String]) async -> Void, shots: (String) async -> Void) async {
    let me = model.me?.handle ?? "james"
    model.calls.apply("call.updated", await core.busy("mem_18", thread: 101))
    await show()
    let look = model.callPlace?.mine
    check("call: an agent asked in that's finishing a run shows busy, its run's thread and channel named, and the bar says so",
          look?.busy.map(\.handle) == ["scout"] && look?.busy.first.map(CallWords.busy) == "Busy: finishing a run in #board-eng"
            && look.flatMap { CallWords.busy($0, model: model) } == "Scout finishing a run",
          "busy \(look?.busy.map(\.handle) ?? []), words \(look.map { $0.busy.map(CallWords.busy) } ?? []), bar \(look.flatMap { CallWords.busy($0, model: model) } ?? "-")")
    await shots("busy")

    model.notice = nil
    await keys(["right", "f"])                                          // you, the first face: not busy
    let notBusy = model.notice == "@\(me) isn't busy" && window.attachedSheet == nil
    await keys(["left", "f"])                                           // round to the last face: @scout, busy
    for _ in 0..<12 where window.attachedSheet == nil { await settle(0.25) }
    let asked = window.attachedSheet != nil
    await keys(["escape"])
    for _ in 0..<12 where window.attachedSheet != nil { await settle(0.25) }
    let leftBe = window.attachedSheet == nil
    let before = await core.log.filter { $0.hasPrefix("invite") }
    check("call: → selects a face and F on one in the call says it isn't busy; ← to @scout and F asks first; Esc leaves its run be",
          notBusy && asked && leftBe && before.isEmpty,
          "notice \(model.notice ?? "-"), asked \(asked), sheet after Esc \(window.attachedSheet != nil), core \(before)")

    await show()                                                      // the keys back on the call after its alert; one busy face
    await keys(["f"])
    for _ in 0..<12 where window.attachedSheet == nil { await settle(0.25) }
    await keys(["enter"])
    for _ in 0..<12 where model.calls.forced.isEmpty { await settle(0.25) }
    let forced = await core.log.filter { $0.hasPrefix("invite") }
    let stopping = model.callPlace?.mine?.busy.first
    check("call: F again and Return sends InviteCall with force for @scout, and its face says its run's stopping",
          forced == ["invite call_7 mem_18 force"] && model.calls.forced == ["mem_18"] && stopping?.stopping == true
            && stopping.map(CallWords.busy) == "Stopping its run to join",
          "core \(forced), forced \(model.calls.forced), words \(stopping.map(CallWords.busy) ?? "-")")
    await shots("busy-stopping")

    // its run ended: core's tick takes the wait away and invites it, and it joins as usual
    model.calls.apply("call.updated", await core.joined("mem_18"))
    feed.stage([["kind": "joined", "handle": "scout", "role": "agent"]])
    await settle(0.5)
    check("call: once its run has ended it's in the call, a face like the others, and nobody's busy",
          feed.room.members.map(\.handle).contains("scout") && model.callPlace?.mine?.busy.isEmpty == true && model.calls.forced.isEmpty,
          "members \(feed.room.members.map(\.handle)), busy \(model.callPlace?.mine?.busy.map(\.handle) ?? []), forced \(model.calls.forced)")
}

/// Core's CallService for the call checks: one live call, `call_7` in thread 7, as each call leaves it.
actor SmokeCalls: CallsAPI {
    private(set) var log: [String] = []
    private var call = CallState(id: "call_7", thread: 7, machine: "mac-m4", post: 812)

    /// an agent asked in that's finishing a run in `thread` (#board-eng), as core's call.updated has it (VOICE-40)
    func busy(_ agent: String, thread: Int) -> CallState {
        call.agents.append(agent)
        call.waiting = [.init(agent: agent, run: "run_77", thread: thread, channel: 3, channelName: "board-eng", since: Date())]
        return call
    }

    /// its run ended: the wait gone, and it's in
    func joined(_ agent: String) -> CallState {
        call.waiting.removeAll { $0.agent == agent }
        call.members.append(.init(member: agent, agent: true))
        return call
    }

    func start(thread: Int, agents: [String], machine: String?) async throws -> CallState { log.append("start"); return call }
    func join(_ id: String) async throws -> CallState { log.append("join \(id)"); return call }
    func leave(_ id: String) async throws -> CallState { log.append("leave \(id)"); return call }
    func update(_ id: String, member: String, muted: Bool?, hand: Bool?) async throws -> CallState {
        log.append("update" + (muted.map { " muted \($0)" } ?? "") + (hand.map { " hand \($0)" } ?? ""))
        return call
    }
    func invite(_ id: String, agents: [String], force: Bool) async throws -> CallState {
        log.append("invite \(id) \(agents.joined(separator: ","))\(force ? " force" : "")")
        return call
    }
    func show(_ id: String, blocks: [Components.Schemas.Block], text: String?) async throws -> Int { log.append("show"); return 1 }
    func end(_ id: String) async throws -> CallState {
        log.append("end \(id)")
        call.state = .ended
        call.endReason = .ended
        return call
    }
    func get(_ id: String) async throws -> CallState { call }
    func list(thread: Int?, live: Bool?) async throws -> [CallState] { [call] }
}
