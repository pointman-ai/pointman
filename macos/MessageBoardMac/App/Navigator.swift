import AppKit
import GhosttyTerminal
import Foundation
import Observation
import SwiftUI

/// What the sidebar shows as selected, open in the middle column (Inbox, Needs you, Machines, Telemetry and Extensions
/// open as panels: James, thread 5179 [12954]; a project's board and the Roadmap too: 2141 [15646], [16126]; Pinned
/// and Workflows too: MB-624, FLOW-6).
enum SidebarItem: Hashable {
    case today
    case channel(Int)
}

/// The main window's parts that say when they have the keys (Navigator.keysIn).
enum WindowPart {
    case sidebar, list
}

/// A file opened in a window of its own.
struct FileWindow: Codable, Hashable {
    let asset: Int
    var version: Int? = nil
    var thread: Int? = nil
    var seek: Double? = nil
}

/// Where the main window is: the sidebar's selection, the thread open in the middle column's
/// place, and anything pushed on top of that thread (a file, every file of a post).
/// The phone keeps a stack per tab in AppModel.paths; the Mac's three columns live here.
@MainActor
@Observable
final class Navigator {
    var sidebar: SidebarItem? = .today
    var thread: Int?
    /// the post the open thread opens at, when a jump opened it (PostJump; the thread on screen takes a jump from PostJumps)
    var focus: Int?
    /// Each reply box's form while it's open (`/github add`, `/secrets add`), with what's typed in it and its sign-in: here,
    /// not in the box, since a sign-in's page re-places the thread's panel and the box is made again (James, thread 17421
    /// [18748]; EXT-64). By box, so a side thread's form isn't its thread's too (James, [19051]; EXT-68). In memory only,
    /// never saved. Storing, Cancel or Esc closes the form and forgets it.
    private(set) var secretForms: [ReplyBox: KeptSecretForm] = [:]

    /// A reply box: a thread's, or the one of its side thread on the post `root`.
    struct ReplyBox: Hashable {
        let thread: Int
        var root: Int? = nil
    }

    /// The form in a reply box, as its binding: another form keeps nothing of the last one.
    func secretForm(_ box: ReplyBox) -> Binding<SecretDraft?> {
        Binding { self.secretForms[box]?.draft } set: { new in
            if let new, let kept = self.secretForms[box], kept.draft.id == new.id { kept.draft = new }
            else { self.secretForms[box] = new.map(KeptSecretForm.init) }
        }
    }
    var search = ""
    /// a machine a link asked for (pointman://machine/<name>): the Machines panel scrolls to it, then lets it go
    var machineShown: String?
    /// the thread pane's panels (Tiles, Panels.swift): `thread` is the focused panel's
    let panels = Panels()
    /// the tiles kept as your layout in core (Panels/LayoutSync.swift), made once the model's there
    @ObservationIgnored private(set) var layoutSync: LayoutSync?

    func layoutSync(_ model: AppModel) -> LayoutSync {
        if let layoutSync { return layoutSync }
        let made = LayoutSync(panels: panels, model: model)
        layoutSync = made
        return made
    }
    /// The reply box should take the keys (Return or a click in a list). Opening a thread doesn't
    /// do it by itself, so ↑↓ keep moving through the list.
    var replyFocus = false { didSet { if replyFocus { replyAsks &+= 1 } } }
    /// each time the reply box is asked for, which the reply boxes follow: asked again while an ask no box took
    /// (a page panel had the keys) was still waiting, a box took nothing, and ⌥⌘R did nothing from then on
    private(set) var replyAsks = 0
    /// The list beside the thread should take the keys back (Esc in the reply box, ⌥⌘2).
    var listFocus = false
    /// The sidebar should take the keys (⌥⌘1): ↑↓ move through it, Return goes on to the list.
    var sidebarFocus = false
    /// The focused panel's list should take the keys (an Inbox panel's: the inbox, Needs you); it sets it back.
    var panelListFocus = false
    /// The focused Extensions panel's search should take the keys (⇧⌘X); it sets it back.
    var extensionsSearch = false
    /// The focused Project panel's board should take the keys (its panel entered: a project opened from the sidebar,
    /// ⌃W into it); its cards set it back.
    var boardFocus = false
    /// The task card opening next should give its Posts the keys (T on a post, MB-526); the card sets it back.
    var cardKeys = false
    /// The project row the sidebar's keys are on, live or archived: what the archive key acts on there (MB-537).
    @ObservationIgnored var sidebarProject: String?
    /// The sidebar or the thread list while it has the keys; nil while neither has (a panel, or nothing).
    /// ⌥⌘← → go on from where they are (BoardSplitView).
    /// Observed: the panels' mark follows it (a panel is marked only while neither of these has the keys; PanelEdge).
    private(set) var keysIn: WindowPart?

