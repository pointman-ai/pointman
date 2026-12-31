import Foundation
import Network
import os
import UIKit

// Every action answers within 100 ms (ui-rules.md, rule 1), and from Bali a round trip to the board
// is about 220 ms: so a screen opens with what it showed last, at once, and refreshes underneath.
// The channels you're likely to open next (the newest unread ones, the ones your inbox
// points at) are fetched ahead, so even a first open is instant. Shared with the Mac.

extension AppModel {
    static let channelCacheLimit = 30
    static let prefetchAtOnce = 3
    /// the channels in a list's view fetched ahead: its newest, not only the unread (prefetch)
    static let prefetchInView = 12

    /// Where an opening channel's posts come from, for its timing (MB-199): fetched ahead and not
    /// opened yet, kept from an earlier visit, or nothing yet.
    func openingFrom(_ id: Int) -> String {
        if channelCache[id] != nil { return prefetchedChannels.remove(id) != nil ? "prefetched" : "cache" }
        return cachedChannel(id) != nil ? "disk" : "cold"
    }

    /// A channel as it was last shown: in memory, else from this device's disk cache (MB-201), which it
    /// then joins in memory.
    func cachedChannel(_ id: Int) -> ChannelDetail? {
        if let kept = channelCache[id] { return kept }
        guard let (kept, took) = disk?.timedChannel(id) else { return nil }
        diskRead = took
        keep(kept)
        return kept
    }

    /// Keep a channel as it was last loaded (the oldest go past the limit), on disk too.
    func remember(_ detail: ChannelDetail) {
        filesAhead(detail.posts)
        keep(detail)
        disk?.save(detail)
    }

    private func keep(_ detail: ChannelDetail) {
        let id = detail.channel.id
        channelCache[id] = detail
        channelCacheOrder.removeAll { $0 == id }
        channelCacheOrder.append(id)
        while channelCacheOrder.count > Self.channelCacheLimit {
            channelCache[channelCacheOrder.removeFirst()] = nil
        }
    }

    /// Fetch channels ahead, a few at a time at low priority (never ahead of a click: an open is a normal-priority
    /// task), skipping ones already up to date. Asked again, it replaces the line of those still waiting, so
    /// the list in view is the one fetched; channels fetched this session are only fetched again once the
    /// list says they have a newer post (MB-729: a read channel you hadn't opened was cold, and its open waited on core).
    func prefetch(channels: [(id: Int, lastPostAt: Double?)]) {
        prefetchLine = channels.filter { t in
            !prefetching.contains(t.id) && (channelCache[t.id].map { $0.posts.last?.createdAt ?? 0 < (t.lastPostAt ?? 0) }
                                            ?? !prefetchTried.contains(t.id))
        }
        pumpPrefetch()
    }

    private func pumpPrefetch() {
        guard let api else { prefetchLine = []; return }
        while prefetching.count < Self.prefetchAtOnce, !prefetchLine.isEmpty {
            let t = prefetchLine.removeFirst()
            guard !prefetching.contains(t.id) else { continue }
            prefetching.insert(t.id)
            Task(priority: .utility) {
                if let detail = try? await api.channelScreen(t.id).detail {   // one request where core can (MB-313)
                    prefetchTried.insert(t.id)      // only once it came: a failed fetch is asked again by the next list
                    // the page the open itself kept is newer than a fetch that was already on its way
                    if let own = channelCache[t.id], own.posts.last?.id ?? 0 >= detail.posts.last?.id ?? 0 {} else {
                        remember(detail)
                        prefetchedChannels.insert(t.id)      // its first open counts as "prefetched" (Perf)
                    }
                }
                prefetching.remove(t.id)
                pumpPrefetch()
            }
        }
    }
}

extension AppModel {
    /// The inbox ahead (after launch, and when it changes), so even its first open is instant. Needs you's list comes
    /// with its count (keepNeedsYou), and your channels with the launch.
    func prefetchLists(inboxChanged: Bool) {
        guard let api, inboxCache == nil || inboxChanged else { return }
        Task(priority: .utility) {
            if let i = try? await api.inbox() { inboxCache = i; warmThreads() }
        }
    }
}

// MB-1125: a thread opens with what it showed last, as a channel does. Its copy is in memory (the newest 40) and on
// disk; the root alone, from its channel, while there's none; and it's never kept past its channel.
extension AppModel {
    static let heldThreadsLimit = 40

    /// A thread as it was last shown, in memory.
    func heldThread(_ root: Int) -> KeptThread? { heldThreads[root] }

    /// Keep a thread as it was last shown, on disk too: only one with its root, in a channel you're in.
    func hold(_ posts: [Message], channel: Int, root: Int) {
        guard posts.first?.id == root, channels.isEmpty || channels.contains(where: { $0.id == channel }) else { return }
        let t = KeptThread(channel: channel, root: root, posts: posts)
        guard heldThreads[root] != t else { return }
        filesAhead(posts)
        keepHeld(t)
        disk?.save(t)
    }

