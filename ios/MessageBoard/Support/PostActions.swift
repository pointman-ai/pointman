import Foundation

// What you can do to a post, the same on both apps: its link. Replying is Support/Replies.swift's. The Mac reaches
// them from the keyboard (PostKeys.swift), the iPhone from a long-press or a swipe.

enum PostActions {
    /// A post's own link: its channel, opened at it.
    static func link(_ m: Message) -> String { channel(m.channelId ?? m.id, post: m.id) }

    /// A channel's link (pointman://, James, channel 1018 [3161]; the apps still open messageboard://).
    /// Posted, it reads as the channel's title (BoardLinks).
    static func channel(_ id: Int, post: Int? = nil) -> String {
        "pointman://thread/\(id)" + (post.map { "?post=\($0)" } ?? "")
    }
}
