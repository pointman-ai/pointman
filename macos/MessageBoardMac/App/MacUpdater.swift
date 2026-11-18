import AppKit
import Foundation

/// The app's side of updating itself (MB-548; the steps are MacUpdates'): a check a minute after launch and every
/// four hours (ten minutes after one that failed) while `app.mac.updates` is on for this Mac, and whenever Check for
/// Updates… asks. A newer build is fetched and checked first, then offered once, quietly: the prompt (UpdatePrompt)
/// waits until no key has been pressed for a while and no reply is half typed. Restart Now swaps it in and opens it;
/// Later swaps it in when Pointman quits.
@MainActor @Observable
final class MacUpdater {
    static let shared = MacUpdater()

    enum State: Equatable {
        case idle
        case checking
        /// fetching this release and checking it
        case fetching(MacRelease)
        /// fetched and checked, at `app`: it goes in at Restart Now, or when Pointman quits after Later
        case ready(MacRelease, app: URL)
        /// putting it in place and opening it
        case restarting(MacRelease)
        /// the newest build is the one running (or older), as at `checked`
        case upToDate
        /// a step didn't work, and why: the running app stays as it is, or after the swap the new build is `installed`
        case failed(String)
        /// this build doesn't update itself, and why
        case notTheDownload(String)
    }

    private(set) var state: State = .idle
    /// the prompt's showing
    var prompting = false
    /// asked from the menu: the prompt shows each step and its end, not only a build that's ready
    private(set) var asked = false
    /// Later was picked for the build ready: it goes in when Pointman quits
    private(set) var atQuit = false
    private(set) var checked: Date?
    /// `app.mac.updates` as this Mac reads it (UpdatePrompt keeps it current)
    var automatic = true

    /// this app's build (CFBundleVersion) and where it is (keys-smoke's swap stand-in puts a build somewhere else)
    let running: String?
    var bundle: URL
    /// why this build doesn't update itself, or nil when it does (only the download's does: whyNot). This app's
    /// (`shared`) says it's still reading who signed it until `signer` has.
    private(set) var whyNot: String?
    /// where releases are listed, where builds are fetched to, and what they're checked for: the real ones, but in
    /// keys-smoke and tests
    var feed = MacUpdates.feed
    var cache = URL.cachesDirectory.appending(path: "\(MacUpdates.bundleID)/Updates")
    var checks = MacUpdates.Checks.download
    /// what Restart Now does with a build that's ready, in place of checking it once more and swapping it in:
    /// keys-smoke's stand-in
    @ObservationIgnored var install: ((MacRelease, URL) async throws -> Void)?
    /// what Restart Now (and Restart Pointman) do once the build is in place and the prompt has closed, in place of
    /// opening it after this app has quit and quitting: keys-smoke's and the tests' stand-in, given the build
    @ObservationIgnored var quit: (@MainActor (String) throws -> Void)?
    /// Restart Now waits this long for the prompt to close before it quits (AppKit ignores terminate while a sheet is
    /// up, MB-775), and this long for the quit, before it says this one didn't quit
    var closeFor: Duration = .seconds(2)
    var quitFor: Duration = .seconds(10)

    /// the first check, after launch, and the next ones
    static let first: Duration = .seconds(60)
    static let every: Duration = .seconds(4 * 60 * 60)
    /// the next after one that failed (MB-767): a Mac waking from sleep checks before its network is back ("This device
    /// is offline"), and GitHub refuses an address that has asked too often for a while (403). Four hours after each
    /// left the Air on an old build for hours.
    static let retry: Duration = .seconds(10 * 60)
    /// the prompt waits until no key has been pressed for this long
    var quietFor: TimeInterval = 30
    /// Return and Esc wait this long after it shows, so a key meant for something else doesn't answer it
    static let armAfter: Duration = .milliseconds(1200)

    @ObservationIgnored private var lastKey = Date.distantPast
    @ObservationIgnored private var keys: Any?
    @ObservationIgnored private var loop: Task<Void, Never>?
    @ObservationIgnored private var offering: Task<Void, Never>?
    /// this app's `whyNot`, once who signed it is read
    @ObservationIgnored private var signer: Task<Void, Never>?

    init(running: String?, bundle: URL, team: String?) {
        self.running = running
        self.bundle = bundle
        whyNot = Self.whyNot(team: team, bundle: bundle, running: running)
    }

    /// This Pointman. Who signed it is read in the background: its certificates are a trust evaluation, and on the main
    /// thread Security logs one as a runtime issue (MB-739: `shared` was made there, at every launch).
    private init() {
        running = Bundle.main.infoDictionary?["CFBundleVersion"] as? String
        bundle = Bundle.main.bundleURL
        whyNot = "Pointman is still reading who signed it."
        signer = Task { [weak self] in
            let team = await Task.detached { Keychain.signingTeam }.value
            guard let self else { return }
            whyNot = Self.whyNot(team: team, bundle: bundle, running: running)
        }
    }

