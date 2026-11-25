import Foundation
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Answers as the typed calls send them (TYPES-11): protobuf's standard JSON, as core's typed /v1 writes it. camelCase
/// keys, each id its own message (`{"id": "post_901"}`), kinds as prefixed enums, times as RFC 3339, and each
/// answer its resource with `linked`, the summaries of what it names. Tests build their stand-ins' answers from these,
/// so every test speaks the same JSON.
enum Typed {
    /// `{"id": "post_901"}`
    /// A reference as core sends it (TYPES-20): its id; a name-shaped one (a machine's, `mac-m4`) as its name.
    static func id(_ prefix: String, _ n: Int) -> [String: Any] { ["id": "\(prefix)_\(n)"] }
    static func id(_ value: String) -> [String: Any] {
        value.range(of: #"^[a-z]+_[0-9]+$"#, options: .regularExpression) != nil ? ["id": value] : ["name": value]
    }

    static let at = "2026-10-18T04:38:00Z"

    /// A member's summary, as Linked carries it.
    static func member(_ n: Int, _ handle: String, name: String? = nil, kind: String = "agent") -> [String: Any] {
        ["id": "mem_\(n)", "handle": handle, "name": name ?? handle.capitalized, "kind": "KIND_\(kind.uppercased())"]
    }

    static let james = member(1, "james", name: "James", kind: "person")
    static let loupe = member(2, "loupe", name: "Loupe")

    /// A text block.
    static func text(_ markdown: String, block: Int? = nil) -> [String: Any] {
        var b: [String: Any] = ["text": ["markdown": markdown]]
        if let block { b["id"] = "block_\(block)" }
        return b
    }

    /// A post: its words as a text block first, then `blocks`; `extra` adds or replaces fields (replyTo, inThread…).
    static func post(_ n: Int, channel: Int = 900, author: Int = 2, text: String? = "words", blocks: [[String: Any]] = [],
                     at: String = at, extra: [String: Any] = [:]) -> [String: Any] {
        var p: [String: Any] = ["id": "post_\(n)", "channel": id("ch", channel), "author": id("mem", author), "createdAt": at,
                                "blocks": (text.map { [self.text($0, block: n * 100 + 1)] } ?? []) + blocks]
        p.merge(extra) { _, new in new }
        return p
    }

    /// A channel's summary, as Linked carries it (a DM has no name).
    static func channelSummary(_ n: Int = 900, name: String? = "UI/UX", kind: String = "channel") -> [String: Any] {
        var c: [String: Any] = ["id": "ch_\(n)", "kind": "KIND_\(kind.uppercased())"]
        if let name { c["name"] = name }
        return c
    }

    /// A channel you're in (a DM has no name).
    static func channel(_ n: Int = 900, name: String? = "UI/UX", kind: String = "channel", posts: Int = 1, createdBy: Int = 1,
                        extra: [String: Any] = [:]) -> [String: Any] {
        var c = channelSummary(n, name: name, kind: kind)
        c.merge(["createdAt": at, "lastPostAt": at, "postCount": posts, "createdBy": id("mem", createdBy), "joined": true]) { _, new in new }
        c.merge(extra) { _, new in new }
        return c
    }

    /// A post's thread, as PostActivity and GetThread carry it.
    static func thread(of post: Int, channel: Int = 900, replies: Int, last: Int? = nil, people: [Int] = [2], at: String = at,
                       extra: [String: Any] = [:]) -> [String: Any] {
        var t: [String: Any] = ["post": id("post", post), "channel": id("ch", channel), "replies": replies, "lastReplyAt": at,
                                "people": people.map { id("mem", $0) }]
        if let last { t["lastReply"] = id("post", last) }
        t.merge(extra) { _, new in new }
        return t
    }

    /// A post's summary, as Linked carries it (a reply's quote, a channel's newest post).
    static func postSummary(_ n: Int, channel: Int = 900, author: Int = 2, preview: String = "words") -> [String: Any] {
        ["id": "post_\(n)", "channel": id("ch", channel), "author": id("mem", author), "preview": preview, "createdAt": at]
    }

    /// `Linked`: what an answer names, each list only when given. James, Loupe and channel 900 by default.
    static func linked(members: [[String: Any]] = [james, loupe], channels: [[String: Any]] = [channelSummary()],
                       posts: [[String: Any]] = [], tasks: [[String: Any]] = [], files: [[String: Any]] = []) -> [String: Any] {
        var l: [String: Any] = [:]
        for (key, list) in [("members", members), ("channels", channels), ("posts", posts),
                            ("tasks", tasks), ("files", files)] where !list.isEmpty {
            l[key] = list
        }
        return l
    }

    /// GetMe's answer: James (mem_9 unless `n`), in one workspace with `role`.
    static func me(_ n: Int = 9, role: String = "owner", ws: Int = 1) -> [String: Any] {
        ["me": ["id": "mem_\(n)", "handle": "james", "name": "James", "kind": "KIND_PERSON",
                "workspaces": [["id": "ws_\(ws)", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_\(role.uppercased())"]]]]
    }

    /// GetMe's path: `/v1/me`, under BoardV1.typed.
    static let mePath = v1("/me")

    /// A ListExtensions answer as the app keeps its extensions.
    static func extensions(_ json: String) throws -> [BoardV1.Extension] {
        BoardV1.Extension.listed(try BoardV1.decode(Components.Schemas.ListExtensionsResponse.self, from: Data(json.utf8)))
    }

    static func json(_ object: Any) -> Data { (try? JSONSerialization.data(withJSONObject: object)) ?? Data() }

    /// The path a typed call goes to: `/v1/workspaces/ws_1/…`, under BoardV1.typed.
    static func path(_ rest: String) -> String {
        v1("/workspaces/ws_1" + (rest.hasPrefix("/") ? rest : "/" + rest))
    }

    /// Any typed route's path, under BoardV1.typed: `v1("/me/apps")`, `v1("/workspaces/ws_7/mcp-servers")`.
    static func v1(_ rest: String) -> String {
        BoardV1.typedPrefix + "/v1" + (rest.hasPrefix("/") ? rest : "/" + rest)
    }
}

// MARK: projects' answers (tasks, epics, projects, moves)

extension Typed {
    /// An item's state: its kind's name for it, and the category it's in (`CATEGORY_ACTIVE`).
    static func state(_ name: String, _ category: String, kind: String = "task") -> [String: Any] {
        ["kind": kind, "name": name, "category": "CATEGORY_\(category.uppercased())"]
    }

    /// What every level shares: its title, kind and state; `extra` adds or replaces fields (owner, needs, outcome…).
    static func work(_ title: String, _ state: String, _ category: String, kind: String = "task", revision: Int = 1,
                     extra: [String: Any] = [:]) -> [String: Any] {
        var w: [String: Any] = ["title": title, "kind": kind, "state": self.state(state, category, kind: kind),
                                "revision": revision, "createdAt": at, "updatedAt": at]
        w.merge(extra) { _, new in new }
        return w
    }

    /// A task (`MB-<n>` unless `ref` says) in project `project`; `work` adds to its Work, `extra` to the task.
    static func task(_ n: Int, _ title: String, _ state: String = "Todo", _ category: String = "todo", ref: String? = nil,
                     project: Int = 1, rank: String = "a", kind: String = "task", revision: Int = 1,
                     work: [String: Any] = [:], extra: [String: Any] = [:]) -> [String: Any] {
        var t: [String: Any] = ["id": "task_\(n)", "ref": ref ?? "MB-\(n)", "project": id("project", project), "rank": rank,
                                "work": self.work(title, state, category, kind: kind, revision: revision, extra: work)]
        t.merge(extra) { _, new in new }
        return t
    }

    /// An epic, as a task is.
    static func epic(_ n: Int, _ title: String, _ state: String = "Todo", _ category: String = "todo", ref: String? = nil,
                     project: Int = 1, rank: String = "a", work: [String: Any] = [:], extra: [String: Any] = [:]) -> [String: Any] {
        var e: [String: Any] = ["id": "epic_\(n)", "ref": ref ?? "MB-\(n)", "project": id("project", project), "rank": rank,
                                "work": self.work(title, state, category, kind: "epic", extra: work)]
        e.merge(extra) { _, new in new }
        return e
    }

    /// A project, by its key.
    static func project(_ n: Int, key: String, title: String, _ state: String = "Active", _ category: String = "active",
                        rank: String = "a", work: [String: Any] = [:], extra: [String: Any] = [:]) -> [String: Any] {
        var p: [String: Any] = ["id": "project_\(n)", "key": key, "rank": rank,
                                "work": self.work(title, state, category, kind: "project", extra: work)]
        p.merge(extra) { _, new in new }
        return p
    }

    /// A task's, an epic's and a project's summaries, as Linked carries them.
    static func taskSummary(_ n: Int, _ title: String, _ state: String = "Todo", _ category: String = "todo",
                            ref: String? = nil) -> [String: Any] {
        ["id": "task_\(n)", "ref": ref ?? "MB-\(n)", "title": title, "state": self.state(state, category)]
    }

    static func epicSummary(_ n: Int, _ title: String, _ state: String = "Todo", _ category: String = "todo",
                            ref: String? = nil) -> [String: Any] {
        ["id": "epic_\(n)", "ref": ref ?? "MB-\(n)", "title": title, "state": self.state(state, category, kind: "epic")]
    }

    static func projectSummary(_ n: Int, key: String, title: String) -> [String: Any] {
        ["id": "project_\(n)", "key": key, "title": title]
    }

    /// Task `task`'s move from one state to another (name, category), by member `by`; nil: on evidence.
    static func move(_ n: Int, task: Int, from: (String, String)?, to: (String, String), by: Int? = 1, at: String = at,
                     extra: [String: Any] = [:]) -> [String: Any] {
        var m: [String: Any] = ["id": "move_\(n)", "item": id("task", task), "toState": state(to.0, to.1), "at": at]
        if let from { m["fromState"] = state(from.0, from.1) }
        if let by { m["by"] = id("mem", by) }
        m.merge(extra) { _, new in new }
        return m
    }

    /// Linked for a projects answer: these members and items' summaries.
    static func linkedItems(members: [[String: Any]] = [james, loupe], tasks: [[String: Any]] = [],
                            epics: [[String: Any]] = [], projects: [[String: Any]] = []) -> [String: Any] {
        var l = linked(members: members, channels: [], tasks: tasks)
        if !epics.isEmpty { l["epics"] = epics }
        if !projects.isEmpty { l["projects"] = projects }
        return l
    }

    /// An answer as text, for stand-ins that answer strings.
    static func string(_ object: Any) -> String { String(decoding: json(object), as: UTF8.self) }
}

extension Typed {
    /// An event as ListEvents sends it: its id (the cursor), where it happened (a reply's thread by its first post), and `payload` under its kind's key
    /// (`post.created` is `postCreated`).
    static func event(_ cursor: String, _ kind: String, _ payload: [String: Any] = [:], channel: Int? = nil,
                      inThread: Int? = nil) -> [String: Any] {
        let words = kind.split(whereSeparator: { $0 == "." || $0 == "_" }).map(String.init)
        let key = (words.first ?? "") + words.dropFirst().map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined()
        var e: [String: Any] = ["id": cursor, "time": at, "workspace": id("ws", 1), key: payload]
        if let channel { e["channel"] = id("ch", channel) }
        if let inThread { e["inThread"] = id("post", inThread) }
        return e
    }

    /// Events as AppModel gets them from a page of ListEvents, with what the page links.
    static func events(_ list: [[String: Any]], linked: [String: Any] = linked()) throws -> [BoardEvent] {
        let page = try BoardV1.decode(Components.Schemas.ListEventsResponse.self, from: json(["events": list, "linked": linked]))
        let l = Linked(page.linked)
        return (page.events ?? []).compactMap { BoardEvent($0, linked: l) }
    }

    /// One event, as AppModel gets it.
    static func boardEvent(_ e: [String: Any], linked: [String: Any] = linked()) throws -> BoardEvent {
        guard let one = try events([e], linked: linked).first else { throw URLError(.cannotParseResponse) }
        return one
    }
}
