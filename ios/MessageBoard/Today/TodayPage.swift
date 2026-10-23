import Foundation

// Today as core sends it (docs/dev/today.md; James, thread 7945): sections in your order, core's own as
// blocks (PaneBlocks.swift draws them, in Today's look) and extensions' as panes the node draws. Your
// todos, kept in core, and their history by day. Shared with the Mac.

/// `GET …/today`: the day it's for (in your zone), its version, and the sections in your order.
struct TodayPage: Codable, Equatable {
    var day: String
    var version: Int
    var sections: [TodaySection]
    /// with `?available=1`: every section you could add (Edit Today)
    var available: [TodayOffer]?

    /// `app.today.sections` when it isn't set
    static let defaultOrder = ["rings", "needs_you", "todos", "done"]
    /// core's own sections, which come with their blocks
    static let coreSections: Set<String> = Set(defaultOrder)

    /// These sections as core sent them again (`?sections=`, an input's answer), each in its place; the
    /// rest as they were.
    func with(_ newer: [TodaySection], version: Int? = nil) -> TodayPage {
        var page = self
        for s in newer {
            if let i = page.sections.firstIndex(where: { $0.id == s.id }) { page.sections[i] = s }
        }
        if let version { page.version = max(page.version, version) }
        return page
    }
}

/// One section: core's with `blocks`, an extension's with `pane`.
struct TodaySection: Codable, Equatable, Identifiable {
    let id: String
    var title: String?
    /// blocks, version 2 (panes.md), as core sent them
    var blocks: JSONValue?
    var pane: TodayPane?

    var isCore: Bool { blocks != nil }
}

/// An extension's section: one of its `[[panes]]`, opened on `target` (PaneHub).
struct TodayPane: Codable, Equatable, Hashable {
    let ext: String
    let pane: String
    var target: JSONValue?

    enum CodingKeys: String, CodingKey {
        case ext = "extension", pane, target
    }

    var request: PaneRequest { PaneRequest(ext: ext, open: pane, target: target ?? .object([:])) }
}

/// A section you could add: core's or an extension's (`from`: "core" or the extension's id).
struct TodayOffer: Codable, Equatable, Identifiable, Hashable {
    let id: String
    let title: String
    var from: String?
}

/// One of your todos (today.md, "Todos").
struct Todo: Codable, Equatable, Identifiable, Hashable {
    let id: String
    var text: String
    var link: String?
    var position: Double
    var createdAt: String
    var doneAt: String?

    enum CodingKeys: String, CodingKey {
        case id, text, link, position
        case createdAt = "created_at"
        case doneAt = "done_at"
    }

    var done: Bool { doneAt != nil }
}

/// A day's todos: those done that day, and those open at its end (today: every open one).
struct TodoDay: Codable, Equatable {
    let day: String
    var open: [Todo]
    var done: [Todo]
}

/// How many were done and left open on a day, for the history's day picker.
struct TodoDayCount: Codable, Equatable, Identifiable, Hashable {
    let day: String
    let done: Int
    let open: Int

    var id: String { day }
}

/// What core made of an input: taken (the section again), or refused and why.
enum TodayAnswer: Equatable {
    case took(TodaySection)
    case refused(String)
}

enum TodayDay {
    /// A day as core names them, `2026-10-12`, in this device's zone.
    static func name(_ date: Date, zone: TimeZone = .current) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = zone
        let c = cal.dateComponents([.year, .month, .day], from: date)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }

    /// The start of a day core named, in this device's zone.
    static func date(_ name: String, zone: TimeZone = .current) -> Date? {
        let parts = name.split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return nil }
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = zone
        return cal.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2]))
    }
}

// MARK: as the typed API answers them (TYPES-11)

extension TodayPage {
    /// GetToday's answer: each of core's sections with its blocks back as blocks v2 (TypedBlocks), avatars by handle.
    init(_ r: Components.Schemas.GetTodayResponse) {
        let linked = Linked(r.linked)
        self.init(day: BoardV1.day(r.today?.day) ?? TodayDay.name(.now), version: r.today?.version?.number ?? 0,
                  sections: (r.today?.sections ?? []).compactMap { TodaySection($0, linked: linked) },
                  available: r.available.map { $0.compactMap { TodayOffer($0) } })
    }

    /// What a section's block sent (`{"kind": "check", "item": "todo_12"}`, PaneBlocks' input) as InputTodaySection
    /// takes it; nil for a kind it doesn't.
    static func input(_ e: JSONValue) -> Components.Schemas.TodayInput? {
        guard let o = e.object, let kind = o["kind"]?.string else { return nil }
        let item = o["item"]?.string, text = o["text"]?.string
        switch kind {
        case "check": return .init(check: .init(item: item))
        case "uncheck": return .init(uncheck: .init(item: item))
        case "delete": return .init(delete: .init(item: item))
        case "add": return .init(add: .init(after: o["after"]?.string, text: text))
        case "edit": return .init(edit: .init(item: item, text: text))
        case "move": return .init(move: .init(after: o["after"]?.string, before: o["before"]?.string, item: item))
        case "swipe": return .init(swipe: .init(action: o["action"]?.string, item: item))
        default: return nil
        }
    }
}

extension TodaySection {
    /// core's section with its blocks, or an extension's with its pane
    init?(_ s: Components.Schemas.TodaySection, linked: Linked) {
        guard let id = s.id else { return nil }
        let pane = s.pane.flatMap { TodayPane($0) }
        self.init(id: id, title: s.title,
                  blocks: pane == nil ? .array((s.blocks ?? []).compactMap { TypedBlocks.dict($0, linked: linked) }) : nil,
                  pane: pane)
    }
}

extension TodayPane {
    init?(_ p: Components.Schemas.TodayPane) {
        guard let ext = p._extension?.value, let pane = p.pane else { return nil }
        self.init(ext: ext, pane: pane, target: p.target.flatMap { V1Models.json($0) })
    }
}

extension TodayOffer {
    init?(_ a: Components.Schemas.TodayAvailable) {
        guard let id = a.id else { return nil }
        self.init(id: id, title: a.title ?? id, from: a._extension?.value ?? "core")
    }
}

extension Todo {
    init?(_ t: Components.Schemas.Todo) {
        guard let id = t.id?.value else { return nil }
        self.init(id: id, text: t.text ?? "", link: t.link, position: t.position ?? 0,
                  createdAt: t.createdAt.map(Self.stamp) ?? "", doneAt: t.doneAt.map(Self.stamp))
    }

    /// a time as the model keeps it, as /v1 sent it
    static func stamp(_ d: Date) -> String { (try? ProtoDates().encode(d)) ?? "" }
}

extension TodoDay {
    init(_ r: Components.Schemas.ListTodosResponse) {
        self.init(day: BoardV1.day(r.day) ?? TodayDay.name(.now), open: (r.open ?? []).compactMap { Todo($0) },
                  done: (r.done ?? []).compactMap { Todo($0) })
    }
}

extension TodoDayCount {
    init?(_ d: Components.Schemas.TodoDay) {
        guard let day = BoardV1.day(d.day) else { return nil }
        self.init(day: day, done: Int(d.done ?? 0), open: Int(d.open ?? 0))
    }
}

// The days Today's answers carry (google.type.Date), each its own type in core's spec.
extension Components.Schemas.Today.DayPayload: TypedDay {}
extension Components.Schemas.TodoDay.DayPayload: TypedDay {}
extension Components.Schemas.ListTodosResponse.DayPayload: TypedDay {}
