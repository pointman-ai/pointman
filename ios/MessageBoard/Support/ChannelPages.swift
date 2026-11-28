import SwiftUI

// A channel opens on its newest 50 posts, and earlier ones load as you scroll up (MB-200; cairn's plan,
// channel 1018 [2968]). Core serves a channel's posts newest first (…/posts?order=newest), with a cursor
// that pages back, so a long channel shows after one round trip instead of after every page. A screen
// keeps what it has loaded: each reload asks only for the newest page and puts it after the earlier
// posts already there. Shared with the Mac.

enum ChannelPages {
    /// Posts a channel opens on.
    static let first = 50
    /// Posts each scroll up brings in.
    static let more = 50
    /// Posts a page when paging back to reach a post (one you were sent to, the first unread, the whole
    /// of a task card's channel): fewer round trips.
    static let reach = 200

    /// Posts and the cursor for the ones before them (nil: they start at the channel's first post).
    struct Page: Equatable {
        var posts: [Message]
        var earlier: String?
    }

    /// What's loaded, with a fresh newest page: the earlier posts kept, then the page as core has it
    /// now (edits, reactions, deletions). A page that is the whole channel replaces everything; one
    /// that doesn't meet what's loaded (more new posts than a page since) starts again from it.
    ///
    /// `knownBefore`, the newest post loaded when the reload was asked for: posts after it and after the
    /// page came while core was answering (sent from here, arrived on events), so they stay. A reload
    /// that ended after your post went out dropped it until the next one (channel 1018 [3280]).
    static func merged(_ loaded: Page, newest page: Page, knownBefore: Int? = nil) -> Page {
        let since = max(page.posts.last?.id ?? 0, knownBefore ?? .max)
        let arrived = loaded.posts.filter { $0.id > since }
        guard page.earlier != nil, let start = page.posts.first?.id,
              loaded.posts.contains(where: { $0.id >= start }) else { return Page(posts: page.posts + arrived, earlier: page.earlier) }
        return Page(posts: loaded.posts.filter { $0.id < start } + page.posts + arrived, earlier: loaded.earlier)
    }

    /// An earlier page put before what's loaded.
    static func prepended(_ older: Page, to loaded: [Message]) -> Page {
        let known = Set(loaded.map(\.id))
        return Page(posts: older.posts.filter { !known.contains($0.id) } + loaded, earlier: older.earlier)
    }

    /// What's loaded with the posts after the newest one core gave last (a new post's reload): new
    /// ones in, and ones already there (sent from here, arrived on events) as core has them now.
    static func appended(_ newer: [Message], to loaded: [Message]) -> [Message] {
        var fresh: [Int: Message] = [:]
        for m in newer { fresh[m.id] = m }
        var out = loaded.map { fresh.removeValue(forKey: $0.id) ?? $0 }
        out += newer.filter { fresh[$0.id] != nil }
        return out.sorted { $0.id < $1.id }
    }

    /// Posts as events left them, in place: edited or reacted to (each as it is now) and deleted. Nil when none of them is loaded.
    static func changed(_ posts: [Message], edited: [Message], removed: Set<Int>) -> [Message]? {
        var out = posts
        var any = false
        for e in edited {
            guard let i = out.firstIndex(where: { $0.id == e.id }) else { continue }
            if e != out[i] { out[i] = e; any = true }
        }
        let before = out.count
        out.removeAll { removed.contains($0.id) }
        return any || out.count != before ? out : nil
    }

    /// Whether to page back before showing: a post that must show isn't loaded yet (the one you were
    /// sent to, or the first you haven't read), or the screen shows the whole channel (a task card's).
    static func needsEarlier(_ loaded: Page, focus: Int?, unread: Int, me: Int?, whole: Bool = false) -> Bool {
        guard loaded.earlier != nil else { return false }
        if whole { return true }
        if let focus, (loaded.posts.first?.id ?? .max) > focus { return true }
        return unread > 0 && ReadPlace.firstUnread(in: loaded.posts, unread: unread, me: me) == nil
    }
}

