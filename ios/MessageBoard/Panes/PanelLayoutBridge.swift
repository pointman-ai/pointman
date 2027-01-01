import Foundation

// Tiles (the Mac's, the iPad's) as core's layout (docs/dev/panes.md, "Layouts"; MB-342): a tab's tree of panes,
// saved to core so the iPad and an agent see the same, and read back when they change it. The tiles
// split in two (first, second); core's splits take up to 8, so a longer row becomes nested halves
// with the room shared out evenly. Core's layout has no ids: a layout read back keeps the panels it
// can match (same content, in reading order), so an open terminal or channel stays open and a panel
// that moved glides there instead of being drawn anew. Shared with the Mac.

enum PanelLayoutBridge {
    /// How to open a panel's content again, as core's layout says it (never what's open in it now).
    static func spec(_ c: PanelContent?, terminal: (String) -> TerminalTarget? = { _ in nil }) -> PaneLayout.Spec {
        guard let c else { return .channel(nil) }
        let made = computed(c, terminal: terminal)
        // what core added to it (`opened_by` on an agent's pane) stays while the panel still shows the same
        // thing, so a layout read back matches it and nothing is opened again (shipwright, 5179 [5451])
        if c.kind != .pane, let kept = c.pane, kept != made, covers(kept, made) { return kept }
        return made
    }

    /// `kept` says everything `made` does (and maybe more)
    static func covers(_ kept: PaneLayout.Spec, _ made: PaneLayout.Spec) -> Bool {
        made.raw.allSatisfy { kept.raw[$0.key] == $0.value }
    }

    private static func computed(_ c: PanelContent, terminal: (String) -> TerminalTarget?) -> PaneLayout.Spec {
        switch c.kind {
        case .channel:
            var spec = PaneLayout.Spec.channel(c.channel.map { "ch_\($0)" })
            if c.channel == nil { spec.raw["list"] = .string("channels") }           // the Channels pane, kept as one (MB-1249)
            if let root = c.root { spec.raw["thread"] = .string("post_\(root)") }   // a thread's (docs/dev/replies.md)
            return spec
        case .terminal:
            if let s = c.session, let target = terminal(s) { return terminalSpec(target) }
            return c.pane ?? PaneLayout.Spec(["kind": .string("terminal"), "terminal": .object([:])])
        case .accounts:
            return .ext("rota", open: "accounts", target: .object(c.source.map { ["source": .string($0)] } ?? [:]))
        case .inbox:                                // the inbox, or the list it shows instead (5179 [12954])
            var r: [String: JSONValue] = ["kind": .string("inbox")]
            if let l = c.list, l != .inbox { r["list"] = .string(l.rawValue) }
            return PaneLayout.Spec(r)
        case .extensions:
            var r: [String: JSONValue] = ["kind": .string("extensions")]
            if let l = c.listing { r["listing"] = .string(l) }
            return PaneLayout.Spec(r)
        case .project:
            var spec = PaneLayout.Spec.project(c.project)
            if c.roadmap == true { spec.raw["roadmap"] = .bool(true) }        // every project's plan (2141 [16126])
            return spec
        case .file, .artifact:
            var r: [String: JSONValue] = ["kind": .string("asset"), "as": .string(c.kind.rawValue)]
            if let a = c.asset { r["asset"] = .string("asset_\(a)") }
            if let v = c.version { r["version"] = .number(Double(v)) }
            if let t = c.title { r["title"] = .string(t) }
            if let th = c.channel { r["channel"] = .string("ch_\(th)") }       // swipe through its channel's files
            if let s = c.seek { r["seek"] = .number(s) }
            return PaneLayout.Spec(r)
        case .page:
            var r: [String: JSONValue] = ["kind": .string("page")]
            if let u = c.url { r["url"] = .string(u) }
            if let th = c.channel { r["channel"] = .string("ch_\(th)") }
            return PaneLayout.Spec(r)
        case .profile:
            return PaneLayout.Spec(["kind": .string("profile"), "handle": .string(c.handle ?? "")])
        case .item:
            return PaneLayout.Spec(["kind": .string("item"), "item": .string(c.item ?? "")])
        case .attachments:
            return PaneLayout.Spec(["kind": .string("attachments"), "message": .string("post_\(c.message ?? 0)")])
        case .pane:
            return c.pane ?? .channel(nil)
        }
    }