    /// The sidebar or the list got the keys, or lost them.
    func keys(in part: WindowPart, _ has: Bool) {
        if has { keysIn = part } else if keysIn == part { keysIn = nil }
    }
    /// The keys are in a panel (clicked, or moved into): neither the sidebar nor the list has them, at once, not when
    /// SwiftUI's focus catches up, so one mark shows on every move (MB-736).
    func keysLeaveParts() { if keysIn != nil { keysIn = nil } }
    /// The open thread's posts should take the keys, the newest selected (⇧Tab in the reply box,
    /// → in the list, ⌥⌘↑): PostKeys.swift.
    var postsFocus = false
    /// Where a post is, in a thread or not (the app sets it to AppModel.place): a link to a post jumps there, since core
    /// takes a thread's id for a thread and the post can be in a side thread. Unset, a post's number opened as a thread
    /// that isn't there (thread 1018 [8900]).
    @ObservationIgnored var placeOf: ((_ post: Int, _ thread: Int?) async -> PostJump?)?
    /// A terminal's link followed (`pointman://terminal/term_42`, a Needs you record's button; the app sets it):
    /// the terminal where this app has it, else why it can't.
    @ObservationIgnored var terminalLink: ((String) -> Void)?
    /// A workspace's link followed (`pointman://workspace/<name>`, the console's Open; the app sets it): this app
    /// signed in to that workspace (AppModel.openWorkspace).
    @ObservationIgnored var workspaceLink: ((WorkspaceLink) -> Void)?
    /// The engagement log (the app sets it): a thread or a task a link opens was opened from a link.
    @ObservationIgnored weak var engagements: Engagements?
    /// the app (it sets it): a link to a run, a call, a job… asks core where it lives (AppModel.follow), an extension's
    /// page is by its publisher, a project's link carries its filter
    @ObservationIgnored weak var model: AppModel?

    /// Something from outside (a link, a notification, a search result): go there.
    func open(_ route: Route) {
        switch route {
        case .channel(let id, let focus):
            sidebar = .channel(id)
            if let focus { show(thread: focus) } else { thread = nil }
        case .thread(let id, let focus):
            show(thread: id, focus: focus)
        case .side(let thread, let root):               // its thread at the root, the side thread beside it
            show(thread: thread, focus: root)
            NotificationCenter.default.post(name: .openSideThread, object: SideRef(thread: thread, root: root))
        case .asset(let id, let seek, let version, let thread):    // none fills the window: each is a panel (MB-737)
            showInPanel(PanelContent(kind: .file, thread: thread, asset: id, version: version, seek: seek))
        case .message(let id):
            showInPanel(.attachments(of: id))
        case .profile(let handle):
            showInPanel(.profile(handle))
        case .doc(let url):
            openPage(url)
        case .project(let key, let filter):
            model?.ask(filter: filter, project: key)
            show(project: key)
        case .roadmap:
            showRoadmap()
        case .item(let id):                             // a task ref in a post: its card in a panel beside the thread
            showInPanel(.item(id))
        case .myWork:
            break
        case .machine(let name):                        // the Machines panel, at its machine (MB-610, MB-660)
            machineShown = name
            withAnimation(.snappy(duration: 0.2)) { panels.openList(.machines) }
        case .ext(let id):                              // the extensions manager, on its page (MB-660)
            withAnimation(.snappy(duration: 0.2)) { panels.openExtensions(model?.extensionPage(id) ?? "pointman-ai/\(id)") }
        case .needs:
            openList(.needsYou)
        case .terminal(let id):
            terminalLink?(id)
        case .run, .pane, .call, .job, .approval, .secret:   // where it lives, once core says (AppModel.follow)
            _ = model?.follow(route) { [weak self] in self?.open($0) }
        case .workflow(let workflow, let run):          // the Workflows panel, its editor on it; a run on its Log (MB-657)
            WorkflowStates.shared.asked = .init(workflow: workflow, run: run)
            withAnimation(.snappy(duration: 0.2)) { panels.openList(.workflows) }
        case .folder, .requests:
            break
        }
    }

