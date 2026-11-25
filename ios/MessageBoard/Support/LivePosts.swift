import SwiftUI

// Posts as they arrive, from core's events (ListEvents, a long poll; the stream pushes the same events; typed,
// BoardEvent). The open channel shows someone's new post the moment it's
// written, without asking core for the channel again (a round trip from Bali is about 220 ms). Only
// posts that can be drawn whole from the event come this way: words, no files, no decision. Those
// wait for the thread's reload, which follows every change (the channel's revision goes up) and
// fills in what the event leaves out, so nothing appears half drawn. Shared with the Mac.

enum LivePosts {
    /// How many arrived posts are kept per channel, for a channel that opens a moment later.
    static let keep = 20

    /// A new post from an event, as the apps draw it (the typed post, read as the calls' posts are: its author the
    /// member the app knows, with their picture, from the Directory), with its channel; nil for anything else (an edit,
    /// a reaction, a post with files or a decision).
    static func message(_ e: BoardEvent) -> (channel: Int, message: Message)? {
        guard e.type == "post.created", let m = e.post, m.attachmentCount == 0, m.decision == nil else { return nil }
        return (m.channelId ?? m.id, m)
    }

    /// `known` with the arrived posts it doesn't have yet added, in order; nil when there are none.
    static func merged(_ known: [Message], with arrived: [Message]) -> [Message]? {
        let ids = Set(known.map(\.id))
        let fresh = arrived.filter { !ids.contains($0.id) }
        guard !fresh.isEmpty else { return nil }
        return (known + fresh).sorted { $0.id < $1.id }
    }
}
