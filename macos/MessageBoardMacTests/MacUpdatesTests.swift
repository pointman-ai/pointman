import XCTest
@testable import Message_Board

/// The Mac app updating itself (MB-548): which build is newer, the list of releases, and a release fetched, checked
/// and swapped in, against a stand-in release (a stand-in app signed ad hoc, in a real DMG, listed in a file) in a
/// folder of the test's own: never /Applications, GitHub or the Keychain (codesign signs ad hoc).
final class MacUpdatesTests: XCTestCase {
    private var root: URL!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appending(path: "macupdates-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        let mount = root.appending(path: "cache")              // a DMG left mounted by a failed test
        for m in (try? FileManager.default.contentsOfDirectory(at: mount, includingPropertiesForKeys: nil)) ?? [] {
            _ = try? MacUpdates.run("/usr/bin/hdiutil", ["detach", m.appending(path: "mount").path, "-force"], "")
        }
        try? FileManager.default.removeItem(at: root)
    }

    // MARK: when it checks

    /// A failed check (offline at wake, GitHub's 403) is tried again in ten minutes, not four hours (MB-767).
    @MainActor
    func testAFailedCheckIsTriedAgainSoonerThanTheNext() {
        XCTAssertEqual(MacUpdater.wait(after: .failed("This device is offline.")), .seconds(10 * 60))
        XCTAssertEqual(MacUpdater.wait(after: .failed("GitHub's list of releases answered 403.")), MacUpdater.retry)
        XCTAssertEqual(MacUpdater.wait(after: .checking), MacUpdater.retry,
                       "Check for Updates… still going: the loop reads how it ended in ten minutes, not four hours")
        XCTAssertEqual(MacUpdater.wait(after: .upToDate), .seconds(4 * 60 * 60))
        XCTAssertEqual(MacUpdater.wait(after: .idle), MacUpdater.every)
        XCTAssertEqual(MacUpdater.wait(after: .notTheDownload("This build doesn't update itself.")), MacUpdater.every)
    }

    // MARK: which build is newer

    func testABuildIsNewerByItsNumber() {
        XCTAssertTrue(MacUpdates.isNewer("202610210530", than: "202610210520"))
        XCTAssertFalse(MacUpdates.isNewer("202610210520", than: "202610210530"))
        XCTAssertFalse(MacUpdates.isNewer("202610210530", than: "202610210530"), "the same build isn't newer")
        XCTAssertTrue(MacUpdates.isNewer("202610210530", than: "1"), "a build made here without a number (1) is older")
        XCTAssertTrue(MacUpdates.isNewer("1.10", than: "1.9"), "number by number, not as text")
        XCTAssertFalse(MacUpdates.isNewer("1.0", than: "1"))
        XCTAssertFalse(MacUpdates.isNewer("20261021a", than: "1"), "one that isn't numbers is never newer")
        XCTAssertFalse(MacUpdates.isNewer("202610210530", than: "dev"))
        XCTAssertFalse(MacUpdates.isNewer("", than: "1"))
        XCTAssertFalse(MacUpdates.isNewer("-1", than: "1"))
    }

    func testATagIsMarketingThenBuild() {
        XCTAssertEqual(MacUpdates.version(of: "mac-0.1.0-202610210530")?.marketing, "0.1.0")
        XCTAssertEqual(MacUpdates.version(of: "mac-0.1.0-202610210530")?.build, "202610210530")
        XCTAssertNil(MacUpdates.version(of: "cli-0.1.0-202610210530"))
        XCTAssertNil(MacUpdates.version(of: "mac-202610210530"))
        XCTAssertNil(MacUpdates.version(of: "mac-0.1.0-latest"))
    }