    /// A thread in the focused panel's place (or the panel showing it focused); at `focus`, a jump to that post. Opened by
    /// you, so it marks where it lands (ThreadOpens), the newest post or the first you hadn't seen.
    func show(thread id: Int, focus: Int? = nil) {
        if let focus { return go(PostJump(thread: id, post: focus)) }
        ThreadOpens.shared.ask(thread: id)
        place(thread: id, focus: nil)
    }

    /// The focused panel's thread as the open one (a click on its panel, a key that moved there, the panels kept from last
    /// time): as `show`, but not an open, so it marks no post unless something new came (James, thread 649 [17099]).
    func showFocused(thread id: Int) {
        place(thread: id, focus: nil)
    }

    /// A jump to a post (PostJump; James, thread 649 [14218]), as every link, Needs you, the inbox and a notification ask
    /// one: the panel showing its thread focused, or its thread opened where threads open, at the post and marked; a side
    /// thread's post with the side thread beside it, at the post. The thread on screen goes there on every ask.
    func go(_ jump: PostJump) {
        let jump = PostJumps.shared.ask(jump)
        // from its side thread's panel to the thread itself (its root's line, ⌥⌘U, a link there): the panel showing the
        // thread, else one beside; Panels.show leaves a side thread's panel focused for its own thread
        if let inPanel = panels.focusedSide, panels.focusedPanel?.content?.root == nil, inPanel.thread == jump.thread,
           jump.root != inPanel.root {
            panels.focus(panels.focused, side: false)     // from the side half of its thread's panel: the thread's half
        } else if let side = panels.focusedPanel?.content, side.root != nil, side.thread == jump.thread, jump.root != side.root {
            if let main = panels.tree.leaves.first(where: { $0.content?.isThread(jump.thread) == true }) {
                panels.focus(main.id)
            } else {
                withAnimation(.snappy(duration: 0.2)) { panels.open(.thread(jump.thread), from: panels.focused) }
            }
        } else if thread == jump.thread {
            panels.show(thread: jump.thread)     // the panel showing it focused, as a new `thread` has PanelsView do
        }
        place(thread: jump.thread, focus: jump.inThread)
        if let root = jump.root {
            NotificationCenter.default.post(name: .openSideThread, object: SideRef(thread: jump.thread, root: root))
        }
    }

    /// A jump from a task card's Posts (MB-526): the card gives way to the thread. Its panel closes first (MB-737), so the
    /// thread opens where the card's panel hands the focus, as the page over the thread once did; a card on a project's
    /// board stays on its board. The thread goes in that panel here, with the close: left to PanelsView, the focus handed
    /// to the panel the card came from was seen with that panel's thread still in it, and put it back over the jump's
    /// (the keys-smoke's Return on a card's Posts stayed in thread 120).
    func go(fromCard jump: PostJump) {
        if panels.focusedPanel?.content?.kind == .item {
            withAnimation(.snappy(duration: 0.2)) { panels.close() }
            panels.show(thread: jump.thread)
        }
        go(jump)
    }

