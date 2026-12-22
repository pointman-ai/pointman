import Foundation

// Blocks, version 2 (docs/dev/panes.md, "Blocks, version 2"; MB-342): what a `blocks` pane shows, as
// its node sent it in a `set` frame and the edits since (PaneEdits.swift). Nineteen types, each with
// an id unique in the pane; `stack` and `tabs` hold more. A type this app doesn't know is drawn as
// `empty` with its type. A block that doesn't check is left out, and `problems` say why, so its
// author sees it. Drawn by PaneBlocksView.swift. Today is drawn with them too (docs/dev/today.md):
// `ring`, `checklist` and the list's styles are Today's own looks, wherever they're used. `waterfall` is a pane's
// only (PaneTrace.swift). Shared with the Mac.

struct PaneBlock: Identifiable, Hashable {
    let id: String
    let type: String
    let kind: Kind

    enum Kind: Hashable {
        case stack(children: [PaneBlock], axis: Axis, gap: Double?)
        case tabs(tabs: [Tab], selected: String?)
        case text(markdown: String)
        case heading(text: String, level: Int, subtitle: String?)
        case stat(label: String, value: String, delta: String?, tone: PaneTone?)
        case meter(label: String, value: Double, max: Double, tone: PaneTone?, note: String?)
        case table(columns: [Column], rows: [Row], tap: Bool)
        /// with `limit` and `page` (EXT-231): the first `limit`, then "Show N more" opens pages of `page` with Previous and Next,
        /// as a spawn roster does (RosterPager); `limit` alone: then "Show all N"
        case list(items: [Item], tap: Bool, more: Bool, limit: Int? = nil, style: ListStyle = .rows, page: Int? = nil)
        /// a number in a ring, as Today's (TodayRing)
        case ring(Ring)
        /// rows with a tick: Today's todos
        case checklist(Checklist)
        case chart(ChartSpec)
        case code(Code)
        case diff(files: [DiffFile], lines: [Int]?)
        case image(file: String, alt: String?, width: Double?)
        case timeline(events: [Event])
        case actions(buttons: [Button])
        case form(fields: [Field], submit: String?)
        /// an extension's credentials form (its manifest's `[[credentials]]`), opened in place: Sign in or paste
        case credential(form: String, title: String?, label: String?)
        case empty(title: String?, note: String?)
        /// agents' work as a live trace (PaneTrace.swift, PaneTraceView.swift): a pane's only
        case waterfall(PaneTrace)
        /// the trace navigator's list (EXT-70): a machine's traces, running first, then the last `days` days
        case traces(PaneTraceSummaries)
        /// a type this app doesn't know yet: drawn as `empty`, naming it
        case unknown(String)
    }

    enum Axis: String, Hashable { case v, h }

    struct Tab: Identifiable, Hashable {
        let id: String
        let title: String
        let children: [PaneBlock]
    }

    struct Column: Identifiable, Hashable {
        let id: String
        let title: String
        /// leading, center or trailing
        var align: String? = nil
    }

    /// A row: its cells in the columns' order, as text (markdown, as a post's table cells are).
    struct Row: Identifiable, Hashable {
        let id: String
        let cells: [String]
    }

    struct Item: Identifiable, Hashable {
        let id: String
        let title: String
        var subtitle: String? = nil
        var badge: String? = nil
        /// an SF Symbol's name
        var icon: String? = nil
        var tone: PaneTone? = nil
        /// what a tap opens: a board link (messageboard://…) or a web page
        var link: String? = nil
        /// a handle, drawn as their face
        var avatar: String? = nil
        /// ISO 8601: a card says how long ago, a line the time of day
        var at: String? = nil
        /// where it is, after the badge on a card (`#board-eng`, `DM`)
        var context: String? = nil
        /// a quieter last line (a decision's options)
        var note: String? = nil
        /// what a swipe (the first) or the context menu does to it: `swipe {item, action}`
        var swipe: [Swipe] = []
    }

