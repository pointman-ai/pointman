import CryptoKit
import Foundation
import os

// MB-201 (experiment; latency epic MB-196): the screen cache survives a relaunch. ScreenCache keeps 30
// threads in memory, so after a relaunch or a force quit every thread was cold again. Now the threads
// (the newest 100 opened or fetched ahead), the inbox, Needs you and the channels' lists are also kept
// on this device, one folder per board and token, so a thread opened before shows at once and the
// load underneath brings what's new. It's the app's Caches folder: the system may clear it, and
// signing out does. Shared with the Mac.

struct DiskCache {
    let folder: URL
    static let keepThreads = 100

    /// This board's folder: its address and your token, hashed, so two boards (or two people on one
    /// device) never share a cache, and nothing secret is in the path.
    init?(api: API?) {
        guard let api, let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first else { return nil }
        let key = SHA256.hash(data: Data("\(api.baseURL.absoluteString)|\(api.token)".utf8))
            .prefix(8).map { String(format: "%02x", $0) }.joined()
        folder = caches.appending(path: "\(PairedBoard.folder())/boards/\(key)", directoryHint: .isDirectory)
    }

    func thread(_ id: Int) -> ThreadDetail? { read("threads/\(id).json") }
    func save(_ detail: ThreadDetail) { write(detail, "threads/\(detail.thread.id).json", keep: Self.keepThreads) }

    func inbox() -> InboxPage? { read("inbox.json") }
    func inbox(then done: @escaping @MainActor (InboxPage) -> Void) { later("inbox.json", done) }
    func save(inbox: InboxPage) { write(inbox, "inbox.json") }

    func needsYou() -> [NeedsYouItem]? { read("needs-you.json") }
    func save(needsYou: [NeedsYouItem]) { write(needsYou, "needs-you.json") }

    func needsRecords() -> [NeedRecord]? { read("needs-records.json") }
    func save(needsRecords: [NeedRecord]) { write(needsRecords, "needs-records.json") }

    /// Today's page and the inputs still to go (TodayStore)
    func today() -> KeptToday? { read("today-page.json") }
    func save(today: KeptToday) { write(today, "today-page.json") }

    func board() -> KeptBoard? { read("board.json") }
    func save(board: KeptBoard) { write(board, "board.json") }

    func config() -> AppConfig? { read("config.json") }
    func save(config: AppConfig) { write(config, "config.json") }

    /// Each channel's threads (JSON's keys are strings, so the ids go as text).
    func channels() -> [Int: [ForumThread]]? {
        guard let stored: [String: [ForumThread]] = read("channels.json") else { return nil }
        var out: [Int: [ForumThread]] = [:]
        for (k, v) in stored { if let id = Int(k) { out[id] = v } }
        return out
    }

    /// The same, read off the main thread: every channel's list is the biggest thing kept, and the first
    /// screen doesn't need it.
    func channels(then done: @escaping @MainActor ([Int: [ForumThread]]) -> Void) {
        later("channels.json") { (stored: [String: [ForumThread]]) in
            var out: [Int: [ForumThread]] = [:]
            for (k, v) in stored { if let id = Int(k) { out[id] = v } }
            done(out)
        }
    }

    func save(channels: [Int: [ForumThread]]) {
        var stored: [String: [ForumThread]] = [:]
        for (k, v) in channels { stored[String(k)] = v }
        write(stored, "channels.json")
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
    /// first frame doesn't need (iolaunch, thread 7376): nothing if it isn't there.
    private func later<T: Decodable>(_ name: String, _ done: @escaping @MainActor (T) -> Void) {
        Self.writes.async(qos: .userInitiated, flags: .enforceQoS) {
            guard let kept: T = read(name) else { return }
            Task { @MainActor in done(kept) }
        }
    }

    /// Encoded and written (atomically) off the main thread, one at a time in the order asked: every channel's
    /// list, or a long thread, is tens of ms of JSON, and encoding it on the main thread was a hitch with
    /// each change (iolaunch, thread 7376). A write overtaken by a newer one of the same file is skipped.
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

/// The channels, who's on the board and you, as last loaded (iolaunch, thread 7376): the Board's list,
/// the iPad's sidebar and the faces show at once after a relaunch, not "Loading…" until core answers.
struct KeptBoard: Codable, Equatable {
    let channels: [Channel]
    let members: [Member]
    let me: Member?
}
