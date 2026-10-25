import AppKit
import SwiftUI

// A call pane's keys (VOICE-10, keys.toml's call.*): a call staged as if a node had said it (James, @loupe speaking,
// @cairn with a hand up, captions final, partial and cut, a table @loupe showed), in a window of its own off screen as
// a panel would hold it, taking real keyDowns. No node, no path and no sound card: the controls are kept for a path
// that never comes, and what the call would hear is read from the feed. M mutes and unmutes, H raises the hand and
// lowers it, and nothing's taken while the panel doesn't have the focus; ⇧⌘H leaves: the pane closes and its panel
// with it. Once the call has ended, M and H do nothing. With KEYS_SMOKE_SHOTS set: the call wide (blocks beside the
// captions) and narrow, by day and by night. `KEYS_SMOKE_ONLY=call` runs just these.

@MainActor func callChecks(model: AppModel) async {
    let me = model.me?.handle ?? "james"
    let keptMembers = model.members
    defer { model.members = keptMembers }
    func agent(_ id: Int, _ handle: String, _ name: String) -> Member {
        Member(id: id, handle: handle, name: name, kind: "agent", description: nil, lastSeen: nil, wake: true)
    }
    model.members = keptMembers.filter { !["loupe", "cairn"].contains($0.handle) } + [agent(16, "loupe", "Loupe"), agent(17, "cairn", "Cairn")]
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
    var left = 0
    func call(_ id: String) -> (PaneSession, CallFeed)? {
        var opened = PaneOpened(id: id, extension: "voice", open: "call", machine: "mac-m4", state: "open", title: "Call in #board-eng")
        opened.call = VideoKey(raw: Data(0..<32), machine: "mac-m4")
        let pane = PaneSession(opened, link: nil)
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
            .environment(\.paneLeave, { left += 1 })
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

    await show(pane, feed, focused: false)
    await keys("m", "h")
    check("call: another panel with the focus, M and H aren't the call's", !feed.muted && !feed.hand,
          "muted \(feed.muted), hand \(feed.hand)")

    await show(pane, feed)
    await keys("shift+cmd+h")
    var closed = false
    if case .closed = pane.phase { closed = true }
    check("call: ⇧⌘H leaves: the pane closes and its panel goes", closed && left == 1, "closed \(closed), panels closed \(left)")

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