    /// How a list's rows look: in a box (as lists were), each a card (Today's Waiting on you), or a line
    /// each (Today's Done today).
    enum ListStyle: String, Hashable {
        case rows, cards, lines
    }

    struct Swipe: Identifiable, Hashable {
        let id: String
        let title: String
        var tone: PaneTone? = nil
    }

    /// The most a list item's swipe offers.
    static let maxSwipes = 2

    /// A number in a ring filled by `fill` (0 to 1), its title and a line under it; a tap opens `link`.
    struct Ring: Hashable {
        /// as written ("3", "1,204")
        let value: String
        /// "of" so many, after the number
        var of: String? = nil
        let fill: Double
        var tone: PaneTone? = nil
        let title: String
        var detail: String = ""
        var link: String? = nil
    }

    /// Rows with a tick; with `add`, a field at the end (its placeholder) adds one; with `reorder`, rows move.
    struct Checklist: Hashable {
        let items: [Check]
        /// the add field's placeholder; nil: no field
        var add: String? = nil
        var reorder = false
    }

    struct Check: Identifiable, Hashable {
        let id: String
        let text: String
        let done: Bool
        /// opens with a tap on its text
        var link: String? = nil
    }

    struct Code: Hashable {
        let text: String
        var language: String? = nil
        var path: String? = nil
        /// the lines to pick out and scroll to, by their numbers
        var lines: ClosedRange<Int>? = nil
        /// the first line's number
        var start: Int? = nil
    }

    /// One changed file, GitHub's way, with its diff split into lines once, here.
    struct DiffFile: Identifiable, Hashable {
        let path: String
        var previousPath: String? = nil
        let status: String
        let additions: Int
        let deletions: Int
        var patch: String? = nil
        let lines: [DiffLine]
        var id: String { path }
    }

    struct Event: Identifiable, Hashable {
        let id: String
        /// ISO 8601
        var at: String? = nil
        var who: String? = nil
        /// comment, review, approved, changes_requested, commit, ci, merged, closed… (anything else is said as it is)
        var kind: String? = nil
        var markdown: String? = nil
    }

    struct Button: Identifiable, Hashable {
        let id: String
        let title: String
        var tone: PaneTone? = nil
        /// asked before it's sent
        var confirm: String? = nil
    }

    struct Field: Identifiable, Hashable {
        enum Kind: String, Hashable {
            case text, select, toggle, number
            /// a vault item's name, picked from the vault: never a secret's value
            case secretRef = "secret-ref"
        }

        struct Choice: Hashable {
            let value: String
            let title: String
        }

        let id: String
        let kind: Kind
        var label: String? = nil
        var value: JSONValue? = nil
        var choices: [Choice] = []
    }

    /// The most buttons an `actions` block has.
    static let maxButtons = 6
}

/// What a stat, a meter, a row's badge or a button means, in Tokens.swift's looks. Spec words first;
/// a few common others are read as the nearest.
enum PaneTone: String, Hashable {
    case needsYou = "needs_you", working, warm, done, highlight, quiet

    init?(word: String) {
        switch word.lowercased().replacingOccurrences(of: "-", with: "_") {
        case "needs_you", "alert", "bad", "danger", "error", "failed", "red": self = .needsYou
        case "working", "new", "accent", "info", "blue": self = .working
        case "warm", "warn", "warning", "orange": self = .warm
        case "done", "good", "ok", "success", "green": self = .done
        case "highlight": self = .highlight
        case "quiet", "neutral", "none", "secondary": self = .quiet
        default: return nil
        }
    }
}

