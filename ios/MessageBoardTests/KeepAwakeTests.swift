import XCTest
@testable import MessageBoard

/// Keep awake in the apps (MB-782): the mask each control sends, a conflict reloading, the status words from a table,
/// and who may change a machine's settings.
@MainActor
final class KeepAwakeTests: XCTestCase {
    private let utc = TimeZone(identifier: "UTC")!
    /// Sunday 1 Nov 2026, 08:00 UTC
    private let now = Date(timeIntervalSince1970: 1_793_520_000)

    private func node(_ keepAwake: KeepAwakeSettings? = KeepAwakeSettings(mode: .off), version: String? = "v1",
                      awake: AwakeStatus? = nil) -> NodeInfo {
        NodeInfo(node: "n-air", machine: "air", version: "0.4.8", via: "stream", online: true,
                 settings: keepAwake.map { NodeSettingsValue(keepAwake: $0) }, settingsVersion: version, awake: awake)
    }

    // MARK: masks

    func testEachControlSendsOnlyItsOwnPath() {
        let window = AwakeWindow(days: [1, 2], from: "08:00", to: "23:00")
        let session = AwakeSession(awake: true, until: now, by: "james", why: nil)
        let table: [(AwakeEdit, String)] = [
            (.mode(.always), "keep_awake.mode"),
            (.linger(1800), "keep_awake.linger"),
            (.windows([window]), "keep_awake.windows"),
            (.onBattery(true), "keep_awake.on_battery"),
            (.stopBelow(30), "keep_awake.stop_below_percent"),
            (.display(true), "keep_awake.display"),
            (.session(session), "keep_awake.session"),
            (.session(nil), "keep_awake.session"),
        ]
        for (edit, path) in table { XCTAssertEqual(edit.path, path) }
    }

    func testTheMessageCarriesOnlyTheChangedField() {
        XCTAssertEqual(AwakeEdit.mode(.always).message, KeepAwakeSettings(mode: .always))
        XCTAssertEqual(AwakeEdit.display(true).message, KeepAwakeSettings(display: true))
        XCTAssertEqual(AwakeEdit.session(nil).message, KeepAwakeSettings())          // the mask says "clear it"
        let kept = AwakeEdit.mode(.schedule).applied(to: KeepAwakeSettings(mode: .off, onBattery: true))
        XCTAssertEqual(kept.mode, .schedule)
        XCTAssertEqual(kept.onBattery, true)                                          // shown with the rest
    }

    // MARK: saving

    private final class Stub: @unchecked Sendable {
        var sent: [(String, KeepAwakeSettings, [String], String?)] = []
        var result: Result<AwakeWriteResult, AwakeWriteError> = .success(.queued(job: nil))
        var reloaded: NodeInfo?
        var jobs: [String: AwakeJobState] = [:]
    }

    private func editor(_ stub: Stub, node: NodeInfo) -> AwakeEditor {
        AwakeEditor(node: node, backend: AwakeBackend(
            write: { m, s, mask, v in
                stub.sent.append((m, s, mask, v))
                return try stub.result.get()
            },
            reload: { _ in stub.reloaded },
            job: { stub.jobs[$0] }))
    }

    func testASaveSendsTheMaskAndTheVersionItRead() async {
        let stub = Stub()
        let after = node(KeepAwakeSettings(mode: .working), version: "v2")
        stub.result = .success(.written(after))
        let e = editor(stub, node: node())
        await e.apply(.mode(.working))
        XCTAssertEqual(stub.sent.count, 1)
        XCTAssertEqual(stub.sent[0].0, "air")
        XCTAssertEqual(stub.sent[0].2, ["keep_awake.mode"])
        XCTAssertEqual(stub.sent[0].3, "v1")
        XCTAssertEqual(e.settings?.mode, .working)                      // the node's answer replaces what was shown
        XCTAssertEqual(e.node.settingsVersion, "v2")
        XCTAssertEqual(e.phase, .idle)
    }

    func testTwoQuickChangesBothLandTheSecondWithTheVersionTheFirstBroughtBack() async {
        let stub = Stub()
        var version = 1
        let e = AwakeEditor(node: node(), backend: AwakeBackend(
            write: { m, s, mask, v in
                stub.sent.append((m, s, mask, v))
                try await Task.sleep(for: .milliseconds(30))
                version += 1
                return .written(self.node(s, version: "v\(version)"))
            },
            reload: { _ in nil }, job: { _ in nil }))
        let a = Task { await e.apply(.mode(.working)) }
        await Task.yield()                                          // the first apply has queued its write before the second starts
        let b = Task { await e.apply(.display(true)) }
        _ = await (a.value, b.value)
        XCTAssertEqual(stub.sent.map(\.3), ["v1", "v2"])
        XCTAssertEqual(Set(stub.sent.map { $0.2.first ?? "" }), ["keep_awake.mode", "keep_awake.display"])
        XCTAssertEqual(e.phase, .idle)
        XCTAssertEqual(e.node.settingsVersion, "v3")
    }

