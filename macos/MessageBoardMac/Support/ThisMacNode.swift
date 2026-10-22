import AppKit
import Foundation
import OSLog
import ServiceManagement
import SystemConfiguration

// This Mac's node, inside the app (James, thread 9927 [11581]: "the installable node+app"): Pointman from the
// download carries `pointman-node` in Contents/MacOS and its launchd job in Contents/Library/LaunchAgents
// (macos/Node, put there by macos/Tools/release.sh). Turning on Settings › Agents & Extensions › This Mac:
// 1. registers the job with SMAppService: one switch under Login Items (macOS may ask you to allow it there
//    first). launchd runs the node from then on, at login and again if it stops. The app has no App Sandbox for this:
//    macOS refuses a sandboxed app registering a job that isn't sandboxed (James, thread 1018 [13712]). It takes
//    over from a node `pointman init` set up here (`run --from-app`, node/src/cli/setup.rs), so two never run, and
//    on a Mac not set up yet it makes ~/.config/pointman and waits there, needing no token;
// 2. once the job runs, asks core for this Mac's node token, as a device of yours that's in (`POST /v1/me/nodes`,
//    platformer 9927 [11657]): core makes the machine, yours, and binds the token to it. Asked only now, so an app
//    quit while the job waits for Login Items leaves no token behind (loupe, [11845]);
// 3. at once runs the node's own `init` (`--no-service`, the token on stdin, out of `ps`), which writes agent.toml
//    there and pins your network's first device, as `pointman init` does from a terminal. The node waiting in step 1
//    then starts.
// A Mac whose node `pointman init` set up already keeps its agent.toml: only step 1 runs.
// On by default (James, thread 1018 [13711]): at launch, signed in, a Mac with no node here yet turns it on as the
// switch does, unless `app.mac.node` is off for it (its own layer, app.<device>.toml). See atLaunch.
// It comes back by itself (MB-557; James, thread 1018 [16916]: "our users will have no idea how to do this"): with
// This Mac on, the app registers the job again, as switching it off and on does, when its build isn't the one that
// registered it, or when launchd won't run the node (James's Air, [16912]: "spawn failed", exit 78, "needs LWCR
// update", while SMAppService said enabled). Once, then This Mac says so, with a button. See heal.

