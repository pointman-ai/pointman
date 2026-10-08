import Foundation

// A `patch` frame's operations (docs/dev/panes.md, "Frames"; MB-342), as core and the node apply them
// (shipwright, thread 5179 [5252]): RFC 6902's add, replace and remove on a pane's content, kept as
// core keeps it, `{"blocks": [...]}` or `{"board": {...}}`. Two kinds of path go through ids, so a
// patch still lands when a list above it grows:
//   /b/<id>/…  the block with that id, wherever it is under `blocks`: in `children`, or a tab's
//   /i/<id>/…  the item with that id in `board.items`
// `/b/<id>` or `/i/<id>` alone is the block or item itself: replace swaps it, remove takes it out, add
// puts the new one just before it. Plain pointers start at the top (`/blocks/-`, `/board/items/-`), and
// add sets an object's member whether it's there or not. A patch is all or nothing: one with move, copy
// or test, or one operation that doesn't apply, throws, the content stays as it was, and the session
// asks the node for its whole content again. Shared with the Mac.

enum PanePatch {
    struct Failure: Error, Equatable, LocalizedError {
        let why: String
        var errorDescription: String? { "The pane's patch didn't apply: \(why)" }
    }

    /// the operations core and the node apply; a patch with any other is refused whole
    static let allowed: Set<String> = ["add", "replace", "remove"]

    /// `root` (`{"blocks": [...]}` or `{"board": {...}}`) with every operation in `ops` applied, in order.
    static func apply(_ ops: JSONValue, to root: JSONValue) throws -> JSONValue {
        guard case .array(let list) = ops else { throw Failure(why: "not a list of operations") }
        for (n, op) in list.enumerated() {
            guard case .object(let o) = op, let name = o["op"]?.string else { throw Failure(why: "operation \(n): no op") }
            guard allowed.contains(name) else { throw Failure(why: "operation \(n): \(name) isn't add, replace or remove") }
        }
        var doc = root
        for (n, op) in list.enumerated() {
            do {
                try apply(op, to: &doc)
            } catch let f as Failure {
                throw Failure(why: "operation \(n): \(f.why)")
            }
        }
        return doc
    }

    private static func apply(_ op: JSONValue, to doc: inout JSONValue) throws {
        guard case .object(let o) = op, let name = o["op"]?.string else { throw Failure(why: "no op") }
        guard let path = o["path"]?.string else { throw Failure(why: "no path") }
        func value() throws -> JSONValue {
            guard let v = o["value"] else { throw Failure(why: "\(name) with no value") }
            return v
        }
        switch name {
        case "add":
            try add(try value(), at: try tokens(path, in: doc), to: &doc)
        case "remove":
            _ = try remove(try tokens(path, in: doc), from: &doc)
        case "replace":
            let at = try tokens(path, in: doc)
            let v = try value()
            if at.isEmpty { doc = v; return }
            try edit(&doc, at[...]) { parent, last in
                switch parent {
                case .object(var x):
                    parent = .null                                  // `x` the only owner: changed in place
                    guard x[last] != nil else { parent = .object(x); throw Failure(why: "nothing at \(path)") }
                    x[last] = v
                    parent = .object(x)
                case .array(var a):
                    parent = .null
                    guard let i = index(last, in: a.count) else { parent = .array(a); throw Failure(why: "nothing at \(path)") }
                    a[i] = v
                    parent = .array(a)
                default:
                    throw Failure(why: "nothing at \(path)")
                }
            }
        default:
            throw Failure(why: "unknown op \(name)")
        }
    }

    // MARK: paths

    /// A path as plain JSON Pointer tokens from the top, with `/b/<id>` and `/i/<id>` found in `doc`.
    static func tokens(_ path: String, in doc: JSONValue) throws -> [String] {
        if path.isEmpty { return [] }
        guard path.hasPrefix("/") else { throw Failure(why: "\(path) doesn't start with /") }
        let parts = path.dropFirst().split(separator: "/", omittingEmptySubsequences: false).map {
            $0.replacingOccurrences(of: "~1", with: "/").replacingOccurrences(of: "~0", with: "~")
        }
        guard parts.count >= 2, parts[0] == "b" || parts[0] == "i" else { return parts }
        let id = parts[1], rest = parts.dropFirst(2)
        let top = doc.object
        if parts[0] == "b" {
            // under `blocks`: a list, or one root block (core's first deploy kept one); a bare list too
            let found: [String]? = if let blocks = top?["blocks"] { block(id, in: blocks, at: ["blocks"]) }
                                   else { block(id, in: doc, at: []) }
            guard let found else { throw Failure(why: "no block \(id)") }
            return found + rest
        }
        let board = top?["board"]?.object, base = board == nil ? [String]() : ["board"]
        guard case .array(let items)? = (board ?? top)?["items"], let i = items.firstIndex(where: { $0.id == id }) else {
            throw Failure(why: "no item \(id)")
        }
        return base + ["items", String(i)] + rest
    }

