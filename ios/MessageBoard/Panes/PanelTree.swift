import CoreGraphics
import Foundation

// Tiles (James, channel 649 [4106], design asset 1392): the channel pane is one tree of splits, tmux's
// way. A panel shows one thing (a channel, the Claude accounts, a file, an artifact, a web page, Inbox,
// a project's board); a split puts two side by side (h) or one over the other (v), the first taking
// `ratio` of the room. With one panel it's the app as it always was. Everything here is plain values,
// so it's tested on its own (PanelTreeTests); the Mac's Panels.swift keeps the window's tree, and
// PanelsView.swift draws it. Shared with the iPad (MB-290).

/// What a panel shows.
enum PanelKind: String, Codable, CaseIterable, Identifiable {
    case channel, accounts, terminal, file, artifact, page, inbox, pane, project, extensions
    /// someone's profile, a task's card and a post's attachments: what pushed a page over the Mac's panels (MB-737)
    case profile, item, attachments

    var id: String { rawValue }

    /// A panel saved as `github`, the GitHub pane that's gone (James, Github channel 8446), comes back as a
    /// page of its link: the Mac's window and layouts and the iPad's tiles are kept as they were saved.
    init(from decoder: Decoder) throws {
        let raw = try decoder.singleValueContainer().decode(String.self)
        guard let kind = PanelKind(rawValue: raw == "github" ? "page" : raw) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "no panel kind \(raw)"))
        }
        self = kind
    }

    var title: String {
        switch self {
        case .channel: "Channel"
        case .accounts: "Rota"                          // rota's pane (James, channel 8028 [8035])
        case .terminal: "Terminal"
        case .file: "File"
        case .artifact: "Artifact"
        case .page: "Page"
        case .inbox: "Inbox"
        case .pane: "Pane"
        case .project: "Project"
        case .extensions: "Extensions"
        case .profile: "Profile"
        case .item: "Task"
        case .attachments: "Files"
        }
    }

    var symbol: String {
        switch self {
        case .channel: Replies.channelSymbol
        case .accounts: "gauge.with.dots.needle.50percent"
        case .terminal: "apple.terminal"
        case .file: "doc"
        case .artifact: "doc.richtext"
        case .page: "globe"
        case .inbox: "tray"
        case .pane: "square.on.square"
        case .project: "rectangle.split.3x1"
        case .extensions: "puzzlepiece.extension"
        case .profile: "person.crop.circle"
        case .item: "checkmark.square"
        case .attachments: "paperclip"
        }
    }
}

/// What an Inbox panel lists (James, channel 5179 [12954]): the inbox, Needs you, the machines or Telemetry, the four
/// in the one panel kind there was, your pins (MB-624) and the workflows, their list and editor (FLOW-6: "workflows
/// should exist as a panel type", 21252 [21273]), and your todos alone (MB-1252); its layout entry's `list` (none: the inbox). One that isn't one of them
/// reads as the inbox.
enum PanelList: String, Codable, CaseIterable {
    case inbox
    case needsYou = "needs_you"
    case machines
    case usage
    case pinned
    case workflows
    case todos

