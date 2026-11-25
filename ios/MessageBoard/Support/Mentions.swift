import SwiftUI

// MARK: - a channel's @N opens its mentions

// A channel's @N opens the posts it counts (MB-610; James, thread 2141 [18716]: "we have notification alerts, these
// refer to a specific message but I can't click to go straight to the notified messages"). A click opens the first
// mention of you there you haven't seen, at the post; each click after opens the next. Core counts a channel's
// mentions as its posts that @mention you past where you've read their channel to, and lists those posts (GET
// …/channels/{ch}/mentions, MB-611). A core from before that works them out from what it does give: the channel's
// channels, each with where you've read it to (`read_through`) and how many mention you past that, and your inbox's
// posts that mention you. Shared with the Mac.

/// A mention of you that you haven't seen: its post, in its channel. Where the inbox hasn't the post (an old one, past
/// its page), its channel, which opens at the first post you haven't read.
struct MentionStop: Hashable {
    let channel: Int
    var post: Int? = nil
    /// where it falls among the channel's, oldest first: its post, or for a thread alone, the post after where you've
    /// read it to
    let order: Int

    /// what it opens, as every link to a post or a channel opens (a thread's post beside its channel)
    var url: URL { post.map { Ref.post($0, channel: channel) } ?? Ref.channel(channel) }
}

/// The mentions a channel's badge steps through: those you hadn't seen when the walk began, oldest first, and the ones
/// opened since. Opening one marks its channel read, so core's count drops and they'd go from the list; the walk keeps
/// them, so the next click opens the next even in the same channel. A walk left for `lasts` starts over.
struct MentionWalk: Equatable {
    var stops: [MentionStop] = []
    var opened: Set<MentionStop> = []
    var at = Date.distantPast

    static let lasts: TimeInterval = 15 * 60

    /// A channel's mentions of you that you haven't seen, oldest first: for each thread core says has some past where
    /// you've read it to, its posts in your inbox that mention you past that, the newest as many as core counts; for one
    /// with none there, the channel itself.
    static func unseen(in oldChannel: Int, channels: [Channel], inbox: [InboxItem], me: String) -> [MentionStop] {
        let me = me.lowercased()
        let mine = inbox.map(\.message).filter { m in
            m.oldChannelId == oldChannel && !m.deleted && m.mentions.contains { $0.lowercased() == me }
        }
        var stops: [MentionStop] = []
        for t in channels where t.oldChannelId == oldChannel && t.mentions > 0 {
            let read = t.readThrough ?? 0
            let posts = Set(mine.filter { ($0.channelId ?? $0.id) == t.id && $0.id > read }.map(\.id)).sorted().suffix(t.mentions)
            if posts.isEmpty {
                stops.append(MentionStop(channel: t.id, order: read + 1))
            } else {
                stops += posts.map { MentionStop(channel: t.id, post: $0, order: $0) }
            }
        }
        return stops.sorted { $0.order < $1.order }
    }

    /// The next to open, given the mentions unseen now, and that one marked opened. The walk's own come first while it
    /// lasts, with any new ones in their place; once they're all opened, or it's been left too long, it starts over
    /// from what's unseen now. Nil when there's none.
    mutating func next(fresh: [MentionStop], now: Date = Date()) -> MentionStop? {
        if now.timeIntervalSince(at) > Self.lasts { self = MentionWalk() }
        var all = stops
        for s in fresh where !all.contains(where: { $0.channel == s.channel && $0.post == s.post }) { all.append(s) }
        all.sort { $0.order < $1.order }
        var pick = all.first { !opened.contains($0) }
        if pick == nil {                            // all opened: from the start, with what's unseen now
            all = fresh
            opened = []
            pick = fresh.first
        }
        guard let pick else {
            self = MentionWalk()
            return nil
        }
        stops = all
        opened.insert(pick)
        at = now
        return pick
    }
}

/// Each channel's walk and each thread's, kept while the app runs.
@MainActor final class MentionWalks {
    static let shared = MentionWalks()
    /// by "c<channel>", or "t<thread>" for a thread's own @N
    private(set) var walks: [String: MentionWalk] = [:]

    func next(in key: String, fresh: [MentionStop], now: Date = Date()) -> MentionStop? {
        var walk = walks[key] ?? MentionWalk()
        let pick = walk.next(fresh: fresh, now: now)
        walks[key] = pick == nil ? nil : walk
        return pick
    }
}

extension AppModel {
    /// The link to the next mention of you in a channel, for its @N and the Mac's key on its row (or in one of its threads,
    /// for the thread's @N): core's list of them now (or, from a core without it, the channel's threads and your inbox),
    /// with the walk so far. Nil, saying so, when there's none.
    func nextMention(in oldChannel: Int, channel: Int? = nil) async -> URL? {
        guard let api, let me = me?.handle else { return nil }
        do {
            let fresh: [MentionStop]
            if let listed = try await api.mentions(in: oldChannel, channel: channel) {
                fresh = listed
            } else {
                async let channels = api.channels(in: oldChannel, limit: 100)
                async let inbox = api.inbox(limit: 200)
                fresh = MentionWalk.unseen(in: oldChannel, channels: try await channels.channels, inbox: try await inbox.items, me: me)
                    .filter { channel == nil || $0.channel == channel }
            }
            if let stop = MentionWalks.shared.next(in: channel.map { "t\($0)" } ?? "c\(oldChannel)", fresh: fresh) { return stop.url }
            notice = "No mentions of you left in \(channel == nil ? oldChannelName(oldChannel) : "this thread")"
        } catch {
            notice = LoadFailure.line("Couldn't find your mentions", error)
        }
        return nil
    }

