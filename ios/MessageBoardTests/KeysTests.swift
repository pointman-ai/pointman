import Network
import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Your keys (channel 5827 [6735], [6746], [6771]): keys/keys.toml as the apps have it, its keys by default
/// (the ones the apps had before, but for Neovim's and Ghostty's that [6771] brought), keys and sequences
/// read and shown, a sequence waiting a second for its next press, yours over the defaults, menus following
/// a change, and a change saved to a core here (core's message when it says no, as it is). Compiled into
/// the Mac's tests too.
@MainActor
final class KeysTests: XCTestCase {
    override func setUp() async throws {
        Keys.shared.adopt(nil)
        Keys.shared.dropPending()
    }

    override func tearDown() async throws {
        Keys.shared.adopt(nil)
        Keys.shared.dropPending()
    }

    // MARK: keys.toml

    func testEveryActionLoads() {
        let keys = Keys.shared
        XCTAssertEqual(keys.problems, [])
        XCTAssertEqual(keys.actions.count, 254)
        XCTAssertEqual(Set(keys.actions.map(\.id)).count, keys.actions.count)
        for a in keys.actions {
            XCTAssertFalse(a.name.isEmpty, a.id)
            XCTAssertFalse(a.doc.isEmpty, a.id)
            XCTAssertFalse(a.on.isEmpty, a.id)
            XCTAssertTrue(a.on.isSubset(of: ["mac", "ipad"]), a.id)
            XCTAssertTrue(a.defaults.allSatisfy(a.takes), a.id)
        }
        XCTAssertEqual(keys.groups(on: "mac").map(\.name),
                       ["New", "Thread", "View", "Today", "Project", "Task", "Terminal", "A Screen Pane", "Go", "Focus", "In the Sidebar",
                        "In the Channel List", "In Needs You", "On a Selected Post", "In Pinned", "A File Open Full Size", "In the Extensions Manager", "In a Trace",
                        "In Workflows", "In a Workflow's Graph", "A Pane's Instructions", "An Agent's Profile", "In the Voice Picker", "In a Call", "In a Credential Form",
                        "Panels", "App"])
        XCTAssertEqual(keys.groups(on: "ipad").map(\.name), ["Panels"])
    }

