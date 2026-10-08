import Foundation

// Panes (docs/dev/panes.md; epic MB-338, the apps' part MB-342): a pane shows something that lives on
// a node, in one of four formats the node picks. The apps draw each format the same way for every
// extension, and register none. Frames go through core by id, as terminals' do.
//
// What's in this folder:
// - Pane.swift: the shared words (formats, inputs) the session and the renderers both use.
// - PaneSession.swift: one open pane on the stream: set, patch, input, refused, title, closed.
// - PaneBlocks.swift, PanePatch.swift, PaneBlocksView.swift: blocks v2 (16 types), patches by id
//   (`/b/<id>/…`, `/i/<id>/…`), and their drawing on the Mac, iPhone and iPad.
// Shared with the Mac.

/// What a node chose to show (pane_ctl `opened`'s `format`).
enum PaneFormat: String, Codable, Hashable {
    case blocks, board, terminal, page
}

/// Something done in a pane's content, sent to its node as `{"t": "pane", "op": "input", "event": …}`.
/// Each names the block that sent it. The node answers with a patch, or `refused` with a reason.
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

    var block: String {
        switch self {
        case .tap(let b, _), .submit(let b, _), .select(let b, _), .scrollEnd(let b): return b
        }
    }

    /// `event` as it goes on the wire: {kind, block, value}
    var event: JSONValue {
        switch self {
        case .tap(let b, let v): return .object(["kind": .string("tap"), "block": .string(b), "value": v ?? .null])
        case .submit(let b, let v): return .object(["kind": .string("submit"), "block": .string(b), "value": .object(v)])
        case .select(let b, let v): return .object(["kind": .string("select"), "block": .string(b), "value": .string(v)])
        case .scrollEnd(let b): return .object(["kind": .string("scroll_end"), "block": .string(b), "value": .null])
        }
    }
}
