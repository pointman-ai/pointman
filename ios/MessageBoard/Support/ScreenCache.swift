import Foundation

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
            if let i = try? await api.inbox() { inboxCache = i }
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
