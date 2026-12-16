import CryptoKit
import Foundation
import os

// MB-201 (experiment; latency epic MB-196): the screen cache survives a relaunch. ScreenCache keeps 30
// channels in memory, so after a relaunch or a force quit every channel was cold again. Now the channels
// (the newest 100 opened or fetched ahead), the inbox, Needs you and your channels are also kept
// on this device, one folder per board and token, so a channel opened before shows at once and the
// load underneath brings what's new. It's the app's Caches folder: the system may clear it, and
// signing out does. Shared with the Mac.

// What the flatter board's shape changed is kept under flat/, beside what an app from before it keeps (threads/, inbox.json
// …), which is left as it is: going back to that app opens on its own (loupe, channel 2800 [77145]). Today's page, with its
// inputs still to go, and your settings have the same shape in both and stay one file.

/// A thread's posts, the root first, as it was last shown (ThreadCopies.swift).
struct KeptThread: Codable, Equatable {
    let channel: Int
    let root: Int
    var posts: [Message]
}

struct DiskCache {
    let folder: URL
    static let keepChannels = 100

    /// This board's folder: its address and your token, hashed, so two boards (or two people on one
    /// device) never share a cache, and nothing secret is in the path.
    init?(api: API?) {
        guard let api, let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first else { return nil }
        let key = SHA256.hash(data: Data("\(api.baseURL.absoluteString)|\(api.token)".utf8))
            .prefix(8).map { String(format: "%02x", $0) }.joined()
        folder = caches.appending(path: "\(PairedBoard.folder())/boards/\(key)", directoryHint: .isDirectory)
    }

    func channel(_ id: Int) -> ChannelDetail? { timedChannel(id)?.detail }

    /// A channel, its read and its decode timed for its open's line (MB-1125: a disk open took 214 ms at the median and a
    /// held one 1 ms): "read <ms> ms, decode <ms> ms, <KB> KB".
    func timedChannel(_ id: Int) -> (detail: ChannelDetail, took: String)? {
        let start = DispatchTime.now().uptimeNanoseconds
        guard let data = try? Data(contentsOf: folder.appending(path: "flat/channels/\(id).json")) else { return nil }
        let read = DispatchTime.now().uptimeNanoseconds
        guard let detail = try? JSONDecoder().decode(ChannelDetail.self, from: data) else { return nil }
        let decoded = DispatchTime.now().uptimeNanoseconds
        return (detail, "read \((read - start) / 1_000_000) ms, decode \((decoded - read) / 1_000_000) ms, \(data.count / 1024) KB")
    }
    func save(_ detail: ChannelDetail) { write(detail, "flat/channels/\(detail.channel.id).json", keep: Self.keepChannels) }

    func inbox() -> InboxPage? { read("flat/inbox.json") }
    func inbox(then done: @escaping @MainActor (InboxPage) -> Void) { later("flat/inbox.json", done) }
    func save(inbox: InboxPage) { write(inbox, "flat/inbox.json") }

    func needsYou() -> [NeedsYouItem]? { read("flat/needs-you.json") }
    func save(needsYou: [NeedsYouItem]) { write(needsYou, "flat/needs-you.json") }

    func needsRecords() -> [NeedRecord]? { read("flat/needs-records.json") }
    func save(needsRecords: [NeedRecord]) { write(needsRecords, "flat/needs-records.json") }

    /// Today's page and the inputs still to go (TodayStore)
    func today() -> KeptToday? { read("today-page.json") }
    func save(today: KeptToday) { write(today, "today-page.json") }

    /// the threads you follow (FollowedThreads)
    func follows() -> [ThreadFollow]? { read("flat/follows.json") }
    func save(follows: [ThreadFollow]) { write(follows, "flat/follows.json") }

    func board() -> KeptBoard? { read("flat/board.json") }
    func save(board: KeptBoard) { write(board, "flat/board.json") }

    func config() -> AppConfig? { read("config.json") }
    func save(config: AppConfig) { write(config, "config.json") }

    static let keepThreads = 200

