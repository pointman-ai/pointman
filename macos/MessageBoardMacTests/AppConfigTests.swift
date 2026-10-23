import XCTest
@testable import Message_Board

/// Your settings (MB-367; docs/dev/config.md): read as core sends them, the panes switch and a terminal
/// pane's on_exit from them, and with MB_CONFIG_SERVER and MB_CONFIG_TOKEN set (a throwaway local core,
/// node/scripts/local_core.py, never production) saved, refused when stale, and followed by events.
@MainActor
final class AppConfigTests: XCTestCase {
    func testTheSettingsAsCoreSendsThem() throws {
        let got = try BoardV1.protoDecoder.decode(Components.Schemas.GetConfigResponse.self, from: Data(#"""
        {"config": {"version": 3, "values": {"app.panes.agents": true, "app.panes.blocked": ["scene", "cairn"],
                    "app.panes.terminal.on_exit": "retry"}, "updatedAt": "2026-10-10T04:00:00Z", "updatedBy": {"value": "mem_1"}},
         "linked": {"members": [{"id": {"value": "mem_1"}, "handle": "james", "name": "James", "kind": "KIND_PERSON"}]}}
        """#.utf8))
        let c = AppConfig(try XCTUnwrap(got.config), linked: Linked(got.linked))
        XCTAssertEqual(c.version, 3)
        XCTAssertEqual(c.updatedBy, "james", "who, by handle, from linked")
        XCTAssertTrue(c.panesAgents)
        XCTAssertEqual(c.panesBlocked, ["scene", "cairn"])
        XCTAssertEqual(c.terminalOnExit, .retry)

        // the generated type a config.updated event carries (/v1's until the stream is typed): the same settings
        let core = try JSONDecoder().decode(OldComponents.Schemas.ConfigOut.self, from: Data(#"""
        {"version": 3, "values": {"app.panes.agents": true, "app.panes.blocked": ["scene", "cairn"],
         "app.panes.terminal.on_exit": "retry"}, "set": ["app.panes.blocked"], "updated_at": "2026-10-10T04:00:00Z",
         "updated_by": "james"}
        """#.utf8))
        XCTAssertEqual(AppConfig(core: core), c)
    }

    /// Core sends only the keys you've set; the rest are the app's defaults (settings/app.toml's: AppSettingsTests).
    func testTheDefaultsWhereAKeyIsMissing() {
        let none = AppConfig()
        XCTAssertTrue(none.panesAgents)
        XCTAssertEqual(none.panesBlocked, [])
        XCTAssertEqual(none.terminalOnExit, .close, "James, 4841 [5634]: close by default")
        XCTAssertEqual(AppConfig(values: [AppConfig.onExitKey: .string("someday")]).terminalOnExit, .close)
    }

    func testVimKeysInTheReplyBoxAreOffUnlessSet() {
        XCTAssertFalse(AppConfig().composeVim, "James, thread 649 [6925]: off by default")
        XCTAssertTrue(AppConfig(values: [AppConfig.vimKey: .bool(true)]).composeVim)
        XCTAssertFalse(AppConfig(values: [AppConfig.vimKey: .bool(false)]).composeVim)
        XCTAssertFalse(AppConfig(values: [AppConfig.vimKey: .string("yes")]).composeVim)
    }

    func testANewerVersionWinsAndAnOlderOneDoesnt() {
        let model = AppModel()
        model.adoptConfig(AppConfig(version: 4, values: [AppConfig.agentsKey: .bool(false)]))
        model.adoptConfig(AppConfig(version: 3, values: [AppConfig.agentsKey: .bool(true)]))
        XCTAssertEqual(model.config?.panesAgents, false, "a late answer from before doesn't undo a change")
        model.adoptConfig(AppConfig(version: 5, values: [AppConfig.agentsKey: .bool(true)]))
        XCTAssertEqual(model.config?.panesAgents, true)
    }

    func testAShellExitingIsAnEndAndADropIsNot() {
        XCTAssertTrue(TermFrame.ended("the shell exited (0)"))
        XCTAssertTrue(TermFrame.ended("the shell exited"))
        XCTAssertTrue(TermFrame.ended("the agent's session ended"))
        XCTAssertTrue(TermFrame.ended("exited"))
        XCTAssertFalse(TermFrame.ended("idle"))
        XCTAssertFalse(TermFrame.ended("node gone"))
        XCTAssertFalse(TermFrame.ended("app"))
        XCTAssertFalse(TermFrame.ended(nil))
    }

    func testSavingAgainstARealCore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["MB_CONFIG_SERVER"].flatMap(URL.init(string:)), let token = env["MB_CONFIG_TOKEN"] else {
            throw XCTSkip("MB_CONFIG_SERVER and MB_CONFIG_TOKEN not set")
        }
        let api = API(baseURL: server, token: token)
        let start = try await api.config()

        // one device saves, then another that read before it saves: a 409 with theirs
        guard case .saved(let one) = try await api.saveConfig([AppConfig.onExitKey: .string("retry")], version: start.version)
        else { return XCTFail("the first save is taken") }
        XCTAssertEqual(one.version, start.version + 1)
        XCTAssertEqual(one.terminalOnExit, .retry)
        guard case .newer(let current) = try await api.saveConfig([AppConfig.agentsKey: .bool(false)], version: start.version)
        else { return XCTFail("a save at an old version is refused with the current settings") }
        XCTAssertEqual(current, one)

        // the model sends it again on top of theirs, and both changes stand
        let model = AppModel(api: api)
        model.config = start
        await model.setConfig { _ in [AppConfig.agentsKey: .bool(false), AppConfig.blockedKey: .array([.string("scene")])] }
        XCTAssertEqual(model.config?.version, one.version + 1)
        XCTAssertEqual(model.config?.panesAgents, false)
        XCTAssertEqual(model.config?.panesBlocked, ["scene"])
        XCTAssertEqual(model.config?.terminalOnExit, .retry, "the other device's change stays")

        // and it comes as config.updated on the events
        let v1 = BoardV1(api)
        let found = try await model.workspaceID(v1)
        let ws = try XCTUnwrap(found)
        let before = try await v1.events(in: ws, after: nil, wait: 0)
        _ = try await api.saveConfig([AppConfig.onExitKey: .null, AppConfig.agentsKey: .null, AppConfig.blockedKey: .null],
                                     version: one.version + 1)
        let page = try await v1.events(in: ws, after: before.next, wait: 5)
        let event = try XCTUnwrap(page.items.first { $0._type == "config.updated" })
        let sent = try XCTUnwrap(event.config.flatMap(AppConfig.init(core:)))
        XCTAssertEqual(sent.version, one.version + 2)
        XCTAssertNil(sent.values[AppConfig.onExitKey], "null: unset, and core fills in no default")
        XCTAssertEqual(sent.terminalOnExit, .close, "the app's default")
        XCTAssertTrue(sent.panesAgents)
        model.apply(page.items)
        XCTAssertEqual(model.config, sent)
        print("CONFIG LIVE ok: version \(start.version) → \(sent.version)")
    }
}
