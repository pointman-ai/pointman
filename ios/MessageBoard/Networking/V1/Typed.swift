import Foundation

// What every typed call shares (TYPES-11, docs/dev/types.md): protobuf's standard JSON as the generated client reads
// it, turned into what the apps' own models hold (Int ids, kinds as today's words, times as seconds). The adapters
// (BoardV1+*.swift, V1Models.swift) use these, so the screens keep drawing what they drew from /v1.

/// A reference to an object: its own message on the wire, one type per kind (refs.proto; TYPES-20): `id`, core's,
/// which never changes, and `name`, the way people write it. An answer gives both; a request gives either, or both when
/// they name the same thing. Each generated ref conforms in TypedIds.swift, with its id's prefix.
protocol TypedRef: Hashable, Sendable {
    var id: String? { get }
    var name: String? { get }
    init(id: String?, name: String?)
    static var prefix: String? { get }
}

extension TypedRef {
    /// core's number in its id (`post_1803` -> 1803), as the apps' models keep ids; nil without one
    var number: Int? {
        guard let id, let prefix = Self.prefix, id.hasPrefix(prefix + "_") else { return nil }
        return Int(id.dropFirst(prefix.count + 1))
    }

    /// What a person reads: its name, else its id.
    var shown: String? { name.flatMap { $0.isEmpty ? nil : $0 } ?? id.flatMap { $0.isEmpty ? nil : $0 } }

    /// The ref of core's number `n` (`PostRef(1803)` is `post_1803`).
    init(_ n: Int) { self.init(id: "\(Self.prefix ?? "")_\(n)", name: nil) }

    /// The ref of a string the apps keep: its id when it's shaped like one (`post_1803`), else its name (`MB-12`,
    /// `mac-m4`), since a name is never shaped like an id (refs.proto).
    init(_ text: String) {
        if let prefix = Self.prefix, text.hasPrefix(prefix + "_"), Int(text.dropFirst(prefix.count + 1)) != nil {
            self.init(id: text, name: nil)
        } else {
            self.init(id: nil, name: text)
        }
    }
}

/// Machines by core's id (TYPES-19, TYPES-20; shipwright, thread 24392 [24491]: "key machines by id and only show
/// name"): the apps store and compare `machine_N`, and draw the hostname the refs they read last carried, since a
/// machine can be renamed. A hostname kept from before is read as its id once a ref has named it; one core no longer
/// knows (renamed since) stays as written and shows as gone, rather than failing.
final class MachineNames: @unchecked Sendable {
    static let shared = MachineNames()
    init() {}
    private let lock = NSLock()
    private var names: [String: String] = [:]     // id -> its name now
    private var ids: [String: String] = [:]       // a name -> its id

    /// A machine ref from core: its id, and its name learned.
    func key(_ ref: Components.Schemas.MachineRef?) -> String? {
        guard let ref else { return nil }
        if let id = ref.id, !id.isEmpty {
            if let name = ref.name, !name.isEmpty { learn(id: id, name: name) }
            return id
        }
        return ref.name.flatMap { $0.isEmpty ? nil : key(stored: $0) }
    }

    func learn(id: String, name: String) {
        lock.withLock {
            if let old = names[id], old != name { ids[old] = nil }       // renamed: its old name no longer finds it
            names[id] = name
            ids[name] = id
        }
    }

    /// A machine as something kept it (a layout, a setting, a link in an older post): its id, or its id once a ref
    /// has named that hostname; else as written.
    func key(stored: String) -> String { Self.isId(stored) ? stored : lock.withLock { ids[stored] } ?? stored }

    /// What a person reads: its name now; a hostname no ref has named, as written.
    func name(_ key: String) -> String { Self.isId(key) ? lock.withLock { names[key] } ?? key : key }

    /// Core has named it: an id with a name, or a hostname that's some machine's name now.
    func known(_ key: String) -> Bool { lock.withLock { Self.isId(key) ? names[key] != nil : ids[key] != nil } }

    /// Everything learned forgotten, as on a fresh board: a test that teaches it a machine puts it back so.
    func forget() { lock.withLock { names = [:]; ids = [:] } }

