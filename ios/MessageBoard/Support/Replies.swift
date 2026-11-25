import SwiftUI

// Replies and threads (docs/dev/replies.md; James, channel 649 [13026]). A post can answer another
// (`reply_to`, drawn as a one-line quote above it) and live in a thread folded under the post it
// answers (`side_of`), one level deep. Reply on a post answers in its thread, starting one on a
// main-stream post; Quote in channel answers in the main stream with the quote. A root shows its side
// channel's line ("3 replies · 1 new · last 04:38", with who replied), which opens it beside the channel
// (Threads.swift). Shared with the Mac.

/// What a post you're writing answers: the post (drawn as its quote over the reply box) and the side
/// channel it goes in; with `alsoInChannel`, a thread post shown in the main stream too.
struct PostAnswer: Hashable {
    var replyTo: Int?
    var inThread: Int?
    var alsoInChannel = false
    var quote: ReplyQuote?
}

enum Replies {
    /// The thread a post is in, or would start: its own root's, or (in the main stream) itself.
    static func root(of m: Message) -> Int { m.inThread ?? m.id }

    /// Reply on a post: in its thread, answering it.
    static func reply(to m: Message) -> PostAnswer {
        PostAnswer(replyTo: m.id, inThread: root(of: m), quote: quote(of: m))
    }

    /// Quote in channel: in the main stream, with the post's quote above it.
    static func quoteInChannel(_ m: Message) -> PostAnswer {
        PostAnswer(replyTo: m.id, inThread: nil, quote: quote(of: m))
    }

    /// A post as a quote of it: who wrote it and its start, as core gives `reply_quote`.
    static func quote(of m: Message) -> ReplyQuote {
        ReplyQuote(id: m.id, handle: m.author?.handle ?? "", name: m.author?.name ?? "Someone",
                   text: m.deleted ? "" : String(m.body.prefix(140)))
    }

    /// Shown in the channel's main stream: not in a thread, or put there too ("Also show in channel").
    static func inMainStream(_ m: Message) -> Bool { m.inThread == nil || m.alsoInChannel == true }
    static func inMainStream(_ a: PostAnswer?) -> Bool { a?.inThread == nil || a?.alsoInChannel == true }

    /// The quote's words on one line, without markdown's marks, as the lists show a post (BoardSearch.flatten). It's a post's
    /// first 140 characters, so a link at its end can be cut off: its words.
    static func quoteText(_ q: ReplyQuote) -> String {
        let said = q.text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        if said.isEmpty { return "Deleted post" }
        let whole = q.text.replacingOccurrences(of: #"\[([^\]\n]*)\]\([^)\s]*$"#, with: "$1", options: .regularExpression)
        let flat = BoardSearch.flatten(whole)
        return flat.isEmpty ? said : flat
    }

    /// For VoiceOver and a quote's tooltip: "Replying to James: the words".
    static func quoteLabel(_ q: ReplyQuote) -> String { "Replying to \(q.name): \(quoteText(q))" }

    /// A thread's line under its root: "3 replies · 1 new · last 04:38". The last reply's time today, else
    /// "yesterday", else its day ("17 Oct").
    static func threadLine(_ s: ThreadInfo, now: Date = Date(), calendar: Calendar = .current) -> String {
        var parts = [s.count == 1 ? "1 reply" : "\(s.count) replies"]
        if s.unread > 0 { parts.append("\(s.unread) new") }
        if let at = s.lastAt { parts.append("last " + when(Date(timeIntervalSince1970: at), now: now, calendar: calendar)) }
        return parts.joined(separator: " · ")
    }

    static func when(_ d: Date, now: Date, calendar: Calendar) -> String {
        if calendar.isDate(d, inSameDayAs: now) { return Fmt.time(d) }
        if let y = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(d, inSameDayAs: y) { return "yesterday" }
        return d.formatted(.dateTime.day().month(.abbreviated))
    }

    /// Who replied, by name, for VoiceOver and a tooltip: "James, loupe and replycore".
    static func peopleText(_ handles: [String]) -> String {
        let names = handles.map { Directory.shared.member($0)?.name ?? $0 }
        guard names.count > 1, let last = names.last else { return names.first ?? "" }
        return names.dropLast().joined(separator: ", ") + " and " + last
    }

    /// `posts` with the threads events have said since (root id → its replies), each root's line as they say
    /// now; nil when none of them changed.
    static func applying(_ threads: [Int: ThreadInfo], to posts: [Message]) -> [Message]? {
        guard !threads.isEmpty else { return nil }
        var out = posts
        var any = false
        for i in out.indices {
            guard let s = threads[out[i].id] else { continue }
            let now: ThreadInfo? = s.count > 0 ? s : nil
            if out[i].thread != now { out[i].thread = now; any = true }
        }
        return any ? out : nil
    }

    /// The posts that arrived on events for a thread, after what's loaded of it: the new ones in, in order.
    static func merged(_ loaded: [Message], with arrived: [Message]) -> [Message]? {
        LivePosts.merged(loaded, with: arrived)
    }

    /// A thread's name, one look for it everywhere (James, channel 649 [14224]): its panel's strip and tile, the
    /// top of it, the iPhone's title. Whose post it's on: "Thread · @loupe's post".
    static func threadTitle(by handle: String?) -> String {
        guard let handle, !handle.isEmpty else { return "Thread" }
        return "Thread · @\(handle)'s post"
    }

    /// A channel's box: "Write in Planning", a DM's "Write to Atlas". A long name is cut, so the box stays one line.
    static func boxWords(_ channel: Channel?) -> String {
        guard let channel else { return "Write a post" }
        let name = channel.title.count > 28 ? channel.title.prefix(27).trimmingCharacters(in: .whitespaces) + "…" : channel.title
        return channel.isDM ? "Write to \(name)" : "Write in \(name)"
    }

    /// A thread's symbol, wherever it's named, and a channel's: # (VEL-196).
    static let threadSymbol = "text.bubble"
    static let channelSymbol = "number"
}

/// Why something's in your inbox (docs/dev/replies.md: mention, dm, reply, follow, needs), as its row says it.
enum InboxWhy {
    static func icon(_ why: String) -> String {
        switch why {
        case "mention": "at"
        case "dm": "bubble.left.fill"
        case "reply": "arrowshape.turn.up.left.fill"
        case "follow": "text.bubble.fill"
        case "needs": "hand.raised.fill"
        default: "tray.fill"
        }
    }