enum PaneBlocks {
    /// The blocks in a `set` frame's `blocks` (and as edited since): the list, or the content as core
    /// keeps it, `{"blocks": …}`; one root block (core's first deploy kept one) is a list of one. Each
    /// that doesn't check is left out and named in `problems` ("files (table): rows[2]: no id"), as is
    /// a second block with an id already used, since edits find blocks by name.
    static func decode(_ content: JSONValue) -> (blocks: [PaneBlock], problems: [String]) {
        var reading = Reading()
        switch content {
        case .array(let list):
            return (reading.blocks(list, at: "blocks"), reading.problems)
        case .object(let o) where o["blocks"] != nil:
            return decode(o["blocks"]!)
        case .object(let o) where o["type"] != nil:
            return (reading.blocks([content], at: "blocks"), reading.problems)
        default:
            return ([], ["blocks: not a list"])
        }
    }
}

/// One block's fault, said where it is.
private struct Unfit: Error {
    let why: String
}

private struct Reading {
    var problems: [String] = []
    var ids: Set<String> = []

    mutating func blocks(_ list: [JSONValue], at place: String) -> [PaneBlock] {
        var out: [PaneBlock] = []
        for (i, value) in list.enumerated() {
            let here = "\(place)[\(i)]"
            guard case .object(let o) = value else {
                problems.append("\(here): not a block")
                continue
            }
            let id = o["id"]?.string
            let type = o["type"]?.string
            let name = id.map { "\($0)\(type.map { " (\($0))" } ?? "")" } ?? here
            guard let type else { problems.append("\(name): no type"); continue }
            guard let id, !id.isEmpty else { problems.append("\(here) (\(type)): no id"); continue }
            guard !ids.contains(id) else { problems.append("\(name): id used twice"); continue }
            ids.insert(id)
            do {
                out.append(PaneBlock(id: id, type: type, kind: try kind(type, Fields(o), at: id)))
            } catch let unfit as Unfit {
                problems.append("\(name): \(unfit.why)")
            } catch {
                problems.append(LoadFailure.line(name, error))
            }
        }
        return out
    }

