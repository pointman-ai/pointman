import Foundation

// Keep awake in the apps (MB-782; docs/dev/keep-awake.md › The apps; loupe's page, pointman://asset/3710): what a
// machine's node.toml says about staying awake (`Node.settings`, as the node last reported it), what the node does
// about it now (`Node.awake`), the words for both, and the writes: only the paths that changed, with the version read.
// Plain values, with no UI and no core in them, so the words and the masks are tested from tables. Shared with the Mac.

enum AwakeMode: String, CaseIterable, Identifiable, Hashable, Codable {
    case off, working, always, schedule

    var id: String { rawValue }

    /// the modes in the order the page lists them, which is also what 1–4 pick on the Mac
    static let picks: [AwakeMode] = [.off, .working, .always, .schedule]

    var title: String {
        switch self {
        case .off: "Off"
        case .working: "While agents work"
        case .always: "Always"
        case .schedule: "On a schedule"
        }
    }

    /// One line of what it does, said as Auto-Lock does in iOS Settings. `linger`: the node's, for "and 10 min after".
    func blurb(linger: TimeInterval, os: String = "macOS") -> String {
        switch self {
        case .off: "It sleeps as \(os) decides."
        case .working: "During runs, jobs, calls and terminals in use, and \(AwakeWords.duration(linger)) after."
        case .always: "While Pointman's node runs."
        case .schedule: "In the times you set."
        }
    }

    /// the key in node.toml and the proto's enum word
    var wire: String { rawValue }
}

/// A time on some days: "Mon–Fri 08:00 to 23:00". Days are 1 (Monday) to 7 (Sunday), as the proto's Weekday.
struct AwakeWindow: Hashable, Identifiable, Codable {
    var days: [Int]
    var from: String
    var to: String

    var id: String { "\(days.map(String.init).joined())-\(from)-\(to)" }

    static let letters = ["M", "T", "W", "T", "F", "S", "S"]
    private static let short = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]

    /// "Mon–Fri", "Mon, Wed", "Every day": runs of three or more days are ranges
    var daysWords: String {
        let d = Array(Set(days.filter { (1...7).contains($0) })).sorted()
        if d.count == 7 { return "Every day" }
        if d.isEmpty { return "No days" }
        var parts: [String] = []
        var i = 0
        while i < d.count {
            var j = i
            while j + 1 < d.count, d[j + 1] == d[j] + 1 { j += 1 }
            if j - i >= 2 { parts.append("\(Self.short[d[i] - 1])–\(Self.short[d[j] - 1])") }
            else { for k in i...j { parts.append(Self.short[d[k] - 1]) } }
            i = j + 1
        }
        return parts.joined(separator: ", ")
    }

    var words: String { "\(daysWords) \(from) to \(to)" }
}

/// `[keep_awake.session]`: "keep awake until…" (awake) or "let it sleep until…" (not).
struct AwakeSession: Hashable, Codable {
    var awake: Bool
    /// nil: until it's turned off
    var until: Date?
    /// who started it: a person or an agent's handle
    var by: String?
    var why: String?
}

/// `[keep_awake]`: nil fields are what node.toml leaves out, so the node's defaults apply.
struct KeepAwakeSettings: Hashable, Codable {
    var mode: AwakeMode?
    var linger: TimeInterval?
    var windows: [AwakeWindow] = []
    var onBattery: Bool?
    var stopBelowPercent: Int?
    var display: Bool?
    var session: AwakeSession?

    static let defaultLinger: TimeInterval = 600
    static let defaultStopBelow = 20

    var shownMode: AwakeMode { mode ?? .off }
    var shownLinger: TimeInterval { linger ?? Self.defaultLinger }
    var shownStopBelow: Int { stopBelowPercent ?? Self.defaultStopBelow }
}

/// What the node does about it now (`KeepAwakeStatus`: in its health, node.state and `Node.awake`).
struct AwakeStatus: Hashable, Codable {
    var holding: Bool
    /// in effect: the session's or node.toml's
    var mode: AwakeMode?
    /// "2 agent runs", "on a schedule till 23:00"
    var why: String = ""
    /// "on battery", "battery at 18%", "Low Power Mode"
    var blocked: String?
    var until: Date?
    var assertions: [String] = []
    /// who else holds it awake: "Claude Code", "Resolve audio"
    var others: [String] = []
    /// what only root can change
    var hint: String?
}