    static func isId(_ s: String) -> Bool { s.hasPrefix("machine_") && Int(s.dropFirst(8)) != nil }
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
    static func number(_ id: (any TypedRef)?) -> Int? { id?.number }

    /// A day (google.type.Date, `{"year", "month", "day"}`) as the apps' models keep it, `2026-10-24`; nil for none, or
    /// an unset one (zeros).
    static func day(_ d: Components.Schemas.Date?) -> String? {
        guard let d, let year = d.year, let month = d.month, let day = d.day, year > 0, month > 0, day > 0 else { return nil }
        return String(format: "%04d-%02d-%02d", year, month, day)
    }

    /// The other way: `2026-10-24` as a typed day; nil for nil, or text that isn't a day.
    static func day(_ text: String?) -> Components.Schemas.Date? {
        let parts = (text ?? "").prefix(10).split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3 else { return nil }
        return Components.Schemas.Date(day: parts[2], month: parts[1], year: parts[0])
    }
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
    /// a file's summaries, one for each version something here pins, beside the latest's
    let fileVersions: [String: [Components.Schemas.FileSummary]]
    /// workflows and their runs (MB-657): their pills' state, which also goes to WorkflowStates for every pill
    let workflows: [String: Components.Schemas.WorkflowSummary]
    let workflowRuns: [String: Components.Schemas.WorkflowRunSummary]
    /// every other kind a reference names, each with its state (MB-659): what PostRefs draws them with
    let refs: Components.Schemas.Linked?

    init(_ l: Components.Schemas.Linked?) {
        func byId<T>(_ list: [T]?, _ id: (T) -> String?) -> [String: T] {
            Dictionary((list ?? []).compactMap { x in id(x).map { ($0, x) } }, uniquingKeysWith: { first, _ in first })
        }
        members = byId(l?.members) { $0.id }
        threads = byId(l?.threads) { $0.id }
        channels = byId(l?.channels) { $0.id }
        posts = byId(l?.posts) { $0.id }
        tasks = byId(l?.tasks) { $0.id }
        epics = byId(l?.epics) { $0.id }
        projects = byId(l?.projects) { $0.id }
        files = byId(l?.files) { $0.id }
        fileVersions = Dictionary(grouping: (l?.files ?? []).filter { $0.id != nil }) { $0.id ?? "" }
        workflows = byId(l?.workflows) { $0.id }
        workflowRuns = byId(l?.workflowRuns) { $0.id }
        refs = l
        WorkflowStates.note(l)
    }

    /// Several pages' summaries as one (a list read a page at a time).
    init(merging pages: [Components.Schemas.Linked]) {
        func all<T>(_ list: (Components.Schemas.Linked) -> [T]?) -> [T] { pages.flatMap { list($0) ?? [] } }
        self.init(Components.Schemas.Linked(approvals: all(\.approvals), calls: all(\.calls), channels: all(\.channels),
                                            epics: all(\.epics), extensions: all(\.extensions), files: all(\.files),
                                            initiatives: all(\.initiatives), jobs: all(\.jobs), machines: all(\.machines),
                                            members: all(\.members), milestones: all(\.milestones), needRecords: all(\.needRecords),
                                            panes: all(\.panes), posts: all(\.posts), projects: all(\.projects), runs: all(\.runs),
                                            secrets: all(\.secrets), sprints: all(\.sprints), tasks: all(\.tasks),
                                            terminals: all(\.terminals), threads: all(\.threads), workflowRuns: all(\.workflowRuns),
                                            workflows: all(\.workflows)))
    }

    static let none = Linked(nil)