    /// What it is, in a word or two: "Replied to you", "In a thread you follow".
    static func label(_ why: String) -> String {
        switch why {
        case "mention": "Mentioned you"
        case "dm": "Direct message"
        case "reply": "Replied to you"
        case "follow": "Thread you follow"
        case "needs": "Needs you"
        default: "New"
        }
    }

    /// Where it says which channel it's in: everything but a DM, which is its own place.
    static func showsChannel(_ why: String) -> Bool { why != "dm" }

    /// Needs you and a mention of you are red, as everywhere else (Tokens.swift: a mention of you asks for you); the rest
    /// are the accent.
    static func tone(_ why: String) -> Color { why == "needs" || why == "mention" ? Tone.needsYou : Tone.new }
}

extension PanelContent {
    /// A channel panel on one root's thread (layout `{"kind": "channel", "channel": …, "thread": …}`).
    static func thread(_ channel: Int, root: Int) -> PanelContent {
        var c = PanelContent.channel(channel)
        c.root = root
        return c
    }

    /// A channel panel on its main stream: not a thread's.
    var isMainThread: Bool { kind == .channel && root == nil }

    /// A channel panel on `id`'s main stream, whatever core's layout added to it (who opened it, a workflow's instructions:
    /// FLOW-4): compared as `.channel(id)`, a panel an agent opened wasn't the channel's, so focusing it put a bare channel in
    /// its place and its instructions went.
    func isChannel(_ id: Int) -> Bool { isMainThread && channel == id }
}

// MARK: - views

/// The one-line quote above a reply: who it answers and the start of what they said. A tap goes to that post.
struct ReplyQuoteLine: View {
    let quote: ReplyQuote
    var onTap: () -> Void = {}

    var body: some View {
        Button(action: onTap) {
            HStack(spacing: 6) {
                RoundedRectangle(cornerRadius: 1).fill(.tertiary).frame(width: 2, height: 14)
                Image(systemName: "arrowshape.turn.up.left").font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
                (Text(quote.name).fontWeight(.semibold).foregroundStyle(.secondary)
                 + Text("  " + Replies.quoteText(quote)).foregroundStyle(.tertiary))
                    .lineLimit(1).truncationMode(.tail)
            }
            .font(.footnote)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).clickable()
        .help(Replies.quoteLabel(quote))
        .contextMenu {                                   // a tap goes to the post; who wrote it from here (MB-660)
            if !quote.handle.isEmpty { RefMenuItems([RefTarget.member(quote.handle, name: quote.name)]) }
        }
        .accessibilityLabel(Replies.quoteLabel(quote))
        .accessibilityHint("Goes to that post")
        .accessibilityIdentifier("reply-quote")
    }
}

/// Over a reply shown in the channel (also_in_channel): the thread it's in, by its first post's words; a tap opens it.
struct RepliedInThreadLine: View {
    let words: String
    var onTap: () -> Void = {}

