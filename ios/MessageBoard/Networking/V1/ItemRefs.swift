import Foundation

// A task's fields that name something (MB-611, docs/dev/references.md): a person, another item, its project, its
// sprint, a label, a link. Each is kept as an ItemRef: from the typed API's ids, with what to show, where it opens and
// where it stands from the summaries its answer linked (Linked); or as a plain string (a key, a name, an address) where
// that's all there is. The views read every field through one accessor here, so they draw the same whichever it is.

/// One field's reference.
struct ItemRef: Hashable, Codable {
    enum State: String, Hashable, Codable { case open, done, missing, noAccess = "no_access" }

    /// a plain name: a project's key, a sprint's name, a label, an address, an item's key with nothing linked about it.
    /// Nil for one with core's words.
    var string: String? = nil
    /// its id (`item_412`, `mem_7`: stable, while refs, handles and titles change); for a string, the string
    let id: String
    /// core's words for it ("@loupe", "VOICE-1 · its title"). Nil for a string, and one not linked.
    var label: String? = nil
    /// where it opens. Nil for a string, and one not linked.
    var url: URL? = nil
    /// where it stands; nil for a string (the views look it up)
    var state: State? = nil
    /// person, agent or item
    var kind: String? = nil
    /// a person's or an agent's picture (signed)
    var image: URL? = nil

    init(_ string: String) {
        self.string = string
        id = string
    }

    /// Someone a typed answer names, by their summary in its Linked: their handle, their profile, their picture. One it
    /// has no summary for has left the workspace.
    init(member: Components.Schemas.MemberRef, _ linked: Linked) {
        id = member.id ?? ""
        guard let s = linked.member(member), let handle = s.handle else {
            state = .missing
            return
        }
        label = "@\(handle)"
        url = Ref.member(handle)
        state = .open
        kind = BoardV1.word(s.kind, "KIND_") ?? "person"
        image = s.avatarUrl.flatMap(URL.init(string:))
    }

    /// An item a typed answer names (a need, what it's under, its original), by its summary in its Linked: its ref and
    /// title, where it opens, and done once closed. One it has no summary for is another workspace's, not yours to see
    /// (a deleted item's links go with it): only its id. TYPES-11: /v1's Ref said what was written (SEC-4) as well.
    init(item n: Int, ref: String?, title: String?, category: String?, linked: Bool) {
        id = "item_\(n)"
        kind = "item"
        guard linked else {
            state = .noAccess
            return
        }
        let name = ref.flatMap { $0.isEmpty ? nil : $0 }
        label = [name, title].compactMap { $0 }.joined(separator: " · ")
        url = name.map(Ref.item)
        state = ProjectsModel.closed(BoardV1.word(category, "CATEGORY_") ?? "") ? .done : .open
    }

    init(task: Components.Schemas.TaskRef, _ linked: Linked) {
        let s = linked.task(task)
        self.init(item: task.number ?? 0, ref: s?.ref, title: s?.title, category: s?.state?.category, linked: s != nil)
    }

    init(epic: Components.Schemas.EpicRef, _ linked: Linked) {
        let s = linked.epic(epic)
        self.init(item: epic.number ?? 0, ref: s?.ref, title: s?.title, category: s?.state?.category, linked: s != nil)
    }

    /// Any level's item (core's ItemRef): a project by its key and title (it opens as its board does, not as a card);
    /// an initiative, which no answer summarizes, by its key alone.
    init?(item r: Components.Schemas.ItemRef, _ linked: Linked) {
        // its id says its level (TYPES-20: task_12, epic_3, project_2, init_1); its name is its ref, key or slug
        guard let id = r.id, let cut = id.firstIndex(of: "_"), let n = Int(id[id.index(after: cut)...]) else { return nil }
        switch id[..<cut] {
        case "task": self.init(task: .init(id: id, name: r.name), linked)
        case "epic": self.init(epic: .init(id: id, name: r.name), linked)
        case "project":
            let s = linked.project(.init(id: id, name: r.name))
            self.init(item: n, ref: nil, title: s.map { [$0.key, $0.title].compactMap { $0 }.joined(separator: " · ") },
                      category: nil, linked: s != nil)
            if let key = s?.key ?? r.name { url = Ref.project(key) }    // a project it needs opens its board (MB-660)
        case "init": self.init("item_\(n)")
        default: return nil
        }
    }

    /// the last part of its pointman:// address: a handle (member/loupe), a task's ref (item/MB-12), a project's key
    var name: String? {
        guard let url, AppModel.schemes.contains(url.scheme ?? ""), !url.lastPathComponent.isEmpty,
              url.lastPathComponent != "/" else { return nil }
        return url.lastPathComponent
    }

    /// what names it as the old string did, for a handle, a task's ref or a project's key: the string, else its
    /// address's name, else (not yours to see, with no address) what was written, else its id
    var key: String { string ?? name ?? (state == .noAccess ? label : nil) ?? id }
    /// came with core's words: its label, state and address are core's
    var resolved: Bool { state != nil }
    /// what to show: core's label, else the string
    var shown: String { label ?? key }
    /// closed or gone: done and missing look closed
    var closed: Bool { state == .done || state == .missing }
}

/// Each field, read the same whichever way it came: the string the views key on (a handle, a ref or an id, a key, a
/// name) beside its references.
extension BoardV1.Item {
    /// the owner's handle
    var ownerHandle: String? { ownerRef?.key }
    /// a project's lead's handle
    var leadHandle: String? { leadRef?.key }
    /// who's doing it, reviewing it, and at work on it now (handles)
    var doerHandles: [String] { doerRefs.map(\.key) }
    var reviewerHandles: [String] { reviewerRefs.map(\.key) }
    var workingHandles: [String] { workingRefs.map(\.key) }
    /// the item it's under, by its key (`item_40`), as the board keys its items
    var parentKey: String? { parentRef.map { $0.string ?? $0.id } }
    /// the project it's in (its key, `MB`)
    var projectKey: String? { projectRef?.key }
    /// its sprint's and milestone's names
    var sprintName: String? { sprintRef.map { $0.string ?? $0.shown } }
    var milestoneName: String? { milestoneRef.map { $0.string ?? $0.shown } }
    /// what must finish first, and the originals it duplicates (refs, else keys)
    var needKeys: [String] { needRefs.map(\.key) }
    var duplicateKeys: [String] { duplicateRefs.map(\.key) }
    /// its links, as addresses
    var linkStrings: [String] { linkRefs.map { $0.string ?? $0.url?.absoluteString ?? $0.id } }
    /// its labels' names
    var labelNames: [String] { labelRefs.map { $0.string ?? $0.shown } }
    /// its own thread (`thr_868`) and a project's channel, by id
    var threadKey: String? { threadRef.map { $0.string ?? $0.id } }
    var channelKey: String? { channelRef.map { $0.string ?? $0.id } }
}