    func testOnlyMacOSIsNamedMacOS() {
        XCTAssertEqual(AwakeWords.osName("darwin"), "macOS")
        XCTAssertNotEqual(AwakeWords.osName("linux"), "macOS")      // the battery footer drops "Low Power Mode…" for it
    }

    func testTheOSIsNamedFromThePlatformTheNodeReports() {
        XCTAssertEqual(AwakeWords.osName("darwin"), "macOS")
        XCTAssertEqual(AwakeWords.osName("linux"), "Linux")
        XCTAssertEqual(AwakeWords.osName(nil), "the system")
        XCTAssertEqual(AwakeMode.off.blurb(linger: 600, os: AwakeWords.osName("linux")), "It sleeps as Linux decides.")
    }

    func testAnOfflineMachineQueuesAndSaysSo() async {
        let stub = Stub()
        stub.result = .success(.queued(job: nil))
        let e = editor(stub, node: node())
        await e.apply(.display(true))
        XCTAssertEqual(e.phase, .queued)
        XCTAssertEqual(e.settings?.display, true)                        // shown as asked while it waits
    }

    func testAWaitingChangeEndsWhenItsJobIsDone() async throws {
        let stub = Stub()
        stub.result = .success(.queued(job: "job_1"))
        stub.jobs["job_1"] = .running
        stub.reloaded = node(KeepAwakeSettings(mode: .off, display: true), version: "v2")
        let e = editor(stub, node: node())
        await e.apply(.display(true))
        e.update(from: node())                                      // a Node event while the job still runs
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(e.phase, .queued)
        stub.jobs["job_1"] = .done
        e.update(from: node())
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(e.phase, .idle)
        XCTAssertEqual(e.settings?.display, true)                   // as the node wrote it
    }

    func testAWaitingChangeEndsOnItsJobsOwnEventWithNoNodeEventAfter() async throws {
        let stub = Stub()
        stub.result = .success(.queued(job: "job_1"))
        stub.jobs["job_1"] = .running
        stub.reloaded = node(KeepAwakeSettings(mode: .off, display: true), version: "v2")
        let e = editor(stub, node: node())
        await e.apply(.display(true))
        e.update(from: node())                                      // the node's report comes first, while the job still runs
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(e.phase, .queued)
        e.jobChanged("job_9")                                       // another job: nothing to read
        stub.jobs["job_1"] = .done
        e.jobChanged("job_1")                                       // only the job's event, no Node event after it
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(e.phase, .idle)
        XCTAssertEqual(e.settings?.display, true)
    }

    func testAWaitingChangeWhoseJobIsAlreadyDoneEndsWithNoEventAtAll() async throws {
        let stub = Stub()
        stub.result = .success(.queued(job: "job_1"))
        stub.jobs["job_1"] = .done                                  // its events came before core's answer did
        stub.reloaded = node(KeepAwakeSettings(mode: .off, display: true), version: "v2")
        let e = editor(stub, node: node())
        await e.apply(.display(true))
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(e.phase, .idle)
    }

    func testAWaitingChangeThatConflictsSaysSoAndShowsTheMachinesValue() async throws {
        let stub = Stub()
        stub.result = .success(.queued(job: "job_1"))
        stub.jobs["job_1"] = .conflict
        stub.reloaded = node(KeepAwakeSettings(mode: .always), version: "v9")
        let e = editor(stub, node: node())
        await e.apply(.mode(.working))                              // the job is read as soon as the change is waiting
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(e.phase, .conflict)
        XCTAssertEqual(e.settings?.mode, .always)
    }

    func testAWaitingChangeThatFailsPutsTheJobsWordsOnItsRow() async throws {
        let stub = Stub()
        stub.result = .success(.queued(job: "job_1"))
        stub.jobs["job_1"] = .failed("node.toml doesn't read")
        stub.reloaded = node()
        let e = editor(stub, node: node())
        await e.apply(.display(true))
        e.update(from: node())
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(e.phase, .failed(path: "keep_awake.display", message: "node.toml doesn't read"))
    }

