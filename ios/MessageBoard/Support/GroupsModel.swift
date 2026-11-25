import Foundation
import SwiftUI

// The home list's shape and what you do to it (MB-827, docs/dev/flatter-board.md): your groups in your order, each with
// its channels; Channels, those in none; Direct messages, those in none. Groups are yours alone, kept by core
// (ListGroups, MoveChannel, UpdateGroup…); AppModel has them and your channels, and core's events keep both current.
// A change shows at once, over what AppModel has (`GroupChange`), and goes to core one at a time in the order made: two
// quick drags land as you made them. One core doesn't take goes away again, with its words in the notice.

// MARK: - what the list shows

/// A part of the home list: one of your groups, Channels, or Direct messages.
struct HomePart: Identifiable, Equatable {
    enum ID: Hashable { case group(Int), channels, dms }

    let id: ID
    let title: String
    var folded = false
    /// its channels that show: those with something new, with a post in the last 7 days, or just put there by you; all
    /// of them once you've asked for all
    let shown: [Channel]
    /// how many more it has, behind "Show all"
    let more: Int
    /// all of its channels are showing because you asked: "Show less" puts the quiet ones away again
    let showingAll: Bool
    /// what's new in all of its channels, for a folded group's header
    let unread: Int
    let mentions: Int

    var group: Int? { if case .group(let id) = id { id } else { nil } }
    var isEmpty: Bool { shown.isEmpty && more == 0 }
}

enum HomeList {
    /// a channel with no post for this long, and nothing new, waits behind its part's "Show all" (loupe, [33099])
    static let quietAfter: TimeInterval = 7 * 24 * 3600

    /// The list's parts, top to bottom. `channels` are yours, DMs too; a group's keep its order, the rest have the newest
    /// post first. `all`: the parts asked to show all of theirs. `kept`: channels that show however quiet they are.
    static func parts(_ channels: [Channel], groups: [ChannelGroup], all: Set<HomePart.ID> = [], kept: Set<Int> = [],
                      now: Date = Date()) -> [HomePart] {
        let byID = Dictionary(channels.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var placed = Set<Int>()
        var parts = groups.map { g -> HomePart in
            let mine = g.channels.compactMap { placed.insert($0).inserted ? byID[$0] : nil }
            return part(.group(g.id), g.name, mine, folded: g.folded, all: all, kept: kept, now: now)
        }
        let rest = channels.filter { !placed.contains($0.id) }.sorted { ($0.lastPostAt, $0.id) > ($1.lastPostAt, $1.id) }
        parts.append(part(.channels, "Channels", rest.filter { !$0.isDM }, all: all, kept: kept, now: now))
        parts.append(part(.dms, "Direct messages", rest.filter(\.isDM), all: all, kept: kept, now: now))
        return parts
    }

    private static func part(_ id: HomePart.ID, _ title: String, _ channels: [Channel], folded: Bool = false, all: Set<HomePart.ID>,
                             kept: Set<Int>, now: Date) -> HomePart {
        let since = now.timeIntervalSince1970 - quietAfter
        let loud = channels.filter { $0.unread > 0 || $0.mentions > 0 || $0.lastPostAt >= since || kept.contains($0.id) }
        let showing = all.contains(id) && loud.count < channels.count
        return HomePart(id: id, title: title, folded: folded, shown: showing ? channels : loud,
                        more: showing ? 0 : channels.count - loud.count, showingAll: showing,
                        unread: channels.reduce(0) { $0 + $1.unread }, mentions: channels.reduce(0) { $0 + $1.mentions })
    }
}

extension Channel {
    /// The one line under its name, in every list: what it's for, else its topic, else when its last post was.
    var secondLine: String {
        if let item { return item.title.isEmpty ? item.ref : "\(item.ref) · \(item.title)" }
        if let topic, !topic.isEmpty { return topic }
        return Fmt.ago(lastPostAt)
    }
}

// MARK: - a change of yours

/// A change to your groups, shown at once and on its way to core.
enum GroupChange: Hashable {
    case fold(Int, Bool)
    case rename(Int, String)
    /// a group after another of yours, or first
    case place(Int, after: Int?)
    case delete(Int)
    /// a channel in a group (nil: in none) after another channel there, or first
    case move(Int, to: Int?, after: Int?)