    /// The keys each action has by default: the ones the apps had hard-coded before keys.toml, but for the
    /// ones James's [6771] changed (Neovim first, then Ghostty, then the keys keyboard-first tools share).
    func testDefaultsAreTheKeysTheAppsHadAndNeovims() {
        var had: [String: [String]] = [
            "new.thread": ["cmd+n"], "new.channel": ["opt+cmd+n"], "new.dm": ["shift+cmd+n"],
            "thread.reply": ["shift+cmd+r"], "thread.attach": ["cmd+u"], "thread.select_post": ["opt+cmd+up"],
            "thread.edit_last": [], "thread.jump_latest": ["cmd+j"], "thread.copy_link": ["shift+cmd+c"], "thread.rename": [],
            "thread.stop_agent": ["cmd+."], "thread.mark_channel_read": [],
            "view.refresh": ["cmd+r"], "view.terminal": ["opt+cmd+t"], "view.shortcuts": ["cmd+/"],
            "go.jump": ["cmd+k"], "go.inbox": ["cmd+0"], "go.next_unread": ["opt+down"], "go.previous_unread": ["opt+up"],
            "go.search": ["cmd+f"],
            "list.next": ["j"], "list.previous": ["k"], "list.reply": ["enter"], "list.select_post": ["right"], "list.done": ["e"],
            // Asked of you all at once, in the inbox (MB-849)
            "list.done_all": ["opt+e"],
            "list.shortcuts": ["shift+/"],
            "post.next": ["down", "j"], "post.previous": ["up", "k"], "post.react": ["r"], "post.edit": ["e"], "post.delete": ["delete"],
            "post.reply": ["enter"], "post.copy_link": ["l"], "post.copy_text": ["c"], "post.to_reply": ["escape"], "post.to_list": ["left"],
            "files.next": ["right"], "files.previous": ["left"],
            "panels.split_right": ["cmd+d"], "panels.split_down": ["shift+cmd+d"], "panels.close": ["cmd+w"],
            "panels.reopen": ["shift+cmd+t"], "panels.zoom": ["shift+cmd+enter"], "panels.even": ["ctrl+cmd+=", "opt+cmd+="],
            "panels.focus_previous": ["cmd+["], "panels.focus_next": ["cmd+]"], "panels.save_layout": ["shift+cmd+s"],
            // since: an agent let into the focused terminal, or taken back (Panel Control, channel 7347)
            "terminal.let_agent": ["ctrl+cmd+a"], "terminal.take_back": ["ctrl+cmd+t"],
        ]
        for n in 1...9 {
            had["go.channel_\(n)"] = ["cmd+\(n)"]
            had["panels.layout_\(n)"] = ["ctrl+\(n)"]
        }
        for d in ["left", "right", "up", "down"] {
            had["panels.focus_\(d)"] = ["opt+cmd+\(d)"]
            had["panels.resize_\(d)"] = ["ctrl+cmd+\(d)", "opt+shift+cmd+\(d)"]
            had["panels.swap_\(d)"] = ["ctrl+shift+cmd+\(d)"]
        }
        let changed: [String: [String]] = [
            // [6771]: F2 renames, ⌃C stops the agent too, ⌃` the terminal, ⌘B the sidebar, ⌘P jumps too, Slack's ⌥↑↓
            // go by channel and ⌥⇧↑↓ by unread
            "thread.rename": ["f2"], "thread.stop_agent": ["cmd+.", "ctrl+c"], "view.terminal": ["ctrl+`", "opt+cmd+t"],
            "view.sidebar": ["cmd+b", "ctrl+cmd+s"], "go.jump": ["cmd+k", "cmd+p"],
            "go.next_channel": ["opt+down"], "go.previous_channel": ["opt+up"],
            "go.next_unread": ["opt+shift+down"], "go.previous_unread": ["opt+shift+up"],
            "go.next_thread": ["ctrl+opt+down"], "go.previous_thread": ["ctrl+opt+up"],
            "focus.sidebar": ["opt+cmd+1"], "focus.threads": ["opt+cmd+2"],
            // Neovim's in each place: j/k, gg and G, h/l, / and ?, i to type, o to reply, y and Y to copy, dd to delete
            "sidebar.next": ["j"], "sidebar.previous": ["k"], "sidebar.first": ["g>g", "home"], "sidebar.last": ["shift+g", "end"],
            "sidebar.open": ["l", "right"], "sidebar.search": ["/"],
            // arranging the sidebar (James, channel 649 [11146]): fold, a group, rename, delete, move
            "sidebar.fold": ["f", "space"], "sidebar.new_group": ["n"], "sidebar.rename": ["r"], "sidebar.delete": ["d>d", "delete"],
            "sidebar.move_down": ["shift+j"], "sidebar.move_up": ["shift+k"], "sidebar.move_to": ["m"], "sidebar.undo": ["u"],
            "list.first": ["g>g", "home"], "list.last": ["shift+g", "end"], "list.reply": ["enter", "i"],
            "list.select_post": ["l", "right"], "list.to_sidebar": ["h", "left"], "list.search": ["/"],
            "post.next": ["j", "down"], "post.previous": ["k", "up"], "post.first": ["g>g", "home"], "post.last": ["shift+g", "end"],
            "post.delete": ["d>d", "delete"], "post.reply": ["o"], "post.copy_text": ["y"], "post.copy_link": ["shift+y"],
            "post.to_reply": ["i", "escape"], "post.to_list": [], "post.search": ["/"], "post.shortcuts": ["shift+/"],
            "files.next": ["l", "right"], "files.previous": ["h", "left"],
            // Neovim's ⌃W window keys beside Ghostty's; ⌘D a new panel where there's room (James, channel 5179 [10150])
            "panels.new": ["cmd+d"], "panels.split_right": ["ctrl+w>v"], "panels.split_down": ["shift+cmd+d", "ctrl+w>s"],
            "panels.close": ["cmd+w", "ctrl+w>q"], "panels.zoom": ["shift+cmd+enter", "ctrl+w>o"], "panels.even": ["ctrl+cmd+=", "ctrl+w>="],
            "panels.focus_previous": ["cmd+[", "ctrl+w>shift+w"], "panels.focus_next": ["cmd+]", "ctrl+w>w"],
            "panels.focus_left": ["opt+cmd+left", "ctrl+w>h"], "panels.focus_right": ["opt+cmd+right", "ctrl+w>l"],
            "panels.focus_up": ["opt+cmd+up", "ctrl+w>k"], "panels.focus_down": ["opt+cmd+down", "ctrl+w>j"],
            "panels.resize_left": ["ctrl+cmd+left", "ctrl+w>shift+,"], "panels.resize_right": ["ctrl+cmd+right", "ctrl+w>shift+."],
            "panels.resize_up": ["ctrl+cmd+up", "ctrl+w>-"], "panels.resize_down": ["ctrl+cmd+down", "ctrl+w>shift+="],
            "panels.swap_left": ["ctrl+shift+cmd+left", "ctrl+w>shift+h"], "panels.swap_right": ["ctrl+shift+cmd+right", "ctrl+w>shift+l"],
            "panels.swap_up": ["ctrl+shift+cmd+up", "ctrl+w>shift+k"], "panels.swap_down": ["ctrl+shift+cmd+down", "ctrl+w>shift+j"],
            // Today's (docs/dev/today.md): ⌃⌘N beside ⌘N's new channel, ⇧⌘Y a browser's history
            "today.add_todo": ["ctrl+cmd+n"], "today.history": ["shift+cmd+y"],
            // the View menu as a browser's (James, channel 649 [8140]): Reload, Force Reload, Full Screen and zoom, so
            // Reply and Inbox moved off ⇧⌘R and ⌘0
            "view.force_reload": ["shift+cmd+r"], "view.full_screen": ["ctrl+cmd+f"], "view.actual_size": ["cmd+0"],
            "view.zoom_in": ["cmd+=", "shift+cmd+="], "view.zoom_out": ["cmd+-"],
            "thread.reply": ["opt+cmd+r"], "go.inbox": ["shift+cmd+i"],
            // the extensions manager from anywhere, Extensions in the sidebar or not (channel 9921 [12920])
            "go.extensions": ["shift+cmd+x"],
            // an approval in Needs you: ↩ approves it (list.reply), ⌫ denies it (channel 10562)
            "list.deny": ["delete"],
            // replies and threads (docs/dev/replies.md): ↩ replies in the thread, ⇧↩ or Q quotes in the channel, F follows;
            // P in the inbox: your pins in place of what's for you (MB-849)
            "post.quote": ["shift+enter", "q"], "post.follow": ["f"], "list.pinned": ["p"],
            // from a thread's panel to the post it's on, in the channel (James, channel 649 [14224]): u for up
            "thread.side_root": ["opt+cmd+u"],
            // a thread inside its channel's panel to a panel of its own (James, channel 649 [18017]): ⇧⌘O, and ⌃W T as
            // Neovim moves a window to a tab
            "panels.side_out": ["shift+cmd+o", "ctrl+w>shift+t"],
            // the extensions manager (channel 9921): Neovim's moves, I installs, U updates, dd removes, T C S filter and sort;
            // B browses the marketplace without searching (EXT-89, [21896]: the installed list until you ask)
            "extensions.next": ["j", "down"], "extensions.previous": ["k", "up"], "extensions.first": ["g>g", "home"],
            "extensions.last": ["shift+g", "end"], "extensions.open": ["enter"], "extensions.back": ["h", "left"],
            "extensions.right": ["l", "right"],
            "extensions.install": ["i"], "extensions.machine": ["m"], "extensions.update": ["u"], "extensions.remove": ["d>d", "delete"],
            "extensions.tier": ["t"], "extensions.kind": ["c"], "extensions.sort": ["s"], "extensions.search": ["/"],
            "extensions.browse": ["b"],
            // a trace's waterfall (EXT-53, channel 17979): the mock's keys, Neovim's moves, h/l fold, ↩ the card, z fits the time
            "trace.next": ["j", "down"], "trace.previous": ["k", "up"], "trace.first": ["g>g", "home"], "trace.last": ["shift+g", "end"],
            "trace.fold": ["h", "left"], "trace.unfold": ["l", "right"], "trace.card": ["enter"], "trace.close": ["escape"],
            "trace.fit": ["z"], "trace.filter": ["/"], "trace.fold_all": ["shift+h"],
            // the trace navigator (EXT-70, channel 17979 [19172]): ⌥↩ the picked trace in a panel of its own
            "trace.pop_out": ["opt+enter"],
            // Next's one Traces pane: its next view (Live, the channel's, every trace), as ⇧⌘] is a browser's next tab
            "view.next_trace_view": ["shift+cmd+]"],
            // a selected post's task card (MB-526, channel 14876): T, as ↩ already replies; a project's settings, ⌘I as Get Info
            "post.task": ["t"], "post.link_task": ["shift+t"], "project.settings": ["cmd+i"],
            // a post's file, or the file open, in Finder when it's on this Mac too (James, channel 649 [16301]): F for Finder
            "post.show_in_finder": ["shift+f"], "files.show_in_finder": ["shift+f"],
            // a file's pins hidden, or shown again (VEL-86): P, the eye after Fit in Next's file panel
            "files.toggle_pins": ["p"],
            // a post's long files, folded to their headers, open together and fold again (MB-685): z, as vim's folds
            "post.unfold": ["z"],
            // archiving a board, or bringing it back (MB-537, channel 2141): ⇧⌘A, as Mail's Archive is ⌃⌘A (⌃⌘A is the terminal's)
            "project.archive": ["shift+cmd+a"],
            // the Mac app updating itself (MB-548): Check for Updates…, ⌃⌘U
            "app.check_updates": ["ctrl+cmd+u"],
            // closing or deleting the selected task (MB-576, channel 2141): ⌥⌘↩ done, ⌥⌘X not needed, ⌥⌘O its original,
            // ⌥⌘⌫ as Finder's Delete Immediately (⌥⌘D is the Dock's)
            "task.close_done": ["opt+cmd+enter"], "task.close_not_needed": ["opt+cmd+x"], "task.close_duplicate": ["opt+cmd+o"],
            "task.delete": ["opt+cmd+delete"],
            // workflows (FLOW-4, MB-596's mock): ⇧⌘E goes there; the list's keys as the extensions manager's, Space on or off,
            // N makes one, T and R open its Test and Log; the editor's ⌘↩ saves, ⌃⌘↩ tests (⌘T is a fixture's below, ⌃⌘R the screen's), ⌃⇥
            // the next page, and ⌥⌘A, ⌥⌘K, ⌥⌘E and ⌃⌘O for what a click does there (a step, the trigger, the file, on)
            "go.workflows": ["shift+cmd+e"],
            "workflows.next": ["j", "down"], "workflows.previous": ["k", "up"], "workflows.first": ["g>g", "home"],
            "workflows.last": ["shift+g", "end"], "workflows.open": ["l", "enter"], "workflows.toggle": ["space"],
            "workflows.new": ["n"], "workflows.test": ["t"], "workflows.log": ["r"], "workflows.delete": ["d>d"],
            "workflows.search": ["/"], "workflows.save": ["cmd+enter"], "workflows.run_test": ["ctrl+cmd+enter"],
            "workflows.next_page": ["ctrl+tab"], "workflows.add_step": ["opt+cmd+a"], "workflows.trigger": ["opt+cmd+k"],
            "workflows.as_text": ["opt+cmd+e"], "workflows.switch_file": ["ctrl+cmd+o"],
            "workflows.reject": ["ctrl+cmd+delete"], "workflows.graph": ["opt+cmd+g"],
            "graph.next": ["l", "right"], "graph.previous": ["h", "left"], "graph.down": ["j", "down"], "graph.up": ["k", "up"],
            "graph.first": ["g>g", "home"], "graph.last": ["shift+g", "end"], "graph.details": ["enter", "space"],
            "graph.order_wires": ["o"], "graph.data_wires": ["d"], "graph.next_pass": ["]"], "graph.previous_pass": ["["],
            "graph.all_values": ["v"], "graph.fit": ["f"],
            // a pane's instructions, while its panel has the focus (FLOW-4, the workflows mock): ⌘↩ done, Esc hides them
            "instructions.done": ["cmd+enter"], "instructions.hide": ["escape"],
            // a task's references in a picker (MB-610, channel 2141 [18715]): ⌥⌘L, L for link, beside the task keys' ⌥⌘
            "task.references": ["opt+cmd+l"],
            // a screen pane's Mac controlled from here, or given back (EXT-60, channel 649 [18194]): ⌃⌘R, R for remote
            "screen.control": ["ctrl+cmd+r"],
            // Needs you's selected row (MB-616, channel 649 [18983]): ⌘↩ marks it complete, ⌘⌫ dismisses it, as Mail's
            // ⌘⌫ deletes the selected message
            "needs.complete": ["cmd+enter"], "needs.dismiss": ["cmd+delete"],
            // a channel's next mention of you, as its @N badge opens it (MB-610, thread 2141): @; a selected post's poster
            // (P for profile) and the post it answers (U for up, as ⌥⌘U goes up to a thread's post)
            "sidebar.mention": ["shift+2"], "post.author": ["p"], "post.replied_to": ["u"],
            // the workflow a selected post links to, as its chip opens it (MB-657, channel 22629): W for workflow
            "post.workflow": ["w"],
            // an agent's voice picker (VOICE-8, channel 17032 [18842]): ⌥⌘V opens it from the agent's profile ([19139]); ↑↓ (and
            // Neovim's j/k) through the voices, Space plays, ↩ picks, ⌥←/→ the speed, Esc closes
            "profile.choose_voice": ["opt+cmd+v"],
            "voice.next": ["j", "down"], "voice.previous": ["k", "up"], "voice.play": ["space"], "voice.pick": ["enter"],
            "voice.slower": ["opt+left"], "voice.faster": ["opt+right"], "voice.close": ["escape"],
            // a call's panel (VOICE-10): M mutes, H raises a hand; Leave has no key of its own, ⇧⌘H leaving from anywhere
            // (channel.start_call's toggle); ⌥⇧⌘H ends it for everyone, I invites an agent, C shows the selected post in
            // your call (VOICE-16, loupe 21420 [21512])
            "call.mute": ["m"], "call.hand": ["h"], "call.leave": [], "call.end": ["opt+shift+cmd+h"], "call.invite": ["i"],
            "post.show_in_call": ["c"],
            // sharing in your call (VOICE-35, call-video.md): S a screen or window, C the camera, ⇧S stops it all, ] puts
            // the next share on the stage
            "call.share_screen": ["s"], "call.share_camera": ["c"], "call.stop_sharing": ["shift+s"], "call.next_share": ["]"],
            // a busy agent in your call (VOICE-40): → and ← (j, k) select a face, F force-invites the busy one selected
            "call.next_face": ["right", "j"], "call.previous_face": ["left", "k"], "call.force_invite": ["f"],
            // calls with no command (VOICE-16, #pm-voice 21420 [21512]): ⇧⌘H starts, joins or leaves, as Slack's huddle key;
            // ⌥⌘3 opens the call you're in, beside ⌥⌘1 and ⌥⌘2's focus keys
            "thread.start_call": ["shift+cmd+h"], "go.call": ["opt+cmd+3"],
            // James's way through the posts (MB-682, channel 5179 [23634]): ↩ opens a post's thread to read (or starts one,
            // its box ready), o still replies there; ⇧↩ quotes, as q; h/l ring the post's items (its face, chips, files, then
            // what its words name), ↩ opening the ringed one; ⌥⌘← takes over going back to the list
            "post.open_side": ["enter"], "post.item_next": ["l", "right"], "post.item_previous": ["h", "left"],
            // a channel's @N from the list (MB-859, James, 649 [34618]): ⇧↩ opens its next mention of you, as a click on @N does
            "list.open_mention": ["shift+enter"],
            // the selected channel read (MB-623, channel 649 [19299]): ⇧⌘U, as Mail's Mark as Read
            "list.mark_read": ["shift+cmd+u"],
            // pinning the selected post (MB-624, channel 649 [19393]): ⇧P, P being taken by its author's profile; ⌥⇧P with
            // its thread; and Pinned's own list keys, as the other lists', ⌫ or ⇧P unpinning
            "post.pin": ["shift+p"], "post.pin_side": ["opt+shift+p"],
            "pinned.next": ["j", "down"], "pinned.previous": ["k", "up"], "pinned.first": ["g>g", "home"], "pinned.last": ["shift+g", "end"],
            "pinned.open": ["enter", "l"], "pinned.unpin": ["delete", "shift+p"],
            // moving the selected task to another project (MB-627, channel 5918): ⌥⌘P, P for project, beside the task keys' ⌥⌘
            "task.move_project": ["opt+cmd+p"],
            // a channel's status lines, folded into one pill above the reply box, opened or folded again (MB-629, channel 649): ⌥⌘S,
            // S for status
            "thread.status": ["opt+cmd+s"],
            // archiving the open channel, or unarchiving it (MB-638, channel 649 [21292]): ⌃⌘E, E for Gmail's archive, as Mail's
            // ⌃⌘A is the terminal's
            "thread.archive": ["ctrl+cmd+e"],
            // a menu from the keyboard (VEL-120, James, 649 [56489]): . opens the selected post's menu, or its ringed file's
            "post.menu": ["."],
            // a credential form's values and Sign in yourself's Save (MB-926, EXT-156): ⌥⌘A adds, as the workflow editor's
            // Add a Step does (another place), ⇧⌘. shows or hides as Finder's hidden files, ⇧⌘⌫ removes, ⌘S saves
            "form.add_value": ["opt+cmd+a"], "form.show_value": ["shift+cmd+."], "form.remove_value": ["shift+cmd+delete"],
            "form.save_sign_in": ["cmd+s"],
        ]
        XCTAssertEqual(Set(had.keys).union(changed.keys), Set(Keys.shared.actions.map(\.id)))
        for a in Keys.shared.actions { XCTAssertEqual(a.defaults.map(\.description), changed[a.id] ?? had[a.id], a.id) }

        // the panel keys that act only with several panels (the monitor took them only then; left and right
        // now go on to the channel list and the sidebar), and the iPad's
        let arrows = ["focus", "resize", "swap"].flatMap { v in ["left", "right", "up", "down"].map { "panels.\(v)_\($0)" } }
        XCTAssertEqual(Set(Keys.shared.actions.filter(\.several).map(\.id)),
                       Set(["panels.close", "panels.zoom", "panels.even", "panels.focus_previous", "panels.focus_next",
                            "panels.save_layout"] + arrows).subtracting(["panels.focus_left", "panels.focus_right"]))
        XCTAssertEqual(Set(Keys.shared.actions(on: "ipad").map(\.id)),
                       Set(["panels.new", "panels.split_right", "panels.split_down", "panels.close", "panels.reopen", "panels.even",
                            "panels.side_out"] + arrows))
    }