    init(from decoder: Decoder) throws {
        self = PanelList(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .inbox
    }

    var title: String {
        switch self {
        case .inbox: "Inbox"
        case .needsYou: "Needs you"
        case .machines: "Machines"
        case .usage: "Telemetry"
        case .pinned: "Pinned"
        case .workflows: "Workflows"
        case .todos: "Todos"
        }
    }

    var symbol: String {
        switch self {
        case .inbox: "tray"
        case .needsYou: "hand.point.up.left"
        case .machines: "desktopcomputer"
        case .usage: "chart.bar.xaxis"
        case .pinned: "pin"
        case .workflows: "arrow.triangle.branch"
        case .todos: "checklist"
        }
    }
}

/// A panel's content: its kind and what of that kind.
struct PanelContent: Codable, Hashable {
    var kind: PanelKind
    var channel: Int? = nil
    /// a channel panel on one root's thread, not its main stream (Support/Threads.swift)
    var root: Int? = nil
    /// a file's or an artifact's asset, and a file's version (nil: its latest)
    var asset: Int? = nil
    var version: Int? = nil
    /// the accounts' telemetry panel (`rota/accounts@mac-m4`); nil: the first there is
    var source: String? = nil
    /// a file's or an artifact's name, for its strip before it loads; a sign-in page's extension, its name
    var title: String? = nil
    /// a terminal panel's session (TerminalSession.id), while one is open in it
    var session: String? = nil
    /// a page's address (a Spacesheep page, one of our docs, any web page);
    /// `channel` is the channel it was opened from, where Add to Chat puts what's picked on a page
    var url: String? = nil
    /// an extension's pane, or a terminal, as core's layout says to open it (Panes/PaneLayout.swift)
    var pane: PaneLayout.Spec? = nil
    /// a Project panel's project, by key (MB, ALA); nil while it asks which (Panes/ProjectPane.swift)
    var project: String? = nil
    /// a Project panel on every project's plan, the Roadmap (MB-81), not one project's (James, channel 2141 [16126])
    var roadmap: Bool? = nil
    /// an Extensions panel's page, `publisher/id` (pointman://extensions/…); nil: Browse
    var listing: String? = nil
    /// an Inbox panel's list: Needs you, Machines, Telemetry, Pinned or Workflows; nil, the inbox (never `.inbox`:
    /// `list(_:)` makes them)
    var list: PanelList? = nil
    /// a Profile panel's member, by handle (MB-737)
    var handle: String? = nil
    /// a Task panel's item, by id (pointman://item/MB-123)
    var item: String? = nil
    /// an Attachments panel's post: every file it has
    var message: Int? = nil
    /// a file panel's place in a video or sound, in seconds
    var seek: Double? = nil

    static func channel(_ id: Int) -> PanelContent { .init(kind: .channel, channel: id) }

    /// Someone's profile.
    static func profile(_ handle: String) -> PanelContent { .init(kind: .profile, handle: handle) }

    /// A task's card, by item id.
    static func item(_ id: String) -> PanelContent { .init(kind: .item, item: id) }

    /// Every file of a post.
    static func attachments(of message: Int) -> PanelContent { .init(kind: .attachments, message: message) }

    /// A Project panel on `key`'s board (nil: asking which).
    static func project(_ key: String?) -> PanelContent { .init(kind: .project, project: key) }

    /// A Project panel on the Roadmap.
    static let roadmap = PanelContent(kind: .project, roadmap: true)

    /// What a Project panel shows, as its board's identity: a project's key, the Roadmap, or nil while it asks which.
    var board: String? { roadmap == true ? "roadmap" : project }

    /// Whether this panel already shows what `other` opens (a profile, a task, a post's files, a file), wherever it is in it.
    func shows(_ other: PanelContent) -> Bool {
        guard kind == other.kind else { return false }
        switch kind {
        case .profile: return handle?.lowercased() == other.handle?.lowercased()
        case .item: return item == other.item
        case .attachments: return message == other.message
        case .file, .artifact: return asset == other.asset
        default: return self == other
        }
    }

    /// An Inbox panel showing `list`.
    static func list(_ list: PanelList) -> PanelContent { .init(kind: .inbox, list: list == .inbox ? nil : list) }

    /// The list an Inbox panel shows; nil for any other kind.
    var shownList: PanelList? { kind == .inbox ? list ?? .inbox : nil }

    /// What it's called and its icon before what's in it: a thread's (Replies.sideTitle), an Inbox panel's list's
    /// (Needs you, Machines), else its kind's.
    var label: String { root != nil ? Replies.threadTitle(by: nil) : roadmap == true ? "Roadmap" : shownList?.title ?? kind.title }
    var symbol: String {
        root != nil ? Replies.threadSymbol : roadmap == true ? "chart.bar.doc.horizontal" : call != nil ? "phone.fill"
            : shownList?.symbol ?? kind.symbol
    }

    /// The extension whose logo is its icon (EXT-272): its pane's, or the one whose service a page is on; nil for the app's own.
    var ext: String? {
        switch kind {
        case .pane: pane?.raw["extension"]?.string
        case .accounts: "rota"
        case .page: url.flatMap { ExtensionLinks.ext(on: $0) }
        default: nil
        }
    }

    /// The call a call's pane is on (`call_N`); nil for any other.
    var call: String? { pane?.kind == "call" ? pane?.raw["call"]?.string : nil }
}

struct Panel: Codable, Hashable, Identifiable {
    var id = UUID()
    /// nil: a new panel asking what goes in it
    var content: PanelContent?
}

enum PanelAxis: String, Codable {
    /// side by side
    case h
    /// one over the other
    case v
}

enum PanelDirection: CaseIterable {
    case left, right, up, down

