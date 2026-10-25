import Foundation
import OpenAPIRuntime

// Panes (docs/dev/panes.md; epic MB-338, the apps' part MB-342): a pane shows something that lives on
// a node, in one of five formats the node picks. The apps draw each format the same way for every
// extension, and register none. Frames go through core by id, as terminals' do.
//
// What's in this folder:
// - Pane.swift: the shared words (formats, inputs) the session and the renderers both use.
// - PaneSession.swift: one open pane on the stream: set, edit, input, refused, title, closed.
// - PaneBlocks.swift, PaneEdits.swift, PaneBlocksView.swift: blocks v2 (19 types), edits by block name and
//   item id (stream.proto's PaneEdit), and their drawing on the Mac, iPhone and iPad.
// Shared with the Mac.

/// What a node chose to show (pane_ctl `opened`'s `format`).
enum PaneFormat: String, Codable, Hashable {
    case blocks, board, terminal, page
    /// live frames on a direct path only (docs/dev/video.md; Panes/PaneVideo.swift)
    case video
    /// sound both ways on a direct path only: a voice call (docs/dev/call.md; Panes/PaneCall.swift)
    case call
}

/// Something done in a pane's content, sent to its node as a `pane.input` (its event's kind, and the rest as its fields).
/// Each names the block that sent it. The node answers with an edit, or `refused` with a reason.
enum PaneInput: Hashable {
    /// a button (`actions`) or a row (`table`, `list`); `value` is the row's or button's id when the
    /// block has several
    case tap(block: String, value: JSONValue? = nil)
    /// a form's values by field id; a `secret-ref` field's value is the vault item's name, never a secret
    case submit(block: String, values: [String: JSONValue])
    /// a tab, or a list's row picked
    case select(block: String, value: String)
    /// a list with `more` scrolled to its end: load more
    case scrollEnd(block: String)
    /// a `board` pane's own gestures (panes.md, "Boards"), by item id: a card moved to one of the
    /// board's `states` (by name), put just before or after another, opened, or its fields edited
    case move(item: String, to: String)
    case rank(item: String, before: String? = nil, after: String? = nil)
    case open(item: String)
    case edit(item: String, fields: [String: JSONValue])
    /// a new card (its `title`, `state` and anything `edit` takes), and a comment on one (patchbay, 5179 [6065])
    case create(fields: [String: JSONValue])
    case comment(item: String, body: String)
    /// a `checklist`'s row ticked or unticked, added (after a row, else at the end), its text changed, moved
    /// just before or after another, or deleted; and a `list` item swiped (or its menu): the swipe's id
    case check(block: String, item: String, done: Bool)
    case add(block: String, text: String, after: String? = nil)
    case editText(block: String, item: String, text: String)
    case reorder(block: String, item: String, before: String? = nil, after: String? = nil)
    case delete(block: String, item: String)
    case swipe(block: String, item: String, action: String)
    /// a `waterfall` span's card opened: the extension puts in its `input` and `output` (docs/dev/panes.md)
    case openSpan(block: String, span: String)
    /// a `traces` list scrolled to its end: the traces that ended before `before` (ISO 8601), sent to every machine's
    /// pane (EXT-70, patchbay 17979 [19179])
    case more(block: String, before: String)

    /// the block that sent it (nil for a board's gestures, which name an item)
    var block: String? {
        switch self {
        case .tap(let b, _), .submit(let b, _), .select(let b, _), .scrollEnd(let b): return b
        case .check(let b, _, _), .add(let b, _, _), .editText(let b, _, _), .reorder(let b, _, _, _), .delete(let b, _),
             .swipe(let b, _, _), .openSpan(let b, _), .more(let b, _): return b
        case .move, .rank, .open, .edit, .create, .comment: return nil
        }
    }

