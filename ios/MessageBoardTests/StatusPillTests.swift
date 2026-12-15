import SwiftUI
import XCTest
@testable import MessageBoard

/// A channel's status lines fold into one pill above the reply box (MB-629; James, channel 649 [20276]: "when multiple agent
/// actions / stuck / etc are in a single channel they all pile up making it hard to read"): counted by kind, most urgent
/// first; a tap opens their rows, which stay open until the set of lines changes; one line is its row, with no pill.
@MainActor
final class StatusPillTests: XCTestCase {
    private let now = Date().timeIntervalSince1970

    private func run(_ id: Int, _ handle: String, _ activity: String = "Running the tests") -> AgentRun {
        AgentRun(id: id, handle: handle, name: handle.capitalized, channelId: 649, triggerMessageId: nil,
                 status: "running", sessionId: nil, startedAt: now - Double(id) * 7 * 60, finishedAt: nil, costUsd: nil,
                 error: nil, summary: nil, activity: activity, steps: 10 + id * 3)
    }

    private func line(_ handle: String, _ state: String, run: Int? = nil, waitingOn: [String] = [], late: Double = 0,
                      ago: Double = 600) -> StatusLine {
        StatusLine(handle: handle, name: handle.capitalized, state: state, doing: run == nil ? nil : "Running the tests",
                   since: now - ago, lastActiveAt: state == "quiet" ? now - 25 * 60 : nil,
                   waitingOn: waitingOn.map(\.capitalized), waitingOnHandles: waitingOn,
                   expectBy: state == "overdue" ? now - late : nil, run: run,
                   post: state == "waiting" || state == "overdue" ? 20276 : nil)   // core cites the post that set it (MB-1124)
    }

    /// James's channel as his screenshot had it: two late, two waiting, six at work, one of them gone quiet
    private var lines: [StatusLine] {
        [line("typesinbox", "overdue", late: 353 * 60), line("typesjobsext", "overdue", late: 106 * 60),
         line("loupe", "waiting", waitingOn: ["typesapps"]), line("shipwright", "waiting", waitingOn: ["typesstream", "typesjobs"]),
         line("typesappsproj", "quiet", run: 3)]
    }
    private var runs: [AgentRun] {
        [run(1, "pmcli"), run(2, "typesapps"), run(3, "typesappsproj"), run(4, "typesstream"), run(5, "typesjobs"),
         run(6, "typesmcp")]
    }
    private var james: ChannelStatusSet { ChannelStatusSet(status: lines, runs: runs) }

    // MARK: counts

    /// each line once, by its kind: a run whose line says it's gone quiet counts as stuck, not at work
    func testCountsByKindMostUrgentFirst() {
        let set = james
        XCTAssertEqual(set.count, 10)
        XCTAssertTrue(set.folds)
        XCTAssertEqual(set.counts.map { $0.kind }, [.late, .stuck, .waiting, .working])
        XCTAssertEqual(set.counts.map { $0.n }, [2, 1, 2, 5])
        XCTAssertEqual(set.summary, "2 late · 1 stuck · 2 waiting · 5 working")
        XCTAssertEqual(set.urgent, .late)
        XCTAssertEqual(set.handles.prefix(3), ["typesinbox", "typesjobsext", "typesappsproj"], "the faces: the most urgent first")
        XCTAssertEqual(set.handles.count, 10)
    }

    /// the order is the kinds' urgency, whatever order the lines came in; with nothing warm, waiting leads in the accent
    func testTheOrderIsByUrgencyNotArrival() {
        let set = ChannelStatusSet(status: [line("loupe", "waiting"), line("cairn", "offline")], runs: [run(1, "gantt")])
        XCTAssertEqual(set.summary, "1 offline · 1 waiting · 1 working")
        XCTAssertEqual(set.urgent, .offline)
        XCTAssertTrue(set.urgent?.warm == true)
        XCTAssertEqual(set.handles, ["cairn", "loupe", "gantt"])
        let calm = ChannelStatusSet(status: [line("loupe", "waiting")], runs: [run(1, "gantt"), run(2, "cairn")])
        XCTAssertEqual(calm.summary, "1 waiting · 2 working")
        XCTAssertEqual(calm.urgent, .waiting)
        XCTAssertFalse(calm.urgent?.warm == true)
        XCTAssertEqual(ChannelStatusSet(status: [], runs: [run(1, "gantt"), run(2, "cairn")]).summary, "2 working")
        XCTAssertEqual(StatusKind.allCases.sorted(), [.late, .stuck, .offline, .waiting, .working])
    }

