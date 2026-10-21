import CryptoKit
import Foundation
import OSLog
import Security

// The Mac app updates itself from the download builds (James, thread 649: "can we also add in-app updates?"; MB-548).
// macos/Tools/release.sh publishes each one to pointman-ai/pointman-releases as mac-<version>: Pointman-<version>.dmg
// and its .sha256, the app in it signed as Developer ID by Aurelio Inc. (23RJZS8Y6M), notarised and stapled. Here:
// 1. the newest mac- release in GitHub's list is newer when its build number (CFBundleVersion, yyyyMMddHHmm) is;
// 2. its DMG is fetched to ~/Library/Caches, checked against the sha-256 published beside it, mounted where only this
//    sees it, and the app copied out;
// 3. that copy is checked before it's offered: its signature, strictly and everything inside it (codesign --verify
//    --deep --strict), signed as Developer ID by 23RJZS8Y6M, its bundle id and build, and Gatekeeper's assessment
//    (spctl). Again just before the swap;
// 4. the swap is one rename (renamex_np's RENAME_SWAP) with the running app's bundle, as long as that's still the
//    build running. The new one opens once this one has quit, and its launch starts This Mac's node again for the new
//    build (ThisMacNode.startAgainIfUpdated), as after any install.
// A step that fails leaves the running app as it is, and says why. The app's side (when, the prompt) is MacUpdater.

/// A download build of Pointman for Mac, as release.sh publishes it.
struct MacRelease: Equatable, Sendable {
    /// mac-0.1.0-202610210530
    let tag: String
    /// 0.1.0: its CFBundleShortVersionString
    let marketing: String
    /// 202610210530: its CFBundleVersion
    let build: String
    /// Pointman-0.1.0-202610210530.dmg
    let dmgName: String
    let dmg: URL
    let sha256: URL
    /// the DMG's bytes, as the list says
    let size: Int
}

