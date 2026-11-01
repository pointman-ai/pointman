import SwiftUI
import WebKit

// What each of keys.toml's actions does on the Mac (James, thread 5827 [6735]): the menus' items and the
// key monitor (PanelKeys) both do it from here, so every key of an action does the same, its first from
// its menu item and the rest from the monitor. A place's keys (list.*, post.*, files.*) are its view's own
// (Keys.pressed(in:)).

@MainActor
struct MacActions {
    let model: AppModel
    let nav: Navigator

    /// in the sidebar's order, your groups first (SidebarLayout): ⌘1–9 go by it
    private var channels: [Channel] { model.sidebarChannels }

    /// the terminal the keys act on: the focused panel's, else the one opened last
    var focusedTerminal: TerminalSession? {
        if let id = nav.panels.focusedPanel?.content?.session, let s = model.terminals.first(where: { $0.id.uuidString == id }) {
            return s
        }
        return model.terminal
    }

    /// the screen pane the Control key is for (EXT-60): the focused panel's, while it can control its Mac
    var focusedScreen: PaneSession? {
        guard let pane = model.shownPane(nav.panels.focusedPanel), pane.control != nil else { return nil }
        return pane
    }

    /// the board the archive key is for (MB-537): the project row the sidebar's keys are on, else the focused panel's
    /// project (not the Roadmap)
    var archiveTarget: String? {
        if nav.keysIn == .sidebar { return nav.sidebarProject }
        guard let content = nav.panels.focusedPanel?.content, content.kind == .project, content.roadmap != true else { return nil }
        return content.project
    }

    /// the agent Choose Voice… picks for (VOICE-8): the profile in the panel with the keys, an agent's (not a session's),
    /// for owners and admins
    var voiceAgent: String? {
        guard model.canEditAgents, let handle = nav.panels.focusedPanel?.content.flatMap({ $0.kind == .profile ? $0.handle : nil }),
              model.members.contains(where: { $0.handle == handle && $0.isAgent && !$0.isSession }) else { return nil }
        return handle
    }

    /// the task the task keys act on (MB-576): the focused board's selected card, or a task's card on its own in the
    /// focused panel, while it's on the board
    var keyTask: String? { model.projects.keyTask.flatMap { model.projects.items[$0] != nil ? $0 : nil } }

    /// the task whose references Open a Reference… lists (MB-610): the key task's, while a panel has the keys
    private var taskRefs: String? {
        guard nav.keysIn == nil, let task = keyTask, !model.references(of: task).isEmpty else { return nil }
        return task
    }

    /// what Open a Reference… lists otherwise (MB-660): what the place with the keys names, the sidebar's selected row,
    /// the thread list's, or the focused panel's selection, header or the page over it (RefSelection)
    var selectionRefs: RefSelection.Entry? {
        RefSelection.shared.current(in: nav.keysIn == .sidebar ? .sidebar : nav.keysIn == .list ? .list : .panel)
    }

