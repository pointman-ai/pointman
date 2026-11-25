import Foundation
import SwiftUI

/// A channel's posts as the list draws them: one entry per post, with what goes above it (a day
/// divider, the new-posts line) and whether its header shows.
///
/// Each post must be exactly one view in the channel's lazy stack. When a post added views beside
/// itself (the dividers), the stack couldn't count its rows without visiting every post, so every
/// update walked the whole channel: 34–58 ms at 1,500–4,000 posts in a bare test, far more with real
/// rows, and the Mac froze at 100% CPU on long channels (channel 1018). One view per post: 1–2 ms.
struct PostEntry: Identifiable {
    let message: Message
    /// the first post of a new day: a day divider above it
    let newDay: Bool
    /// the first post you hadn't read when the channel opened: the new-posts line above it
    let firstUnread: Bool
    let showHeader: Bool
    var id: Int { message.id }

    /// Long channels open on their latest posts, and "Show earlier posts" brings in this many more:
    /// one lazy stack of hundreds of rows is what froze the Mac (272's 446 posts, channel 1018).
    static let window = 150

    /// Where the list starts: at `earliest` once it's set, else the latest `window` posts; earlier
    /// to take in a post that must show (the one you were sent to, the first unread).
    static func start(_ posts: [Message], earliest: Int?, keeping ids: [Int?], window: Int = window) -> Int {
        var start = earliest.flatMap { e in posts.firstIndex { $0.id >= e } } ?? max(0, posts.count - window)
        for case let id? in ids {
            if let i = posts.firstIndex(where: { $0.id == id }) { start = min(start, i) }
        }
        return start
    }

    static func rows(_ posts: [Message], firstUnread: Int?) -> [PostEntry] {
        posts.indices.map { i in
            let m = posts[i]
            let prev: Message? = i > 0 ? posts[i - 1] : nil
            return PostEntry(
                message: m,
                newDay: prev.map { !Calendar.current.isDate($0.date, inSameDayAs: m.date) } ?? false,
                firstUnread: m.id == firstUnread,
                showHeader: showsHeader(m, after: prev, firstUnread: firstUnread))
        }
    }

    /// Whether a post shows its header (its face, name and time) after `prev`: a spawn card is its own line, with no header;
    /// the post after one has its header back, and so does one by someone else, or 5 minutes on.
    static func showsHeader(_ m: Message, after prev: Message?, firstUnread: Int?) -> Bool {
        m.spawn == nil && (prev.map {
            m.id == firstUnread || $0.author?.id != m.author?.id || m.createdAt - $0.createdAt > 300 || $0.spawn != nil
        } ?? true)
    }
}

/// Something that happened to what a channel is about, drawn among its posts at its time: an item's
/// moves in its task view (channel 2141). It goes inside the row of the post after it, so each post
/// stays one view in the lazy stack (above).
struct ChannelEvent: Identifiable {
    let id: String
    let at: Date
    let view: AnyView

    /// Each event above the first post after it, by post id; the rest come after the last post.
    static func place(_ events: [ChannelEvent], among posts: [Message]) -> (before: [Int: [ChannelEvent]], after: [ChannelEvent]) {
        var before: [Int: [ChannelEvent]] = [:]
        var after: [ChannelEvent] = []
        for e in events.sorted(by: { $0.at < $1.at }) {
            if let m = posts.first(where: { $0.date > e.at }) { before[m.id, default: []].append(e) } else { after.append(e) }
        }
        return (before, after)
    }
}