enum MacUpdates {
    /// GitHub's list of the releases, newest first (public: no token)
    static let feed = URL(string: "https://api.github.com/repos/pointman-ai/pointman-releases/releases?per_page=20")!
    /// Aurelio Inc.'s team, whose Developer ID signs the download
    static let team = "23RJZS8Y6M"
    static let bundleID = "ai.aurelio.messageboard.mac"
    static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "updates")

    struct Problem: LocalizedError, Equatable {
        let errorDescription: String?
        init(_ text: String) { errorDescription = text }
    }

    // MARK: which build is newer

    /// Whether build `candidate` is newer than `running`: CFBundleVersions compared number by number
    /// ("202610210530", "1.2"). One that isn't numbers is never newer: nothing's offered rather than a guess.
    static func isNewer(_ candidate: String, than running: String) -> Bool {
        guard let a = numbers(candidate), let b = numbers(running) else { return false }
        for i in 0..<max(a.count, b.count) {
            let x = i < a.count ? a[i] : 0, y = i < b.count ? b[i] : 0
            if x != y { return x > y }
        }
        return false
    }

    /// "202610210530" → [202610210530], "1.2" → [1, 2]; nil for anything else.
    static func numbers(_ version: String) -> [UInt64]? {
        let parts = version.split(separator: ".", omittingEmptySubsequences: false)
        let out = parts.compactMap { p in p.allSatisfy { $0.isASCII && $0.isNumber } ? UInt64(p) : nil }
        return !parts.isEmpty && out.count == parts.count ? out : nil
    }

    /// "mac-0.1.0-202610210530" → ("0.1.0", "202610210530"): release.sh's tag, mac-<marketing>-<build>.
    static func version(of tag: String) -> (marketing: String, build: String)? {
        guard tag.hasPrefix("mac-"), let dash = tag.lastIndex(of: "-"), dash > tag.index(tag.startIndex, offsetBy: 3) else {
            return nil
        }
        let marketing = String(tag[tag.index(tag.startIndex, offsetBy: 4)..<dash]), build = String(tag[tag.index(after: dash)...])
        guard !marketing.isEmpty, numbers(build) != nil else { return nil }
        return (marketing, build)
    }

    // MARK: the list of releases

    /// The newest mac- release in GitHub's list (GET /repos/…/releases) that's published (not a draft or a
    /// prerelease) and has its DMG and .sha256. Nil when there's none.
    static func newest(in data: Data) throws -> MacRelease? {
        struct Asset: Decodable {
            let name: String
            let url: URL
            let size: Int
            enum CodingKeys: String, CodingKey {
                case name, size
                case url = "browser_download_url"
            }
        }
        struct Release: Decodable {
            let tag: String
            let draft: Bool
            let prerelease: Bool
            let assets: [Asset]
            enum CodingKeys: String, CodingKey {
                case draft, prerelease, assets
                case tag = "tag_name"
            }
        }
        let releases: [Release]
        do {
            releases = try JSONDecoder().decode([Release].self, from: data)
        } catch {
            throw Problem("GitHub's list of releases didn't read (\(error.localizedDescription)).")
        }
        var newest: MacRelease?
        for r in releases where !r.draft && !r.prerelease {
            guard let (marketing, build) = version(of: r.tag) else { continue }
            let name = "Pointman-\(marketing)-\(build).dmg"
            guard let dmg = r.assets.first(where: { $0.name == name }),
                  let sha = r.assets.first(where: { $0.name == name + ".sha256" }) else { continue }
            if let n = newest, !isNewer(build, than: n.build) { continue }
            newest = MacRelease(tag: r.tag, marketing: marketing, build: build, dmgName: name, dmg: dmg.url,
                                sha256: sha.url, size: dmg.size)
        }
        return newest
    }

    /// The newest release, from `feed`.
    static func latest(feed: URL = feed, session: URLSession = .shared) async throws -> MacRelease? {
        var request = URLRequest(url: feed, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 30)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        let (data, response) = try await session.data(for: request)
        try answered(response, "GitHub's list of releases")
        return try newest(in: data)
    }

    /// A web answer that isn't a 2xx, as a problem. A file's (tests' stand-in feed) has no status.
    private static func answered(_ response: URLResponse, _ what: String) throws {
        guard let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) else { return }
        throw Problem("\(what) answered \(http.statusCode).")
    }

    // MARK: fetching it

    /// The sha-256 a .sha256 file gives for `name` (shasum's "<hex>  <name>"); nil when it gives another file's or none.
    static func expectedSha(_ text: String, for name: String) -> String? {
        for line in text.split(whereSeparator: \.isNewline) {
            let parts = line.split(separator: " ", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            guard let hex = parts.first?.lowercased(), hex.count == 64, hex.allSatisfy(\.isHexDigit) else { continue }
            let file = parts.count > 1 ? parts[1].trimmingCharacters(in: CharacterSet(charactersIn: "*")) : name
            if file == name { return hex }
        }
        return nil
    }

    static func sha256(of file: URL) throws -> String {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        var hash = SHA256()
        while let chunk = try handle.read(upToCount: 1 << 20), !chunk.isEmpty {
            hash.update(data: chunk)
        }
        return hash.finalize().map { String(format: "%02x", $0) }.joined()
    }

    /// The release's DMG, in `folder`, once its sha-256 is the one published beside it. One that isn't is removed.
    static func fetch(_ release: MacRelease, into folder: URL, session: URLSession = .shared) async throws -> URL {
        let shaName = release.sha256.lastPathComponent
        let (text, shaAnswer) = try await session.data(from: release.sha256)
        try answered(shaAnswer, shaName)
        guard let want = expectedSha(String(decoding: text, as: UTF8.self), for: release.dmgName) else {
            throw Problem("\(shaName) gives no sha-256 for \(release.dmgName), so it wasn't fetched.")
        }
        let (downloaded, answer) = try await session.download(from: release.dmg)
        defer { try? FileManager.default.removeItem(at: downloaded) }
        try answered(answer, release.dmgName)
        let have = try sha256(of: downloaded)
        guard have == want else {
            throw Problem("The download's sha-256 is \(have), not the \(want) published with it, so it wasn't used.")
        }
        let dmg = folder.appending(path: release.dmgName)
        try? FileManager.default.removeItem(at: dmg)
        try FileManager.default.moveItem(at: downloaded, to: dmg)
        return dmg
    }

    /// Pointman.app out of the DMG into `folder`: mounted read-only where Finder doesn't show it, copied with ditto
    /// (as release.sh copies it), and put away again.
    static func unpack(_ dmg: URL, into folder: URL) throws -> URL {
        let mount = folder.appending(path: "mount"), app = folder.appending(path: "Pointman.app")
        try? FileManager.default.removeItem(at: app)
        try FileManager.default.createDirectory(at: mount, withIntermediateDirectories: true)
        try run("/usr/bin/hdiutil", ["attach", dmg.path, "-nobrowse", "-readonly", "-noautoopen", "-mountpoint", mount.path],
                "Opening the DMG")
        defer {
            if (try? run("/usr/bin/hdiutil", ["detach", mount.path], "")) == nil {
                _ = try? run("/usr/bin/hdiutil", ["detach", mount.path, "-force"], "")
            }
            try? FileManager.default.removeItem(at: mount)
        }
        let inside = mount.appending(path: "Pointman.app")
        guard FileManager.default.fileExists(atPath: inside.path) else { throw Problem("The DMG has no Pointman.app in it.") }
        try run("/usr/bin/ditto", [inside.path, app.path], "Copying Pointman out of the DMG")
        return app
    }

    // MARK: checking it

    /// What a build has to be to go in.
    struct Checks: Sendable {
        /// the team that signed it, as Developer ID: nil only for tests' stand-ins, signed ad hoc
        var team: String?
        /// Gatekeeper's assessment (spctl), which only a notarised Developer ID build passes
        var gatekeeper: Bool

        /// the download's: Aurelio Inc.'s Developer ID, notarised
        static let download = Checks(team: MacUpdates.team, gatekeeper: true)
    }

    /// Developer ID by `team`: Apple's anchor, its Developer ID intermediate and leaf, the leaf the team's (the
    /// requirement a Developer ID signature carries).
    static func developerID(_ team: String) -> String {
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists"
            + " and certificate leaf[field.1.2.840.113635.100.6.1.13] exists and certificate leaf[subject.OU] = \"\(team)\""
    }

    /// Whether `app` may go in as `build`: why not if not. Its signature, strictly and everything in it (codesign
    /// --verify --deep --strict), the team that signed it as Developer ID, its bundle id and build as signed, and
    /// Gatekeeper's assessment.
    static func verify(_ app: URL, build: String, checks: Checks = .download) throws {
        var code: SecStaticCode?
        guard SecStaticCodeCreateWithPath(app as CFURL, [], &code) == errSecSuccess, let code else {
            throw Problem("The new Pointman (\(app.lastPathComponent)) couldn't be read to check its signature.")
        }
        let strict = SecCSFlags(rawValue: SecCSFlags.RawValue(kSecCSCheckAllArchitectures | kSecCSStrictValidate | kSecCSCheckNestedCode))
        var error: Unmanaged<CFError>?
        guard SecStaticCodeCheckValidityWithErrors(code, strict, nil, &error) == errSecSuccess else {
            throw Problem("The new Pointman's signature doesn't check out (\(said(error))), so it wasn't used.")
        }
        var info: CFDictionary?
        SecCodeCopySigningInformation(code, SecCSFlags(rawValue: SecCSFlags.RawValue(kSecCSSigningInformation)), &info)
        let signed = info as? [String: Any] ?? [:]
        if let want = checks.team {
            let team = signed[kSecCodeInfoTeamIdentifier as String] as? String
            guard team == want else {
                let by = want == MacUpdates.team ? "Aurelio Inc. (\(want))" : "team \(want)"
                throw Problem("The new Pointman is signed \(team.map { "by team \($0)" } ?? "ad hoc"), not by \(by), so it wasn't used.")
            }
            var requirement: SecRequirement?
            guard SecRequirementCreateWithString(developerID(want) as CFString, [], &requirement) == errSecSuccess, let requirement,
                  SecStaticCodeCheckValidityWithErrors(code, strict, requirement, &error) == errSecSuccess else {
                throw Problem("The new Pointman isn't signed as Developer ID by \(want) (\(said(error))), so it wasn't used.")
            }
        }
        let id = signed[kSecCodeInfoIdentifier as String] as? String
        guard id == bundleID else { throw Problem("The new app is \(id ?? "unnamed"), not \(bundleID), so it wasn't used.") }
        let plist = signed[kSecCodeInfoPList as String] as? [String: Any]
        let version = plist?["CFBundleVersion"] as? String
        guard version == build else {
            throw Problem("The new Pointman says it's build \(version ?? "none"), not \(build), so it wasn't used.")
        }
        if checks.gatekeeper {
            try run("/usr/sbin/spctl", ["--assess", "--type", "execute", "-vv", app.path], "Gatekeeper's check of the new Pointman")
        }
    }

    private static func said(_ error: Unmanaged<CFError>?) -> String {
        guard let e = error?.takeRetainedValue() else { return "no reason given" }
        return (e as Error).localizedDescription
    }

    /// The team that signed the running app: nil when it's signed ad hoc, or not at all.
    static func runningTeam() -> String? {
        var me: SecCode?, code: SecStaticCode?, info: CFDictionary?
        guard SecCodeCopySelf([], &me) == errSecSuccess, let me, SecCodeCopyStaticCode(me, [], &code) == errSecSuccess, let code,
              SecCodeCopySigningInformation(code, SecCSFlags(rawValue: SecCSFlags.RawValue(kSecCSSigningInformation)), &info) == errSecSuccess
        else { return nil }
        return (info as? [String: Any])?[kSecCodeInfoTeamIdentifier as String] as? String
    }

    // MARK: putting it in

    /// A release fetched, unpacked and checked in `cache`/<build>, ready to swap in (other builds' folders there are
    /// removed). One fetched and checked before is checked again and kept. A step that fails throws why, and
    /// leaves nothing of it behind.
    static func prepare(_ release: MacRelease, in cache: URL, checks: Checks = .download,
                        session: URLSession = .shared) async throws -> URL {
        let files = FileManager.default
        try files.createDirectory(at: cache, withIntermediateDirectories: true)
        for old in (try? files.contentsOfDirectory(at: cache, includingPropertiesForKeys: nil)) ?? []
        where old.lastPathComponent != release.build {
            try? files.removeItem(at: old)
        }
        let folder = cache.appending(path: release.build), app = folder.appending(path: "Pointman.app")
        if files.fileExists(atPath: app.path), (try? verify(app, build: release.build, checks: checks)) != nil { return app }
        try? files.removeItem(at: folder)
        try files.createDirectory(at: folder, withIntermediateDirectories: true)
        do {
            let dmg = try await fetch(release, into: folder, session: session)
            let unpacked = try await Task.detached { try unpack(dmg, into: folder) }.value
            try? files.removeItem(at: dmg)
            try await Task.detached { try verify(unpacked, build: release.build, checks: checks) }.value
            log.notice("UPDATE \(release.build, privacy: .public) fetched and checked: \(unpacked.path, privacy: .public)")
            return unpacked
        } catch {
            try? files.removeItem(at: folder)
            throw error
        }
    }

    /// The CFBundleVersion of the app at `app`, read from its Info.plist as it is now (Bundle caches what it read).
    static func bundleVersion(_ app: URL) -> String? {
        guard let data = try? Data(contentsOf: app.appending(path: "Contents/Info.plist")),
              let plist = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any]
        else { return nil }
        return plist["CFBundleVersion"] as? String
    }

    /// `new` in place of `app`, in one rename that swaps the two (renamex_np's RENAME_SWAP: nothing half-copied, on
    /// one volume), as long as `app` is still build `running`: another build put there since (an install script's)
    /// stays. The old build, where the new one was, is removed after.
    static func swap(_ new: URL, into app: URL, running: String) throws {
        let there = bundleVersion(app)
        guard there == running else {
            throw Problem("\(app.path) is build \(there ?? "unknown") now, not \(running), the one running: it was replaced since, so it's left as it is.")
        }
        guard renamex_np(new.path, app.path, UInt32(RENAME_SWAP)) == 0 else {
            let why = String(cString: strerror(errno))
            throw Problem("The new Pointman couldn't be put in \(app.deletingLastPathComponent().path) (\(why)), so this one stays.")
        }
        try? FileManager.default.removeItem(at: new)
        log.notice("UPDATE swapped \(app.path, privacy: .public): build \(bundleVersion(app) ?? "?", privacy: .public) for \(running, privacy: .public)")
    }

    /// Opens `app` once process `pid` (this app) has quit: a shell that waits for it, a minute at most.
    static func reopen(_ app: URL, after pid: Int32) throws {
        let wait = Process()
        wait.executableURL = URL(filePath: "/bin/sh")
        wait.arguments = ["-c", "i=0; while /bin/kill -0 \"$1\" 2>/dev/null; do i=$((i+1)); [ $i -gt 600 ] && exit 1; /bin/sleep 0.1; done; exec /usr/bin/open \"$2\"",
                          "reopen", String(pid), app.path]
        try wait.run()
    }

    /// A tool's output; what it said last, as a problem, when it fails.
    @discardableResult
    static func run(_ tool: String, _ arguments: [String], _ what: String) throws -> String {
        let p = Process()
        p.executableURL = URL(filePath: tool)
        p.arguments = arguments
        let out = Pipe()
        p.standardOutput = out
        p.standardError = out
        try p.run()
        let data = out.fileHandleForReading.readDataToEndOfFile()
        p.waitUntilExit()
        let text = String(decoding: data, as: UTF8.self)
        guard p.terminationStatus == 0 else {
            let last = text.split(whereSeparator: \.isNewline).last.map(String.init) ?? "it exited \(p.terminationStatus)"
            throw Problem("\(what) didn't pass: \(last)")
        }
        return text
    }
}
