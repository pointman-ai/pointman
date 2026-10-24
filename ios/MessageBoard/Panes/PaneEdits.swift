import Foundation
import OpenAPIRuntime

// A pane's edits (panes.proto's PaneEdit; TYPES-12), applied the one way the node and core apply them
// (src/messageboard/typed/pane_edits.py, whose docstring is the rule). Edits apply in order, all or none:
// one that can't (a name or an item that isn't there, a name used twice, an item of the wrong kind) throws
// Refused saying why, and the content is left as it was.
// - A block is found by its `name` anywhere in the pane, inside stacks and tabs too. Names are unique in a pane.
// - `parent` is a stack's name or a tab's id; unset, the top. `after` is a sibling's name there; unset, first.
// - A block's items: a list's items, a table's rows (its `rows` and `rowIds` side by side), a waterfall's
//   spans, a traces block's rows; a board's items, by their "id", when `block` is unset. Each is put by its
//   id: replaced where it is, or added at the end.
// - `replace` with `keepItems` replaces the block's own fields and keeps its items (a waterfall's totals
//   and state).
// A list an edit leaves empty is left out, as protobuf's JSON has it. Shared with the Mac.

enum PaneEdits {
    /// `content` with `edits` applied, in order, all or none; throws Refused saying why ("edit 2: no block 'nope'").
    static func apply(_ content: Components.Schemas.PaneContent, _ edits: [Components.Schemas.PaneEdit]) throws -> Components.Schemas.PaneContent {
        var out = content
        for (n, e) in edits.enumerated() {
            do {
                try one(e, to: &out)
            } catch let r as Refused {
                throw Refused(why: "edit \(n + 1): \(r.why)")
            }
        }
        return out
    }

    struct Refused: Error, Equatable { let why: String }

    private typealias Block = Components.Schemas.Block

    private static func one(_ e: Components.Schemas.PaneEdit, to c: inout Components.Schemas.PaneContent) throws {
        switch try Edit(e) {
        case .insert(let insert):
            let b = insert.block ?? Block()
            let name = b.name ?? ""
            guard !name.isEmpty else { throw Refused(why: "a block to insert has no name") }
            let pane = Set(names(c.blocks ?? []))
            guard !pane.contains(name) else { throw Refused(why: "there's a block '\(name)' already") }
            guard Set(names([b]).filter { !$0.isEmpty }).isDisjoint(with: pane) else {
                throw Refused(why: "a block inside '\(name)' has a name the pane has")
            }
            try place(b, in: &c, parent: insert.parent, after: insert.after)
        case .replace(let replace):
            let b = replace.block ?? Block()
            let name = b.name ?? ""
            let found: Void? = try inPlace(&c.blocks) { blocks in
                try find(name, in: &blocks) { siblings, i in
                    var new = b
                    if replace.keepItems == true { try keepItems(of: siblings[i], in: &new) }
                    siblings[i] = new
                }
            }
            guard found != nil else { throw Refused(why: "no block '\(name)'") }
        case .remove(let name):
            guard try take(name, from: &c) != nil else { throw Refused(why: "no block '\(name)'") }
        case .move(let move):
            let name = move.block ?? ""
            guard let b = try take(name, from: &c) else { throw Refused(why: "no block '\(name)'") }
            if let parent = move.parent, names([b]).contains(parent) { throw Refused(why: "'\(name)' can't go inside itself") }
            try place(b, in: &c, parent: move.parent, after: move.after)
        case .putItems(let put):
            try withItems(put.block, in: &c) { items in
                for item in put.items { try items.put(try Item(item)) }
            }
        case .removeItems(let remove):
            try withItems(remove.block, in: &c) { items in
                for id in remove.ids { try items.remove(id) }
            }
        }
    }

    /// An edit as its one kind (PaneEdit's `oneof edit`).
    private enum Edit {
        case insert(Components.Schemas.PaneEditInsert), replace(Components.Schemas.PaneEditReplace), remove(String)
        case move(Components.Schemas.PaneEditMove), putItems(Components.Schemas.PaneEditItems)
        case removeItems(Components.Schemas.PaneEditItemIds)

        init(_ e: Components.Schemas.PaneEdit) throws {
            self = try PaneEdits.onlyOne([e.insert.map(Edit.insert), e.replace.map(Edit.replace), e.remove.map(Edit.remove),
                                          e.move.map(Edit.move), e.putItems.map(Edit.putItems),
                                          e.removeItems.map(Edit.removeItems)], "an edit")
        }
    }