    private mutating func kind(_ type: String, _ f: Fields, at id: String) throws -> PaneBlock.Kind {
        switch type {
        case "stack":
            let axis = try f.may("axis", \.string, "v or h").map { a -> PaneBlock.Axis in
                guard let axis = PaneBlock.Axis(rawValue: a) else { throw Unfit(why: "axis must be v or h") }
                return axis
            }
            return .stack(children: blocks(try f.need("children", \.list, "a list"), at: "\(id).children"),
                          axis: axis ?? .v, gap: try f.may("gap", \.double, "a number"))
        case "tabs":
            var tabs: [PaneBlock.Tab] = []
            var seen: Set<String> = []
            for (i, t) in try f.need("tabs", \.list, "a list").enumerated() {
                let tab = try f.each(t, "tabs[\(i)]")
                let tabID = try tab.need("id", \.string, "a string")
                guard seen.insert(tabID).inserted else { throw Unfit(why: "tabs[\(i)]: id \(tabID) used twice") }
                tabs.append(PaneBlock.Tab(id: tabID, title: try tab.need("title", \.string, "a string"),
                                          children: blocks(try tab.may("children", \.list, "a list") ?? [],
                                                           at: "\(id).tabs[\(i)].children")))
            }
            return .tabs(tabs: tabs, selected: try f.may("selected", \.string, "a tab's id"))
        case "text":
            return .text(markdown: try f.need("markdown", \.string, "a string"))
        case "heading":
            let level = try f.may("level", \.wholeInt, "1, 2 or 3") ?? 2
            return .heading(text: try f.need("text", \.string, "a string"), level: min(max(level, 1), 3),
                            subtitle: try f.may("subtitle", \.string, "a string"))
        case "stat":
            return .stat(label: try f.need("label", \.string, "a string"), value: try f.need("value", \.shown, "a string or a number"),
                         delta: try f.may("delta", \.shown, "a string or a number"), tone: try f.tone())
        case "meter":
            let max = try f.may("max", \.double, "a number") ?? 1
            guard max > 0 else { throw Unfit(why: "max must be more than 0") }
            return .meter(label: try f.need("label", \.string, "a string"), value: try f.need("value", \.double, "a number"),
                          max: max, tone: try f.tone(), note: try f.may("note", \.string, "a string"))
        case "table":
            var columns: [PaneBlock.Column] = []
            for (i, c) in try f.need("columns", \.list, "a list").enumerated() {
                if let title = c.string {
                    columns.append(PaneBlock.Column(id: title, title: title))
                } else {
                    let col = try f.each(c, "columns[\(i)]")
                    let colID = try col.need("id", \.string, "a string")
                    columns.append(PaneBlock.Column(id: colID, title: try col.may("title", \.string, "a string") ?? colID,
                                                    align: try col.may("align", \.string, "a string")))
                }
            }
            var rows: [PaneBlock.Row] = []
            for (i, r) in try f.need("rows", \.list, "a list").enumerated() {
                let row = try f.each(r, "rows[\(i)]")
                let rowID = try row.need("id", \.string, "a string")
                let cells: [String]
                if case .array(let list)? = row.o["cells"] {
                    cells = columns.indices.map { $0 < list.count ? list[$0].cell : "" }
                } else {
                    cells = columns.map { row.o[$0.id]?.cell ?? "" }
                }
                rows.append(PaneBlock.Row(id: rowID, cells: cells))
            }
            try f.unique(rows.map(\.id), "row")
            return .table(columns: columns, rows: rows, tap: try f.may("tap", \.bool, "true or false") ?? false)
        case "list":
            var items: [PaneBlock.Item] = []
            for (i, x) in try f.need("items", \.list, "a list").enumerated() {
                let item = try f.each(x, "items[\(i)]")
                var swipes: [PaneBlock.Swipe] = []
                for (j, w) in (try item.may("swipe", \.list, "a list") ?? []).enumerated() {
                    let swipe = try f.each(w, "items[\(i)].swipe[\(j)]")
                    swipes.append(PaneBlock.Swipe(id: try swipe.need("id", \.string, "a string"), title: try swipe.need("title", \.string, "a string"),
                                                  tone: try swipe.tone()))
                }
                guard swipes.count <= PaneBlock.maxSwipes else {
                    throw Unfit(why: "items[\(i)]: \(swipes.count) swipes: at most \(PaneBlock.maxSwipes)")
                }
                try f.unique(swipes.map(\.id), "items[\(i)]: swipe")
                items.append(PaneBlock.Item(id: try item.need("id", \.string, "a string"), title: try item.need("title", \.string, "a string"),
                                            subtitle: try item.may("subtitle", \.string, "a string"),
                                            badge: try item.may("badge", \.shown, "a string or a number"),
                                            icon: try item.may("icon", \.string, "an SF Symbol's name"), tone: try item.tone(),
                                            link: try item.may("link", \.string, "a link"), avatar: try item.may("avatar", \.string, "a handle"),
                                            at: try item.may("at", \.string, "an ISO 8601 time"),
                                            context: try item.may("context", \.string, "a string"), note: try item.may("note", \.string, "a string"),
                                            swipe: swipes))
            }
            try f.unique(items.map(\.id), "item")
            let limit = try f.may("limit", \.wholeInt, "a whole number")
            guard limit.map({ $0 >= 1 }) ?? true else { throw Unfit(why: "limit must be 1 or more") }
            let page = try f.may("page", \.wholeInt, "a whole number")
            guard page.map({ (1...100).contains($0) }) ?? true else { throw Unfit(why: "page must be from 1 to 100") }
            return .list(items: items, tap: try f.may("tap", \.bool, "true or false") ?? false,
                         more: try f.may("more", \.bool, "true or false") ?? false, limit: limit,
                         // a style from a newer vocabulary: rows, not a fault
                         style: try f.may("style", \.string, "rows, cards or lines").map { PaneBlock.ListStyle(rawValue: $0) ?? .rows } ?? .rows,
                         page: page)
        case "ring":
            let fill = try f.need("fill", \.double, "a number from 0 to 1")
            guard fill.isFinite else { throw Unfit(why: "fill must be a number from 0 to 1") }
            return .ring(PaneBlock.Ring(value: try f.need("value", \.shown, "a string or a number"), of: try f.may("of", \.shown, "a string or a number"),
                                        fill: min(1, max(0, fill)), tone: try f.tone(), title: try f.need("title", \.string, "a string"),
                                        detail: try f.may("detail", \.string, "a string") ?? "", link: try f.may("link", \.string, "a link")))
        case "checklist":
            var checks: [PaneBlock.Check] = []
            for (i, x) in try f.need("items", \.list, "a list").enumerated() {
                let item = try f.each(x, "items[\(i)]")
                checks.append(PaneBlock.Check(id: try item.need("id", \.string, "a string"), text: try item.need("text", \.string, "a string"),
                                              done: try item.may("done", \.bool, "true or false") ?? false,
                                              link: try item.may("link", \.string, "a link")))
            }
            try f.unique(checks.map(\.id), "item")
            // `add: {placeholder}` puts a field at the end; null or none, no field
            let add: String? = try f.may("add", { $0 }, "{placeholder} or null").map { v in
                guard case .object(let o) = v else { throw Unfit(why: "add must be {placeholder} or null") }
                return o["placeholder"]?.string ?? "Add"
            }
            return .checklist(PaneBlock.Checklist(items: checks, add: add, reorder: try f.may("reorder", \.bool, "true or false") ?? false))
        case "chart":
            let spec = try f.need("spec", { $0 }, "a chart/v1 spec")
            guard let data = try? JSONEncoder().encode(spec), let chart = try? JSONDecoder().decode(ChartSpec.self, from: data) else {
                throw Unfit(why: "spec isn't a chart/v1 spec")
            }
            return .chart(chart)
        case "code":
            return .code(PaneBlock.Code(text: try f.need("text", \.string, "a string"), language: try f.may("language", \.string, "a string"),
                                        path: try f.may("path", \.string, "a string"), lines: try f.lines(),
                                        start: try f.may("start", \.wholeInt, "a line's number")))
        case "diff":
            var files: [PaneBlock.DiffFile] = []
            for (i, x) in try f.need("files", \.list, "a list").enumerated() {
                let file = try f.each(x, "files[\(i)]")
                let patch = try file.may("patch", \.string, "a string")
                files.append(PaneBlock.DiffFile(path: try file.need("path", \.string, "a string"),
                                                previousPath: try file.may("previous_path", \.string, "a string"),
                                                status: try file.may("status", \.string, "a string") ?? "modified",
                                                additions: try file.may("additions", \.wholeInt, "a number") ?? 0,
                                                deletions: try file.may("deletions", \.wholeInt, "a number") ?? 0,
                                                patch: patch, lines: patch.map(UnifiedDiff.lines) ?? []))
            }
            return .diff(files: files, lines: try f.may("lines", \.numbers, "[from, to]"))
        case "image":
            let width = try f.may("width", \.double, "a number")
            // it sizes the picture fetched too: 5e18 trapped in Int() there (iobugs, channel 7376)
            guard width.map({ $0 >= 1 && $0 <= 4096 }) ?? true else { throw Unfit(why: "width must be 1 to 4096") }
            return .image(file: try f.need("file", \.string, "an asset's id or a URL"), alt: try f.may("alt", \.string, "a string"),
                          width: width)
        case "timeline":
            var events: [PaneBlock.Event] = []
            for (i, x) in try f.need("events", \.list, "a list").enumerated() {
                let e = try f.each(x, "events[\(i)]")
                events.append(PaneBlock.Event(id: try e.need("id", \.string, "a string"), at: try e.may("at", \.string, "a time"),
                                              who: try e.may("who", \.string, "a string"), kind: try e.may("kind", \.string, "a string"),
                                              markdown: try e.may("markdown", \.string, "a string")))
            }
            try f.unique(events.map(\.id), "event")
            return .timeline(events: events)
        case "actions":
            let list = try f.need("buttons", \.list, "a list")
            guard list.count <= PaneBlock.maxButtons else { throw Unfit(why: "\(list.count) buttons: at most \(PaneBlock.maxButtons)") }
            var buttons: [PaneBlock.Button] = []
            for (i, x) in list.enumerated() {
                let b = try f.each(x, "buttons[\(i)]")
                buttons.append(PaneBlock.Button(id: try b.need("id", \.string, "a string"), title: try b.need("title", \.string, "a string"),
                                                tone: try b.tone(), confirm: try b.may("confirm", \.string, "a string")))
            }
            try f.unique(buttons.map(\.id), "button")
            return .actions(buttons: buttons)
        case "form":
            var fields: [PaneBlock.Field] = []
            for (i, x) in try f.need("fields", \.list, "a list").enumerated() {
                let field = try f.each(x, "fields[\(i)]")
                let k = try field.need("kind", \.string, "text, secret-ref, select, toggle or number")
                guard let kind = PaneBlock.Field.Kind(rawValue: k) else {
                    throw Unfit(why: "fields[\(i)]: kind \(k) isn't text, secret-ref, select, toggle or number")
                }
                let value = field.o["value"].flatMap { $0 == .null ? nil : $0 }
                if kind == .secretRef, let value, value.string == nil {
                    throw Unfit(why: "fields[\(i)]: a secret-ref's value is a vault item's name")
                }
                var choices: [PaneBlock.Field.Choice] = []
                for (j, c) in (try field.may("choices", \.list, "a list") ?? []).enumerated() {
                    if let s = c.string {
                        choices.append(.init(value: s, title: s))
                    } else {
                        let choice = try f.each(c, "fields[\(i)].choices[\(j)]")
                        let v = try choice.need("value", \.string, "a string")
                        choices.append(.init(value: v, title: try choice.may("title", \.string, "a string") ?? v))
                    }
                }
                fields.append(PaneBlock.Field(id: try field.need("id", \.string, "a string"), kind: kind,
                                              label: try field.may("label", \.string, "a string"), value: value, choices: choices))
            }
            try f.unique(fields.map(\.id), "field")
            return .form(fields: fields, submit: try f.may("submit", \.string, "the button's title"))
        case "credential":
            return .credential(form: try f.need("form", \.string, "a credentials form's id"),
                               title: try f.may("title", \.string, "a string"), label: try f.may("label", \.string, "a string"))
        case "empty":
            return .empty(title: try f.may("title", \.string, "a string"), note: try f.may("note", \.string, "a string"))
        case "waterfall":
            return .waterfall(try waterfall(f))
        case "traces":
            return .traces(try traces(f))
        default:
            return .unknown(type)
        }
    }

