import Foundation
import Observation
import SwiftUI

/// What the sidebar shows as selected.
enum SidebarItem: Hashable {
    case today
    case needsYou
    case inbox
    case usage
    case machines
    case channel(Int)
    case project(String)        // a project's board, by key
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
    var search = ""
    /// The reply box should take the keys (Return or a click in a list). Opening a thread doesn't
    /// do it by itself, so ↑↓ keep moving through the list.
    var replyFocus = false
    /// The list beside the thread should take the keys back (Esc in the reply box).
    var listFocus = false
    /// The open thread's posts should take the keys, the newest selected (⇧Tab in the reply box,
    /// → in the list, ⌥⌘↑): PostKeys.swift.
    var postsFocus = false
    /// The thread a post is in (MainWindow sets it): a link to a post opens that thread at it, since
    /// core takes a thread's id for a thread.
    @ObservationIgnored var threadOf: ((Int) async -> Int?)?

    /// Something from outside (a link, a notification, a search result): go there.
    func open(_ route: Route) {
        switch route {
        case .channel(let id, let focus):
            sidebar = .channel(id)
            if let focus { show(thread: focus) } else { thread = nil; detailPath = [] }
        case .thread(let id, let focus):
            show(thread: id, focus: focus)
        case .asset, .message, .profile, .doc:
            detailPath.append(route)
        case .project(let key):
            sidebar = .project(key)
        case .item(let id):
            item = id
        case .myWork:
            break
        case .folder, .requests:
            break
        }
    }

    func show(thread id: Int, focus: Int? = nil) {
        if thread != id { detailPath = [] }
        thread = id
        self.focus = focus
    }

    /// messageboard://… links: files, threads and channels open here; anything else isn't ours.
    func handle(_ url: URL) -> Bool {
        if let page = Docs.page(for: url) {              // our docs, rendered in the app
            open(.doc(page))
            return true
        }
        guard var route = AppModel.route(for: url) else { return false }
        // messageboard://asset/12?thread=40: step through the thread's files from there
        if case .asset(let id, let seek, let version, nil) = route,
           let thread = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?
               .first(where: { $0.name == "thread" })?.value.flatMap(Int.init) {
            route = .asset(id, seek: seek, version: version, thread: thread)
        }
        if case .thread(let id, let focus) = route, focus == id, let threadOf {
            Task { open(.thread(await threadOf(id) ?? id, focus: id)) }
            return true
        }
        open(route)
        return true
    }
}
