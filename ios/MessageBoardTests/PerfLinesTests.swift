import XCTest
@testable import MessageBoard

/// What a notification's open and a channel read from disk log (MB-1125): the push's line ends with its screen's,
/// saying where its post was found, and a disk read says how its time split.
@MainActor
final class PerfLinesTests: XCTestCase {
    func testAPushEndsWithItsThreadsLineAndSaysWhereItsPostWasFound() {
        Timings.reset()
        var lines: [(name: String, detail: String)] = []
        let before = Perf.onEnd
        Perf.onEnd = { name, _, detail in lines.append((name, detail)) }
        defer { Perf.onEnd = before; Timings.reset() }

        Perf.start("push")
        Perf.pushing(from: "getpost", ends: "thread")
        Perf.start("channel")
        Perf.end("channel", "channel 3: 2 posts", from: "cache")          // its channel under it: not the end
        Perf.start("thread-9")
        Perf.end("thread-9", "thread 9: 4 posts", from: "cold", as: "thread")
        XCTAssertEqual(lines.map(\.name), ["channel", "thread", "push"])
        XCTAssertEqual(lines.last?.detail, "thread 9: 4 posts from cold")
        XCTAssertEqual(Timings.items.last?.from, "getpost")

        Perf.start("thread-9")                                              // the next open is nobody's push
        Perf.end("thread-9", "thread 9: 4 posts", from: "cold", as: "thread")
        XCTAssertEqual(lines.filter { $0.name == "push" }.count, 1)
    }

    func testAChannelReadFromDiskSaysItsReadAndDecodeTimes() throws {
        let disk = try XCTUnwrap(DiskCache(api: API(baseURL: URL(string: "https://perf-lines.invalid")!, token: "mb_perflines")))
        defer { try? FileManager.default.removeItem(at: disk.folder) }
        let file = disk.folder.appending(path: "flat/channels/7.json")
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        let channel = Channel(id: 7, kind: "channel", title: "Perf", createdAt: 1, lastPostAt: 1, joined: true)
        try JSONEncoder().encode(ChannelDetail(channel: channel, posts: [])).write(to: file)

        let (detail, took) = try XCTUnwrap(disk.timedChannel(7))
        XCTAssertEqual(detail.channel.id, 7)
        XCTAssertNotNil(took.wholeMatch(of: /read \d+ ms, decode \d+ ms, \d+ KB/), took)
        XCTAssertNil(disk.timedChannel(8))
    }
}