    /// A trace as the node checks it (docs/dev/panes.md, "The waterfall block"): a title, live or done, and spans
    /// each with an id used once, a kind, a name, a state and a start. A parent it hasn't had yet puts a span at the
    /// top rather than failing the trace, and order is by `start_ms` (PaneTrace.Tree), so a live trace that breaks
    /// either still draws.
    private func waterfall(_ f: Fields) throws -> PaneTrace {
        let state = try f.may("state", \.string, "live or done") ?? "done"
        guard let traceState = PaneTrace.State(rawValue: state) else { throw Unfit(why: "state must be live or done") }
        var totals = PaneTrace.Totals()
        if let t = try f.may("totals", \.object, "an object") {
            let tf = Fields(t, place: "totals: ")
            totals = PaneTrace.Totals(ms: try tf.may("ms", \.double, "a number"), cost: try tf.may("cost_usd", \.double, "a number"),
                                      tokens: try tf.may("tokens", \.double, "a number"),
                                      tokensCached: try tf.may("tokens_cached", \.double, "a number"),
                                      llmCalls: try tf.may("llm_calls", \.double, "a number"),
                                      toolCalls: try tf.may("tool_calls", \.double, "a number"), errors: try tf.may("errors", \.double, "a number"))
        }
        let list = try f.need("spans", \.list, "a list")
        var spans: [PaneTrace.Span] = []
        spans.reserveCapacity(list.count)
        var seen: Set<String> = []
        seen.reserveCapacity(list.count)
        for (i, x) in list.enumerated() {
            let s = try f.each(x, "spans[\(i)]")
            let id = try s.need("id", \.string, "a string")
            guard seen.insert(id).inserted else { throw Unfit(why: "spans[\(i)]: id \(id) used twice") }
            let k = try s.need("kind", \.string, "agent, run, llm, tool or task")
            guard let kind = PaneTrace.Span.Kind(rawValue: k) else { throw Unfit(why: "spans[\(i)]: kind \(k) isn't agent, run, llm, tool or task") }
            let st = try s.need("state", \.string, "running, ok or error")
            guard let spanState = PaneTrace.Span.State(rawValue: st) else { throw Unfit(why: "spans[\(i)]: state \(st) isn't running, ok or error") }
            spans.append(PaneTrace.Span(id: id, parent: try s.may("parent", \.string, "a span's id"), kind: kind,
                                        name: try s.need("name", \.string, "a string"), detail: try s.may("detail", \.string, "a string") ?? "",
                                        agent: try s.may("agent", \.string, "a handle"), model: try s.may("model", \.string, "a string"),
                                        service: try s.may("service", \.string, "a string"),
                                        start: max(0, try s.need("start_ms", \.double, "a number")), end: try s.may("end_ms", \.double, "a number"),
                                        cost: try s.may("cost_usd", \.double, "a number"), tokensIn: try s.may("tokens_in", \.double, "a number"),
                                        tokensOut: try s.may("tokens_out", \.double, "a number"),
                                        tokensCached: try s.may("tokens_cached", \.double, "a number"), state: spanState,
                                        input: try s.may("input", \.string, "a string"), output: try s.may("output", \.string, "a string"),
                                        machine: try s.may("machine", \.string, "a machine's name")))
        }
        return PaneTrace(title: try f.need("title", \.string, "a string"), state: traceState,
                         started: PaneTime.date(try f.may("started", \.string, "an ISO 8601 time")), totals: totals, spans: spans,
                         compact: try f.may("compact", \.bool, "true or false") ?? false,
                         channel: try f.may("channel", { $0.string ?? $0.wholeInt.map(String.init) }, "a channel's id"),
                         machine: try f.may("machine", \.string, "a machine's name"))
    }
}