    /// The one field of a oneof that's set: protobuf's JSON has one at most, though a generated struct can hold more.
    private static func onlyOne<T>(_ fields: [T?], _ what: String) throws -> T {
        let set = fields.compactMap { $0 }
        guard set.count == 1 else {
            throw Refused(why: set.isEmpty ? "\(what) of no kind this node knows" : "\(what) of more than one kind")
        }
        return set[0]
    }

    // MARK: blocks

    /// Each block's name in `blocks` and all they hold, in order ("" for a block with none).
    private static func names(_ blocks: [Block]) -> [String] {
        blocks.flatMap { b in [b.name ?? ""] + children(b).flatMap(names) }
    }

    /// The lists of blocks inside a block: a stack's children, each tab's.
    private static func children(_ b: Block) -> [[Block]] {
        if let stack = b.layout?.stack { return [stack.children ?? []] }
        return (b.layout?.tabs?.tabs ?? []).map { $0.children ?? [] }
    }

    /// `body` on each list of blocks inside `b`, as `children` has them, until one gives an answer.
    private static func inChildren<R>(_ b: inout Block, _ body: (inout [Block]) throws -> R?) throws -> R? {
        if b.layout?.stack != nil { return try inPlace(&b.layout!.stack!.children, body) }
        for t in 0..<(b.layout?.tabs?.tabs?.count ?? 0) {
            if let r = try inPlace(&b.layout!.tabs!.tabs![t].children, body) { return r }
        }
        return nil
    }

    /// `body` on the block named `name`, wherever it is, with the list it's in and its place there; nil if there's none.
    private static func find<R>(_ name: String, in blocks: inout [Block], _ body: (inout [Block], Int) throws -> R) throws -> R? {
        for i in blocks.indices {
            if (blocks[i].name ?? "") == name { return try body(&blocks, i) }
            if let r = try inChildren(&blocks[i], { try find(name, in: &$0, body) }) { return r }
        }
        return nil
    }

    /// The block named `name`, taken out of the pane; nil if there's none.
    private static func take(_ name: String, from c: inout Components.Schemas.PaneContent) throws -> Block? {
        try inPlace(&c.blocks) { blocks in try find(name, in: &blocks) { siblings, i in siblings.remove(at: i) } }
    }

    /// `b` put in the list `parent` names, after the block `after` names there (first when it's unset).
    private static func place(_ b: Block, in c: inout Components.Schemas.PaneContent, parent: String?, after: String?) throws {
        try siblings(parent, in: &c) { siblings in
            var at = 0
            if let after {
                guard let i = siblings.firstIndex(where: { ($0.name ?? "") == after }) else {
                    throw Refused(why: "no block '\(after)' there to follow")
                }
                at = i + 1
            }
            siblings.insert(b, at: at)
        }
    }

    /// `body` on the list of blocks `parent` names: a stack's children by its name, a tab's by its id; unset, the top.
    private static func siblings(_ parent: String?, in c: inout Components.Schemas.PaneContent, _ body: (inout [Block]) throws -> Void) throws {
        guard let parent else { return try inPlace(&c.blocks, body) }
        guard try inPlace(&c.blocks, { try list(parent, in: &$0, body) }) != nil else {
            throw Refused(why: "no stack or tab '\(parent)'")
        }
    }

    /// `body` on the first list `parent` names, in order, as `siblings` says; nil if there's none.
    private static func list(_ parent: String, in blocks: inout [Block], _ body: (inout [Block]) throws -> Void) throws -> Void? {
        for i in blocks.indices {
            if blocks[i].layout?.stack != nil, (blocks[i].name ?? "") == parent {
                return try inPlace(&blocks[i].layout!.stack!.children, body)
            }
            if let t = blocks[i].layout?.tabs?.tabs?.firstIndex(where: { ($0.id ?? "") == parent }) {
                return try inPlace(&blocks[i].layout!.tabs!.tabs![t].children, body)
            }
            if let r = try inChildren(&blocks[i], { try list(parent, in: &$0, body) }) { return r }
        }
        return nil
    }

    /// Which of blocks.proto's `oneof family` the block is, by its fields' names.
    private static func family(_ b: Block) -> [String] {
        let families: [(String, Bool)] = [
            ("text", b.text != nil), ("chart", b.chart != nil), ("list", b.list != nil), ("files", b.files != nil),
            ("code", b.code != nil), ("layout", b.layout != nil), ("ask", b.ask != nil), ("spawn", b.spawn != nil),
            ("input", b.input != nil), ("view", b.view != nil), ("custom", b.custom != nil), ("empty", b.empty != nil),
            ("extensionAnswer", b.extensionAnswer != nil),
        ]
        return families.filter(\.1).map(\.0)
    }

