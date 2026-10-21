import ServiceManagement
import XCTest
@testable import Message_Board

/// This Mac's node coming back by itself (MB-557; James, thread 1018 [16916]): registered again for a new build, or
/// when launchd won't run it, once, and only with This Mac on. A stand-in job: nothing here asks SMAppService or
/// launchctl anything, and nothing is registered on the Mac running the tests.
@MainActor
final class ThisMacNodeHealTests: XCTestCase {
    /// What launchctl printed on James's Air (1018 [16912]), as far as the job's own lines go.
    static let air = """
    gui/501/ai.aurelio.pointman.node = {
    \tactive count = 0
    \tpath = (submitted by smd.77)
    \ttype = LaunchAgent
    \tstate = spawn scheduled
    \tprogram identifier = Contents/MacOS/pointman-node (mode: 2)
    \tendpoints = {
    \t\t"ai.aurelio.pointman.node" = {
    \t\t\tstate = active
    \t\t}
    \t}
    \tlast exit code = 78: EX_CONFIG
    \tjob state = spawn failed
    \tproperties = partial import | keepalive | runatload | resolve program | needs LWCR update | has LWCR
    }
    """

    /// A node running (mac-m4's, as launchctl prints it).
    static let up = """
    gui/501/ai.aurelio.pointman.node = {
    \tstate = running
    \tprogram = /Applications/Pointman.app/Contents/MacOS/pointman-node
    \tpid = 64438
    \tlast exit code = 0
    \tendpoints = {
    \t\tstate = active
    \t}
    \tproperties = keepalive | runatload | inferred program | managed LWCR | has LWCR
    }
    """

    func testLaunchdsWord() throws {
        let air = try XCTUnwrap(LaunchdJob(print: Self.air, exit: 0))
        XCTAssertTrue(air.known)
        XCTAssertFalse(air.running)
        XCTAssertTrue(air.spawnFailed)
        XCTAssertTrue(air.down)
        XCTAssertFalse(air.between)
        XCTAssertTrue(air.summary.contains("last exit code = 78: EX_CONFIG"), air.summary)
        XCTAssertTrue(air.summary.contains("needs LWCR update"), air.summary)

        let up = try XCTUnwrap(LaunchdJob(print: Self.up, exit: 0))
        XCTAssertTrue(up.running)
        XCTAssertFalse(up.down)

        let gone = try XCTUnwrap(LaunchdJob(print: "Bad request.\nCould not find service \"ai.aurelio.pointman.node\" in domain for user gui: 501\n", exit: 113))
        XCTAssertFalse(gone.known)
        XCTAssertTrue(gone.down)

        // between two runs: stopped, not refused, so it's read again before it counts
        let between = try XCTUnwrap(LaunchdJob(print: "x = {\n\tstate = not running\n\tlast exit code = 1\n}\n", exit: 0))
        XCTAssertTrue(between.between)
        XCTAssertTrue(between.down)

        XCTAssertNil(LaunchdJob(print: "Unrecognized subcommand", exit: 64))
    }

    // MARK: the flows, with a stand-in job

    /// Registered by an older build: registered again, once, and the build kept.
    func testNewBuildRegistersAgain() async {
        let (node, job, defaults) = make(registeredFor: "100", build: "101", said: [.up])
        await node.heal()
        XCTAssertEqual(job.calls, ["unregister", "register"])
        XCTAssertEqual(defaults.string(forKey: ThisMacNode.registeredForKey), "101")
        XCTAssertFalse(node.stopped)
        await node.heal()                                   // the next look: this build's, running
        XCTAssertEqual(job.calls, ["unregister", "register"])
    }

    /// The Air: this build's job, enabled, and launchd won't start it. Registered again, and it runs.
    func testRefusedRegistersAgain() async {
        let (node, job, _) = make(said: [.refused, .up])
        await node.heal()
        XCTAssertEqual(job.calls, ["unregister", "register"])
        XCTAssertFalse(node.stopped)
        XCTAssertNil(node.problem)
    }

    /// Still refused after registering again: This Mac says so, and it isn't tried again by itself, however often
    /// it's looked at. Start It Again tries once more; once it runs, it's back to normal.
    func testStillFailingTellsAndStops() async {
        let (node, job, _) = make(said: [.refused, .refused, .refused, .refused, .refused, .up, .up])
        await node.heal()
        XCTAssertEqual(job.calls, ["unregister", "register"])
        XCTAssertTrue(node.stopped)
        await node.heal()
        await node.heal()
        XCTAssertEqual(job.calls, ["unregister", "register"], "registered again in a loop")
        XCTAssertTrue(node.stopped)

        await node.startAgain()                              // the button
        XCTAssertEqual(job.calls, ["unregister", "register", "unregister", "register"])
        XCTAssertFalse(node.stopped)
    }

    /// This Mac off: nothing is asked of macOS, whatever launchd and the build say.
    func testSwitchedOffIsLeftAlone() async {
        let (node, job, _) = make(registeredFor: "100", build: "101", status: .notRegistered, said: [.refused])
        await node.heal()
        XCTAssertEqual(job.calls, [])
        XCTAssertEqual(job.reads, 0)
        XCTAssertFalse(node.stopped)
    }