    var axis: PanelAxis { self == .left || self == .right ? .h : .v }
    /// toward the second of a split
    var forward: Bool { self == .right || self == .down }
}

indirect enum PanelNode: Codable, Hashable {
    case leaf(Panel)
    case split(axis: PanelAxis, ratio: Double, first: PanelNode, second: PanelNode)

    static let minRatio = 0.12

    /// The panels, left to right and top to bottom.
    var leaves: [Panel] {
        switch self {
        case .leaf(let p): [p]
        case .split(_, _, let a, let b): a.leaves + b.leaves
        }
    }

    var count: Int { leaves.count }

    func panel(_ id: UUID) -> Panel? { leaves.first { $0.id == id } }

    /// The tree's splits, sizes (rounded) and kinds of panel, without ids or which channel each shows:
    /// what a saved layout is compared by, so opening another channel doesn't count as a change.
    var shape: String {
        switch self {
        case .leaf(let p):
            return p.content?.kind.rawValue ?? "·"
        case .split(let axis, let ratio, let a, let b):
            return "\(axis.rawValue)\(Int((ratio * 100).rounded()))(\(a.shape),\(b.shape))"
        }
    }

    // MARK: changing it

    /// Its content, for the panel with this id.
    mutating func set(_ id: UUID, content: PanelContent?) {
        switch self {
        case .leaf(var p) where p.id == id:
            p.content = content
            self = .leaf(p)
        case .leaf:
            break
        case .split(let axis, let ratio, var a, var b):
            a.set(id, content: content)
            b.set(id, content: content)
            self = .split(axis: axis, ratio: ratio, first: a, second: b)
        }
    }

    /// Splits the panel: `new` goes after it (right or below), or before it, each with half.
    @discardableResult
    mutating func split(_ id: UUID, _ axis: PanelAxis, with new: Panel, before: Bool = false) -> Bool {
        switch self {
        case .leaf(let p) where p.id == id:
            self = before ? .split(axis: axis, ratio: 0.5, first: .leaf(new), second: .leaf(p))
                          : .split(axis: axis, ratio: 0.5, first: .leaf(p), second: .leaf(new))
            return true
        case .leaf:
            return false
        case .split(let ax, let ratio, var a, var b):
            let done = a.split(id, axis, with: new, before: before) || b.split(id, axis, with: new, before: before)
            self = .split(axis: ax, ratio: ratio, first: a, second: b)
            return done
        }
    }

    /// Takes the panel out; the one beside it grows into its room. The last panel stays.
    /// Returns where it was, for putting it back (⇧⌘T).
    mutating func close(_ id: UUID) -> ClosedPanel? {
        guard case .split = self else { return nil }
        return remove(id)
    }

    private mutating func remove(_ id: UUID) -> ClosedPanel? {
        guard case .split(let axis, let ratio, var a, var b) = self else { return nil }
        if case .leaf(let p) = a, p.id == id {
            self = b
            return ClosedPanel(panel: p, beside: b.leaves.first?.id, axis: axis, before: true, ratio: ratio)
        }
        if case .leaf(let p) = b, p.id == id {
            self = a
            return ClosedPanel(panel: p, beside: a.leaves.last?.id, axis: axis, before: false, ratio: ratio)
        }
        if let gone = a.remove(id) {
            self = .split(axis: axis, ratio: ratio, first: a, second: b)
            return gone
        }
        if let gone = b.remove(id) {
            self = .split(axis: axis, ratio: ratio, first: a, second: b)
            return gone
        }
        return nil
    }

    /// Puts a closed panel back beside the one it was beside (or beside `fallback` if that's gone too).
    mutating func reopen(_ closed: ClosedPanel, fallback: UUID) {
        let at = closed.beside.flatMap { panel($0) != nil ? $0 : nil } ?? fallback
        if split(at, closed.axis, with: closed.panel, before: closed.before) {
            setRatio(around: closed.panel.id, closed.ratio)
        }
    }

    /// The split holding this panel directly gets this ratio.
    private mutating func setRatio(around id: UUID, _ ratio: Double) {
        guard case .split(let axis, let r, var a, var b) = self else { return }
        let here = [a, b].contains { if case .leaf(let p) = $0 { return p.id == id }; return false }
        if here {
            self = .split(axis: axis, ratio: ratio, first: a, second: b)
        } else {
            a.setRatio(around: id, ratio)
            b.setRatio(around: id, ratio)
            self = .split(axis: axis, ratio: r, first: a, second: b)
        }
    }

    /// The two panels change places (each keeps its id and content; the room stays where it was).
    mutating func swap(_ x: UUID, _ y: UUID) {
        guard let px = panel(x), let py = panel(y) else { return }
        replace(x, with: py, and: y, with: px)
    }

    private mutating func replace(_ x: UUID, with px: Panel, and y: UUID, with py: Panel) {
        switch self {
        case .leaf(let p) where p.id == x: self = .leaf(px)
        case .leaf(let p) where p.id == y: self = .leaf(py)
        case .leaf: break
        case .split(let axis, let ratio, var a, var b):
            a.replace(x, with: px, and: y, with: py)
            b.replace(x, with: px, and: y, with: py)
            self = .split(axis: axis, ratio: ratio, first: a, second: b)
        }
    }

    /// A panel dragged by its strip onto another (James, 5179 [5647]): its old slot closes, and it takes
    /// the half of `target` on that side (`v` for upper or lower, `h` for left or right), the same change
    /// as an agent's `move_pane`. False when there's nothing to move.
    @discardableResult
    mutating func move(_ id: UUID, onto target: UUID, _ side: PanelDirection) -> Bool {
        guard id != target, panel(target) != nil else { return false }
        var t = self
        guard let gone = t.close(id), t.split(target, side.axis, with: gone.panel, before: !side.forward) else { return false }
        self = t
        return true
    }

    /// The panel before or after this one in reading order, round from the last to the first (⌘[ ⌘]).
    func panel(after id: UUID, forward: Bool) -> UUID? {
        let ids = leaves.map(\.id)
        guard ids.count > 1, let i = ids.firstIndex(of: id) else { return nil }
        return ids[(i + (forward ? 1 : ids.count - 1)) % ids.count]
    }

    /// The split at this path (false: first, true: second) gets this ratio.
    mutating func setRatio(at path: [Bool], _ ratio: Double) {
        guard case .split(let axis, let r, var a, var b) = self else { return }
        if path.isEmpty {
            self = .split(axis: axis, ratio: Self.clamp(ratio), first: a, second: b)
        } else if path[0] {
            b.setRatio(at: Array(path.dropFirst()), ratio)
            self = .split(axis: axis, ratio: r, first: a, second: b)
        } else {
            a.setRatio(at: Array(path.dropFirst()), ratio)
            self = .split(axis: axis, ratio: r, first: a, second: b)
        }
    }

    /// Moves the nearest edge of the panel along that arrow's axis by `step` of its split, toward the arrow.
    mutating func resize(_ id: UUID, _ direction: PanelDirection, step: Double = 0.05) {
        guard let path = path(to: id) else { return }
        // the innermost split on the way to it that's along the arrow's axis
        var best: [Bool]?
        var node = self
        var walked: [Bool] = []
        for turn in path {
            guard case .split(let axis, _, let a, let b) = node else { break }
            if axis == direction.axis { best = walked }
            walked.append(turn)
            node = turn ? b : a
        }
        guard let at = best, case .split(_, let ratio, _, _)? = self.node(at: at) else { return }
        setRatio(at: at, ratio + (direction.forward ? step : -step))
    }

    /// Every split shares its room evenly among the panels along its axis.
    mutating func even() {
        guard case .split(let axis, _, var a, var b) = self else { return }
        a.even()
        b.even()
        let wa = Double(a.weight(along: axis)), wb = Double(b.weight(along: axis))
        self = .split(axis: axis, ratio: wa / (wa + wb), first: a, second: b)
    }

    private func weight(along axis: PanelAxis) -> Int {
        guard case .split(let ax, _, let a, let b) = self, ax == axis else { return 1 }
        return a.weight(along: axis) + b.weight(along: axis)
    }

    static func clamp(_ ratio: Double) -> Double { min(1 - minRatio, max(minRatio, ratio)) }

    // MARK: where things are

    func path(to id: UUID) -> [Bool]? {
        switch self {
        case .leaf(let p): return p.id == id ? [] : nil
        case .split(_, _, let a, let b):
            if let p = a.path(to: id) { return [false] + p }
            if let p = b.path(to: id) { return [true] + p }
            return nil
        }
    }

    func node(at path: [Bool]) -> PanelNode? {
        guard let first = path.first else { return self }
        guard case .split(_, _, let a, let b) = self else { return nil }
        return (first ? b : a).node(at: Array(path.dropFirst()))
    }

    /// Each panel's room in `rect`, with `gap` between panels.
    func frames(in rect: CGRect, gap: CGFloat = 0) -> [UUID: CGRect] {
        var out: [UUID: CGRect] = [:]
        layout(in: rect, gap: gap) { id, r in out[id] = r } dividers: { _, _, _, _ in }
        return out
    }

    /// The panels' rooms, and each split's divider: its path, axis, the line between its two (in
    /// the middle of the gap) and the whole split's rect (for turning a drag into a ratio).
    func layout(in rect: CGRect, gap: CGFloat, path: [Bool] = [],
                panel: (UUID, CGRect) -> Void,
                dividers: ([Bool], PanelAxis, CGRect, CGRect) -> Void) {
        switch self {
        case .leaf(let p):
            panel(p.id, rect)
        case .split(let axis, let ratio, let a, let b):
            let (ra, rb, line) = Self.cut(rect, axis, ratio, gap)
            dividers(path, axis, line, rect)
            a.layout(in: ra, gap: gap, path: path + [false], panel: panel, dividers: dividers)
            b.layout(in: rb, gap: gap, path: path + [true], panel: panel, dividers: dividers)
        }
    }

    static func cut(_ r: CGRect, _ axis: PanelAxis, _ ratio: Double, _ gap: CGFloat) -> (CGRect, CGRect, CGRect) {
        switch axis {
        case .h:
            let room = max(0, r.width - gap), w = (room * ratio).rounded()
            return (CGRect(x: r.minX, y: r.minY, width: w, height: r.height),
                    CGRect(x: r.minX + w + gap, y: r.minY, width: room - w, height: r.height),
                    CGRect(x: r.minX + w, y: r.minY, width: gap, height: r.height))
        case .v:
            let room = max(0, r.height - gap), h = (room * ratio).rounded()
            return (CGRect(x: r.minX, y: r.minY, width: r.width, height: h),
                    CGRect(x: r.minX, y: r.minY + h + gap, width: r.width, height: room - h),
                    CGRect(x: r.minX, y: r.minY + h, width: r.width, height: gap))
        }
    }

    /// The panel next to this one in that direction: of those across its edge that share some of
    /// its side, the nearest, then the one sharing most, then the top or left one.
    func neighbour(of id: UUID, _ direction: PanelDirection) -> UUID? {
        let frames = frames(in: CGRect(x: 0, y: 0, width: 1000, height: 1000))
        guard let me = frames[id] else { return nil }
        let eps: CGFloat = 0.5
        var best: (id: UUID, distance: CGFloat, overlap: CGFloat, along: CGFloat)?
        for (other, r) in frames where other != id {
            let distance: CGFloat, overlap: CGFloat
            switch direction {
            case .right: distance = r.minX - me.maxX; overlap = min(me.maxY, r.maxY) - max(me.minY, r.minY)
            case .left: distance = me.minX - r.maxX; overlap = min(me.maxY, r.maxY) - max(me.minY, r.minY)
            case .down: distance = r.minY - me.maxY; overlap = min(me.maxX, r.maxX) - max(me.minX, r.minX)
            case .up: distance = me.minY - r.maxY; overlap = min(me.maxX, r.maxX) - max(me.minX, r.minX)
            }
            guard distance >= -eps, overlap > eps else { continue }
            let along = direction.axis == .h ? r.minY : r.minX
            if let b = best {
                let nearer = distance < b.distance - eps
                let same = abs(distance - b.distance) <= eps
                let more = overlap > b.overlap + eps
                let tie = abs(overlap - b.overlap) <= eps
                guard nearer || (same && (more || (tie && along < b.along))) else { continue }
            }
            best = (other, distance, overlap, along)
        }
        return best?.id
    }
}

/// A closed panel and where it was, for ⇧⌘T.
struct ClosedPanel: Codable, Hashable {
    let panel: Panel
    /// the panel it was beside (the first or last of the other side of its split)
    let beside: UUID?
    let axis: PanelAxis
    /// it was before (left of or above) that side
    let before: Bool
    let ratio: Double
}

/// Where a drag lands on a panel: an edge splits that way, the middle opens it in place.
enum PanelDropZone: Equatable {
    case edge(PanelDirection)
    case middle