/// Which of a machine's keep-awake controls was changed: what to send, and nothing else.
enum AwakeEdit: Hashable {
    case mode(AwakeMode)
    case linger(TimeInterval)
    case windows([AwakeWindow])
    case onBattery(Bool)
    case stopBelow(Int)
    case display(Bool)
    /// a session, or nil to end it
    case session(AwakeSession?)

    /// the field mask's path for this control: the proto's field names
    var path: String {
        switch self {
        case .mode: "keep_awake.mode"
        case .linger: "keep_awake.linger"
        case .windows: "keep_awake.windows"
        case .onBattery: "keep_awake.on_battery"
        case .stopBelow: "keep_awake.stop_below_percent"
        case .display: "keep_awake.display"
        case .session: "keep_awake.session"
        }
    }

    /// `settings` with this edit made (the shown value changes at once, before the node answers)
    func applied(to settings: KeepAwakeSettings?) -> KeepAwakeSettings {
        var s = settings ?? KeepAwakeSettings()
        switch self {
        case .mode(let m): s.mode = m
        case .linger(let l): s.linger = l
        case .windows(let w): s.windows = w
        case .onBattery(let b): s.onBattery = b
        case .stopBelow(let p): s.stopBelowPercent = p
        case .display(let d): s.display = d
        case .session(let x): s.session = x
        }
        return s
    }

    /// The settings to send: only this edit's field is set, and the mask names it. A session's `by` is never sent: core
    /// records who asked.
    var message: KeepAwakeSettings {
        var m = applied(to: nil)
        m.session?.by = nil
        return m
    }
}

enum AwakeWords {
    /// The OS a node reports (Node.platform) as a person says it; "the system" when it doesn't say
    static func osName(_ platform: String?) -> String {
        let p = (platform ?? "").lowercased()
        if p.contains("darwin") || p.contains("mac") { return "macOS" }
        if p.contains("linux") || p.contains("nix") { return "Linux" }
        if p.contains("win") { return "Windows" }
        return "the system"
    }

    /// "10 min", "1 h", "90 min", "1 h 30 min"
    static func duration(_ seconds: TimeInterval) -> String {
        let m = Int((seconds / 60).rounded())
        if m < 60 { return "\(m) min" }
        return m % 60 == 0 ? "\(m / 60) h" : "\(m / 60) h \(m % 60) min"
    }