    func testAConflictReloadsWhatTheMachineHasAndSaysSo() async {
        let stub = Stub()
        stub.result = .failure(.conflict)
        stub.reloaded = node(KeepAwakeSettings(mode: .always), version: "v9")
        let e = editor(stub, node: node())
        await e.apply(.mode(.working))
        XCTAssertEqual(e.phase, .conflict)
        XCTAssertEqual(e.settings?.mode, .always, "the change wasn't saved: it shows what the machine has now")
        XCTAssertEqual(e.node.settingsVersion, "v9")
    }

    func testAFailureStaysUnderItsControlAndRetries() async {
        let stub = Stub()
        stub.result = .failure(.failed("stop_below_percent must be at most 100"))
        let e = editor(stub, node: node())
        await e.apply(.stopBelow(300))
        XCTAssertEqual(e.phase, .failed(path: "keep_awake.stop_below_percent", message: "stop_below_percent must be at most 100"))
        XCTAssertNil(e.node.settings?.keepAwake?.stopBelowPercent)
        stub.result = .success(.written(node(KeepAwakeSettings(mode: .off, stopBelowPercent: 30), version: "v2")))
        await e.retry()
        XCTAssertEqual(stub.sent.last?.2, ["keep_awake.stop_below_percent"])
        XCTAssertEqual(e.phase, .idle)
    }

    func testASessionIsSentWithoutItsWriter() {
        let edit = AwakeEdit.session(AwakeSession(awake: true, until: now, by: "james", why: "rendering"))
        XCTAssertNil(edit.message.session?.by, "core records who asked")
        XCTAssertEqual(edit.message.session?.why, "rendering")
        XCTAssertEqual(edit.applied(to: nil).session?.by, "james", "shown as the person's until the node answers")
        XCTAssertNil(V1Models.keepAwake(edit.message).session?.by)
    }

    func testCoreSaysWhyA422() {
        XCTAssertEqual(BoardV1.refusal("this machine's node is too old to change its settings from here: update it"), .tooOld)
        XCTAssertEqual(BoardV1.refusal("node.toml doesn't read, so nothing was changed: line 7: expected a value"),
                       .unreadable("line 7: expected a value"))
        XCTAssertEqual(BoardV1.refusal("stop_below_percent must be at most 100"), .failed("stop_below_percent must be at most 100"))
    }

    func testAnUnreadableFileKeepsTheLastValuesAndRetries() async {
        let stub = Stub()
        stub.result = .failure(.unreadable("line 7: expected a value"))
        let e = editor(stub, node: node(KeepAwakeSettings(mode: .working)))
        await e.apply(.mode(.always))
        XCTAssertEqual(e.phase, .unreadable(why: "line 7: expected a value"))
        XCTAssertEqual(e.settings?.mode, .working, "the controls show the last known values")
        stub.result = .success(.written(node(KeepAwakeSettings(mode: .always), version: "v2")))
        await e.retry()
        XCTAssertEqual(e.phase, .idle)
        XCTAssertEqual(e.settings?.mode, .always)
    }

    func testTooOldIsTheNodeTooOldState() async {
        let stub = Stub()
        stub.result = .failure(.tooOld)
        let e = editor(stub, node: node())
        await e.apply(.mode(.always))
        XCTAssertEqual(e.phase, .tooOld)
        XCTAssertFalse(e.supported, "Update its node to change this here")
    }

    func testAQueuedChangeThatFailsAsTooOldShowsTheSameState() async {
        let stub = Stub()
        stub.result = .success(.queued(job: nil))
        let e = editor(stub, node: node())
        await e.apply(.display(true))
        XCTAssertEqual(e.phase, .queued)
        var back = node()
        back.kinds = ["node_ping"]                    // its node is back, taking jobs, none for settings
        e.update(from: back)
        XCTAssertEqual(e.phase, .tooOld)
        XCTAssertFalse(e.supported)
    }

    func testAMachineWithoutSettingsIsUnsupported() {
        XCTAssertFalse(editor(Stub(), node: node(nil, version: nil)).supported)
        XCTAssertTrue(editor(Stub(), node: node()).supported)
    }

    // MARK: words