    /// The zone at `point` in a panel of `size`: within a quarter of an edge (at most 160 pt) that
    /// edge, the nearest if two; else the middle.
    static func at(_ point: CGPoint, in size: CGSize) -> PanelDropZone {
        let bx = min(160, size.width / 4), by = min(160, size.height / 4)
        let d: [(PanelDirection, CGFloat, CGFloat)] = [
            (.left, point.x, bx), (.right, size.width - point.x, bx),
            (.up, point.y, by), (.down, size.height - point.y, by),
        ]
        let near = d.filter { $0.1 < $0.2 }.min { $0.1 / $0.2 < $1.1 / $1.2 }
        return near.map { .edge($0.0) } ?? .middle
    }

    /// The half a moved panel would take at `point` in a panel of `size`: the side it's nearest, as a
    /// share of the panel's width or height, so the panel's diagonals part the four.
    static func half(at point: CGPoint, in size: CGSize) -> PanelDirection {
        let w = max(1, size.width), h = max(1, size.height)
        let d: [(PanelDirection, CGFloat)] = [
            (.left, point.x / w), (.right, 1 - point.x / w), (.up, point.y / h), (.down, 1 - point.y / h),
        ]
        return d.min { $0.1 < $1.1 }!.0
    }
}

/// Where a panel opened with no side named goes (James, channel 5179 [10027], [10042]), as tiling window managers
/// place a new window by default (bspwm's longest_side, Hyprland's dwindle, Pop Shell): the panel it's opened from
/// splits along its longer side, so a wide one takes it on its right and a tall one below, and each half comes
/// out as near square as that panel allows. Each kind has a least room it works in: a line of text of about 45
/// characters (50–75 read best), a terminal's 80 columns. Where a half would come out smaller, the other panels'
/// longer sides are tried, the roomiest first, then every panel's shorter side; with no room anywhere, the
/// roomiest panel's longer side takes it. ⌘D and ⇧⌘D still split right and down.
enum PanelPlacement {
    /// The least room, in points, a panel of this kind works in (nil: one asking what goes in it).
    static func least(_ kind: PanelKind?) -> CGSize {
        switch kind {
        case .channel?, .file?, .artifact?, .profile?, .item?, .attachments?: CGSize(width: 360, height: 280)
        case .inbox?: CGSize(width: 320, height: 280)
        case .terminal?: CGSize(width: 580, height: 280)
        case .page?: CGSize(width: 420, height: 320)
        case .extensions?: CGSize(width: 340, height: 320)
        case .project?: CGSize(width: 560, height: 320)
        case .accounts?, .pane?: CGSize(width: 320, height: 240)
        case nil: CGSize(width: 300, height: 200)
        }
    }

