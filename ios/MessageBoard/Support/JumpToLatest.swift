import SwiftUI

// MARK: - a jump to a post

/// A jump to a post (James, channel 649 [14218]): a link (`pointman://channel/<id>?post=<id>`, a post's pill, a quote),
/// Needs you, the inbox or a notification, each the same way: where the post is (AppModel.place), then each app's
/// navigator shows it (the Mac's Navigator.go, AppModel.show on the iPad and iPhone), and the channel view showing it
/// goes there and marks it. Each ask has its own number, so the channel on screen goes to its post on every ask: the
/// same link clicked again after you'd scrolled away did nothing, its post unchanged. Shared with the Mac.
struct PostJump: Equatable {
    let channel: Int
    let post: Int
    /// the root of the thread the post is in: its channel opens at the root, the thread beside it at the post
    var root: Int? = nil
    /// the ask's number (PostJumps), and when it was made
    var n = 0
    var at = Date.distantPast

    /// where it lands in the channel's main stream: the post, or the root of its thread
    var inChannel: Int { root ?? post }
}

/// The asks to jump, one after another. A channel view (or thread) on the latest's channel goes to its post when it
/// comes; one opened by it opens at the post already, and a thread opened by it lands as it appears (`fresh`).
/// Observed.
@MainActor @Observable final class PostJumps {
    static let shared = PostJumps()
    private(set) var latest: PostJump?
    private var count = 0

    @discardableResult func ask(_ jump: PostJump) -> PostJump {
        count += 1
        var asked = jump
        asked.n = count
        asked.at = Date()
        latest = asked
        return asked
    }

    /// The latest ask, if it's for this thread and was made a moment ago: a thread opened for it lands on its
    /// post as it appears, and one opened later by hand doesn't.
    func fresh(channel: Int, root: Int) -> PostJump? {
        guard let j = latest, j.channel == channel, j.root == root, Date().timeIntervalSince(j.at) < 5 else { return nil }
        return j
    }
}

/// Where a jump lands in a channel view: the post it asked for and the ask, so the view goes there again on a new ask for
/// the same post (its `.task(id:)`), once that post is loaded.
struct JumpLanding: Equatable {
    var post: Int?
    var ask = 0
}

// MARK: - where opening a channel lands

/// An ask to open a channel, or one of its threads (`root`), that you made: its row in a list, a search hit, ⌘K, Reply
/// on a post (James, channel 649 [17099]: "when clicking on a channel I sometimes find it hard to know where to look,
/// especially with multiple tabs open"). The view showing it marks the post it opens at as a jump marks its post, though
/// it was open already. A tab or panel coming back, or a panel focused, asks none: it marks only what's new (OpenMark).
struct ChannelOpen: Equatable {
    let channel: Int
    var root: Int? = nil
    /// the ask's number, and when it was made
    var n = 0
    var at = Date.distantPast
}

/// The asks to open a channel, one after another. Each marks one post once: a view made again for the same open (its
/// panels' tree rebuilt) doesn't flash again. Observed.
@MainActor @Observable final class ChannelOpens {
    static let shared = ChannelOpens()
    private(set) var latest: ChannelOpen?
    private var count = 0
    /// the newest ask whose post is marked
    private var done = 0

    @discardableResult func ask(channel: Int, root: Int? = nil) -> ChannelOpen {
        count += 1
        let asked = ChannelOpen(channel: channel, root: root, n: count, at: Date())
        latest = asked
        return asked
    }

    /// The latest ask, if it's for this channel (or thread), made a moment ago and not marked yet: a view it opened
    /// takes it as it appears.
    func fresh(channel: Int, root: Int? = nil) -> ChannelOpen? {
        guard let o = latest, o.channel == channel, o.root == root, o.n > done, Date().timeIntervalSince(o.at) < 5 else { return nil }
        return o
    }

    /// Its post is marked: nothing more for that ask.
    func landed(_ open: ChannelOpen) { done = max(done, open.n) }
}

