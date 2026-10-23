import Foundation

// What every typed call shares (TYPES-11, docs/dev/types.md): protobuf's standard JSON as the generated client reads
// it, turned into what the apps' own models hold (Int ids, kinds as today's words, times as seconds). The adapters
// (BoardV1+*.swift, V1Models.swift) use these, so the screens keep drawing what they drew from /v1.

/// An id: its own message on the wire (`{"value": "post_1803"}`), one type per kind of object (ids.proto). Each
/// generated id conforms in TypedIds.swift, with its prefix; an id that's a name (a machine's, an extension's) has none.
protocol TypedId: Hashable, Sendable {
    var value: String? { get }
    init(value: String?)
    static var prefix: String? { get }
}

extension TypedId {
    /// core's number in it (`post_1803` -> 1803), as the apps' models keep ids; nil for another kind's or a name
    var number: Int? {
        guard let value, let prefix = Self.prefix, value.hasPrefix(prefix + "_") else { return nil }
        return Int(value.dropFirst(prefix.count + 1))
    }

    /// The id of core's number `n` (`PostId(1803)` is `post_1803`).
    init(_ n: Int) { self.init(value: "\(Self.prefix ?? "")_\(n)") }

    /// The id of a value as /v1 and the apps' strings carry it (`"post_1803"`, a machine's name).
    init(_ value: String) { self.init(value: value) }
}

extension BoardV1 {
    /// A kind or a state, as the apps' models keep it: `CATEGORY_REVIEW` -> `review`, `STATE_IN_PROGRESS` with
    /// `STATE_` -> `in_progress`. An open list (rule 3): a value a newer core adds reads as its own word, never fails.
    /// The unset value (`…_UNSPECIFIED`) and a missing one are nil.
    static func word(_ value: String?, _ prefix: String) -> String? {
        guard let value, !value.isEmpty else { return nil }
        let word = (value.hasPrefix(prefix) ? String(value.dropFirst(prefix.count)) : value).lowercased()
        return word == "unspecified" ? nil : word
    }

    /// The other way: a word the apps keep as the enum value core takes (`review` with `CATEGORY_` -> `CATEGORY_REVIEW`).
    static func enumValue(_ word: String, _ prefix: String) -> String {
        word.hasPrefix(prefix) ? word : prefix + word.uppercased()
    }

    /// A time as the apps' models keep it: seconds since 1970.
    static func seconds(_ date: Date?) -> Double? { date?.timeIntervalSince1970 }

    /// A typed message read from protobuf's JSON outside the client (an event, a stand-in's answer in a test), with
    /// times as the client reads them (ProtoDates): a plain JSONDecoder takes a date only as a number.
    static func decode<T: Decodable>(_ type: T.Type, from data: Data) throws -> T {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .custom { d in try ProtoDates().decode(d.singleValueContainer().decode(String.self)) }
        return try decoder.decode(type, from: data)
    }

    /// core's number in an id (`post_1803` -> 1803): the typed form of `number(_ id: String?)`.
    static func number(_ id: (any TypedId)?) -> Int? { id?.number }

    /// A day as the apps' models keep it, `2026-10-24`; nil for none, or an unset one (zeros).
    static func day(_ d: (any TypedDay)?) -> String? {
        guard let d, let year = d.year, let month = d.month, let day = d.day, year > 0, month > 0, day > 0 else { return nil }
        return String(format: "%04d-%02d-%02d", year, month, day)
    }

    /// The other way: `2026-10-24` as the field's own day type; nil for nil, or text that isn't a day.
    static func day<T: TypedDay>(_ text: String?) -> T? {
        let parts = (text ?? "").prefix(10).split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return nil }
        return T(day: parts[2], month: parts[1], year: parts[0])
    }
}

/// A day (google.type.Date, `{"year", "month", "day"}`). Core's spec writes it inline in each field, so each field has
/// its own type; each conforms where its area reads it (`extension Components.Schemas.Work.StartPayload: TypedDay {}`).
protocol TypedDay {
    var year: Int? { get }
    var month: Int? { get }
    var day: Int? { get }
    init(day: Int?, month: Int?, year: Int?)
}

/// A response's `Linked`: the summaries of what its messages name, once each, found by id. The members also go to
/// the Directory, so a post's author draws with their picture as before.
struct Linked {
    let members: [String: Components.Schemas.MemberSummary]
    let threads: [String: Components.Schemas.ThreadSummary]
    let channels: [String: Components.Schemas.ChannelSummary]
    let posts: [String: Components.Schemas.PostSummary]
    let tasks: [String: Components.Schemas.TaskSummary]
    let epics: [String: Components.Schemas.EpicSummary]
    let projects: [String: Components.Schemas.ProjectSummary]
    let files: [String: Components.Schemas.FileSummary]

    init(_ l: Components.Schemas.Linked?) {
        func byId<T>(_ list: [T]?, _ id: (T) -> String?) -> [String: T] {
            Dictionary((list ?? []).compactMap { x in id(x).map { ($0, x) } }, uniquingKeysWith: { first, _ in first })
        }
        members = byId(l?.members) { $0.id?.value }
        threads = byId(l?.threads) { $0.id?.value }
        channels = byId(l?.channels) { $0.id?.value }
        posts = byId(l?.posts) { $0.id?.value }
        tasks = byId(l?.tasks) { $0.id?.value }
        epics = byId(l?.epics) { $0.id?.value }
        projects = byId(l?.projects) { $0.id?.value }
        files = byId(l?.files) { $0.id?.value }
    }

    /// Several pages' summaries as one (a list read a page at a time).
    init(merging pages: [Components.Schemas.Linked]) {
        func all<T>(_ list: (Components.Schemas.Linked) -> [T]?) -> [T] { pages.flatMap { list($0) ?? [] } }
        self.init(Components.Schemas.Linked(channels: all(\.channels), epics: all(\.epics), files: all(\.files),
                                            members: all(\.members), posts: all(\.posts), projects: all(\.projects),
                                            tasks: all(\.tasks), threads: all(\.threads)))
    }

    static let none = Linked(nil)

    func member(_ id: Components.Schemas.MemberId?) -> Components.Schemas.MemberSummary? { id?.value.flatMap { members[$0] } }
    func thread(_ id: Components.Schemas.ThreadId?) -> Components.Schemas.ThreadSummary? { id?.value.flatMap { threads[$0] } }
    func channel(_ id: Components.Schemas.ChannelId?) -> Components.Schemas.ChannelSummary? { id?.value.flatMap { channels[$0] } }
    func post(_ id: Components.Schemas.PostId?) -> Components.Schemas.PostSummary? { id?.value.flatMap { posts[$0] } }
    func task(_ id: Components.Schemas.TaskId?) -> Components.Schemas.TaskSummary? { id?.value.flatMap { tasks[$0] } }
    func epic(_ id: Components.Schemas.EpicId?) -> Components.Schemas.EpicSummary? { id?.value.flatMap { epics[$0] } }
    func project(_ id: Components.Schemas.ProjectId?) -> Components.Schemas.ProjectSummary? { id?.value.flatMap { projects[$0] } }
    func file(_ id: Components.Schemas.FileId?) -> Components.Schemas.FileSummary? { id?.value.flatMap { files[$0] } }
}