    /// These summaries with what an answer holds whole added: core links only what an answer doesn't carry in full
    /// (convert.linked's `found - present`), so GetThread's own thread, a search's threads and a page's own posts aren't
    /// in its Linked, though a post names its thread and a reply the post it answers.
    func holding(threads more: [Components.Schemas.Thread] = [], posts held: [Components.Schemas.Post] = []) -> Linked {
        guard !more.isEmpty || !held.isEmpty else { return self }
        func preview(_ p: Components.Schemas.Post) -> String? { (p.blocks ?? []).lazy.compactMap { $0.text?.markdown }.first }
        return Linked(Components.Schemas.Linked(
            approvals: refs?.approvals, calls: refs?.calls,
            channels: Array(channels.values), epics: Array(epics.values), extensions: refs?.extensions,
            files: fileVersions.values.flatMap { $0 }, initiatives: refs?.initiatives, jobs: refs?.jobs, machines: refs?.machines,
            members: Array(members.values), milestones: refs?.milestones, needRecords: refs?.needRecords, panes: refs?.panes,
            posts: Array(posts.values) + held.map { .init(author: $0.author, createdAt: $0.createdAt, id: $0.id, preview: preview($0), thread: $0.thread) },
            projects: Array(projects.values), runs: refs?.runs, secrets: refs?.secrets, sprints: refs?.sprints, tasks: Array(tasks.values),
            terminals: refs?.terminals,
            threads: Array(threads.values) + more.map { .init(channel: $0.channel, id: $0.id, title: $0.title) },
            workflowRuns: Array(workflowRuns.values), workflows: Array(workflows.values)))
    }

    func member(_ id: Components.Schemas.MemberRef?) -> Components.Schemas.MemberSummary? { id?.id.flatMap { members[$0] } }
    func thread(_ id: Components.Schemas.ThreadRef?) -> Components.Schemas.ThreadSummary? { id?.id.flatMap { threads[$0] } }
    func channel(_ id: Components.Schemas.ChannelRef?) -> Components.Schemas.ChannelSummary? { id?.id.flatMap { channels[$0] } }
    func post(_ id: Components.Schemas.PostRef?) -> Components.Schemas.PostSummary? { id?.id.flatMap { posts[$0] } }
    func task(_ id: Components.Schemas.TaskRef?) -> Components.Schemas.TaskSummary? { id?.id.flatMap { tasks[$0] } }
    /// the task an item names; nil for an epic, a project or an initiative
    func task(_ item: Components.Schemas.ItemRef?) -> Components.Schemas.TaskSummary? { item?.id.flatMap { tasks[$0] } }
    func epic(_ id: Components.Schemas.EpicRef?) -> Components.Schemas.EpicSummary? { id?.id.flatMap { epics[$0] } }
    func project(_ id: Components.Schemas.ProjectRef?) -> Components.Schemas.ProjectSummary? { id?.id.flatMap { projects[$0] } }
    func file(_ id: Components.Schemas.FileRef?) -> Components.Schemas.FileSummary? { id?.id.flatMap { files[$0] } }
    func workflow(_ id: Components.Schemas.WorkflowRef?) -> Components.Schemas.WorkflowSummary? { id?.id.flatMap { workflows[$0] } }
    func summaries(of id: Components.Schemas.FileRef?) -> [Components.Schemas.FileSummary] { id?.id.flatMap { fileVersions[$0] } ?? [] }
}

extension BoardV1 {
    /// protobuf's standard JSON as the generated types write it, outside the client: a plain request's body (a workflow's
    /// save), and a value the apps keep as JSONValue (a setting, a pane's target) on its way into a generated type
    /// (`decode`).
    static let protoEncoder: JSONEncoder = {
        let e = JSONEncoder()
        e.dateEncodingStrategy = .custom { date, encoder in
            var c = encoder.singleValueContainer()
            try c.encode(try ProtoDates().encode(date))
        }
        e.outputFormatting = .sortedKeys
        return e
    }()

    /// A generated value as the apps' JSONValue (a Struct's settings, a workflow's event).
    static func plain(_ value: some Encodable) -> JSONValue? {
        (try? protoEncoder.encode(value)).flatMap { try? JSONDecoder().decode(JSONValue.self, from: $0) }
    }

    /// A Duration as protobuf's JSON says it (`"1.500s"`), in seconds: a note's timecode, a rendition's length.
    static func duration(_ text: String?) -> Double? {
        guard let text, text.hasSuffix("s") else { return nil }
        return Double(text.dropLast())
    }

    /// Seconds as a Duration's JSON (`1.5` -> `"1.500000s"`), to the microsecond.
    static func duration(_ seconds: Double) -> String { String(format: "%.6fs", seconds) }
}