    /// one line only (one agent at work, its line in its row; or one waiting) is that row, with no pill to open
    func testOneLineIsItsRowWithNoPill() {
        let one = ChannelStatusSet(status: [line("gantt", "working", run: 1)], runs: [run(1, "gantt")])
        XCTAssertEqual(one.count, 1, "its line goes in its run's row")
        XCTAssertFalse(one.folds)
        let pills = StatusPills()
        pills.toggle(649, one)
        XCTAssertFalse(pills.isOpen(649, one), "nothing to open")
        XCTAssertFalse(ChannelStatusSet(status: [line("loupe", "waiting")], runs: []).folds)
        XCTAssertTrue(ChannelStatusSet(status: [], runs: []).isEmpty)
        // a second line makes it a pill, folded
        let two = ChannelStatusSet(status: [line("gantt", "working", run: 1), line("loupe", "waiting")], runs: [run(1, "gantt")])
        XCTAssertTrue(two.folds)
        XCTAssertFalse(pills.isOpen(649, two))
    }

    // MARK: open and fold

    /// a tap opens it, in that channel only; a tap on the pill, a swipe down or the reply box folds it
    func testOpenAndFold() {
        let pills = StatusPills()
        XCTAssertFalse(pills.isOpen(649, james), "folded at first")
        pills.toggle(649, james)
        XCTAssertTrue(pills.isOpen(649, james), "a tap opens it")
        XCTAssertFalse(pills.isOpen(2141, james), "that channel's, not another's")
        pills.toggle(649, james)
        XCTAssertFalse(pills.isOpen(649, james), "a tap on the pill folds it")
        pills.toggle(649, james)
        pills.fold(649)
        XCTAssertFalse(pills.isOpen(649, james), "a swipe down, or the reply box, folds it")
    }

    /// open, it stays open while the same lines' words move on; a new line, or one changing its kind, folds it, and it
    /// stays folded when the set comes back as it was
    func testItStaysOpenUntilTheLinesChange() {
        let pills = StatusPills()
        pills.toggle(649, james)
        let later = ChannelStatusSet(status: lines.map { var l = $0; l.lastActiveAt = now; return l },
                                    runs: runs.map { run($0.id, $0.handle, "Writing the report") })
        XCTAssertTrue(pills.isOpen(649, later), "the same lines, their words moved on")
        let more = ChannelStatusSet(status: lines + [line("cairn", "waiting")], runs: runs)
        XCTAssertFalse(pills.isOpen(649, more), "a new line folds it")
        pills.changed(649, to: more.key)
        XCTAssertFalse(pills.isOpen(649, james), "and it stays folded when that line goes")
        pills.toggle(649, james)
        let stuck = ChannelStatusSet(status: lines + [line("pmcli", "quiet", run: 1)], runs: runs)
        XCTAssertFalse(pills.isOpen(649, stuck), "one going quiet folds it too")
        let fewer = ChannelStatusSet(status: lines, runs: Array(runs.dropLast()))
        pills.toggle(649, fewer)
        XCTAssertTrue(pills.isOpen(649, fewer))
        XCTAssertFalse(pills.isOpen(649, james), "so does one coming back")
    }

    /// something new lights the pill for a moment: a line, or one changing its kind; one leaving or words moving on don't
    func testANewLineLightsThePill() {
        let more = ChannelStatusSet(status: lines + [line("cairn", "waiting")], runs: runs)
        let stuck = ChannelStatusSet(status: lines + [line("pmcli", "quiet", run: 1)], runs: runs)
        let later = ChannelStatusSet(status: lines.map { var l = $0; l.lastActiveAt = now; return l }, runs: runs)
        XCTAssertTrue(ChannelStatusSet.lights(james.key, more.key), "a new line")
        XCTAssertTrue(ChannelStatusSet.lights(james.key, stuck.key), "one gone quiet")
        XCTAssertFalse(ChannelStatusSet.lights(more.key, james.key), "one leaving")
        XCTAssertFalse(ChannelStatusSet.lights(james.key, later.key), "only their words moved on")
    }