    /// `groups` with it done, as core does it.
    func done(to groups: [ChannelGroup]) -> [ChannelGroup] {
        var out = groups
        func at(_ id: Int) -> Int? { out.firstIndex { $0.id == id } }
        switch self {
        case .fold(let id, let folded):
            if let i = at(id) { out[i].folded = folded }
        case .rename(let id, let name):
            if let i = at(id) { out[i].name = name }
        case .place(let id, let after):
            guard id != after, let i = at(id) else { break }
            let group = out.remove(at: i)
            out.insert(group, at: after.flatMap(at).map { $0 + 1 } ?? 0)
        case .delete(let id):
            out.removeAll { $0.id == id }
        case .move(let channel, let to, let after):
            guard channel != after else { break }
            for i in out.indices { out[i].channels.removeAll { $0 == channel } }
            guard let to, let i = at(to) else { break }
            out[i].channels.insert(channel, at: after.flatMap { out[i].channels.firstIndex(of: $0) }.map { $0 + 1 } ?? 0)
        }
        return out
    }

    /// what the notice says couldn't be done
    var failed: String {
        switch self {
        case .fold: "Couldn't fold it"
        case .rename: "Couldn't rename it"
        case .place, .move: "Couldn't move it"
        case .delete: "Couldn't delete it"
        }
    }

    func send(_ api: API) async throws {
        switch self {
        case .fold(let id, let folded): _ = try await api.foldGroup(id, folded)
        case .rename(let id, let name): _ = try await api.renameGroup(id, to: name)
        case .place(let id, let after): _ = try await api.moveGroup(id, after: after)
        case .delete(let id): try await api.deleteGroup(id)
        case .move(let channel, let to, let after): _ = try await api.moveChannel(channel, to: to, after: after)
        }
    }
}

// MARK: - a drag

/// What a row of the home list drags: a channel (its link, so dropped in a reply box it's one) or one of your groups.
enum HomeDrag: Hashable {
    case channel(Int), group(Int)

    private static let groupPrefix = "pointman-group:"

    var text: String {
        switch self {
        case .channel(let id): "pointman://channel/\(id)"
        case .group(let id): "\(Self.groupPrefix)\(id)"
        }
    }

    /// Nil for any other text dropped here.
    init?(_ text: String) {
        if text.hasPrefix(Self.groupPrefix) {
            guard let id = Int(text.dropFirst(Self.groupPrefix.count)) else { return nil }
            self = .group(id)
        } else {
            guard let url = URL(string: text), url.scheme == "pointman", url.host() == "channel", url.query() == nil,
                  let id = Int(url.lastPathComponent) else { return nil }
            self = .channel(id)
        }
    }

    /// What dropping it among a part's rows does, at `index` of `shown` (0: before the first); nil for nothing.
    /// A channel goes after the row above it; or in none, from Channels and Direct messages, which keep their own order.
    /// A group goes after the one it's dropped in, and last below them all.
    func dropped(on part: HomePart, at index: Int, of shown: [Int], groups: [ChannelGroup]) -> GroupChange? {
        switch self {
        case .channel(let id):
            guard let to = part.group else { return out(id, of: groups) }
            let above = shown.prefix(max(0, index)).last
            return above == id ? nil : .move(id, to: to, after: above)     // dropped where it was
        case .group(let id):
            let after = part.group ?? groups.last?.id
            return after == id ? nil : .place(id, after: after)
        }
    }

    /// What dropping it on a part's header does: a channel goes first in it; a group above it (`above`) or below it.
    func dropped(onHeader part: HomePart, above: Bool, groups: [ChannelGroup]) -> GroupChange? {
        switch self {
        case .channel(let id):
            guard let to = part.group else { return out(id, of: groups) }
            return .move(id, to: to, after: nil)
        case .group(let id):
            guard let at = groups.firstIndex(where: { $0.id == part.group }) else { return dropped(on: part, at: 0, of: [], groups: groups) }
            let after = above ? groups.prefix(at).last?.id : groups[at].id
            return after == id || groups[at].id == id ? nil : .place(id, after: after)
        }
    }

