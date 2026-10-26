import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// A thread row's menu, everywhere one shows (MB-623; James, thread 649 [19295]: right-clicking "Bug reports" with its @2
// gave only Copy Link): a channel's threads, the Inbox (what's for you, the side threads you follow) and search results,
// on the Mac (right-click, and ⇧⌘U, ⌘↩ and ⌘⌫ on the selected row) and the iPhone and iPad (a long press).
// - Mark as Read, while it has something unread: its unread and @N go at once, and its channel's badge with them, with
//   MB-616's Undo for 5 s; then the call (AppModel.markRead).
// - Mark Complete and Dismiss, while it holds Needs-you posts of yours: all of them at once, through AppModel.needs, with
//   one Undo; and on the records whose button opens it (a blocked run in it: loupe, [19305]). An inbox row is a post: its
//   acts are that post's, as MB-616 made them.
// - Start a Call… (VOICE-16): the agents' picker, or Join the Call while it has one, or Leave the Call you're in.
// - Open … for each thing the row names besides its thread (MB-660): who wrote its last post, its channel, the tasks and
//   links in its text: the row's tap opens the thread, so its menu opens the rest.
// - Copy Link, last.
// A channel's sidebar row has Mark Channel Read (ChannelReadItem), as the Thread menu's thread.mark_channel_read.

/// What Mark as Read is on.
enum ReadTarget: Hashable, Sendable {
    /// a thread, all of it (and the side threads in it you follow), in its channel
    case thread(Int, channel: Int)
    /// a side thread you follow, up to its newest post
    case side(root: Int, thread: Int, through: Int)
    /// every thread in a channel
    case channel(Int)
}

/// One Mark as Read waiting for its Undo to run out, then on its way to core: its rows show read, and its channel's
/// badge is down, until core has answered.
struct ReadPending: Identifiable, Equatable {
    let id = UUID()
    let target: ReadTarget
    /// what it took off its channel's badge (threads unread, mentions): back on if it's undone or core doesn't take it
    let unread: Int
    let mentions: Int
    /// the board it was done on (AppModel's generation): nothing goes to another
    let board: Int
    /// when it was done: the toast shows the newest, and its rows stay read until a post after it
    let at = Date()
    /// on its way to core: too late to undo
    var going = false

    /// the toast's
    var said: String {
        if case .channel = target { return "Marked channel read" }
        return "Marked read"
    }
}

/// The row a menu is for: its thread, what Mark as Read reads, and whether it shows something unread.
struct ThreadMenuRow: Hashable {
    let thread: Int
    let read: ReadTarget?
    /// it shows something unread (a count, an @N, a dot): Mark as Read only then
    let unread: Bool
    /// its posts' Needs-you acts: a thread's (nil), a side thread's (its root), or one post's (an inbox row)
    var scope: Scope = .thread
    /// whether the thread is archived, where the row knows (MB-638): Archive or Unarchive only then
    var archived: Bool? = nil
    var channel: Int? = nil

    enum Scope: Hashable { case thread, side(Int), post(Int) }

    /// a channel's thread, as its row shows it (AppModel.shown)
    init(_ t: ForumThread) {
        thread = t.id
        read = .thread(t.id, channel: t.channelId)
        unread = t.unread > 0 || t.mentions > 0
        archived = t.archived != nil
        channel = t.channelId
    }

    /// an inbox row (a post, in its thread), as it shows (AppModel.shown)
    init(_ item: InboxItem) {
        thread = item.threadId ?? item.message.threadId ?? item.message.id
        read = .thread(thread, channel: item.message.channelId)
        unread = item.unread
        scope = .post(item.message.id)
    }

    /// a side thread you follow, as its row shows it
    init(_ f: SideFollow) {
        thread = f.thread.id
        read = .side(root: f.root.id, thread: f.thread.id, through: (f.latest ?? f.root).id)
        unread = f.unread > 0
        scope = .side(f.root.id)
    }

    /// a search result: unread and archived as its channel's list last had it
    init(_ hit: SearchHit, known: ForumThread?) {
        thread = hit.thread
        read = .thread(hit.thread, channel: hit.channelId)
        unread = known.map { $0.unread > 0 || $0.mentions > 0 } ?? false
        archived = known.map { $0.archived != nil }
        channel = hit.channelId
    }
}

