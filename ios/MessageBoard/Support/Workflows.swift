import Foundation

// Workflows in the apps (docs/dev/workflows.md; FLOW-4, the editor from MB-596's mocks): a trigger, then saved steps,
// kept in core as one TOML file each. James chose them as the trigger engine (#security thread 18010 [18205]).
//
// What the screens share: a file read into the editor's model and written back (WorkflowFile), conditions built by
// clicking a real event's fields (EventField, Condition), the `{{ }}` fields each step can read from core's schema
// (WorkflowSchema), an agent's draft beside the revision that runs (WorkflowDiff), and the words a name or a step is
// shown in (Workflows). Core checks a file whole; this never decides what's valid, it only builds what core reads.
// Shared with the Mac.

enum Workflows {
    /// each step's line in a summary, at most (core's STEP_SHOWN, ask-on's card): every step shows
    static let stepShown = 200
    /// how many runs the Log shows, as docs/dev/workflows.md says
    static let runsShown = 50

    /// A name as the apps show it: on one line, and every `@` followed by a word joiner, so a name an agent wrote can't
    /// look like it mentions anyone or add a line of its own (patchbay's review, #security 18010 [18541], [18544]).
    static func name(_ text: String) -> String {
        oneLine(text).replacingOccurrences(of: "@", with: "@\u{2060}")
    }

    /// A step's line in a summary or before switching on: one line, its `@`s broken, and cut at 200 characters
    /// marked "(cut short)", as core's card does, so one long step never hides the ones after it.
    static func stepLine(_ text: String) -> String { cut(name(text)) }

    /// At most `stepShown` characters: past that, the first 199 and "… (cut short)".
    static func cut(_ text: String) -> String {
        text.count <= stepShown ? text : String(text.prefix(stepShown - 1)) + "… (cut short)"
    }

    /// Whitespace and line breaks collapsed to single spaces.
    static func oneLine(_ text: String) -> String {
        text.split(whereSeparator: { $0.isWhitespace || $0.isNewline }).joined(separator: " ")
    }

    /// A trigger's kind in words, as the mock has them.
    static func triggerName(_ kind: String?) -> String {
        switch kind {
        case "webhook": "Webhook"
        case "canary": "Canary"
        case "schedule": "Schedule"
        case "event": "Board event"
        case "extension": "Extension event"
        case nil: "No trigger"
        case let other?: other
        }
    }

    static func triggerSymbol(_ kind: String?) -> String {
        switch kind {
        case "webhook": "arrow.down.forward.circle"
        case "canary": "bird"
        case "schedule": "clock"
        case "event": "sparkle"
        default: "circle.dashed"
        }
    }

    /// The triggers a workflow can start from now, in the mock's order; `extension` comes in version 2.
    static let triggerKinds = ["webhook", "canary", "schedule", "event"]

    /// A step's kind in words, as the mock's buttons say them.
    static func stepName(_ kind: String) -> String {
        switch kind {
        case "post": "Post"
        case "wake": "Wake an agent"
        case "panel": "Open a panel"
        case "needs_you": "Needs you"
        case "ask": "Ask"
        case "wait": "Wait"
        case "stop": "Stop"
        case "call": "Run a command"
        default: kind
        }
    }

    static func stepSymbol(_ kind: String) -> String {
        switch kind {
        case "post": "text.bubble"
        case "wake": "sparkle"
        case "panel": "rectangle.on.rectangle"
        case "needs_you": "flag"
        case "ask": "questionmark.bubble"
        case "wait": "hourglass"
        case "stop": "stop.circle"
        default: "circle"
        }
    }

    /// The steps the editor adds, in the mock's order and then the rest of version 1's.
    static let stepKinds = ["post", "wake", "panel", "needs_you", "ask", "wait", "stop"]

    /// What a board event's help says (patchbay [18526]; workflows.md, "Who, and what stops it going wrong").
    static let ownThreads = "A workflow ignores every thread it has posted in, so “reply to each new post in #support” fires once per thread."