    /// A node `pointman init` set up outside the app (agent.toml there, its own launchd job), with This Mac off.
    func testNodeSetUpOutsideTheAppIsLeftAlone() async {
        let (node, job, _) = make(registeredFor: nil, build: "101", status: .notFound, said: [.refused])
        XCTAssertTrue(node.setUpHere)
        await node.heal()
        XCTAssertEqual(job.calls, [])
        XCTAssertEqual(job.reads, 0)
    }

    /// Waiting for its switch under Login Items: not touched (registering again would undo nothing, and asks again).
    func testWaitingForLoginItemsIsLeftAlone() async {
        let (node, job, _) = make(registeredFor: "100", build: "101", status: .requiresApproval, said: [.refused])
        await node.heal()
        XCTAssertEqual(job.calls, [])
    }

    /// Between two runs (stopped, not refused): read again after launchd's 10 s, and running by then, nothing's done.
    func testBetweenRunsIsGivenTime() async {
        let (node, job, _) = make(said: [.between, .up])
        await node.heal()
        XCTAssertEqual(job.calls, [])
        XCTAssertEqual(job.reads, 2)
    }

    /// Stopped and still stopped on the second read: registered again.
    func testStillStoppedRegistersAgain() async {
        let (node, job, _) = make(said: [.between, .between, .up])
        await node.heal()
        XCTAssertEqual(job.calls, ["unregister", "register"])
        XCTAssertFalse(node.stopped)
    }

    /// Registered again, macOS wants your OK under Login Items: the launch's sheet asks, and it isn't a failure.
    func testReRegisterWaitingForLoginItems() async {
        let (node, job, _) = make(registeredFor: "100", build: "101", said: [], afterRegister: .requiresApproval)
        await node.heal()
        XCTAssertEqual(job.calls, ["unregister", "register"])
        XCTAssertTrue(node.healAsksForLoginItems)
        XCTAssertEqual(node.status, .needsApproval)
        XCTAssertFalse(node.stopped)
    }

    /// No agent.toml (the app quit mid-setup): the launch's turning on finishes it, not this.
    func testNotSetUpIsLeftToTurningOn() async {
        let (node, job, _) = make(registeredFor: "100", build: "101", setUp: false, said: [.refused])
        await node.heal()
        XCTAssertEqual(job.calls, [])
    }

    // MARK: stand-ins

    private var root: URL!

    override func setUp() async throws {
        root = URL(filePath: NSTemporaryDirectory()).appending(path: "nodeheal-\(UUID().uuidString)")
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    /// A node in a stand-in bundle, set up (agent.toml) unless `setUp` is false, with this build's job enabled unless
    /// `status` says otherwise; launchd says `said`, in turn.
    private func make(registeredFor: String? = "101", build: String? = "101", status: SMAppService.Status = .enabled,
                      setUp: Bool = true, said: [LaunchdJob?], afterRegister: SMAppService.Status = .enabled)
        -> (ThisMacNode, FakeJob, UserDefaults) {
        let bundle = root.appending(path: "Applications/Pointman.app")
        for file in [ThisMacNode.program(in: bundle), ThisMacNode.plist(in: bundle)] {
            try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        }
        FileManager.default.createFile(atPath: ThisMacNode.program(in: bundle).path, contents: Data("#!/bin/sh\nexit 0\n".utf8),
                                       attributes: [.posixPermissions: 0o755])
        FileManager.default.createFile(atPath: ThisMacNode.plist(in: bundle).path, contents: Data("<plist/>".utf8))
        let toml = root.appending(path: "config/pointman/agent.toml")
        if setUp {
            try? FileManager.default.createDirectory(at: toml.deletingLastPathComponent(), withIntermediateDirectories: true)
            FileManager.default.createFile(atPath: toml.path, contents: Data("server = \"http://127.0.0.1:9\"\n".utf8))
        }
        let suite = "nodeheal-\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suite)!
        addTeardownBlock { UserDefaults().removePersistentDomain(forName: suite) }
        if let registeredFor { defaults.set(registeredFor, forKey: ThisMacNode.registeredForKey) }
        let job = FakeJob(status: status, said: said, afterRegister: afterRegister)
        let node = ThisMacNode(bundle: bundle, toml: toml, job: job, defaults: defaults, build: build)
        node.settle = .zero
        node.poll = (.zero, 5)
        return (node, job, defaults)
    }
}

extension LaunchdJob {
    static let up = LaunchdJob(running: true, summary: "state = running")
    static let refused = LaunchdJob(spawnFailed: true, summary: "state = spawn scheduled; job state = spawn failed")
    static let between = LaunchdJob(summary: "state = not running")
}

/// SMAppService and launchd, stood in: what was asked, and launchd's answers in turn (the last one again once
/// they run out).
@MainActor
final class FakeJob: NodeJob {
    var status: SMAppService.Status
    var said: [LaunchdJob?]
    let afterRegister: SMAppService.Status
    private(set) var calls: [String] = []
    private(set) var reads = 0

    init(status: SMAppService.Status, said: [LaunchdJob?], afterRegister: SMAppService.Status) {
        (self.status, self.said, self.afterRegister) = (status, said, afterRegister)
    }

    func register() throws {
        calls.append("register")
        status = afterRegister
    }

    func unregister() async throws {
        calls.append("unregister")
        status = .notRegistered
    }

    func launchd() async -> LaunchdJob? {
        reads += 1
        guard !said.isEmpty else { return nil }
        return said.count == 1 ? said[0] : said.removeFirst()
    }
}