extension AppModel {
    /// The Needs-you items of yours a row's acts are on, as shown (less those marked complete or dismissed here, and those
    /// this board can't act on yet): every post in its thread and every record whose thread it is, the posts in its side
    /// thread, or the inbox row's own post.
    func needsItems(_ row: ThreadMenuRow) -> [NeedsTarget] {
        _ = needsYouRev                                          // redrawn when the list moves (the cache isn't watched)
        let posts: [NeedsTarget] = (needsYouCache ?? []).filter { item in
            switch row.scope {
            case .thread: item.thread.id == row.thread
            case .side(let root): item.message.sideOf == root || item.message.id == root
            case .post(let id): item.message.id == id
            }
        }
        .map { .post($0.id) }
        let records: [NeedsTarget] = row.scope == .thread ? needsRecords.filter { $0.thread == row.thread }.map { .record($0) } : []
        return (posts + records).filter { !hidesNeeds($0) && canAct(on: $0) }
    }

    /// A search result's thread as its channel's list last had it, as shown.
    func known(_ hit: SearchHit) -> ForumThread? { channelCache[hit.channelId]?.first { $0.id == hit.thread }.map(shown) }
}

/// The row's menu: Mark as Read, Mark Complete and Dismiss, then Start a Call…, Archive or Unarchive, and Copy Link (the
/// Mac's ⇧⌘U, ⌘↩ and ⌘⌫ do the same on its selected row, ⌃⌘E archives the open thread, and ⇧⌘H starts its call).
struct ThreadMenuItems: View {
    @Environment(AppModel.self) private var model
    let row: ThreadMenuRow
    /// what else the row names (MB-660), read when the menu opens: not for every row a list draws
    var refs: () -> [RefTarget] = { [] }

    var body: some View {
        let read = row.unread ? row.read : nil
        let needs = model.needsItems(row)
        if let read {
            Button { model.markRead(read) } label: { Label("Mark as Read", systemImage: "envelope.open") }
        }
        if !needs.isEmpty {
            ForEach(NeedsAct.allCases, id: \.self) { act in
                Button { model.needs(act, needs) } label: { Label(act.title, systemImage: act.symbol) }
            }
        }
        if read != nil || !needs.isEmpty { Divider() }
        CallMenuItem(thread: row.thread, archived: row.archived == true)  // Start a Call…, Join or Leave (VOICE-16, CallStart.swift)
        ArchiveItem(thread: row.thread, channel: row.channel, archived: row.archived)
        let targets = model.withStates(refs())               // a machine online, a task done (MB-660)
        if !targets.isEmpty { Section { RefMenuItems(targets) } }
        Button {
            ThreadMenuItems.copy(PostActions.thread(row.thread))
            model.notice = "Copied the thread's link"
        } label: { Label("Copy Link", systemImage: "link") }
    }

    static func copy(_ link: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(link, forType: .string)
        #else
        UIPasteboard.general.string = link
        #endif
    }
}

/// Archive or Unarchive (MB-638), where whether it's archived is known, for a person (not a guest).
struct ArchiveItem: View {
    @Environment(AppModel.self) private var model
    let thread: Int
    let channel: Int?
    let archived: Bool?

    var body: some View {
        if let archived, model.canArchiveThreads {
            Button { model.archive(thread, channel: channel, !archived) } label: {
                Label(archived ? "Unarchive" : "Archive", systemImage: archived ? "tray.and.arrow.up" : "archivebox")
            }
            .disabled(model.archives.isGoing(thread))
        }
    }
}

/// A channel's sidebar row: Mark Channel Read, while it has something unread.
struct ChannelReadItem: View {
    @Environment(AppModel.self) private var model
    let channel: Channel
    /// what else the row names (MB-660): a DM's person, the latest thread
    var refs: () -> [RefTarget] = { [] }

    var body: some View {
        if channel.unread > 0 || channel.mentions > 0 {
            Button { model.markRead(.channel(channel.id)) } label: {
                Label(Keys.shared.action("thread.mark_channel_read")?.name ?? "Mark Channel Read", systemImage: "envelope.open")
            }
        }
        let targets = model.withStates(refs())               // a machine online, a task done (MB-660)
        if !targets.isEmpty { Section { RefMenuItems(targets) } }
    }
}

extension View {
    /// A thread row's menu (right-click, a long press), with an Open … for each other thing the row names (MB-660).
    func threadMenu(_ row: ThreadMenuRow, refs: @escaping () -> [RefTarget] = { [] }) -> some View {
        contextMenu { ThreadMenuItems(row: row, refs: refs) }
    }

    /// A channel's sidebar row's Mark Channel Read, while it has something unread, and what else it names: always
    /// attached, so the row keeps its identity as its count moves (an empty menu opens nothing).
    func channelReadMenu(_ c: Channel, refs: @escaping () -> [RefTarget] = { [] }) -> some View {
        contextMenu { ChannelReadItem(channel: c, refs: refs) }
    }
}