    func testTheNewestPublishedMacReleaseWithItsFiles() throws {
        func release(_ tag: String, draft: Bool = false, prerelease: Bool = false, sha: Bool = true) -> [String: Any] {
            let v = tag.dropFirst(4)
            var assets: [[String: Any]] = [["name": "Pointman-\(v).dmg", "browser_download_url": "https://example.com/\(tag)/Pointman-\(v).dmg", "size": 55_174_075],
                                           ["name": "Pointman.dmg", "browser_download_url": "https://example.com/\(tag)/Pointman.dmg", "size": 55_174_075]]
            if sha {
                assets.append(["name": "Pointman-\(v).dmg.sha256", "browser_download_url": "https://example.com/\(tag)/Pointman-\(v).dmg.sha256", "size": 98])
            }
            return ["tag_name": tag, "draft": draft, "prerelease": prerelease, "assets": assets]
        }
        let list = [release("mac-0.1.0-202610210103"), release("mac-0.1.0-202610230000", draft: true),
                    release("mac-0.1.0-202610220000", prerelease: true), release("mac-0.1.0-202610210900", sha: false),
                    release("cli-9.9.9-209912312359"), release("mac-0.1.0-202610210530"), release("mac-0.1.0-202610200805")]
        let newest = try MacUpdates.newest(in: JSONSerialization.data(withJSONObject: list))
        XCTAssertEqual(newest?.build, "202610210530", "not a draft, a prerelease, another kind or one without its .sha256")
        XCTAssertEqual(newest?.marketing, "0.1.0")
        XCTAssertEqual(newest?.dmgName, "Pointman-0.1.0-202610210530.dmg")
        XCTAssertEqual(newest?.dmg.absoluteString, "https://example.com/mac-0.1.0-202610210530/Pointman-0.1.0-202610210530.dmg")
        XCTAssertEqual(newest?.sha256.lastPathComponent, "Pointman-0.1.0-202610210530.dmg.sha256")
        XCTAssertEqual(newest?.size, 55_174_075)
        XCTAssertNil(try MacUpdates.newest(in: Data("[]".utf8)))
        XCTAssertThrowsError(try MacUpdates.newest(in: Data(#"{"message": "API rate limit exceeded"}"#.utf8)))
    }

    func testTheShaPublishedForTheDMG() {
        let hex = String(repeating: "ab", count: 32)
        XCTAssertEqual(MacUpdates.expectedSha("\(hex)  Pointman-0.1.0-1.dmg\n", for: "Pointman-0.1.0-1.dmg"), hex)
        XCTAssertEqual(MacUpdates.expectedSha("\(hex.uppercased()) *Pointman-0.1.0-1.dmg", for: "Pointman-0.1.0-1.dmg"), hex)
        XCTAssertEqual(MacUpdates.expectedSha(hex, for: "Pointman-0.1.0-1.dmg"), hex, "a bare sha-256")
        XCTAssertNil(MacUpdates.expectedSha("\(hex)  Pointman.dmg", for: "Pointman-0.1.0-1.dmg"), "another file's")
        XCTAssertNil(MacUpdates.expectedSha("abc  Pointman-0.1.0-1.dmg", for: "Pointman-0.1.0-1.dmg"))
        XCTAssertNil(MacUpdates.expectedSha("<html>Not Found</html>", for: "Pointman-0.1.0-1.dmg"))
    }

    // MARK: fetched and checked

    /// A stand-in checks as the download is checked but for the team and Gatekeeper, which an ad hoc signature can't pass.
    private let standIn = MacUpdates.Checks(team: nil, gatekeeper: false)

    func testAReleaseIsFetchedUnpackedAndChecked() async throws {
        let release = try standInRelease(build: "202610210530")
        let cache = root.appending(path: "cache")
        try FileManager.default.createDirectory(at: cache.appending(path: "202610200805"), withIntermediateDirectories: true)
        let app = try await MacUpdates.prepare(release, in: cache, checks: standIn)
        XCTAssertEqual(app, cache.appending(path: "202610210530/Pointman.app"))
        XCTAssertEqual(MacUpdates.bundleVersion(app), "202610210530")
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: cache.path), ["202610210530"], "an older build's folder goes")
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: app.deletingLastPathComponent().path), ["Pointman.app"],
                       "the DMG and its mount point go once it's out")
        XCTAssertFalse(mounted(), "the DMG is put away again")
        // fetched and checked already: kept, without fetching it again
        try FileManager.default.removeItem(at: release.dmg)
        let again = try await MacUpdates.prepare(release, in: cache, checks: standIn)
        XCTAssertEqual(again, app)
    }

    func testABadShaIsRefusedAndNothingIsKept() async throws {
        let release = try standInRelease(build: "202610210530", sha: String(repeating: "0", count: 64))
        let cache = root.appending(path: "cache")
        do {
            _ = try await MacUpdates.prepare(release, in: cache, checks: standIn)
            XCTFail("a DMG that isn't its published sha-256 went through")
        } catch {
            XCTAssertTrue(error.localizedDescription.contains("sha-256 is"), error.localizedDescription)
            XCTAssertTrue(error.localizedDescription.contains("not the 0000"), error.localizedDescription)
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: cache.appending(path: "202610210530").path))
        XCTAssertFalse(mounted())
    }

    func testASignatureNotTheTeamsIsRefused() async throws {
        let release = try standInRelease(build: "202610210530")
        let cache = root.appending(path: "cache")
        do {
            _ = try await MacUpdates.prepare(release, in: cache)        // the download's checks: Aurelio Inc.'s Developer ID
            XCTFail("an app signed ad hoc went through the download's checks")
        } catch {
            XCTAssertEqual(error.localizedDescription,
                           "The new Pointman is signed ad hoc, not by Aurelio Inc. (23RJZS8Y6M), so it wasn't used.")
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: cache.appending(path: "202610210530").path), "nothing kept")
        XCTAssertFalse(mounted())

        let app = try standInApp(build: "202610210530", in: root.appending(path: "other"))
        XCTAssertThrowsError(try MacUpdates.verify(app, build: "202610210530", checks: .init(team: "ABCDE12345", gatekeeper: false))) {
            XCTAssertEqual($0.localizedDescription, "The new Pointman is signed ad hoc, not by team ABCDE12345, so it wasn't used.")
        }
        XCTAssertEqual(MacUpdates.developerID("23RJZS8Y6M"), "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists"
                       + " and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"23RJZS8Y6M\"")
    }

    func testGatekeeperRefusesWhatItWouldntOpen() throws {
        let app = try standInApp(build: "202610210530", in: root)
        XCTAssertThrowsError(try MacUpdates.verify(app, build: "202610210530", checks: .init(team: nil, gatekeeper: true))) {
            XCTAssertTrue($0.localizedDescription.hasPrefix("Gatekeeper's check of the new Pointman didn't pass"), $0.localizedDescription)
        }
    }

    func testAChangedAppAnotherAppOrAnotherBuildIsRefused() throws {
        let changed = try standInApp(build: "202610210530", in: root.appending(path: "changed"))
        try Data("#!/bin/sh\necho changed\n".utf8).write(to: changed.appending(path: "Contents/Resources/run.sh"))
        XCTAssertThrowsError(try MacUpdates.verify(changed, build: "202610210530", checks: standIn)) {
            XCTAssertTrue($0.localizedDescription.hasPrefix("The new Pointman's signature doesn't check out"), $0.localizedDescription)
        }
        let other = try standInApp(build: "202610210530", in: root.appending(path: "other"), id: "com.example.other")
        XCTAssertThrowsError(try MacUpdates.verify(other, build: "202610210530", checks: standIn)) {
            XCTAssertEqual($0.localizedDescription, "The new app is com.example.other, not ai.aurelio.messageboard.mac, so it wasn't used.")
        }
        let older = try standInApp(build: "202610200805", in: root.appending(path: "older"))
        XCTAssertThrowsError(try MacUpdates.verify(older, build: "202610210530", checks: standIn)) {
            XCTAssertEqual($0.localizedDescription, "The new Pointman says it's build 202610200805, not 202610210530, so it wasn't used.")
        }
        XCTAssertThrowsError(try MacUpdates.verify(root.appending(path: "none.app"), build: "1", checks: standIn))
    }

    // MARK: swapped in

    func testTheSwapPutsTheNewBuildWhereTheRunningOneIs() async throws {
        let applications = root.appending(path: "Applications")
        let installed = try standInApp(build: "202610210520", in: applications)
        let new = try await MacUpdates.prepare(try standInRelease(build: "202610210530"), in: root.appending(path: "cache"), checks: standIn)
        try MacUpdates.swap(new, into: installed, running: "202610210520")
        XCTAssertEqual(MacUpdates.bundleVersion(installed), "202610210530")
        XCTAssertNoThrow(try MacUpdates.verify(installed, build: "202610210530", checks: standIn), "whole, signature and all")
        XCTAssertFalse(FileManager.default.fileExists(atPath: new.path), "the old build, swapped to where the new one was, is gone")
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: applications.path), ["Pointman.app"])
    }

    func testTheSwapLeavesABuildPutThereSince() async throws {
        let applications = root.appending(path: "Applications")
        let installed = try standInApp(build: "202610210525", in: applications)       // an install script's, since launch
        let new = try await MacUpdates.prepare(try standInRelease(build: "202610210530"), in: root.appending(path: "cache"), checks: standIn)
        XCTAssertThrowsError(try MacUpdates.swap(new, into: installed, running: "202610210520")) {
            XCTAssertTrue($0.localizedDescription.contains("is build 202610210525 now, not 202610210520"), $0.localizedDescription)
        }
        XCTAssertEqual(MacUpdates.bundleVersion(installed), "202610210525", "left as it is")
        XCTAssertEqual(MacUpdates.bundleVersion(new), "202610210530")
        XCTAssertThrowsError(try MacUpdates.swap(new, into: applications.appending(path: "Gone.app"), running: "202610210520"))
        XCTAssertEqual(MacUpdates.bundleVersion(new), "202610210530", "nothing moved")
    }

    func testAFailedSwapKeepsTheRunningApp() async throws {
        let applications = root.appending(path: "Applications")
        let installed = try standInApp(build: "202610210520", in: applications)
        let new = try await MacUpdates.prepare(try standInRelease(build: "202610210530"), in: root.appending(path: "cache"), checks: standIn)
        try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: applications.path)   // a folder it can't write
        defer { try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: applications.path) }
        XCTAssertThrowsError(try MacUpdates.swap(new, into: installed, running: "202610210520")) {
            XCTAssertTrue($0.localizedDescription.contains("couldn't be put in"), $0.localizedDescription)
            XCTAssertTrue($0.localizedDescription.hasSuffix("so this one stays."), $0.localizedDescription)
        }
        XCTAssertEqual(MacUpdates.bundleVersion(installed), "202610210520")
        XCTAssertNoThrow(try MacUpdates.verify(installed, build: "202610210520", checks: standIn), "the running app untouched")
    }

    // MARK: restarting into it

    /// Restart Now closes the prompt before it quits: AppKit ignores terminate while a sheet is up, and the Air sat at
    /// "Restarting into Pointman 202610310503" with its new build in place (MB-775). Still running after the quit, the
    /// prompt says the new build is installed (read from disk), and Restart Pointman closes it and quits again.
    @MainActor
    func testRestartNowClosesThePromptThenQuitsAndSaysWhenItDidnt() async throws {
        let applications = root.appending(path: "Applications")
        let bundle = try standInApp(build: "202610210520", in: applications)
        let updater = MacUpdater(running: "202610210520", bundle: bundle, team: MacUpdates.team)
        final class Quits { var prompting: [Bool] = [] }
        let quits = Quits(), release = standInListed(build: "202610210530")
        updater.install = { [self] _, _ in                       // the swap, as far as the disk shows it
            try FileManager.default.removeItem(at: bundle)
            try standInApp(build: "202610210530", in: applications)
        }
        updater.quit = { [unowned updater] _ in quits.prompting.append(updater.prompting) }
        updater.quitFor = .milliseconds(300)
        updater.offer(release, app: root.appending(path: "202610210530/Pointman.app"))
        updater.prompting = true
        updater.restartNow()
        XCTAssertEqual(updater.state, .restarting(release))
        for _ in 0..<50 where updater.state == .restarting(release) { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(quits.prompting, [false], "the prompt closed before the quit")
        XCTAssertEqual(updater.state, .failed("It didn't restart by itself."))
        XCTAssertTrue(updater.prompting, "it says so, rather than sitting at Restarting… for good")
        XCTAssertEqual(updater.installed, "202610210530")
        let prompt = UpdatePrompt(updater: updater)
        XCTAssertEqual(prompt.title, "Pointman 202610210530 is installed")
        XCTAssertEqual(prompt.detail, "It didn't restart by itself. Restart Pointman to use it.")

        updater.restartInstalled()                              // Restart Pointman: the same close, then quit
        for _ in 0..<50 where quits.prompting.count < 2 || !updater.prompting { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(quits.prompting, [false, false], "the prompt closed before this quit too")
        XCTAssertEqual(updater.state, .failed("It didn't restart by itself."))
        XCTAssertTrue(updater.prompting)
    }

    /// An install that fails never gets to the quit, says why, and the build on disk is still the one running.
    @MainActor
    func testAFailedInstallDoesntQuit() async throws {
        let bundle = try standInApp(build: "202610210520", in: root.appending(path: "Applications"))
        let updater = MacUpdater(running: "202610210520", bundle: bundle, team: MacUpdates.team)
        final class Quits { var count = 0 }
        let quits = Quits(), release = standInListed(build: "202610210530")
        updater.install = { _, _ in throw MacUpdates.Problem("The stand-in didn't swap anything.") }
        updater.quit = { _ in quits.count += 1 }
        updater.offer(release, app: root.appending(path: "202610210530/Pointman.app"))
        updater.prompting = true
        updater.restartNow()
        for _ in 0..<50 where updater.state == .restarting(release) { try await Task.sleep(for: .milliseconds(100)) }
        XCTAssertEqual(updater.state, .failed("The stand-in didn't swap anything."))
        XCTAssertEqual(quits.count, 0)
        XCTAssertTrue(updater.prompting)
        XCTAssertNil(updater.installed)
        let prompt = UpdatePrompt(updater: updater)
        XCTAssertEqual(prompt.title, "Pointman couldn't update")
        XCTAssertEqual(prompt.detail, "The stand-in didn't swap anything. The Pointman you have stays as it is.")
        updater.restartInstalled()                              // nothing new on disk: no Restart Pointman
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(quits.count, 0)
    }

    /// What's installed is read from disk: nothing when the bundle there is the build running, or can't be read.
    @MainActor
    func testInstalledIsTheBuildOnDiskWhenItIsntTheOneRunning() throws {
        let bundle = try standInApp(build: "202610210530", in: root.appending(path: "Applications"))
        XCTAssertEqual(MacUpdater(running: "202610210520", bundle: bundle, team: MacUpdates.team).installed, "202610210530")
        XCTAssertNil(MacUpdater(running: "202610210530", bundle: bundle, team: MacUpdates.team).installed)
        XCTAssertNil(MacUpdater(running: "202610210520", bundle: root.appending(path: "Gone.app"), team: MacUpdates.team).installed)
    }

    // MARK: stand-ins

    /// A release as the list gives it, with nothing behind it: for the prompt's steps, which never fetch.
    private func standInListed(build: String) -> MacRelease {
        MacRelease(tag: "mac-0.1.0-\(build)", marketing: "0.1.0", build: build, dmgName: "Pointman-0.1.0-\(build).dmg",
                   dmg: URL(string: "https://example.invalid/Pointman.dmg")!, sha256: URL(string: "https://example.invalid/Pointman.dmg.sha256")!,
                   size: 1)
    }

    /// Pointman.app as the build `build`, its executable a copy of /usr/bin/true, signed ad hoc (no Keychain), in `folder`.
    @discardableResult
    private func standInApp(build: String, in folder: URL, id: String = MacUpdates.bundleID) throws -> URL {
        let app = folder.appending(path: "Pointman.app"), contents = app.appending(path: "Contents")
        try FileManager.default.createDirectory(at: contents.appending(path: "MacOS"), withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: contents.appending(path: "Resources"), withIntermediateDirectories: true)
        let info: [String: Any] = ["CFBundleIdentifier": id, "CFBundleExecutable": "Pointman", "CFBundleName": "Pointman",
                                   "CFBundlePackageType": "APPL", "CFBundleShortVersionString": "0.1.0", "CFBundleVersion": build]
        try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0).write(to: contents.appending(path: "Info.plist"))
        try FileManager.default.copyItem(at: URL(filePath: "/usr/bin/true"), to: contents.appending(path: "MacOS/Pointman"))
        try Data("#!/bin/sh\necho stand-in\n".utf8).write(to: contents.appending(path: "Resources/run.sh"))
        try MacUpdates.run("/usr/bin/codesign", ["--force", "--deep", "--sign", "-", app.path], "Signing the stand-in ad hoc")
        return app
    }

    /// The stand-in app as release.sh publishes a build: in a DMG with a link to Applications, its .sha256 beside it
    /// (or `sha` instead), and GitHub's list of releases with it as a file, read back as the updater reads it.
    private func standInRelease(build: String, sha: String? = nil) throws -> MacRelease {
        let stage = root.appending(path: "stage-\(build)"), out = root.appending(path: "release-\(build)")
        try standInApp(build: build, in: stage)
        try FileManager.default.createSymbolicLink(at: stage.appending(path: "Applications"), withDestinationURL: URL(filePath: "/Applications"))
        try FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        let name = "Pointman-0.1.0-\(build).dmg", dmg = out.appending(path: name)
        try MacUpdates.run("/usr/bin/hdiutil", ["create", "-quiet", "-volname", "Pointman", "-srcfolder", stage.path, "-fs", "HFS+",
                                                "-format", "UDZO", "-ov", dmg.path], "Making the stand-in DMG")
        try FileManager.default.removeItem(at: stage)
        let shaFile = out.appending(path: name + ".sha256")
        let hex = try sha ?? MacUpdates.sha256(of: dmg)
        try Data("\(hex)  \(name)\n".utf8).write(to: shaFile)
        let list: [[String: Any]] = [["tag_name": "mac-0.1.0-\(build)", "draft": false, "prerelease": false, "assets": [
            ["name": name, "browser_download_url": dmg.absoluteString, "size": 1],
            ["name": name + ".sha256", "browser_download_url": shaFile.absoluteString, "size": 1],
        ]]]
        let feed = out.appending(path: "releases.json")
        try JSONSerialization.data(withJSONObject: list).write(to: feed)
        let read = try MacUpdates.newest(in: Data(contentsOf: feed))
        return try XCTUnwrap(read)
    }

    /// Whether a stand-in DMG is still mounted under this test's folder (by its own name: mount says /private/var).
    private func mounted() -> Bool {
        ((try? MacUpdates.run("/sbin/mount", [], "")) ?? "").contains(root.lastPathComponent)
    }
}