    /// `new` with `old`'s items, for a replace that keeps them.
    private static func keepItems(of old: Block, in new: inout Block) throws {
        let name = new.name ?? ""
        guard family(old) == family(new) else { throw Refused(why: "'\(name)' would keep its items as another family") }
        if new.list != nil {
            new.list?.items = old.list?.items
        } else if new.chart != nil {
            var data = new.chart?.data ?? .init()
            data.rows = old.chart?.data?.rows
            data.rowIds = old.chart?.data?.rowIds
            new.chart?.data = data == Components.Schemas.ChartData() ? nil : data
        } else if new.view?.waterfall != nil, old.view?.waterfall != nil {
            new.view?.waterfall?.spans = old.view?.waterfall?.spans
        } else if new.view?.traces != nil, old.view?.traces != nil {
            new.view?.traces?.items = old.view?.traces?.items
        } else {
            throw Refused(why: "'\(name)' has no items to keep")
        }
    }

    // MARK: items

    /// An item as its one kind (PaneEdit.Item's `oneof kind`).
    private enum Item {
        case list(Components.Schemas.ListItem), row(Components.Schemas.PaneEditRow), span(Components.Schemas.WaterfallViewSpan)
        case trace(Components.Schemas.TracesViewRow), board(OpenAPIObjectContainer)

        init(_ item: Components.Schemas.PaneEditItem) throws {
            self = try PaneEdits.onlyOne([item.list.map(Item.list), item.row.map(Item.row), item.span.map(Item.span),
                                          item.trace.map(Item.trace), item.board.map(Item.board)], "an item")
        }

        var kind: String {
            switch self {
            case .list: "list"
            case .row: "row"
            case .span: "span"
            case .trace: "trace"
            case .board: "board"
            }
        }
    }

    /// A block's items, or a board's, by the kind of PaneEdit.Item they take.
    private enum Items {
        case list([Components.Schemas.ListItem])
        /// a table's: its `rows` and `rowIds` side by side
        case row(Components.Schemas.ChartData?)
        case span([Components.Schemas.WaterfallViewSpan])
        case trace([Components.Schemas.TracesViewRow])
        case board([(any Sendable)?])

        /// The named block's items; refused if it holds none.
        init(of b: Block, _ name: String) throws {
            if let list = b.list {
                self = .list(list.items ?? [])
            } else if let chart = b.chart, chart._type == "TYPE_TABLE" {
                self = .row(chart.data)
            } else if let waterfall = b.view?.waterfall {
                self = .span(waterfall.spans ?? [])
            } else if let traces = b.view?.traces {
                self = .trace(traces.items ?? [])
            } else {
                throw Refused(why: "'\(name)' has no items")
            }
        }

        /// Back in the block they came from, a list left empty left out.
        func write(into b: inout Block) {
            switch self {
            case .list(let items):
                b.list?.items = items.isEmpty ? nil : items
            case .row(let data):
                var data = data ?? .init()
                if data.rows?.isEmpty == true { data.rows = nil }
                if data.rowIds?.isEmpty == true { data.rowIds = nil }
                b.chart?.data = data == Components.Schemas.ChartData() ? nil : data
            case .span(let items):
                b.view?.waterfall?.spans = items.isEmpty ? nil : items
            case .trace(let items):
                b.view?.traces?.items = items.isEmpty ? nil : items
            case .board:
                break
            }
        }

        var kind: String {
            switch self {
            case .list: "list"
            case .row: "row"
            case .span: "span"
            case .trace: "trace"
            case .board: "board"
            }
        }

        /// `item` put by its id: replaced where it is, or added at the end.
        mutating func put(_ item: Item) throws {
            switch (self, item) {
            case (.list(var items), .list(let x)):
                try PaneEdits.put(x, in: &items) { $0.id ?? "" }
                self = .list(items)
            case (.row(let data), .row(let x)):
                self = .row(try PaneEdits.put(x, in: data))
            case (.span(var items), .span(let x)):
                try PaneEdits.put(x, in: &items) { $0.id ?? "" }
                self = .span(items)
            case (.trace(var items), .trace(let x)):
                try PaneEdits.put(x, in: &items) { $0.id ?? "" }
                self = .trace(items)
            case (.board(var items), .board(let x)):
                try PaneEdits.put(x.value, in: &items, id: PaneEdits.boardId)
                self = .board(items)
            default:
                throw Refused(why: "a \(item.kind) item for a block of \(kind) items")
            }
        }