    /// From disk, off the main thread, joining memory: only while its channel is one you're in.
    func diskThread(_ root: Int, channel: Int, _ done: @escaping @MainActor (KeptThread?) -> Void) {
        guard let disk else { return done(nil) }
        disk.thread(root, channel: channel) { [weak self] kept in
            guard let self, let kept, kept.root == root,
                  self.channels.isEmpty || self.channels.contains(where: { $0.id == channel }) else { return done(nil) }
            self.keepHeld(kept)
            done(kept)
        }
    }

    private func keepHeld(_ t: KeptThread) {
        heldThreads[t.root] = t
        heldThreadOrder.removeAll { $0 == t.root }
        heldThreadOrder.append(t.root)
        while heldThreadOrder.count > Self.heldThreadsLimit { heldThreads[heldThreadOrder.removeFirst()] = nil }
    }

    /// A post edited or deleted in a channel: its held threads change too, so the next open doesn't show the old one.
    func heldChanged(channel: Int, edited: Message? = nil, removed: Int? = nil) {
        for (root, t) in heldThreads where t.channel == channel {
            if removed == root { heldThreads[root] = nil; heldThreadOrder.removeAll { $0 == root }; continue }
            if let changed = ChannelPages.changed(t.posts, edited: edited.map { [$0] } ?? [], removed: removed.map { [$0] } ?? []) {
                heldThreads[root]?.posts = changed
            }
        }
    }

    /// A channel you left or can't see now: what this device kept of it, its threads too, goes.
    func forgetKept(channel: Int) {
        channelCache[channel] = nil
        channelCacheOrder.removeAll { $0 == channel }
        for (root, t) in heldThreads where t.channel == channel { heldThreads[root] = nil; heldThreadOrder.removeAll { $0 == root } }
        disk?.forget(channel: channel)
    }

    /// A thread's read as it lands, with the edits and deletions events brought while it was on its way: the read may
    /// have left before them (MB-1125).
    static func landed(_ got: [Message], edited: [Message]?, removed: Set<Int>?) -> [Message] {
        ChannelPages.changed(got, edited: edited ?? [], removed: removed ?? []) ?? got
    }
}

/// A thread to read ahead: A, a post of your inbox or Needs you in it; B, someone's reply in a channel you had on screen.
struct WarmThread: Equatable {
    let root: Int
    let channel: Int
    let why: String
}

/// Whether threads may be read ahead now: the app in front, not in Low Power Mode, and not in Low Data Mode. Cellular
/// alone doesn't stop it: a warm read is a thread's posts gzipped, about 3 KB for a typical thread and 13 KB at p90
/// (threads with a reply in 7 days, 16 Dec), so 30 an hour is under 0.5 MB, at most about 1.7 MB if every one were a
/// p99 thread. Tests set `allows`.
enum WarmGate {
    @MainActor static var allows: () -> Bool = {
        _ = monitor
        return UIApplication.shared.applicationState == .active && !ProcessInfo.processInfo.isLowPowerModeEnabled
            && !lowData.withLock { $0 }
    }
    /// Not on cellular or someone's hotspot: a new post's documents may come ahead whole, not only its pictures.
    @MainActor static var wholeFiles: () -> Bool = { _ = monitor; return !metered.withLock { $0 } }
    private static let metered = OSAllocatedUnfairLock(initialState: true)      // until the network says
    private static let lowData = OSAllocatedUnfairLock(initialState: false)
    private static let monitor: NWPathMonitor = {
        let m = NWPathMonitor()
        m.pathUpdateHandler = { path in
            lowData.withLock { $0 = path.isConstrained }
            metered.withLock { $0 = path.isExpensive }
        }
        m.start(queue: DispatchQueue(label: "ai.aurelio.messageboard.warm-gate", qos: .utility))
        return m
    }()
}

// MB-1125: threads read ahead, so their first open is from memory too. A (inbox, Needs you) before B; one read at a
// time, at most 6 a minute and 30 an hour; only in front (WarmGate), never in the background. A read ahead never marks
// anything read: it's the same posts read as an open's, without the read mark an open sends.
extension AppModel {
    static let warmPerMinute = 6
    static let warmPerHour = 30

    /// A: the threads your inbox and Needs you point into, newest first, unless held already.
    func warmThreads() {
        let posts = (inboxCache?.items.map(\.message) ?? []) + (needsYouCache?.map(\.message) ?? [])
        for m in posts.sorted(by: { $0.createdAt > $1.createdAt }) {
            if let root = m.inThread { queueWarm(WarmThread(root: root, channel: m.channelId, why: "A")) }
        }
        pumpWarm()
    }

    /// Someone's reply: into its held copy at once; else, in a channel you had on screen in the last day, read ahead (B).
    func warmReply(_ m: Message, root: Int, channel: Int) {
        if var t = heldThreads[root] {
            if let merged = Replies.merged(t.posts, with: [m]) { t.posts = merged; heldThreads[root] = t; disk?.save(t) }
            return
        }
        guard let shown = channelShownAt[channel], Date().timeIntervalSince(shown) < 86_400 else { return }
        queueWarm(WarmThread(root: root, channel: channel, why: "B"))
        pumpWarm()
    }