    private var line: String {
        let said = BoardSearch.flatten(words)
        return said.isEmpty ? "Replied in a thread" : "Replied in a thread: \(said)"
    }

    var body: some View {
        Button(action: onTap) {
            HStack(spacing: 6) {
                Image(systemName: Replies.threadSymbol).font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
                Text(line).foregroundStyle(.secondary).lineLimit(1).truncationMode(.tail)
            }
            .font(.footnote)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).clickable()
        .accessibilityHint("Opens the thread")
        .accessibilityIdentifier("replied-in-thread")
    }
}

/// The top of a thread: the post it's on, as a quote's line (ReplyQuoteLine's look, with its poster's face). A
/// click or tap goes to that post in the channel itself, marked as a jump marks it (James, channel 649 [14224]); `keys`,
/// the Mac's key for it, beside it.
struct ThreadRootLine: View {
    let root: Message
    var keys = ""
    var onTap: () -> Void = {}

    var body: some View {
        let quote = Replies.quote(of: root)
        Button(action: onTap) {
            HStack(spacing: 6) {
                RoundedRectangle(cornerRadius: 1).fill(.tertiary).frame(width: 2, height: 16)
                if let author = root.author {     // its poster's profile, a tap of its own (MB-660)
                    RefLink(Ref.member(author.handle)) { Avatar(member: author, size: 16) }
                        .help("Open \(author.name)'s profile")
                } else {
                    Avatar(member: root.author, size: 16)
                }
                (Text(quote.name).fontWeight(.semibold).foregroundStyle(.secondary)
                 + Text("  " + Replies.quoteText(quote)).foregroundStyle(.tertiary))
                    .lineLimit(1).truncationMode(.tail)
                Spacer(minLength: 4)
                Image(systemName: "arrow.up.forward").font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
                if !keys.isEmpty { Text(keys).font(.mono(.caption2)).foregroundStyle(.tertiary) }
            }
            .font(.footnote)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).clickable()
        .help(keys.isEmpty ? "Go to \(quote.name)'s post in the channel" : "Go to \(quote.name)'s post in the channel (\(keys))")
        .accessibilityLabel("Thread on \(quote.name)'s post: \(Replies.quoteText(quote))")
        .accessibilityHint("Goes to that post in the channel")
        .accessibilityIdentifier("side-root")
    }
}

/// A thread's line under its root: the faces of who replied, then "3 replies · 1 new · last 04:38". A tap
/// opens it beside the channel (pushed in on the iPhone).
struct ThreadLine: View {
    let thread: ThreadInfo
    var onOpen: () -> Void = {}

    var body: some View {
        Button(action: onOpen) {
            HStack(spacing: 8) {
                HStack(spacing: -5) {
                    ForEach(thread.people.prefix(5), id: \.self) { h in
                        Avatar(member: Directory.shared.member(h), size: 18)
                            .overlay(Circle().stroke(.background, lineWidth: 1.5))
                    }
                }
                line.font(.footnote).lineLimit(1)
                Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
            }
            .padding(.vertical, 4).padding(.horizontal, 8)
            .background(Color.primary.opacity(0.04), in: RoundedRectangle(cornerRadius: Radius.control))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).clickable()
        .help("Open the thread: \(Replies.peopleText(thread.people)) replied")
        .contextMenu { RefMenuItems(thread.people.map { RefTarget.member($0) }) }   // who replied (MB-660)
        .accessibilityLabel(Replies.threadLine(thread) + ", from " + Replies.peopleText(thread.people))
        .accessibilityHint("Opens the thread")
        .accessibilityIdentifier("side-line")
    }

