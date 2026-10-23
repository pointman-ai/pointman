import AppKit
import SwiftUI

// A pane's instructions on the Mac (FLOW-4; docs/dev/panes.md, "Pane state, both ways"): a workflow's panel step opens a
// thread for you with `instructions` and `opened_by: "board"`, and the card shows over that panel. Keyboard-only: with the
// panel's keys, Esc puts it away (it stays in the layout) and ⌘↩ is Done (it leaves the layout's next save); Esc in the
// reply box stays the reply box's, ⌘↩ there is Done; another panel's keys leave it be. Its hints are on the status line.
// `KEYS_SMOKE_ONLY=instructions` runs just these; with KEYS_SMOKE_SHOTS set, the card, a 4,000-character one and the card
// put away go there as mac-instructions, mac-instructions-long and mac-instructions-hidden, by day and by night.

@MainActor func instructionsChecks(model: AppModel, nav: Navigator, window: SmokeWindow) async {
    let now = Date().timeIntervalSince1970
    let james = member(9, "james", "James Briggs", kind: "human"), loupe = member(6, "loupe", "Loupe")
    let thread = decode(ForumThread.self, ["id": 120, "channel_id": 3, "title": "Releases", "author": james,
                                           "created_at": now - 86_400, "kind": "thread", "last_post_at": now, "reply_count": 1,
                                           "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
    let post = decode(Message.self, ["id": 1200, "channel_id": 3, "thread_id": 120, "author": loupe,
                                     "body": "Build 412 is waiting for the App Store review.", "kind": "message", "meta": [:],
                                     "created_at": now - 3_600, "deleted": false, "reply_count": 0, "attachments": [],
                                     "attachment_count": 0, "reactions": [], "mentions": []])
    model.threadCache[120] = ThreadDetail(thread: thread, posts: [post])
    let text = "Check what's waiting to ship. Ship what's green; ask me in the thread about anything red."
    @MainActor func spec(_ words: String) -> PaneLayout.Spec {
        PaneLayout.Spec(["kind": .string("thread"), "thread": .string("thr_120"), "opened_by": .string("board"),
                         "instructions": .string(words)])
    }
    @MainActor func until(_ seconds: Double, _ done: () -> Bool) async {
        for _ in 0..<Int(seconds * 4) where !done() { await settle(0.25) }
    }

    // two panels: a thread, and the thread the workflow opened with its instructions, which has the keys
    if nav.panels.zoomed != nil { nav.panels.toggleZoom() }
    if let main = nav.panels.tree.leaves.first(where: { $0.content?.isMainThread == true }) { nav.panels.focus(main.id) }
    for p in nav.panels.tree.leaves where p.id != nav.panels.focused { nav.panels.close(p.id) }
    nav.show(thread: 100)
    let left = nav.panels.focused
    nav.panels.split(left, .h, before: false, content: PanelLayoutBridge.content(spec(text)))
    guard let right = nav.panels.tree.leaves.first(where: { $0.id != left })?.id else { check("instructions: a second panel", false); return }
    nav.panels.focus(right)
    window.makeFirstResponder(nil)
    await settle(1.5)
    let hidden = PaneInstructionsHidden.shared
    @MainActor func shown() -> PaneInstructions? { hidden.shown(nav.panels.tree.panel(right)) }
    @MainActor func state() -> String {
        let c = nav.panels.tree.panel(right)?.content
        return "focused right \(nav.panels.focused == right), shown \(shown() != nil), in the layout \(c?.instructions != nil), "
            + "thread \(c?.thread ?? 0), opened by \(c?.pane?.raw["opened_by"]?.string ?? "-"), typing \(Navigator.typing)"
    }
    check("a workflow's thread panel shows its instructions, from @board",
          shown()?.text == text && shown()?.by == "board" && nav.panels.tree.panel(right)?.content?.thread == 120, state())
    await shots("instructions", window)

    // another panel's keys: Esc isn't the card's
    nav.panels.focus(left)
    await settle(0.3)
    await press("escape", window: window)
    let othersLeft = shown() != nil
    nav.panels.focus(right)
    window.makeFirstResponder(nil)
    await settle(0.3)

    // Esc with its panel's keys: put away, still in the layout
    await press("escape", window: window)
    await until(2) { shown() == nil }
    let putAway = shown() == nil && nav.panels.tree.panel(right)?.content?.instructions?.text == text
        && PanelLayoutBridge.spec(nav.panels.tree.panel(right)?.content).raw["instructions"] == .string(text)
    check("Esc puts the focused panel's instructions away, kept in the layout; another panel's Esc leaves them",
          othersLeft && putAway, "another panel's Esc left them \(othersLeft), \(state())")
    await shots("instructions-hidden", window)
    hidden.show(right)
    await settle(0.4)

    // typing in its reply box: Esc is the box's, ⌘↩ is Done
    nav.enterPanel(typing: true)
    await until(3) { Navigator.typing }
    await press("escape", window: window)
    await settle(0.3)
    let boxKeptEsc = shown() != nil
    if !Navigator.typing { nav.enterPanel(typing: true); await until(3) { Navigator.typing } }
    await press("cmd+enter", window: window)
    await until(2) { nav.panels.tree.panel(right)?.content?.instructions == nil }
    let after = nav.panels.tree.panel(right)?.content
    let saved = PanelLayoutBridge.spec(after)
    check("⌘↩ is Done from its reply box (Esc there stays the box's): they leave the next layout save, the thread and @board stay",
          boxKeptEsc && after?.instructions == nil && saved.raw["instructions"] == nil
            && saved.raw["opened_by"] == .string("board") && saved.raw["thread"] == .string("thr_120"),
          "the box kept Esc \(boxKeptEsc), saved \(saved.raw.keys.sorted()), \(state())")

    // new instructions on the same pane show again, Done or not before; ⌘↩ with the panel's keys
    nav.panels.set(right, content: PanelLayoutBridge.content(spec("Ship 1.43 too.")))
    window.makeFirstResponder(nil)
    await settle(0.6)
    let again = shown()?.text == "Ship 1.43 too."
    await press("cmd+enter", window: window)
    await until(2) { nav.panels.tree.panel(right)?.content?.instructions == nil }
    check("new instructions show again, and ⌘↩ with the panel's keys is Done",
          again && nav.panels.tree.panel(right)?.content?.instructions == nil, "again \(again), \(state())")

    // a 4,000-character text: the card keeps to its cap, scrolling, and the pane shows below it
    let long = (0..<60).map { "Step \($0 + 1): check the build, its notes and its screenshots before it ships." }
        .joined(separator: "\n")
    nav.panels.set(right, content: PanelLayoutBridge.content(spec(String(long.prefix(PaneInstructions.most)))))
    window.makeFirstResponder(nil)
    await settle(1)
    check("a 4,000-character text shows, cut to core's most", shown()?.text.count == PaneInstructions.most, state())
    await shots("instructions-long", window)

    nav.panels.close(right)
    nav.panels.focus(left)
    nav.show(thread: 100)
    await settle(0.6)
}
