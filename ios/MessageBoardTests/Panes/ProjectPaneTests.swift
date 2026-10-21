import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The Project pane (MB-377): core's projects list, the extensions' boards that open projects, what
/// their `targets` command answers, keys, and the layout's `project` kind.
final class ProjectPaneTests: XCTestCase {
    private func json(_ text: String) -> JSONValue {
        try! JSONDecoder().decode(JSONValue.self, from: Data(text.utf8))
    }

    func testCoreListsNativeAndExtensionProjects() throws {
        let list = json("""
        [{"key": "MB", "name": "Message Board", "source": "native"},
         {"key": "ALA", "name": "Alai Studios", "source": {"extension": "linear", "open": "board", "target": {"team": "ALA"}}},
         {"name": "no key"}]
        """)
        guard case .array(let rows) = list else { return XCTFail() }
        let projects = rows.compactMap(ConnectedProject.init)
        XCTAssertEqual(projects.map(\.key), ["MB", "ALA"])
        XCTAssertEqual(projects[0].source, .native)
        XCTAssertNil(projects[0].request)
        XCTAssertEqual(projects[1].ext, "linear")
        XCTAssertEqual(projects[1].request, PaneRequest(ext: "linear", open: "board", target: .object(["team": .string("ALA")])))
        // and back as core takes it
        XCTAssertEqual(projects[1].source.json, .object(["extension": .string("linear"), "open": .string("board"),
                                                         "target": .object(["team": .string("ALA")])]))
        XCTAssertEqual(ConnectedProject.Source.native.json, .string("native"))
    }

    func testBoardsWithTargetsOnARunningNodeAreOffered() {
        let extensions = json("""
        [{"id": "linear", "name": "Linear", "nodes": [{"node": "n1", "machine": "mac-m4", "state": "running"}],
          "panes": [{"id": "board", "title": "Board", "format": "board", "opens": ["command"], "targets": "linear.teams"},
                    {"id": "issue", "title": "Issue", "format": "blocks", "opens": ["link"], "targets": "linear.issues"}]},
         {"id": "jira", "name": "Jira", "nodes": [{"node": "n2", "machine": "nixos", "state": "off"}],
          "panes": [{"id": "board", "title": "Board", "format": "board", "targets": "jira.projects"}]},
         {"id": "github", "name": "GitHub", "nodes": [{"node": "n1", "machine": "mac-m4", "state": "running"}],
          "panes": [{"id": "view", "title": "View", "format": "blocks", "opens": ["link"]}]}]
        """)
        let offers = ProjectOffer.offers(in: extensions)
        XCTAssertEqual(offers, [ProjectOffer(ext: "linear", title: "Linear", pane: "board", command: "linear.teams",
                                             machines: ["mac-m4"])])
        XCTAssertEqual(ProjectOffer.offers(in: .null), [])
    }

    func testATargetsAnswerListsWhatItOpens() {
        let answer = json("""
        {"targets": [{"target": {"team": "ALA"}, "name": "Alai Studios", "key": "ALA", "kind": "team"},
                     {"target": {"team": "OPS"}, "name": "Ops"},
                     {"name": "no target"}],
         "text": "2 teams"}
        """)
        let targets = ProjectTarget.list(answer)
        XCTAssertEqual(targets.map(\.name), ["Alai Studios", "Ops"])
        XCTAssertEqual(targets.map(\.key), ["ALA", nil])
        XCTAssertEqual(targets.map(\.kind), ["team", nil])          // what it is in its tool, when it says
        XCTAssertNotEqual(targets[0].id, targets[1].id)
        XCTAssertEqual(ProjectTarget.list(json("[]")), [])
    }

    func testKeys() {
        XCTAssertEqual(ProjectKeys.suggested("Alai Studios"), "AS")
        XCTAssertEqual(ProjectKeys.suggested("spark"), "SPA")
        XCTAssertEqual(ProjectKeys.suggested("Message Board v2"), "MBV")
        XCTAssertEqual(ProjectKeys.suggested("Ops"), "OPS")
        XCTAssertTrue(ProjectKeys.valid("MB") && ProjectKeys.valid("ALA2"))
        XCTAssertFalse(ProjectKeys.valid("M") || ProjectKeys.valid("mb") || ProjectKeys.valid("TOOLONGKEY1") || ProjectKeys.valid("M-B"))
    }

    func testAProjectPanelIsInTheLayoutByItsKey() {
        let panel = PanelContent(kind: .project, project: "ALA")
        let spec = PanelLayoutBridge.spec(panel)
        XCTAssertEqual(spec.raw, ["kind": .string("project"), "project": .string("ALA")])
        XCTAssertEqual(PanelLayoutBridge.content(spec), panel)
        // still asking which: no key
        let asking = PanelContent(kind: .project)
        XCTAssertEqual(PanelLayoutBridge.spec(asking).raw, ["kind": .string("project")])
        XCTAssertEqual(PanelLayoutBridge.content(.project(nil)), asking)
        // the Roadmap (2141 [16126]): a project pane with `roadmap`, which core takes as it is
        XCTAssertEqual(PanelLayoutBridge.spec(.roadmap).raw, ["kind": .string("project"), "roadmap": .bool(true)])
        XCTAssertEqual(PanelLayoutBridge.content(PanelLayoutBridge.spec(.roadmap)), .roadmap)
    }
}