    /// How a terminal opens again: an agent's session, or a shell on a machine (in a folder).
    /// A terminal pane as core's layout has it: `{"kind": "terminal", "terminal": {kind, machine, handle,
    /// folder, driver, command}, "ref": …}`, the ref beside `terminal`, where core's tools look for it
    /// (docs/dev/agent-terminals.md; the app wrote it inside, so core never found an agent's shell: panels,
    /// 7347 [7852]). What else `keeping` has (core's `opened_by`, `state`) stays while it's the same terminal.
    static func terminalSpec(_ target: TerminalTarget, keeping old: PaneLayout.Spec? = nil) -> PaneLayout.Spec {
        var t: [String: JSONValue] = ["kind": .string(target.kind.rawValue), "machine": .string(target.machine)]
        if let h = target.handle { t["agent"] = agentRef(h) }        // its member's id, its handle to show (TYPES-20)
        if let f = target.folder { t["folder"] = .string(f) }
        if let d = target.driver { t["driver"] = .string(d) }               // an agent's pane (channel 7347)
        if let c = target.command { t["command"] = .string(c) }             // the program it starts (EXT-16)
        var same = terminalTarget(old)
        same?.paneRef = target.paneRef
        var raw = same == target ? old?.raw ?? [:] : [:]
        raw["kind"] = .string("terminal")
        raw["terminal"] = .object(t)
        raw["ref"] = target.paneRef.map(JSONValue.string)                   // how agents find a shell
        return PaneLayout.Spec(raw)
    }

    /// What a layout's terminal pane opens: an agent's session, or a shell (with the agent let type in it
    /// and the pane's ref, when it has them). nil for anything else.
    static func terminalTarget(_ spec: PaneLayout.Spec?) -> TerminalTarget? {
        guard case .object(let t)? = spec?.raw["terminal"], let kept = t["machine"]?.string else { return nil }
        let machine = MachineNames.shared.key(stored: kept)      // a hostname kept from before reads as its id (TYPES-20)
        if t["kind"]?.string == "session", let agent = agent(of: t) { return .session(agent.handle, on: machine) }
        return .shell(on: machine, in: t["folder"]?.string, driver: t["driver"]?.string, paneRef: spec?.raw["ref"]?.string,
                      command: t["command"]?.string)
    }

    /// An agent as a layout keeps it (TYPES-20; shipwright, channel 24392 [24509]: "store the id, show the name"): its
    /// member's id, and its handle now to show.
    static func agentRef(_ handle: String) -> JSONValue {
        var ref: [String: JSONValue] = ["name": .string(handle)]
        if let m = Directory.shared.member(handle) { ref["id"] = .string("mem_\(m.id)") }
        return .object(ref)
    }

    /// The agent a kept terminal is a session of: by its member's id, under its handle now; a layout from before kept
    /// only a handle, read while a member still has it. `gone`: no member has it now (renamed or removed since), so it
    /// keeps the handle it was kept under, to say which.
    static func agent(of t: [String: JSONValue]) -> (handle: String, gone: Bool)? {
        if case .object(let ref)? = t["agent"] {
            if let id = ref["id"]?.string, id.hasPrefix("mem_"), let n = Int(id.dropFirst(4)), let m = Directory.shared.member(id: n) {
                return (m.handle, false)
            }
            if let name = ref["name"]?.string { return (name, Directory.shared.member(name) == nil) }
            return nil
        }
        guard let handle = t["handle"]?.string else { return nil }
        return (handle, Directory.shared.member(handle) == nil)
    }

    /// A layout pane as a panel's content. A channel with none named is a panel asking what goes in it.
    /// Whatever core says beyond what the panel shows (who opened it) is kept with it.
    static func content(_ s: PaneLayout.Spec) -> PanelContent? {
        guard var c = mapped(s) else { return nil }
        if c.kind != .pane, c.kind != .terminal, computed(c, terminal: { _ in nil }) != s { c.pane = s }
        return c
    }

