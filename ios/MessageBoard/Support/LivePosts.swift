import SwiftUI

// Posts as they arrive, from core's events on API v1 (GET /v1/workspaces/{ws}/events, a long poll;
// the stream pushes the same events). The open thread shows someone's new post the moment it's
// written, without asking core for the thread again (a round trip from Bali is about 220 ms). Only
// posts that can be drawn whole from the event come this way: words, no files, no decision. Those
// wait for the thread's reload, which follows every change (the channel's revision goes up) and
// fills in what the event leaves out, so nothing appears half drawn. Shared with the Mac.

enum LivePosts {
    /// How many arrived posts are kept per thread, for a thread that opens a moment later.
    static let keep = 20

    /// A new post from an event, as the apps draw it, with its thread; nil for anything else (an
    /// edit, a reaction, a post with files or a decision).
    static func message(_ e: BoardV1.Event, members: [Member]) -> (thread: Int, message: Message)? {
        guard e._type == "post.created", let p = e.post, (p.files ?? []).isEmpty, p.decision == nil,
              let id = BoardV1.number(p.id), let thread = BoardV1.number(p.thread),
              let channel = BoardV1.number(p.channel), let at = BoardV1.seconds(p.createdAt) else { return nil }
        let author = members.first { $0.handle == p.author.handle }
            ?? Member(id: BoardV1.number(p.author.id) ?? 0, handle: p.author.handle, name: p.author.name,
                      kind: p.author.kind, description: nil, lastSeen: nil, wake: nil)
        let reactions = (p.reactions ?? []).map { Reaction(emoji: $0.emoji, count: $0.count, handles: $0.by, mine: $0.mine) }
        let message = Message(id: id, channelId: channel, threadId: id == thread ? nil : thread, author: author,
                              body: p.text, kind: "message", meta: [:], createdAt: at,
                              editedAt: BoardV1.seconds(p.editedAt), deleted: false, replyCount: 0, lastReplyAt: nil,
                              attachments: [], attachmentCount: 0, reactions: reactions, mentions: p.mentions ?? [])
        var m = message
        m.question = p.question.map(V1Models.question)     // a session's question card: drawn whole from the event
        m.components = V1Models.components(p)             // its components: the event carries them
        V1Models.answers(p, into: &m)                      // its quote, and whether it's in a side thread
        return (thread, m)
    }

    /// `known` with the arrived posts it doesn't have yet added, in order; nil when there are none.
    static func merged(_ known: [Message], with arrived: [Message]) -> [Message]? {
        let ids = Set(known.map(\.id))
        let fresh = arrived.filter { !ids.contains($0.id) }
        guard !fresh.isEmpty else { return nil }
        return (known + fresh).sorted { $0.id < $1.id }
    }
}
