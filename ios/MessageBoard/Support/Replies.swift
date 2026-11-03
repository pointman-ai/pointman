import SwiftUI

// Replies and side threads (docs/dev/replies.md; James, thread 649 [13026]). A post can answer another
// (`reply_to`, drawn as a one-line quote above it) and live in a side thread folded under the post it
// answers (`side_of`), one level deep. Reply on a post answers in its side thread, starting one on a
// main-stream post; Quote in thread answers in the main stream with the quote. A root shows its side
// thread's line ("3 replies · 1 new · last 04:38", with who replied), which opens it beside the thread
// (SideThread.swift). Shared with the Mac.

/// What a post you're writing answers: the post (drawn as its quote over the reply box) and the side
/// thread it goes in; with `alsoInThread`, a side-thread post shown in the main stream too.
struct PostAnswer: Hashable {
    var replyTo: Int?
    var sideOf: Int?
    var alsoInThread = false
    var quote: ReplyQuote?
}

enum Replies {
    /// The side thread a post is in, or would start: its own root's, or (in the main stream) itself.
    static func root(of m: Message) -> Int { m.sideOf ?? m.id }

    /// Reply on a post: in its side thread, answering it.
    static func reply(to m: Message) -> PostAnswer {
        PostAnswer(replyTo: m.id, sideOf: root(of: m), quote: quote(of: m))
    }

    /// Quote in thread: in the main stream, with the post's quote above it.
    static func quoteInThread(_ m: Message) -> PostAnswer {
        PostAnswer(replyTo: m.id, sideOf: nil, quote: quote(of: m))
    }

    /// A post as a quote of it: who wrote it and its start, as core gives `reply_quote`.
    static func quote(of m: Message) -> ReplyQuote {
        ReplyQuote(id: m.id, handle: m.author?.handle ?? "", name: m.author?.name ?? "Someone",
                   text: m.deleted ? "" : String(m.body.prefix(140)))
    }

    /// Shown in the thread's main stream: not in a side thread, or put there too ("Also post in the thread").
    static func inMainStream(_ m: Message) -> Bool { m.sideOf == nil || m.alsoInThread == true }
    static func inMainStream(_ a: PostAnswer?) -> Bool { a?.sideOf == nil || a?.alsoInThread == true }

    /// The quote's words on one line: its start with the breaks and runs of spaces closed up, and markdown's
    /// marks left as they are (it's a glimpse, a tap away from the post).
    static func quoteText(_ q: ReplyQuote) -> String {
        let flat = q.text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        return flat.isEmpty ? "Deleted post" : flat
    }

    /// For VoiceOver and a quote's tooltip: "Replying to James: the words".
    static func quoteLabel(_ q: ReplyQuote) -> String { "Replying to \(q.name): \(quoteText(q))" }

    /// A side thread's line under its root: "3 replies · 1 new · last 04:38". The last reply's time today, else
    /// "yesterday", else its day ("17 Oct").
    static func sideLine(_ s: SideInfo, now: Date = Date(), calendar: Calendar = .current) -> String {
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

    /// `posts` with the side threads events have said since (root id → its replies), each root's line as they say
    /// now; nil when none of them changed.
    static func applying(_ sides: [Int: SideInfo], to posts: [Message]) -> [Message]? {
        guard !sides.isEmpty else { return nil }
        var out = posts
        var any = false
        for i in out.indices {
            guard let s = sides[out[i].id] else { continue }
            let now: SideInfo? = s.count > 0 ? s : nil
            if out[i].side != now { out[i].side = now; any = true }
        }
        return any ? out : nil
    }

    /// The posts that arrived on events for a side thread, after what's loaded of it: the new ones in, in order.
    static func merged(_ loaded: [Message], with arrived: [Message]) -> [Message]? {
        LivePosts.merged(loaded, with: arrived)
    }

    /// A side thread's name, one look for it everywhere (James, thread 649 [14224]): its panel's strip and tile, the
    /// top of it, the iPhone's title. Whose post it's on: "Side thread · @loupe's post".
    static func sideTitle(by handle: String?) -> String {
        guard let handle, !handle.isEmpty else { return "Side thread" }
        return "Side thread · @\(handle)'s post"
    }

    /// A side thread's symbol, wherever it's named: two bubbles, where a thread has one.
    static let sideSymbol = "bubble.left.and.bubble.right"
}

/// Why something's in your inbox (docs/dev/replies.md: mention, dm, reply, side, needs), as its row says it.
enum InboxWhy {
    static func icon(_ why: String) -> String {
        switch why {
        case "mention": "at"
        case "dm": "bubble.left.fill"
        case "reply": "arrowshape.turn.up.left.fill"
        case "side": "bubble.left.and.bubble.right.fill"
        case "needs": "hand.raised.fill"
        default: "tray.fill"
        }
    }

