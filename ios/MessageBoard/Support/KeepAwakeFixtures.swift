import Foundation

// The Keep awake page's states as fixtures (MB-782), for the renders and the tests: a machine's node as core would list it,
// and the phase the page is in. Nothing here runs in the app itself.

struct AwakeScene {
    let name: String
    let node: NodeInfo
    var phase: AwakeEditor.Phase = .idle
    var savingPath: String? = nil
    /// who approved the machine's key, and who's looking
    var approvedBy = "james"
    var me = "james"
    var role = "member"
    /// when it was last seen, for an offline one
    var lastSeen: Double? = nil
}

enum AwakeFixtures {
    /// the pictures are drawn at this moment, so a session reads "until 09:00" from now
    static let now = Date()

    private static func node(_ keep: KeepAwakeSettings?, status: AwakeStatus?, online: Bool = true, version: String? = "0.4.8",
                             machine: String = "mac-m4", settings: Bool = true, platform: String? = nil) -> NodeInfo {
        NodeInfo(node: "n-\(machine)", machine: machine, version: version, via: "stream", kinds: [], online: online,
                 lastSeen: online ? nil : now.timeIntervalSince1970 - 3 * 3600,
                 settings: settings ? NodeSettingsValue(keepAwake: keep) : nil, settingsVersion: settings ? "v7" : nil, awake: status, platform: platform)
    }

    static let scenes: [AwakeScene] = [
        AwakeScene(name: "working", node: node(KeepAwakeSettings(mode: .working, linger: 600, onBattery: true, stopBelowPercent: 20),
                                               status: AwakeStatus(holding: true, mode: .working, why: "2 agent runs", others: ["caffeinate (Claude Code)"]))),
        AwakeScene(name: "working-after", node: node(KeepAwakeSettings(mode: .working, linger: 600),
                                                     status: AwakeStatus(holding: true, mode: .working, why: "until 16:40",
                                                                         until: now.addingTimeInterval(1500)))),
        AwakeScene(name: "session", node: node(KeepAwakeSettings(mode: .working, session: AwakeSession(
            awake: true, until: now.addingTimeInterval(2 * 3600), by: "james", why: "rendering the shorts")),
                                               status: AwakeStatus(holding: true, mode: .always, why: "until 09:00",
                                                                   others: ["Amphetamine"]), machine: "air")),
        AwakeScene(name: "agent-session", node: node(KeepAwakeSettings(mode: .off, session: AwakeSession(
            awake: true, until: now.addingTimeInterval(4 * 3600), by: "shipwright", why: "releasing")),
                                                     status: AwakeStatus(holding: true, mode: .always, why: "until 11:00"))),
        AwakeScene(name: "schedule", node: node(KeepAwakeSettings(mode: .schedule, windows: [AwakeWindow(days: [1, 2, 3, 4, 5], from: "08:00", to: "23:00")]),
                                                status: AwakeStatus(holding: false, mode: .schedule, until: now.addingTimeInterval(14 * 3600)),
                                                version: "0.4.8", machine: "nixos")),
        AwakeScene(name: "off", node: node(KeepAwakeSettings(mode: .off), status: AwakeStatus(holding: false, mode: .off), machine: "nixos", platform: "linux")),
        AwakeScene(name: "sleep-session", node: node(KeepAwakeSettings(mode: .always, session: AwakeSession(
            awake: false, until: now.addingTimeInterval(3600), by: "james")), status: AwakeStatus(holding: false, mode: .off))),
        AwakeScene(name: "blocked", node: node(KeepAwakeSettings(mode: .always, onBattery: false),
                                               status: AwakeStatus(holding: false, mode: .always, blocked: "on battery (18%)"), machine: "air")),
        AwakeScene(name: "hint", node: node(KeepAwakeSettings(mode: .always),
                                            status: AwakeStatus(holding: true, mode: .always, why: "while the node runs",
                                                                hint: "Linux nodes can't keep the display on."), machine: "nixos")),
        AwakeScene(name: "offline", node: node(KeepAwakeSettings(mode: .always), status: AwakeStatus(holding: false, mode: .always),
                                               online: false, machine: "studio"), phase: .queued),
        AwakeScene(name: "conflict", node: node(KeepAwakeSettings(mode: .always), status: AwakeStatus(holding: true, mode: .always, why: "while the node runs"), platform: "darwin"),
                   phase: .conflict),
        AwakeScene(name: "failed", node: node(KeepAwakeSettings(mode: .working, onBattery: true), status: AwakeStatus(holding: true, mode: .working, why: "1 agent run")),
                   phase: .failed(path: "keep_awake.stop_below_percent", message: "stop_below_percent must be at most 100")),
        AwakeScene(name: "unreadable", node: node(KeepAwakeSettings(mode: .working), status: AwakeStatus(holding: true, mode: .working, why: "1 agent run")),
                   phase: .unreadable(why: "line 7: expected a value, found `=`")),
        AwakeScene(name: "too-old", node: node(KeepAwakeSettings(mode: .always), status: AwakeStatus(holding: true, mode: .always, why: "while the node runs"),
                                               version: "0.4.2"), phase: .tooOld),
        AwakeScene(name: "saving", node: node(KeepAwakeSettings(mode: .working), status: AwakeStatus(holding: true, mode: .working, why: "1 agent run")),
                   phase: .savingShown, savingPath: "keep_awake.mode"),
        AwakeScene(name: "read-only", node: node(KeepAwakeSettings(mode: .working), status: AwakeStatus(holding: true, mode: .working, why: "2 agent runs")),
                   me: "ada"),
        AwakeScene(name: "until-row", node: node(KeepAwakeSettings(mode: .working), status: AwakeStatus(holding: true, mode: .working, why: "1 agent run"))),
        AwakeScene(name: "waits-offline", node: node(KeepAwakeSettings(mode: .always), status: AwakeStatus(holding: false, mode: .always),
                                                     online: false, machine: "mac-m4", platform: "darwin"), phase: .queued),
        AwakeScene(name: "waits-online", node: node(KeepAwakeSettings(mode: .always), status: AwakeStatus(holding: true, mode: .always, why: "while the node runs"),
                                                    machine: "mac-m4", platform: "darwin"), phase: .queued),
        AwakeScene(name: "failed-other", node: node(KeepAwakeSettings(mode: .working, display: false), status: AwakeStatus(holding: true, mode: .working, why: "1 agent run"), platform: "darwin"),
                   phase: .failed(path: "keep_awake.display", message: "couldn't write node.toml: permission denied")),
        AwakeScene(name: "old-node", node: node(nil, status: nil, version: "0.3.1", settings: false)),
    ]
}

extension AwakeFixtures {
    /// The Machines list with several machines, each with its mark
    static var listNodes: [NodeInfo] {
        var seen = Set<String>()
        return scenes.filter { $0.name != "old-node" && seen.insert($0.node.machine).inserted }.map(\.node)
    }
    static var list: AwakeScene? { scenes.first.map { AwakeScene(name: "list", node: $0.node) } }
}

extension AwakeEditor {
    /// For renders: the page in a phase it reaches by a save or a reload
    func show(phase: Phase, saving path: String? = nil) { setPhase(phase, saving: path) }
}