    private func queueWarm(_ w: WarmThread) {
        guard heldThreads[w.root] == nil, !warmLine.contains(where: { $0.root == w.root }) else { return }
        if w.why == "A", let b = warmLine.firstIndex(where: { $0.why == "B" }) { warmLine.insert(w, at: b) } else { warmLine.append(w) }
        if warmLine.count > Self.heldThreadsLimit { warmLine.removeLast(warmLine.count - Self.heldThreadsLimit) }
    }

    /// The next read ahead, within its caps; past them, again once they allow. Logs "MARK warm read thread <root> (A|B)".
    func pumpWarm() {
        guard !warming, let api, let next = warmLine.first, WarmGate.allows() else { return }
        let now = Date()
        warmReads.removeAll { now.timeIntervalSince($0) >= 3600 }
        let minute = warmReads.filter { now.timeIntervalSince($0) < 60 }
        guard warmReads.count < Self.warmPerHour, minute.count < Self.warmPerMinute else {
            let free = (warmReads.count < Self.warmPerHour ? minute.first.map { $0.addingTimeInterval(60) } : warmReads.first.map { $0.addingTimeInterval(3600) }) ?? now
            guard !warmWaits else { return }
            warmWaits = true
            Task { [weak self] in
                try? await Task.sleep(for: .seconds(max(1, free.timeIntervalSince(now))))
                self?.warmWaits = false
                self?.pumpWarm()
            }
            return
        }
        warmLine.removeFirst()
        guard heldThreads[next.root] == nil else { return pumpWarm() }
        warming = true
        warmReads.append(now)
        Task(priority: .utility) { [weak self] in
            do {
                let got = try await api.thread(next.root)
                guard let self else { return }
                let landed = Self.landed(got, edited: edited[next.channel], removed: removed[next.channel])
                hold(landed, channel: next.channel, root: next.root)
                if heldThreads[next.root] != nil { warmedRoots.insert(next.root) }
                Perf.mark("warm read thread \(next.root) (\(next.why)): \(landed.count) posts")
            } catch {
                Perf.mark("warm read thread \(next.root) (\(next.why)) failed: \(LoadFailure(error).message)")
            }
            self?.warming = false
            self?.pumpWarm()
        }
    }
}

// MB-1245: a new post's pictures and files are on this device before you open them. Older posts' wait to be opened.
extension AppModel {
    /// How old a post may be for its files to count as new, and the largest document fetched whole.
    static let newFor: TimeInterval = 86_400
    static let mostAhead = 10_000_000

    /// Someone's post, just in: its files, asked of core when its event doesn't say what they are.
    func filesAhead(arrived m: Message) {
        guard m.attachmentCount > 0, aheadAllowed else { return }
        guard m.attachments.count < m.attachmentCount, let api else { return filesAhead([m]) }
        Task(priority: .utility) { if let whole = try? await api.message(m.id) { filesAhead([whole]) } }
    }

    func filesAhead(_ posts: [Message]) {
        guard let api, aheadAllowed else { return }
        let files = Self.newFiles(posts, whole: WarmGate.wholeFiles())
        guard !files.isEmpty else { return }
        let line = files.map { ($0.0, $0.1 == nil ? api.media($0.0) : api.url($0.0.url), $0.1) }
        Task {
            await MediaCache.shared.ahead(line) { [weak self] in
                (self?.aheadAllowed ?? WarmGate.allows(), WarmGate.wholeFiles())
            }
        }
    }

    /// As threads are read ahead (WarmGate), and never during a call.
    private var aheadAllowed: Bool { calls.mine == nil && WarmGate.allows() }

    /// What to fetch for the posts that are new, the newest first: each file's tile, then what opening it shows (a
    /// picture at the screen's size; with `whole`, a small document as it is). A video or a sound: only its tile.
    static func newFiles(_ posts: [Message], whole: Bool, now: Double = Date().timeIntervalSince1970) -> [(FileRef, CGFloat?)] {
        posts.filter { now - $0.createdAt < newFor }.sorted { $0.id > $1.id }.flatMap { m in
            m.attachments.compactMap(\.version).flatMap { v -> [(FileRef, CGFloat?)] in
                let picture = v.pictureFile
                var out: [(FileRef, CGFloat?)] = []
                if let tile = v.file("waveform") ?? v.thumb, tile.sha256 != picture?.sha256 {
                    out.append((tile, m.attachments.count == 1 ? 900 : 400))
                }
                if let picture {
                    out.append((picture, AssetDetailView.imagePixels))
                } else if whole, v.videoFile == nil, v.audioFile == nil, let doc = v.file("document") ?? v.pdf ?? v.original,
                          let size = doc.size, (1...mostAhead).contains(size) {
                    out.append((doc, nil))
                }
                return out
            }
        }
    }
}
