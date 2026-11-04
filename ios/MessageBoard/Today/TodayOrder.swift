import Foundation

// Edit Today's list (docs/dev/today.md, "Your order"): the sections Today shows, in your order, and the rest
// you could add. Your order is `app.today.sections`, kept in core and copied to ~/.config/pointman/app.toml by
// your machines' nodes; an edit of that file (or another device's save) while Edit Today is open comes in
// through `follow` (James, 7945 [8039]: Edit Today stays in step with the config files). Pure, so tests can
// check it; EditTodayView draws it, from Settings › General › Today's sections (thread 649 [9176]). Shared
// with the Mac.

struct TodayOrder: Equatable {
    struct Row: Equatable, Identifiable, Hashable {
        let id: String
        var title: String
        /// what it shows (core's) or where it's from (an extension's)
        var detail: String
        var symbol: String
        /// in your order but no longer offered: no machine on the stream runs its extension now
        var gone = false
        /// the extension it's from, which its "From …" opens (MB-660)
        var from: String? = nil
    }

    /// your order as saved (core, app.toml): as Edit Today opened, or as it changed since
    private(set) var saved: [String]
    /// the sections shown, in order: what's saved
    private(set) var ids: [String]
    /// every section known, in the order the hidden ones are listed: core's, then those offered, then any
    /// others in your order
    private(set) var known: [Row]
    /// where each one hidden here was, so showing it again puts it back
    private var places: [String: Int] = [:]
    /// the ids core offers, once it has said
    private var offered: Set<String>?
    /// your order changed elsewhere after you'd changed it here: saving puts this one in its place
    private(set) var overtaken = false

    init(order: [String], sections: [TodaySection] = [], offers: [TodayOffer]? = nil) {
        saved = Self.cleaned(order)
        ids = saved
        known = (TodayPage.defaultOrder + saved).reduce(into: []) { rows, id in
            if !rows.contains(where: { $0.id == id }) { rows.append(Self.row(id)) }
        }
        offer(offers, sections: sections)
    }

    var changed: Bool { ids != saved }
    var shown: [Row] { ids.compactMap { id in known.first { $0.id == id } } }
    var hidden: [Row] { known.filter { !ids.contains($0.id) } }
    /// shown, then hidden: the Mac's ↑/↓ order
    var rows: [Row] { shown + hidden }

    func isShown(_ id: String) -> Bool { ids.contains(id) }

    /// What core offers (`?available=1`) and the titles its sections came with: new ones join the hidden, and
    /// an extension's section that's shown but no longer offered says so. `offers` nil: not known yet.
    mutating func offer(_ offers: [TodayOffer]?, sections: [TodaySection] = []) {
        for s in sections {
            if let title = s.title, !title.isEmpty, let i = known.firstIndex(where: { $0.id == s.id }) { known[i].title = title }
        }
        guard let offers else { return }
        offered = Set(offers.map(\.id))
        var rows = known.filter { TodayPage.coreSections.contains($0.id) }
        for o in offers {
            if let i = rows.firstIndex(where: { $0.id == o.id }) {          // core's own, or offered twice
                if !o.title.isEmpty { rows[i].title = o.title }
                continue
            }
            var row = Self.row(o.id)
            row.title = o.title.isEmpty ? known.first { $0.id == o.id }?.title ?? row.title : o.title
            if let from = o.from, from != "core" { row.detail = "From \(from)"; row.from = from }
            rows.append(row)
        }
        // yours, no longer offered: still there to hide (or keep)
        for var row in known where !rows.contains(where: { $0.id == row.id }) && (saved.contains(row.id) || ids.contains(row.id)) {
            row.gone = true
            row.detail = "No machine runs it now"
            rows.append(row)
        }
        known = rows
    }

    /// Your order as it's saved now, changed elsewhere (app.toml edited, another device): shown as it is when
    /// nothing's been changed here; when something has, what's here stays and `overtaken` says so.
    mutating func follow(_ order: [String]) {
        let now = Self.cleaned(order)
        guard now != saved else { return }
        if now == ids {                   // what's here, saved (this one's own save, or the same change)
            overtaken = false
        } else if !changed {
            ids = now
            places = [:]
        } else {
            overtaken = true
        }
        saved = now
        for id in now where !known.contains(where: { $0.id == id }) {
            var row = Self.row(id)
            if let offered, !offered.contains(id), !TodayPage.coreSections.contains(id) {
                row.gone = true
                row.detail = "No machine runs it now"
            }
            known.append(row)
        }
    }

