import Foundation

/// Projects' answers as the typed calls send them (TYPES-11), for the checks' stand-in cores: tasks, epics and projects
/// (each level its own type, its shared fields in `work`), their summaries in `linked`, and moves.
extension TypedJSON {
    /// The path a typed call goes to: `/v1/workspaces/ws_1/…`, under BoardV1.typed.
    static func path(_ rest: String) -> String {
        v1("/workspaces/ws_1" + (rest.hasPrefix("/") ? rest : "/" + rest))
    }

    /// Any typed route's path, under BoardV1.typed: `v1("/me/config")`.
    static func v1(_ rest: String) -> String {
        BoardV1.typedPrefix + "/v1" + (rest.hasPrefix("/") ? rest : "/" + rest)
    }

    /// An item's state: its name, and the category it's in (`CATEGORY_ACTIVE`).
    static func state(_ name: String, _ category: String, kind: String = "task") -> [String: Any] {
        ["kind": kind, "name": name, "category": "CATEGORY_\(category.uppercased())"]
    }

    /// What every level shares; `extra` adds fields (owner, needs, postCount…).
    static func work(_ title: String, _ state: String, _ category: String, kind: String = "task", revision: Int = 1,
                     extra: [String: Any] = [:]) -> [String: Any] {
        var w: [String: Any] = ["title": title, "kind": kind, "state": self.state(state, category, kind: kind), "revision": revision,
                                "createdAt": "2026-10-19T14:00:00Z", "updatedAt": "2026-10-19T14:20:00Z"]
        w.merge(extra) { _, new in new }
        return w
    }

    /// A task, `<key>-<n>` in project `project` (its id); `work` adds to its Work, `extra` to the task.
    static func task(_ n: Int, _ title: String, _ state: String, _ category: String, key: String = "PFE", project: Int = 1,
                     rank: String = "a", kind: String = "feature", revision: Int = 1, work: [String: Any] = [:],
                     extra: [String: Any] = [:]) -> [String: Any] {
        var t: [String: Any] = ["id": id("task", n), "ref": "\(key)-\(n)", "project": id("project", project), "rank": rank,
                                "work": self.work(title, state, category, kind: kind, revision: revision, extra: work)]
        t.merge(extra) { _, new in new }
        return t
    }

    static func epic(_ n: Int, _ title: String, _ state: String, _ category: String, key: String = "PFE", project: Int = 1,
                     rank: String = "a", work: [String: Any] = [:]) -> [String: Any] {
        ["id": id("epic", n), "ref": "\(key)-\(n)", "project": id("project", project), "rank": rank,
         "work": self.work(title, state, category, kind: "epic", extra: work)]
    }

    static func project(_ n: Int, key: String, title: String, rank: String = "a", extra: [String: Any] = [:]) -> [String: Any] {
        var p: [String: Any] = ["id": id("project", n), "key": key, "rank": rank,
                                "work": work(title, "Active", "active", kind: "project")]
        p.merge(extra) { _, new in new }
        return p
    }

    static func taskSummary(_ n: Int, _ title: String, _ state: String, _ category: String, key: String = "PFE") -> [String: Any] {
        ["id": id("task", n), "ref": "\(key)-\(n)", "title": title, "state": self.state(state, category)]
    }

    static func epicSummary(_ n: Int, _ title: String, _ state: String, _ category: String, key: String = "PFE") -> [String: Any] {
        ["id": id("epic", n), "ref": "\(key)-\(n)", "title": title, "state": self.state(state, category, kind: "epic")]
    }

    static func projectSummary(_ n: Int, key: String, title: String) -> [String: Any] {
        ["id": id("project", n), "key": key, "title": title]
    }

    /// Task `task`'s move from one state to another (name, category), by member `by`.
    static func move(_ n: Int, task: Int, from: (String, String), to: (String, String), by: Int = 9,
                     at: String = "2026-10-21T09:30:00Z") -> [String: Any] {
        ["id": id("move", n), "item": ["task": id("task", task)], "fromState": state(from.0, from.1), "toState": state(to.0, to.1),
         "by": id("mem", by), "at": at]
    }

    /// What a projects answer names: these members and items' summaries, each list only when given.
    static func linked(members: [[String: Any]] = [james, configurate, loupe], tasks: [[String: Any]] = [],
                       epics: [[String: Any]] = [], projects: [[String: Any]] = [], threads: [[String: Any]] = [],
                       channels: [[String: Any]] = []) -> [String: Any] {
        var l: [String: Any] = [:]
        for (key, list) in [("members", members), ("tasks", tasks), ("epics", epics), ("projects", projects),
                            ("threads", threads), ("channels", channels)] where !list.isEmpty {
            l[key] = list
        }
        return l
    }
}