    /// The focused side thread's post, in its thread (its root's line, keys.toml's thread.side_root): a jump there.
    @discardableResult func goToSideRoot() -> Bool {
        guard let side = panels.focusedSide else { return false }
        go(PostJump(thread: side.thread, post: side.root))
        return true
    }

    private func place(thread id: Int, focus: Int?) {
        // a click on a thread not on screen yet: its PERF line runs from here (MB-307)
        if !panels.tree.leaves.contains(where: { $0.content?.thread == id }) {
            Perf.start("thread-\(id)")
            Requests.shared.clicked("thread \(id)")
        }
        thread = id
        self.focus = focus
    }

    /// A profile, a file, a post's files or a task's card (MB-737): the panel already showing it, else a new one beside the one
    /// with the keys, which takes the focus. Its views take the keys themselves (a card's Posts after T); enterPanel would
    /// clear the first responder they've just taken.
    func showInPanel(_ content: PanelContent) {
        withAnimation(.snappy(duration: 0.2)) { panels.show(content) }
    }

    /// A page from a link: in a panel beside the open thread (649 [4330]), or beside the panel with the keys where
    /// there's no thread (Today, a project's card).
    func openPage(_ url: URL) {
        withAnimation(.snappy(duration: 0.2)) { panels.openPage(url, from: thread) }
    }

    /// A link an extension's pane opens: in a panel beside the open thread. False where there's no
    /// thread to put it beside: the link opens as before.
    func openPane(_ request: PaneRequest) -> Bool {
        guard let thread else { return false }
        withAnimation(.snappy(duration: 0.2)) { panels.openPane(request, from: thread) }
        return true
    }

    /// A project's board (the sidebar; James, thread 2141 [15646]): its panel, placed as a thread picked in the list is,
    /// with the keys on its cards.
    func show(project key: String) { show(board: .project(key)) }

    /// The Roadmap (the sidebar; James, thread 2141 [16126]): a Project panel on every project's plan, placed as a
    /// project's board is.
    func showRoadmap() { show(board: .roadmap) }

    /// A board's panel, placed as a thread picked in the list is (Panels.show(board:)), the keys in it once it's drawn.
    /// A thread it takes the place of is no longer the open one.
    private func show(board content: PanelContent) {
        withAnimation(.snappy(duration: 0.2)) { panels.show(board: content) }
        if let thread, !panels.tree.leaves.contains(where: { $0.content?.isThread(thread) == true }) { self.thread = nil }
        Task { try? await Task.sleep(for: .milliseconds(300)); enterPanel() }   // once it's drawn
    }

    /// Inbox, Needs you, Machines or Telemetry (James, thread 5179 [12954]): the panel showing it brought forward, else
    /// one where there's room, with the keys.
    func openList(_ list: PanelList) {
        withAnimation(.snappy(duration: 0.2)) { panels.openList(list) }
        Task { try? await Task.sleep(for: .milliseconds(300)); enterPanel() }   // once it's drawn
    }

    /// The extensions manager's panel (⇧⌘X, Extensions in the sidebar), the one there is or a new one where there's room,
    /// typing into its search.
    func openExtensions() {
        withAnimation(.snappy(duration: 0.2)) { panels.openExtensions(nil) }
        Task { try? await Task.sleep(for: .milliseconds(300)); extensionsSearch = true }
    }