    /// open, a few rows take their own height above the pill, not all of the most they may take before they scroll (a frame's
    /// maxHeight took all 420 pt, the rows floating that far above the pill on the Mac)
    func testOpenRowsTakeTheirHeightNotTheCap() {
        let model = AppModel()
        let three = ChannelStatusSet(status: Array(lines.prefix(3)), runs: [])
        let pills = StatusPills.shared
        func height() -> CGFloat {
            UIHostingController(rootView: ChannelStatusFold(set: three, posts: [], here: 4242) { _ in }.environment(model))
                .sizeThatFits(in: CGSize(width: 402, height: 2000)).height
        }
        pills.fold(4242)
        let folded = height()
        pills.toggle(4242, three)
        let open = height()
        pills.fold(4242)
        XCTAssertGreaterThan(open - folded, 3 * 32, "its three rows")
        XCTAssertLessThan(open - folded, 3 * 70, "and no more")
    }

    // MARK: renders

    /// The bottom of James's channel on the iPhone: the pill folded, then open, and one agent working on its own, light and
    /// dark, as the simulator draws them. PNGs in STATUSPILL_RENDER_DIR (TEST_RUNNER_STATUSPILL_RENDER_DIR), else tmp.
    func testRenderThePill() async throws {
        let dir = ProcessInfo.processInfo.environment["STATUSPILL_RENDER_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory
        let model = AppModel()
        func member(_ id: Int, _ handle: String, kind: String = "agent") throws -> Member {
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: [
                "id": id, "handle": handle, "name": handle == "james" ? "James Briggs" : handle.capitalized, "kind": kind]))
        }
        let handles = ["loupe", "shipwright", "typesinbox", "typesjobsext", "pmcli", "typesapps", "typesappsproj", "typesstream",
                       "typesjobs", "typesmcp"]
        let james = try member(1, "james", kind: "human")
        model.me = james
        model.members = try [james] + handles.enumerated().map { try member($0.offset + 2, $0.element) }
        Directory.shared.learn(members: model.members)
        func message(_ id: Int, by: Member, _ body: String, ago: Double) -> Message {
            Message(id: id, channelId: 649, author: by, body: body, kind: "message", meta: [:], createdAt: now - ago,
                    editedAt: nil, deleted: false, attachments: [], attachmentCount: 0,
                    reactions: [], mentions: [])
        }
        let loupe = try XCTUnwrap(model.members.first { $0.handle == "loupe" })
        let posts = [message(20270, by: loupe, "Release 52 is live: the read card's token reads and nothing else.", ago: 1500),
                     message(20271, by: james, "@shipwright test with prod data it's fine it's only us", ago: 1200),
                     message(20276, by: james, "@shipwright @typesstream @typesjobs I think a few agents may be stuck", ago: 700)]
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        func shoot(_ name: String, _ set: ChannelStatusSet) async throws {
            for scheme in [ColorScheme.light, .dark] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = scheme == .dark ? .dark : .light
                let view = NavigationStack {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(posts) { MessageRow(message: $0, inChannel: true) }
                        }
                    }
                    .defaultScrollAnchor(.bottom)
                    .safeAreaInset(edge: .bottom, spacing: 0) {
                        VStack(spacing: 0) {
                            ChannelStatusFold(set: set, posts: posts, here: 649) { _ in }
                                .padding(.top, 8)
                                .frame(maxWidth: .infinity)
                                .background(.bar)
                            Composer(text: .constant(""), pending: .constant([]), placeholder: "Write in UI/UX", sending: false) {}
                        }
                    }
                    .navigationTitle("UI/UX")
                    .navigationBarTitleDisplayMode(.inline)
                }
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(1))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = dir.appendingPathComponent("\(name)-\(scheme == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        StatusPills.shared.fold(649)
        try await shoot("statuspill-folded", self.james)
        StatusPills.shared.toggle(649, self.james)
        try await shoot("statuspill-open", self.james)
        StatusPills.shared.fold(649)
        try await shoot("statuspill-one", ChannelStatusSet(status: [], runs: [run(2, "typesapps", "Writing the iPad tiles")]))
    }
}