extension Reading {
    /// A `traces` list (Trace 0.2.0; patchbay 17979 [19179]): each item a channel's trace on this machine, with its title,
    /// live or done, when it started and ended, its agents and machines, and its totals.
    fileprivate func traces(_ f: Fields) throws -> PaneTraceSummaries {
        var items: [PaneTraceSummaries.Item] = []
        for (i, x) in (try f.need("items", \.list, "a list")).enumerated() {
            let t = try f.each(x, "items[\(i)]")
            let st = try t.may("state", \.string, "live or done") ?? "done"
            guard let state = PaneTrace.State(rawValue: st) else { throw Unfit(why: "items[\(i)]: state must be live or done") }
            var totals = PaneTrace.Totals()
            if let o = try t.may("totals", \.object, "an object") {
                let tf = Fields(o, place: "items[\(i)].totals: ")
                totals = PaneTrace.Totals(ms: try tf.may("ms", \.double, "a number"), cost: try tf.may("cost_usd", \.double, "a number"),
                                          tokens: try tf.may("tokens", \.double, "a number"),
                                          tokensCached: try tf.may("tokens_cached", \.double, "a number"),
                                          llmCalls: try tf.may("llm_calls", \.double, "a number"),
                                          toolCalls: try tf.may("tool_calls", \.double, "a number"), errors: try tf.may("errors", \.double, "a number"))
            }
            let names: (JSONValue) -> [String]? = { v in v.list.map { $0.compactMap(\.string) } }
            items.append(.init(id: try t.need("id", \.string, "a string"),
                               channel: try t.may("channel", { $0.wholeInt ?? $0.string.flatMap { Int($0.hasPrefix("ch_") ? String($0.dropFirst(3)) : $0) } }, "a channel's number"),
                               title: try t.may("title", \.string, "a string") ?? "", state: state,
                               start: PaneTime.date(try t.may("start", \.string, "an ISO 8601 time")),
                               end: PaneTime.date(try t.may("end", \.string, "an ISO 8601 time")),
                               agents: try t.may("agents", names, "a list of handles") ?? [],
                               machines: try t.may("machines", names, "a list of machines") ?? [], totals: totals))
        }
        try f.unique(items.map(\.id), "item")
        return PaneTraceSummaries(days: try f.may("days", \.wholeInt, "a whole number") ?? 7, more: try f.may("more", \.bool, "true or false") ?? false,
                                  loading: try f.may("loading", \.bool, "true or false") ?? false, items: items)
    }
}

