import Foundation

/// Answers as the typed calls send them (TYPES-11), for the checks' stand-in cores: protobuf's JSON, camelCase, each id
/// its own message (`{"value": "post_7110"}`), kinds as prefixed enums, and what an answer names in its `linked`.
enum TypedJSON {
    static func id(_ prefix: String, _ n: Int) -> [String: Any] { ["value": "\(prefix)_\(n)"] }

    /// A member's summary, as Linked carries it.
    static func member(_ n: Int, _ handle: String, _ name: String, person: Bool = false) -> [String: Any] {
        ["id": id("mem", n), "handle": handle, "name": name, "kind": person ? "KIND_PERSON" : "KIND_AGENT"]
    }

    static let james = member(9, "james", "James Briggs", person: true)
    static let configurate = member(5, "configurate", "Configurate")
    static let loupe = member(6, "loupe", "Loupe")

    /// A post: its words as its one text block; in a side thread (answering its root) when `sideOf`.
    static func post(_ n: Int, thread: Int, by: Int, _ text: String, at: String, sideOf: Int? = nil,
                     extra: [String: Any] = [:]) -> [String: Any] {
        var p: [String: Any] = ["id": id("post", n), "thread": id("thr", thread), "author": id("mem", by), "createdAt": at,
                                "blocks": [["text": ["markdown": text]]]]
        if let sideOf {
            p["sideOf"] = id("post", sideOf)
            p["replyTo"] = id("post", sideOf)
        }
        p.merge(extra) { _, new in new }
        return p
    }

    /// A thread's summary, as Linked carries it.
    static func threadSummary(_ n: Int, channel: Int = 3, title: String) -> [String: Any] {
        ["id": id("thr", n), "channel": id("ch", channel), "title": title]
    }

    /// What's around a root: its side thread's line.
    static func side(of root: Int, count: Int, lastAt: String, last: Int, people: [Int]) -> [String: Any] {
        ["post": id("post", root), "side": ["count": count, "lastAt": lastAt, "last": id("post", last), "people": people.map { id("mem", $0) }]]
    }

    /// GetMe's answer: James, owner of ws_1.
    static let me: [String: Any] = ["me": ["id": id("mem", 9), "handle": "james", "name": "James", "kind": "KIND_PERSON",
                                           "workspaces": [["id": id("ws", 1), "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"]]]]

    static func data(_ object: Any) -> Data { (try? JSONSerialization.data(withJSONObject: object)) ?? Data() }
}

extension TypedJSON {
    /// An event as ListEvents sends it, as AppModel gets it: its id, where it happened, and `payload` under its kind's
    /// key (`needs_you.changed` is `needsYouChanged`), with what it names in `linked`. Nil if it doesn't decode.
    static func event(_ cursor: String, _ kind: String, _ payload: [String: Any] = [:], channel: Int? = nil, thread: Int? = nil,
                      linked: [String: Any] = [:]) -> BoardEvent? {
        let words = kind.split(whereSeparator: { $0 == "." || $0 == "_" }).map(String.init)
        let key = (words.first ?? "") + words.dropFirst().map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined()
        var e: [String: Any] = ["id": ["value": cursor], "time": "2026-10-22T07:00:00Z", "workspace": id("ws", 1), key: payload]
        if let channel { e["channel"] = id("ch", channel) }
        if let thread { e["thread"] = id("thr", thread) }
        guard let page = try? BoardV1.decode(Components.Schemas.ListEventsResponse.self, from: data(["events": [e], "linked": linked]))
        else { return nil }
        return page.events?.first.flatMap { BoardEvent($0, linked: Linked(page.linked)) }
    }
}