    /// A thread as it was last shown (MB-1125), read off the main thread: nothing if it isn't kept. Its file is
    /// named for its channel, so the channel's going takes it too (forget).
    func thread(_ root: Int, channel: Int, _ done: @escaping @MainActor (KeptThread?) -> Void) {
        let name = Self.threadFile(root, channel: channel)
        Self.writes.async(qos: .userInitiated, flags: .enforceQoS) {
            let kept: KeptThread? = read(name)
            Task { @MainActor in done(kept) }
        }
    }
    func save(_ thread: KeptThread) { write(thread, Self.threadFile(thread.root, channel: thread.channel), keep: Self.keepThreads) }
    static func threadFile(_ root: Int, channel: Int) -> String { "flat/threads/\(channel)-\(root).json" }

    /// A channel you left or can't see now: its file and its threads' go, after any writes still on their way.
    func forget(channel: Int) {
        let folder = folder
        Self.writes.async {
            let fm = FileManager.default
            try? fm.removeItem(at: folder.appending(path: "flat/channels/\(channel).json"))
            let threads = folder.appending(path: "flat/threads", directoryHint: .isDirectory)
            for f in (try? fm.contentsOfDirectory(atPath: threads.path)) ?? [] where f.hasPrefix("\(channel)-") {
                try? fm.removeItem(at: threads.appending(path: f))
            }
        }
    }

    /// Everything kept for this board (signing out), after any writes still on their way.
    func clear() {
        let folder = folder
        Self.writes.async { try? FileManager.default.removeItem(at: folder) }
    }

    private func read<T: Decodable>(_ name: String) -> T? {
        guard let data = try? Data(contentsOf: folder.appending(path: name)) else { return nil }
        return try? JSONDecoder().decode(T.self, from: data)
    }

    /// A file read and decoded off the main thread, after the writes already asked for, for what a launch's
    /// first frame doesn't need (iolaunch, channel 7376): nothing if it isn't there.
    private func later<T: Decodable>(_ name: String, _ done: @escaping @MainActor (T) -> Void) {
        Self.writes.async(qos: .userInitiated, flags: .enforceQoS) {
            guard let kept: T = read(name) else { return }
            Task { @MainActor in done(kept) }
        }
    }

    /// Encoded and written (atomically) off the main thread, one at a time in the order asked: your
    /// channels, or a long one, are tens of ms of JSON, and encoding it on the main thread was a hitch with
    /// each change (iolaunch, channel 7376). A write overtaken by a newer one of the same file is skipped.
    /// With `keep`, the folder keeps only the newest that many files.
    private func write<T: Encodable>(_ value: T, _ name: String, keep: Int? = nil) {
        let url = folder.appending(path: name)
        let ticket = Self.latest.withLock { latest in
            latest[url, default: 0] += 1
            return latest[url]!
        }
        Self.writes.async {
            guard Self.latest.withLock({ $0[url] == ticket }) else { return }      // a newer one follows
            if let data = try? JSONEncoder().encode(value) {
                let dir = url.deletingLastPathComponent()
                try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                try? data.write(to: url, options: [.atomic])
                if let keep { DiskCache.prune(dir, keep: keep) }
            }
            Self.latest.withLock { if $0[url] == ticket { $0[url] = nil } }
        }
    }

    private static let writes = DispatchQueue(label: "ai.aurelio.messageboard.disk-cache", qos: .utility)
    /// each file's newest write asked for, while one is on its way
    private static let latest = OSAllocatedUnfairLock(initialState: [URL: Int]())

    /// The newest `keep` files in a folder stay; the rest go.
    static func prune(_ dir: URL, keep: Int) {
        let fm = FileManager.default
        guard let files = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentModificationDateKey]),
              files.count > keep else { return }
        func date(_ u: URL) -> Date { (try? u.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast }
        for old in files.sorted(by: { date($0) > date($1) }).dropFirst(keep) { try? fm.removeItem(at: old) }
    }
}

/// Your channels and groups, who's on the board and you, as last loaded (iolaunch, thread 7376): the Board's list,
/// the iPad's sidebar and the faces show at once after a relaunch, not "Loading…" until core answers.
struct KeptBoard: Codable, Equatable {
    let channels: [Channel]
    let groups: [ChannelGroup]
    let members: [Member]
    let me: Member?
}
