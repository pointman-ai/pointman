import Foundation

// What you can do to a post, the same on both apps: its link, and a reply that starts with its
// author's @handle. The Mac reaches them from the keyboard (PostKeys.swift), the iPhone from a
// long-press or a swipe.

enum PostActions {
    /// A post's own link: its thread, opened at it.
    static func link(_ m: Message) -> String { thread(m.threadId ?? m.id, post: m.id) }

    /// A thread's link (pointman://, James, thread 1018 [3161]; the apps still open messageboard://).
    /// Posted, it reads as the thread's title (BoardLinks).
    static func thread(_ id: Int, post: Int? = nil) -> String {
        "pointman://thread/\(id)" + (post.map { "?post=\($0)" } ?? "")
    }

    /// Replying to someone else's post starts with their @handle (once).
    static func reply(to m: Message, me: Int?, draft: String) -> String {
        guard let handle = m.author?.handle, m.author?.id != me, !draft.contains("@\(handle)") else { return draft }
        return draft.isEmpty ? "@\(handle) " : "@\(handle) \(draft)"
    }
}
