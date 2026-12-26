import Foundation

// One Rail (MB-1150): how a phone with columns (iPhone Duo's open screen) shows your panes. The panes are the
// tiles' (TouchTiles.tree.leaves, your layout in core through LayoutSync); this is only which of them sit in the Top
// group and which in the Bottom, which one each group shows, and whether one pane shows or two. It's this device's
// own, kept in UserDefaults, and never written to core: opening or closing a pane changes the tree as it always
// has, and `reconcile` follows it. Plain values, so RailStateTests run it on its own.

struct RailState: Codable, Equatable {
    /// the Top group's panes and the Bottom group's, in the rail's order
    var top: [UUID] = []
    var bottom: [UUID] = []
    /// the pane each group shows in its slot
    var shownTop: UUID?
    var shownBottom: UUID?
    /// two panes, stacked half and half; false: one, with the rail one list
    var two = true
    /// the pane one pane shows (nil: its Top's, else its Bottom's)
    var one: UUID?

    enum Group: String, Codable { case top, bottom }

    /// Brings the groups in line with the panes open now (`leaves`, in reading order): a closed pane drops out of its
    /// group, and a new one joins whichever group has fewer (the Top on a tie). With none kept (a first look, or core
    /// replacing every pane), the first half goes in the Top and the rest in the Bottom. Each group then shows a pane it has,
    /// but never one that comes up only when asked (`quiet`, the call's action view; VOICE-62).
    mutating func reconcile(_ leaves: [UUID], quiet: Set<UUID> = []) {
        let open = Set(leaves)
        top.removeAll { !open.contains($0) }
        bottom.removeAll { !open.contains($0) }
        let fresh = top.isEmpty && bottom.isEmpty           // nothing kept, or every pane replaced (core's layout)
        if fresh {
            let half = (leaves.count + 1) / 2
            top = Array(leaves.prefix(half))
            bottom = Array(leaves.dropFirst(half))
        } else {
            let known = Set(top + bottom)
            for id in leaves where !known.contains(id) {
                if bottom.count < top.count { bottom.append(id) } else { top.append(id) }
            }
        }
        if let s = shownTop, !top.contains(s) { shownTop = nil }
        if let s = shownBottom, !bottom.contains(s) { shownBottom = nil }
        if shownTop == nil { shownTop = top.first { !quiet.contains($0) } }
        if shownBottom == nil { shownBottom = bottom.first { !quiet.contains($0) } }
        if let o = one, !open.contains(o) { one = nil }
    }

    func group(of id: UUID) -> Group? {
        top.contains(id) ? .top : bottom.contains(id) ? .bottom : nil
    }

    /// The pane next to this one in its list: the group's with two panes, else the whole rail's.
    func beside(_ id: UUID) -> UUID? {
        let ids = two ? (bottom.contains(id) ? bottom : top) : top + bottom
        guard let i = ids.firstIndex(of: id) else { return nil }
        return i > 0 ? ids[i - 1] : ids.dropFirst().first
    }

    /// This pane goes from sight, still open: the one beside it shows, else its group shows none and the other has the
    /// room. The pane to focus, nil when none is left on screen.
    mutating func putAway(_ id: UUID) -> UUID? {
        if let to = beside(id) {
            show(to)
            return to
        }
        if shownTop == id { shownTop = nil }
        if shownBottom == id { shownBottom = nil }
        if one == id { one = nil }
        return visible.first
    }

    /// The panes on screen now, top first: one, or each group's (a group with none leaves the other the room).
    var visible: [UUID] {
        if !two { return [single].compactMap { $0 } }
        return [shownTop, shownBottom].compactMap { $0 }
    }

    /// The pane one pane shows.
    var single: UUID? { one ?? shownTop ?? shownBottom }

    /// A pane taking the focus elsewhere (a channel picked in the list, a terminal placed): that pane
    /// shows in its group's slot, and in the one pane.
    mutating func show(_ id: UUID) {
        switch group(of: id) {
        case .top?: shownTop = id
        case .bottom?: shownBottom = id
        case nil: return
        }
        one = id
    }

    /// A name picked in the pane list: it shows where you are, in the focused pane's slot. One on screen stays where it is.
    mutating func pick(_ id: UUID, focused: UUID?) {
        if two, !visible.contains(id), let f = focused, let g = group(of: f) { move(id, to: g) }
        show(id)
    }