    /// Why a build doesn't update itself, or nil: only the download's does, from where it was put. One built here
    /// (Xcode's, keys-smoke, an install script's) is signed by another team or ad hoc, and the download's in its place
    /// would change who macOS takes the app to be: its Keychain items and permissions.
    nonisolated static func whyNot(team: String?, bundle: URL, running: String?) -> String? {
        guard let running, MacUpdates.numbers(running) != nil else { return "This build of Pointman has no build number to compare." }
        guard team == MacUpdates.team else {
            let signed = team.map { "signed by team \($0)" } ?? "signed ad hoc"
            return "This Pointman was built on a Mac (\(signed)), not downloaded, so it doesn't update itself. The download from pointman.ai does."
        }
        guard !inTheDownload(bundle) else {
            return "Pointman is running from its download. Drag it into Applications and open it from there, and it updates itself."
        }
        return nil
    }

    /// Whether it runs where it was downloaded: macOS's read-only copy of an app opened there (App Translocation), or the
    /// disk image itself. The swap can't put a new build there. (ThisMacNode had this as inTheDownload until MB-557 made
    /// it inApplications, a stricter test the node needs and updates don't.)
    nonisolated static func inTheDownload(_ bundle: URL) -> Bool {
        if bundle.standardizedFileURL.path.contains("/AppTranslocation/") { return true }
        return (try? bundle.resourceValues(forKeys: [.volumeIsReadOnlyKey]))?.volumeIsReadOnly == true
    }