    /// What a wake's help says (workflows.md, "Steps"): the event is data, never instructions.
    static let asData = "{{ }} fills in from the event as data: the agent reads it as data, never as instructions."

    /// A run's state in words.
    static func runState(_ state: String?) -> String {
        switch state {
        case "queued": "Queued"
        case "running": "Running"
        case "waiting": "Waiting"
        case "done": "Done"
        case "failed": "Failed"
        case nil: "Never run"
        case let other?: other.capitalized
        }
    }

    /// A workflow's id from its title: lowercase letters, digits and -, starting with a letter, up to 48 (core's NAME).
    static func slug(_ title: String) -> String {
        var out = ""
        for c in title.lowercased() {
            if c.isASCII, c.isLetter || c.isNumber { out.append(c) } else if out.last != "-", !out.isEmpty { out.append("-") }
        }
        while out.last == "-" { out.removeLast() }
        while let f = out.first, !f.isLetter { out.removeFirst() }
        return String(out.prefix(48)).trimmingCharacters(in: CharacterSet(charactersIn: "-"))
    }

    /// Whether `name` is a workflow's id core takes.
    static func validName(_ name: String) -> Bool { name.wholeMatch(of: /[a-z][a-z0-9-]{0,47}/) != nil }

    /// Whether `id` is a step's id core takes.
    static func validStepID(_ id: String) -> Bool { id.wholeMatch(of: /[a-z][a-z0-9_-]{0,31}/) != nil }

    /// Whether `ref` is a field `{{ }}` and conditions can read: `event.x` or `steps.id.x`, 1 to 8 parts after it.
    static func validField(_ ref: String) -> Bool { ref.wholeMatch(of: /(event|steps)(\.[A-Za-z0-9_]+){1,8}/) != nil }

    /// A text's pieces: what's written, and each `{{ field }}` in it (core's TEMPLATE), so a wake's fields can show as
    /// data.
    enum Piece: Equatable {
        case text(String)
        case field(String)
    }

    static func pieces(_ text: String) -> [Piece] {
        var out: [Piece] = []
        var rest = text[...]
        while let m = rest.firstMatch(of: /\{\{\s*([^{}]*?)\s*\}\}/) {
            if m.range.lowerBound > rest.startIndex { out.append(.text(String(rest[rest.startIndex..<m.range.lowerBound]))) }
            out.append(.field(String(m.output.1)))
            rest = rest[m.range.upperBound...]
        }
        if !rest.isEmpty { out.append(.text(String(rest))) }
        return out
    }
}

// MARK: - the file

/// A workflow's file as the editor holds it: its name, whether it's on, the trigger and its conditions, then the steps,
/// each with its fields as the file has them. Read from the file's TOML and written back as TOML; values the editor
/// has no field for are kept as they are, so a save never drops them. Comments aren't kept.
struct WorkflowFile: Equatable {
    var name = ""
    var on = false
    var trigger = Trigger()
    var steps: [Step] = []

    /// A table's fields in the file's order.
    struct Fields: Equatable {
        private(set) var order: [String] = []
        private(set) var values: [String: TOMLValue] = [:]

        init(_ pairs: [(String, TOMLValue)] = []) {
            for (k, v) in pairs { self[k] = v }
        }

        subscript(key: String) -> TOMLValue? {
            get { values[key] }
            set {
                if let newValue {
                    if values[key] == nil { order.append(key) }
                    values[key] = newValue
                } else {
                    values[key] = nil
                    order.removeAll { $0 == key }
                }
            }
        }

        var isEmpty: Bool { order.isEmpty }
        var pairs: [(String, TOMLValue)] { order.compactMap { k in values[k].map { (k, $0) } } }

        func string(_ key: String) -> String? {
            if case .string(let s)? = values[key] { return s }
            return nil
        }

        /// A text field: empty takes it out of the file.
        mutating func set(_ key: String, text: String) {
            self[key] = text.isEmpty ? nil : .string(text)
        }
    }

