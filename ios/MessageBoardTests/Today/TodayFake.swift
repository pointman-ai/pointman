import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Core's Today for the apps' tests (docs/dev/today.md, "Core's sections", as todayapps and todaycore
/// agreed in thread 7945 [7970]): the sections core sends for a day as Today showed it before
/// (TodayStateBefore), so the same day can be drawn both ways. And a core that answers inputs, for
/// TodayStore.
enum TodayFake {
    /// The sections Today had before todos: the same day, drawn both ways, must match.
    static let lookOrder = ["rings", "needs_you", "done"]

    static func iso(_ t: Double) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: Date(timeIntervalSince1970: t))
    }

    static func page(_ s: TodayStateBefore, todos: [Todo] = [], day: String = TodayDay.name(.now), version: Int = 1) -> TodayPage {
        TodayPage(day: day, version: version, sections: [
            TodaySection(id: "rings", title: nil, blocks: rings(s)),
            TodaySection(id: "needs_you", title: "Waiting on you", blocks: needsYou(s)),
            TodaySection(id: "todos", title: "Todos", blocks: self.todos(todos)),
            TodaySection(id: "done", title: "Done today", blocks: done(s)),
        ])
    }

    static func rings(_ s: TodayStateBefore) -> JSONValue {
        func ring(_ id: String, _ value: Int, of: Int?, _ fill: Double, _ tone: String, _ title: String, _ detail: String,
                  _ link: String) -> JSONValue {
            var o: [String: JSONValue] = ["id": .string(id), "type": .string("ring"), "value": .number(Double(value)),
                                          "fill": .number(fill), "tone": .string(tone), "title": .string(title),
                                          "detail": .string(detail), "link": .string(link)]
            if let of { o["of"] = .number(Double(of)) }
            return .object(o)
        }
        let n = s.needs.count
        return .array([.object(["id": .string("rings"), "type": .string("stack"), "axis": .string("h"), "children": .array([
            ring("ring.needs_you", n, of: nil, n == 0 ? 0 : min(1, Double(n) / 3), "bad", "Needs you", s.needsDetail, "messageboard://inbox"),
            ring("ring.working", s.busy, of: s.agentsToday > 0 ? s.agentsToday : nil,
                 s.agentsToday > 0 ? Double(s.busy) / Double(s.agentsToday) : 0, "info", "Agents at work",
                 s.busy == 0 ? "none right now" : "\(s.busy) busy", "messageboard://working"),
            ring("ring.nodes", s.machinesOnline, of: s.machines > 0 ? s.machines : nil,
                 s.machines > 0 ? Double(s.machinesOnline) / Double(s.machines) : 0, "good", "Nodes",
                 s.machines == 0 ? "none yet" : "\(s.machinesOnline) of \(s.machines) online", "messageboard://machines"),
        ])])])
    }

    static func needsYou(_ s: TodayStateBefore) -> JSONValue {
        guard !s.needs.isEmpty else {
            return .array([.object(["id": .string("needs_you"), "type": .string("empty"), "title": .string("Nothing's waiting on you")])])
        }
        let items: [JSONValue] = s.needs.prefix(3).map { item in
            let m = item.message
            var o: [String: JSONValue] = [
                "id": .string("post_\(m.id)"), "title": .string(item.thread.title ?? "Thread \(item.thread.id)"),
                "subtitle": .string(m.body), "at": .string(iso(m.createdAt)),
                "icon": .string(item.isDecision ? "hand.point.up.left.fill" : item.isRequest ? "hand.raised.fill" : "questionmark.bubble.fill"),
                "tone": .string(item.isDecision ? "warn" : "bad"), "badge": .string(item.label),
                "link": .string("messageboard://thread/\(item.thread.id)?post=\(m.id)"),
                "swipe": .array([.object(["id": .string("done"), "title": .string("Done"), "tone": .string("good")])]),
            ]
            if let handle = m.author?.handle { o["avatar"] = .string(handle) }
            if item.channel.kind == "dm" { o["context"] = .string("DM") }
            else if let name = item.channel.name { o["context"] = .string("#\(name)") }
            if let d = m.decision {
                o["note"] = .string(d.options.enumerated().map { "\($0.offset + 1). \($0.element)" }.joined(separator: "   "))
            }
            return .object(o)
        }
        return .array([.object(["id": .string("needs_you"), "type": .string("list"), "style": .string("cards"), "items": .array(items)])])
    }

    static func todos(_ todos: [Todo]) -> JSONValue {
        .array([.object(["id": .string("todos"), "type": .string("checklist"), "reorder": .bool(true),
                         "add": .object(["placeholder": .string("Add a todo")]),
                         "items": .array(todos.map { t in
                             var o: [String: JSONValue] = ["id": .string(t.id), "text": .string(t.text), "done": .bool(t.done)]
                             if let link = t.link { o["link"] = .string(link) }
                             return .object(o)
                         })])])
    }

    static func done(_ s: TodayStateBefore) -> JSONValue {
        let items: [JSONValue] = s.doneToday.map { entry in
            switch entry {
            case .result(let item):
                let m = item.message
                var o: [String: JSONValue] = ["id": .string("post_\(m.id)"), "at": .string(iso(m.createdAt)),
                                              "title": .string(m.body.split(separator: "\n").first.map(String.init) ?? m.body)]
                if let handle = m.author?.handle { o["avatar"] = .string(handle) }
                if let thread = item.threadId ?? m.threadId { o["link"] = .string("messageboard://thread/\(thread)?post=\(m.id)") }
                return .object(o)
            case .task(let task):
                var o: [String: JSONValue] = ["id": .string(task.id), "title": .string([task.ref, task.title].compactMap { $0 }.joined(separator: " · ")),
                                              "icon": .string("checkmark.circle.fill"), "tone": .string("good"),
                                              "at": .string(iso(TodayStateBefore.closedAt(task))),
                                              "link": .string("messageboard://item/\(task.ref ?? task.id)")]
                if let owner = task.ownerHandle { o["avatar"] = .string(owner) }
                return .object(o)
            }
        }
        return .array([.object(["id": .string("done"), "type": .string("list"), "style": .string("lines"), "limit": .number(5),
                                "items": .array(items)])])
    }

    static func todo(_ n: Int, _ text: String, done: Bool = false) -> Todo {
        Todo(id: "todo_\(n)", text: text, position: Double(n), createdAt: iso(0), doneAt: done ? iso(1) : nil)
    }
}

