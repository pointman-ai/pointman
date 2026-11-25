import Foundation
import OpenAPIRuntime

// A person's layout, kept in core (docs/dev/panes.md, "Layouts"; windows and tabs from James and
// shipwright, channel 5179 [5226]/[5227]): windows, each with tabs, each tab a tree of panes. It names
// how to open each pane, never a pane's id, so opening it opens fresh panes. Panes are addressed
// by place: `w1:t2:p3` is window 1, tab 2, pane 3, panes counted in reading order (the tree's
// order: left to right in a row, top to bottom in a column); `t2:p3` is the front window's, `p3` the
// current tab's. Changes are made here first and drawn at once, then saved with the version they
// were made on (409: another device or an agent saved first; theirs comes back as layout.updated).
// Shared with the Mac.

struct PaneLayout: Codable, Hashable {
    var version: Int = 0
    var windows: [Window] = [Window()]
    /// who saved it last (a handle): an agent's change says so, with an Undo (read only; never sent)
    var updatedBy: String?
    /// the device whose panes these are (read only; never sent): nil for a token with no device
    var device: Device?

    /// This device, as core knows it (James, channel 7235 [7331]): its own panes, unless it shares
    /// one layout with the other devices of yours that share.
    struct Device: Codable, Hashable {
        let id: String
        let name: String
        var shares: Bool
    }

    init(version: Int = 0, windows: [Window] = [Window()], updatedBy: String? = nil) {
        self.version = version
        self.windows = windows
        self.updatedBy = updatedBy
    }

