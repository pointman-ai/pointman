import Foundation
import OSLog
import ServiceManagement
import SystemConfiguration

// This Mac's node, inside the app (James, thread 9927 [11581]: "the installable node+app"): Pointman from the
// download carries `pointman-node` in Contents/MacOS and its launchd job in Contents/Library/LaunchAgents
// (macos/Node, put there by macos/Tools/release.sh). Turning on Settings › Agents & Extensions › This Mac:
// 1. asks core for this Mac's node token, as a device of yours that's in (`POST /v1/me/nodes`, platformer 9927
//    [11657]): core makes the machine, yours, and binds the token to it;
// 2. registers the job with SMAppService: one switch under Login Items (macOS may ask you to allow it there
//    first). launchd runs the node from then on, outside the sandbox, at login and again if it stops. It takes
//    over from a node `pointman init` set up here (`run --from-app`, node/src/cli/setup.rs), so two never run, and
//    on a Mac not set up yet it makes ~/.config/pointman and waits there;
// 3. runs the node's own `init` (`--no-service`, the token on stdin, out of `ps`), which writes agent.toml there
//    and pins your network's first device, as `pointman init` does from a terminal. The app's sandbox lets it
//    into that folder alone (a temporary exception: Pointman isn't in the Mac App Store; platformer, 9927
//    [11833]), and the node it runs for this is in the sandbox too. The node waiting in step 2 then starts.
// A Mac whose node `pointman init` set up already keeps its agent.toml: only step 2 runs.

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

    let bundle: URL

    init(bundle: URL = Bundle.main.bundleURL) {
        self.bundle = bundle
    }

    var plist: URL { bundle.appending(path: "Contents/Library/LaunchAgents/\(Self.label).plist") }
    var program: URL { bundle.appending(path: "Contents/MacOS/pointman-node") }

    /// Whether this build has the node in it. Nothing else here is read when it hasn't: no SMAppService, no
    /// agent.toml (keys-smoke draws this page).
    var carried: Bool {
        FileManager.default.isExecutableFile(atPath: program.path) && FileManager.default.fileExists(atPath: plist.path)
    }

    private var service: SMAppService { .agent(plistName: Self.label + ".plist") }

    /// Your home folder: in the sandbox, HOME is the app's container.
    nonisolated static var home: URL {
        guard let pw = getpwuid(getuid()), let dir = pw.pointee.pw_dir else { return URL(filePath: NSHomeDirectory()) }
        return URL(filePath: String(cString: dir), directoryHint: .isDirectory)
    }

    nonisolated static var agentToml: URL { home.appending(path: ".config/pointman/agent.toml") }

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
        setUpFor = (try? String(contentsOf: Self.agentToml, encoding: .utf8)).flatMap(Self.server(in:))
        if status == .on, resumes, setUpFor == nil, !busy {      // allowed under Login Items since: step 3, once
            resumes = false
            busy = true
            Task {
                do { try await setUp() } catch { await failed(error) }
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

    /// What this Mac is called among your machines: its local name (System Settings › Sharing), as a node's
    /// name is written: lowercase letters, digits, - and _, at most 32 (macnodes, 9927 [11802]).
    nonisolated static func suggestedName(_ local: String? = SCDynamicStoreCopyLocalHostName(nil) as String?) -> String {
        var out = ""
        for c in (local ?? "").lowercased() {
            if c.isASCII && (c.isLetter || c.isNumber || c == "_") {
                out.append(c)
            } else if !out.isEmpty && out.last != "-" {
                out.append("-")
            }
        }
        while out.count > 32 || out.hasSuffix("-") { out.removeLast() }     // core keeps 32 (sessions.clean_machine)
        return out.isEmpty ? "mac" : out
    }

    /// Turns it on: a node set up for `api`'s board (step 1 and 2 above, unless agent.toml is there), then the job.
    func turnOn(api: API, name: String, pin: NodePin) async {
        busy = true
        problem = nil
        defer {
            busy = false
            refresh()
        }
        do {
            if let server = setUpFor {
                guard Self.same(server, api.baseURL) else {
                    throw Problem("This Mac's node is set up for \(URL(string: server)?.host() ?? server), not this board.")
                }
                try register()
            } else {
                // a token core made already, when init didn't finish: core would say the name's taken now
                if made?.server != api.baseURL {
                    let (named, token) = try await Self.newNode(named: name, api: api)
                    made = (named, api.baseURL, token, pin.fingerprint)
                }
                try register()
                guard service.status == .enabled else {       // allowed under Login Items later: refresh() goes on
                    resumes = true
                    return
                }
                try await setUp()
            }
        } catch {
            await failed(error)
        }
    }

    /// A setup that didn't finish takes its job out again, so the switch is off and turning it on tries again
    /// (with the token core made, `made`).
    private func failed(_ error: Error) async {
        problem = LoadFailure(error).message
        Self.log.error("NODE didn't turn on: \(LoadFailure(error).message, privacy: .public)")
        if setUpFor == nil, service.status != .notRegistered {
            try? await service.unregister()
        }
    }

    /// This Mac's node token while init hasn't taken it (only in memory), with its name and the device to pin.
    @ObservationIgnored private var made: (name: String, server: URL, token: String, pin: String?)?
    /// the job waits for its switch under Login Items, and setting up goes on once it's on
    @ObservationIgnored private var resumes = false

    /// Step 3, once the job runs: the node has made agent.toml's folder by then, and init writes in it. While the
    /// job waits for its switch under Login Items, this waits for the next refresh (Settings, or the app coming back).
    private func setUp() async throws {
        guard let m = made, service.status == .enabled else { return }
        let folder = Self.agentToml.deletingLastPathComponent().path
        for _ in 0..<60 where !FileManager.default.fileExists(atPath: folder) {
            try await Task.sleep(for: .milliseconds(500))
        }
        guard FileManager.default.fileExists(atPath: folder) else {
            throw Problem("This Mac's node didn't start, so its settings folder isn't there (~/Library/Logs/message-board-node.log says why).")
        }
        try await Self.initNode(program: program, server: m.server.absoluteString, token: m.token, name: m.name, pin: m.pin)
        made = nil
    }

    /// The job, with launchd. Waiting for its switch under Login Items isn't a problem: refresh() shows it.
    private func register() throws {
        do {
            try service.register()
        } catch {
            guard service.status == .requiresApproval else { throw error }
        }
        let state = String(describing: service.status)
        Self.log.notice("NODE registered \(Self.label, privacy: .public): \(state, privacy: .public)")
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

    /// The token for this Mac under its name, or the name with -2, -3 … while another machine in the workspace has
    /// it (core's `machine_exists`): the name it got, and the token.
    nonisolated static func newNode(named name: String, api: API) async throws -> (String, String) {
        for n in 1...5 {
            let tried = n == 1 ? name : "\(name.prefix(30))-\(n)"
            do {
                return (tried, try await newNode(name: tried, api: api))
            } catch let p as Problem where p.code == "machine_exists" && n < 5 {
                continue
            }
        }
        throw Problem("Five names for this Mac were taken in this workspace.")
    }

    /// The arguments the node's `init` is run with: no service (the app's job is the service), the home folder
    /// as what `pointman push` publishes from, and the device to pin when there's one.
    nonisolated static func initArguments(server: String, name: String, root: URL, pin: String?) -> [String] {
        var args = ["init", "--server", server, "--token", "-", "--node", name, "--root", root.path, "--no-service"]
        if let pin { args += ["--trust-device", pin] }
        return args
    }

    /// `pointman-node init`, in the app's sandbox, with your real HOME so it writes ~/.config/pointman. What it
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
        let status: Int32 = try await withCheckedThrowingContinuation { done in
            p.terminationHandler = { done.resume(returning: $0.terminationStatus) }
            do {
                try p.run()
                input.fileHandleForWriting.write(Data((token + "\n").utf8))
                try? input.fileHandleForWriting.close()
            } catch {
                done.resume(throwing: error)
            }
        }
        let text = String(decoding: said.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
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