    /// Whether it can be done now: its menu item is on, and its other keys act.
    func can(_ id: String) -> Bool {
        let panels = nav.panels
        if let n = Self.number(id, after: "go.channel_") { return n <= channels.count }
        if let n = Self.number(id, after: "panels.layout_") { return n <= panels.layouts.count }
        if Keys.shared.action(id)?.several == true, !panels.several { return false }
        switch id {
        case "new.thread", "new.channel", "new.dm", "go.jump", "today.add_todo", "today.history": return model.isPaired
        case "thread.mark_channel_read":
            if case .channel = nav.sidebar { return true }
            return false
        // the call you're in, from anywhere; else the open thread's (VOICE-16)
        case "thread.start_call": return model.callPlace?.mine != nil || nav.thread != nil
        case "go.call": return model.callPlace?.mine != nil
        case "thread.archive":                          // the open thread, once it's known whether it's archived (MB-638)
            guard let thread = nav.thread else { return false }
            return model.canArchiveThreads && model.archives.knows(thread) && !model.archives.isGoing(thread)
        case "view.terminal": return model.terminal != nil
        case "view.full_screen": return PanelKeys.window != nil
        case "terminal.take_back": return focusedTerminal?.driver != nil
        case "terminal.let_agent": return focusedTerminal?.canHandOver == true
        case "screen.control": return focusedScreen.map { $0.phase.takesInput || $0.control?.on == true } ?? false
        case "panels.reopen": return panels.canReopen
        case "thread.side_root": return panels.focusedSide != nil
        case "panels.side_out": return panels.sides.side(in: panels.focused) != nil
        case "project.settings":                        // a project's board in the focused panel (not the Roadmap)
            guard let content = panels.focusedPanel?.content, content.kind == .project, let key = content.project else { return false }
            return model.connectedProjects.project(key)?.request == nil     // core's own board: an extension's has none
        case "project.archive": return archiveTarget.map { model.canArchive($0) || model.canRestore($0) } ?? false
        case "profile.choose_voice": return voiceAgent != nil
        // the selected card on the focused board, or a task's card on its own there (MB-576)
        case "task.close_done", "task.close_not_needed", "task.close_duplicate": return keyTask.map(model.canClose) ?? false
        case "task.delete": return keyTask.map(model.canDelete) ?? false
        case "task.references":                         // a task's references (MB-610), else what has the keys names (MB-660)
            return taskRefs != nil || selectionRefs != nil
        case "task.move_project": return keyTask.map(model.canMove) ?? false                            // MB-627
        default: return id.hasPrefix("thread.") ? nav.thread != nil : true
        }
    }