    /// The checks from now on: a minute after launch, then every four hours (ten minutes after a failed one), while
    /// `automatic`. And the keys pressed, for when the prompt may show.
    func start() {
        guard loop == nil else { return }
        keys = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            MainActor.assumeIsolated { MacUpdater.shared.lastKey = Date() }
            return event
        }
        loop = Task { [weak self] in
            try? await Task.sleep(for: Self.first)
            while !Task.isCancelled, let self {
                if self.automatic, self.whyNot == nil { await self.check() }
                try? await Task.sleep(for: Self.wait(after: self.state))
            }
        }
    }

    /// How long until the next check, after one that ended in `state`. `.checking` is Check for Updates…'s check still
    /// going (the loop's own returned at once): its end is read in ten minutes, whatever it finds.
    static func wait(after state: State) -> Duration {
        switch state {
        case .failed, .checking: return retry
        default: return every
        }
    }

    /// Checks for a newer build, and fetches and checks it. `asked` (Check for Updates…): the prompt shows at once,
    /// with each step and how it ended. Otherwise a build that's ready is offered once it's quiet, and nothing else
    /// shows (Settings › General says how the last check went).
    func check(asked: Bool = false) async {
        if asked {
            self.asked = true
            prompting = true
        }
        switch state {
        case .checking, .fetching, .restarting: return             // one at a time: the prompt shows this one
        default: break
        }
        if let signer { await signer.value }
        if let whyNot {
            state = .notTheDownload(whyNot)
            return
        }
        let was = state
        state = .checking
        checked = Date()
        do {
            guard let release = try await MacUpdates.latest(feed: feed), let running,
                  MacUpdates.isNewer(release.build, than: running) else {
                state = .upToDate
                return
            }
            if case .ready(let r, let app) = was, r == release, FileManager.default.fileExists(atPath: app.path) {
                state = was                                          // fetched already: Later stays Later
            } else {
                state = .fetching(release)
                atQuit = false
                let app = try await MacUpdates.prepare(release, in: cache, checks: checks)
                state = .ready(release, app: app)
            }
            if !prompting && !atQuit { offerWhenQuiet() }          // asked, the prompt shows it already
        } catch {
            state = .failed(LoadFailure(error).message)
            MacUpdates.log.error("UPDATE check failed: \(LoadFailure(error).message, privacy: .public)")
        }
    }

    /// The prompt, once no key has been pressed for `quietFor`, no reply is half typed and no other sheet is up.
    private func offerWhenQuiet() {
        offering?.cancel()
        offering = Task { [weak self] in
            while !Task.isCancelled, let self, case .ready = self.state, !self.prompting {
                if self.quiet() {
                    self.prompting = true
                    return
                }
                try? await Task.sleep(for: .seconds(2))
            }
        }
    }

    /// Whether the prompt may show now: never in the middle of a typed reply.
    func quiet(now: Date = Date()) -> Bool {
        guard now.timeIntervalSince(lastKey) >= quietFor, let window = PanelKeys.window, window.attachedSheet == nil else { return false }
        if let text = window.firstResponder as? NSTextView, text.isEditable, !text.string.isEmpty { return false }
        return true
    }

    /// Restart Now: the build ready swapped in, the prompt closed, and this app quit as the new one opens. If a step
    /// fails, or this one is still running `quitFor` after the quit, the prompt says why: it never sits at
    /// "Restarting…" for good (MB-775).
    func restartNow() {
        guard case .ready(let release, let app) = state else { return }
        state = .restarting(release)
        Task {
            do {
                if let install { try await install(release, app) } else { try await swapIn(release, app) }
                try await quitInto(release.build)
            } catch {
                failed(error)
            }
        }
    }

    /// Restart Pointman: the new build is installed but this one is still running (it didn't quit, or couldn't open
    /// the new one), so the same close-then-quit, quitting even if the new one won't open: then it opens by hand.
    func restartInstalled() {
        guard case .failed = state, let build = installed else { return }
        Task {
            do {
                try await quitInto(build, anyway: true)
            } catch {
                failed(error)
            }
        }
    }

    /// The prompt closed, then this app quit as `build` opens (`anyway`: quit even if it can't be opened). Still
    /// running `quitFor` after, it throws: the prompt says so rather than sitting at "Restarting…" for good (MB-775).
    private func quitInto(_ build: String, anyway: Bool = false) async throws {
        await closePrompt()
        if let quit { try quit(build) } else { try reopenAndQuit(build, anyway: anyway) }
        try? await Task.sleep(for: quitFor)
        throw MacUpdates.Problem("It didn't restart by itself.")
    }

    /// A step of Restart Now (or Restart Pointman) that didn't work: the prompt says why.
    private func failed(_ error: Error) {
        state = .failed(LoadFailure(error).message)
        MacUpdates.log.error("UPDATE didn't go in: \(LoadFailure(error).message, privacy: .public)")
        asked = true
        prompting = true
    }

    /// The build where this app was put, when it isn't the one running: a step after the swap that failed (it didn't
    /// quit, or couldn't open the new one) leaves the new build installed. Read from disk, not kept (MB-775).
    var installed: String? {
        guard let there = MacUpdates.bundleVersion(bundle), there != running else { return nil }
        return there
    }

    /// Later (or Esc): a build that's ready goes in when Pointman quits. Any other end of the prompt just closes it.
    func later() {
        prompting = false
        asked = false
        if case .ready = state { atQuit = true }
    }

    /// Checked once more and swapped in.
    private func swapIn(_ release: MacRelease, _ app: URL) async throws {
        let checks = checks, bundle = bundle, running = running ?? ""
        try await Task.detached {
            try MacUpdates.verify(app, build: release.build, checks: checks)
            try MacUpdates.swap(app, into: bundle, running: running)
        }.value
    }

    /// The prompt closed, and any sheet still up after `closeFor` ended: AppKit ignores terminate while a window has
    /// one, so the Air sat at "Restarting into Pointman 202610310503" with its new build in place (MB-775).
    private func closePrompt() async {
        prompting = false
        asked = false
        let until = ContinuousClock.now + closeFor
        while ContinuousClock.now < until, NSApp.windows.contains(where: { $0.attachedSheet != nil }) {
            try? await Task.sleep(for: .milliseconds(100))
        }
        for window in NSApp.windows {
            if let sheet = window.attachedSheet { window.endSheet(sheet) }
        }
    }

    /// Opened once this app has quit, and this app quit (`anyway`: even if it can't be opened).
    private func reopenAndQuit(_ build: String, anyway: Bool) throws {
        do {
            try MacUpdates.reopen(bundle, after: getpid())
        } catch {
            MacUpdates.log.error("UPDATE couldn't open \(build, privacy: .public) again: \(LoadFailure(error).message, privacy: .public)")
            guard anyway else { throw MacUpdates.Problem("It couldn't open itself (\(LoadFailure(error).message)).") }
        }
        MacUpdates.log.notice("UPDATE quitting into \(build, privacy: .public)")
        NSApp.terminate(nil)
    }

    /// As Pointman quits after Later: the build ready swapped in, its signature and team checked once more
    /// (Gatekeeper passed it when it was fetched; asked again here, a slow network would hold up the quit).
    func installAtQuit() {
        guard atQuit, case .ready(let release, let app) = state, let running else { return }
        do {
            try MacUpdates.verify(app, build: release.build, checks: .init(team: checks.team, gatekeeper: false))
            try MacUpdates.swap(app, into: bundle, running: running)
        } catch {
            MacUpdates.log.error("UPDATE at quit didn't go in: \(LoadFailure(error).message, privacy: .public)")
        }
    }

    /// Shows `release` as ready at `app`, for keys-smoke's checks and renders.
    func offer(_ release: MacRelease, app: URL) {
        state = .ready(release, app: app)
        atQuit = false
        offerWhenQuiet()
    }
}

extension MacRelease {
    /// When it was built: its build number is the time in UTC, yyyyMMddHHmm (release.sh).
    var built: Date? {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = "yyyyMMddHHmm"
        return build.count == 12 ? f.date(from: build) : nil
    }
}