    /// the count in the accent, what's new in bold, the time quiet
    private var line: Text {
        let count = thread.count == 1 ? "1 reply" : "\(thread.count) replies"
        var t = Text(count).fontWeight(.semibold).foregroundStyle(Tone.new)
        if thread.unread > 0 { t = t + Text(" · \(thread.unread) new").fontWeight(.semibold).foregroundStyle(.primary) }
        if let at = thread.lastAt {
            t = t + Text(" · last " + Replies.when(Date(timeIntervalSince1970: at), now: Date(), calendar: .current))
                .foregroundStyle(.secondary)
        }
        return t
    }
}

/// Over the reply box while it answers a post: the post's quote and ✕ to write a plain post again. In a side
/// channel, "Also show in channel" under it.
struct AnswerBar: View {
    @Binding var answer: PostAnswer?
    /// in a thread: the toggle that shows the reply in the main stream too
    var alsoInChannel: Binding<Bool>? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let q = answer?.quote {
                HStack(spacing: 6) {
                    ReplyQuoteLine(quote: q)
                        .allowsHitTesting(false)
                    Button { answer?.replyTo = nil; answer?.quote = nil; if answer?.inThread == nil { answer = nil } } label: {
                        Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary).hoverTarget()
                    }
                    .buttonStyle(.plain).clickable()
                    .help("Don't quote it")
                    .accessibilityLabel("Don't quote it")
                    .accessibilityIdentifier("answer-clear")
                }
            }
            if let alsoInChannel {
                Toggle("Also show in channel", isOn: alsoInChannel)
                    #if os(macOS)
                    .toggleStyle(.checkbox).inAccent(Tone.new)     // its white tick on the accent (AccentToggle, MB-803)
                    #else
                    .toggleStyle(CheckToggle())
                    #endif
                    .font(.footnote).foregroundStyle(.secondary)
                    .accessibilityIdentifier("also-in-thread")
            }
        }
    }
}

#if os(iOS)
/// A toggle as a check box before its words, as on the Mac: a line high, where a switch's row over the reply box took room
/// from the posts (James, channel 649 [20276]). The whole line toggles it.
struct CheckToggle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        Button { configuration.isOn.toggle() } label: {
            HStack(spacing: 6) {
                Image(systemName: configuration.isOn ? "checkmark.square.fill" : "square")
                    .foregroundStyle(configuration.isOn ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
                configuration.label
                Spacer(minLength: 0)
            }
            .frame(minHeight: 28)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(.isToggle)
        .accessibilityValue(configuration.isOn ? "On" : "Off")
    }
}
#endif

// MARK: - following

extension ThreadFollow {
    /// As core lists them: unread first, then the rest, each newest first.
    static func listed(_ a: ThreadFollow, _ b: ThreadFollow) -> Bool {
        if (a.unread > 0) != (b.unread > 0) { return a.unread > 0 }
        return a.newest > b.newest
    }

    /// when its newest reply came (its root's, before any)
    var newest: Double { latest?.createdAt ?? root.createdAt }
}

extension AppModel {
    /// The threads you follow, from core: unread first, then the rest.
    func loadFollows() async {
        guard let api, let list = try? await api.follows() else { return }
        if list != follows { follows = list }
    }

    /// Whether you follow a root's thread; nil until the follows are known.
    func following(_ root: Int) -> Bool? { follows.map { $0.contains { $0.root.id == root } } }

    /// A follow as `follow.updated` says it now; none, with its root: no longer followed. Kept only once the list
    /// has been asked for (it comes whole then).
    func keepFollow(_ f: ThreadFollow?, root: Int?) {
        guard var list = follows, let id = f?.root.id ?? root else { return }
        list.removeAll { $0.root.id == id }
        if let f { list.append(f) }
        list.sort(by: ThreadFollow.listed)
        if list != follows { follows = list }
    }

    /// Follow a thread, or stop; the list as core has it after.
    func setFollowing(_ root: Int, _ on: Bool) async throws {
        guard let api else { return }
        try await api.follow(root, on: on)
        await loadFollows()
    }

    /// A thread read up to `post` (its newest): its read point moves, not the main stream's, and its line's
    /// count of new replies goes.
    /// `known`: its line as the thread has it, for a root no event has told of yet.
    func markThreadRead(_ root: Int, through post: Int, known: ThreadInfo? = nil) async {
        threadRead(root, known: known)
        try? await api?.markThreadRead(root, upTo: post)
    }

    func threadRead(_ root: Int, known: ThreadInfo? = nil) {
        if var s = threads[root] ?? known, s.unread > 0 || threads[root] == nil { s.unread = 0; threads[root] = s }
        if let i = follows?.firstIndex(where: { $0.root.id == root }), follows?[i].unread != 0 { follows?[i].unread = 0 }
    }
}