    /// The panel to split for a new `kind`, opened from `from`, and which way: the new one goes after it.
    /// With no room known yet (nothing drawn), beside `from`, on its right.
    static func place(_ kind: PanelKind?, from: UUID, in tree: PanelNode, room: CGSize, gap: CGFloat) -> (panel: UUID, axis: PanelAxis) {
        guard room.width > 0, room.height > 0 else { return (from, .h) }
        let frames = tree.frames(in: CGRect(origin: .zero, size: room), gap: gap)
        guard frames[from] != nil else { return (from, .h) }
        let order = tree.leaves.map(\.id)
        func area(_ id: UUID) -> CGFloat { frames[id].map { $0.width * $0.height } ?? 0 }
        let others = order.filter { $0 != from }.sorted { area($0) > area($1) }     // stable: left to right among equals
        let panels = [from] + others
        func longer(_ id: UUID) -> PanelAxis { (frames[id]?.width ?? 0) >= (frames[id]?.height ?? 0) ? .h : .v }
        func fits(_ id: UUID, _ axis: PanelAxis) -> Bool {
            guard let r = frames[id] else { return false }
            let (kept, new, _) = PanelNode.cut(r, axis, 0.5, gap)
            let a = least(tree.panel(id)?.content?.kind), b = least(kind)
            return kept.width >= a.width && kept.height >= a.height && new.width >= b.width && new.height >= b.height
        }
        if let id = panels.first(where: { fits($0, longer($0)) }) { return (id, longer(id)) }
        if let id = panels.first(where: { fits($0, longer($0) == .h ? .v : .h) }) { return (id, longer(id) == .h ? .v : .h) }
        let roomiest = panels.max { area($0) < area($1) } ?? from
        return (roomiest, longer(roomiest))
    }
}