    /// The button beside a name: that pane below, over it what's on screen (else the one beside it in its list).
    mutating func below(_ id: UUID) {
        guard let over = visible.first(where: { $0 != id }) ?? beside(id) else { return }
        two = true
        move(over, to: .top)
        move(id, to: .bottom)
        (shownTop, shownBottom, one) = (over, id, id)
    }

    /// ⌘\, or the list's Show one pane: one pane or two. Going to one keeps the pane you were in (`focused`); going back to two
    /// brings both groups back as they were, the one pane's in its own group's slot.
    mutating func toggle(focused: UUID?) {
        if two {
            if let f = focused, group(of: f) != nil { one = f }
            two = false
        } else {
            two = true
        }
    }

    /// ⌥⌘↑ or ↓ with two panes: the other pane on screen, the top one's below it and the bottom one's above. nil any
    /// other way: the panes stand one over the other, and the rest of the groups aren't on screen.
    func neighbour(of id: UUID, _ d: PanelDirection) -> UUID? {
        let on = visible
        guard two, on.count == 2, let i = on.firstIndex(of: id) else { return nil }
        switch d {
        case .down: return i == 0 ? on[1] : nil
        case .up: return i == 1 ? on[0] : nil
        case .left, .right: return nil
        }
    }

    /// ⌥⌘→ or ←: the next or previous pane in `id`'s group, in the rail's order (with one pane, the one list), as a tab
    /// strip's ⌃Tab steps; nil at an end, and up or down.
    func stepInGroup(_ id: UUID, _ d: PanelDirection) -> UUID? {
        guard d == .left || d == .right else { return nil }
        let list = !two ? top + bottom : group(of: id) == .bottom ? bottom : top
        guard let i = list.firstIndex(of: id) else { return nil }
        let j = d == .right ? i + 1 : i - 1
        return list.indices.contains(j) ? list[j] : nil
    }

    /// ⌃⇧⌘↑ or ↓ with two panes: the two on screen change places, each taking the other's spot in its group. False
    /// when there's no pane that way.
    @discardableResult
    mutating func swapShown(_ id: UUID, _ d: PanelDirection) -> Bool {
        guard neighbour(of: id, d) != nil, let t = shownTop, let b = shownBottom,
              let i = top.firstIndex(of: t), let j = bottom.firstIndex(of: b) else { return false }
        top[i] = b
        bottom[j] = t
        shownTop = b
        shownBottom = t
        return true
    }

    /// A pane goes to the other group: it joins that group at
    /// `index` (its start when none) and shows there. The group it left shows its next pane, or the one before.
    mutating func move(_ id: UUID, to g: Group, at index: Int? = nil) {
        guard let from = group(of: id) else { return }
        if from == g {
            var list = g == .top ? top : bottom
            guard let i = list.firstIndex(of: id) else { return }
            list.remove(at: i)
            list.insert(id, at: min(max(0, index ?? i), list.count))
            if g == .top { top = list } else { bottom = list }
            return
        }
        var left = from == .top ? top : bottom
        let i = left.firstIndex(of: id) ?? 0
        left.remove(at: i)
        var joined = g == .top ? top : bottom
        joined.insert(id, at: min(max(0, index ?? 0), joined.count))
        let next = left.isEmpty ? nil : left[min(i, left.count - 1)]
        if from == .top {
            top = left; bottom = joined
            if shownTop == id { shownTop = next }
            shownBottom = id
        } else {
            bottom = left; top = joined
            if shownBottom == id { shownBottom = next }
            shownTop = id
        }
        one = id
    }

    // MARK: kept on this device

    static let key = NSClassFromString("XCTestCase") == nil ? "panes.rail.v1" : "panes.rail.tests"

    static func load(_ defaults: UserDefaults, key: String = RailState.key) -> RailState {
        defaults.data(forKey: key).flatMap { try? JSONDecoder().decode(RailState.self, from: $0) } ?? RailState()
    }

    func save(_ defaults: UserDefaults, key: String = RailState.key) {
        if let data = try? JSONEncoder().encode(self) { defaults.set(data, forKey: key) }
    }
}