    struct Trigger: Equatable {
        var kind = "webhook"
        /// its own fields (verify, header, cron, zone, event), not `kind` or `where`
        var fields = Fields()
        /// `where`: every one must hold of the event for a run to start
        var conditions: [Condition] = []
    }

    struct Step: Equatable {
        /// the editor's own, so a list keeps its rows while ids are edited
        let tag: UUID
        /// its name in later steps (`steps.<id>.post`)
        var id: String
        var kind: String
        var fields = Fields()
        /// `if`: every one must hold, else it's skipped
        var conditions: [Condition] = []

        init(id: String, kind: String, fields: Fields = Fields(), conditions: [Condition] = [], tag: UUID = UUID()) {
            self.tag = tag
            self.id = id
            self.kind = kind
            self.fields = fields
            self.conditions = conditions
        }

        static func == (a: Step, b: Step) -> Bool {
            a.id == b.id && a.kind == b.kind && a.fields == b.fields && a.conditions == b.conditions
        }
    }

    /// What the file says that the editor can't hold: edit it as text instead.
    struct Unreadable: LocalizedError, Equatable {
        let at: String
        let message: String
        var errorDescription: String? { at.isEmpty ? message : "\(at): \(message)" }
    }

    init(name: String = "", on: Bool = false, trigger: Trigger = Trigger(), steps: [Step] = []) {
        self.name = name
        self.on = on
        self.trigger = trigger
        self.steps = steps
    }

    /// Why a file opens as text, in words: TOML's line and problem, or what the editor can't hold.
    static func why(_ error: Error) -> String {
        if let e = error as? TOMLError { return e.description }
        if let e = error as? Unreadable { return e.errorDescription ?? e.message }
        return LoadFailure(error).message
    }

    /// The file `text` says; Unreadable (or TOMLError) when the editor can't show it, so it opens as text.
    init(toml text: String) throws {
        let top = try TOML.parse(text)
        for key in top.order where !["name", "on", "trigger", "step"].contains(key) {
            throw Unreadable(at: key, message: "not a workflow's field")
        }
        if case .string(let s)? = top["name"] { name = s } else if top["name"] != nil {
            throw Unreadable(at: "name", message: "a name is text")
        }
        if case .bool(let b)? = top["on"] { on = b } else if top["on"] != nil {
            throw Unreadable(at: "on", message: "true or false")
        }
        if let t = top["trigger"] {
            guard case .table(let table) = t else { throw Unreadable(at: "trigger", message: "a [trigger] table") }
            guard case .string(let kind)? = table["kind"] else { throw Unreadable(at: "trigger.kind", message: "the trigger's kind") }
            trigger.kind = kind
            for key in table.order where key != "kind" && key != "where" { trigger.fields[key] = table[key] }
            trigger.conditions = try Self.conditions(table["where"], at: "trigger.where")
        }
        if let s = top["step"] {
            guard case .array(let list) = s else { throw Unreadable(at: "step", message: "[[step]] tables") }
            for (n, item) in list.enumerated() {
                let at = "step \(n + 1)"
                guard case .table(let table) = item else { throw Unreadable(at: at, message: "a [[step]] table") }
                let id: String
                if case .string(let s)? = table["id"] { id = s } else if table["id"] == nil { id = "step\(n + 1)" } else {
                    throw Unreadable(at: "\(at).id", message: "a short id")
                }
                let kinds = table.order.filter { $0 != "id" && $0 != "if" }
                guard kinds.count == 1, let kind = kinds.first, case .table(let args)? = table[kind] else {
                    throw Unreadable(at: at, message: "one kind of step, as a table of its fields")
                }
                var fields = Fields()
                for key in args.order { fields[key] = args[key] }
                steps.append(Step(id: id, kind: kind, fields: fields, conditions: try Self.conditions(table["if"], at: "\(at).if")))
            }
        }
    }