/// This Mac's node, as the app runs it.
@MainActor @Observable
final class ThisMacNode {
    static let shared = ThisMacNode()
    nonisolated static let label = "ai.aurelio.pointman.node"
    nonisolated static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "node")

    enum Status: Equatable {
        /// a build without the node (Xcode's, keys-smoke): release.sh's builds carry it
        case notCarried
        case off
        /// registered, and waiting for its switch under System Settings › General › Login Items
        case needsApproval
        case on
    }

    private(set) var status: Status = .notCarried
    /// agent.toml's `server`: this Mac has a node set up, by the app or by `pointman init`
    private(set) var setUpFor: String?
    private(set) var busy = false
    var problem: String?
    /// the problem is Login Items': its button shows, to allow Pointman there
    private(set) var problemIsLoginItems = false
    /// launchd won't run the node even after it was registered again: This Mac says so, with Start It Again
    private(set) var stopped = false
    /// it still runs another copy of Pointman's node after that: that copy, which This Mac names
    private(set) var otherCopy: String?

    let bundle: URL
    /// where it's set up: ~/.config/pointman/agent.toml (a stand-in one for keys-smoke's checks and renders)
    let toml: URL
    /// the job, with SMAppService and launchd (a stand-in in the tests)
    let job: NodeJob
    /// where the build that registered the job is kept
    let defaults: UserDefaults
    /// this app's build (CFBundleVersion)
    let build: String?
    /// the folders it registers the node from (applicationsFolders; stand-ins in keys-smoke and the tests)
    let applications: [URL]

    init(bundle: URL = Bundle.main.bundleURL, toml: URL = ThisMacNode.agentToml, job: NodeJob? = nil,
         defaults: UserDefaults = .standard, build: String? = ThisMacNode.appBuild,
         applications: [URL] = ThisMacNode.applicationsFolders) {
        self.bundle = bundle
        self.toml = toml
        self.job = job ?? AppJob()
        self.defaults = defaults
        self.build = build
        self.applications = applications
        // back from System Settings › Login Items, say: what's changed shows, and a setup waiting on it goes on
        NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil,
                                               queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
        refresh()
    }

    var plist: URL { Self.plist(in: bundle) }
    var program: URL { Self.program(in: bundle) }

    nonisolated static func plist(in bundle: URL) -> URL {
        bundle.appending(path: "Contents/Library/LaunchAgents/\(label).plist")
    }

    nonisolated static func program(in bundle: URL) -> URL { bundle.appending(path: "Contents/MacOS/pointman-node") }

    /// Whether this build has the node in it. Nothing else here is read when it hasn't: no SMAppService, no
    /// agent.toml (keys-smoke draws this page).
    var carried: Bool { Self.carries(bundle) }

    nonisolated static func carries(_ bundle: URL) -> Bool {
        FileManager.default.isExecutableFile(atPath: program(in: bundle).path)
            && FileManager.default.fileExists(atPath: plist(in: bundle).path)
    }

    /// Whether the running app carries the node: Settings' search finds This Mac only then (SettingsItem.shown).
    nonisolated static let inThisBuild = carries(Bundle.main.bundleURL)

    /// Whether it runs from Applications (/Applications, or ~/Applications). Anywhere else it never registers the node's
    /// job (MB-557, loupe 1018 [17259]): macOS's read-only copy of an app opened where it was downloaded (App
    /// Translocation) or the disk image itself can't ("Operation not permitted": James, 9793 [12816]), and a copy in
    /// Downloads or a build folder would take the node from the one in Applications (James's Air, [17257]).
    var inApplications: Bool { Self.inApplications(bundle, folders: applications) }

    nonisolated static func inApplications(_ bundle: URL, folders: [URL]) -> Bool {
        let parent = bundle.resolvingSymlinksInPath().deletingLastPathComponent().path
        return folders.contains { $0.resolvingSymlinksInPath().path == parent }
    }

    nonisolated static var applicationsFolders: [URL] { [URL(filePath: "/Applications"), home.appending(path: "Applications")] }

    static let moveFirst = "Open Pointman from Applications to run this Mac's node. Drag Pointman into Applications if "
        + "it isn't there, then open it from there."

    /// Your home folder, from the user database rather than HOME (in the App Sandbox Pointman had, HOME was its container).
    nonisolated static var home: URL {
        guard let pw = getpwuid(getuid()), let dir = pw.pointee.pw_dir else { return URL(filePath: NSHomeDirectory()) }
        return URL(filePath: String(cString: dir), directoryHint: .isDirectory)
    }

    nonisolated static var agentToml: URL { home.appending(path: ".config/pointman/agent.toml") }

    /// Whether a node is set up here already, by the app or by `pointman init` (mac-m4's): agent.toml is there.
    var setUpHere: Bool { FileManager.default.fileExists(atPath: toml.path) }

    /// What the app does with this Mac's node at launch (James, thread 1018 [13711]: on by default).
    enum AtLaunch: Equatable {
        case nothing
        /// turn it on, as the switch does
        case turnOn
        /// registered at an earlier launch and waiting for its switch under Login Items: set up once it's allowed
        case waitForLoginItems
        /// it would turn on, but the app doesn't run from Applications, where it registers the node from
        case moveFirst
    }

    /// At launch: on, unless this build doesn't carry the node, `app.mac.node` is off for this Mac (`wanted`), a node
    /// is set up here already (left as it is, as one `pointman init` set up), or it's on already. A job waiting for its
    /// switch under Login Items isn't registered again: the setup waits for it.
    nonisolated static func atLaunch(carried: Bool, status: Status, setUpHere: Bool, wanted: Bool,
                                     inApplications: Bool) -> AtLaunch {
        guard carried, wanted, !setUpHere else { return .nothing }
        switch status {
        case .notCarried: return .nothing
        case .needsApproval: return .waitForLoginItems
        case .off, .on: return inApplications ? .turnOn : .moveFirst      // on with no agent.toml: the app quit mid-setup
        }
    }

    func atLaunch(wanted: Bool) -> AtLaunch {
        refresh()
        return Self.atLaunch(carried: carried, status: status, setUpHere: setUpHere, wanted: wanted, inApplications: inApplications)
    }

    /// Whether this is the launch's first go at it: on at launch is tried once, never again until the next launch.
    func firstAtLaunch() -> Bool {
        defer { launched = true }
        return !launched
    }

    @ObservationIgnored private var launched = false

    /// What atLaunch says, done: turned on as by the switch, or the setup armed for when Login Items allows its job.
    func startAtLaunch(api: API, name: String, pin: NodePin, wanted: Bool) async {
        switch atLaunch(wanted: wanted) {
        case .turnOn:
            Self.log.notice("NODE on at launch, as \(name, privacy: .public)")
            await turnOn(api: api, name: name, pin: pin)
        case .waitForLoginItems:
            Self.log.notice("NODE at launch waits for Login Items, as \(name, privacy: .public)")
            waiting = (api, name, pin.fingerprint)
        case .nothing, .moveFirst:
            break
        }
    }

    /// The launch's prompt for Login Items: its job waits for its switch there, or macOS refused to add it.
    var asksForLoginItems: Bool { status == .needsApproval || problemIsLoginItems }

    func refresh() {
        guard carried else {
            status = .notCarried
            return
        }
        // never registered, a job reads as notFound as well as notRegistered (macOS 26): `carried` says it's here
        status = switch job.status {
        case .enabled: .on
        case .requiresApproval: .needsApproval
        default: .off
        }
        setUpFor = (try? String(contentsOf: toml, encoding: .utf8)).flatMap(Self.server(in:))
        if status == .on, setUpFor == nil, !busy, let w = waiting {      // allowed under Login Items since: once
            waiting = nil
            busy = true
            Task {
                do { try await setUp(api: w.api, name: w.name, pin: w.pin) } catch { await failed(error) }
                busy = false
                refresh()
            }
        }
    }

    /// agent.toml's `server`, if it has one.
    nonisolated static func server(in toml: String) -> String? {
        guard case .string(let s)? = (try? TOML.parse(toml))?["server"], !s.isEmpty else { return nil }
        return s
    }

    /// The machine this Mac's node is, as core names it (EXT-60: a `pane.controlled` names it): agent.toml's `name`,
    /// else this computer's name before its first dot, as the node takes it (node/src/config.rs). nil with no node set up.
    nonisolated static func machine(in toml: String?, host: String? = ProcessInfo.processInfo.hostName) -> String? {
        guard let toml else { return nil }
        if case .string(let s)? = (try? TOML.parse(toml))?["name"], !s.trimmingCharacters(in: .whitespaces).isEmpty {
            return s.trimmingCharacters(in: .whitespaces)
        }
        let short = host?.split(separator: ".").first.map(String.init)?.trimmingCharacters(in: .whitespaces)
        return short?.isEmpty == false ? short : nil
    }

    nonisolated static func machineHere() -> String? { machine(in: try? String(contentsOf: agentToml, encoding: .utf8)) }

    /// Whether `server` is the board at `url`: the same scheme, host and port.
    nonisolated static func same(_ server: String, _ url: URL) -> Bool {
        guard let a = URL(string: server) else { return false }
        return a.scheme == url.scheme && a.host() == url.host() && (a.port ?? 0) == (url.port ?? 0)
    }

    /// What this Mac is called among your machines: its name (System Settings › General › About, "James's MacBook
    /// Air"), as a node's name is written: lowercase letters, digits, - and _, at most 32 (macnodes, 9927 [11802];
    /// James, 1018 [13711]). "James's MacBook Air" is jamess-macbook-air.
    nonisolated static func suggestedName(_ computer: String? = SCDynamicStoreCopyComputerName(nil, nil) as String?) -> String {
        var out = ""
        for c in (computer ?? "").folding(options: .diacriticInsensitive, locale: nil).lowercased() {
            if c.isASCII && (c.isLetter || c.isNumber || c == "_") {
                out.append(c)
            } else if c == "'" || c == "\u{2019}" {
                continue                                                    // James's: jamess, as macOS's own host name has it
            } else if !out.isEmpty && out.last != "-" {
                out.append("-")
            }
        }
        while out.count > 32 || out.hasSuffix("-") { out.removeLast() }     // core keeps 32 (sessions.clean_machine)
        return out.isEmpty ? "mac" : out
    }

    /// Turns it on: the job (step 1), then, once it runs, a node set up for `api`'s board (steps 2 and 3), unless
    /// agent.toml is there. A job waiting for its switch under Login Items goes on from refresh(), while the app's
    /// open; quit before that, the switch reads off and turning it on again finishes it.
    func turnOn(api: API, name: String, pin: NodePin) async {
        busy = true
        problem = nil
        problemIsLoginItems = false
        defer {
            busy = false
            refresh()
        }
        do {
            guard inApplications else { throw Problem(Self.moveFirst) }
            if let server = setUpFor, !Self.same(server, api.baseURL) {
                throw Problem("This Mac's node is set up for \(URL(string: server)?.host() ?? server), not this board.")
            }
            try await register()
            guard setUpFor == nil else { return }
            guard job.status == .enabled else {
                waiting = (api, name, pin.fingerprint)
                return
            }
            try await setUp(api: api, name: name, pin: pin.fingerprint)
        } catch {
            await failed(error)
        }
    }

    /// Set up once its job runs (loupe, [11845]): what turnOn was given, while the job waits for Login Items.
    @ObservationIgnored private var waiting: (api: API, name: String, pin: String?)?

    /// Steps 2 and 3, with the job running: the node has made agent.toml's folder, core makes the token, and
    /// init writes agent.toml there.
    private func setUp(api: API, name: String, pin: String?) async throws {
        let folder = Self.agentToml.deletingLastPathComponent().path
        for _ in 0..<60 where !FileManager.default.fileExists(atPath: folder) {
            try await Task.sleep(for: .milliseconds(500))
        }
        guard FileManager.default.fileExists(atPath: folder) else {
            throw Problem("This Mac's node didn't start, so its settings folder isn't there (~/Library/Logs/message-board-node.log says why).")
        }
        // a token core made for a setup whose init failed: kept for the retry, or the name would be taken (loupe, [11855])
        var (named, token) = (name, "")
        if let m = made, m.server == api.baseURL {
            (named, token) = (m.name, m.token)
        } else {
            (named, token) = try await Self.newNode(named: name, api: api)
        }
        made = (named, api.baseURL, token)
        try await Self.initNode(program: program, server: api.baseURL.absoluteString, token: token, name: named, pin: pin)
        made = nil
    }

    /// This Mac's node token while init hasn't taken it, with its name: only in memory, while the app's open.
    @ObservationIgnored private var made: (name: String, server: URL, token: String)?

    /// A setup that didn't finish takes its running job out again, so the switch is off and turning it on tries
    /// again. One waiting for your OK under Login Items stays: taking it out undid the OK before you could give it.
    private func failed(_ error: Error) async {
        problem = LoadFailure(error).message
        problemIsLoginItems = (error as? Problem)?.code == "login_items"
        Self.log.error("NODE didn't turn on: \(LoadFailure(error).message, privacy: .public)")
        if setUpFor == nil, Self.takesOutAfterFailing(job.status) {
            try? await job.unregister()
        }
    }

    /// Whether a setup that failed takes its job out: only one launchd runs. One waiting for approval stays, and
    /// one that isn't there has nothing to take out (asking answers "Operation not permitted" too).
    nonisolated static func takesOutAfterFailing(_ status: SMAppService.Status) -> Bool { status == .enabled }

    /// Whether register()'s error, with the status it leaves, is really a no. The first time on a Mac, macOS
    /// answers "Operation not permitted" in the same instant it makes the item and waits for your OK under Login
    /// Items (James's MacBook Air, thread 9793 [13240]): that's requiresApproval, the switch's own state, not a no.
    nonisolated static func registerRefused(_ status: SMAppService.Status) -> Bool {
        status != .requiresApproval && status != .enabled
    }

    /// The job, with launchd. Waiting for its switch under Login Items isn't a problem: refresh() shows it.
    private func register() async throws {
        do {
            try job.register()
        } catch {
            // waiting for its switch, or registered already (a setup the app quit during): not a problem. The status
            // can take a moment to say it's waiting, so it's read again for up to 3 s before the error counts
            for _ in 0..<12 where Self.registerRefused(job.status) {
                try? await Task.sleep(for: .milliseconds(250))
            }
            guard !Self.registerRefused(job.status) else {
                Self.log.error("NODE register failed: \(String(describing: error), privacy: .public)")
                throw Problem("macOS didn't let Pointman add this Mac's node under Login Items (\(LoadFailure(error).message)). "
                              + "Check that Pointman is allowed in System Settings › General › Login Items & Extensions, then turn this on again.",
                              code: "login_items")
            }
        }
        let state = String(describing: job.status)
        Self.log.notice("NODE registered \(Self.label, privacy: .public): \(state, privacy: .public)")
        defaults.set(build, forKey: Self.registeredForKey)       // launchd runs this build's node now
    }

    /// The app's build that last registered the node's job.
    nonisolated static let registeredForKey = "nodeRegisteredForBuild"
    nonisolated static var appBuild: String? { Bundle.main.infoDictionary?["CFBundleVersion"] as? String }

    // MARK: coming back by itself (MB-557)

    /// What a look at the job does.
    enum Heal: Equatable {
        case nothing
        /// unregistered and registered again, as switching This Mac off and on does
        case reRegister(Why)
        /// still not running after that: This Mac says so, with Start It Again, and nothing more is tried
        case tell
    }

    enum Why: String {
        /// another build registered it: a reinstall, a download over the old app, an in-app update. launchd keeps
        /// what it was given at registering, the old node or its old signature (James's Air, 1018 [16912])
        case newBuild = "a new build"
        /// launchd won't run it, or it hasn't run for a while
        case notRunning = "not running"
        /// it runs another copy of Pointman's node: an older one, registered from elsewhere (James's Air, [17257])
        case otherCopy = "another copy's"
        /// Start It Again, on This Mac
        case yours = "asked to"
    }

    /// The look's decision. Only with This Mac on (its job registered and enabled) and set up (agent.toml): a Mac with
    /// it off, waiting for Login Items, mid-setup, or with a node `pointman init` set up outside the app and This Mac
    /// off, is left alone, and so is a copy of the app outside Applications. A new build registers it again; else a
    /// job running another copy's node (`bundle` is this one's), or one launchd won't run (`job`, nil when launchctl
    /// couldn't say), does, unless that was tried already and didn't take (`gaveUp`): never in a loop.
    nonisolated static func heal(carried: Bool, status: Status, setUpHere: Bool, inApplications: Bool, bundle: URL,
                                 build: String?, registeredFor: String?, job: LaunchdJob?, gaveUp: Bool) -> Heal {
        guard carried, status == .on, setUpHere, inApplications else { return .nothing }
        let newBuild = build != nil && registeredFor != build
        let down = job?.down == true, elsewhere = job?.runsElsewhere(than: bundle) == true
        guard !gaveUp else { return down || elsewhere ? .tell : .nothing }
        if newBuild { return .reRegister(.newBuild) }
        if elsewhere { return .reRegister(.otherCopy) }
        return down ? .reRegister(.notRunning) : .nothing
    }

    /// Whether the last registering didn't get the node running: no more tries by itself until it's seen running, or
    /// you press Start It Again.
    @ObservationIgnored private var gaveUp = false
    /// the look under way, which a launch's turning on waits for
    @ObservationIgnored private(set) var healing: Task<Void, Never>?
    @ObservationIgnored private var lastLook: Date?
    /// Registering again left the job waiting for your OK under Login Items: the launch's sheet asks for it.
    @ObservationIgnored private(set) var healAsksForLoginItems = false
    /// How long a job between two runs (stopped, not refused) is given before it counts as down: launchd starts a
    /// KeepAlive job again 10 s after it stops.
    @ObservationIgnored var settle: Duration = .seconds(12)
    /// How often, and how many times, launchd is asked whether the node runs, after registering it again.
    @ObservationIgnored var poll: (every: Duration, times: Int) = (.milliseconds(500), 30)

    /// Looks at the job and brings the node back if it needs it: at launch (with or without a window), and when the
    /// app comes to the front (healIfDue).
    func heal() async {
        if let healing { return await healing.value }
        lastLook = .now
        let task = Task { await look() }
        healing = task
        await task.value
        healing = nil
    }

    /// heal, unless there's been a look in the last 5 minutes.
    func healIfDue() async {
        guard lastLook.map({ Date.now.timeIntervalSince($0) > 300 }) ?? true else { return }
        await heal()
    }

    /// Start It Again, on This Mac: registered again whatever was tried before.
    func startAgain() async {
        refresh()
        guard carried, status == .on, inApplications, !busy else { return }
        await reRegister(.yours, before: await job.launchd())
    }

    private func look() async {
        refresh()
        guard !busy else { return }
        let registeredFor = defaults.string(forKey: Self.registeredForKey)
        func decide(_ said: LaunchdJob?) -> Heal {
            Self.heal(carried: carried, status: status, setUpHere: setUpHere, inApplications: inApplications, bundle: bundle,
                      build: build, registeredFor: registeredFor, job: said, gaveUp: gaveUp)
        }
        guard decide(.failed) != .nothing else { return }       // nothing launchd says would change it
        var said: LaunchdJob?
        if decide(nil) == .nothing {                                     // it's launchd's word that decides
            said = await job.launchd()
            if said?.between == true {
                try? await Task.sleep(for: settle)
                said = await job.launchd()
            }
            if let said, ours(said) {
                gaveUp = false
                stopped = false
                otherCopy = nil
            }
        }
        refresh()                                                        // switched off meanwhile, say
        guard !busy else { return }
        switch decide(said) {
        case .nothing:
            break
        case .tell:
            stopped = true
            otherCopy = said.flatMap { $0.runsElsewhere(than: bundle) ? $0.copy : nil }
            Self.log.error("NODE not back: launchd says \(said?.summary ?? "nothing", privacy: .public), program \(said?.program ?? "?", privacy: .public)")
        case .reRegister(let why):
            await reRegister(why, before: said)
        }
    }

    /// Unregistered and registered again, so launchd takes the node as this app has it, signature and all, then
    /// asked until it runs. One that doesn't is told on This Mac, and not tried again by itself.
    private func reRegister(_ why: Why, before: LaunchdJob?) async {
        busy = true
        problem = nil
        problemIsLoginItems = false
        defer {
            busy = false
            refresh()
        }
        Self.log.notice("NODE registering again (\(why.rawValue, privacy: .public)): launchd says \(before?.summary ?? "nothing", privacy: .public)")
        do {
            try await job.unregister()
        } catch {
            Self.log.error("NODE unregister failed: \(String(describing: error), privacy: .public)")
        }
        do {
            try await register()
        } catch {
            gaveUp = true
            problem = LoadFailure(error).message
            problemIsLoginItems = (error as? Problem)?.code == "login_items"
            healAsksForLoginItems = problemIsLoginItems
            return
        }
        if job.status == .requiresApproval {                 // macOS wants your OK again: its switch, not a failure
            healAsksForLoginItems = true
            return
        }
        var after: LaunchdJob?
        for _ in 0..<poll.times {
            after = await job.launchd()
            if after?.running == true || after?.spawnFailed == true { break }
            try? await Task.sleep(for: poll.every)
        }
        gaveUp = !(after.map { ours($0) } ?? false)
        stopped = gaveUp
        otherCopy = gaveUp ? after.flatMap { $0.runsElsewhere(than: bundle) ? $0.copy : nil } : nil
        if gaveUp {
            Self.log.error("NODE not back after registering again: launchd says \(after?.summary ?? "nothing", privacy: .public), program \(after?.program ?? "?", privacy: .public)")
        } else {
            Self.log.notice("NODE running again (\(why.rawValue, privacy: .public))")
        }
    }

    /// Whether launchd runs this copy's node: running, and not from another copy.
    private func ours(_ said: LaunchdJob) -> Bool { said.running && !said.runsElsewhere(than: bundle) }

    static let stoppedText = "This Mac's node isn't running: macOS won't start it, even after Pointman added it again. "
        + "Start it again, and if it still won't run, download Pointman again and replace this copy."

    nonisolated static func otherCopyText(_ copy: String) -> String {
        "This Mac's node runs from another copy of Pointman, at \(copy), not from this one. Remove that copy, then Start It Again."
    }

    /// Turns it off: launchd stops the node and won't start it at login. agent.toml stays, for turning it on again.
    func turnOff() async {
        busy = true
        problem = nil
        defer {
            busy = false
            refresh()
        }
        do {
            try await job.unregister()
        } catch {
            problem = LoadFailure(error).message
        }
    }

    func openLoginItems() {
        SMAppService.openSystemSettingsLoginItems()
    }

    struct Problem: LocalizedError {
        let errorDescription: String?
        /// core's error code, when core said no
        var code: String?
        init(_ text: String, code: String? = nil) {
            errorDescription = text
            self.code = code
        }
    }

    /// This Mac's node token, from core (`POST /v1/me/nodes`): the machine it makes is yours, and the token is
    /// bound to it. Core's message when it says no (the name's taken, five machines already).
    nonisolated static func newNode(name: String, api: API) async throws -> String {
        let req = try DeviceRegistration.request("POST", "v1/me/nodes", ["name": name], api: api)
        let (data, response) = try await API.session.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        struct Made: Decodable { let token: String }
        struct Envelope: Decodable { struct E: Decodable { let code: String?; let message: String }; let error: E }
        guard (200..<300).contains(status), let made = try? JSONDecoder().decode(Made.self, from: data) else {
            let said = (try? JSONDecoder().decode(Envelope.self, from: data))?.error
            throw Problem(said?.message ?? "Core answered \(status).", code: said?.code)
        }
        return made.token
    }

    /// The token for this Mac under its name, or the name with -2, -3 … -9 while another machine in the workspace
    /// has it (core's `machine_exists`): the name it got, and the token.
    nonisolated static func newNode(named name: String, api: API) async throws -> (String, String) {
        try await numbered(name) { try await newNode(name: $0, api: api) }
    }

    /// `make` with `name`, then with `name`-2 to -9 while core answers `machine_exists`: the name it took, and what
    /// it made. Any other no stops at once.
    nonisolated static func numbered<T>(_ name: String, _ make: (String) async throws -> T) async throws -> (String, T) {
        for n in 1...9 {
            let tried = n == 1 ? name : withNumber(name, n)
            do {
                return (tried, try await make(tried))
            } catch let p as Problem where p.code == "machine_exists" {
                continue
            }
        }
        throw Problem("\(name) and \(withNumber(name, 2)) to -9 are all taken among your machines in this workspace.",
                      code: "machine_exists")
    }

    /// `name`-`n`, within core's 32 characters.
    nonisolated static func withNumber(_ name: String, _ n: Int) -> String {
        var cut = String(name.prefix(32 - 1 - String(n).count))
        while cut.hasSuffix("-") { cut.removeLast() }
        return "\(cut)-\(n)"
    }

    /// The arguments the node's `init` is run with: no service (the app's job is the service), the home folder
    /// as what `pointman push` publishes from, and the device to pin when there's one.
    nonisolated static func initArguments(server: String, name: String, root: URL, pin: String?) -> [String] {
        var args = ["init", "--server", server, "--token", "-", "--node", name, "--root", root.path, "--no-service"]
        if let pin { args += ["--trust-device", pin] }
        return args
    }

    /// `pointman-node init`, with your real HOME so it writes ~/.config/pointman. What it
    /// said when it fails.
    nonisolated static func initNode(program: URL, server: String, token: String, name: String,
                                     pin: String?) async throws {
        let p = Process()
        p.executableURL = program
        p.arguments = initArguments(server: server, name: name, root: home, pin: pin)
        p.environment = ["HOME": home.path, "USER": NSUserName(), "LOGNAME": NSUserName(), "LANG": "en_US.UTF-8",
                         "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"]
        let said = Pipe()
        p.standardOutput = said
        p.standardError = said
        let input = Pipe()                                // the token, where `ps` can't show it
        p.standardInput = input
        let reader = said.fileHandleForReading
        let reading = Task.detached { reader.readDataToEndOfFile() }     // as it comes: a full pipe would stop init
        let status: Int32 = try await withCheckedThrowingContinuation { done in
            p.terminationHandler = { done.resume(returning: $0.terminationStatus) }
            do {
                do {
                    try p.run()
                } catch {
                    throw Problem("This Mac's node couldn't be started to set it up: \(LoadFailure(error).message)")
                }
                let writer = input.fileHandleForWriting
                _ = fcntl(writer.fileDescriptor, F_SETNOSIGPIPE, 1)      // init gone already: an error, not SIGPIPE
                try? writer.write(contentsOf: Data((token + "\n").utf8))
                try? writer.close()
            } catch {
                try? said.fileHandleForWriting.close()
                done.resume(throwing: error)
            }
        }
        let text = String(decoding: await reading.value, as: UTF8.self)
        log.notice("NODE init exited \(status): \(text, privacy: .public)")
        guard status == 0 else {
            let last = text.split(separator: "\n").last.map(String.init) ?? "it exited \(status)"
            throw Problem("Setting up this Mac's node didn't work: \(last)")
        }
    }
}