    /// Does it. False when there was nothing to do, so its key goes on: ⌥⌘↑ with no panel above still
    /// selects a post.
    @discardableResult func run(_ id: String) -> Bool {
        let panels = nav.panels
        let snappy = Animation.snappy(duration: 0.2)
        if let n = Self.number(id, after: "go.channel_") {
            guard n <= channels.count else { return false }
            nav.sidebar = .channel(channels[n - 1].id)
            return true
        }
        if let n = Self.number(id, after: "panels.layout_") {
            guard n <= panels.layouts.count else { return false }
            withAnimation(snappy) { panels.use(n - 1) }
            return true
        }
        // left and right go on past the panels to the thread list and the sidebar, as Neovim's windows (MainWindow)
        if id == "panels.focus_left" || id == "panels.focus_right" {
            post(.keyAction, id)
            return true
        }
        if let d = Self.direction(id, after: "panels.focus_") {
            let typing = Navigator.typing
            guard panels.moveFocus(d) else { return false }
            nav.enterPanel(typing: typing)
            return true
        }
        if let d = Self.direction(id, after: "panels.swap_") { return withAnimation(snappy) { panels.swap(d) } }
        if let d = Self.direction(id, after: "panels.resize_") {
            withAnimation(.snappy(duration: 0.15)) { panels.resize(d) }
            return true
        }
        switch id {
        case "new.thread": post(.newThread)
        case "new.channel": post(.newChannel)
        case "new.dm": post(.newDM)
        case "thread.reply": nav.replyFocus = true
        case "thread.attach": post(.threadCommand, ThreadCommand.attach)
        case "thread.select_post": nav.postsFocus = true
        case "thread.edit_last": post(.threadCommand, ThreadCommand.editLast)
        case "thread.jump_latest": post(.threadCommand, ThreadCommand.jumpToLatest)
        case "thread.side_root": return nav.goToSideRoot()
        case "thread.copy_link": post(.threadCommand, ThreadCommand.copyLink)
        case "thread.rename": post(.threadCommand, ThreadCommand.rename)
        case "thread.stop_agent": post(.threadCommand, ThreadCommand.stopAgent)
        case "thread.status": post(.threadCommand, ThreadCommand.status)
        case "thread.mark_channel_read": post(.threadCommand, ThreadCommand.markRead)
        case "thread.archive": post(.threadCommand, ThreadCommand.archive)
        // one toggle, as Slack's huddle key: leave the call you're in, else join the open thread's, else its picker
        case "thread.start_call": CallToggle.run(thread: nav.thread, model: model) { post(.threadCommand, ThreadCommand.startCall) }
        case "go.call": model.callPlace?.open()
        case "view.refresh": Task { await model.refreshBoard(); post(.refresh) }
        case "view.force_reload":
            model.dropKept()                   // the board's screens are made again, and load as at a launch
            Task {
                await MediaCache.shared.clearImages()
                await model.refreshBoard()
                post(.refresh)
            }
        case "view.full_screen": PanelKeys.window?.toggleFullScreen(nil)
        case "view.actual_size": zoom(0)
        case "view.zoom_in": zoom(1)
        case "view.zoom_out": zoom(-1)
        case "view.terminal": if let s = model.terminal { nav.show(terminal: s) }
        case "terminal.take_back": focusedTerminal?.takeBack()
        case "terminal.let_agent": if let s = focusedTerminal { post(.letAgent, s.id.uuidString) }
        case "screen.control":                                // a screen pane's Mac: on, or the keys given back (EXT-60)
            guard let pane = focusedScreen, let control = pane.control else { return false }
            let on = !(control.on || control.asking)
            Task { await model.setControl(pane, on: on) }
        case "view.shortcuts": post(.keyMap)
        case "go.jump": post(.jump)
        case "go.inbox": nav.openList(.inbox)              // a panel (James, thread 5179 [12954])
        case "go.extensions": nav.openExtensions()         // its panel, typing into its search, in the sidebar or not
        case "go.workflows": nav.openList(.workflows)      // its panel beside the thread, with the keys (FLOW-6)
        case "go.next_unread": nextUnread(1)
        case "go.previous_unread": nextUnread(-1)
        case "go.search": post(.focusSearch)
        // Today's own: it comes to the front and does it (TodayView)
        case "today.add_todo", "today.history":
            nav.sidebar = .today
            model.todayStore.asked = id == "today.history" ? .history : .addTodo
        case "project.settings": post(.projectSettings)     // the board's own sheet (ProjectBoardView)
        case "profile.choose_voice":                        // the profile's own picker (AgentSettingsSection)
            guard let handle = voiceAgent else { return false }
            post(.chooseVoice, handle)
        case "project.archive":                             // a live board asks first; an archived one comes back
            guard let key = archiveTarget else { return false }
            if model.canRestore(key) { Task { await model.restoreProject(key) } } else { model.askArchive(key) }
        case "app.check_updates": Task { await MacUpdater.shared.check(asked: true) }   // its prompt shows each step (MB-548)
        case "task.close_done", "task.close_not_needed":
            guard let task = keyTask else { return false }
            let how: TaskClose = id == "task.close_done" ? .done : .notNeeded
            Task { await model.closeTask(task, as: how) }
        case "task.close_duplicate":
            guard let task = keyTask else { return false }
            model.askDuplicate(task)
        case "task.delete":
            guard let task = keyTask else { return false }
            model.askDelete(task)
        case "task.references":                             // Open a Reference…: its picker (MB-610, MB-660)
            if let task = taskRefs { model.askReferences(task) }
            else if let refs = selectionRefs { RefSelection.shared.asked = refs }
            else { return false }
        case "task.move_project":                           // Move to Project…: its picker (MB-627)
            guard let task = keyTask, model.canMove(task) else { return false }
            model.askMove(task)
        // the window's own parts do these (MainWindow, ThreadListView): the sidebar, where the focus is, and
        // the thread or channel next to the open one
        case "view.sidebar", "focus.sidebar", "focus.threads",
             "go.next_thread", "go.previous_thread", "go.next_channel", "go.previous_channel":
            post(.keyAction, id)
        case "panels.new": withAnimation(snappy) { panels.open(nil) }
        case "panels.split_right": withAnimation(snappy) { panels.split(.h) }
        case "panels.split_down": withAnimation(snappy) { panels.split(.v) }
        case "panels.close":                                // the panel that takes the focus takes the keys, as a focus move gives them
            let typing = Navigator.typing, was = panels.focused
            withAnimation(snappy) { panels.close() }
            if panels.focused != was { nav.enterPanel(typing: typing) }
        case "panels.reopen": withAnimation(snappy) { panels.reopen() }
        case "panels.side_out": return withAnimation(snappy) { panels.moveSideOut() }
        case "panels.zoom": withAnimation(snappy) { panels.toggleZoom() }
        case "panels.even": withAnimation(snappy) { panels.even() }
        case "panels.focus_previous", "panels.focus_next":
            let typing = Navigator.typing, was = (panels.focused, panels.focusedSide)
            panels.focusNext(forward: id == "panels.focus_next")
            if panels.focused != was.0 || panels.focusedSide != was.1 { nav.enterPanel(typing: typing) }
        case "panels.save_layout": post(.saveLayout)
        default: return false
        }
        return true
    }