/// A block's fields, read with what each should be: a field that's there but isn't that is a fault.
private struct Fields {
    let o: [String: JSONValue]
    /// where these are, for one of a list's objects: "rows[2]: "
    var place = ""

    init(_ o: [String: JSONValue], place: String = "") {
        self.o = o
        self.place = place
    }

    func need<T>(_ key: String, _ get: (JSONValue) -> T?, _ what: String) throws -> T {
        guard let v = o[key], v != .null else { throw Unfit(why: "\(place)no \(key)") }
        guard let t = get(v) else { throw Unfit(why: "\(place)\(key) must be \(what)") }
        return t
    }

    func may<T>(_ key: String, _ get: (JSONValue) -> T?, _ what: String) throws -> T? {
        guard let v = o[key], v != .null else { return nil }
        guard let t = get(v) else { throw Unfit(why: "\(place)\(key) must be \(what)") }
        return t
    }

    /// One of a list's objects (a tab, a row, a button), whose faults say which it is.
    func each(_ v: JSONValue, _ place: String) throws -> Fields {
        guard case .object(let x) = v else { throw Unfit(why: "\(place) must be an object") }
        return Fields(x, place: place + ": ")
    }

    func tone() throws -> PaneTone? {
        try may("tone", \.string, "a tone").map { word in
            PaneTone(word: word) ?? .quiet                         // a tone from a newer vocabulary: quiet, not a fault
        }
    }