/// The post opening a channel lands on and marks (James, channel 649 [17099]: "highlight the most recent message similar to
/// how we highlight the message of a needs you"): the first post newer than you'd seen, else, when you opened it
/// (`opened`), the newest. A tab or panel coming back marks only a new one. `seen`: the newest post the view had shown (it
/// was open already), else nil, and the first unread (ReadPlace) says what's new. Posts of yours aren't new.
enum OpenMark {
    static func post(in posts: [Message], seen: Int?, firstUnread: Int?, me: Int?, opened: Bool) -> Int? {
        let fresh: Int?
        if let seen {
            fresh = posts.first { $0.id > seen && $0.author?.id != me && !$0.deleted }?.id
        } else {
            fresh = firstUnread
        }
        if let fresh { return fresh }
        guard opened else { return nil }
        return posts.last { !$0.deleted }?.id ?? posts.last?.id
    }
}

extension View {
    /// The post a jump landed on (James, channel 649 [14218]): the highlighted look (the row's own `highlighted`) and a
    /// 3 pt bar of the highlight on its leading edge, so which post it was is clear, and a flash of it as it lands
    /// (`pulse`; none under Reduce Motion, which the view leaves it off for).
    func landedMark(_ on: Bool, pulse: Bool) -> some View {
        modifier(LandedMark(on: on, pulse: pulse))
    }
}

private struct LandedMark: ViewModifier {
    let on: Bool
    let pulse: Bool

    func body(content: Content) -> some View {
        content
            .overlay {
                if on { Tone.highlight.opacity(pulse ? Fill.pulse : 0).allowsHitTesting(false).accessibilityHidden(true) }
            }
            .overlay(alignment: .leading) {
                if on { Rectangle().fill(Tone.highlight).frame(width: 3).allowsHitTesting(false).accessibilityHidden(true) }
            }
    }
}

/// A jump's post as it lands: a flash of 0.6 s (up, then down), and how its mark goes once you've moved on.
enum Landed {
    static let rise = Animation.easeIn(duration: 0.15)
    static let held = Duration.milliseconds(150)
    static let fall = Animation.easeOut(duration: 0.45)
    static let fade = Animation.easeOut(duration: 0.35)
}

extension View {
    /// A channel that wasn't fetched ahead is laid out empty, and its posts then arrived below the
    /// window, leaving it blank until you scrolled (channel 1018): once they're in, start at the
    /// newest post, unless it opens at a post you were sent to or at the first unread.
    func keepsNewestInViewOnOpen(posts: [Message], focus: Int?, firstUnread: Int?, proxy: ScrollViewProxy,
                                 bottomID: String = "bottom") -> some View {
        onChange(of: posts.isEmpty) { wasEmpty, isEmpty in
            guard wasEmpty, !isEmpty, focus == nil, firstUnread == nil else { return }
            Task { @MainActor in proxy.scrollTo(bottomID, anchor: .bottom) }
        }
    }
}

/// Slack's "jump to latest" for a channel: once you scroll up from the newest post, a button floats
/// above the composer, counting the posts that arrived since you were last at the bottom, and one
/// tap scrolls back down. A post that arrives while you're at the end lands below without moving the
/// view (MB-854), so it shows too, with its count, until you've had the end in view.
struct LatestState: Equatable {
    /// near enough the end that the plain button isn't needed
    var atBottom = true
    /// the newest post you've had in view (nil until the channel first loads)
    var seenThrough: Int?

    /// Within this many points of the end, the plain button stays away.
    static let nearWithin: CGFloat = 120
    /// Within this many points of the end, the newest post is in view: seen.
    static let seenWithin: CGFloat = 8

    /// Where the view is against the end: at it (with the posts' height, so posts that come while it stays there count),
    /// near it, or far from it. Only a change of these wakes the view, not each frame of a scroll (velocity, PR 83).
    enum Spot: Equatable {
        case end(height: CGFloat), near, far

        init(fromEnd: CGFloat, height: CGFloat) {
            self = fromEnd < LatestState.seenWithin ? .end(height: height.rounded()) : fromEnd < LatestState.nearWithin ? .near : .far
        }
    }

    /// The scroll view moved, or its posts grew.
    mutating func scrolled(to spot: Spot, newest: Int?) {
        atBottom = spot != .far
        if case .end = spot { seenThrough = newest }
    }

    /// The same, from how far the end is below the view.
    mutating func scrolled(fromEnd: CGFloat, newest: Int?) {
        scrolled(to: Spot(fromEnd: fromEnd, height: 0), newest: newest)
    }