    /// 24-hour time of day in `zone`, as node.toml's windows say it
    static func clock(_ date: Date, zone: TimeZone = .current) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = zone
        let c = cal.dateComponents([.hour, .minute], from: date)
        return String(format: "%02d:%02d", c.hour ?? 0, c.minute ?? 0)
    }

    /// "09:00", or "Mon 09:00" when it's not today, in `zone`
    static func when(_ date: Date, now: Date = Date(), zone: TimeZone = .current) -> String {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = zone
        let time = clock(date, zone: zone)
        if cal.isDate(date, inSameDayAs: now) { return time }
        let day = cal.component(.weekday, from: date)             // 1 is Sunday
        return "\(["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][day - 1]) \(time)"
    }

    /// What the machine is doing, in one line (Words › Status): "Kept awake · 2 agent runs", "Kept awake until 09:00",
    /// "Not now: on battery (18%)", "Asleep is allowed until 10:00", "Sleeps as usual".
    static func status(_ s: AwakeStatus?, settings: KeepAwakeSettings?, now: Date = Date(), zone: TimeZone = .current) -> String {
        guard let s else { return "Sleeps as usual" }
        if let blocked = s.blocked, !blocked.isEmpty { return "Not now: \(blocked)" }
        if s.holding {
            if let session = settings?.session, session.awake, let until = session.until ?? s.until {
                return "Kept awake until \(when(until, now: now, zone: zone))"
            }
            if settings?.session?.awake == true { return "Kept awake until you turn it off" }
            // `why` carries a clock time in the machine's own zone exactly when `until` is set: say `until` in ours instead,
            // and keep what kind of hold it is
            if let until = s.until {
                let t = when(until, now: now, zone: zone)
                switch s.mode {
                case .working: return "Kept awake until \(t) · after the last work here"
                case .schedule: return "Kept awake on a schedule until \(t)"
                default: return "Kept awake until \(t)"
                }
            }
            return s.why.isEmpty ? "Kept awake" : "Kept awake · \(s.why)"
        }
        if let session = settings?.session, !session.awake {
            if let until = session.until ?? s.until { return "Asleep is allowed until \(when(until, now: now, zone: zone))" }
            return "Asleep is allowed until you turn it back on"
        }
        // outside its schedule the node sends the next start as `until`
        if s.mode == .schedule, let next = s.until { return "Sleeps as usual · its schedule starts again \(when(next, now: now, zone: zone))" }
        return "Sleeps as usual"
    }

    /// "3 h ago", "12 min ago", "2 d ago"
    static func ago(_ t: Double?, now: Date = Date()) -> String {
        guard let t, t > 0 else { return "never" }
        let secs = now.timeIntervalSince1970 - t
        if secs < 45 { return "just now" }
        if secs < 3600 { return "\(max(1, Int((secs / 60).rounded()))) min ago" }
        if secs < 86400 { return "\(Int((secs / 3600).rounded())) h ago" }
        return "\(Int((secs / 86400).rounded())) d ago"
    }

    /// "also held by Amphetamine, caffeinate (Claude Code)", or nil
    static func others(_ s: AwakeStatus?) -> String? {
        guard let o = s?.others, !o.isEmpty else { return nil }
        return "also held by \(o.joined(separator: ", "))"
    }

    /// The line under the status: who started a session and why, the assertions, the others: "@james: rendering the
    /// shorts · also held by Amphetamine"
    static func detail(_ s: AwakeStatus?, settings: KeepAwakeSettings?) -> String? {
        var parts: [String] = []
        if let session = settings?.session, let who = session.by, !who.isEmpty { parts.append(by(session)) }
        if let o = others(s) { parts.append(o) }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// "@shipwright: releasing", "@james: rendering the shorts"; "@james" without a why
    static func by(_ session: AwakeSession) -> String {
        let who = (session.by ?? "").hasPrefix("@") ? session.by! : "@\(session.by ?? "")"
        guard let why = session.why, !why.isEmpty else { return who }
        return "\(who): \(why)"
    }

    /// A session's row at the top of the page: "Until 09:00", "Until you turn it off", "Asleep allowed until 10:00"
    static func sessionTitle(_ session: AwakeSession, now: Date = Date(), zone: TimeZone = .current) -> String {
        if let until = session.until {
            return (session.awake ? "Until " : "Asleep allowed until ") + when(until, now: now, zone: zone)
        }
        return session.awake ? "Until you turn it off" : "Asleep allowed until you turn it back on"
    }

    /// Under a session's title: "Started by you at 07:00" is the node's own; what we know is who and why
    static func sessionNote(_ session: AwakeSession, me: String?) -> String? {
        guard let who = session.by, !who.isEmpty else { return nil }
        if who.replacingOccurrences(of: "@", with: "") == me { return session.why.flatMap { $0.isEmpty ? nil : $0 } ?? "Started by you" }
        return by(session)
    }

    /// What stops it from being kept awake, as the page offers a way out: "On battery too" is right there
    static func fixesBlock(_ s: AwakeStatus?) -> Bool {
        guard let b = s?.blocked?.lowercased() else { return false }
        return b.contains("battery")
    }

    /// the status mark for a machine's row, or nil when there's nothing to say
    static func mark(_ s: AwakeStatus?, settings: KeepAwakeSettings?) -> AwakeMarkKind? {
        if let b = s?.blocked, !b.isEmpty { return .blocked }
        if s?.holding == true { return .awake }
        if settings?.session?.awake == false { return .sleeping }
        return nil
    }
}

enum AwakeMarkKind: Hashable {
    case awake, blocked, sleeping

    /// SF Symbols: the sun filled, the sun slashed (grey), the moon
    var symbol: String {
        switch self {
        case .awake: "sun.max.fill"
        case .blocked: "sun.max"
        case .sleeping: "moon.zzz"
        }
    }
}

/// Where a write went: the node answered with its file as written, or the job waits for it (it's offline).
enum AwakeWriteResult: Equatable {
    case written(NodeInfo)
    /// the job (its id) waits for the node, or is still out on a slow one
    case queued(job: String?)
}

/// Where a waiting change's job has got to (read from core's job, on each Node event while the page says "Waits for…")
enum AwakeJobState: Equatable {
    case running
    case done
    /// the node refused it: the file had changed (the page's conflict words)
    case conflict
    /// the job's own words
    case failed(String)
}

