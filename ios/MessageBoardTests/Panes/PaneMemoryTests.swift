import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// A pane draws at once from what its view showed last on this device, while core answers the open
/// (optimisation sprint, channel 6216: the rota pane showed a spinner ~2 s after each launch).
@MainActor
final class PaneMemoryTests: XCTestCase {
    final class Socket: CoreSocket {
        private var waiting: CheckedContinuation<Frame, Error>?
        private var queued: [Frame] = []
        func send(_ frame: Frame) {}
        func close() { waiting?.resume(throwing: CancellationError()); waiting = nil }
        func push(_ frame: Frame) {
            if let w = waiting { waiting = nil; w.resume(returning: frame) } else { queued.append(frame) }
        }
        func receive() async throws -> Frame {
            if !queued.isEmpty { return queued.removeFirst() }
            return try await withCheckedThrowingContinuation { waiting = $0 }
        }
    }

    static let accounts = PaneRequest(ext: "rota", open: "accounts", target: .object([:]), machine: "mac-m4")
    /// as the node sends them (blocks.proto's), and as they're drawn and kept (today's)
    static let typedRows: [[String: Any]] = [["name": "a1", "text": ["markdown": "acct 1: 42% of the week"]]]
    static let rows: [[String: Any]] = [["type": "text", "id": "a1", "markdown": "acct 1: 42% of the week"]]

    /// every test's socket, closed after it so its hub ends (else its retry goes on opening rota)
    private var sockets: [Socket] = []

    private func makeSocket() -> Socket {
        let s = Socket()
        sockets.append(s)
        return s
    }

    override func setUp() { PaneMemory.saveAfter = .milliseconds(10) }
    override func tearDown() {
        PaneMemory.saveAfter = .seconds(3)
        sockets.forEach { $0.close() }
        sockets = []
    }

    private func file() -> URL {
        FileManager.default.temporaryDirectory.appending(path: "pane-memory-\(UUID().uuidString)/panes.json")
    }

    func testAViewShowsWhatItShowedLastWhileItOpens() async throws {
        let socket = makeSocket()
        let memory = PaneMemory(file: nil)
        let hub = PaneHub(connect: { socket }, open: { r in
            PaneOpened(id: "pane_1", extension: r.ext, machine: r.machine, state: "opening", format: .blocks)
        }, memory: memory)
        XCTAssertNil(hub.preview(Self.accounts), "nothing shown here before")
        let slot = try await hub.open(Self.accounts)
        socket.push(PaneFrames.set("pane_1", seq: 1, blocks: Self.typedRows))
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(hub.session(slot)?.content, PaneJSON.value(Self.rows), "drawn as today's blocks")

        let seen = try XCTUnwrap(hub.preview(Self.accounts))
        XCTAssertEqual(seen.content, hub.session(slot)?.content, "the node's content, as it last came")
        XCTAssertEqual(seen.format, .blocks)
        XCTAssertFalse(seen.phase.takesInput, "inputs wait for the node's own pane")
        XCTAssertTrue(hub.preview(Self.accounts) === seen, "one preview per view, not one per draw")
    }

    func testAViewIsTheSameWhateverThePersonLooksAt() {
        var looking = Self.accounts
        looking.context = PaneContext(channel: "thr_6216")
        XCTAssertEqual(PaneMemory.key(looking), PaneMemory.key(Self.accounts))
        var elsewhere = Self.accounts
        elsewhere.machine = "nixos"
        XCTAssertNotEqual(PaneMemory.key(elsewhere), PaneMemory.key(Self.accounts), "another machine's accounts")
    }

    func testItsKeptBetweenLaunches() async throws {
        let url = file()
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        let opened = PaneOpened(id: "pane_7", extension: "rota", open: "accounts", machine: "mac-m4", state: "open", format: .blocks,
                                title: "Accounts", snapshot: .init(format: .blocks, blocks: PaneJSON.value(Self.rows)))
        let first = PaneMemory(file: url)                            // this launch's, as the hub holds it
        first.keep(PaneSession(opened, request: Self.accounts, link: nil))
        try await Task.sleep(for: .milliseconds(300))
        withExtendedLifetime(first) {}
        let next = try XCTUnwrap(PaneMemory(file: url).preview(Self.accounts), "read back at the next launch")
        XCTAssertEqual(next.title, "Accounts")
        XCTAssertEqual(next.content, PaneJSON.value(Self.rows))
    }

    func testPagesArentKept() {
        let memory = PaneMemory(file: nil)
        let page = PaneRequest(ext: "spacesheep", open: "page", target: .object([:]))
        let opened = PaneOpened(id: "pane_9", extension: "spacesheep", state: "open", format: .page)
        memory.keep(PaneSession(opened, request: page, link: nil))
        XCTAssertNil(memory.preview(page), "a page's files are its node's alone")
    }
}