    /// messageboard://… links: files, threads and channels open here. Web links too unless they open in your
    /// browser (`links`, app.links.open; James, thread 5404 [7152]): our docs' pages, a link an extension's
    /// pane opens in that pane, any other https page (GitHub's too) in a page panel. Anything else isn't ours.
    func handle(_ url: URL, links: AppConfig.LinksOpen = .pane) -> Bool {
        if BrowserSignIn.shared.take(url) { return true }   // pointman://auth/callback: back from signing in in the browser
        let scheme = url.scheme?.lowercased()
        if scheme == "http" || scheme == "https", links == .browser { return false }
        if AccountsConfig.browserOnly(url) { return false }  // the console: in the browser, where its sign-in is
        if SettingsNav.shared.open(url) { return true }  // pointman://settings/<page>[#<item>]
        if let written = LocalTimes.written(url) {       // a post's UTC time drawn in yours: as it was written (MB-690)
            model?.notice = written
            return true
        }
        if let id = AppModel.terminalID(in: url) {       // pointman://terminal/term_42
            terminalLink?(id)
            return true
        }
        if let link = WorkspaceLink(url) {               // pointman://workspace/<name>
            workspaceLink?(link)
            return true
        }
        if let link = Marketplace.Link(url) {            // pointman://extensions[/<publisher>/<id>]: the manager
            withAnimation(.snappy(duration: 0.2)) { panels.openExtensions(link.page) }
            return true
        }
        if PinnedLink.matches(url) {                     // pointman://pinned: your pins, in their panel (MB-624)
            openList(.pinned)
            return true
        }
        if let page = Docs.page(for: url) {              // our docs and Spacesheep's pages, in the app
            openPage(page)
            return true
        }
        if let request = ExtensionPanes.request(for: url), openPane(request) { return true }       // an extension's pane
        guard var route = AppModel.route(for: url) else {
            guard scheme == "https" else { return false }
            openPage(url)                                // any other page, beside the thread
            return true
        }
        // messageboard://asset/12?thread=40: step through the thread's files from there
        if case .asset(let id, let seek, let version, nil) = route,
           let thread = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?
               .first(where: { $0.name == "thread" })?.value.flatMap(Int.init) {
            route = .asset(id, seek: seek, version: version, thread: thread)
        }
        if case .thread(let id, let focus?) = route {     // a post: where it is first (a side thread?), never its number
            Task {
                guard let jump = await placeOf?(focus, focus == id ? nil : id) else { return }
                engagements?.note(.thread(jump.thread), .link)
                go(jump)
            }
            return true
        }
        engagements?.note(route, .link)
        open(route)
        return true
    }
}

extension Navigator {
    /// A terminal of this app's shown, by its link (AppModel.showTerminal).
    func show(terminal id: String, in model: AppModel) {
        model.showTerminal(id) { session in
            show(terminal: session)
            return true
        }
    }

    /// A terminal shown (its link, Show Terminal): the panel holding it focused, with its keys. Every terminal is
    /// a panel's, as there's no pane for one on the window's right (James, 5179 [10123]), so one in none gets one.
    func show(terminal session: TerminalSession) {
        let id = session.id.uuidString
        if let panel = panels.tree.leaves.first(where: { $0.content?.session == id }) {
            panels.focus(panel.id)
        } else {
            panels.placeTerminal(id)
        }
        enterPanel()
    }

    /// Whether the keys are in something you type into: a reply box, a terminal.
    @MainActor static var typing: Bool {
        let responder = PanelKeys.window?.firstResponder
        return (responder as? NSTextView)?.isEditable == true || responder is AppTerminalView
    }

    /// The keys into the focused panel, after a key moved the focus there, so what you type goes where the
    /// outline is (James, thread 1018 [7147]): a thread's reply box if you were `typing`, else its posts (the
    /// newest selected); a terminal's lines; a project's cards; a page takes them itself. None stay with the panel you left.
    @MainActor func enterPanel(typing: Bool = false) {
        keysLeaveParts()
        PanelKeys.window?.makeFirstResponder(nil)
        boardFocus = false                                          // a board's ask its panel left before it was drawn
        guard let content = panels.focusedPanel?.content else { return }
        switch content.kind {
        case .thread:
            if let t = content.thread, thread != t { showFocused(thread: t) }     // its views take the keys for nav.thread
            if typing { replyFocus = true } else { postsFocus = true }
        case .terminal: if let id = content.session.flatMap(UUID.init(uuidString:)) { MacTerminalViewCache.focus(id) }
        case .inbox where [.inbox, .needsYou, .pinned, .workflows].contains(content.shownList): panelListFocus = true   // with keys
        case .project: boardFocus = true                            // its board's cards
        default: break
        }
    }
}