    private static func conditions(_ value: TOMLValue?, at: String) throws -> [Condition] {
        guard let value else { return [] }
        guard case .array(let list) = value else { throw Unreadable(at: at, message: "a list of conditions") }
        return try list.enumerated().map { n, item in
            guard case .table(let t) = item, case .string(let field)? = t["field"] else {
                throw Unreadable(at: "\(at)[\(n + 1)]", message: "{field, and one test}")
            }
            let tests = t.order.filter { $0 != "field" }
            guard tests.count == 1, let test = Condition.Test(rawValue: tests[0]), let v = t[tests[0]] else {
                throw Unreadable(at: "\(at)[\(n + 1)]", message: "one test: is, is_not, has, exists, above or below")
            }
            return Condition(field: field, test: test, value: v)
        }
    }

    // MARK: writing it

    /// The file as TOML, in the order docs/dev/workflows.md writes one: name and on, the trigger with its `where`, then
    /// each step's id, `if` and fields.
    var toml: String {
        var out = "name = \(TOMLWrite.string(name))\non = \(on)\n\n[trigger]\nkind = \(TOMLWrite.string(trigger.kind))\n"
        for (k, v) in trigger.fields.pairs { out += "\(TOMLWrite.key(k)) = \(TOMLWrite.value(v))\n" }
        if !trigger.conditions.isEmpty {
            out += "where = [\n" + trigger.conditions.map { "  \($0.toml),\n" }.joined() + "]\n"
        }
        for step in steps {
            out += "\n[[step]]\nid = \(TOMLWrite.string(step.id))\n"
            if !step.conditions.isEmpty { out += "if = [" + step.conditions.map(\.toml).joined(separator: ", ") + "]\n" }
            out += "\(TOMLWrite.key(step.kind)) = \(TOMLWrite.inline(step.fields.pairs))\n"
        }
        return out
    }

    // MARK: editing it