    /// Where the block with `id` is: `node` itself, one of a list of blocks, or the children (and tabs'
    /// children) of one of them.
    private static func block(_ id: String, in node: JSONValue, at here: [String]) -> [String]? {
        switch node {
        case .array(let list):
            for (i, v) in list.enumerated() {
                if let found = block(id, in: v, at: here + [String(i)]) { return found }
            }
        case .object(let o):
            if o["id"]?.string == id { return here }
            if let kids = o["children"], let found = block(id, in: kids, at: here + ["children"]) { return found }
            if case .array(let tabs)? = o["tabs"] {
                for (t, tab) in tabs.enumerated() {
                    if let kids = tab.object?["children"], let found = block(id, in: kids, at: here + ["tabs", String(t), "children"]) {
                        return found
                    }
                }
            }
        default:
            break
        }
        return nil
    }

    /// An array's index as RFC 6901 writes it (digits, no leading zero), if it's in `0..<count`.
    private static func index(_ token: String, in count: Int) -> Int? {
        guard let i = Int(token), i >= 0, i < count, token == String(i) else { return nil }
        return i
    }

    // MARK: operations

    private static func add(_ value: JSONValue, at: [String], to doc: inout JSONValue) throws {
        if at.isEmpty { doc = value; return }
        try edit(&doc, at[...]) { parent, last in
            switch parent {
            case .object(var x):
                parent = .null
                x[last] = value
                parent = .object(x)
            case .array(var a):
                parent = .null
                if last == "-" {
                    a.append(value)
                } else if let i = Int(last), i >= 0, i <= a.count, last == String(i) {
                    a.insert(value, at: i)
                } else {
                    parent = .array(a)
                    throw Failure(why: "can't add at index \(last)")
                }
                parent = .array(a)
            default:
                throw Failure(why: "can't add into a \(parent.kindName)")
            }
        }
    }

    @discardableResult
    private static func remove(_ at: [String], from doc: inout JSONValue) throws -> JSONValue {
        guard !at.isEmpty else { throw Failure(why: "can't remove the whole content") }
        var removed: JSONValue = .null
        try edit(&doc, at[...]) { parent, last in
            switch parent {
            case .object(var x):
                parent = .null
                guard let v = x.removeValue(forKey: last) else { parent = .object(x); throw Failure(why: "nothing to remove") }
                removed = v
                parent = .object(x)
            case .array(var a):
                parent = .null
                guard let i = index(last, in: a.count) else { parent = .array(a); throw Failure(why: "nothing to remove") }
                removed = a.remove(at: i)
                parent = .array(a)
            default:
                throw Failure(why: "nothing to remove")
            }
        }
        return removed
    }

    /// Walks to the parent of `at`'s last token and lets `body` change it there. Each container on the
    /// way is taken out of the tree while it's changed, so nothing above it is copied.
    private static func edit(_ doc: inout JSONValue, _ at: ArraySlice<String>,
                             _ body: (inout JSONValue, String) throws -> Void) throws {
        guard let first = at.first else { return }
        if at.count == 1 { try body(&doc, first); return }
        switch doc {
        case .object(var o):
            guard var child = o[first] else { throw Failure(why: "nothing at \(first)") }
            doc = .null
            o[first] = .null
            defer { o[first] = child; doc = .object(o) }
            try edit(&child, at.dropFirst(), body)
        case .array(var a):
            guard let i = index(first, in: a.count) else { throw Failure(why: "nothing at index \(first)") }
            var child = a[i]
            doc = .null
            a[i] = .null
            defer { a[i] = child; doc = .array(a) }
            try edit(&child, at.dropFirst(), body)
        default:
            throw Failure(why: "nothing inside a \(doc.kindName)")
        }
    }
}

private extension JSONValue {
    var object: [String: JSONValue]? { if case .object(let o) = self { return o }; return nil }
    /// an item's or a block's id
    var id: String? { object?["id"]?.string }
    var kindName: String {
        switch self {
        case .string: "string"
        case .number: "number"
        case .bool: "bool"
        case .object: "object"
        case .array: "list"
        case .null: "null"
        }
    }
}