    /// No key does two things, nor starts another's, but for the two kinds of sharing the header allows.
    func testNoTwoActionsShareAKeyByDefault() {
        let mac = Keys.shared.actions(on: "mac")
        for (i, a) in mac.enumerated() {
            for b in mac[(i + 1)...] where a.several == b.several && a.place == b.place {
                for x in a.defaults {
                    for y in b.defaults {
                        XCTAssertNotEqual(x, y, "\(a.id) and \(b.id) share \(x)")
                        XCTAssertFalse(x.continues(y.steps) || y.continues(x.steps), "\(x) of \(a.id) and \(y) of \(b.id)")
                    }
                }
            }
        }
    }

    // MARK: keys

    func testKeysReadAsCoreWritesThem() throws {
        let k = try XCTUnwrap(KeyStroke("opt+cmd+up"))
        XCTAssertEqual(k.modifiers, [.opt, .cmd])
        XCTAssertEqual(k.key, "up")
        XCTAssertEqual(KeyTrigger("opt+cmd+up")?.single, k)
        XCTAssertEqual(KeyTrigger("CMD+OPT+Up")?.description, "opt+cmd+up")          // any order and case; written canonical
        XCTAssertEqual(KeyTrigger("cmd+shift+ctrl+opt+left")?.description, "ctrl+opt+shift+cmd+left")
        XCTAssertEqual(KeyTrigger("shift+/")?.description, "shift+/")
        XCTAssertEqual(KeyTrigger("j")?.description, "j")
        XCTAssertEqual(KeyTrigger("cmd+f12")?.single?.key, "f12")
        for bad in ["", "cmd+", "cmd+cmd+d", "hyper+d", "cmd+é", "cmd+f13", "cmd++", "cmd+d+", "cmd+return", "cmd+ab",
                    "ctrl+w>", ">h", "ctrl+w>>h", "a>b>c>d", "ctrl+w>hh"] {
            XCTAssertNil(KeyTrigger(bad), bad)
        }
        XCTAssertTrue(k.isCommand)
        XCTAssertFalse(try XCTUnwrap(KeyStroke("shift+j")).isCommand)
        XCTAssertTrue(try XCTUnwrap(KeyStroke("f2")).isFunction)
        XCTAssertFalse(try XCTUnwrap(KeyStroke("f")).isFunction)

        // presses one after the other, Ghostty's way
        let w = try XCTUnwrap(KeyTrigger("CTRL+W>H"))
        XCTAssertEqual(w.steps.map(\.description), ["ctrl+w", "h"])
        XCTAssertEqual(w.description, "ctrl+w>h")
        XCTAssertNil(w.single)
        XCTAssertEqual(KeyTrigger("g>g>shift+g")?.steps.count, 3)
        XCTAssertTrue(w.continues([try XCTUnwrap(KeyStroke("ctrl+w"))]))
        XCTAssertFalse(w.continues(w.steps))
    }

    /// What may start a key: anywhere, ctrl, opt or cmd, or f1–f12 alone; a place's, any.
    func testWhereAKeyWorks() throws {
        let channel = try XCTUnwrap(Keys.shared.action("thread.rename")), first = try XCTUnwrap(Keys.shared.action("list.first"))
        for ok in ["f2", "shift+f5", "ctrl+w>h", "cmd+k>x>y", "opt+e"] { XCTAssertTrue(channel.takes(try XCTUnwrap(KeyTrigger(ok))), ok) }
        for no in ["e", "shift+e", "g>g", "enter", "h>ctrl+w"] { XCTAssertFalse(channel.takes(try XCTUnwrap(KeyTrigger(no))), no) }
        for ok in ["e", "shift+/", "g>g", "d>d>d", "cmd+e"] { XCTAssertTrue(first.takes(try XCTUnwrap(KeyTrigger(ok))), ok) }
    }