    /// What it is, in a word or two: "Replied to you", "In a side thread you follow".
    static func label(_ why: String) -> String {
        switch why {
        case "mention": "Mentioned you"
        case "dm": "Direct message"
        case "reply": "Replied to you"
        case "side": "Side thread you follow"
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
    /// A thread panel on one root's side thread (layout `{"kind": "thread", "thread": …, "root": …}`).
    static func side(_ thread: Int, root: Int) -> PanelContent {
        var c = PanelContent.thread(thread)
        c.root = root
        return c
    }

    /// A thread panel on its main stream: not a side thread's.
    var isMainThread: Bool { kind == .thread && root == nil }

    /// A thread panel on `id`'s main stream, whatever core's layout added to it (who opened it, a workflow's instructions:
    /// FLOW-4): compared as `.thread(id)`, a panel an agent opened wasn't the thread's, so focusing it put a bare thread in
    /// its place and its instructions went.
    func isThread(_ id: Int) -> Bool { isMainThread && thread == id }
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

/// The top of a side thread: the post it's on, as a quote's line (ReplyQuoteLine's look, with its poster's face). A
/// click or tap goes to that post in the thread itself, marked as a jump marks it (James, thread 649 [14224]); `keys`,
/// the Mac's key for it, beside it.
struct SideRootLine: View {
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
        .help(keys.isEmpty ? "Go to \(quote.name)'s post in the thread" : "Go to \(quote.name)'s post in the thread (\(keys))")
        .accessibilityLabel("Side thread on \(quote.name)'s post: \(Replies.quoteText(quote))")
        .accessibilityHint("Goes to that post in the thread")
        .accessibilityIdentifier("side-root")
    }
}

/// A side thread's line under its root: the faces of who replied, then "3 replies · 1 new · last 04:38". A tap
/// opens it beside the thread (pushed in on the iPhone).
struct SideThreadLine: View {
    let side: SideInfo
    var onOpen: () -> Void = {}

    var body: some View {
        Button(action: onOpen) {
            HStack(spacing: 8) {
                HStack(spacing: -5) {
                    ForEach(side.people.prefix(5), id: \.self) { h in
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
        .help("Open the side thread: \(Replies.peopleText(side.people)) replied")
        .contextMenu { RefMenuItems(side.people.map { RefTarget.member($0) }) }   // who replied (MB-660)
        .accessibilityLabel(Replies.sideLine(side) + ", from " + Replies.peopleText(side.people))
        .accessibilityHint("Opens the side thread")
        .accessibilityIdentifier("side-line")
    }

    /// the count in the accent, what's new in bold, the time quiet
    private var line: Text {
        let count = side.count == 1 ? "1 reply" : "\(side.count) replies"
        var t = Text(count).fontWeight(.semibold).foregroundStyle(Tone.new)
        if side.unread > 0 { t = t + Text(" · \(side.unread) new").fontWeight(.semibold).foregroundStyle(.primary) }
        if let at = side.lastAt {
            t = t + Text(" · last " + Replies.when(Date(timeIntervalSince1970: at), now: Date(), calendar: .current))
                .foregroundStyle(.secondary)
        }
        return t
    }
}

/// Over the reply box while it answers a post: the post's quote and ✕ to write a plain post again. In a side
/// thread, "Also post in the thread" under it.
struct AnswerBar: View {
    @Binding var answer: PostAnswer?
    /// in a side thread: the toggle that shows the reply in the main stream too
    var alsoInThread: Binding<Bool>? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let q = answer?.quote {
                HStack(spacing: 6) {
                    ReplyQuoteLine(quote: q)
                        .allowsHitTesting(false)
                    Button { answer?.replyTo = nil; answer?.quote = nil; if answer?.sideOf == nil { answer = nil } } label: {
                        Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary).hoverTarget()
                    }
                    .buttonStyle(.plain).clickable()
                    .help("Don't quote it")
                    .accessibilityLabel("Don't quote it")
                    .accessibilityIdentifier("answer-clear")
                }
            }
            if let alsoInThread {
                Toggle("Also post in the thread", isOn: alsoInThread)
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
/// from the posts (James, thread 649 [20276]). The whole line toggles it.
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

extension SideFollow {
    /// As core lists them: unread first, then the rest, each newest first.
    static func listed(_ a: SideFollow, _ b: SideFollow) -> Bool {
        if (a.unread > 0) != (b.unread > 0) { return a.unread > 0 }
        return a.newest > b.newest
    }

    /// when its newest reply came (its root's, before any)
    var newest: Double { latest?.createdAt ?? root.createdAt }
}

extension AppModel {
    /// The side threads you follow, from core: unread first, then the rest.
    func loadFollows() async {
        guard let api, let list = try? await api.follows() else { return }
        if list != follows { follows = list }
    }

    /// Whether you follow a root's side thread; nil until the follows are known.
    func following(_ root: Int) -> Bool? { follows.map { $0.contains { $0.root.id == root } } }

    /// A follow as `follow.updated` says it now; none, with its root: no longer followed. Kept only once the list
    /// has been asked for (it comes whole then).
    func keepFollow(_ f: SideFollow?, root: Int?) {
        guard var list = follows, let id = f?.root.id ?? root else { return }
        list.removeAll { $0.root.id == id }
        if let f { list.append(f) }
        list.sort(by: SideFollow.listed)
        if list != follows { follows = list }
    }

    /// Follow a side thread, or stop; the list as core has it after.
    func setFollowing(_ root: Int, _ on: Bool) async throws {
        guard let api else { return }
        try await api.follow(root, on: on)
        await loadFollows()
    }

    /// Done with a followed side thread: off the Followed list's unread until something new comes (and read).
    func markDone(_ root: Int) async throws {
        guard let api else { return }
        try await api.followDone(root)
        if let i = follows?.firstIndex(where: { $0.root.id == root }) {
            follows?[i].done = true
            follows?[i].unread = 0
        }
        sideRead(root)
    }

    /// A side thread read up to `post` (its newest): its read point moves, not the main stream's, and its line's
    /// count of new replies goes.
    /// `known`: its line as the side thread has it, for a root no event has told of yet.
    func markSideRead(_ root: Int, in thread: Int, through post: Int, known: SideInfo? = nil) async {
        sideRead(root, known: known)
        try? await api?.markThreadRead(thread, upTo: post)
    }

    func sideRead(_ root: Int, known: SideInfo? = nil) {
        if var s = sides[root] ?? known, s.unread > 0 || sides[root] == nil { s.unread = 0; sides[root] = s }
        if let i = follows?.firstIndex(where: { $0.root.id == root }), follows?[i].unread != 0 { follows?[i].unread = 0 }
    }
}

/// A side thread you follow, in the inbox's Followed list: whose post it hangs off, the thread it's in, its newest
/// reply, and how many are new (or Done).
struct FollowRow: View {
    let follow: SideFollow

    var body: some View {
        let latest = follow.latest ?? follow.root
        HStack(alignment: .top, spacing: 10) {
            if let author = follow.root.author {      // whose post it hangs off: their profile, a tap of its own (MB-660)
                RefLink(Ref.member(author.handle)) { Avatar(member: author, size: 28) }
                    #if os(macOS)
                    .help("Open \(author.name)'s profile")
                    #endif
            } else {
                Avatar(member: follow.root.author, size: 28)
            }
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    Image(systemName: "bubble.left.and.bubble.right.fill").font(.caption2).foregroundStyle(.tint)
                    HStack(spacing: 0) {       // the row opens the side thread; its thread's title, the thread
                        Text("Side thread in ")
                        RefLink(Ref.thread(follow.thread.id)) { Text(follow.thread.title) }
                            #if os(macOS)
                            .help("Open the thread")
                            #endif
                    }
                    .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Text(Fmt.ago(latest.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary).fixedSize()
                    if follow.unread > 0 {
                        Text("\(follow.unread)").font(.caption2.weight(.bold)).monospacedDigit()
                            .foregroundStyle(Tone.ink)
                            .padding(.horizontal, 6).padding(.vertical, 1)
                            .background(Tone.new, in: Capsule())
                            .accessibilityLabel("\(follow.unread) new")
                    } else if follow.done {
                        Image(systemName: "checkmark").font(.caption2.weight(.bold)).foregroundStyle(Tone.done)
                            .accessibilityLabel("Done")
                    }
                }
                (Text(follow.root.author?.name ?? "Someone").fontWeight(.semibold)
                 + Text("  " + Replies.quoteText(Replies.quote(of: follow.root))).foregroundStyle(.secondary))
                    .font(.callout).lineLimit(1)
                if let reply = follow.latest {
                    (Text(reply.author?.name ?? "Someone").fontWeight(.medium)
                     + Text("  " + Replies.quoteText(Replies.quote(of: reply))).foregroundStyle(.secondary))
                        .font(.callout).lineLimit(2)
                }
            }
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("follow-row")
    }

    /// What it names, for its row's menu and the selection's references (MB-660): who wrote the post and the newest
    /// reply, the thread, and the links in both.
    @MainActor
    static func refs(_ follow: SideFollow) -> [RefTarget] {
        var out: [RefTarget] = []
        for m in [follow.root, follow.latest].compactMap({ $0 }) {
            if let a = m.author { out.append(.member(a.handle, name: a.name)) }
        }
        out.append(.thread(follow.thread.id, title: follow.thread.title))
        return out + RefTargets.links(inPost: follow.root.body) + (follow.latest.map { RefTargets.links(inPost: $0.body) } ?? [])
    }
}
