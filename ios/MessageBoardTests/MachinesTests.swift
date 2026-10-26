import XCTest
@testable import MessageBoard

/// Machines' status line (Support/MachineHealth.swift, shared with the Mac).
final class MachinesTests: XCTestCase {
    /// With no machines yet it says there's nothing to check: "All 0 machines are online" was a new board's
    /// first sight of Machines (iobugs, thread 7376).
    func testTheStatusLineWithAnyNumberOfMachines() {
        XCTAssertEqual(AllGoodRow.words(0), "No machines yet, so nothing to check.")
        XCTAssertEqual(AllGoodRow.words(1), "The machine is online, and nothing failed today.")
        XCTAssertEqual(AllGoodRow.words(2), "Both machines are online, and nothing failed today.")
        XCTAssertEqual(AllGoodRow.words(5), "All 5 machines are online, and nothing failed today.")
    }

    /// A machine whose nodes are all offline is a problem whether or not it runs the Python node: with only Rust
    /// nodes it wasn't, so Machines said every machine was online beside its red dot (macaudit, thread 9175).
    func testAMachineWithEveryNodeOfflineIsAProblem() {
        let nodes = [NodeInfo(node: "mac-m4", machine: "mac-m4", via: "stream", online: true),
                     NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: false, lastSeen: Date().timeIntervalSince1970 - 7200),
                     NodeInfo(node: "studio", machine: "studio", via: "stream", online: false)]
        let status = ServerStatus(server: .init(version: "1", storage: "local", time: 0), agents: [],
                                  counts: .init(assets: 0, versions: 0, openNotes: 0, openRequests: 0, storedBytes: 0), nodes: nodes)
        let problems = MachineHealth.problems(status: status, runs: [], keys: [])
        XCTAssertEqual(problems.map(\.title), ["nixos is offline", "studio is offline"])
        XCTAssertTrue(problems[0].detail.hasPrefix("Last seen 2"), problems[0].detail)
        XCTAssertTrue(problems[1].detail.hasPrefix("It hasn't checked in yet."), problems[1].detail)
    }

    /// A problem opens the machine it names: every one opened this Mac's page, and none did without a Python node
    /// (MB-660). A failed run's menu opens the run, as failed, and its agent.
    func testAProblemOpensTheMachineItNames() {
        let now = Date().timeIntervalSince1970
        let nodes = [NodeInfo(node: "nixos", machine: "nixos", via: "stream", online: false)]
        let status = ServerStatus(server: .init(version: "1", storage: "local", time: 0), agents: [],
                                  counts: .init(assets: 0, versions: 0, openNotes: 0, openRequests: 0, storedBytes: 0), nodes: nodes)
        let run = AgentRun(id: 5611, handle: "refwork", name: "Refwork", channelId: 3, threadId: 22629, triggerMessageId: 22781,
                           status: "failed", sessionId: nil, startedAt: now - 60, finishedAt: now - 30, costUsd: nil,
                           error: "it stopped", summary: nil, activity: nil, steps: nil)
        let problems = MachineHealth.problems(status: status, runs: [run], keys: [], now: now)
        XCTAssertEqual(problems.map(\.kind), [.offline, .failedRuns])
        XCTAssertEqual(problems.map(\.machine), ["nixos", nil])
        XCTAssertEqual(problems[0].refs, [])
        XCTAssertEqual(problems[1].refs.map(\.url.absoluteString), ["pointman://run/run_5611", "pointman://member/refwork"])
        XCTAssertEqual(problems[1].refs.first?.state, "failed")
    }

    /// Each machine's sessions and what they use, from its nodes' `usage` as core's typed list sends it (resources.md §1;
    /// thread 6216 [8553]): every online node's on the machine (an offline one's are stale), the most memory
    /// first, `top` read from its pairs.
    func testAMachinesAgentsAndWhatTheyUse() throws {
        let json = """
        {"nodes": [
          {"id": {"value": "n1"}, "name": "mac-m4", "machine": {"value": "mac-m4"}, "online": true, "via": "VIA_STREAM", "usage": [{"who": "loupe", "agent": true, "ramMb": 2150.4, "procs": 14, "top": [{"name": "node", "mb": 820.0}, {"name": "xcodebuild", "mb": 310.2}, {"name": "claude", "mb": 290.0}], "scratchMb": 4300.0, "scratchPartial": true}, {"who": "fix the tests", "ramMb": 120.0, "procs": 1, "top": [{"name": "claude", "mb": 120.0}]}]},
          {"id": {"value": "n2"}, "name": "mac-m4-py", "machine": {"value": "mac-m4"}, "online": true, "via": "VIA_HTTP", "usage": [{"who": "shipwright", "agent": true, "ramMb": 900.0}]},
          {"id": {"value": "n3"}, "name": "mac-m4-old", "machine": {"value": "mac-m4"}, "via": "VIA_STREAM", "usage": [{"who": "gone", "agent": true, "ramMb": 5000.0}]}]}
        """
        let listed = try (BoardV1.decode(Components.Schemas.ListNodesResponse.self, from: Data(json.utf8)).nodes ?? []).compactMap(Nodes.node)
        let usage = try XCTUnwrap(Nodes.machines(status: nil, nodes: listed).first).usage
        XCTAssertEqual(usage.map(\.name), ["@loupe", "@shipwright", "fix the tests"])
        XCTAssertEqual(usage[0].top, [.init(name: "node", mb: 820), .init(name: "xcodebuild", mb: 310.2), .init(name: "claude", mb: 290)])
        XCTAssertEqual(usage[0].detail, "14 processes · node 820 MB, xcodebuild 310 MB, claude 290 MB · scratch 4.2 GB+")
        XCTAssertEqual(SessionUsage.size(usage[0].ramMb ?? 0), "2.1 GB")
        XCTAssertEqual(usage[1].detail, "")
        XCTAssertEqual(usage[2].detail, "1 process · claude 120 MB")
    }
}