    /// Rows, items, buttons, fields and events are found by id (a tap names one): each once.
    func unique(_ ids: [String], _ what: String) throws {
        var seen: Set<String> = []
        for id in ids where !seen.insert(id).inserted { throw Unfit(why: "\(what) id \(id) used twice") }
    }

    /// `lines: [from, to]` (or `[n]`)
    func lines() throws -> ClosedRange<Int>? {
        guard let n = try may("lines", \.numbers, "[from, to]") else { return nil }
        guard let from = n.first, from >= 1, n.count <= 2, (n.count == 1 ? from : n[1]) >= from else {
            throw Unfit(why: "lines must be [from, to]")
        }
        return from...(n.count == 1 ? from : n[1])
    }
}

private extension JSONValue {
    var list: [JSONValue]? { if case .array(let a) = self { return a }; return nil }
    /// whole numbers only
    var wholeInt: Int? { double.flatMap { $0 == $0.rounded() && abs($0) < 1e15 ? Int($0) : nil } }
    /// text, or a number as text: a stat's value, a badge ("1,204", "3.5")
    var shown: String? {
        switch self {
        case .string(let s): return s
        case .number(let n): return n.formatted(.number.precision(.fractionLength(0...2)))
        default: return nil
        }
    }
    /// a table's cell: text, a number, yes/no; nothing for null
    var cell: String { shown ?? (self == .null ? "" : display) }
    var numbers: [Int]? {
        guard case .array(let a) = self else { return nil }
        let n = a.compactMap(\.wholeInt)
        return n.count == a.count ? n : nil
    }
}
