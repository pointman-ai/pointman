import Foundation

// Every action answers within 100 ms (ui-rules.md, rule 1), and from Bali a round trip to the board
// is about 220 ms: so a screen opens with what it showed last, at once, and refreshes underneath.
// The threads you're likely to open next (the newest unread ones in a channel, the ones your inbox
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
        guard let kept = disk?.channel(id) else { return nil }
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
    /// The inbox and the two busiest channels ahead (after launch, and when the inbox changes), so even
    /// their first open is instant. Needs you's list comes with its count (keepNeedsYou).
    func prefetchLists(inboxChanged: Bool) {
        guard let api else { return }
        if inboxCache == nil || inboxChanged {
            Task(priority: .utility) {
                if let i = try? await api.inbox() { inboxCache = i }
            }
        }
        let busiest = oldChannels.filter { !$0.isDM && oldChannelCache[$0.id] == nil }.sorted { $0.activity > $1.activity }.prefix(2)
        for c in busiest {
            Task(priority: .utility) {
                if oldChannelCache[c.id] == nil, let page = try? await api.channels(in: c.id, archived: ArchivedLook.current.listed) {
                    oldChannelCache[c.id] = page.channels                // as its list will ask: the open ones beside a fold (MB-638)
                }
            }
        }
    }
}