    func testKeysShowAndActAsMenusTakeThem() throws {
        XCTAssertEqual(KeyTrigger("opt+cmd+up")?.symbol, "⌥⌘↑")
        XCTAssertEqual(KeyTrigger("shift+cmd+enter")?.symbol, "⇧⌘↩")
        XCTAssertEqual(KeyTrigger("ctrl+opt+shift+cmd+d")?.symbol, "⌃⌥⇧⌘D")
        XCTAssertEqual(KeyTrigger("ctrl+cmd+=")?.symbol, "⌃⌘=")
        XCTAssertEqual(KeyTrigger("cmd+f5")?.symbol, "⌘F5")
        XCTAssertEqual(KeyTrigger("f2")?.symbol, "F2")
        // with shift alone, what it types; on its own, the key as it is
        XCTAssertEqual(KeyTrigger("shift+/")?.symbol, "?")
        XCTAssertEqual(KeyTrigger("shift+g")?.symbol, "G")
        XCTAssertEqual(KeyTrigger("shift+enter")?.symbol, "⇧↩")
        XCTAssertEqual(KeyTrigger("g>g")?.symbol, "g g")
        XCTAssertEqual(KeyTrigger("ctrl+w>h")?.symbol, "⌃W h")
        XCTAssertEqual(KeyTrigger("ctrl+w>shift+,")?.symbol, "⌃W <")
        XCTAssertEqual(KeyTrigger("ctrl+`")?.symbol, "⌃`")

        let d = try XCTUnwrap(KeyStroke("shift+cmd+d")).shortcut
        XCTAssertEqual(d.key, KeyEquivalent("d"))
        XCTAssertEqual(d.modifiers, [.shift, .command])
        XCTAssertEqual(KeyStroke("opt+cmd+up")?.equivalent, .upArrow)
        XCTAssertEqual(KeyStroke("ctrl+enter")?.equivalent, .return)
        XCTAssertEqual(KeyStroke("cmd+delete")?.equivalent, .delete)
        XCTAssertEqual(KeyStroke("f1")?.equivalent.character, Character(Unicode.Scalar(0xF704)!))   // NSF1FunctionKey
        XCTAssertEqual(KeyStroke("ctrl+opt+shift+cmd+x")?.eventModifiers, [.control, .option, .shift, .command])
    }

    /// The Mac's key codes: named keys by code, the rest by the character the layout gives with no modifiers.
    func testMacKeyCodes() {
        XCTAssertEqual(KeyStroke.key(code: 126, plain: "\u{F700}"), "up")
        XCTAssertEqual(KeyStroke.key(code: 36, plain: "\r"), "enter")
        XCTAssertEqual(KeyStroke.key(code: 76, plain: "\u{3}"), "enter")              // the keypad's
        XCTAssertEqual(KeyStroke.key(code: 51, plain: "\u{7F}"), "delete")
        XCTAssertEqual(KeyStroke.key(code: 122, plain: nil), "f1")
        XCTAssertEqual(KeyStroke.key(code: 2, plain: "d"), "d")
        XCTAssertEqual(KeyStroke.key(code: 2, plain: "D"), "d")
        XCTAssertEqual(KeyStroke.key(code: 24, plain: "="), "=")
        XCTAssertNil(KeyStroke.key(code: 10, plain: "§"))
        XCTAssertNil(KeyStroke.key(code: 117, plain: "\u{F728}"))                     // forward delete: the format has no name for it
        XCTAssertNil(KeyStroke.key(code: 0, plain: "up"))                             // a name is a key code's, not text's
    }

    // MARK: yours

    private func config(_ values: [String: JSONValue], version: Int = 1) -> AppConfig { AppConfig(version: version, values: values) }

    func testYoursLieOverTheDefaults() throws {
        let keys = Keys(text: try String(contentsOf: XCTUnwrap(Keys.folder).appending(path: "keys.toml"), encoding: .utf8))
        XCTAssertEqual(keys.symbols("panels.split_right"), "⌃W v")
        XCTAssertTrue(keys.isDefault("panels.split_right"))

        keys.adopt(config(["app.keys.panels.split_right": .array([.string("cmd+e")]),
                           "app.keys.panels.even": .array([]),
                           "app.keys.new.thread": .array([.string("ctrl+n"), .string("bogus"), .string("n"), .string("ctrl+n")]),
                           "app.keys.list.next": .array([.string("n")]),
                           "app.keys.go.search": .string("cmd+g"),                              // not a list: its defaults
                           "app.keys.panels.reopen": .array([.string("shift+cmd+t")]),           // its defaults, as core fills them in
                           "app.panes.bar": .string("always")]))
        XCTAssertEqual(keys.keys("panels.split_right").map(\.description), ["cmd+e"])
        XCTAssertEqual(keys.shortcut("panels.split_right")?.key, KeyEquivalent("e"))
        XCTAssertFalse(keys.isDefault("panels.split_right"))
        XCTAssertEqual(keys.keys("panels.even"), [])                                   // none: nothing does it from the keyboard
        XCTAssertNil(keys.shortcut("panels.even"))
        XCTAssertEqual(keys.label("panels.even"), "")
        XCTAssertEqual(keys.keys("new.thread").map(\.description), ["ctrl+n"])         // a window's key needs ctrl, opt or cmd
        XCTAssertEqual(keys.keys("list.next").map(\.description), ["n"])               // a place's needn't
        XCTAssertEqual(keys.symbols("go.search"), "⌘F")
        XCTAssertTrue(keys.isDefault("panels.reopen"))

        keys.adopt(config(["app.keys.panels.split_right": .array([.string("ctrl+w>v>v"), .string("ctrl+w>v>v>v")])]))
        XCTAssertEqual(keys.keys("panels.split_right").map(\.description), ["ctrl+w>v>v"])   // three presses at most
        XCTAssertNil(keys.shortcut("panels.split_right"), "a menu can't take a sequence")

        keys.adopt(nil)
        XCTAssertEqual(keys.symbols("panels.split_right"), "⌃W v")
        XCTAssertEqual(keys.symbols("panels.even"), "⌃⌘= ⌃W =")
    }

    /// One of the `several` ones may share a key with one that isn't: the monitor gives it to the panels
    /// while several are open, else to the other one, whose menu item alone shows it.
    func testAKeyTheSeveralPanelsShare() throws {
        let keys = Keys.shared
        let up = try XCTUnwrap(KeyTrigger("opt+cmd+up"))
        XCTAssertEqual(keys.action(for: up, several: true, on: "mac")?.id, "panels.focus_up")
        XCTAssertNil(keys.shortcut("panels.focus_up", on: "mac"), "Select a Post's menu item has ⌥⌘↑")
        XCTAssertNotNil(keys.shortcut("panels.focus_up", on: "ipad"), "the iPad selects no posts")
        XCTAssertEqual(keys.action(for: up, several: false, on: "mac")?.id, "thread.select_post")
        XCTAssertNil(keys.action(for: up, several: false, on: "ipad"))                  // the iPad selects no posts

        keys.adopt(config(["app.keys.panels.zoom": .array([.string("opt+cmd+n")])]))   // New Channel's
        XCTAssertNil(keys.shortcut("panels.zoom", on: "mac"), "the menu leaves it to New Channel's item")
        XCTAssertNotNil(keys.shortcut("new.channel", on: "mac"))
        XCTAssertEqual(keys.action(for: try XCTUnwrap(KeyTrigger("opt+cmd+n")), several: true, on: "mac")?.id, "panels.zoom")
    }

    func testAPlacesKeysAreItsOwn() throws {
        let e = try XCTUnwrap(KeyTrigger("e"))
        XCTAssertEqual(Keys.shared.action(for: e, in: "list", on: "mac")?.id, "list.done")
        XCTAssertEqual(Keys.shared.action(for: e, in: "post", on: "mac")?.id, "post.edit")
        XCTAssertNil(Keys.shared.action(for: e, in: "files", on: "mac"))
        XCTAssertNil(Keys.shared.action(for: e, several: false, on: "mac"), "a place's keys aren't the window's")
        XCTAssertNil(Keys.shared.shortcut("list.done"), "nor a menu's")
        let right = try XCTUnwrap(KeyTrigger("right"))
        XCTAssertEqual(Keys.shared.action(for: right, in: "files", on: "mac")?.id, "files.next")
        XCTAssertEqual(Keys.shared.action(for: right, in: "list", on: "mac")?.id, "list.select_post")
    }

    /// A credential form's keys are its own place's (MB-926): ⌥⌘A adds a value there and a step in a workflow's editor,
    /// and nothing the window does, so neither takes the other's, nor a menu's.
    func testACredentialFormsKeysAreItsOwn() throws {
        XCTAssertTrue(Keys.places.contains("form"))
        XCTAssertEqual(Keys.groupName("form"), "In a Credential Form")
        let add = try XCTUnwrap(KeyTrigger("opt+cmd+a"))
        XCTAssertEqual(Keys.shared.action(for: add, in: "form", on: "mac")?.id, "form.add_value")
        XCTAssertEqual(Keys.shared.action(for: add, in: "workflows", on: "mac")?.id, "workflows.add_step")
        XCTAssertNil(Keys.shared.action(for: add, several: false, on: "mac"))
        for id in ["form.add_value", "form.show_value", "form.remove_value", "form.save_sign_in"] {
            XCTAssertEqual(Keys.shared.action(id)?.place, "form", id)
            XCTAssertNil(Keys.shared.shortcut(id), "\(id): no menu's")
            XCTAssertTrue(Keys.shared.actions(on: "ipad").allSatisfy { $0.id != id }, "\(id): the Mac's")
        }
        XCTAssertEqual(Keys.shared.label("form.save_sign_in"), "⌘S")
        XCTAssertNil(Keys.shared.clash([:]))
        // yours over them, as every place's
        Keys.shared.adopt(config(["app.keys.form.show_value": .array([.string("ctrl+cmd+h")])]))
        XCTAssertEqual(Keys.shared.action(for: try XCTUnwrap(KeyTrigger("ctrl+cmd+h")), in: "form", on: "mac")?.id, "form.show_value")
        XCTAssertNil(Keys.shared.action(for: try XCTUnwrap(KeyTrigger("shift+cmd+.")), in: "form", on: "mac"))
    }