    /// `event` as it goes on the wire: {kind, block, value}, or a board's {kind, item, …}
    var event: JSONValue {
        switch self {
        case .tap(let b, let v): return .object(["kind": .string("tap"), "block": .string(b), "value": v ?? .null])
        case .submit(let b, let v): return .object(["kind": .string("submit"), "block": .string(b), "value": .object(v)])
        case .select(let b, let v): return .object(["kind": .string("select"), "block": .string(b), "value": .string(v)])
        case .scrollEnd(let b): return .object(["kind": .string("scroll_end"), "block": .string(b), "value": .null])
        case .move(let i, let to): return .object(["kind": .string("move"), "item": .string(i), "to": .string(to)])
        case .rank(let i, let before, let after):
            var e: [String: JSONValue] = ["kind": .string("rank"), "item": .string(i)]
            if let before { e["before"] = .string(before) }
            if let after { e["after"] = .string(after) }
            return .object(e)
        case .open(let i): return .object(["kind": .string("open"), "item": .string(i)])
        case .edit(let i, let f): return .object(["kind": .string("edit"), "item": .string(i), "fields": .object(f)])
        case .create(let f): return .object(["kind": .string("create"), "fields": .object(f)])
        case .comment(let i, let b): return .object(["kind": .string("comment"), "item": .string(i), "body": .string(b)])
        case .check(let b, let i, let done):
            return .object(["kind": .string(done ? "check" : "uncheck"), "block": .string(b), "item": .string(i)])
        case .add(let b, let text, let after):
            var e: [String: JSONValue] = ["kind": .string("add"), "block": .string(b), "text": .string(text)]
            if let after { e["after"] = .string(after) }
            return .object(e)
        case .editText(let b, let i, let text):
            return .object(["kind": .string("edit"), "block": .string(b), "item": .string(i), "text": .string(text)])
        case .reorder(let b, let i, let before, let after):
            var e: [String: JSONValue] = ["kind": .string("move"), "block": .string(b), "item": .string(i)]
            if let before { e["before"] = .string(before) }
            if let after { e["after"] = .string(after) }
            return .object(e)
        case .delete(let b, let i): return .object(["kind": .string("delete"), "block": .string(b), "item": .string(i)])
        case .swipe(let b, let i, let action):
            return .object(["kind": .string("swipe"), "block": .string(b), "item": .string(i), "action": .string(action)])
        case .openSpan(let b, let span): return .object(["kind": .string("open"), "block": .string(b), "span": .string(span)])
        case .more(let b, let before): return .object(["kind": .string("more"), "block": .string(b), "before": .string(before)])
        }
    }
}

extension PaneInput {
    /// As stream.proto's PaneInput.
    var typed: Components.Schemas.PaneInput? { .init(event: event) }
}

extension Components.Schemas.PaneInput {
    /// An input's event as it goes: its `kind`, and the rest of it as the fields. nil for one with no kind.
    init?(event: JSONValue) {
        guard case .object(var fields) = event, case .string(let kind)? = fields.removeValue(forKey: "kind") else { return nil }
        guard !fields.isEmpty else { self.init(kind: kind); return }
        guard let data = try? BoardV1.protoEncoder.encode(fields),
              let typed = try? BoardV1.decode(OpenAPIObjectContainer.self, from: data) else { return nil }
        self.init(fields: typed, kind: kind)
    }
}

/// JSON both ways: JSONSerialization's objects (a pane's target, a page's messages) and JSONValue.
enum PaneJSON {
    static func value(_ any: Any?) -> JSONValue? {
        guard let any, JSONSerialization.isValidJSONObject([any]),
              let data = try? JSONSerialization.data(withJSONObject: [any]) else { return nil }
        return (try? JSONDecoder().decode([JSONValue].self, from: data))?.first
    }

    static func any(_ value: JSONValue) -> Any? {
        guard let data = try? JSONEncoder().encode([value]) else { return nil }
        return ((try? JSONSerialization.jsonObject(with: data)) as? [Any])?.first
    }
}