    /// These ids were saved from here (the iPhone's page saves as you go): your order as saved now, so a
    /// change elsewhere after it is followed as one.
    mutating func took(_ order: [String]) {
        saved = Self.cleaned(order)
        overtaken = false
    }

    /// Back to your order as saved (a save that failed): what's shown is what Today shows.
    mutating func revert() {
        ids = saved
        places = [:]
        overtaken = false
    }

    /// Each once, none empty, in the order given (as the node checks app.toml's).
    static func cleaned(_ order: [String]) -> [String] {
        var seen = Set<String>()
        return order.filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    /// One shown section up (-1) or down (+1); false at either end, or if it isn't shown.
    @discardableResult
    mutating func move(_ id: String, by: Int) -> Bool {
        guard let i = ids.firstIndex(of: id), ids.indices.contains(i + by) else { return false }
        ids.swapAt(i, i + by)
        return true
    }

    /// The shown ones dragged (a List's onMove).
    mutating func move(fromOffsets from: IndexSet, toOffset to: Int) {
        let moving = from.sorted().filter { ids.indices.contains($0) }.map { ids[$0] }
        var rest = ids.enumerated().filter { !from.contains($0.offset) }.map(\.element)
        let at = to - from.filter { $0 < to }.count
        rest.insert(contentsOf: moving, at: min(max(0, at), rest.count))
        ids = rest
    }

    mutating func hide(_ id: String) {
        guard let i = ids.firstIndex(of: id) else { return }
        places[id] = i
        ids.remove(at: i)
    }

    /// Shown again: where it was if it was hidden here, else last.
    mutating func show(_ id: String) {
        guard !ids.contains(id), known.contains(where: { $0.id == id }) else { return }
        ids.insert(id, at: min(places.removeValue(forKey: id) ?? ids.count, ids.count))
    }

    mutating func toggle(_ id: String) {
        if isShown(id) { hide(id) } else { show(id) }
    }

    /// A section's row before core says more: core's own say what they show; an extension's
    /// (`ext:github/reviews`) its name and where it's from.
    static func row(_ id: String) -> Row {
        switch id {
        case "rings": return Row(id: id, title: "Rings", detail: "Needs you, agents at work, nodes", symbol: "circle.circle")
        case "needs_you": return Row(id: id, title: "Waiting on you", detail: "Decisions, and runs that are stuck", symbol: "hand.raised")
        case "todos": return Row(id: id, title: "Todos", detail: "Yours, ticked off through the day", symbol: "checklist")
        case "done": return Row(id: id, title: "Done today", detail: "Results and tasks closed", symbol: "checkmark.circle")
        case "pinned": return Row(id: id, title: "Pinned", detail: "Your pinned posts and side threads", symbol: "pin")
        default:
            let (ext, name) = parts(id)
            let words = name.replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
            return Row(id: id, title: words.prefix(1).uppercased() + words.dropFirst(), detail: ext.map { "From \($0)" } ?? "",
                       symbol: "puzzlepiece.extension", from: ext)
        }
    }

    /// A section's name as Settings' row lists it: core's in a word or two, an extension's by its name.
    static func short(_ id: String) -> String {
        switch id {
        case "needs_you": "Needs you"
        case "done": "Done"
        default: row(id).title
        }
    }

    /// Settings' row: the sections shown, in order ("Rings, Needs you, Todos, Done"); past `most`, how many more.
    static func summary(_ order: [String], most: Int = 4) -> String {
        let ids = cleaned(order)
        guard !ids.isEmpty else { return "None, just the date" }
        let names = ids.prefix(most).map(short).joined(separator: ", ")
        return ids.count > most ? "\(names) +\(ids.count - most)" : names
    }

    /// `ext:github/reviews` → ("github", "reviews"); anything else is its own name.
    static func parts(_ id: String) -> (ext: String?, name: String) {
        guard id.hasPrefix("ext:"), let slash = id.firstIndex(of: "/") else { return (nil, id) }
        return (String(id[id.index(id.startIndex, offsetBy: 4)..<slash]), String(id[id.index(after: slash)...]))
    }
}