    // MARK: presses one after the other

    private func press(_ keys: Keys, _ text: String, _ scope: String = "window", several: Bool = false, terminal: Bool = false,
                       at now: Date) throws -> KeyOutcome {
        keys.feed(try XCTUnwrap(KeyStroke(text)), scope: scope, several: several, terminal: terminal, on: "mac", now: now)
    }

    func testASequenceWaitsASecondForItsNextPress() throws {
        let keys = Keys.shared, t = Date()
        XCTAssertEqual(try press(keys, "ctrl+w", at: t), .hold)
        XCTAssertTrue(keys.waiting(in: "window", now: t))
        XCTAssertEqual(keys.pending?.steps.map(\.symbol), ["⌃W"])
        XCTAssertEqual(try press(keys, "h", at: t + 0.5), .act("panels.focus_left"))       // not several-only any more
        XCTAssertNil(keys.pending)

        // the several-panels ones only with several
        XCTAssertEqual(try press(keys, "ctrl+w", at: t + 2), .hold)
        XCTAssertEqual(try press(keys, "o", at: t + 2.1), .pass, "one panel: nothing zooms, and the o goes on, typed")
        XCTAssertNil(keys.pending)
        XCTAssertEqual(try press(keys, "ctrl+w", at: t + 3), .hold)
        XCTAssertEqual(try press(keys, "o", several: true, at: t + 3.1), .act("panels.zoom"))

        // a second's quiet drops it: the next press starts over
        XCTAssertEqual(try press(keys, "ctrl+w", at: t + 4), .hold)
        XCTAssertFalse(keys.waiting(in: "window", now: t + 5.2))
        XCTAssertEqual(try press(keys, "h", at: t + 5.2), .pass)

        // a press that's no key's next drops it and goes on as itself; Esc only drops it
        XCTAssertEqual(try press(keys, "ctrl+w", at: t + 6), .hold)
        XCTAssertEqual(try press(keys, "escape", at: t + 6.1), .hold)
        XCTAssertNil(keys.pending)
        XCTAssertEqual(try press(keys, "ctrl+w", at: t + 6.5), .hold)
        XCTAssertEqual(try press(keys, "cmd+d", at: t + 6.6), .act("panels.new"), "dropped, then a key of its own")
        XCTAssertEqual(try press(keys, "ctrl+w", at: t + 6.8), .hold)
        XCTAssertEqual(try press(keys, "ctrl+w", at: t + 6.9), .hold, "⌃W again starts over")
        XCTAssertEqual(try press(keys, "v", at: t + 7.0), .act("panels.split_right"))

        // one press keys act at once, a place's sequences wait in their place
        XCTAssertEqual(try press(keys, "cmd+d", at: t + 7.5), .act("panels.new"))
        XCTAssertEqual(try press(keys, "g", "list", at: t + 8), .hold)
        XCTAssertEqual(try press(keys, "g", at: t + 8.1), .pass, "the window's own look doesn't drop the list's")
        XCTAssertEqual(try press(keys, "g", "list", at: t + 8.2), .act("list.first"))
        XCTAssertEqual(try press(keys, "d", "post", at: t + 9), .hold)
        XCTAssertEqual(try press(keys, "d", "post", at: t + 9.3), .act("post.delete"))
        XCTAssertEqual(try press(keys, "shift+g", "sidebar", at: t + 10), .act("sidebar.last"))
        XCTAssertEqual(try press(keys, "j", "files", at: t + 11), .pass)
    }

    /// A terminal keeps every key without ⌘; F keys work on their own elsewhere.
    func testATerminalKeepsItsKeys() throws {
        let keys = Keys.shared, t = Date()
        XCTAssertEqual(try press(keys, "ctrl+c", at: t), .act("thread.stop_agent"))
        XCTAssertEqual(try press(keys, "ctrl+c", terminal: true, at: t + 1), .pass)
        XCTAssertEqual(try press(keys, "ctrl+w", terminal: true, at: t + 2), .pass)
        XCTAssertEqual(try press(keys, "cmd+d", terminal: true, at: t + 3), .act("panels.new"))
        XCTAssertEqual(try press(keys, "f2", at: t + 4), .act("thread.rename"))
        XCTAssertEqual(try press(keys, "f2", terminal: true, at: t + 5), .pass)
    }

    /// Keys you set yourself act in a terminal too, as Ghostty's keybinds; the defaults without ⌘ stay its
    /// own even then (James, channel 1018 [7106]).
    func testYourKeysActInATerminal() throws {
        let keys = Keys.shared, t = Date()
        keys.adopt(config(["app.keys.panels.focus_left": .array([.string("opt+h"), .string("ctrl+w>h")]),
                           "app.keys.panels.focus_down": .array([.string("opt+j")])]))
        XCTAssertEqual(try press(keys, "opt+h", terminal: true, at: t), .act("panels.focus_left"))
        XCTAssertEqual(try press(keys, "opt+j", several: true, terminal: true, at: t + 1), .act("panels.focus_down"))
        XCTAssertEqual(try press(keys, "opt+j", terminal: true, at: t + 2), .pass)        // one panel: the shell's
        XCTAssertEqual(try press(keys, "ctrl+w", terminal: true, at: t + 3), .pass)       // a default: the shell's
        XCTAssertEqual(try press(keys, "opt+h", at: t + 4), .act("panels.focus_left"))
    }

    // MARK: lines to show