    /// A channel out of its group; nil when it's in none.
    private func out(_ channel: Int, of groups: [ChannelGroup]) -> GroupChange? {
        groups.contains { $0.channels.contains(channel) } ? .move(channel, to: nil, after: nil) : nil
    }
}

// MARK: - the model

/// What the home list keeps while the app runs: what's on its way to core, which parts show all, and what it's asking.
@MainActor @Observable final class GroupsModel {
    /// changes made here that core hasn't answered yet, oldest first
    private(set) var pending: [GroupChange] = []
    /// the parts whose quiet channels show too
    var all: Set<HomePart.ID> = []
    /// channels that show however quiet: those you've just joined, made or moved
    private(set) var kept: Set<Int> = []
    /// your groups have been asked for; until then a channel in one isn't listed under Channels
    private(set) var loaded = false
    /// why your groups couldn't be loaded, until they are
    private(set) var failure: LoadFailure?
    /// the sheet or prompt that's up
    var asking: HomeAsk?
    /// Browse channels, as it showed last
    let browse = BrowseModel()

    /// the last change's call: the next waits for it
    @ObservationIgnored private var last: Task<Void, Never>?

    /// Your groups as they show: core's, with your changes on their way done.
    func groups(_ model: AppModel) -> [ChannelGroup] { pending.reduce(model.groups) { $1.done(to: $0) } }

    func parts(_ model: AppModel) -> [HomePart] {
        HomeList.parts(model.channels.map(model.shown), groups: groups(model), all: all, kept: kept)
    }

    /// Your groups haven't come yet and there's a channel in one: the list waits for them, rather than showing every
    /// channel under Channels for a moment.
    func waits(_ model: AppModel) -> Bool {
        model.groups.isEmpty && !loaded && model.channels.contains { $0.group != nil }
    }

    /// Your groups from core.
    func load(_ model: AppModel) async {
        guard let api = model.api else { return }
        do {
            let groups = try await api.groups()
            if groups != model.groups { model.groups = groups }
            loaded = true
            failure = nil
        } catch {
            if !Task.isCancelled { failure = LoadFailure(error) }
        }
    }

    /// The board and your groups again: a pull, or Retry.
    func refresh(_ model: AppModel) async {
        await model.refreshBoard()
        await load(model)
    }

    /// Does a change: shown now, sent when those before it are answered.
    func change(_ change: GroupChange, _ model: AppModel) {
        guard let api = model.api else { return }
        if case .move(let channel, _, _) = change { kept.insert(channel) }
        pending.append(change)
        let before = last
        last = Task {
            await before?.value
            do {
                try await change.send(api)
                if model.api?.token == api.token { model.groups = change.done(to: model.groups) }
            } catch {
                if model.api?.token == api.token { model.notice = LoadFailure.line(change.failed, error) }
            }
            if let i = pending.firstIndex(of: change) { pending.remove(at: i) }
        }
    }

    /// A new group, last, with `channel` put in it when there's one. Throws core's reason.
    func newGroup(_ name: String, with channel: Int?, _ model: AppModel) async throws {
        guard let api = model.api else { return }
        let made = try await api.createGroup(name)
        if !model.groups.contains(where: { $0.id == made.id }) { model.groups.append(made) }
        if let channel { change(.move(channel, to: made.id, after: nil), model) }
    }

    /// A new channel, in `group` when there's one; you're in it. Throws core's reason.
    func newChannel(_ name: String, topic: String?, group: Int?, _ model: AppModel) async throws -> Channel {
        guard let api = model.api else { throw URLError(.userAuthenticationRequired) }
        let made = try await api.createChannel(name: name, topic: topic)
        listed(made, model)
        if let group { change(.move(made.id, to: group, after: nil), model) }
        return made
    }

    /// Joins a channel: it's in your list, under Channels. Throws core's reason.
    func join(_ channel: Int, _ model: AppModel) async throws {
        guard let api = model.api else { return }
        listed(try await api.joinChannel(channel), model)
    }

    /// Leaves a channel: off your list at once, and back if core doesn't take it.
    func leave(_ channel: Channel, _ model: AppModel) async {
        guard let api = model.api, let at = model.channels.firstIndex(where: { $0.id == channel.id }) else { return }
        let held = model.channels.remove(at: at)
        do {
            try await api.leaveChannel(channel.id)
            guard model.api?.token == api.token else { return }
            model.groups = GroupChange.move(channel.id, to: nil, after: nil).done(to: model.groups)
            kept.remove(channel.id)
            model.notice = "You left \(channel.title). Browse channels has it."
        } catch {
            guard model.api?.token == api.token else { return }
            if !model.channels.contains(where: { $0.id == held.id }) { model.channels.insert(held, at: min(at, model.channels.count)) }
            model.notice = LoadFailure.line("Couldn't leave it", error)
        }
    }