/// What ThisMacNode asks of macOS for the node's job: SMAppService's register and its word, and launchd's (AppJob).
/// The tests' stand-in asks neither.
@MainActor protocol NodeJob {
    var status: SMAppService.Status { get }
    func register() throws
    func unregister() async throws
    /// what launchd says of the job: nil when launchctl couldn't say
    func launchd() async -> LaunchdJob?
}

/// The app's own job: SMAppService's agent, and `launchctl print gui/<uid>/ai.aurelio.pointman.node`.
struct AppJob: NodeJob {
    private var service: SMAppService { .agent(plistName: ThisMacNode.label + ".plist") }
    var status: SMAppService.Status { service.status }
    func register() throws { try service.register() }
    func unregister() async throws { try await service.unregister() }

    func launchd() async -> LaunchdJob? {
        let target = "gui/\(getuid())/\(ThisMacNode.label)"
        return await Task.detached { () -> LaunchdJob? in
            let launchctl = Process()
            launchctl.executableURL = URL(filePath: "/bin/launchctl")
            launchctl.arguments = ["print", target]
            let out = Pipe()
            launchctl.standardOutput = out
            launchctl.standardError = out
            do { try launchctl.run() } catch { return nil }
            let text = String(decoding: out.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            launchctl.waitUntilExit()
            var said = LaunchdJob(print: text, exit: launchctl.terminationStatus)
            if let pid = said?.pid, let path = Self.path(of: pid) { said?.program = path }
            return said
        }.value
    }

    /// A process's binary (proc_pidpath).
    nonisolated static func path(of pid: Int32) -> String? {
        var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        guard proc_pidpath(pid, &buffer, UInt32(buffer.count)) > 0 else { return nil }
        return String(cString: buffer)
    }
}

/// The node's job as `launchctl print` has it. James's Air, refused (1018 [16912]): `state = spawn scheduled`,
/// `job state = spawn failed`, `last exit code = 78: EX_CONFIG`, `properties = … needs LWCR update | has LWCR`.
struct LaunchdJob: Equatable {
    /// launchd has the job (`Could not find service` when it hasn't)
    var known = true
    /// its process is up: `state = running`
    var running = false
    /// launchd won't start it: `job state = spawn failed`
    var spawnFailed = false
    /// its process, while it runs (`pid = …`)
    var pid: Int32?
    /// the node's binary, while it runs: the process's own path (AppJob), else `program = …`
    var program: String?
    /// its top-level lines that say why, for the log
    var summary = ""

