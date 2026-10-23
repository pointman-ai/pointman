import Foundation

// A task's fields that name something (MB-611, docs/dev/references.md): each comes from core as the old string (a
// handle, a ref or an id, a project's key, a name) or as a Ref, which also says what to show, where it opens and where
// it stands. Core switches in three moves: the apps read both first (this), then core sends Refs, then a later build
// drops the strings. The views read every field through one accessor here, so they draw the same whichever came.

/// One field's reference, as either shape gave it.
struct ItemRef: Hashable {
    enum State: String, Hashable { case open, done, missing, noAccess = "no_access" }

    /// the old shape's string, as core sent it: a handle, a ref or an id, a key, a name, an address. Nil from a Ref.
    var string: String? = nil
    /// a Ref's id (stable, while refs, handles and titles change); from a string, the string
    let id: String
    /// core's words for it ("@loupe", "VOICE-1 · its title"); for no_access only what was written, never a title. Nil
    /// from a string.
    var label: String? = nil
    /// where it opens: a Ref's url. Nil from a string, and from a Ref with no address (no_access in another workspace).
    var url: URL? = nil
    /// a Ref's state; nil from a string (the views look it up, as before)
    var state: State? = nil
    /// a Ref's kind: person, agent, item, project, thread, link, label…
    var kind: String? = nil
    /// a person's or agent's picture (signed)
    var image: URL? = nil

    init(_ string: String) {
        self.string = string
        id = string
    }

    init(_ ref: OldComponents.Schemas.Ref) {
        id = ref.id
        label = ref.label
        url = URL(string: ref.url).flatMap { $0.scheme == nil ? nil : $0 }
        state = State(rawValue: ref.state ?? "open") ?? .open
        kind = ref.kind
        image = ref.image.flatMap(URL.init(string:))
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
    /// came from core as a Ref: its label, state and address are core's
    var resolved: Bool { state != nil }
    /// what to show: core's label, else the string
    var shown: String { label ?? key }
    /// closed or gone: done and missing look closed
    var closed: Bool { state == .done || state == .missing }

    static func one<P: NamedOne>(_ p: P?) -> ItemRef? {
        guard let p else { return nil }
        if let ref = p.value2 { return ItemRef(ref) }
        return p.value1.map(ItemRef.init)
    }

    static func many<P: NamedMany>(_ p: P?) -> [ItemRef] {
        guard let p else { return [] }
        if let refs = p.value2, p.value1?.isEmpty != false { return refs.map(ItemRef.init) }
        return (p.value1 ?? []).map(ItemRef.init)
    }
}

/// A field that's a string or a Ref (core's `str | Ref`)
protocol NamedOne {
    var value1: String? { get }
    var value2: OldComponents.Schemas.Ref? { get }
    init(value1: String?, value2: OldComponents.Schemas.Ref?)
}

/// A field that's a list of strings or of Refs (core's `list[str] | list[Ref]`)
protocol NamedMany {
    var value1: [String]? { get }
    var value2: [OldComponents.Schemas.Ref]? { get }
    init(value1: [String]?, value2: [OldComponents.Schemas.Ref]?)
}

extension OldComponents.Schemas.ItemOut.OwnerPayload: NamedOne {}
extension OldComponents.Schemas.ItemOut.LeadPayload: NamedOne {}
extension OldComponents.Schemas.ItemOut.ParentPayload: NamedOne {}
extension OldComponents.Schemas.ItemOut.ProjectPayload: NamedOne {}
extension OldComponents.Schemas.ItemOut.SprintPayload: NamedOne {}
extension OldComponents.Schemas.ItemOut.MilestonePayload: NamedOne {}
extension OldComponents.Schemas.ItemOut.ThreadPayload: NamedOne {}
extension OldComponents.Schemas.ItemOut.ChannelPayload: NamedOne {}
extension OldComponents.Schemas.ItemOut.DoersPayload: NamedMany {}
extension OldComponents.Schemas.ItemOut.ReviewersPayload: NamedMany {}
extension OldComponents.Schemas.ItemOut.WorkingPayload: NamedMany {}
extension OldComponents.Schemas.ItemOut.NeedsPayload: NamedMany {}
extension OldComponents.Schemas.ItemOut.RelatesPayload: NamedMany {}
extension OldComponents.Schemas.ItemOut.DuplicatesPayload: NamedMany {}
extension OldComponents.Schemas.ItemOut.LinksPayload: NamedMany {}
extension OldComponents.Schemas.ItemOut.LabelsPayload: NamedMany {}

extension NamedOne {
    /// the old shape, a string (what the apps write back, and the fixtures)
    static func string(_ s: String?) -> Self? { s.map { Self(value1: $0, value2: nil) } }
}

extension NamedMany {
    static func strings(_ s: [String]) -> Self { Self(value1: s, value2: nil) }
}

/// Each field, read the same whichever shape came: its references, and for most of them the string the views key on
/// (a handle, a ref or an id, a key, a name) beside it.
extension BoardV1.Item {
    var ownerRef: ItemRef? { ItemRef.one(owner) }
    var leadRef: ItemRef? { ItemRef.one(lead) }
    var parentRef: ItemRef? { ItemRef.one(parent) }
    var projectRef: ItemRef? { ItemRef.one(project) }
    var sprintRef: ItemRef? { ItemRef.one(sprint) }
    var milestoneRef: ItemRef? { ItemRef.one(milestone) }
    var threadRef: ItemRef? { ItemRef.one(thread) }
    var channelRef: ItemRef? { ItemRef.one(channel) }
    var doerRefs: [ItemRef] { ItemRef.many(doers) }
    var reviewerRefs: [ItemRef] { ItemRef.many(reviewers) }
    var workingRefs: [ItemRef] { ItemRef.many(working) }
    var needRefs: [ItemRef] { ItemRef.many(needs) }
    var relateRefs: [ItemRef] { ItemRef.many(relates) }
    var duplicateRefs: [ItemRef] { ItemRef.many(duplicates) }
    var linkRefs: [ItemRef] { ItemRef.many(links) }
    var labelRefs: [ItemRef] { ItemRef.many(labels) }
    /// what blocks it or who it waits on (core's `waiting_on`: Refs only, empty until core sends them)
    var waitingOnRefs: [ItemRef] { (waitingOn ?? []).map(ItemRef.init) }

    /// the owner's handle
    var ownerHandle: String? { ownerRef?.key }
    /// a project's lead's handle
    var leadHandle: String? { leadRef?.key }
    /// who's doing it, reviewing it, and at work on it now (handles)
    var doerHandles: [String] { doerRefs.map(\.key) }
    var reviewerHandles: [String] { reviewerRefs.map(\.key) }
    var workingHandles: [String] { workingRefs.map(\.key) }
    /// the item it's under, by id (`item_40`), as the board keys its items
    var parentKey: String? { parentRef.map { $0.string ?? $0.id } }
    /// the project it's in (its key, `MB`)
    var projectKey: String? { projectRef?.key }
    /// its sprint's and milestone's names
    var sprintName: String? { sprintRef.map { $0.string ?? $0.shown } }
    var milestoneName: String? { milestoneRef.map { $0.string ?? $0.shown } }
    /// what must finish first, and the originals it duplicates (refs, else ids)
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