    /// The scroll view moved to, or away from, the very end.
    mutating func scrolled(atBottom now: Bool, newest: Int?) {
        scrolled(fromEnd: now ? 0 : .infinity, newest: newest)
    }

    /// The posts changed: what was there when the channel opened counts as seen. One that arrives after
    /// is seen once the end is in view, not before.
    mutating func loaded(newest: Int?) {
        if seenThrough == nil { seenThrough = newest }
    }

    /// Whether the button shows: away from the end, or a post you haven't seen below.
    func shows(_ ids: [Int]) -> Bool { !atBottom || unseen(ids) > 0 }

    /// Posts newer than the last one you saw.
    func unseen(_ ids: [Int]) -> Int {
        guard let seenThrough else { return 0 }
        return ids.filter { $0 > seenThrough }.count
    }
}

extension View {
    /// Adds the jump-to-latest button to a channel's scroll view. Put it before the composer's
    /// `safeAreaInset`, so the button sits just above the composer. `bottomID` is the id of the
    /// view at the very end of the channel.
    func jumpToLatest(posts: [Message], proxy: ScrollViewProxy, bottomID: String = "bottom") -> some View {
        modifier(JumpToLatest(ids: posts.map(\.id), proxy: proxy, bottomID: bottomID))
    }
}

private struct JumpToLatest: ViewModifier {
    let ids: [Int]
    let proxy: ScrollViewProxy
    let bottomID: String
    @State private var state = LatestState()
    /// whether there's room for the button above the reply box (not when the keyboard and the
    /// rows above the reply box leave only a sliver of channel)
    @State private var room = true

    func body(content: Content) -> some View {
        content
            .onScrollGeometryChange(for: LatestState.Spot.self) { g in
                // the visible rect, not containerSize: on the iPhone the container leaves out the reply box
                // and tab bar under it, so at the very bottom the old sum said 267 pt to go
                LatestState.Spot(fromEnd: g.contentSize.height + g.contentInsets.bottom - g.visibleRect.maxY, height: g.contentSize.height)
            } action: { _, spot in
                withAnimation(.snappy(duration: 0.2)) { state.scrolled(to: spot, newest: ids.last) }
            }
            .onChange(of: ids.last, initial: true) { _, newest in state.loaded(newest: newest) }
            .onScrollGeometryChange(for: Bool.self) { g in g.containerSize.height > 160 } action: { _, now in room = now }

            .overlay(alignment: .bottomTrailing) {
                if state.shows(ids) && room {
                    JumpToLatestButton(unseen: state.unseen(ids)) {
                        withAnimation(.snappy) { proxy.scrollTo(bottomID, anchor: .bottom) }
                    }
                    .padding(.trailing, 14).padding(.bottom, 10)
                    .transition(.scale(scale: 0.8).combined(with: .opacity))
                }
            }
    }
}

struct JumpToLatestButton: View {
    let unseen: Int
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 5) {
                Image(systemName: "arrow.down")
                if unseen > 0 {
                    Text(unseen == 1 ? "1 new post" : "\(unseen) new posts")    // one line, smaller in a narrow tile at
                        .lineLimit(1).minimumScaleFactor(0.5)                     // the largest text sizes (it broke mid-word)
                }
            }
            .font(.subheadline.weight(.semibold))
            .padding(.horizontal, unseen > 0 ? 14 : 10).padding(.vertical, 9)
            .foregroundStyle(unseen > 0 ? AnyShapeStyle(Tone.ink) : AnyShapeStyle(.primary))
            .background {
                // the accent with its own ink: Color.accentColor is the chrome since MB-803, Night's white, and Tone.ink on
                // it was white on white (MB-868, cairn, 28894 [35087])
                if unseen > 0 { Capsule().fill(Tone.new) } else { Capsule().fill(.regularMaterial) }
            }
            .overlay(Capsule().strokeBorder(.primary.opacity(unseen > 0 ? 0 : 0.12)))
            .shadow(color: .black.opacity(0.15), radius: 6, y: 2)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .help("Jump to the newest post")
        .accessibilityLabel(unseen > 0 ? "Jump to latest, \(unseen) new" : "Jump to latest")
        .accessibilityIdentifier("jump-to-latest")
    }
}