    private static func mapped(_ s: PaneLayout.Spec) -> PanelContent? {
        let raw = s.raw
        func number(_ key: String, _ prefix: String) -> Int? {
            raw[key]?.string.flatMap { Int($0.hasPrefix(prefix) ? String($0.dropFirst(prefix.count)) : $0) } ?? raw[key]?.int
        }
        switch s.kind {
        case "channel":
            guard let channel = number("channel", "ch_") else {
                return raw["list"]?.string == "channels" ? PanelContent(kind: .channel) : nil      // the Channels pane (MB-1249)
            }
            return number("thread", "post_").map { .thread(channel, root: $0) } ?? .channel(channel)
        case "terminal":
            return PanelContent(kind: .terminal, pane: s)
        case "inbox":                               // a list that isn't one reads as the inbox (and is kept, as `pane`)
            return .list(raw["list"]?.string.flatMap(PanelList.init(rawValue:)) ?? .inbox)
        case "extensions":
            return PanelContent(kind: .extensions, listing: raw["listing"]?.string.flatMap { Marketplace.validPath($0) ? $0 : nil })
        case "project":
            return raw["roadmap"] == .bool(true) ? .roadmap : .project(raw["project"]?.string)
        case "asset":
            return PanelContent(kind: raw["as"]?.string == "artifact" ? .artifact : .file, channel: number("channel", "ch_"),
                                asset: number("asset", "asset_"), version: raw["version"]?.int, title: raw["title"]?.string,
                                seek: raw["seek"]?.double)
        case "profile":
            return raw["handle"]?.string.flatMap { $0.isEmpty ? nil : PanelContent.profile($0) } ?? PanelContent(kind: .pane, pane: s)
        case "item":
            return raw["item"]?.string.flatMap { $0.isEmpty ? nil : PanelContent.item($0) } ?? PanelContent(kind: .pane, pane: s)
        case "attachments":
            return number("message", "post_").map(PanelContent.attachments(of:)) ?? PanelContent(kind: .pane, pane: s)
        case "page":
            return PanelContent(kind: .page, channel: number("channel", "ch_"), url: raw["url"]?.string)
        case "extension" where raw["extension"]?.string == "github" && raw["open"]?.string == "view":
            // github's view pane is gone (0.6.0; James, Github channel 8446): a layout that has one opens its link as a page
            if case .object(let t)? = raw["target"], let url = t["url"]?.string { return PanelContent(kind: .page, url: url) }
            return PanelContent(kind: .pane, pane: s)
        case "extension" where raw["extension"]?.string == "trace":
            // Trace's panes are core's now (MB-1007): a layout that has one opens core's, and keeps it once saved
            return PanelContent(kind: .pane, pane: CoreTrace(extension: raw)?.spec ?? s)
        case "extension" where raw["extension"]?.string == "rota" && raw["open"]?.string == "accounts":
            if case .object(let t)? = raw["target"] { return PanelContent(kind: .accounts, source: t["source"]?.string) }
            return PanelContent(kind: .accounts)
        default:
            return PanelContent(kind: .pane, pane: s)                // an extension's pane, or a kind for later
        }
    }

    static func node(_ tree: PanelNode, terminal: (String) -> TerminalTarget? = { _ in nil }) -> PaneLayout.Node {
        switch tree {
        case .leaf(let p):
            return .pane(spec(p.content, terminal: terminal))
        case .split(let axis, let ratio, let a, let b):
            return .split(axis: axis == .h ? .h : .v, ratio: ratio, children: [node(a, terminal: terminal), node(b, terminal: terminal)])
        }
    }

    /// Core's tree as tiles, keeping the panels of `old` it can match, so they keep their ids.
    static func tree(_ n: PaneLayout.Node, reusing old: PanelNode? = nil, terminal: (String) -> TerminalTarget? = { _ in nil }) -> PanelNode {
        var unused = old?.leaves ?? []
        return build(n, &unused, terminal)
    }

    private static func build(_ n: PaneLayout.Node, _ unused: inout [Panel], _ terminal: (String) -> TerminalTarget?) -> PanelNode {
        switch n {
        case .pane(let s):
            let opens = CoreTrace(extension: s.raw)?.spec                 // a Trace pane, as it opens now (MB-1007)
            if let i = unused.firstIndex(where: { spec($0.content, terminal: terminal) == s || opens != nil && $0.content?.pane == opens }) {
                return .leaf(unused.remove(at: i))
            }
            return .leaf(Panel(content: content(s)))
        case .split(let axis, let ratio, let children):
            guard let first = children.first else { return .leaf(Panel()) }
            guard children.count > 1 else { return build(first, &unused, terminal) }
            let share = ratio ?? 1 / Double(children.count)
            let rest: PaneLayout.Node = children.count == 2 ? children[1]
                : .split(axis: axis, ratio: 1 / Double(children.count - 1), children: Array(children.dropFirst()))
            let a = build(first, &unused, terminal)
            let b = build(rest, &unused, terminal)
            return .split(axis: axis == .h ? .h : .v, ratio: min(max(share, PanelNode.minRatio), 1 - PanelNode.minRatio),
                          first: a, second: b)
        }
    }
}