    /// Actual Size (0), Zoom In (1) and Zoom Out (-1): the focused terminal's font or the focused page's zoom, each
    /// its own (James, thread 649 [8140]), a file's image, video, PDF or text while it has the focus (MediaZoom; 649
    /// [11158]), or a project's timeline's days across, else the whole app's (AppZoom).
    /// The key is spent either way, so a terminal at its biggest doesn't zoom itself with Ghostty's own ⌘=.
    private func zoom(_ by: Int) {
        let focused = PanelKeys.window?.firstResponder as? NSView
        let window = NSApp.keyWindow ?? PanelKeys.window          // a file in a window of its own too
        if let terminal = focused as? MacTerminalView {
            TerminalFonts.shared.zoom(terminal.session, by, from: CGFloat(terminal.fontSize ?? TerminalEngine.fontSize))
        } else if let web = focused?.enclosing(WKWebView.self) {
            let now = Double(web.pageZoom)
            if let next = by == 0 ? 1 : AppZoom.step(by, from: now) { web.pageZoom = next }
            if by == 0 { web.magnification = 1 }                 // and a pinch's or ⌘-scroll's undone
        } else if (window?.firstResponder as? NSTextView)?.isEditable != true, MediaZoom.zoom(by, in: window) {
            // a file's media zoomed itself
        } else if by != 0, TimelineZoom.showing > 0 {
            post(.timelineZoom, by)                // a project's timeline zooms itself, as its ⌘+ ⌘− did
        } else {
            AppZoom.zoom(by)
        }
    }

    /// In a channel, its thread list picks the thread (it has the order and the counts). Anywhere
    /// else, or with nothing new left there, the next channel with something new opens.
    private func nextUnread(_ step: Int) {
        if case .channel = nav.sidebar {
            post(.nextUnread, step)
        } else if let c = model.channels.first(where: { $0.unread > 0 }) {
            nav.sidebar = .channel(c.id)
        }
    }

    private func post(_ name: Notification.Name, _ object: Any? = nil) {
        NotificationCenter.default.post(name: name, object: object)
    }

    /// 3 for "go.channel_3" after "go.channel_"
    static func number(_ id: String, after prefix: String) -> Int? {
        id.hasPrefix(prefix) ? Int(id.dropFirst(prefix.count)) : nil
    }

    static func direction(_ id: String, after prefix: String) -> PanelDirection? {
        id.hasPrefix(prefix) ? PanelDirection(action: id) : nil
    }
}

extension Notification.Name {
    /// object: the id of an action the window's parts do (view.sidebar, focus.sidebar, focus.threads,
    /// go.next_thread, go.previous_thread, go.next_channel, go.previous_channel, panels.focus_left and
    /// panels.focus_right)
    static let keyAction = Notification.Name("mb.keyAction")
    /// object: the terminal's session id, for Let an Agent into the Terminal's picker
    static let letAgent = Notification.Name("mb.letAgent")
    /// object: 1 to zoom a project's timeline in, -1 out (TimelineZoom)
    static let timelineZoom = Notification.Name("mb.timelineZoom")
    /// the focused panel's project board opens its settings (MB-526: Auto mode)
    static let projectSettings = Notification.Name("mb.projectSettings")
}

/// How many project timelines show now (ProjectBoard): while one does, Zoom In and Out are its.
@MainActor
enum TimelineZoom {
    static var showing = 0
}

extension NSView {
    /// This view, or the nearest one around it, that's a `T`.
    func enclosing<T: NSView>(_ type: T.Type) -> T? {
        var view: NSView? = self
        while let v = view {
            if let found = v as? T { return found }
            view = v.superview
        }
        return nil
    }
}