/// What can go wrong with a write, as the page says it.
enum AwakeWriteError: Error, Equatable {
    /// the file changed on the node since the version read (core's 409 on `version`)
    case conflict
    /// 422: the machine's node.toml doesn't read, so nothing was written; `why` is the node's
    case unreadable(String)
    /// 422: the machine's node is too old to take a settings change
    case tooOld
    case failed(String)
}

/// How the page changes a machine's settings and reads them back: core's UpdateNodeSettings, or a stand-in in tests.
struct AwakeBackend {
    var write: (_ machine: String, _ settings: KeepAwakeSettings, _ mask: [String], _ version: String?) async throws -> AwakeWriteResult
    /// the machine's node as core has it now
    var reload: (_ machine: String) async -> NodeInfo?
    /// a queued change's job, as core has it now; nil when it can't be read
    var job: (_ id: String) async -> AwakeJobState?
}

/// One machine's Keep awake page: what it shows, and the saves that change it. A change shows at once, "Saving…"
/// comes after 0.4 s, and the node's answer replaces what was shown. A conflict reloads, and says so; a failure stays
/// under the control that changed, with a retry.
@MainActor @Observable
final class AwakeEditor {
    enum Phase: Equatable {
        case idle
        case saving
        /// shown only after `savingDelay`
        case savingShown
        /// "Waits for studio" (offline) or "studio hasn't answered yet" (online): the node has the change when it answers
        case queued
        case failed(path: String, message: String)
        /// the node's file changed meanwhile: "Changed on mac-m4 meanwhile…"
        case conflict
        /// the machine's node.toml doesn't read: nothing was changed; Retry once it's fixed
        case unreadable(why: String)
        /// its node is too old for this (it said so, or its queued change failed as too old)
        case tooOld
    }

    static let savingDelay: Duration = .milliseconds(400)

    let machine: String
    private(set) var node: NodeInfo
    private(set) var phase: Phase = .idle
    /// the setting being saved (its path), for the spinner at the end of its row
    private(set) var savingPath: String?
    /// the settings as asked for, until the node answers
    private(set) var pending: KeepAwakeSettings?
    @ObservationIgnored private let backend: AwakeBackend
    @ObservationIgnored private var last: AwakeEdit?
    /// the last write is still on its way: later ones wait for it and go with the version its answer brings back
    @ObservationIgnored private var tail: Task<Void, Never>?
    /// changes waiting for the node, oldest first: the job and the setting it changes
    @ObservationIgnored private var waitingJobs: [(job: String, path: String)] = []
    @ObservationIgnored private var checking = false
    @ObservationIgnored private var lookAgain = false
    @ObservationIgnored private var shower: Task<Void, Never>?

    init(node: NodeInfo, backend: AwakeBackend) {
        self.node = node
        self.machine = node.machine
        self.backend = backend
    }

    /// what the page shows: the change asked for while it saves, else what the node last said
    var settings: KeepAwakeSettings? { pending ?? node.settings?.keepAwake }
    var status: AwakeStatus? { node.awake }
    /// the machine's node reports settings (an older one has none: "Update its node to change this here")
    var supported: Bool { phase != .tooOld && (node.settings != nil || node.settingsVersion != nil) }

    /// Core's copy of the node changed (the Node event): take it, unless a change is on its way
    func update(from fresh: NodeInfo) {
        guard phase != .saving, phase != .savingShown else { return }
        node = fresh
        if phase == .queued { checkWaiting() }
        // a change saved for an offline machine, whose node came back too old to take it
        if phase == .queued, fresh.online, fresh.tooOldForSettings { phase = .tooOld; pending = nil }
    }

    /// A job changed (`job.updated`): if it's one this page waits for, read it. The node reports its new settings before
    /// it answers the job, so the Node event comes while the job still runs and no Node event follows its answer.
    func jobChanged(_ id: String) {
        guard phase == .queued, waitingJobs.contains(where: { $0.job == id }) else { return }
        checkWaiting()
    }

    /// One write at a time: a change made while another is out waits for it, then goes with the version the answer
    /// brought back (the rows stay live meanwhile; a second change would otherwise carry the old version and conflict).
    func apply(_ edit: AwakeEdit) async {
        let before = tail
        let mine = Task { [weak self] in
            await before?.value
            await self?.send(edit)
        }
        tail = mine
        await mine.value
    }