/// Where a channel's scroll view is, kept outside SwiftUI's state so scrolling doesn't redraw the channel
/// (as GanttScroll), and where it was as earlier posts went in above. The scroll view keeps its offset
/// from the top while its content grows, so the posts on screen would jump: it's moved down by what
/// went in, and they stay put. It can't be moved while you drag it or it glides, so posts wait for it
/// to stop (as they wait for nothing else: a page comes in a moment before you'd reach it).
final class ChannelScroll {
    struct Seen: Equatable {
        /// the content's y at the top of the view, below its bars (where ScrollPosition scrolls to)
        var top: CGFloat = 0
        var height: CGFloat = 0
    }
    var seen = Seen()
    /// where it was as earlier posts went in, until the content has grown
    var prepending: Seen?
    /// you're dragging it or it's still gliding
    var moving = false

    /// Earlier posts are going in above.
    func prepend() { prepending = seen }

    /// The bottom of the posts is on screen (the visit's read to the end, Support/Engagements.swift), `fromEnd` points
    /// above the end of the scroll view's content, below its bars: within `margin`, what's after the last post (the
    /// channel's 9 pt, MB-994; none on a task with no comments yet, MB-996).
    static func endShown(fromEnd: CGFloat, margin: CGFloat = 9) -> Bool { fromEnd <= margin + 0.5 }

    /// The scroll view moved or its content changed size: where to scroll to, once earlier posts have
    /// gone in (as far down as they take).
    func moved(to now: Seen) -> CGFloat? {
        seen = now
        guard let from = prepending, now.height != from.height else { return nil }
        prepending = nil
        return from.top + now.height - from.height
    }

    /// Waits a moment at a time until `done` (the scroll view stopped, or earlier posts moved it), while the
    /// channel is `shown`: off screen its scroll view says nothing more, and a wait left going there (you went
    /// back as earlier posts came) went round 20 times a second for as long as the app ran (iobugs, channel
    /// 7376). False if it went off screen first.
    @MainActor static func wait(until done: () -> Bool, while shown: () -> Bool) async -> Bool {
        while !done() {
            guard shown(), !Task.isCancelled else { return false }
            try? await Task.sleep(for: .milliseconds(50))
        }
        return true
    }
}

extension API {
    /// `loaded` with earlier pages put before it, as long as `ThreadPages.needsEarlier` says so.
    func reachBack(in channel: Channel, _ loaded: ChannelPages.Page, focus: Int?, unread: Int, me: Int?,
                   whole: Bool = false) async throws -> ChannelPages.Page {
        var page = loaded
        while ChannelPages.needsEarlier(page, focus: focus, unread: unread, me: me, whole: whole), let cursor = page.earlier {
            page = ChannelPages.prepended(try await earlierPosts(in: channel, before: cursor, limit: ChannelPages.reach), to: page.posts)
        }
        return page
    }
}

/// Above a channel's earliest loaded post while there are earlier ones: a spinner while they come, else
/// a button that asks for them (after a failed fetch, or where scrolling didn't).
struct EarlierPostsRow: View {
    let loading: Bool
    let action: () -> Void

    var body: some View {
        Group {
            if loading {
                MarkLoader().controlSize(.small)
                    .accessibilityLabel("Loading earlier posts")
            } else {
                Button(action: action) { Label("Show earlier posts", systemImage: "arrow.up") }
                    .font(.footnote.weight(.semibold)).foregroundStyle(Tone.new)
                    .buttonStyle(.plain).clickable()
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 10)
        .accessibilityIdentifier("earlier-posts")
    }
}

/// A channel's agents at work, kept current from run events (AppModel.liveRuns): a run that changed and
/// is still going (running or stopping, as core counts them) is put in or brought up to date, and one
/// that ended goes. Only what changed since the last event is applied, so an event from before the
/// channel loaded doesn't bring back a run its load already saw end.
enum LiveRuns {
    static func changed(_ old: [AgentRun]?, _ new: [AgentRun]?) -> [AgentRun] {
        (new ?? []).filter { run in !(old ?? []).contains(run) }
    }

    static func merged(_ runs: [AgentRun], with news: [AgentRun]) -> [AgentRun] {
        var out = runs
        for run in news {
            out.removeAll { $0.id == run.id }
            if ["running", "cancelling"].contains(run.status) { out.append(run) }
        }
        return out.sorted { $0.startedAt < $1.startedAt }
    }
}
