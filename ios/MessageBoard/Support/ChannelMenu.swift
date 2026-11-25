import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// A channel row's menu, everywhere one shows (MB-623; James, channel 649 [19295]: right-clicking "Bug reports" with its @2
// gave only Copy Link): a channel's threads, the Inbox's For you and search results,
// on the Mac (right-click, and ⇧⌘U, ⌘↩ and ⌘⌫ on the selected row) and the iPhone and iPad (a long press).
// - Mark as Read, while it has something unread: its unread and @N go at once, and its channel's badge with them, with
//   MB-616's Undo for 5 s; then the call (AppModel.markRead).
// - Mark Complete and Dismiss, while it holds Needs-you posts of yours: all of them at once, through AppModel.needs, with
//   one Undo; and on the records whose button opens it (a blocked run in it: loupe, [19305]). An inbox row is a post: its
//   acts are that post's, as MB-616 made them.
// - Start a Call… (VOICE-16): the agents' picker, or Join the Call while it has one, or Leave the Call you're in.
// - Open … for each thing the row names besides its thread (MB-660): who wrote its last post, its channel, the tasks and
//   links in its text: the row's tap opens the channel, so its menu opens the rest.
// - Copy Link, last.
// A channel's sidebar row has Mark Channel Read (ChannelReadItem), as the Thread menu's thread.mark_channel_read.

/// What Mark as Read is on.
enum ReadTarget: Hashable, Sendable {
    /// a thread, all of it (and the threads in it you follow), in its channel
    case channel(Int, oldChannel: Int)
    /// a thread you follow, up to its newest post
    case thread(root: Int, channel: Int, through: Int)
    /// every thread in a channel
    case oldChannel(Int)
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
        if case .oldChannel = target { return "Marked channel read" }
        return "Marked read"
    }
}

/// The row a menu is for: its channel, what Mark as Read reads, and whether it shows something unread.
struct ChannelMenuRow: Hashable {
    let channel: Int
    let read: ReadTarget?
    /// it shows something unread (a count, an @N, a dot): Mark as Read only then
    let unread: Bool
    /// its posts' Needs-you acts: a channel's (nil), a thread's (its root), or one post's (an inbox row)
    var scope: Scope = .channel
    /// whether the channel is archived, where the row knows (MB-638): Archive or Unarchive only then
    var archived: Bool? = nil
    var oldChannel: Int? = nil

    enum Scope: Hashable { case channel, thread(Int), post(Int) }

    /// a channel's thread, as its row shows it (AppModel.shown)
    init(_ t: Channel) {
        channel = t.id
        read = .channel(t.id, oldChannel: t.oldChannelId)
        unread = t.unread > 0 || t.mentions > 0
        archived = t.archived != nil
        oldChannel = t.oldChannelId
    }

    /// an inbox row (a post, in its channel), as it shows (AppModel.shown)
    init(_ item: InboxItem) {
        channel = item.channelId ?? item.message.channelId ?? item.message.id
        read = .channel(channel, oldChannel: item.message.oldChannelId)
        unread = item.unread
        scope = .post(item.message.id)
    }

    /// an Asked of you row (MB-849): its post, in its channel
    init(_ item: NeedsYouItem) {
        channel = item.channel.id
        read = .channel(item.channel.id, oldChannel: item.oldChannel.id)
        unread = false
        scope = .post(item.id)
    }

    /// a search result: unread and archived as its channel's list last had it
    init(_ hit: SearchHit, known: Channel?) {
        channel = hit.channel
        read = .channel(hit.channel, oldChannel: hit.oldChannelId)
        unread = known.map { $0.unread > 0 || $0.mentions > 0 } ?? false
        archived = known.map { $0.archived != nil }
        oldChannel = hit.oldChannelId
    }
}