    private func send(_ edit: AwakeEdit) async {
        last = edit
        savingPath = edit.path
        defer { savingPath = nil }
        pending = edit.applied(to: settings)
        phase = .saving
        shower?.cancel()
        shower = Task { [weak self] in
            try? await Task.sleep(for: Self.savingDelay)
            guard !Task.isCancelled, let self, self.phase == .saving else { return }
            self.phase = .savingShown
        }
        do {
            switch try await backend.write(machine, edit.message, [edit.path], node.settingsVersion) {
            case .written(let fresh):
                node = fresh
                phase = .idle
            case .queued(let job):
                if let job { waitingJobs.append((job, edit.path)) }
                node.settings = NodeSettingsValue(keepAwake: pending)
                phase = .queued
                checkWaiting()      // its events may have come before this answer: read the job once now
            }
            pending = nil
        } catch AwakeWriteError.conflict {
            pending = nil
            if let fresh = await backend.reload(machine) { node = fresh }
            phase = .conflict
        } catch AwakeWriteError.unreadable(let why) {
            pending = nil
            phase = .unreadable(why: why)
        } catch AwakeWriteError.tooOld {
            pending = nil
            phase = .tooOld
        } catch AwakeWriteError.failed(let message) {
            phase = .failed(path: edit.path, message: message)
            pending = nil
        } catch {
            phase = .failed(path: edit.path, message: error.localizedDescription)   // error-words: the row shows it through AwakeFailureWords, which never puts the raw text on the page
            pending = nil
        }
        shower?.cancel()
    }

    /// While the page says "Waits for…": read each waiting change's job. A done one is out of the list, and the page shows
    /// the settings as the node wrote them; a refused one puts its words on the row (the conflict words for a conflict).
    private func checkWaiting() {
        guard !waitingJobs.isEmpty else { return }
        if checking { lookAgain = true; return }            // a read is out: read once more when it's back
        checking = true
        Task { [weak self] in
            guard let self else { return }
            defer {
                self.checking = false
                if self.lookAgain { self.lookAgain = false; self.checkWaiting() }
            }
            while let first = self.waitingJobs.first, self.phase == .queued {
                guard let state = await self.backend.job(first.job) else { return }
                switch state {
                case .running: return
                case .done: self.waitingJobs.removeFirst()
                case .conflict:
                    self.waitingJobs.removeAll()
                    self.pending = nil
                    let fresh = await self.backend.reload(self.machine)
                    guard self.phase == .queued else { return }     // a new save started meanwhile: its "Saving…" stays
                    if let fresh { self.node = fresh }
                    self.phase = .conflict
                    return
                case .failed(let message):
                    self.waitingJobs.removeAll()
                    self.pending = nil
                    let fresh = await self.backend.reload(self.machine)
                    guard self.phase == .queued else { return }
                    if let fresh { self.node = fresh }
                    self.phase = .failed(path: first.path, message: message)
                    return
                }
            }
            if self.waitingJobs.isEmpty, self.phase == .queued {
                let fresh = await self.backend.reload(self.machine)
                guard self.phase == .queued else { return }
                if let fresh { self.node = fresh }
                self.phase = .idle
            }
        }
    }

    /// Retry the change that failed
    func retry() async {
        guard let last else { return }
        await apply(last)
    }

    func dismiss() { phase = .idle }

    func setPhase(_ p: Phase, saving path: String? = nil) { phase = p; savingPath = path }
}

/// node.toml's settings as core reports them: keep awake now, and the rest is the node's own business.
struct NodeSettingsValue: Hashable, Codable {
    var keepAwake: KeepAwakeSettings?
}

extension NodeInfo {
    /// A stream node that lists the jobs it takes and has none for settings: too old to change them from here
    var tooOldForSettings: Bool {
        guard let kinds, !kinds.isEmpty else { return false }
        return !kinds.contains("node.settings.update")
    }
}

enum AwakeAccess {
    /// Who may change a machine's settings: the person who approved its key, and the workspace's owners. Agents can't.
    static func canChange(me: String?, approvedBy: String?, role: String?) -> Bool {
        if role == "owner" { return true }
        guard let me, let approvedBy else { return false }
        return me == approvedBy
    }

    /// The footer where it's read-only
    static func readOnlyWords(approvedBy: String?) -> String {
        guard let approvedBy, !approvedBy.isEmpty else { return "Only the workspace's owners can change this." }
        return "Only @\(approvedBy.replacingOccurrences(of: "@", with: "")), who approved this machine, and the workspace's owners can change this."
    }
}
