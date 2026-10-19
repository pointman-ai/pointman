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

    let bundle: URL
    /// where it's set up: ~/.config/pointman/agent.toml (a stand-in one for keys-smoke's checks and renders)
    let toml: URL

    init(bundle: URL = Bundle.main.bundleURL, toml: URL = ThisMacNode.agentToml) {
        self.bundle = bundle
        self.toml = toml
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

    /// Whether it runs from the download rather than where it was put: macOS's read-only copy of an app opened where
    /// it was downloaded (App Translocation), or the disk image itself. From there macOS won't let it add the node
    /// under Login Items ("The operation couldn't be completed. Operation not permitted": James, 9793 [12816]).
    var inTheDownload: Bool { Self.inTheDownload(bundle) }

    nonisolated static func inTheDownload(_ bundle: URL) -> Bool {
        if bundle.standardizedFileURL.path.contains("/AppTranslocation/") { return true }
        return (try? bundle.resourceValues(forKeys: [.volumeIsReadOnlyKey]))?.volumeIsReadOnly == true
    }

    static let moveFirst = "Pointman is running from its download, so macOS won't let it add this Mac's node under "
        + "Login Items. Drag Pointman into Applications, open it from there, and turn this on again."

    private var service: SMAppService { .agent(plistName: Self.label + ".plist") }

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
        /// it would turn on, but the app runs from its download, where macOS won't let it
        case moveFirst
    }

    /// At launch: on, unless this build doesn't carry the node, `app.mac.node` is off for this Mac (`wanted`), a node
    /// is set up here already (left as it is, as one `pointman init` set up), or it's on already. A job waiting for its
    /// switch under Login Items isn't registered again: the setup waits for it.
    nonisolated static func atLaunch(carried: Bool, status: Status, setUpHere: Bool, wanted: Bool,
                                     inTheDownload: Bool) -> AtLaunch {
        guard carried, wanted, !setUpHere else { return .nothing }
        switch status {
        case .notCarried: return .nothing
        case .needsApproval: return .waitForLoginItems
        case .off, .on: return inTheDownload ? .moveFirst : .turnOn      // on with no agent.toml: the app quit mid-setup
        }
    }

    func atLaunch(wanted: Bool) -> AtLaunch {
        refresh()
        return Self.atLaunch(carried: carried, status: status, setUpHere: setUpHere, wanted: wanted, inTheDownload: inTheDownload)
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

    /// At launch with nothing to turn on: the job started again if launchd was given another build's node.
    func startAgainIfUpdated() async {
        refresh()
        let startedFor = UserDefaults.standard.string(forKey: Self.startedForKey)
        guard Self.restartsAfterUpdate(status: status, startedFor: startedFor, build: Self.build) else { return }
        await restartAfterUpdate()
    }

    /// The launch's prompt for Login Items: its job waits for its switch there, or macOS refused to add it.
    var asksForLoginItems: Bool { status == .needsApproval || problemIsLoginItems }

    func refresh() {
        guard carried else {
            status = .notCarried
            return
        }
        // never registered, a job reads as notFound as well as notRegistered (macOS 26): `carried` says it's here
        status = switch service.status {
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
            guard !inTheDownload else { throw Problem(Self.moveFirst) }
            if let server = setUpFor, !Self.same(server, api.baseURL) {
                throw Problem("This Mac's node is set up for \(URL(string: server)?.host() ?? server), not this board.")
            }
            try await register()
            guard setUpFor == nil else { return }
            guard service.status == .enabled else {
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
        if setUpFor == nil, Self.takesOutAfterFailing(service.status) {
            try? await service.unregister()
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
            try service.register()
        } catch {
            // waiting for its switch, or registered already (a setup the app quit during): not a problem. The status
            // can take a moment to say it's waiting, so it's read again for up to 3 s before the error counts
            for _ in 0..<12 where Self.registerRefused(service.status) {
                try? await Task.sleep(for: .milliseconds(250))
            }
            guard !Self.registerRefused(service.status) else {
                Self.log.error("NODE register failed: \(String(describing: error), privacy: .public)")
                throw Problem("macOS didn't let Pointman add this Mac's node under Login Items (\(LoadFailure(error).message)). "
                              + "Check that Pointman is allowed in System Settings › General › Login Items & Extensions, then turn this on again.",
                              code: "login_items")
            }
        }
        let state = String(describing: service.status)
        Self.log.notice("NODE registered \(Self.label, privacy: .public): \(state, privacy: .public)")
        UserDefaults.standard.set(Self.build, forKey: Self.startedForKey)       // launchd runs this build's node now
    }

    /// The app's build whose node launchd was last given (registered, or started again after an update).
    nonisolated static let startedForKey = "nodeStartedForBuild"
    nonisolated static var build: String? { Bundle.main.infoDictionary?["CFBundleVersion"] as? String }

    /// Whether this launch starts the node's job again: it's on, and launchd started it for another build. A new
    /// Pointman copied over the old one doesn't stop the job, so it kept running the old app's node until This Mac
    /// was switched off and on (James's Air, thread 13661 [14508]). Not for a job that isn't on.
    nonisolated static func restartsAfterUpdate(status: Status, startedFor: String?, build: String?) -> Bool {
        status == .on && build != nil && startedFor != build
    }

    /// The job stopped and started again by launchd, so it runs this app's node (`launchctl kickstart -k`).
    private func restartAfterUpdate() async {
        let target = "gui/\(getuid())/\(Self.label)"
        let exit: Int32 = await Task.detached {
            let launchctl = Process()
            launchctl.executableURL = URL(filePath: "/bin/launchctl")
            launchctl.arguments = ["kickstart", "-k", target]
            do { try launchctl.run() } catch { return -1 }
            launchctl.waitUntilExit()
            return launchctl.terminationStatus
        }.value
        let build = Self.build ?? "?"
        Self.log.notice("NODE started again for build \(build, privacy: .public): kickstart exited \(exit)")
        if exit == 0 { UserDefaults.standard.set(Self.build, forKey: Self.startedForKey) }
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
            try await service.unregister()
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