    func testStatusWordsFromATable() {
        let in3h = now.addingTimeInterval(3 * 3600)
        let table: [(String, AwakeStatus?, KeepAwakeSettings?, String)] = [
            ("no status", nil, nil, "Sleeps as usual"),
            ("off", AwakeStatus(holding: false, mode: .off), KeepAwakeSettings(mode: .off), "Sleeps as usual"),
            ("agents", AwakeStatus(holding: true, mode: .working, why: "2 agent runs"), KeepAwakeSettings(mode: .working), "Kept awake · 2 agent runs"),
            ("no why", AwakeStatus(holding: true, mode: .always), KeepAwakeSettings(mode: .always), "Kept awake"),
            ("schedule", AwakeStatus(holding: true, mode: .schedule, why: "on a schedule till 23:00"), KeepAwakeSettings(mode: .schedule), "Kept awake · on a schedule till 23:00"),
            ("schedule with an end", AwakeStatus(holding: true, mode: .schedule, why: "on a schedule till 23:00", until: in3h), KeepAwakeSettings(mode: .schedule), "Kept awake on a schedule until 11:00"),
            ("working after the work", AwakeStatus(holding: true, mode: .working, why: "until 11:00", until: in3h), KeepAwakeSettings(mode: .working), "Kept awake until 11:00 · after the last work here"),
            ("outside the schedule", AwakeStatus(holding: false, mode: .schedule, until: now.addingTimeInterval(26 * 3600)), KeepAwakeSettings(mode: .schedule), "Sleeps as usual · its schedule starts again Mon 10:00"),
            ("session", AwakeStatus(holding: true, mode: .always, why: "until 11:00"), KeepAwakeSettings(mode: .off, session: AwakeSession(awake: true, until: in3h, by: "james", why: nil)), "Kept awake until 11:00"),
            ("session forever", AwakeStatus(holding: true, mode: .always), KeepAwakeSettings(session: AwakeSession(awake: true)), "Kept awake until you turn it off"),
            ("let it sleep", AwakeStatus(holding: false, mode: .off), KeepAwakeSettings(session: AwakeSession(awake: false, until: in3h)), "Asleep is allowed until 11:00"),
            ("battery", AwakeStatus(holding: false, mode: .always, blocked: "on battery (18%)"), KeepAwakeSettings(mode: .always), "Not now: on battery (18%)"),
            ("low power", AwakeStatus(holding: false, mode: .always, blocked: "Low Power Mode"), KeepAwakeSettings(mode: .always), "Not now: Low Power Mode"),
            ("tomorrow", AwakeStatus(holding: true, mode: .always), KeepAwakeSettings(session: AwakeSession(awake: true, until: now.addingTimeInterval(26 * 3600))), "Kept awake until Mon 10:00"),
        ]
        for (name, status, settings, words) in table {
            XCTAssertEqual(AwakeWords.status(status, settings: settings, now: now, zone: utc), words, name)
        }
    }

    func testATimeIsTheViewersZoneNeverTheMachinesInWhy() {
        // 15:30 UTC; the machine wrote "until 23:30 (@james)" in its own zone
        let end = Date(timeIntervalSince1970: 1_793_547_000)
        let status = AwakeStatus(holding: true, mode: .always, why: "until 23:30 (@james)", until: end)
        let tokyo = TimeZone(identifier: "Asia/Tokyo")!, london = TimeZone(identifier: "Europe/London")!
        let today = end.addingTimeInterval(-3600)
        XCTAssertEqual(AwakeWords.status(status, settings: nil, now: today, zone: london), "Kept awake until 15:30")
        XCTAssertEqual(AwakeWords.status(status, settings: nil, now: today, zone: tokyo), "Kept awake until Mon 00:30")
        for zone in [london, tokyo] {
            XCTAssertFalse(AwakeWords.status(status, settings: nil, now: today, zone: zone).contains("23:30"))
        }
    }

    func testOfflineSaysHoursAsAnH() {
        XCTAssertEqual(AwakeWords.ago(now.timeIntervalSince1970 - 3 * 3600, now: now), "3 h ago")
        XCTAssertEqual(AwakeWords.ago(now.timeIntervalSince1970 - 12 * 60, now: now), "12 min ago")
        XCTAssertEqual(AwakeWords.ago(now.timeIntervalSince1970 - 2 * 86400, now: now), "2 d ago")
    }