extension AppModel {
    /// The Needs-you items of yours a row's acts are on, as shown (less those marked complete or dismissed here, and those
    /// this board can't act on yet): every post in its channel and every record whose channel it is, the posts in its side
    /// channel, or the inbox row's own post.
    func needsItems(_ row: ChannelMenuRow) -> [NeedsTarget] {
        _ = needsYouRev                                          // redrawn when the list moves (the cache isn't watched)
        let posts: [NeedsTarget] = ((needsYouCache ?? []) + (asked ?? [])).filter { item in   // Asked of you's too (MB-849)
            switch row.scope {
            case .channel: item.channel.id == row.channel
            case .thread(let root): item.message.inThread == root || item.message.id == root
            case .post(let id): item.message.id == id
            }
        }
        .map { .post($0.id) }
        let records: [NeedsTarget] = row.scope == .channel ? needsRecords.filter { $0.channel == row.channel }.map { .record($0) } : []
        return (posts + records).filter { !hidesNeeds($0) && canAct(on: $0) }
    }

    /// A search result's thread as its channel's list last had it, as shown.
    func known(_ hit: SearchHit) -> Channel? { oldChannelCache[hit.oldChannelId]?.first { $0.id == hit.channel }.map(shown) }
}

/// The row's menu: Mark as Read, Mark Complete and Dismiss, then Start a Call…, Archive or Unarchive, and Copy Link (the
/// Mac's ⇧⌘U, ⌘↩ and ⌘⌫ do the same on its selected row, ⌃⌘E archives the open channel, and ⇧⌘H starts its call).
struct ChannelMenuItems: View {
    @Environment(AppModel.self) private var model
    let row: ChannelMenuRow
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
        CallMenuItem(channel: row.channel, archived: row.archived == true)  // Start a Call…, Join or Leave (VOICE-16, CallStart.swift)
        ArchiveItem(channel: row.channel, oldChannel: row.oldChannel, archived: row.archived)
        let targets = model.withStates(refs())               // a machine online, a task done (MB-660)
        if !targets.isEmpty { Section { RefMenuItems(targets) } }
        Button {
            ChannelMenuItems.copy(PostActions.channel(row.channel))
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
    let channel: Int
    let oldChannel: Int?
    let archived: Bool?

    var body: some View {
        if let archived, model.canArchiveChannels {
            Button { model.archive(channel, oldChannel: oldChannel, !archived) } label: {
                Label(archived ? "Unarchive" : "Archive", systemImage: archived ? "tray.and.arrow.up" : "archivebox")
            }
            .disabled(model.archives.isGoing(channel))
        }
    }
}

/// A channel's sidebar row: Mark Channel Read, while it has something unread.
struct oldChannelReadItem: View {
    @Environment(AppModel.self) private var model
    let oldChannel: oldChannel
    /// what else the row names (MB-660): a DM's person, the latest channel
    var refs: () -> [RefTarget] = { [] }

    var body: some View {
        if oldChannel.unread > 0 || oldChannel.mentions > 0 {
            Button { model.markRead(.oldChannel(oldChannel.id)) } label: {
                Label(Keys.shared.action("thread.mark_channel_read")?.name ?? "Mark Channel Read", systemImage: "envelope.open")
            }
        }
        let targets = model.withStates(refs())               // a machine online, a task done (MB-660)
        if !targets.isEmpty { Section { RefMenuItems(targets) } }
    }
}

extension View {
    /// A channel row's menu (right-click, a long press), with an Open … for each other thing the row names (MB-660).
    func channelMenu(_ row: ChannelMenuRow, refs: @escaping () -> [RefTarget] = { [] }) -> some View {
        contextMenu { ChannelMenuItems(row: row, refs: refs) }
    }

    /// A channel's sidebar row's Mark Channel Read, while it has something unread, and what else it names: always
    /// attached, so the row keeps its identity as its count moves (an empty menu opens nothing).
    func oldChannelReadMenu(_ c: oldChannel, refs: @escaping () -> [RefTarget] = { [] }) -> some View {
        contextMenu { oldChannelReadItem(oldChannel: c, refs: refs) }
    }
}
