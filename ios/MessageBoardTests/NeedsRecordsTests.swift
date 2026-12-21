import HTTPTypes
import OpenAPIRuntime
import XCTest
@testable import MessageBoard

/// Needs you's records in the apps (MB-417; docs/dev/needs-you.md): core's shape read, merged with the posts, kept
/// from each needs_you.changed and counted in the badge, and a done one's dismissal sent as a seen with the version
/// that was shown.
@MainActor
final class NeedsRecordsTests: XCTestCase {
    /// ListNeedRecords as core answers it: a program blocked in a terminal, an agent's session waiting on a question, a
    /// failed build whose button is a command, an agent's done deploy, and a state Needs you doesn't show.
    static let typed = """
    {"needRecords": [
     {"id": "mac-m4/terminals/term_42/id/build", "state": "STATE_BLOCKED", "kind": "KIND_PERMISSION", "app": "terraform", "title": "terraform apply", "msg": "Apply 3 to add, 1 to change, 0 to destroy?", "progress": 40, "action": {"label": "Open the terminal", "open": "pointman://terminal/term_42"}, "version": "7", "updatedAt": "2026-10-13T09:00:00.250000Z"},
     {"id": "mac-m4/sessions/scene/question", "state": "STATE_BLOCKED", "kind": "KIND_QUESTION", "app": "claude-code", "title": "Bash", "msg": "rm -rf build?", "version": "6", "updatedAt": "2026-10-13T08:59:00Z"},
     {"id": "nixos/terminals/term_9/root", "state": "STATE_ERROR", "app": "cargo", "title": "cargo test", "msg": "3 tests failed", "action": {"label": "Run it again", "command": {"command": "rerun", "machine": {"name": "nixos"}, "params": {"n": 1}}}, "version": "5", "updatedAt": "2026-10-13T08:58:00Z"},
     {"id": "agents/shipwright/deploy", "state": "STATE_DONE", "title": "Deploy", "msg": "core is on 09d26b1a", "action": {"label": "See it", "open": "https://board.example.com/healthz"}, "version": "4", "updatedAt": "2026-10-13T08:57:00Z"},
     {"id": "mac-m4/terminals/term_1/root", "state": "STATE_WORKING", "version": "3", "updatedAt": "2026-10-13T08:56:00Z"}
    ]}
    """

    private func records(_ json: String = typed) throws -> [NeedRecord] {
        let got = try BoardV1.decode(Components.Schemas.ListNeedRecordsResponse.self, from: Data(json.utf8))
        return (got.needRecords ?? []).compactMap { V1Models.needRecord($0, linked: Linked(got.linked)) }
    }

    /// needs_you.changed as ListEvents sends it: these records (and no posts waiting).
    private func changed(_ cursor: String, _ records: [Any]) throws -> BoardEvent {
        try Typed.boardEvent(Typed.event(cursor, "needs_you.changed", records.isEmpty ? [:] : ["records": records]))
    }

    /// the records as the typed calls carry them (`typed`'s list)
    private var coreList: [Any] {
        ((try? JSONSerialization.jsonObject(with: Data(Self.typed.utf8))) as? [String: Any])?["needRecords"] as? [Any] ?? []
    }
    private func id(_ record: Any) -> String? { (record as? [String: Any])?["id"] as? String }

    /// core's records without the one with this id, as JSON
    private func coreJSON(without id: String) -> String {
        let rest = coreList.filter { self.id($0) != id }
        return String(data: try! JSONSerialization.data(withJSONObject: ["needRecords": rest]), encoding: .utf8)!
    }