    /// Renames a channel for everyone. Throws core's reason.
    func rename(_ channel: Int, to name: String, _ model: AppModel) async throws {
        guard let api = model.api else { return }
        let now = try await api.renameChannel(channel, to: name)
        if let i = model.channels.firstIndex(where: { $0.id == channel }) { model.channels[i] = now }
    }

    /// A channel you're in now, in your list without waiting for its event.
    private func listed(_ channel: Channel, _ model: AppModel) {
        kept.insert(channel.id)
        if let i = model.channels.firstIndex(where: { $0.id == channel.id }) { model.channels[i] = channel } else { model.channels.append(channel) }
    }

    /// Another board signed in to, or none: nothing of this one's stays.
    func forget() {
        pending = []
        all = []
        kept = []
        loaded = false
        failure = nil
        asking = nil
        browse.forget()
    }
}

/// What the home list asks you: a sheet, or a prompt.
enum HomeAsk: Identifiable, Hashable {
    /// a new channel, in this group
    case newChannel(group: Int?)
    case newMessage
    case browse
    /// a new group, with this channel put in it
    case newGroup(with: Int?)
    case renameGroup(ChannelGroup)
    case renameChannel(Channel)
    case deleteGroup(ChannelGroup)

    var id: Self { self }

    /// a sheet's; the rest are prompts
    var isSheet: Bool {
        switch self {
        case .newChannel, .newMessage, .browse: true
        case .newGroup, .renameGroup, .renameChannel, .deleteGroup: false
        }
    }
}

/// Browse channels: the channels you're not in, a page at a time, as it showed them last.
@MainActor @Observable final class BrowseModel {
    private(set) var channels: [Channel] = []
    private(set) var next: String?
    private(set) var loaded = false
    /// why the first page couldn't be loaded, and why the next couldn't
    private(set) var failure: LoadFailure?
    private(set) var moreFailure: LoadFailure?
    /// why a join here didn't go through, by channel, until it's tried again
    private(set) var refused: [Int: String] = [:]
    /// the channels joined here: they stay in the list, marked, until it loads again
    private(set) var joined: Set<Int> = []
    private(set) var joining: Set<Int> = []
    /// the words the list is for
    private(set) var words = ""
    /// the newest ask: an older one's answer comes to nothing
    @ObservationIgnored private var asked = 0

    /// The first page for `words`; what's here stays until it comes, when it's for the same words.
    func load(_ words: String, _ api: API?) async {
        guard let api else { return }
        let words = words.trimmingCharacters(in: .whitespacesAndNewlines)
        asked += 1
        let ask = asked
        if words != self.words {
            self.words = words
            channels = []
            next = nil
            loaded = false
            failure = nil
            moreFailure = nil
        }
        do {
            let page = try await api.browseChannels(words.isEmpty ? nil : words)
            guard ask == asked else { return }
            channels = page.channels
            next = page.next
            joined = []
            refused = [:]
            loaded = true
            failure = nil
            moreFailure = nil
        } catch {
            if ask == asked, !Task.isCancelled { failure = LoadFailure(error) }
        }
    }

    /// The next page, under those here.
    func loadMore(_ api: API?) async {
        guard let api, let after = next else { return }
        let ask = asked
        do {
            let page = try await api.browseChannels(words.isEmpty ? nil : words, after: after)
            guard ask == asked else { return }
            channels += page.channels.filter { c in !channels.contains { $0.id == c.id } }
            next = page.next
            moreFailure = nil
        } catch {
            if ask == asked, !Task.isCancelled { moreFailure = LoadFailure(error) }
        }
    }

    /// Joins one: marked here, and in your list (GroupsModel.join). Core's reason under its row if it doesn't take it.
    func join(_ channel: Channel, _ home: GroupsModel, _ model: AppModel) async {
        guard joining.insert(channel.id).inserted else { return }
        defer { joining.remove(channel.id) }
        refused[channel.id] = nil
        do {
            try await home.join(channel.id, model)
            joined.insert(channel.id)
        } catch {
            refused[channel.id] = LoadFailure.line("Couldn't join it", error)
        }
    }

    func forget() {
        asked += 1
        channels = []
        next = nil
        loaded = false
        failure = nil
        moreFailure = nil
        refused = [:]
        joined = []
        words = ""
    }
}
