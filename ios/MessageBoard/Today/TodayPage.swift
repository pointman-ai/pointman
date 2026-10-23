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
    /// core's own sections, which come with their blocks: the default ones, and Pinned (MB-624), which core offers to add
    static let coreSections: Set<String> = Set(defaultOrder + ["pinned"])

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