    /// Whether the node isn't running and launchd won't, or hasn't, started it.
    var down: Bool { !known || spawnFailed || !running }
    /// Stopped but not refused: launchd starts a KeepAlive job again 10 s after it stops, so it's read again first.
    var between: Bool { known && !running && !spawnFailed }

    /// Whether it runs a node outside `bundle`: another copy of Pointman's. Unknown counts as no.
    func runsElsewhere(than bundle: URL) -> Bool {
        guard running, let program else { return false }
        return !program.hasPrefix(bundle.resolvingSymlinksInPath().path + "/")
    }

    /// The copy of Pointman its node is in, from its binary's path.
    var copy: String? {
        guard let program, let app = program.range(of: ".app/", options: .backwards) else { return program }
        return String(program[..<app.lowerBound]) + ".app"
    }

    /// one that launchd won't run, for asking whether launchd's word could change anything
    static let failed = LaunchdJob(spawnFailed: true)

    init(known: Bool = true, running: Bool = false, spawnFailed: Bool = false, pid: Int32? = nil, program: String? = nil,
         summary: String = "") {
        (self.known, self.running, self.spawnFailed, self.summary) = (known, running, spawnFailed, summary)
        (self.pid, self.program) = (pid, program)
    }

    /// From what `launchctl print` printed, and its exit status. Only the job's own lines count (one tab in): an
    /// endpoint's `state = active` is two in.
    init?(print text: String, exit: Int32) {
        guard exit == 0 else {
            guard text.contains("Could not find service") else { return nil }
            self.init(known: false, summary: "no such job")
            return
        }
        var fields: [String: String] = [:]
        for line in text.split(separator: "\n") where line.hasPrefix("\t") && !line.hasPrefix("\t\t") {
            let parts = line.dropFirst().split(separator: "=", maxSplits: 1)
            guard parts.count == 2 else { continue }
            let key = parts[0].trimmingCharacters(in: .whitespaces), value = parts[1].trimmingCharacters(in: .whitespaces)
            if fields[key] == nil { fields[key] = value }
        }
        let said = ["state", "job state", "last exit code", "properties"].compactMap { k in fields[k].map { "\(k) = \($0)" } }
        self.init(running: fields["state"] == "running", spawnFailed: fields["job state"] == "spawn failed",
                  pid: fields["pid"].flatMap { Int32($0) }, program: fields["program"], summary: said.joined(separator: "; "))
    }
}

/// The device this Mac's node pins at init: your network's first device, the one every machine trusts the others
/// through (docs/dev/cli.md, `pointman init`; node/src/cli/devices.rs's `first_device`). The app checks what
/// `init` would ask at a terminal: this Mac's own key needs no check, as the app knows it; another device's
/// fingerprint is compared on that device by you.
enum NodePin: Equatable {
    /// this Mac's own key: none of your devices is in yet (it becomes the first), or it's the first already
    case this(String)
    /// your first device is another: compare its fingerprint under Settings › This device on it
    case other(name: String, fingerprint: String)
    /// nothing to pin, and why
    case none(String)

    var fingerprint: String? {
        switch self {
        case .this(let fp), .other(_, let fp): fp
        case .none: nil
        }
    }

    /// From your devices as core lists them (`current` is this app's, matched by its own key). The first device
    /// is in without being let in; core's word picks it, as `pointman init` reads it, but never this Mac's key.
    static func of(_ devices: [MyDevice]?) -> NodePin {
        guard let devices else { return .none("Your devices haven't loaded yet.") }
        let this = devices.first { $0.current }
        let first = devices.filter { $0.isIn && $0.approvedBy == nil && !$0.isMachine }
        switch first.count {
        case 0:
            guard let this else { return .none("This Mac has no device key yet.") }
            return .this(DeviceJoin.plain(this.fingerprint))
        case 1:
            if first[0].current { return .this(DeviceJoin.plain(first[0].fingerprint)) }
            return .other(name: first[0].name, fingerprint: DeviceJoin.plain(first[0].fingerprint))
        default:
            let names = first.map(\.name).joined(separator: " and ")
            return .none("\(names) are each a first device, so which one this Mac trusts isn't settled: `pointman devices` sorts it out.")
        }
    }
}