    func testOthersAndTheDetailLine() {
        let status = AwakeStatus(holding: true, mode: .working, why: "x", assertions: ["PreventUserIdleSystemSleep"], others: ["Amphetamine", "caffeinate"])
        XCTAssertEqual(AwakeWords.others(status), "also held by Amphetamine, caffeinate")
        XCTAssertNil(AwakeWords.others(AwakeStatus(holding: true)))
        XCTAssertEqual(AwakeWords.detail(status, settings: nil), "also held by Amphetamine, caffeinate")
        let session = KeepAwakeSettings(session: AwakeSession(awake: true, by: "shipwright", why: "releasing"))
        XCTAssertEqual(AwakeWords.detail(AwakeStatus(holding: true), settings: session), "@shipwright: releasing")
    }

    func testModeWordsAndSessionRows() {
        XCTAssertEqual(AwakeMode.picks.map(\.title), ["Off", "While agents work", "Always", "On a schedule"])
        XCTAssertEqual(AwakeMode.off.blurb(linger: 600), "It sleeps as macOS decides.")
        XCTAssertEqual(AwakeMode.working.blurb(linger: 600), "During runs, jobs, calls and terminals in use, and 10 min after.")
        XCTAssertEqual(AwakeWords.duration(3600), "1 h")
        XCTAssertEqual(AwakeWords.duration(5400), "1 h 30 min")
        let s = AwakeSession(awake: true, until: now.addingTimeInterval(3600), by: "james")
        XCTAssertEqual(AwakeWords.sessionTitle(s, now: now, zone: utc), "Until 09:00")
        XCTAssertEqual(AwakeWords.sessionTitle(AwakeSession(awake: false, until: now.addingTimeInterval(7200)), now: now, zone: utc), "Asleep allowed until 10:00")
        XCTAssertEqual(AwakeWindow(days: [1, 2, 3, 4, 5], from: "08:00", to: "23:00").words, "Mon–Fri 08:00 to 23:00")
        XCTAssertEqual(AwakeWindow(days: [1, 3], from: "09:00", to: "10:00").daysWords, "Mon, Wed")
        XCTAssertEqual(AwakeWindow(days: Array(1...7), from: "00:00", to: "23:59").daysWords, "Every day")
    }

    func testTheMark() {
        XCTAssertEqual(AwakeWords.mark(AwakeStatus(holding: true), settings: nil), .awake)
        XCTAssertEqual(AwakeWords.mark(AwakeStatus(holding: false, blocked: "on battery"), settings: nil), .blocked)
        XCTAssertEqual(AwakeWords.mark(AwakeStatus(holding: false), settings: KeepAwakeSettings(session: AwakeSession(awake: false))), .sleeping)
        XCTAssertNil(AwakeWords.mark(AwakeStatus(holding: false), settings: KeepAwakeSettings(mode: .off)))
        XCTAssertNil(AwakeWords.mark(nil, settings: nil))
    }

    // MARK: who may

    func testWhoMayChangeIt() {
        XCTAssertTrue(AwakeAccess.canChange(me: "james", approvedBy: "james", role: "member"))
        XCTAssertTrue(AwakeAccess.canChange(me: "ada", approvedBy: "james", role: "owner"))
        XCTAssertFalse(AwakeAccess.canChange(me: "ada", approvedBy: "james", role: "member"))
        XCTAssertFalse(AwakeAccess.canChange(me: "ada", approvedBy: nil, role: "member"))
        XCTAssertEqual(AwakeAccess.readOnlyWords(approvedBy: "james"),
                       "Only @james, who approved this machine, and the workspace's owners can change this.")
    }

    func testMachinesIsASettingsPage() {
        XCTAssertTrue(SettingsPage.all.contains(.machines))
        XCTAssertEqual(SettingsPage.groups[1], [.terminals, .agents, .machines, .security])
        XCTAssertEqual(SettingsPage(path: "machines"), .machines)
    }

    func testFailuresInTheRowsOwnWords() {
        XCTAssertEqual(AwakeFailureWords.plain(path: "keep_awake.stop_below_percent", message: "stop_below_percent must be at most 100"),
                       "The battery level must be 100% or less.")
        XCTAssertEqual(AwakeFailureWords.plain(path: "keep_awake.stop_below_percent", message: "stop_below_percent must be at least 5"),
                       "The battery level must be 5% or more.")
        let other = AwakeFailureWords.words(path: "keep_awake.display", message: "node said no")
        XCTAssertEqual(other.headline, "Couldn't change “Keep the display on”.")
        XCTAssertNil(other.detail)                                   // the node's own text never reaches the page
        let unknown = AwakeFailureWords.words(path: "keep_awake.unknown", message: "raw")
        XCTAssertEqual(unknown.headline, "Couldn't change that setting.")
        XCTAssertNil(unknown.detail)
    }
}