    private func oldChannelName(_ id: Int) -> String {
        guard let c = oldChannels.first(where: { $0.id == id }) else { return "this channel" }
        return c.isDM ? c.title : "#" + (c.name ?? c.title)
    }
}

/// A channel's badge: its @N opens the next mention of you there you haven't seen (MentionWalk); a count of what's new
/// is only a count.
struct oldChannelBadge: View {
    let oldChannel: oldChannel

    var body: some View {
        MentionBadge(unread: oldChannel.unread, mentions: oldChannel.mentions, oldChannel: oldChannel.id)
    }
}

/// A thread row's badge, as a channel's: its @N opens the next mention of you in the thread.
struct ChannelBadge: View {
    let channel: Channel

    var body: some View {
        MentionBadge(unread: channel.unread, mentions: channel.mentions, suffix: " new", oldChannel: channel.oldChannelId, channel: channel.id)
    }
}

/// CountBadge, its @N a link to the next mention of you (in the channel, or in one of its threads).
struct MentionBadge: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let unread: Int
    let mentions: Int
    var suffix = ""
    let oldChannel: Int
    var channel: Int? = nil

    var body: some View {
        if let badge = CountBadge(unread: unread, mentions: mentions, suffix: suffix) {
            if mentions > 0 {
                Button {
                    Task { if let url = await model.nextMention(in: oldChannel, channel: channel) { openURL(url) } }
                } label: { badge }
                    .buttonStyle(.borderless)
                    .accessibilityAddTraits(.isLink)
                    .accessibilityHint("Opens the first mention of you you haven't seen")
                    .help("Open the next mention of you you haven't seen")
                    .clickable()
            } else {
                badge
            }
        }
    }
}

// MARK: - an @name in a post opens their profile

/// "@shipwright" in a post's text: bold, and a link to their profile (MB-610), as their name over the post is, when
/// they're someone the app knows (`known`: "@N" or "@here" stays bold words). Not an email's "@", a link's or a name
/// already bold. Inside another link's words only bold (a link can't hold a link), and in `code` left as typed. Before
/// the Markdown is read, on its source.
enum MentionLinks {
    /// someone on the board, as the app has them
    static func known(_ handle: String) -> Bool { Directory.shared.member(handle.lowercased()) != nil }

    private static let mention = try! NSRegularExpression(pattern: #"(?<![\w@/.`*\[])@([A-Za-z0-9][A-Za-z0-9_-]*)"#)
    private static let link = try! NSRegularExpression(pattern: #"\[(?:[^\[\]]|\[[^\[\]]*\])*\]\([^)]*\)"#)   // [a [b] c](…) too
    private static let code = try! NSRegularExpression(pattern: #"`[^`]*`"#)

    static func linkify(_ text: String, known: (String) -> Bool = known,
                        shown: [(name: String, handle: String)] = Directory.shared.shown) -> String {
        let text = asShown(text, shown)
        let ns = text as NSString
        let all = NSRange(location: 0, length: ns.length)
        let links = link.matches(in: text, range: all).map(\.range), codes = code.matches(in: text, range: all).map(\.range)
        var out = text
        for m in mention.matches(in: text, range: all).reversed() where !within(m.range, codes) {
            let handle = ns.substring(with: m.range(at: 1))
            guard let range = Range(m.range, in: out) else { continue }
            out.replaceSubrange(range, with: within(m.range, links) || !known(handle) ? "**@\(handle)**"
                                : "[**@\(handle)**](\(Ref.member(handle).absoluteString))")
        }
        return out
    }

    private static func within(_ r: NSRange, _ spans: [NSRange]) -> Bool {
        spans.contains { NSIntersectionRange($0, r).length == r.length }
    }

    /// "@Atlas [Grokbot]", a handle as shown its member chose (MB-948), linked first, longest first and in any case, as
    /// core reads it (board.shown_mentions). A display name that wasn't chosen ("@James Briggs") isn't one.
    private static func asShown(_ text: String, _ shown: [(name: String, handle: String)]) -> String {
        let names = shown.sorted { $0.name.count > $1.name.count }
        guard !names.isEmpty, text.contains("@"), let re = try? NSRegularExpression(
            pattern: #"(?<![\w@/.`*\[])@("# + names.map { NSRegularExpression.escapedPattern(for: $0.name) }.joined(separator: "|")
                + #")(?![\w-])"#, options: .caseInsensitive) else { return text }
        let ns = text as NSString, all = NSRange(location: 0, length: ns.length)
        let links = link.matches(in: text, range: all).map(\.range), codes = code.matches(in: text, range: all).map(\.range)
        var out = text
        for m in re.matches(in: text, range: all).reversed() where !within(m.range, codes) {
            let typed = ns.substring(with: m.range(at: 1))
            guard let range = Range(m.range, in: out),
                  let handle = names.first(where: { $0.name.caseInsensitiveCompare(typed) == .orderedSame })?.handle else { continue }
            let words = "**@" + typed.replacingOccurrences(of: "[", with: "\\[").replacingOccurrences(of: "]", with: "\\]") + "**"
            out.replaceSubrange(range, with: within(m.range, links) ? words : "[\(words)](\(Ref.member(handle).absoluteString))")
        }
        return out
    }
}

// MARK: - a person named in a card's line opens their profile

enum PeopleLinks {
    /// A card's line ("Ruby chose 2", "Waiting on Ruby, Ink") with each person named in it a link to their profile
    /// (MB-610), the first time their name's there; you and names without a handle stay words.
    static func linked(_ text: String, _ people: [(name: String, handle: String?)]) -> AttributedString {
        var out = AttributedString(text)
        var from = out.startIndex
        for (name, handle) in people {
            guard let r = out[from...].range(of: name) else { continue }
            if let handle { out[r].link = Ref.member(handle) }
            from = r.upperBound
        }
        return out
    }
}