    private enum Keys: String, CodingKey {
        case version, windows, device
        case updatedBy = "updated_by"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Keys.self)
        version = try c.decodeIfPresent(Int.self, forKey: .version) ?? 0
        windows = try c.decodeIfPresent([Window].self, forKey: .windows) ?? [Window()]
        if windows.isEmpty { windows = [Window()] }
        updatedBy = try c.decodeIfPresent(String.self, forKey: .updatedBy)
        device = try c.decodeIfPresent(Device.self, forKey: .device)
    }

    /// what's saved: the version it was made on and the windows
    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Keys.self)
        try c.encode(version, forKey: .version)
        try c.encode(windows, forKey: .windows)
    }

    /// GetPaneLayout's and UpdatePaneLayout's: who saved it last by handle, from `linked`.
    init(_ l: Components.Schemas.PaneLayout, linked: Linked) {
        self.init(version: Int(l.version ?? 0), windows: (l.windows ?? []).map(Window.init), updatedBy: linked.member(l.updatedBy)?.handle)
        if windows.isEmpty { windows = [Window()] }
        device = l.device.map { Device(id: $0.id ?? "", name: $0.name ?? "", shares: $0.shares ?? false) }
    }

    /// The windows as UpdatePaneLayout takes them.
    func typedWindows() throws -> [Components.Schemas.PaneLayoutWindow] {
        try windows.map { w in
            Components.Schemas.PaneLayoutWindow(tab: Int32(w.tab), tabs: try w.tabs.map { .init(root: try $0.root.typed(), title: $0.title) })
        }
    }

    /// the front window's tab in front: what the Mac's tiles and the iPad's panes show
    var front: Tab {
        get { windows[0].tabs[min(max(windows[0].tab, 0), windows[0].tabs.count - 1)] }
        set {
            let t = min(max(windows[0].tab, 0), windows[0].tabs.count - 1)
            windows[0].tabs[t] = newValue
        }
    }

    struct Window: Codable, Hashable {
        var tabs: [Tab] = [Tab()]
        /// the tab in front (0-based on the wire)
        var tab: Int = 0

        init(tabs: [Tab] = [Tab()], tab: Int = 0) {
            self.tabs = tabs
            self.tab = tab
        }

        /// A typed window: its tabs' trees as the app keeps them, the tab in front by its place.
        init(_ w: Components.Schemas.PaneLayoutWindow) {
            tabs = w.tabs.map { Tab(title: $0.title, root: Node($0.root)) }
            if tabs.isEmpty { tabs = [Tab()] }
            tab = Int(w.tab ?? 0)
        }

        /// A window with no tabs has one, as a layout with no windows has one: core takes `"tabs": []`,
        /// and the tab in front was tabs[-1], which crashed every device on that layout (iobugs, channel 7376).
        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            tabs = try c.decodeIfPresent([Tab].self, forKey: .tabs) ?? [Tab()]
            if tabs.isEmpty { tabs = [Tab()] }
            tab = try c.decodeIfPresent(Int.self, forKey: .tab) ?? 0
        }
    }

    struct Tab: Codable, Hashable {
        var title: String?
        var root: Node = .pane(.channel(nil))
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

        /// A typed node: a split (its axis as `h` or `v`; another reads as `h`), or a pane's free-form JSON as it is.
        init(_ n: Components.Schemas.PaneLayoutNode) {
            if let s = n.split {
                self = .split(axis: BoardV1.word(s.axis, "AXIS_").flatMap(Axis.init(rawValue:)) ?? .h, ratio: s.ratio,
                              children: s.children.map(Node.init))
            } else {
                var raw: [String: JSONValue] = [:]
                if let o = n.pane.flatMap({ BoardV1.plain($0) })?.object { raw = o }
                self = .pane(Spec(raw))
            }
        }

        /// As UpdatePaneLayout takes it.
        func typed() throws -> Components.Schemas.PaneLayoutNode {
            switch self {
            case .split(let axis, let ratio, let children):
                return .init(split: .init(axis: BoardV1.enumValue(axis.rawValue, "AXIS_"), children: try children.map { try $0.typed() },
                                          ratio: ratio))
            case .pane(let spec):
                return .init(pane: try BoardV1.decode(OpenAPIObjectContainer.self, from: BoardV1.protoEncoder.encode(spec.raw)))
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

    /// How to open one pane. Channels and projects are core's own (native); the rest are an extension's
    /// pane or a terminal. Kept as core sends it, so a kind this app doesn't know survives a save.
    struct Spec: Codable, Hashable {
        var raw: [String: JSONValue]

        init(_ raw: [String: JSONValue]) { self.raw = raw }
        init(from decoder: Decoder) throws { raw = try decoder.singleValueContainer().decode([String: JSONValue].self) }
        func encode(to encoder: Encoder) throws {
            var c = encoder.singleValueContainer()
            try c.encode(raw)
        }

        static func channel(_ id: String?) -> Spec {
            var r: [String: JSONValue] = ["kind": .string("channel")]
            if let id { r["channel"] = .string(id) }
            return Spec(r)
        }

        /// A Project panel (MB-377): a connected project's board, by key; with none, it asks which.
        static func project(_ key: String?) -> Spec {
            var r: [String: JSONValue] = ["kind": .string("project")]
            if let key { r["project"] = .string(key) }
            return Spec(r)
        }

        /// `machine`: the one it opens on (a sign-in's, EXT-156); nil: where the app picks
        static func ext(_ name: String, open: String, target: JSONValue, machine: String? = nil) -> Spec {
            var r: [String: JSONValue] = ["extension": .string(name), "open": .string(open), "target": target]
            if let machine { r["machine"] = .string(machine) }
            return Spec(r)
        }

        /// A call's panel (VOICE-16): the call, and the machine that hosts it.
        static func call(_ c: CallState) -> Spec {
            Spec(["kind": .string("call"), "call": .string(c.id), "machine": .string(c.machine)])
        }

        /// `channel`, `project`, `terminal`, or `extension` for an extension's pane
        var kind: String { raw["kind"]?.string ?? (raw["extension"] != nil ? "extension" : "unknown") }

        /// What to ask core for, for an extension's pane or a call's.
        func request(context: PaneContext = PaneContext()) -> PaneRequest? {
            if kind == "call", let call = raw["call"]?.string {
                return .call(call, machine: raw["machine"]?.string.map(MachineNames.shared.key(stored:)), context: context)
            }
            guard let ext = raw["extension"]?.string, let open = raw["open"]?.string else { return nil }
            return PaneRequest(ext: ext, open: open, target: raw["target"] ?? .object([:]),
                               machine: raw["machine"]?.string.map(MachineNames.shared.key(stored:)), context: context)   // its id (TYPES-20)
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
