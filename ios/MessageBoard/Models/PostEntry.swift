import Foundation

/// A thread's posts as the list draws them: one entry per post, with what goes above it (a day
/// divider, the new-posts line) and whether its header shows.
///
/// Each post must be exactly one view in the thread's lazy stack. When a post added views beside
/// itself (the dividers), the stack couldn't count its rows without visiting every post, so every
/// update walked the whole thread: 34–58 ms at 1,500–4,000 posts in a bare test, far more with real
/// rows, and the Mac froze at 100% CPU on long threads (thread 1018). One view per post: 1–2 ms.
struct PostEntry: Identifiable {
    let message: Message
    /// the first post of a new day: a day divider above it
    let newDay: Bool
    /// the first post you hadn't read when the thread opened: the new-posts line above it
    let firstUnread: Bool
    let showHeader: Bool
    var id: Int { message.id }

    static func rows(_ posts: [Message], firstUnread: Int?) -> [PostEntry] {
        posts.indices.map { i in
            let m = posts[i]
            let prev: Message? = i > 0 ? posts[i - 1] : nil
            return PostEntry(
                message: m,
                newDay: prev.map { !Calendar.current.isDate($0.date, inSameDayAs: m.date) } ?? false,
                firstUnread: m.id == firstUnread,
                showHeader: prev.map { m.id == firstUnread || $0.author?.id != m.author?.id || m.createdAt - $0.createdAt > 300 }
                    ?? true)
        }
    }
}