    private func board() -> API {
        API(baseURL: URL(string: "https://needs-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
    }

    private func post(_ id: Int, at: Double) throws -> NeedsYouItem {
        let message: [String: Any] = ["id": id, "channel_id": 649, "body": "@james which one?",
                                      "author": ["id": 4, "handle": "boardsmith", "name": "Boardsmith", "kind": "agent"],
                                      "kind": "message", "meta": [:], "created_at": at, "deleted": false,
                                      "attachments": [], "attachment_count": 0, "reactions": [], "mentions": ["james"]]
        return try API.decoder.decode(NeedsYouItem.self, from: JSONSerialization.data(withJSONObject: [
            "kind": "question", "message": message, "channel": ["id": 649, "title": "UI/UX", "kind": "channel"]]))
    }

    // MARK: decoding

    func testCoresRecordsReadAsNeedsYouDrawsThem() throws {
        let list = try records()
        XCTAssertEqual(list.map(\.id), ["mac-m4/terminals/term_42/id/build", "mac-m4/sessions/scene/question",
                                        "nixos/terminals/term_9/root", "agents/shipwright/deploy"], "working isn't drawn")

        let terminal = list[0]
        XCTAssertEqual(terminal.stateLabel, "Blocked")
        XCTAssertEqual(terminal.kindWords, "waiting for permission")
        XCTAssertEqual(terminal.name, "terraform apply")
        XCTAssertEqual(terminal.msg, "Apply 3 to add, 1 to change, 0 to destroy?")
        XCTAssertEqual(terminal.app, "terraform")
        XCTAssertEqual(terminal.machine, "mac-m4", "the id's first segment")
        XCTAssertNil(terminal.agent)
        XCTAssertEqual(terminal.progress, 40)
        XCTAssertEqual(terminal.version, 7)
        XCTAssertEqual(terminal.updatedAt, 1_791_882_000.25, accuracy: 0.001)
        XCTAssertEqual(terminal.button?.label, "Open the terminal")
        XCTAssertEqual(terminal.button?.url.absoluteString, "pointman://terminal/term_42")
        XCTAssertTrue(terminal.opensTerminal)

        let session = list[1]
        XCTAssertEqual(session.kindWords, "a question")
        XCTAssertEqual(session.machine, "mac-m4")
        XCTAssertEqual(session.agent, "scene", "a session's record is its agent's")
        XCTAssertNil(session.progress)
        XCTAssertNil(session.button, "no action, no button")

        let failed = list[2]
        XCTAssertEqual(failed.stateLabel, "Error")
        XCTAssertNil(failed.kindWords, "a kind only with blocked")
        XCTAssertEqual(failed.action?.command, "rerun")
        XCTAssertNil(failed.button, "a command's button isn't drawn yet")

        let done = list[3]
        XCTAssertTrue(done.isDone)
        XCTAssertNil(done.machine, "an agent's record is on no machine")
        XCTAssertEqual(done.agent, "shipwright")
        XCTAssertEqual(done.button?.url.absoluteString, "https://board.example.com/healthz")
        XCTAssertFalse(done.opensTerminal)
    }

    func testBlockedKindsInWords() throws {
        let words = try ["permission", "question", "auth", "setup", "decision", "other"].map { kind in
            try records(#"{"needRecords": [{"id": "core/x", "state": "STATE_BLOCKED", "kind": "KIND_\#(kind.uppercased())", "version": "1", "updatedAt": "2026-10-13T09:00:00Z"}]}"#)[0].kindWords
        }
        XCTAssertEqual(words, ["waiting for permission", "a question", "sign in", "setup", "a decision", nil])
    }

    /// Only a link the app opens is a button: an http:// page, another app's scheme or a link with a command beside
    /// it isn't.
    func testOnlyLinksTheAppOpensAreButtons() {
        XCTAssertNotNil(NeedAction(label: "Open", open: "pointman://terminal/term_1").opens)
        XCTAssertNotNil(NeedAction(label: "Open", open: "https://example.com/a").opens)
        XCTAssertNil(NeedAction(label: "Open", open: "http://example.com/a").opens)
        XCTAssertNil(NeedAction(label: "Open", open: "x-other://thing").opens)
        XCTAssertNil(NeedAction(label: "Run", open: "https://example.com", command: "rerun").opens)
    }

    // MARK: what a row opens (MB-1159)

    /// Every record's row opens what it's about (James, 1018 [112406]: "alerts I can't do anything about / click"): the
    /// post its button links (in its thread), a terminal, a page, an agent's session where it waits (for those who can
    /// open one; else the agent), a machine for a button the app can't run, and a machine reading your Needs you.
    func testEachRecordOpensWhatItsAbout() throws {
        let typed = try records()
        let by = Dictionary(uniqueKeysWithValues: typed.map { ($0.id, $0) })
        XCTAssertEqual(by["mac-m4/terminals/term_42/id/build"]?.target(sessions: true), .link(URL(string: "pointman://terminal/term_42")!))
        let session = try XCTUnwrap(by["mac-m4/sessions/scene/question"])
        XCTAssertTrue(session.isSession)
        XCTAssertEqual(session.target(sessions: true), .session("scene"), "a question in Claude Code: its session")
        XCTAssertEqual(session.target(sessions: false), .link(Ref.member("scene")), "someone who can't open sessions: the agent")
        XCTAssertEqual(by["nixos/terminals/term_9/root"]?.target(sessions: true), .link(Ref.machine("nixos")),
                       "a command button the app can't run yet: its machine")
        XCTAssertEqual(by["agents/shipwright/deploy"]?.target(sessions: true), .link(URL(string: "https://board.example.com/healthz")!))

        let post = try records(#"{"needRecords": [{"id": "core/stuck/7", "state": "STATE_BLOCKED", "kind": "KIND_DECISION", "action": {"label": "Open", "open": "pointman://channel/40?post=1170"}, "channel": {"id": "ch_40"}, "post": {"id": "post_1170"}, "version": "1", "updatedAt": "2026-12-21T09:50:56Z"}]}"#)[0]
        XCTAssertEqual(post.post, 1170, "core's post is read")
        XCTAssertEqual(post.target(sessions: true), .link(Ref.message(1170)), "the post, which opens in its thread")
        XCTAssertEqual(RecordTarget.link(Ref.message(1170)).hint, "Opens the post")

        let reads = NeedRecord(id: "core/read-cards/mac-m4", state: "done", app: "pointman", title: "pointman on ttys003 reads your Needs you and DMs",
                               version: 1, updatedAt: 0)
        XCTAssertEqual(reads.target(sessions: true), .link(Ref.machine("mac-m4")), "the machine reading them")
        XCTAssertEqual(NeedRecord(id: "workflows/release/draft", state: "blocked", version: 1, updatedAt: 0).target(sessions: true),
                       .link(WorkflowRefs.url("release")))
        XCTAssertEqual(NeedRecord(id: "core/builds/7", state: "error", version: 1, updatedAt: 0).target(sessions: true), nil,
                       "core's own with no button, post, channel, agent or machine: nothing to open")
    }

    /// A record with nothing to open and nothing to say isn't shown and isn't counted in the badge; every other one is,
    /// an agent's session waiting for permission among them (loupe and shipwright, 1018 [112428], [112429]), and core's
    /// words with nothing to open, the relays' bytes, whose row has Done (shipwright, [112507]).
    func testARecordWithNothingToOpenOrSayIsntShownOrCounted() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://needs-\(UUID().uuidString).example")!, token: "mb_test"))
        let empty = NeedRecord(id: "core/builds/7", state: "error", version: 1, updatedAt: 10)
        let blank = NeedRecord(id: "core/builds/8", state: "error", title: "", msg: "", version: 1, updatedAt: 10)
        let bytes = NeedRecord(id: "core/relays/bytes", state: "error", app: "pointman", title: "Our relays sent 1.2 TB this month",
                               msg: "1.2 TB sent this month (UTC), past RELAY_MONTH_ALERT_GB (1000 GB).", version: 3, updatedAt: 15)
        let permission = NeedRecord(id: "mac-m4/sessions/applesheep/permission", state: "blocked", kind: "permission", app: "claude-code",
                                    title: "@applesheep is waiting for permission", version: 2, updatedAt: 20)
        model.keepNeedsRecords(try records() + [empty, blank, bytes, permission])
        XCTAssertFalse(model.needsRecords.contains { $0.id == empty.id || $0.id == blank.id }, "nothing to open or say: not shown")
        XCTAssertNil(bytes.target(sessions: true), "the relays' bytes open nothing")
        XCTAssertTrue(model.needsRecords.contains { $0.id == bytes.id }, "but say something: shown, with Done")
        XCTAssertTrue(model.needsRecords.contains { $0.id == permission.id }, "a permission is shown")
        XCTAssertEqual(model.needsRecords.count, 6, "the four of core's it shows, the bytes and the permission")
        XCTAssertEqual(model.needsYou, 6, "the badge counts what's shown, not the empty ones")
    }

    // MARK: the list

    /// Posts and records in one list, newest first; each of core's lists keeps its own order, and at the same moment
    /// the record comes first.
    func testTheListMergesRecordsWithThePosts() throws {
        let r = { (id: String, at: Double) in NeedRecord(id: id, state: "blocked", version: 1, updatedAt: at) }
        let merged = NeedsEntry.merge(posts: [try post(1, at: 100), try post(2, at: 50)],
                                      records: [r("a/1", 120), r("a/2", 50), r("a/3", 10)])
        XCTAssertEqual(merged.map(\.id), ["record:a/1", "post_1", "record:a/2", "post_2", "record:a/3"])
        XCTAssertEqual(NeedsEntry.merge(posts: [try post(1, at: 100)], records: []).map(\.id), ["post_1"])
        XCTAssertEqual(NeedsEntry.merge(posts: [], records: [r("a/1", 1)]).map(\.id), ["record:a/1"])
        XCTAssertEqual(merged.first?.record?.id, "a/1")
        XCTAssertEqual(merged[1].post?.id, 1)
    }

    // MARK: events

    /// needs_you.changed brings the records beside the posts: both lists are core's each time (one left out is empty,
    /// as protobuf's JSON leaves an empty list out), and the badge counts both.
    func testEventsBringTheRecordsAndTheBadgeCountsThem() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://needs-\(UUID().uuidString).example")!, token: "mb_test"))
        model.keepNeedsYou([try post(1, at: 100)])
        XCTAssertEqual(model.needsYou, 1)
        model.apply([try changed("ev_2", coreList)])
        XCTAssertEqual(model.needsRecords.count, 4)
        XCTAssertEqual(model.needsYou, 4, "four records, and no posts waiting now: the event's list is core's")
        model.apply([try changed("ev_3", Array(coreList.prefix(1)))])
        XCTAssertEqual(model.needsRecords.map(\.id), ["mac-m4/terminals/term_42/id/build"])
        XCTAssertEqual(model.needsYou, 1)
        model.apply([try changed("ev_4", [])])
        XCTAssertTrue(model.needsRecords.isEmpty)
        XCTAssertEqual(model.needsYou, 0)
    }

    // MARK: seen

    /// Dismissing a done record sends seen with the version shown, for its id as one part of the path; it stays
    /// gone when an answer core made before the seen still lists it, and comes back at a newer version.
    func testDismissingADoneRecordSendsTheVersionShown() async throws {
        let api = API(baseURL: URL(string: "https://needs-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
        let core = Core(records: Self.typed)
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        await model.loadNeedsRecords()
        XCTAssertEqual(model.needsRecords.count, 4)
        let done = try XCTUnwrap(model.needsRecords.first(where: \.isDone))

        await model.markSeen(done)
        let seen = try XCTUnwrap(core.sent.last)
        XCTAssertEqual(seen.method, "POST")
        XCTAssertEqual(seen.path, Typed.path("/needRecords:acknowledge"))
        XCTAssertEqual(try JSONSerialization.jsonObject(with: seen.body) as? NSDictionary,
                       ["record": ["id": "agents/shipwright/deploy"], "version": "4"])
        XCTAssertFalse(model.needsRecords.contains { $0.id == done.id })
        XCTAssertEqual(model.needsYou, 3)
        XCTAssertNil(model.notice)

        model.apply([try changed("ev_2", coreList)])
        XCTAssertFalse(model.needsRecords.contains { $0.id == done.id }, "an event from before the seen doesn't bring it back")
        var again = coreList
        var ranAgain = try XCTUnwrap(again[3] as? [String: Any])
        ranAgain["version"] = "8"
        again[3] = ranAgain
        model.apply([try changed("ev_3", again)])
        XCTAssertEqual(model.needsRecords.first { $0.id == done.id }?.version, 8, "it ran again: shown again")
    }

    /// A seen core didn't take puts the record back where core last had it, and says so, even when core can't be
    /// asked again.
    func testASeenCoreDidntTakePutsItBack() async throws {
        let api = board()
        let core = Core(records: Self.typed, seenStatus: 409)
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        await model.loadNeedsRecords()
        let before = model.needsRecords.map(\.id)
        core.getStatus = 500                                               // and the GET after it fails
        await model.markSeen(try XCTUnwrap(model.needsRecords.first(where: \.isDone)))
        XCTAssertEqual(model.needsRecords.map(\.id), before)
        XCTAssertEqual(model.needsYou, 4)
        XCTAssertTrue(model.notice?.hasPrefix("Couldn't dismiss it") == true, model.notice ?? "no notice")
    }

    /// A seen that fails after an event took the record (its program cleared it) doesn't bring it back: the record
    /// shows as core last sent it, not from the app's own copy.
    func testASeenThatFailsAfterAnEventTookTheRecordLeavesItGone() async throws {
        let api = board()
        let core = Core(records: Self.typed, seenStatus: 500, seenWait: 0.4)
        BoardV1.answer(api, with: core)
        let model = AppModel(api: api)
        await model.loadNeedsRecords()
        let done = try XCTUnwrap(model.needsRecords.first(where: \.isDone))
        let seeing = Task { await model.markSeen(done) }
        try await Task.sleep(for: .milliseconds(100))
        let gone = coreList.filter { self.id($0) != done.id }
        model.apply([try changed("ev_2", gone)])
        core.getStatus = 500                                               // nothing more from core after the seen fails
        await seeing.value
        XCTAssertFalse(model.needsRecords.contains { $0.id == done.id }, "the event took it")
        XCTAssertEqual(model.needsRecords.count, 3)
        XCTAssertEqual(model.needsYou, 3)
        XCTAssertTrue(model.notice?.hasPrefix("Couldn't dismiss it") == true, model.notice ?? "no notice")
    }

    /// A seen that fails after you've signed in to another board: nothing of the first board's comes back, into the
    /// list, the badge or the second board's cache on this device, and nothing is said.
    func testASeenThatFailsAfterSigningInElsewhereChangesNothing() async throws {
        defer {
            UserDefaults.standard.removeObject(forKey: "serverURL")
            UserDefaults.standard.removeObject(forKey: "deviceName")
            Keychain.delete("token")
        }
        let first = board(), second = board()
        BoardV1.answer(first, with: Core(records: Self.typed, seenStatus: 500, seenWait: 0.4))
        let other = #"{"needRecords": [{"id": "nixos/health/disk", "state": "STATE_ERROR", "title": "Disk nearly full", "version": "2", "updatedAt": "2026-10-13T09:10:00Z"}]}"#
        BoardV1.answer(second, with: Core(records: other))
        let model = AppModel(api: first)
        await model.loadNeedsRecords()
        let done = try XCTUnwrap(model.needsRecords.first(where: \.isDone))
        let seeing = Task { await model.markSeen(done) }
        try await Task.sleep(for: .milliseconds(100))
        try await model.pair(url: second.baseURL, token: second.token, name: "needs test")
        XCTAssertTrue(model.needsRecords.isEmpty, "the first board's records went with it")
        await model.loadNeedsRecords()
        await seeing.value
        XCTAssertEqual(model.needsRecords.map(\.id), ["nixos/health/disk"])
        XCTAssertEqual(model.needsYou, 1)
        XCTAssertNil(model.notice, "the first board's failure is nothing to this one")
        let kept = try await keptRecords(second)
        XCTAssertEqual(kept?.map(\.id), ["nixos/health/disk"], "this board's cache has only its own")
    }

    /// What a board's cache on this device has of its records, once the writes asked for are done.
    private func keptRecords(_ api: API) async throws -> [NeedRecord]? {
        try await Task.sleep(for: .milliseconds(300))                     // DiskCache writes on a queue of its own
        return DiskCache(api: api)?.needsRecords()
    }

    /// A seen for a record core no longer has (its program went on meanwhile): nothing to put back, and nothing to say.
    func testASeenForARecordGoneAlreadyLeavesItGone() async throws {
        let api = API(baseURL: URL(string: "https://needs-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
        BoardV1.answer(api, with: Core(records: Self.typed, seenStatus: 404))
        let model = AppModel(api: api)
        await model.loadNeedsRecords()
        let done = try XCTUnwrap(model.needsRecords.first(where: \.isDone))
        BoardV1.answer(api, with: Core(records: "{}", seenStatus: 404))         // core's list without it now
        await model.markSeen(done)
        XCTAssertTrue(model.needsRecords.isEmpty, "core's list as it is now")
        XCTAssertNil(model.notice)
    }

    /// The GET's answer is older than an event that came while it was on its way: the event's list stays.
    func testAnEventWinsOverAnOlderAnswer() async throws {
        let api = API(baseURL: URL(string: "https://needs-\(UUID().uuidString).example")!, token: "mb_\(UUID().uuidString)")
        BoardV1.answer(api, with: Core(records: Self.typed, wait: 0.5))
        let model = AppModel(api: api)
        let asking = Task { await model.loadNeedsRecords() }
        try await Task.sleep(for: .milliseconds(150))
        model.apply([try changed("ev_2", Array(coreList.prefix(1)))])
        await asking.value
        XCTAssertEqual(model.needsRecords.map(\.id), ["mac-m4/terminals/term_42/id/build"])
        await model.loadNeedsRecords()
        XCTAssertEqual(model.needsRecords.count, 4, "a GET asked after it is core's latest")
    }

    /// An id's slashes, dots and pluses go whole, in the body (core's own id for it, a name), not in the path.
    func testAnIdGoesWhole() async throws {
        let core = Core(records: "{}")
        let v1 = BoardV1(base: URL(string: "https://board.example.com")!, token: "mb_app", transport: core)
        try await v1.recordSeen("mac-m4/terminals/term_42/id/a.b+c-d_e", version: 3, in: "ws_1")
        let sent = try XCTUnwrap(core.sent.last)
        XCTAssertEqual(sent.path, Typed.path("/needRecords:acknowledge"))
        XCTAssertEqual(try JSONSerialization.jsonObject(with: sent.body) as? NSDictionary,
                       ["record": ["id": "mac-m4/terminals/term_42/id/a.b+c-d_e"], "version": "3"])
    }

    // MARK: a terminal's link

    func testTerminalLinks() {
        XCTAssertEqual(AppModel.terminalID(in: URL(string: "pointman://terminal/term_42")!), "term_42")
        XCTAssertEqual(AppModel.terminalID(in: URL(string: "messageboard://terminal/term_7")!), "term_7")
        XCTAssertNil(AppModel.terminalID(in: URL(string: "pointman://terminal/")!))
        XCTAssertNil(AppModel.terminalID(in: URL(string: "pointman://channel/12")!))
        XCTAssertNil(AppModel.terminalID(in: URL(string: "https://example.com/terminal/term_1")!))
        XCTAssertEqual(AppModel.route(for: URL(string: "pointman://terminal/term_42")!), .terminal("term_42"),
                       "a route since MB-660, which opens the same terminal (showTerminal, the Mac's terminalLink)")
    }

    /// A terminal this app opened: its link shows it, in the sheet, or where `place` puts it (a tile, a panel) with
    /// no sheet over it.
    func testATerminalThisAppOpenedShows() async throws {
        let model = AppModel(api: board())
        let session = TerminalSession(.shell(on: "mac-m4", in: "~/Documents/infra"), cipher: TermCipher(key: TerminalTests.key))
        let wire = FakeStream()
        await session.start(socket: { wire }, open: { _ in "term_42" }, sealedKey: try session.sealedKey(to: TerminalTests.pub))
        XCTAssertEqual(session.terminalID, "term_42")
        model.terminals = [session]
        XCTAssertTrue(model.showTerminal("term_42") === session)
        XCTAssertTrue(model.terminal === session)
        XCTAssertTrue(model.terminalShown, "in the sheet, or the Mac's pane on the right")
        XCTAssertNil(model.notice)

        model.terminal = nil
        model.terminalShown = false
        var placed: TerminalSession?
        XCTAssertTrue(model.showTerminal("term_42") { placed = $0; return true } === session)
        XCTAssertTrue(placed === session)
        XCTAssertTrue(model.terminal === session)
        XCTAssertFalse(model.terminalShown, "the tile or panel holding it shows it: no sheet over it")
        session.close()
    }

    /// The iPad's tiles and the iPhone's panes: the one holding the terminal comes to the front; none holds it, and
    /// the sheet shows it.
    func testATileHoldingTheTerminalShowsIt() {
        let suite = "NeedsRecordsTests.tiles"
        UserDefaults().removePersistentDomain(forName: suite)
        defer { UserDefaults().removePersistentDomain(forName: suite) }
        let tiles = TouchTiles(defaults: UserDefaults(suiteName: suite)!, key: "tiles")
        tiles.set(tiles.focused, content: PanelContent(kind: .terminal, session: "S-1"))
        let terminal = tiles.focused
        tiles.split(.h, content: .channel(649))
        XCTAssertNotEqual(tiles.focused, terminal)
        XCTAssertTrue(tiles.show(terminal: "S-1"))
        XCTAssertEqual(tiles.focused, terminal)
        XCTAssertFalse(tiles.show(terminal: "S-2"), "no tile holds it: the sheet shows it")
        tiles.stacked = true
        tiles.split(.h, content: .channel(650))
        XCTAssertTrue(tiles.show(terminal: "S-1"))
        XCTAssertTrue(tiles.stackShown, "the iPhone's stack comes up on it")
    }

    /// Only the app that opened a terminal holds its key: anywhere else, its link says so.
    func testATerminalThisAppDidntOpenSaysSo() {
        let model = AppModel(api: API(baseURL: URL(string: "https://needs-\(UUID().uuidString).example")!, token: "mb_test"))
        XCTAssertNil(model.showTerminal("term_42"))
        XCTAssertNil(model.terminal)
        XCTAssertFalse(model.terminalShown)
        XCTAssertEqual(model.notice, "This app can't show that terminal: only the app that opened it holds its key.")
    }

    // MARK: against a core

    /// The records from a running core (TEST_RUNNER_NEEDS_SERVER, _NEEDS_TOKEN: a person's app token), a done one
    /// dismissed and gone from core's next answer. Skipped without one.
    func testRecordsFromACore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["NEEDS_SERVER"].flatMap(URL.init(string:)), let token = env["NEEDS_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_NEEDS_SERVER and TEST_RUNNER_NEEDS_TOKEN")
        }
        let api = API(baseURL: server, token: token)
        let model = AppModel(api: api)
        await model.loadNeedsRecords()
        print("NEEDS-CORE records:", model.needsRecords.map { "\($0.id) \($0.state) v\($0.version)" })
        let done = try XCTUnwrap(model.needsRecords.first(where: \.isDone), "seed a done record first")
        await model.markSeen(done)
        XCTAssertNil(model.notice, model.notice ?? "")
        let after = try await api.needsRecords()
        XCTAssertFalse(after.contains { $0.id == done.id }, "core took the seen: \(after.map(\.id))")
    }
}

/// Core, as far as Needs you's records go: you and your workspace, the records, and seen; every request noted.
private final class Core: ClientTransport, @unchecked Sendable {
    struct Sent { let method: String; let path: String; let body: Data }
    private let lock = NSLock()
    private var log: [Sent] = []
    private var _records: String
    private let seenStatus: Int
    /// how long the records take to come, and a seen's answer (seconds)
    private let wait: Double
    private let seenWait: Double
    /// what a GET of the records answers (500: core can't be reached)
    private var _getStatus = 200
    var sent: [Sent] { lock.withLock { log } }
    var records: String {
        get { lock.withLock { _records } }
        set { lock.withLock { _records = newValue } }
    }
    var getStatus: Int {
        get { lock.withLock { _getStatus } }
        set { lock.withLock { _getStatus = newValue } }
    }

    init(records: String, seenStatus: Int = 204, wait: Double = 0, seenWait: Double = 0) {
        _records = records
        self.seenStatus = seenStatus
        self.wait = wait
        self.seenWait = seenWait
    }

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        let data = body == nil ? Data() : try await Data(collecting: body!, upTo: 1 << 20)
        let path = baseURL.path + (request.path ?? "")
        lock.withLock { log.append(Sent(method: request.method.rawValue, path: path, body: data)) }
        if wait > 0, path.hasSuffix("/needRecords") { try await Task.sleep(for: .seconds(wait)) }
        if seenWait > 0, path.hasSuffix(":acknowledge") { try await Task.sleep(for: .seconds(seenWait)) }
        let (status, answer): (Int, String) = switch path {
        case Typed.mePath: (200, #"{"me": {"id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "example", "name": "Example", "role": "ROLE_OWNER"}]}}"#)
        case let p where p.hasSuffix("/needRecords"):
            getStatus == 200 ? (200, records) : (getStatus, #"{"error": {"code": "unavailable", "message": "core is down"}}"#)
        case let p where p.hasSuffix(":acknowledge"):
            seenStatus == 204 ? (200, "{}") : (seenStatus, #"{"error": {"code": "conflict", "message": "version: at most 3"}}"#)
        default: (404, #"{"error": {"code": "not_found", "message": "no such route"}}"#)
        }
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Data(answer.utf8)))
    }
}