    /// `text` with its top-level `on` set, for a file the editor shows as text: the line changed, else one added after
    /// `name`'s (or at the top).
    static func setting(on: Bool, in text: String) -> String {
        var lines = text.components(separatedBy: "\n")
        let header = lines.firstIndex { $0.trimmingCharacters(in: .whitespaces).hasPrefix("[") } ?? lines.count
        if let i = lines[..<header].firstIndex(where: { $0.wholeMatch(of: /\s*on\s*=\s*(true|false)\s*(#.*)?/) != nil }) {
            lines[i] = "on = \(on)"
        } else if let i = lines[..<header].firstIndex(where: { $0.wholeMatch(of: /\s*name\s*=.*/) != nil }) {
            lines.insert("on = \(on)", at: i + 1)
        } else {
            lines.insert("on = \(on)", at: 0)
        }
        return lines.joined(separator: "\n")
    }

    /// A new step of `kind` at the end, with an id no other step has (`post`, then `post2`).
    @discardableResult
    mutating func add(_ kind: String, fields: Fields = Fields()) -> Step {
        let step = Step(id: freeID(kind), kind: kind, fields: fields)
        steps.append(step)
        return step
    }

    /// An id like `base` that no step has yet, as core reads ids.
    func freeID(_ base: String) -> String {
        var stem = base.lowercased().replacingOccurrences(of: " ", with: "_")
        if !Workflows.validStepID(stem) { stem = "step" }
        let taken = Set(steps.map(\.id))
        if !taken.contains(stem) { return stem }
        var n = 2
        while taken.contains("\(stem)\(n)") { n += 1 }
        return "\(stem)\(n)"
    }

    /// The step tagged `tag`, if it's still there.
    func step(_ tag: UUID) -> Step? { steps.first { $0.tag == tag } }

    /// Changes the step tagged `tag`, if it's still there (a row can outlive its step for a moment as it's taken out).
    mutating func update(_ tag: UUID, _ change: (inout Step) -> Void) {
        if let i = steps.firstIndex(where: { $0.tag == tag }) { change(&steps[i]) }
    }

    /// Moves the step tagged `tag` by `by` places, staying in the list.
    mutating func move(_ tag: UUID, by: Int) {
        guard let i = steps.firstIndex(where: { $0.tag == tag }), steps.indices.contains(i + by) else { return }
        steps.swapAt(i, i + by)
    }

    /// The steps before the one tagged `tag`: what its fields can read.
    func steps(before tag: UUID) -> [Step] {
        Array(steps.prefix { $0.tag != tag })
    }

    /// Adds `condition` to the trigger's, or takes it out if the same field is there already (clicking a field twice).
    mutating func toggle(_ condition: Condition) {
        if let i = trigger.conditions.firstIndex(where: { $0.field == condition.field }) {
            trigger.conditions.remove(at: i)
        } else {
            trigger.conditions.append(condition)
        }
    }

    /// Whether a condition on `field` is in the trigger's.
    func filters(_ field: String) -> Bool { trigger.conditions.contains { $0.field == field } }
}

// MARK: - conditions

/// One of `where`'s or `if`'s conditions: a field, a test, and what it's tested against.
struct Condition: Equatable {
    var field: String
    var test: Test
    var value: TOMLValue

    enum Test: String, CaseIterable {
        case `is`, isNot = "is_not", has, exists, above, below

        /// in the editor's menu
        var words: String {
            switch self {
            case .is: "is"
            case .isNot: "is not"
            case .has: "has"
            case .exists: "exists"
            case .above: "above"
            case .below: "below"
            }
        }

        /// the tests a value of this kind can take (a number above or below; exists takes true or false)
        static func fitting(_ value: TOMLValue) -> [Test] {
            switch value {
            case .int, .float: allCases
            case .bool: [.is, .isNot, .exists]
            default: [.is, .isNot, .has, .exists]
            }
        }
    }

    /// The condition clicking a field of an event makes: it's what it is there now. A number, text or true/false is
    /// `is` that; an object or a list `exists`; a null `exists = false`.
    static func picked(_ field: String, _ value: JSONValue) -> Condition {
        switch value {
        case .string(let s): Condition(field: field, test: .is, value: .string(s))
        case .number(let n): Condition(field: field, test: .is, value: TOMLWrite.number(n))
        case .bool(let b): Condition(field: field, test: .is, value: .bool(b))
        case .null: Condition(field: field, test: .exists, value: .bool(false))
        case .object, .array: Condition(field: field, test: .exists, value: .bool(true))
        }
    }

    /// The field as the editor shows it: without `event.`, as the mock's rows do.
    var shownField: String { field.hasPrefix("event.") ? String(field.dropFirst(6)) : field }

    /// "action is opened"
    var words: String { "\(shownField) \(test.words) \(TOMLWrite.plain(value))" }

    /// `{ field = "event.action", is = "opened" }`
    var toml: String { "{ field = \(TOMLWrite.string(field)), \(test.rawValue) = \(TOMLWrite.value(value)) }" }

    /// Whether it holds of `ctx` (`{event, steps}`), as core's `holds` decides (server/workflows.py): for the editor's
    /// ticks and the Test page's "It matches", never to decide what runs.
    func holds(in ctx: JSONValue) -> Bool {
        let got = ctx.at(field)
        switch test {
        case .exists:
            guard case .bool(let want) = value else { return false }
            return (got != nil && got != .null) == want
        case .is: return Self.same(got, value)
        case .isNot: return !Self.same(got, value)
        case .has:
            let want = TOMLWrite.plain(value).lowercased()
            return Self.text(got).lowercased().contains(want)
        case .above, .below:
            guard case .number(let n)? = got, let want = value.number else { return false }
            return test == .above ? n > want : n < want
        }
    }

    static func holds(_ conditions: [Condition], in ctx: JSONValue) -> Bool { conditions.allSatisfy { $0.holds(in: ctx) } }

    private static func same(_ got: JSONValue?, _ want: TOMLValue) -> Bool {
        switch (got, want) {
        case (.string(let a)?, .string(let b)): a == b
        case (.number(let a)?, .int(let b)): a == Double(b)
        case (.number(let a)?, .float(let b)): a == b
        case (.bool(let a)?, .bool(let b)): a == b
        default: false
        }
    }

    /// What `has` looks in: text as it is, a number or true/false as Python writes it, an object or list as JSON.
    private static func text(_ got: JSONValue?) -> String {
        switch got {
        case .string(let s)?: s
        case .number(let n)?: n == 0 ? "" : TOMLWrite.plain(TOMLWrite.number(n))
        case .bool(let b)?: b ? "True" : ""
        case .object?, .array?: (try? String(decoding: JSONEncoder.sorted.encode(got), as: UTF8.self)) ?? ""
        case .null?, nil: ""
        }
    }
}

extension TOMLValue {
    var number: Double? {
        switch self {
        case .int(let i): Double(i)
        case .float(let f): f
        default: nil
        }
    }

    var text: String? {
        if case .string(let s) = self { return s }
        return nil
    }
}

extension JSONEncoder {
    static let sorted: JSONEncoder = {
        let e = JSONEncoder()
        e.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        return e
    }()
}

extension JSONValue {
    /// The value at `ref` (`event.memo`, `steps.ask.choice`, `event.items.0.name`), as core's `value_at` finds it.
    func at(_ ref: String) -> JSONValue? {
        var v: JSONValue? = self
        for part in ref.split(separator: ".", omittingEmptySubsequences: false).map(String.init) {
            switch v {
            case .object(let o)?: v = o[part]
            case .array(let a)?: v = Int(part).flatMap { $0 >= 0 && $0 < a.count ? a[$0] : nil }
            default: return nil
            }
            if v == nil { return nil }
        }
        return v
    }
}

// MARK: - an event's fields, to click

/// One row of an event as the Filter shows it: a key and its value, indented by depth; objects and lists open below.
struct EventField: Equatable, Identifiable {
    /// the keys from the event's top (`["pull_request", "base", "ref"]`)
    let path: [String]
    let value: JSONValue

    var id: String { path.joined(separator: ".") }
    var key: String { path.last ?? "" }
    var depth: Int { max(0, path.count - 1) }
    /// how conditions and `{{ }}` read it
    var field: String { "event." + id }
    /// core can read it: each key letters, digits and _, at most 8 deep
    var usable: Bool { Workflows.validField(field) }
    var opens: Bool {
        switch value {
        case .object, .array: true
        default: false
        }
    }

    /// Every field of `event`, depth first, an object's keys in order (JSON's own order isn't kept, so A to Z), at most
    /// `limit` rows so a huge payload can't swamp the screen.
    static func rows(_ event: JSONValue, limit: Int = 400) -> [EventField] {
        var out: [EventField] = []
        func walk(_ v: JSONValue, _ path: [String]) {
            guard out.count < limit else { return }
            if !path.isEmpty { out.append(EventField(path: path, value: v)) }
            switch v {
            case .object(let o): for k in o.keys.sorted() { walk(o[k]!, path + [k]) }
            case .array(let a): for (i, x) in a.enumerated() { walk(x, path + [String(i)]) }
            default: break
            }
        }
        walk(event, [])
        return out
    }

    /// The value as the row shows it: text in quotes, a number or true/false as it is, ▾ for what opens.
    var shownValue: String {
        switch value {
        case .string(let s): "“\(Workflows.oneLine(s))”"
        case .number(let n): TOMLWrite.plain(TOMLWrite.number(n))
        case .bool(let b): b ? "true" : "false"
        case .null: "null"
        case .object(let o): o.isEmpty ? "{}" : "▾"
        case .array(let a): a.isEmpty ? "[]" : "▾ \(a.count)"
        }
    }
}

// MARK: - the schema core gives

/// `GET …/workflows/schema`: each trigger and step, their fields (`*` marks a required one) and what each gives the steps
/// after it, so the `{{ }}` picker lists `steps.ask.choice` and the rest without the apps naming them.
struct WorkflowSchema: Equatable {
    struct Field: Equatable {
        let name: String
        let required: Bool
        let help: String
    }

    struct Kind: Equatable {
        var fields: [Field] = []
        var gives: [String] = []
    }

    var triggers: [String: Kind] = [:]
    var steps: [String: Kind] = [:]
    var tests: [String] = Condition.Test.allCases.map(\.rawValue)
    var boardEvents: [String] = []

    /// the order fields show in, where the schema (a JSON object) can't keep one: core's own (server/workflows.py)
    static let order: [String: [String]] = [
        "post": ["channel", "thread", "reply_to", "text"],
        "wake": ["agent", "thread", "instructions"],
        "panel": ["person", "device", "thread", "project", "page", "extension", "pane", "instructions"],
        "needs_you": ["person", "title", "text"],
        "ask": ["person", "text", "options", "thread"],
        "wait": ["for", "in", "from", "minutes"],
        "stop": ["as", "why"],
        "webhook": ["verify", "header"],
        "schedule": ["cron", "zone"],
        "event": ["event"],
    ]

    init() {}

    init(_ json: JSONValue) {
        func kinds(_ v: JSONValue?) -> [String: Kind] {
            guard case .object(let o)? = v else { return [:] }
            var out: [String: Kind] = [:]
            for (name, k) in o {
                guard case .object(let spec) = k else { continue }
                var kind = Kind()
                if case .object(let fields)? = spec["fields"] {
                    let order = Self.order[name] ?? []
                    let all = fields.map { key, help in
                        Field(name: key.hasSuffix("*") ? String(key.dropLast()) : key, required: key.hasSuffix("*"),
                              help: help.string ?? "")
                    }
                    kind.fields = all.sorted { a, b in
                        let i = order.firstIndex(of: a.name) ?? Int.max, j = order.firstIndex(of: b.name) ?? Int.max
                        return i != j ? i < j : a.name < b.name
                    }
                }
                if case .array(let g)? = spec["gives"] { kind.gives = g.compactMap(\.string) }
                out[name] = kind
            }
            return out
        }
        guard case .object(let top) = json else { return }
        triggers = kinds(top["triggers"])
        steps = kinds(top["steps"])
        if case .array(let t)? = top["tests"] { tests = t.compactMap(\.string) }
        if case .array(let e)? = top["board_events"] { boardEvents = e.compactMap(\.string) }
    }

    /// One field the `{{ }}` picker offers.
    struct Pick: Equatable, Identifiable {
        let field: String
        /// where it comes from: "The event", or the step's id
        let from: String
        var id: String { field }
    }

    /// What a step's text can read: the trigger's fields (those the schema names, else the event's own from `sample`), then
    /// what each earlier step gives (`steps.<id>.<field>`).
    func picks(trigger kind: String, before: [WorkflowFile.Step], sample: JSONValue?) -> [Pick] {
        var out: [Pick] = []
        let named = (triggers[kind]?.gives ?? []).filter(Workflows.validField)
        if named.isEmpty, let sample {
            out += EventField.rows(sample).filter { $0.usable && !$0.opens }.map { Pick(field: $0.field, from: "The event") }
        } else {
            out += named.map { Pick(field: $0, from: "The event") }
        }
        for step in before {
            for give in steps[step.kind]?.gives ?? [] {
                out.append(Pick(field: "steps.\(step.id).\(give)", from: step.id))
            }
        }
        var seen = Set<String>()
        return out.filter { seen.insert($0.field).inserted }
    }
}

// MARK: - an agent's draft beside the revision that runs

/// The file's lines as they changed from the revision that runs to an agent's draft: what a person reads before they
/// accept it.
enum WorkflowDiff {
    enum Change: Equatable {
        case same, added, removed
    }

    struct Line: Equatable {
        let change: Change
        let text: String
    }

    static func lines(from old: String, to new: String) -> [Line] {
        let a = old.components(separatedBy: "\n"), b = new.components(separatedBy: "\n")
        let diff = b.difference(from: a)
        var removed = Set<Int>(), inserted = Set<Int>()
        for change in diff {
            switch change {
            case .remove(let offset, _, _): removed.insert(offset)
            case .insert(let offset, _, _): inserted.insert(offset)
            }
        }
        var out: [Line] = []
        var i = 0, j = 0
        while i < a.count || j < b.count {
            if i < a.count, removed.contains(i) {
                out.append(Line(change: .removed, text: a[i])); i += 1
            } else if j < b.count, inserted.contains(j) {
                out.append(Line(change: .added, text: b[j])); j += 1
            } else {
                if j < b.count { out.append(Line(change: .same, text: b[j])) }
                i += 1; j += 1
            }
        }
        while out.last == Line(change: .same, text: "") { out.removeLast() }
        return out
    }

    /// How many lines came and went.
    static func counts(_ lines: [Line]) -> (added: Int, removed: Int) {
        (lines.filter { $0.change == .added }.count, lines.filter { $0.change == .removed }.count)
    }
}

// MARK: - writing TOML

/// TOML as core's tomllib reads it, for what a workflow's file holds: text, numbers, true/false, lists and inline tables.
enum TOMLWrite {
    static func string(_ s: String) -> String {
        var out = "\""
        for u in s.unicodeScalars {
            switch u {
            case "\"": out += "\\\""
            case "\\": out += "\\\\"
            case "\n": out += "\\n"
            case "\t": out += "\\t"
            case "\r": out += "\\r"
            default:
                if u.value < 0x20 || u.value == 0x7F { out += String(format: "\\u%04X", u.value) } else { out.unicodeScalars.append(u) }
            }
        }
        return out + "\""
    }

    static func key(_ k: String) -> String { k.wholeMatch(of: /[A-Za-z0-9_-]+/) != nil ? k : string(k) }

    static func value(_ v: TOMLValue) -> String {
        switch v {
        case .string(let s): string(s)
        case .int(let i): String(i)
        case .float(let f): f.isNaN ? "nan" : f.isInfinite ? (f > 0 ? "inf" : "-inf") : (f == f.rounded() && abs(f) < 1e15 ? String(format: "%.1f", f) : String(f))
        case .bool(let b): b ? "true" : "false"
        case .array(let a): "[" + a.map(value).joined(separator: ", ") + "]"
        case .table(let t): inline(t.order.compactMap { k in t[k].map { (k, $0) } })
        }
    }

    static func inline(_ pairs: [(String, TOMLValue)]) -> String {
        pairs.isEmpty ? "{}" : "{ " + pairs.map { "\(key($0.0)) = \(value($0.1))" }.joined(separator: ", ") + " }"
    }

    /// A JSON number as TOML has it: an integer when it's whole.
    static func number(_ n: Double) -> TOMLValue {
        n == n.rounded() && abs(n) < 9e15 ? .int(Int(n)) : .float(n)
    }

    /// A value as a person reads it, without quotes.
    static func plain(_ v: TOMLValue) -> String {
        switch v {
        case .string(let s): s
        case .int(let i): String(i)
        case .float(let f): String(f)
        case .bool(let b): b ? "true" : "false"
        case .array, .table: value(v)
        }
    }

    /// What a person typed as the value a condition tests: a number or true/false when it reads as one, else text.
    static func typed(_ text: String, for test: Condition.Test) -> TOMLValue {
        let t = text.trimmingCharacters(in: .whitespaces)
        if test == .exists { return .bool(t.lowercased() != "false") }
        if t == "true" { return .bool(true) }
        if t == "false" { return .bool(false) }
        if let i = Int(t) { return .int(i) }
        if let f = Double(t), t.contains(".") { return .float(f) }
        return .string(text)
    }
}
