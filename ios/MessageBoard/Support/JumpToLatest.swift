import SwiftUI

extension View {
    /// A thread that wasn't fetched ahead is laid out empty, and its posts then arrived below the
    /// window, leaving it blank until you scrolled (thread 1018): once they're in, start at the
    /// newest post, unless it opens at a post you were sent to or at the first unread.
    func keepsNewestInViewOnOpen(posts: [Message], focus: Int?, firstUnread: Int?, proxy: ScrollViewProxy,
                                 bottomID: String = "bottom") -> some View {
        onChange(of: posts.isEmpty) { wasEmpty, isEmpty in
            guard wasEmpty, !isEmpty, focus == nil, firstUnread == nil else { return }
            Task { @MainActor in proxy.scrollTo(bottomID, anchor: .bottom) }
        }
    }
}

extension View {
    /// Keeps a thread's newest post in view while `following` (James, thread 1018 [8977], [9028]): a lazy stack
    /// places the posts it hasn't drawn by estimate, and as it draws them the content grows and shrinks by
    /// thousands of points. SwiftUI's bottom anchor moved the view at each of those changes and lost its place:
    /// above the posts (blank), at the thread's top or far back in it, and a send put it right; and placing just the
    /// first frame at the bottom of the estimate left the stack drawing no rows at all (9175 [9280]). So no anchor
    /// places it: from the first frame and after each change of size this goes to the end itself, until you scroll.
    /// Stopping within `slack` of the end (scrolling there, Jump to Latest, a send), or a new post (`newest`) coming
    /// while it's there, follows again. Start it false for a thread that opens elsewhere (a post you were sent to,
    /// the first unread).
    func followsNewest(_ following: Binding<Bool>, newest: Int?, proxy: ScrollViewProxy, bottomID: String = "bottom") -> some View {
        modifier(FollowsNewest(following: following, newest: newest, proxy: proxy, bottomID: bottomID))
    }
}

private struct FollowsNewest: ViewModifier {
    @Binding var following: Bool
    let newest: Int?
    let proxy: ScrollViewProxy
    let bottomID: String
    /// how far the end of the posts is below the view (less than 0: the view is past it), and whether you're scrolling it
    @State private var below: CGFloat = 0
    @State private var moving = false
    /// going back to the end, and how many times in a row that ended short of it
    @State private var settling: Task<Void, Never>?
    @State private var misses = 0

    /// Within this many points of the end counts as at it (as JumpToLatest's button counts it).
    static var slack: CGFloat { 120 }

    /// To the end, a few times over at growing gaps (1.5 s in all): a scroll asked for before the platform's scroll
    /// view has the content's new size goes nowhere, and no change comes after it to try again (the harness: 480 pt
    /// short, 1 open in 6). Never more than that per change of size: tries that started over at each change chased
    /// the stack's own re-estimates (up to 110,000 pt) without end, the main thread busy and the posts not drawn.
    /// Five settles in a row that end short of the end stop following, and leave it to Jump to Latest.
    @MainActor private func settle() async {
        defer { settling = nil }
        for gap in [50, 100, 200, 400, 800] {
            proxy.scrollTo(bottomID, anchor: .bottom)
            try? await Task.sleep(for: .milliseconds(gap))
            guard !Task.isCancelled, following, !moving else { return }
            if abs(below) <= 1 { misses = 0; return }
        }
        misses += 1
        if misses >= 5 { following = false; misses = 0 }
    }

    func body(content: Content) -> some View {
        content
            .onScrollGeometryChange(for: CGFloat.self) { g in
                let room = g.visibleRect.height - g.contentInsets.top - g.contentInsets.bottom
                return g.contentSize.height <= room ? 0 : g.contentSize.height + g.contentInsets.bottom - g.visibleRect.maxY   // posts that fit are at their end
            } action: { _, now in
                below = now
                guard following, !moving, abs(now) > 1, settling == nil else { return }
                settling = Task { @MainActor in await settle() }       // after this update: one made during it is lost
            }
            .onChange(of: newest) { old, _ in             // at the end, follow new posts down
                if old != nil, !following, !moving, below < Self.slack { following = true }
            }
            .onDisappear { settling?.cancel() }
            .onScrollPhaseChange { old, phase in
                moving = phase != .idle
                if [.tracking, .interacting, .decelerating].contains(phase) { following = false }   // you're scrolling
                if phase == .idle, old != .idle, !following, below < Self.slack { following = true }
            }
    }
}

/// Slack's "jump to latest" for a thread: once you scroll up from the newest post, a button floats
/// above the composer, counting the posts that arrived since you were last at the bottom, and one
/// tap scrolls back down. Shared with the Mac (SwiftUI only).
struct LatestState: Equatable {
    var atBottom = true
    /// the newest post you've had in view (nil until the thread first loads)
    var seenThrough: Int?

    /// The scroll view moved to, or away from, the bottom.
    mutating func scrolled(atBottom now: Bool, newest: Int?) {
        atBottom = now
        if now { seenThrough = newest }
    }

    /// The posts changed: what was there when the thread opened, or arrives while you're at the
    /// bottom, counts as seen.
    mutating func loaded(newest: Int?) {
        if atBottom || seenThrough == nil { seenThrough = newest }
    }

    /// Posts newer than the last one you saw.
    func unseen(_ ids: [Int]) -> Int {
        guard let seenThrough else { return 0 }
        return ids.filter { $0 > seenThrough }.count
    }
}

extension View {
    /// Adds the jump-to-latest button to a thread's scroll view. Put it before the composer's
    /// `safeAreaInset`, so the button sits just above the composer. `bottomID` is the id of the
    /// view at the very end of the thread.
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
    /// rows above the reply box leave only a sliver of thread)
    @State private var room = true

    /// Within this many points of the end counts as at the bottom.
    private static let slack: CGFloat = 120

    func body(content: Content) -> some View {
        content
            .onScrollGeometryChange(for: Bool.self) { g in
                // the visible rect, not containerSize: on the iPhone the container leaves out the reply box
                // and tab bar under it, so at the very bottom the old sum said 267 pt to go
                let fromBottom = g.contentSize.height + g.contentInsets.bottom - g.visibleRect.maxY
                return fromBottom < Self.slack
            } action: { _, now in
                withAnimation(.snappy(duration: 0.2)) { state.scrolled(atBottom: now, newest: ids.last) }
            }
            .onChange(of: ids.last, initial: true) { _, newest in state.loaded(newest: newest) }
            .onScrollGeometryChange(for: Bool.self) { g in g.containerSize.height > 160 } action: { _, now in room = now }

            .overlay(alignment: .bottomTrailing) {
                if !state.atBottom && room {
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
                if unseen > 0 { Capsule().fill(Color.accentColor) } else { Capsule().fill(.regularMaterial) }
            }
            .overlay(Capsule().strokeBorder(.primary.opacity(unseen > 0 ? 0 : 0.12)))
            .shadow(color: .black.opacity(0.15), radius: 6, y: 2)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain).clickable()
        .help("Jump to the newest post")
        .accessibilityLabel(unseen > 0 ? "Jump to latest, \(unseen) new" : "Jump to latest")
        .accessibilityIdentifier("jump-to-latest")
    }
}