/// A core that answers Today's reads and inputs from what a test gives it, noting each input; with `away`
/// set, it can't be reached.
@MainActor
final class FakeTodayCore: TodayCore {
    var page: TodayPage
    var away = false
    /// how each input is answered: by default, the section as it is now, with the input done to it
    var answer: ((String, String, JSONValue) -> TodayAnswer)?
    private(set) var inputs: [JSONValue] = []
    private(set) var reads: [[String]?] = []
    private var named = 0

    init(page: TodayPage) { self.page = page }

    func today(sections: [String]?, available: Bool) async throws -> TodayPage {
        if away { throw URLError(.notConnectedToInternet) }
        reads.append(sections)
        guard let sections else { return page }
        var some = page
        some.sections = page.sections.filter { sections.contains($0.id) }
        return some
    }

    func todayInput(section: String, block: String, input: JSONValue) async throws -> TodayAnswer {
        if away { throw URLError(.notConnectedToInternet) }
        inputs.append(input)
        if let answer { return answer(section, block, input) }
        var done = input
        if case .object(var o) = input, o["kind"] == .string("add") {     // core names the new one
            named += 1
            o["temp"] = .string("todo_\(100 + named)")
            done = .object(o)
        }
        page = TodayInputs.apply(TodayInput(section: section, block: block, input: done), to: page)
        return .took(page.sections.first { $0.id == section }!)
    }
}
