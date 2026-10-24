import Foundation
@testable import MessageBoard

/// Answers as the typed calls send them (TYPES-11): protobuf's standard JSON, as core's /next writes it. camelCase
/// keys, each id its own message (`{"value": "post_901"}`), kinds as prefixed enums, times as RFC 3339, and each
/// answer its resource with `linked`, the summaries of what it names. Tests build their stand-ins' answers from these,
/// so every test speaks the same JSON.
enum Typed {
    /// `{"value": "post_901"}`
    static func id(_ prefix: String, _ n: Int) -> [String: Any] { ["value": "\(prefix)_\(n)"] }
    static func id(_ value: String) -> [String: Any] { ["value": value] }

    static let at = "2026-10-18T04:38:00Z"

    /// A member's summary, as Linked carries it.
    static func member(_ n: Int, _ handle: String, name: String? = nil, kind: String = "agent") -> [String: Any] {
        ["id": id("mem", n), "handle": handle, "name": name ?? handle.capitalized, "kind": "KIND_\(kind.uppercased())"]
    }

    static let james = member(1, "james", name: "James", kind: "person")
    static let loupe = member(2, "loupe", name: "Loupe")

    /// A text block.
    static func text(_ markdown: String, block: Int? = nil) -> [String: Any] {
        var b: [String: Any] = ["text": ["markdown": markdown]]
        if let block { b["id"] = id("block", block) }
        return b
    }

    /// A post: its words as a text block first, then `blocks`; `extra` adds or replaces fields (replyTo, sideOf…).
    static func post(_ n: Int, thread: Int = 900, author: Int = 2, text: String? = "words", blocks: [[String: Any]] = [],
                     at: String = at, extra: [String: Any] = [:]) -> [String: Any] {
        var p: [String: Any] = ["id": id("post", n), "thread": id("thr", thread), "author": id("mem", author), "createdAt": at,
                                "blocks": (text.map { [self.text($0, block: n * 100 + 1)] } ?? []) + blocks]
        p.merge(extra) { _, new in new }
        return p
    }

    /// A thread's summary, as Linked carries it.
    static func threadSummary(_ n: Int = 900, channel: Int = 3, title: String = "UI/UX") -> [String: Any] {
        ["id": id("thr", n), "channel": id("ch", channel), "title": title]
    }

    /// A thread.
    static func thread(_ n: Int = 900, channel: Int = 3, title: String = "UI/UX", replies: Int = 0, startedBy: Int = 1,
                       extra: [String: Any] = [:]) -> [String: Any] {
        var t: [String: Any] = ["id": id("thr", n), "channel": id("ch", channel), "title": title, "createdAt": at,
                                "lastPostAt": at, "replies": replies, "startedBy": id("mem", startedBy)]
        t.merge(extra) { _, new in new }
        return t
    }

    /// A channel's summary, as Linked carries it.
    static func channelSummary(_ n: Int = 3, name: String = "board-eng", kind: String = "channel") -> [String: Any] {
        ["id": id("ch", n), "name": name, "kind": "KIND_\(kind.uppercased())"]
    }

    /// A post's summary, as Linked carries it (a reply's quote, a channel's newest post).
    static func postSummary(_ n: Int, thread: Int = 900, author: Int = 2, preview: String = "words") -> [String: Any] {
        ["id": id("post", n), "thread": id("thr", thread), "author": id("mem", author), "preview": preview, "createdAt": at]
    }

    /// `Linked`: what an answer names, each list only when given. James, Loupe and thread 900 in #board-eng by default.
    static func linked(members: [[String: Any]] = [james, loupe], threads: [[String: Any]] = [threadSummary()],
                       channels: [[String: Any]] = [channelSummary()], posts: [[String: Any]] = [],
                       tasks: [[String: Any]] = [], files: [[String: Any]] = []) -> [String: Any] {
        var l: [String: Any] = [:]
        for (key, list) in [("members", members), ("threads", threads), ("channels", channels), ("posts", posts),
                            ("tasks", tasks), ("files", files)] where !list.isEmpty {
            l[key] = list
        }
        return l
    }

    static func json(_ object: Any) -> Data { (try? JSONSerialization.data(withJSONObject: object)) ?? Data() }

    /// The path a typed call goes to: `/next/v1/workspaces/ws_1/…` (BoardV1.typed until the switch).
    static func path(_ rest: String) -> String {
        (BoardV1.typed.isEmpty ? "" : "/" + BoardV1.typed) + "/v1/workspaces/ws_1" + (rest.hasPrefix("/") ? rest : "/" + rest)
    }
}
