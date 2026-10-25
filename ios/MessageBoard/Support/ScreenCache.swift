import Foundation

// Every action answers within 100 ms (ui-rules.md, rule 1), and from Bali a round trip to the board
// is about 220 ms: so a screen opens with what it showed last, at once, and refreshes underneath.
// The threads you're likely to open next (the newest unread ones in a channel, the ones your inbox
// points at) are fetched ahead, so even a first open is instant. Shared with the Mac.

extension AppModel {
    static let threadCacheLimit = 30

    /// Where an opening thread's posts come from, for its timing (MB-199): fetched ahead and not
    /// opened yet, kept from an earlier visit, or nothing yet.
    func openingFrom(_ id: Int) -> String {
        if threadCache[id] != nil { return prefetchedThreads.remove(id) != nil ? "prefetched" : "cache" }
        return cachedThread(id) != nil ? "disk" : "cold"
    }

    /// A thread as it was last shown: in memory, else from this device's disk cache (MB-201), which it
    /// then joins in memory.
    func cachedThread(_ id: Int) -> ThreadDetail? {
        if let kept = threadCache[id] { return kept }
        guard let kept = disk?.thread(id) else { return nil }
        keep(kept)
        return kept
    }

    /// Keep a thread as it was last loaded (the oldest go past the limit), on disk too.
    func remember(_ detail: ThreadDetail) {
        keep(detail)
        disk?.save(detail)
    }

    private func keep(_ detail: ThreadDetail) {
        let id = detail.thread.id
        threadCache[id] = detail
        threadCacheOrder.removeAll { $0 == id }
        threadCacheOrder.append(id)
        while threadCacheOrder.count > Self.threadCacheLimit {
            threadCache[threadCacheOrder.removeFirst()] = nil
        }
    }

    /// Fetch threads ahead (at most three at a time), skipping ones already up to date.
    func prefetch(threads: [(id: Int, lastPostAt: Double?)]) {
        guard let api else { return }
        let wanted = threads.filter { t in
            !prefetching.contains(t.id)
                && (threadCache[t.id].map { $0.posts.last?.createdAt ?? 0 < (t.lastPostAt ?? 0) } ?? true)
        }.prefix(3)
        for t in wanted {
            prefetching.insert(t.id)
            Task(priority: .utility) {
                defer { prefetching.remove(t.id) }
                if let detail = try? await api.threadScreen(t.id).detail {   // one request where core can (MB-313)
                    remember(detail)
                    prefetchedThreads.insert(t.id)      // its first open counts as "prefetched" (Perf)
                }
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
        let busiest = channels.filter { !$0.isDM && channelCache[$0.id] == nil }.sorted { $0.activity > $1.activity }.prefix(2)
        for c in busiest {
            Task(priority: .utility) {
                if channelCache[c.id] == nil, let page = try? await api.threads(in: c.id, archived: ArchivedLook.current.listed) {
                    channelCache[c.id] = page.threads                // as its list will ask: the open ones beside a fold (MB-638)
                }
            }
        }
    }
}
