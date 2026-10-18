import AppKit
import GhosttyTerminal
import Foundation
import Observation
import SwiftUI

/// What the sidebar shows as selected, open in the middle column (Inbox, Needs you, Machines, Telemetry and Extensions
/// open as panels: James, thread 5179 [12954]).
enum SidebarItem: Hashable {
    case today
    case channel(Int)
    case project(String)        // a project's board, by key
    case roadmap                // every project's plan, the Gantt view zoomed out (MB-81)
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
    /// the card open beside a project's board (its item's id)
    var item: String?
    /// a post to scroll to and highlight in the open thread
    var focus: Int?
    var detailPath: [Route] = []
    /// Pages open above threads, by thread (James, 1018 [2376]): a Spacesheep page or one of our
    /// docs, with the talk about it below (PageSplit). Each thread keeps its own until it's closed.
    var pages: [Int: OpenPage] = [:]
    /// The open thread's page fills the window; its bar brings the thread back.
    var pageFull = false
    var search = ""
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
    /// The sidebar or the thread list while it has the keys; nil while neither has (a panel, or nothing).
    /// ⌥⌘← → go on from where they are (BoardSplitView).
    @ObservationIgnored private(set) var keysIn: WindowPart?

    /// The sidebar or the list got the keys, or lost them.
    func keys(in part: WindowPart, _ has: Bool) {
        if has { keysIn = part } else if keysIn == part { keysIn = nil }
    }
    /// The open thread's posts should take the keys, the newest selected (⇧Tab in the reply box,
    /// → in the list, ⌥⌘↑): PostKeys.swift.
    var postsFocus = false
    /// The thread a post is in (the app sets it to AppModel.threadOfPost): a link to a post opens that
    /// thread at it, since core takes a thread's id for a thread. Unset, a post's number opened as a thread
    /// that isn't there (thread 1018 [8900]).
    @ObservationIgnored var threadOf: ((Int) async -> Int?)?
    /// A terminal's link followed (`pointman://terminal/term_42`, a Needs you record's button; the app sets it):
    /// the terminal where this app has it, else why it can't.
    @ObservationIgnored var terminalLink: ((String) -> Void)?
    /// A workspace's link followed (`pointman://workspace/<name>`, the console's Open; the app sets it): this app
    /// signed in to that workspace (AppModel.openWorkspace).
    @ObservationIgnored var workspaceLink: ((WorkspaceLink) -> Void)?
    /// The engagement log (the app sets it): a thread or a task a link opens was opened from a link.
    @ObservationIgnored weak var engagements: Engagements?

    /// Something from outside (a link, a notification, a search result): go there.
    func open(_ route: Route) {
        switch route {
        case .channel(let id, let focus):
            sidebar = .channel(id)
            if let focus { show(thread: focus) } else { thread = nil; detailPath = [] }
        case .thread(let id, let focus):
            show(thread: id, focus: focus)
        case .side(let thread, let root):               // its thread at the root, the side thread beside it
            show(thread: thread, focus: root)
            NotificationCenter.default.post(name: .openSideThread, object: SideRef(thread: thread, root: root))
        case .asset, .message, .profile, .doc:
            detailPath.append(route)
        case .project(let key):
            sidebar = .project(key)
        case .roadmap:
            sidebar = .roadmap
        case .item(let id):
            // beside its project's board when one's open, else over the thread (a task ref in a post)
            if case .project? = sidebar { item = id } else if sidebar == .roadmap { item = id } else { detailPath.append(route) }
        case .myWork:
            break
        case .folder, .requests:
            break
        }
    }

    func show(thread id: Int, focus: Int? = nil) {
        // a click on a thread not on screen yet: its PERF line runs from here (MB-307)
        if !panels.tree.leaves.contains(where: { $0.content?.thread == id }) {
            Perf.start("thread-\(id)")
            Requests.shared.clicked("thread \(id)")
        }
        if thread != id { detailPath = []; pageFull = false }
        thread = id
        self.focus = focus
    }

    /// A page opened on its own (where there's no thread to put it beside) showing this link goes: a
    /// sign-in's page, once its value is stored.
    func closeDoc(_ link: String) {
        detailPath.removeAll { if case .doc(let url) = $0 { return url.absoluteString == link } else { return false } }
    }

    /// A page from a link: in a panel beside the open thread (649 [4330]), or on its own where
    /// there's no thread (Today, a project's card) or something's open over the thread (a file).
    func openPage(_ url: URL) {
        guard let thread, detailPath.isEmpty, !onBoard else { open(.doc(url)); return }
        withAnimation(.snappy(duration: 0.2)) { panels.openPage(url, from: thread) }
    }

    /// A link an extension's pane opens: in a panel beside the open thread. False where there's no
    /// thread to put it beside: the link opens as before.
    func openPane(_ request: PaneRequest) -> Bool {
        guard let thread, detailPath.isEmpty, !onBoard else { return false }
        withAnimation(.snappy(duration: 0.2)) { panels.openPane(request, from: thread) }
        return true
    }

    /// Inbox, Needs you, Machines or Telemetry (James, thread 5179 [12954]): the panel showing it brought forward, else
    /// one where there's room, with the keys. Over a project's board, where no panels show, Today comes back with them.
    func openList(_ list: PanelList) {
        showPanels()
        withAnimation(.snappy(duration: 0.2)) { panels.openList(list) }
        Task { try? await Task.sleep(for: .milliseconds(300)); enterPanel() }   // once it's drawn
    }

    /// The extensions manager's panel (⇧⌘X, Extensions in the sidebar), the one there is or a new one where there's room,
    /// typing into its search.
    func openExtensions() {
        showPanels()
        withAnimation(.snappy(duration: 0.2)) { panels.openExtensions(nil) }
        Task { try? await Task.sleep(for: .milliseconds(300)); extensionsSearch = true }
    }

    /// The panels on screen: a project's board and a page filling the window hide them.
    private func showPanels() {
        if onBoard { sidebar = .today }
        pageFull = false
    }

    func closePage(_ thread: Int) {
        pages[thread] = nil
        pageFull = false
    }

    /// The open thread's page is filling the window (BoardSplitView hides the other columns).
    var pageFills: Bool { pageFull && !onBoard && thread.flatMap { pages[$0] } != nil }

    /// a project's board is in the middle, and the card beside it holds its own thread
    private var onBoard: Bool {
        if case .project? = sidebar { return true }
        return sidebar == .roadmap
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
        if case .thread(let id, let focus) = route, focus == id {      // a post: its thread first, never its number
            Task {
                guard let thread = await threadOf?(id) else { return }
                engagements?.note(.thread(thread), .link)
                open(.thread(thread, focus: id))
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
    /// newest selected); a terminal's lines; a page takes them itself. None stay with the panel you left.
    @MainActor func enterPanel(typing: Bool = false) {
        PanelKeys.window?.makeFirstResponder(nil)
        guard let content = panels.focusedPanel?.content else { return }
        switch content.kind {
        case .thread where detailPath.isEmpty:
            if let t = content.thread, thread != t { show(thread: t) }     // its views take the keys for nav.thread
            if typing { replyFocus = true } else { postsFocus = true }
        case .terminal: if let id = content.session.flatMap(UUID.init(uuidString:)) { MacTerminalViewCache.focus(id) }
        case .inbox where [.inbox, .needsYou].contains(content.shownList): panelListFocus = true   // the lists with keys
        default: break
        }
    }
}