    func testRunsShowAsOneLineWhileTheyCan() throws {
        let keys = Keys.shared
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["panels.focus_left"])), "⌥⌘ and an arrow or ⌃W then h l k j")
        XCTAssertEqual(keys.modifiers(try XCTUnwrap(Keys.runs["panels.focus_left"])), "⌥⌘")
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["panels.resize_left"])), "⌃⌘ and an arrow or ⌃W then < > - +")
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["panels.swap_left"])), "⌃⇧⌘ and an arrow or ⌃W then H L K J")
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["go.channel_1"])), "⌘1–9")
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["panels.layout_1"])), "⌃1–9")
        let panels = keys.lines("panels", on: "mac")
        XCTAssertEqual(panels.first { $0.id == "panels.focus_left" }?.keys, ["⌥⌘ ←→↑↓", "⌃W h l k j"])
        XCTAssertNil(panels.first { $0.id == "panels.focus_up" }, "in the run's line")

        keys.adopt(config(["app.keys.panels.focus_up": .array([.string("ctrl+up")]), "app.keys.go.channel_3": .array([])]))
        XCTAssertNil(keys.label(try XCTUnwrap(Keys.runs["panels.focus_left"])))
        let now = keys.lines("panels", on: "mac")
        XCTAssertEqual(now.first { $0.id == "panels.focus_up" }?.keys, ["⌃↑"])
        XCTAssertEqual(now.first { $0.id == "panels.focus_left" }?.what, "Focus Left")
        XCTAssertEqual(now.first { $0.id == "panels.focus_left" }?.keys, ["⌥⌘←", "⌃W h"])
        let go = keys.lines("go", on: "mac")
        XCTAssertNil(go.first { $0.id == "go.channel_3" }, "no key: not shown")
        XCTAssertEqual(go.first { $0.id == "go.channel_4" }?.keys, ["⌘4"])
        XCTAssertEqual(keys.lines("go", on: "mac").first { $0.id == "go.jump" }?.keys, ["⌘K", "⌘P"])
    }

    // MARK: Settings › Keys' recording

    func testRecordingAKey() throws {
        let channel = try XCTUnwrap(Keys.shared.action("new.thread")), next = try XCTUnwrap(Keys.shared.action("list.next"))
        let stroke = { (t: String) in KeyStroke(t) }
        let cmdE = try XCTUnwrap(KeyTrigger("cmd+e"))
        XCTAssertEqual(KeyRecord.pressed(stroke("escape"), after: [], for: channel), .stop)
        XCTAssertEqual(KeyRecord.pressed(stroke("escape"), after: [try XCTUnwrap(stroke("ctrl+w"))], for: channel), .stop)
        XCTAssertEqual(KeyRecord.pressed(stroke("cmd+escape"), after: [], for: channel), .more([try XCTUnwrap(stroke("cmd+escape"))]))
        XCTAssertEqual(KeyRecord.pressed(stroke("cmd+e"), after: [], for: channel), .more(cmdE.steps))
        // the next within a second: a sequence, three presses at most
        let two = [try XCTUnwrap(stroke("ctrl+w")), try XCTUnwrap(stroke("x"))]
        XCTAssertEqual(KeyRecord.pressed(stroke("x"), after: Array(two.prefix(1)), for: channel), .more(two))
        XCTAssertEqual(KeyRecord.pressed(stroke("y"), after: two, for: channel), .done(try XCTUnwrap(KeyTrigger("ctrl+w>x>y"))))
        // a window's key starts with ⌘, ⌥, ⌃ or an F key; a place's with any
        guard case .keep = KeyRecord.pressed(stroke("j"), after: [], for: channel) else { return XCTFail("a window's key needs ⌘, ⌥ or ⌃") }
        XCTAssertEqual(KeyRecord.pressed(stroke("f5"), after: [], for: channel), .more([try XCTUnwrap(stroke("f5"))]))
        XCTAssertEqual(KeyRecord.pressed(stroke("j"), after: [], for: next), .more([try XCTUnwrap(stroke("j"))]))
        guard case .keep = KeyRecord.pressed(nil, after: [], for: channel) else { return XCTFail("not a key") }

        XCTAssertEqual(KeyRecord.keys(cmdE, adding: false, to: channel.defaults), .save([cmdE]))
        XCTAssertEqual(KeyRecord.keys(cmdE, adding: true, to: channel.defaults), .save(channel.defaults + [cmdE]))
        XCTAssertEqual(KeyRecord.keys(cmdE, adding: true, to: [cmdE]), .save([cmdE]))
        let four = ["ctrl+a", "ctrl+b", "ctrl+c", "ctrl+d"].compactMap { KeyTrigger($0) }
        guard case .keep = KeyRecord.keys(cmdE, adding: true, to: four) else { return XCTFail("four at most") }
    }

    #if os(iOS)
    // MARK: Settings › Keys on the iPad

    /// The iPad's page lists the actions its Panels menu has, in keys.toml's order, each with a key of one
    /// press by default (the iPad runs no sequences; ⌃W then v is the Mac's), but Split Right: ⌘D is New Panel's,
    /// where there's room, and a set side is ⌃W v's (James, channel 5179 [10150]).
    func testTheIPadsKeysPage() throws {
        let groups = Keys.shared.groups()
        XCTAssertEqual(groups.map(\.name), ["Panels"])
        XCTAssertEqual(groups[0].actions.map(\.id), [
            "panels.new", "panels.split_right", "panels.split_down", "panels.close", "panels.reopen", "panels.side_out", "panels.even",
            "panels.focus_left", "panels.focus_right", "panels.focus_up", "panels.focus_down",
            "panels.resize_left", "panels.resize_right", "panels.resize_up", "panels.resize_down",
            "panels.swap_left", "panels.swap_right", "panels.swap_up", "panels.swap_down",
        ])
        for a in groups[0].actions where a.id != "panels.split_right" {
            XCTAssertNotNil(Keys.shared.menuKey(a.id), "\(a.id): a key the iPad runs")
            XCTAssertTrue(a.defaults.filter { $0.single == nil }.allSatisfy { $0.first.description == "ctrl+w" }, "\(a.id): the Mac's ⌃W ones")
        }
        XCTAssertEqual(Keys.shared.keys("panels.new").map(\.symbol), ["⌘D"])
        XCTAssertEqual(Keys.shared.keys("panels.split_right").map(\.symbol), ["⌃W v"])
    }

    /// A key the page's responder sees is a key as keys.toml writes it: modifiers in their order, a letter in
    /// lowercase, what shift typed put back, arrows and the rest by name.
    func testAKeyPressIsAKeyStroke() {
        func stroke(_ key: KeyEquivalent, _ characters: String = "", _ modifiers: EventModifiers = []) -> String? {
            KeyStroke(KeyPressed(key: key, characters: characters, modifiers: modifiers))?.description
        }
        XCTAssertEqual(stroke("d", "d", .command), "cmd+d")
        XCTAssertEqual(stroke("D", "D", [.command, .shift]), "shift+cmd+d")
        XCTAssertEqual(stroke("d", "D", [.shift, .command]), "shift+cmd+d")
        XCTAssertEqual(stroke("=", "=", [.command, .control]), "ctrl+cmd+=")
        XCTAssertEqual(stroke("+", "+", .shift), "shift+=", "shift's + is shift and =")
        XCTAssertEqual(stroke("<", "<", [.control, .shift]), "ctrl+shift+,")
        XCTAssertEqual(stroke("[", "[", .command), "cmd+[")
        XCTAssertEqual(stroke("1", "1", .command), "cmd+1")
        XCTAssertEqual(stroke(.upArrow, "", [.option, .command]), "opt+cmd+up")
        XCTAssertEqual(stroke(.leftArrow, "", [.control, .shift, .command]), "ctrl+shift+cmd+left")
        XCTAssertEqual(stroke(.return, "\r"), "enter")
        XCTAssertEqual(stroke(.escape), "escape")
        XCTAssertEqual(stroke(.delete), "delete")
        XCTAssertEqual(stroke(.tab, "\t", .control), "ctrl+tab")
        XCTAssertEqual(stroke(.space, " ", .option), "opt+space")
        XCTAssertEqual(stroke(.pageDown), "pagedown")
        XCTAssertEqual(stroke(KeyEquivalent(Character(Unicode.Scalar(0xF704)!))), "f1")
        XCTAssertEqual(stroke(KeyEquivalent(Character(Unicode.Scalar(0xF70F)!)), "", .shift), "shift+f12")
        XCTAssertNil(stroke(.deleteForward), "no name for it in keys.toml")
        XCTAssertNil(stroke("é", "é"))
        XCTAssertEqual(KeyStroke(KeyPressed(key: "d", modifiers: .command))?.symbol, "⌘D", "shown as the menus show it")

        // UIKit's key: the named ones by code, the rest by their character with no modifiers
        func code(_ code: UIKeyboardHIDUsage, _ plain: String = "", _ flags: UIKeyModifierFlags = []) -> String? {
            KeyPressed.equivalent(code, plain: plain).flatMap {
                KeyStroke(KeyPressed(key: $0, modifiers: KeyPressed.modifiers(flags)))?.description
            }
        }
        XCTAssertEqual(code(.keyboardUpArrow, "UIKeyInputUpArrow", [.alternate, .command]), "opt+cmd+up")
        XCTAssertEqual(code(.keyboardReturnOrEnter, "\r"), "enter")
        XCTAssertEqual(code(.keypadEnter, "\u{3}"), "enter")
        XCTAssertEqual(code(.keyboardEscape, "UIKeyInputEscape"), "escape")
        XCTAssertEqual(code(.keyboardDeleteOrBackspace, "\u{8}"), "delete")
        XCTAssertEqual(code(.keyboardF1, "UIKeyInputF1"), "f1")
        XCTAssertEqual(code(.keyboardF12, "UIKeyInputF12", .control), "ctrl+f12")
        XCTAssertEqual(code(.keyboardD, "d", .command), "cmd+d")
        XCTAssertEqual(code(.keyboardD, "D", [.shift, .command]), "shift+cmd+d")
        XCTAssertEqual(code(.keyboardEqualSign, "+", .shift), "shift+=")
        XCTAssertEqual(code(.keyboardEqualSign, "=", [.control, .command]), "ctrl+cmd+=")
        XCTAssertNil(code(.keyboardLeftShift), "a modifier on its own")
    }

    /// The page's own keys, the Mac's, while nothing's being recorded; keys with ⌘, ⌥ or ⌃ go on to the menus.
    func testTheKeysPagesOwnKeys() {
        func command(_ key: KeyEquivalent, _ characters: String = "", _ modifiers: EventModifiers = []) -> KeySettings.Command? {
            KeySettings.command(KeyPressed(key: key, characters: characters, modifiers: modifiers))
        }
        XCTAssertEqual(command(.downArrow), .move(1))
        XCTAssertEqual(command(.upArrow), .move(-1))
        XCTAssertEqual(command(.return, "\r"), .record)
        XCTAssertEqual(command("+", "+", .shift), .add)
        XCTAssertEqual(command("=", "+", .shift), .add)
        XCTAssertEqual(command(.delete), .noKeys)
        XCTAssertEqual(command(.deleteForward), .noKeys)
        XCTAssertEqual(command("d", "d"), .defaults)
        XCTAssertEqual(command("D", "D", .shift), .defaults)
        XCTAssertNil(command("d", "d", .command), "⌘D is Split Right's")
        XCTAssertNil(command(.downArrow, "", [.option, .command]))
        XCTAssertNil(command("=", "=", [.shift, .command]))
        XCTAssertNil(command("j", "j"))
        XCTAssertNil(command(.escape), "Esc only stops recording")
    }

    /// Recording on the iPad takes one press; in place of the keys, it keeps the Mac's sequences after it.
    func testRecordingOnTheIPad() throws {
        let split = try XCTUnwrap(Keys.shared.action("panels.split_right"))
        let cmdE = try XCTUnwrap(KeyTrigger("cmd+e")), macs = try XCTUnwrap(KeyTrigger("ctrl+w>v"))
        let press = { (key: KeyEquivalent, modifiers: EventModifiers) in KeyStroke(KeyPressed(key: key, modifiers: modifiers)) }
        XCTAssertEqual(KeyRecord.pressed(press("e", .command), after: [], for: split), .more(cmdE.steps))
        XCTAssertEqual(KeyRecord.pressed(press(.escape, []), after: [], for: split), .stop)
        guard case .keep = KeyRecord.pressed(press("j", []), after: [], for: split) else { return XCTFail("on its own it types") }
        guard case .keep = KeyRecord.pressed(press(.deleteForward, []), after: [], for: split) else { return XCTFail("not a key") }

        XCTAssertEqual(KeySettings.keys(cmdE, adding: false, to: split.defaults), .save([cmdE, macs]))
        XCTAssertEqual(KeySettings.keys(cmdE, adding: true, to: split.defaults), .save(split.defaults + [cmdE]))
        XCTAssertEqual(KeySettings.keys(cmdE, adding: false, to: []), .save([cmdE]))
        XCTAssertEqual(KeySettings.keys(cmdE, adding: true, to: [cmdE]), .save([cmdE]))
        let four = ["ctrl+w>a", "ctrl+w>b", "ctrl+w>c", "ctrl+w>d"].compactMap { KeyTrigger($0) }
        guard case .keep = KeySettings.keys(cmdE, adding: false, to: four) else { return XCTFail("four at most, none dropped") }
    }

    /// Renders of the iPad's page (KEYS_RENDER_DIR, as TEST_RUNNER_KEYS_RENDER_DIR): light and dark with one
    /// action changed and one focused, then one recording with a press it can't take and a clash under another.
    func testRenderTheIPadsKeysPage() async throws {
        guard let path = ProcessInfo.processInfo.environment["KEYS_RENDER_DIR"] else { throw XCTSkip("KEYS_RENDER_DIR not set") }
        let dir = URL(fileURLWithPath: path)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let model = AppModel()
        model.config = AppConfig(version: 1, values: ["app.keys.panels.even": .array([.string("opt+cmd+=")])])
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.windowLevel = .alert + 1
        window.makeKeyAndVisible()
        defer { window.isHidden = true }

        func shoot(_ name: String, _ page: KeySettings) async throws {
            for style in [UIUserInterfaceStyle.light, .dark] {
                window.overrideUserInterfaceStyle = style
                window.rootViewController = UIHostingController(rootView: NavigationStack {
                    Form { page }.navigationTitle("Keys")
                }.environment(model))
                try await Task.sleep(for: .seconds(1.2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                let url = dir.appendingPathComponent("\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        try await shoot("ipad-keys", KeySettings(recording: nil, selected: "panels.split_down"))
        try await shoot("ipad-keys-recording", KeySettings(
            recording: "panels.split_down", hint: "Start it with ⌘, ⌥ or ⌃, or an F key: on its own it types",
            problems: ["panels.reopen": "shift+cmd+n would be the key of both new.dm and panels.reopen: a key does one thing, "
                       + "so give one of them another (both can change at once)"]))
    }
    #endif

    // MARK: following your settings

    /// A menu item's key is read from Keys.shared, which follows the app's settings as they come in.
    func testAMenuKeyFollowsAConfigChange() throws {
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
        XCTAssertEqual(Keys.shared.shortcut("panels.new")?.key, KeyEquivalent("d"))
        model.adoptConfig(config(["app.keys.panels.new": .array([.string("ctrl+cmd+e")])], version: 7))
        let changed = try XCTUnwrap(Keys.shared.shortcut("panels.new"))
        XCTAssertEqual(changed.key, KeyEquivalent("e"))
        XCTAssertEqual(changed.modifiers, [.control, .command])
        // config.updated from another device that put it back: core fills in no defaults, so the key's gone
        model.adoptConfig(config([:], version: 8))
        XCTAssertEqual(Keys.shared.shortcut("panels.new")?.key, KeyEquivalent("d"))
        XCTAssertTrue(Keys.shared.isDefault("panels.new"))
        // and a list that's its defaults is its defaults too
        model.adoptConfig(config(["app.keys.panels.new": .array([.string("cmd+d")])], version: 9))
        XCTAssertTrue(Keys.shared.isDefault("panels.new"))
        #if os(iOS)
        XCTAssertEqual(TileKeys.extra(Keys.shared).map { "\($0.id) \($0.key)" }, [],
                       "by default each one-press key is a menu item's; the iPad has no sequences")
        model.adoptConfig(config(["app.keys.panels.even": .array([.string("ctrl+w>="), .string("opt+cmd+="), .string("ctrl+cmd+=")])],
                                 version: 10))
        XCTAssertEqual(Keys.shared.shortcut("panels.even")?.modifiers, [.option, .command], "the first one-press key")
        XCTAssertEqual(TileKeys.extra(Keys.shared).filter { $0.id == "panels.even" }.map(\.key.description), ["ctrl+cmd+="])
        #endif
    }

    /// One key does one thing: the app checks it before saving, as core did before it stored settings as they
    /// come (James, channel 649 [7053]). Each message here is what core's keybindings.clash said for the same keys.
    func testAClashAsCoreSaidIt() {
        let keys = Keys.shared
        XCTAssertNil(keys.clash([:]), "the defaults share no key")
        XCTAssertEqual(keys.clash(["app.keys.panels.split_right": .array([.string("cmd+e")]), "app.keys.new.thread": .array([.string("cmd+e")])]),
                       "cmd+e would be the key of both new.thread and panels.split_right: a key does one thing, so give one of them "
                       + "another (both can change at once)")
        XCTAssertEqual(keys.clash(["app.keys.new.thread": .array([.string("cmd+shift+n")])]),
                       "shift+cmd+n would be the key of both new.thread and new.dm: a key does one thing, so give one of them "
                       + "another (both can change at once)", "written as core keeps it")
        XCTAssertEqual(keys.clash(["app.keys.list.next": .array([.string("k")]), "app.keys.post.next": .array([.string("k")])]),
                       "k would be the key of both list.next and list.previous: a key does one thing, so give one of them "
                       + "another (both can change at once)", "a place's own keys clash")

        // one key starting another's: the longer could never be pressed
        XCTAssertEqual(keys.clash(["app.keys.list.next": .array([.string("g")])]),
                       "g for list.next and g>g for list.first would overlap: one starts the other, so the longer could never be "
                       + "pressed; give one of them another (both can change at once)")
        XCTAssertEqual(keys.clash(["app.keys.new.thread": .array([.string("ctrl+w")])]),
                       "ctrl+w for new.thread and ctrl+w>v for panels.split_right would overlap: one starts the other, so the "
                       + "longer could never be pressed; give one of them another (both can change at once)")
        XCTAssertNil(keys.clash(["app.keys.panels.split_right": .array([.string("ctrl+w>v>v")])]))

        // but for a several-panels one and one that isn't, two places', and one action's own
        XCTAssertNil(keys.clash(["app.keys.panels.zoom": .array([.string("opt+cmd+n")])]), "New Channel's, with one panel")
        XCTAssertNil(keys.clash(["app.keys.list.next": .array([.string("n")]), "app.keys.post.next": .array([.string("n")])]),
                     "the list's and a post's")
        XCTAssertNil(keys.clash(["app.keys.list.first": .array([.string("g"), .string("g>g")])]))
        XCTAssertNil(keys.clash(["app.keys.new.thread": .null, "app.keys.new.dm": .string("cmd+n")]), "not a list: its defaults")
    }

    /// Settings › Keys saves through UpdateConfig; keys that clash aren't sent, and what's wrong comes
    /// back with the keys as they were.
    func testSavingAndAClashNeverSent() async throws {
        let core: ConfigCore
        do { core = try await ConfigCore.start() } catch let error as NWError where error == .posix(.EPERM) {
            // the Mac's test host is sandboxed and can't listen; it waited for a listener that never came (loupe, 5827 [6968])
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        defer { core.stop() }
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "t"))
        model.config = config([:], version: 3)

        let said = await model.setKeys("panels.split_right", [try XCTUnwrap(KeyTrigger("cmd+e"))])
        XCTAssertNil(said)
        XCTAssertEqual(core.sent.last?["values"] as? [String: [String]], ["app.keys.panels.split_right": ["cmd+e"]])
        XCTAssertEqual(core.sent.last?["version"] as? Int, 3)
        XCTAssertEqual(Keys.shared.symbols("panels.split_right"), "⌘E")

        let clash = await model.setKeys("new.thread", [try XCTUnwrap(KeyTrigger("cmd+e"))])
        XCTAssertEqual(clash, "cmd+e would be the key of both new.thread and panels.split_right: a key does one thing, so give "
                       + "one of them another (both can change at once)")
        XCTAssertEqual(core.sent.count, 1, "nothing sent")
        XCTAssertEqual(Keys.shared.symbols("new.thread"), "⌘N", "as it was")
        XCTAssertEqual(model.config?.version, 4)
        XCTAssertNil(model.notice, "Settings › Keys shows it under the action")

        let back = await model.setKeys("panels.split_right", nil)
        XCTAssertNil(back)
        XCTAssertTrue((core.sent.last?["values"] as? [String: Any])?["app.keys.panels.split_right"] is NSNull)
        XCTAssertEqual(Keys.shared.symbols("panels.split_right"), "⌃W v")
    }

    /// A core here with an iPhone's files (docs/dev/config.md, "Per device and per group"): app.toml, then
    /// app.mobile.toml, app.work.toml and app.iphone.toml, each holding some of the settings Settings changes.
    private func layeredCore() async throws -> (ConfigCore, AppModel) {
        let core: ConfigCore
        do { core = try await ConfigCore.start() } catch let error as NWError where error == .posix(.EPERM) {
            throw XCTSkip("This test host can't listen on 127.0.0.1.")
        }
        core.seed(device: "iphone", reads: ["mobile", "work", "iphone"], layers: [
            "": [AppConfig.barKey: "always", "app.keys.panels.split_right": ["cmd+e"], "app.keys.new.thread": ["cmd+y"]],
            "mobile": [AppConfig.opacityKey: 0.6, AppConfig.terminalThemeKey: "miami", AppConfig.barKey: "hidden"],
            "work": [AppConfig.onExitKey: "retry"],
            "iphone": [AppConfig.agentsKey: false, "app.keys.new.thread": ["cmd+t"]],
        ])
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "t"))
        await model.refreshConfig(force: true)
        return (core, model)
    }

    /// The app reads its own settings, each with the file it comes from, and each setter in Settings (Panes'
    /// and its looks, Keys) saves to that file, so the change is what this device sees; one at its default or
    /// from app.toml goes to every device (no `on`).
    func testEachSettingSavesToTheFileItComesFrom() async throws {
        let (core, model) = try await layeredCore()
        defer { core.stop() }
        let read = try XCTUnwrap(model.config)
        XCTAssertEqual(read.device, "iphone")
        XCTAssertEqual(read.panesBar, .hidden, "app.mobile.toml's over app.toml's")
        XCTAssertEqual(read.from[AppConfig.barKey], "app.mobile.toml")
        XCTAssertEqual(read.from["app.keys.panels.split_right"], "app.toml")
        XCTAssertEqual(Keys.shared.symbols("new.thread"), "⌘T", "app.iphone.toml's")

        // Settings › Panes: what each row sends, and the layer it goes to
        let panes: [(String, JSONValue, String?)] = [
            (AppConfig.agentsKey, .bool(true), "iphone"),
            (AppConfig.opacityKey, .number(0.8), "mobile"),
            (AppConfig.terminalThemeKey, .string("outrun"), "mobile"),
            (AppConfig.barKey, .string("always"), "mobile"),
            (AppConfig.onExitKey, .string("close"), "work"),
            (AppConfig.terminalOpacityKey, .number(0.5), nil),           // at its default
            (AppConfig.blockedKey, .array([.string("thumbs")]), nil),
        ]
        for (key, value, on) in panes {
            let said = await model.setConfig { _ in [key: value] }
            XCTAssertNil(said, key)
            XCTAssertEqual(core.sent.last?["on"] as? String, on, key)
            XCTAssertEqual(model.config?.values[key], value, "\(key): this device has it now")
        }
        XCTAssertEqual(model.config?.from[AppConfig.terminalOpacityKey], "app.toml", "one at its default went to every device")

        // Settings › Keys, its clash check on this device's keys (app.iphone.toml's ⌘T is new.channel's here)
        let split = await model.setKeys("panels.split_right", [try XCTUnwrap(KeyTrigger("cmd+e"))])   // ⌘I's project.settings
        XCTAssertNil(split)
        XCTAssertNil(core.sent.last?["on"], "app.toml's")
        let new = await model.setKeys("new.thread", [try XCTUnwrap(KeyTrigger("cmd+o"))])
        XCTAssertNil(new)
        XCTAssertEqual(core.sent.last?["on"] as? String, "iphone")
        XCTAssertEqual(Keys.shared.symbols("new.thread"), "⌘O")
        let sent = core.sent.count
        let clash = await model.setKeys("panels.split_right", [try XCTUnwrap(KeyTrigger("cmd+o"))])
        XCTAssertEqual(clash?.hasPrefix("cmd+o would be the key of both"), true, clash ?? "no clash")
        XCTAssertEqual(core.sent.count, sent, "nothing sent")

        // back to its own: off app.iphone.toml, so app.toml's shows again
        let back = await model.setKeys("new.thread", nil)
        XCTAssertNil(back)
        XCTAssertEqual(core.sent.last?["on"] as? String, "iphone")
        XCTAssertEqual(Keys.shared.symbols("new.thread"), "⌘Y")
        XCTAssertEqual(model.config?.from["app.keys.new.thread"], "app.toml")
    }

    /// A change of keys from several files goes as one PUT each, every device's first, each with the version
    /// the one before left.
    func testAChangeAcrossFilesIsOnePutEach() async throws {
        let (core, model) = try await layeredCore()
        defer { core.stop() }
        let version = try XCTUnwrap(model.config?.version)
        let said = await model.setConfig { _ in
            [AppConfig.opacityKey: .number(0.9), AppConfig.agentsKey: .bool(true), AppConfig.vimKey: .bool(true)]
        }
        XCTAssertNil(said)
        XCTAssertEqual(core.sent.map { $0["on"] as? String }, [nil, "iphone", "mobile"])
        XCTAssertEqual(core.sent.map { ($0["values"] as? [String: Any]).map { Set($0.keys) } },
                       [[AppConfig.vimKey], [AppConfig.agentsKey], [AppConfig.opacityKey]])
        XCTAssertEqual(core.sent.map { $0["version"] as? Int }, [version, version + 1, version + 2])
        XCTAssertEqual(model.config?.version, version + 3)
        XCTAssertEqual(model.config?.panesOpacity, 0.9)
        XCTAssertEqual(model.config?.composeVim, true)
    }
}

/// A core on 127.0.0.1 for GetConfig and UpdateConfig (the typed JSON): it keeps each update's body and saves it as it
/// comes on the layer it names, sending back only the keys set, as core does (James, channel 649 [7053]), as `device`
/// ends up with them, each with its file (docs/dev/config.md, "Per device and per group").
final class ConfigCore: @unchecked Sendable {
    private let listener: NWListener
    private let lock = NSLock()
    private var bodies: [[String: Any]] = []
    /// each layer's keys, by its `on` ("" for app.toml's)
    private var layers: [String: [String: Any]] = [:]
    /// the layers the asking device reads after app.toml, a later one winning: its kind's group, its groups, itself
    private var reads: [String] = []
    private var device: String?
    private var version = 3

    /// The asking device: its name, the layers it reads after app.toml's and what each holds ("" for app.toml).
    func seed(device: String, reads: [String], layers: [String: [String: Any]]) {
        lock.withLock {
            self.device = device
            self.reads = reads
            self.layers = layers
        }
    }

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var sent: [[String: Any]] { lock.withLock { bodies } }

    private init() throws {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)    // MB-788
        listener = try NWListener(using: parameters)
    }

    static func start() async throws -> ConfigCore {
        let core = try ConfigCore()
        core.listener.newConnectionHandler = { [core] c in
            c.start(queue: .global())
            core.read(c, Data())
        }
        let ready = AsyncThrowingStream<Void, Error> { go in
            core.listener.stateUpdateHandler = { state in
                switch state {
                case .ready: go.yield(); go.finish()
                case .failed(let error), .waiting(let error): go.finish(throwing: error)
                case .cancelled: go.finish(throwing: CancellationError())
                default: break
                }
            }
        }
        core.listener.start(queue: .global())
        do {
            for try await _ in ready { break }
        } catch {
            core.stop()
            throw error
        }
        return core
    }

    func stop() { listener.cancel() }

    private func read(_ c: NWConnection, _ got: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { [self] data, _, finished, error in
            let all = got + (data ?? Data())
            guard let head = all.range(of: Data("\r\n\r\n".utf8)) else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let headers = String(decoding: all[..<head.lowerBound], as: UTF8.self).lowercased()
            let length = headers.split(separator: "\r\n").first { $0.hasPrefix("content-length:") }
                .flatMap { Int($0.dropFirst("content-length:".count).trimmingCharacters(in: .whitespaces)) } ?? 0
            let body = all[head.upperBound...]
            guard body.count >= length else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let json = (try? JSONSerialization.data(withJSONObject: answer(Data(body.prefix(length)), get: headers.hasPrefix("get ")))) ?? Data()
            var reply = Data(("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"
                              + "Content-Length: \(json.count)\r\nConnection: close\r\n\r\n").utf8)
            reply.append(json)
            c.send(content: reply, completion: .contentProcessed { _ in c.cancel() })
        }
    }

    /// `get`: GET's answer, nothing changed
    private func answer(_ body: Data, get: Bool) -> [String: Any] {
        lock.withLock {
            if !get {
                let request = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any] ?? [:]
                bodies.append(request)
                let change = request["values"] as? [String: Any] ?? [:]
                let on = request["on"] as? String ?? ""
                for (k, v) in change { layers[on, default: [:]][k] = v is NSNull ? nil : v }
                version += 1
            }
            var values: [String: Any] = [:], from: [String: String] = [:]
            for layer in [""] + reads {
                for (k, v) in layers[layer] ?? [:] {
                    values[k] = v
                    from[k] = layer.isEmpty ? "app.toml" : "app.\(layer).toml"
                }
            }
            var config: [String: Any] = ["version": version, "values": values, "sources": from]
            if let device { config["device"] = ["name": device] }
            return ["config": config, "linked": [String: Any]()]
        }
    }
}