        /// The item with `id` taken out.
        mutating func remove(_ id: String) throws {
            switch self {
            case .list(var items):
                try PaneEdits.remove(id, from: &items) { $0.id ?? "" }
                self = .list(items)
            case .row(var data):
                let ids = data?.rowIds ?? []
                guard let i = (data?.rows ?? []).indices.first(where: { ($0 < ids.count ? ids[$0] : "") == id }) else {
                    throw Refused(why: "no item '\(id)'")
                }
                data?.rows?.remove(at: i)
                if i < ids.count { data?.rowIds?.remove(at: i) }
                self = .row(data)
            case .span(var items):
                try PaneEdits.remove(id, from: &items) { $0.id ?? "" }
                self = .span(items)
            case .trace(var items):
                try PaneEdits.remove(id, from: &items) { $0.id ?? "" }
                self = .trace(items)
            case .board(var items):
                try PaneEdits.remove(id, from: &items, id: PaneEdits.boardId)
                self = .board(items)
            }
        }
    }

    /// `body` on the items `block` names: that block's, or the board's when it's unset.
    private static func withItems(_ block: String?, in c: inout Components.Schemas.PaneContent, _ body: (inout Items) throws -> Void) throws {
        guard let name = block else {
            guard var board = c.board else { throw Refused(why: "no board") }
            guard let list = board.value["items"] as? [(any Sendable)?] else { throw Refused(why: "a board with no items") }
            var items = Items.board(list)
            try body(&items)
            if case .board(let list) = items { board.value["items"] = list }
            c.board = board
            return
        }
        let found: Void? = try inPlace(&c.blocks) { blocks in
            try find(name, in: &blocks) { siblings, i in
                var items = try Items(of: siblings[i], name)
                try body(&items)
                items.write(into: &siblings[i])
            }
        }
        guard found != nil else { throw Refused(why: "no block '\(name)'") }
    }

    /// `item` put in `items` by its id: replaced where it is, or added at the end.
    private static func put<T>(_ item: T, in items: inout [T], id: (T) -> String) throws {
        let iid = id(item)
        guard !iid.isEmpty else { throw Refused(why: "an item with no id") }
        if let i = items.firstIndex(where: { id($0) == iid }) {
            items[i] = item
        } else {
            items.append(item)
        }
    }

    /// A table's `data` with `row` put by its id: replaced where it is, or added at the end.
    private static func put(_ row: Components.Schemas.PaneEditRow, in data: Components.Schemas.ChartData?) throws -> Components.Schemas.ChartData {
        let id = row.id ?? ""
        guard !id.isEmpty else { throw Refused(why: "an item with no id") }
        var data = data ?? .init()
        var ids = data.rowIds ?? [], rows = data.rows ?? []
        if let i = ids.firstIndex(of: id) {
            guard i < rows.count else { throw Refused(why: "a table whose rows have no ids") }  // more ids than rows
            rows[i] = row.cells ?? []
        } else {
            guard ids.count == rows.count else { throw Refused(why: "a table whose rows have no ids") }
            rows.append(row.cells ?? [])
            ids.append(id)
        }
        data.rowIds = ids
        data.rows = rows
        return data
    }

    /// The item with `id` taken out of `items`.
    private static func remove<T>(_ id: String, from items: inout [T], id itemId: (T) -> String) throws {
        guard let i = items.firstIndex(where: { itemId($0) == id }) else { throw Refused(why: "no item '\(id)'") }
        items.remove(at: i)
    }

    /// A board item's "id", if it's text; "" for none.
    private static func boardId(_ item: (any Sendable)?) -> String {
        guard let fields = item as? [String: (any Sendable)?], let id = fields["id"] as? String else { return "" }
        return id
    }

    /// `body` on an optional list as a plain one, left out (nil) when it ends up empty, as protobuf's JSON leaves it.
    private static func inPlace<T, R>(_ list: inout [T]?, _ body: (inout [T]) throws -> R) rethrows -> R {
        var plain = list ?? []
        list = nil                                          // `plain` the only owner: changed in place
        defer { list = plain.isEmpty ? nil : plain }
        return try body(&plain)
    }
}
