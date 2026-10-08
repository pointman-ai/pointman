import Foundation

// A person's layout, kept in core (docs/dev/panes.md, "Layouts"; windows and tabs from James and
// shipwright, thread 5179 [5226]/[5227]): windows, each with tabs, each tab a tree of panes. It names
// how to open each pane, never a pane's id, so opening it opens fresh panes. Panes are addressed
// herdr's way: `w1:t2:p3` is window 1, tab 2, pane 3, panes counted in reading order (the tree's
// order: left to right in a row, top to bottom in a column); `t2:p3` is the front window's, `p3` the
// current tab's. Changes are made here first and drawn at once, then saved with the version they
// were made on (409: another device or an agent saved first; theirs comes back as layout.updated).
// Shared with the Mac.

struct PaneLayout: Codable, Hashable {
    var version: Int = 0
    var windows: [Window] = [Window()]

    struct Window: Codable, Hashable {
        var tabs: [Tab] = [Tab()]
        /// the tab in front (0-based on the wire)
        var tab: Int = 0
    }

    struct Tab: Codable, Hashable {
        var title: String?
        var root: Node = .pane(.thread(nil))
    }

    /// A split of two or more, or one pane.
    indirect enum Node: Codable, Hashable {
        /// `h`: side by side; `v`: one above the other. `ratio` is the first child's share.
        case split(axis: Axis, ratio: Double?, children: [Node])
        case pane(Spec)

        enum Axis: String, Codable, Hashable { case h, v }

        private enum Keys: String, CodingKey { case split, ratio, children, pane }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: Keys.self)
            if let axis = try c.decodeIfPresent(Axis.self, forKey: .split) {
                self = .split(axis: axis, ratio: try c.decodeIfPresent(Double.self, forKey: .ratio),
                              children: try c.decode([Node].self, forKey: .children))
            } else {
                self = .pane(try c.decode(Spec.self, forKey: .pane))
            }
        }

        func encode(to encoder: Encoder) throws {
            var c = encoder.container(keyedBy: Keys.self)
            switch self {
            case .split(let axis, let ratio, let children):
                try c.encode(axis, forKey: .split)
                try c.encodeIfPresent(ratio, forKey: .ratio)
                try c.encode(children, forKey: .children)
            case .pane(let spec):
                try c.encode(spec, forKey: .pane)
            }
        }

        /// the panes, in reading order
        var panes: [Spec] {
            switch self {
            case .pane(let s): return [s]
            case .split(_, _, let children): return children.flatMap(\.panes)
            }
        }
    }

    /// How to open one pane. Threads and boards are core's own (native); the rest are an extension's
    /// pane or a terminal. Kept as core sends it, so a kind this app doesn't know survives a save.
    struct Spec: Codable, Hashable {
        var raw: [String: JSONValue]

        init(_ raw: [String: JSONValue]) { self.raw = raw }
        init(from decoder: Decoder) throws { raw = try decoder.singleValueContainer().decode([String: JSONValue].self) }
        func encode(to encoder: Encoder) throws {
            var c = encoder.singleValueContainer()
            try c.encode(raw)
        }

        static func thread(_ id: String?) -> Spec {
            var r: [String: JSONValue] = ["kind": .string("thread")]
            if let id { r["thread"] = .string(id) }
            return Spec(r)
        }

        static func ext(_ name: String, open: String, target: JSONValue) -> Spec {
            Spec(["extension": .string(name), "open": .string(open), "target": target])
        }

        /// `thread`, `board`, `terminal`, or `extension` for an extension's pane
        var kind: String { raw["kind"]?.string ?? (raw["extension"] != nil ? "extension" : "unknown") }

        /// What to ask core for, for an extension's pane.
        func request(context: PaneContext = PaneContext()) -> PaneRequest? {
            guard let ext = raw["extension"]?.string, let open = raw["open"]?.string else { return nil }
            return PaneRequest(ext: ext, open: open, target: raw["target"] ?? .object([:]),
                               machine: raw["machine"]?.string, context: context)
        }
    }
}

/// `w1:t2:p3`, `t2:p3`, `w2:p3` or `p3`: 1-based on screen, as people and agents say them.
struct PaneAddress: Hashable, CustomStringConvertible {
    var window: Int?
    var tab: Int?
    var pane: Int

    init(window: Int? = nil, tab: Int? = nil, pane: Int) {
        self.window = window
        self.tab = tab
        self.pane = pane
    }

    init?(_ text: String) {
        var w: Int?, t: Int?, p: Int?
        for part in text.lowercased().split(separator: ":") {
            guard let letter = part.first, let n = Int(part.dropFirst()), n >= 1 else { return nil }
            switch letter {
            case "w" where w == nil && t == nil && p == nil: w = n
            case "t" where t == nil && p == nil: t = n
            case "p" where p == nil: p = n
            default: return nil
            }
        }
        guard let p else { return nil }
        self.init(window: w, tab: t, pane: p)
    }

    var description: String {
        [window.map { "w\($0)" }, tab.map { "t\($0)" }, "p\(pane)"].compactMap { $0 }.joined(separator: ":")
    }
}

extension PaneLayout {
    /// Where an address points, with unnamed parts filled from what's in front (`front`: the window
    /// in front, 0-based). Nil if there's no such pane.
    func resolve(_ a: PaneAddress, front: Int = 0) -> (window: Int, tab: Int, pane: Int)? {
        let w = (a.window ?? (front + 1)) - 1
        guard windows.indices.contains(w) else { return nil }
        let t = a.tab.map { $0 - 1 } ?? windows[w].tab
        guard windows[w].tabs.indices.contains(t) else { return nil }
        let p = a.pane - 1
        guard windows[w].tabs[t].root.panes.indices.contains(p) else { return nil }
        return (w, t, p)
    }

    /// The address of a pane, written fully.
    static func address(window: Int, tab: Int, pane: Int) -> PaneAddress {
        PaneAddress(window: window + 1, tab: tab + 1, pane: pane + 1)
    }
}
