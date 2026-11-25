import CoreGraphics
import Foundation

// Remote control of a screen pane's Mac (EXT-60; James, channel 649 [18194]; the design, [18195], [18207]).
// Control on, the app signs `{op: "pane.control", ws, machine, extension, pane, until, ts, nonce}` with this
// device's key, as a video pane's open is signed (Support/TerminalSigning.swift), and posts it to
// `POST …/panes/{pane}/control`; off posts `{signed: null}`. Core can't make a grant. The node checks it,
// tells the extension, and says `pane_ctl controlled {until, by}` (no `until` when it ends, with `reason`
// when it couldn't start: the extension's Accessibility note, say), which is what the switch shows. While
// it holds, the pointer, scroll, keys and pastes over the picture go to the node as pane inputs through
// core: x and y are 0–1 of the picture shown, moves and scrolls at most 30 a second. ⌃⌘R, or Esc twice,
// gives the keys back. The Mac being controlled hears `pane.controlled` and shows a banner with Stop
// (macos/…/ControlledBanner.swift). Shared with the Mac.

/// One input to the controlled Mac, as `pane.input`'s event.
enum RemoteEvent: Equatable {
    enum Phase: String { case move, down, up }
    enum Button: String { case left, right }

    /// x and y from 0 to 1 of the picture; `clicks` counts a double click as 2; `mods` held with it
    case pointer(x: Double, y: Double, phase: Phase, button: Button = .left, clicks: Int = 0, mods: [String] = [])
    /// in pixels, signed as NSEvent's scrollingDelta (dy > 0 scrolls up), at x and y of the picture
    case scroll(dx: Double, dy: Double, x: Double, y: Double)
    /// a macOS virtual key code, the characters it types, the modifiers held, down or up
    case key(code: Int, chars: String, mods: [String], down: Bool)
    /// a paste, or the iPhone's field: typed as it is
    case text(String)

    /// as `pane.input`'s event: its kind and its fields
    var event: JSONValue {
        switch self {
        case .pointer(let x, let y, let phase, let button, let clicks, let mods):
            var e: [String: JSONValue] = ["kind": .string("pointer"), "x": Self.wire(x), "y": Self.wire(y), "phase": .string(phase.rawValue)]
            if phase != .move {
                e["button"] = .string(button.rawValue)
                e["clicks"] = .number(Double(max(1, clicks)))
            }
            if !mods.isEmpty { e["mods"] = .array(mods.map(JSONValue.string)) }
            return .object(e)
        case .scroll(let dx, let dy, let x, let y):
            return .object(["kind": .string("scroll"), "dx": Self.wire(dx, 1), "dy": Self.wire(dy, 1), "x": Self.wire(x), "y": Self.wire(y)])
        case .key(let code, let chars, let mods, let down):
            return .object(["kind": .string("key"), "code": .number(Double(code)), "chars": .string(chars),
                            "mods": .array(mods.map(JSONValue.string)), "phase": .string(down ? "down" : "up")])
        case .text(let text):
            return .object(["kind": .string("text"), "text": .string(text)])
        }
    }

    /// As stream.proto's PaneInput.
    var typed: Components.Schemas.PaneInput? { .init(event: event) }

    /// 4 places for a position (a 1/10000 of the picture), 1 for a scroll's pixels: the nearest Double to those digits,
    /// which the JSON encoder writes as just them (0.9877, never 0.98770000000000002)
    static func wire(_ v: Double, _ places: Int = 4) -> JSONValue {
        .number(Double(String(format: "%.\(places)f", v.isFinite ? v : 0)) ?? 0)
    }

    var isMove: Bool {
        if case .pointer(_, _, .move, _, _, _) = self { return true }
        return false
    }
}

/// The modifiers as the events name them, in the design's order: cmd, opt, ctrl, shift.
enum RemoteMods {
    static func names(cmd: Bool, opt: Bool, ctrl: Bool, shift: Bool) -> [String] {
        [(cmd, "cmd"), (opt, "opt"), (ctrl, "ctrl"), (shift, "shift")].filter(\.0).map(\.1)
    }
}

/// Where a point over the pane falls on the picture, which is aspect-fit in the view.
enum RemotePicture {
    /// the picture's rect in a view of `size`, for a frame `picture` big
    static func rect(in size: CGSize, picture: CGSize) -> CGRect {
        guard size.width > 0, size.height > 0, picture.width > 0, picture.height > 0 else { return .zero }
        let scale = min(size.width / picture.width, size.height / picture.height)
        let w = picture.width * scale, h = picture.height * scale
        return CGRect(x: (size.width - w) / 2, y: (size.height - h) / 2, width: w, height: h)
    }

    /// x and y from 0 to 1 of the picture, from its top left; nil off it (in the black beside it), unless
    /// `clamped` (a drag that leaves the picture keeps going at its edge)
    static func point(_ p: CGPoint, in size: CGSize, picture: CGSize, clamped: Bool = false) -> CGPoint? {
        let r = rect(in: size, picture: picture)
        guard r.width > 0, r.height > 0 else { return nil }
        let x = (p.x - r.minX) / r.width, y = (p.y - r.minY) / r.height
        if clamped { return CGPoint(x: min(max(x, 0), 1), y: min(max(y, 0), 1)) }
        guard (0...1).contains(x), (0...1).contains(y) else { return nil }
        return CGPoint(x: x, y: y)
    }

    /// a scroll of `delta` points over the view, in the picture's own pixels
    static func pixels(_ delta: CGFloat, in size: CGSize, picture: CGSize) -> Double {
        let r = rect(in: size, picture: picture)
        guard r.width > 0 else { return Double(delta) }
        return Double(delta * picture.width / r.width)
    }
}

/// Moves and scrolls at most 30 a second: one that comes sooner waits for its turn, and a newer one takes its
/// place (scrolls add up), so the last always goes. Anything else (a click, a key) goes at once, after what's
/// waiting, so it lands where the pointer was.
@MainActor
final class RemotePacer {
    static let gap: TimeInterval = 1.0 / 30

    private let send: (RemoteEvent) -> Void
    private let now: () -> TimeInterval
    private let later: (TimeInterval, @escaping @MainActor () -> Void) -> Void
    private var last = -Double.infinity
    private var move: RemoteEvent?
    private var scroll: (dx: Double, dy: Double, x: Double, y: Double)?
    private var due = false

    init(send: @escaping (RemoteEvent) -> Void,
         now: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime },
         later: @escaping (TimeInterval, @escaping @MainActor () -> Void) -> Void = { wait, run in
             Task { @MainActor in
                 try? await Task.sleep(for: .seconds(wait))
                 run()
             }
         }) {
        self.send = send
        self.now = now
        self.later = later
    }

    func take(_ event: RemoteEvent) {
        switch event {
        case .pointer(_, _, .move, _, _, _):
            move = event
            pace()
        case .scroll(let dx, let dy, let x, let y):
            scroll = (dx + (scroll?.dx ?? 0), dy + (scroll?.dy ?? 0), x, y)
            pace()
        default:
            flush()
            send(event)
        }
    }

    /// what's waiting, now
    func flush() {
        if let m = move {
            move = nil
            send(m)
        }
        if let s = scroll {
            scroll = nil
            send(.scroll(dx: s.dx, dy: s.dy, x: s.x, y: s.y))
        }
        last = now()
    }

    /// what's waiting is dropped (control given back)
    func drop() {
        move = nil
        scroll = nil
    }

    private func pace() {
        let wait = last + Self.gap - now()
        if wait <= 0 {
            flush()
        } else if !due {
            due = true
            later(wait) { [weak self] in
                guard let self else { return }
                self.due = false
                if self.move != nil || self.scroll != nil { self.flush() }
            }
        }
    }
}

/// Esc twice within half a second gives the keys back (the first still goes to the Mac).
struct EscapeTwice {
    static let within: TimeInterval = 0.5
    private var last: TimeInterval?

    /// true on the second
    mutating func press(at t: TimeInterval) -> Bool {
        if let last, t - last <= Self.within {
            self.last = nil
            return true
        }
        last = t
        return false
    }

    mutating func other() { last = nil }
}

/// A touch's taps counted as clicks: another within 0.4 s and 12 points of the last is a double (or triple) click.
struct TapCount {
    static let within: TimeInterval = 0.4
    static let near: CGFloat = 12
    private var last: (t: TimeInterval, at: CGPoint, n: Int)?

    mutating func tap(at p: CGPoint, time t: TimeInterval) -> Int {
        var n = 1
        if let last, t - last.t <= Self.within, hypot(p.x - last.at.x, p.y - last.at.y) <= Self.near { n = min(last.n + 1, 3) }
        last = (t, p, n)
        return n
    }
}

/// An iPad keyboard's keys (USB HID usages, UIKeyboardHIDUsage) as macOS's virtual key codes (Carbon's kVK_).
enum RemoteKeyCodes {
    static func mac(hid: Int) -> Int? { table[hid] }

    static let escape = 0x35
    /// R, for ⌃⌘R
    static let r = 0x0F

    private static let table: [Int: Int] = {
        var t: [Int: Int] = [:]
        // a to z (0x04…0x1D)
        let letters = [0x00, 0x0B, 0x08, 0x02, 0x0E, 0x03, 0x05, 0x04, 0x22, 0x26, 0x28, 0x25, 0x2E,
                       0x2D, 0x1F, 0x23, 0x0C, 0x0F, 0x01, 0x11, 0x20, 0x09, 0x0D, 0x07, 0x10, 0x06]
        for (i, code) in letters.enumerated() { t[0x04 + i] = code }
        // 1 to 9, then 0 (0x1E…0x27)
        let digits = [0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19, 0x1D]
        for (i, code) in digits.enumerated() { t[0x1E + i] = code }
        // F1 to F12 (0x3A…0x45)
        let f = [0x7A, 0x78, 0x63, 0x76, 0x60, 0x61, 0x62, 0x64, 0x65, 0x6D, 0x67, 0x6F]
        for (i, code) in f.enumerated() { t[0x3A + i] = code }
        // F13 to F20 (0x68…0x6F)
        let more = [0x69, 0x6B, 0x71, 0x6A, 0x40, 0x4F, 0x50, 0x5A]
        for (i, code) in more.enumerated() { t[0x68 + i] = code }
        // the keypad: 1 to 9 and 0 (0x59…0x62)
        let pad = [0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5B, 0x5C, 0x52]
        for (i, code) in pad.enumerated() { t[0x59 + i] = code }
        let named: [Int: Int] = [
            0x28: 0x24, 0x29: 0x35, 0x2A: 0x33, 0x2B: 0x30, 0x2C: 0x31,      // return, escape, delete, tab, space
            0x2D: 0x1B, 0x2E: 0x18, 0x2F: 0x21, 0x30: 0x1E, 0x31: 0x2A,      // - = [ ] \
            0x32: 0x2A, 0x33: 0x29, 0x34: 0x27, 0x35: 0x32, 0x36: 0x2B,      // non-US #, ; ' ` ,
            0x37: 0x2F, 0x38: 0x2C, 0x39: 0x39, 0x64: 0x0A,                  // . / caps lock, ISO §
            0x49: 0x72, 0x4A: 0x73, 0x4B: 0x74, 0x4C: 0x75, 0x4D: 0x77, 0x4E: 0x79,   // help, home, page up, ⌦, end, page down
            0x4F: 0x7C, 0x50: 0x7B, 0x51: 0x7D, 0x52: 0x7E,                  // → ← ↓ ↑
            0x53: 0x47, 0x54: 0x4B, 0x55: 0x43, 0x56: 0x4E, 0x57: 0x45,      // keypad clear / * - +
            0x58: 0x4C, 0x63: 0x41, 0x67: 0x51,                              // keypad enter . =
            0xE0: 0x3B, 0xE1: 0x38, 0xE2: 0x3A, 0xE3: 0x37,                  // left ctrl, shift, opt, cmd
            0xE4: 0x3E, 0xE5: 0x3C, 0xE6: 0x3D, 0xE7: 0x36,                  // right ctrl, shift, opt, cmd
        ]
        t.merge(named) { $1 }
        return t
    }()
}

/// A screen pane's control: what the node last said of the grant, and whether one's been asked for.
@MainActor @Observable
final class PaneControl {
    struct Grant: Equatable {
        let until: Date
        /// who has it (a handle) and from which device, as the node says
        var person: String?
        var device: String?
    }

    /// the grant the node holds now (`pane_ctl controlled`)
    private(set) var grant: Grant?
    /// turned on, waiting for the node to say so
    private(set) var asking = false
    /// why it couldn't start, or ended: core's refusal, or the extension's note (Accessibility)
    private(set) var problem: String?

    /// grants last an hour at most (shipwright, [18207]: `until` ≤ `ts` + 3600)
    static let hour = 3600
    /// how long the switch waits for the node to say it holds the grant
    static var answerWithin: Duration = .seconds(15)
    /// whether this device can sign, how it signs, and where a grant goes (stand-ins in keys-smoke: no Keychain there)
    static var canSign: () -> Bool = { DeviceKey.available }
    static var sign: (String) throws -> SignedRequest = { try TerminalSigning.sign($0) }
    static var post: (API, String, SignedRequest?) async throws -> Void = { api, pane, signed in
        try await api.paneControl(pane, signed: signed)
    }

    @ObservationIgnored private var ending: Task<Void, Never>?
    @ObservationIgnored private var waiting: Task<Void, Never>?

    /// the keys and pointer go to the Mac
    var on: Bool { grant != nil }

    /// asked for: on, unless the node says otherwise (or nothing within answerWithin)
    func asked() {
        asking = true
        problem = nil
        waiting?.cancel()
        let wait = Self.answerWithin
        waiting = Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard let self, !Task.isCancelled, self.asking else { return }
            self.asking = false
            self.problem = "The Mac didn't answer. Try again."
        }
    }

    /// core said no (it isn't the pane's person, Pointman isn't open on that Mac…): the switch goes back off
    func refused(_ why: String) {
        waiting?.cancel()
        asking = false
        grant = nil
        problem = why
    }

    /// Given back here: off at once, before core hears it, so nothing more goes.
    func gaveBack() {
        waiting?.cancel()
        ending?.cancel()
        asking = false
        grant = nil
        problem = nil
    }

    /// `pane_ctl.controlled {until, by: {person, device}, reason}`: what the node holds now.
    func controlled(_ said: Components.Schemas.PaneCtlFrameControlled, now: Date = Date()) {
        waiting?.cancel()
        asking = false
        ending?.cancel()
        guard let until = said.until, until > now else {
            grant = nil
            problem = said.reason.flatMap { $0.isEmpty ? nil : $0 }
            return
        }
        grant = Grant(until: until, person: said.by?.person?.name, device: said.by?.device?.name)
        problem = nil
        let left = until.timeIntervalSince(now)
        ending = Task { [weak self] in                        // the node ends it then too; this side doesn't wait
            try? await Task.sleep(for: .seconds(left))
            guard let self, !Task.isCancelled else { return }
            self.grant = nil
        }
    }

    /// the pane closed
    func stop() {
        waiting?.cancel()
        ending?.cancel()
        asking = false
        grant = nil
    }
}

extension TerminalSigning {
    /// Control of a pane's machine (EXT-60; shipwright, channel 649 [18207]): which extension's pane, on which
    /// machine, until when (unix seconds, at most an hour on). The node checks it as it checks a terminal's open.
    static func paneControlPayload(ext: String, pane: String, machine: String, ws: String, until: Int,
                                   now: Date = Date(), nonce: String = SignedPayload.nonce()) throws -> String {
        try SignedPayload.make(ws: ws, machine: machine,
                               ["op": "pane.control", "extension": ext, "pane": pane, "until": until],
                               now: now, nonce: nonce)
    }
}

extension PaneSession {
    /// its machine can be controlled from it: a video pane whose extension's open said `control: true` (EXT-156 §4)
    static func controllable(_ opened: Components.Schemas.PaneCtlFrameOpened, video: Bool) -> Bool { video && opened.control == true }
}

extension AppModel {
    /// The Control switch: on signs a grant for an hour and posts it; off gives the keys back here at once and
    /// tells core. What the node says (`controlled`) is what the switch shows after.
    func setControl(_ pane: PaneSession, on: Bool) async {
        guard let control = pane.control else { return }
        guard on else {
            control.gaveBack()
            pane.remotePacer?.drop()
            guard let api, !pane.unopened else { return }
            do { try await PaneControl.post(api, pane.id, nil) } catch {
                PaneHub.log.error("CONTROL stop of \(pane.id, privacy: .public) failed: \(LoadFailure(error).message, privacy: .public)")
            }
            return
        }
        guard let api, !pane.unopened, pane.phase.takesInput, let machine = pane.machine else { return }
        control.asked()
        do {
            let v1 = BoardV1(api)
            guard let ws = try await workspaceID(v1) else { throw TerminalProblem("Couldn't find the workspace.") }
            guard PaneControl.canSign() else {
                throw TerminalProblem("This device has no key of its own to sign with, so it can't control a Mac.")
            }
            let now = Date()
            let payload = try TerminalSigning.paneControlPayload(ext: pane.ext, pane: pane.id, machine: machine, ws: ws,
                                                                 until: Int(now.timeIntervalSince1970) + PaneControl.hour, now: now)
            try await PaneControl.post(api, pane.id, try PaneControl.sign(payload))
        } catch {
            control.refused(LoadFailure(error).message)
        }
    }

    /// The banner's Stop on the Mac being controlled: the grant ends at once (any of the person's apps may end one).
    func stopControl(pane: String) async throws {
        guard let api else { return }
        try await PaneControl.post(api, pane, nil)
    }
}

/// Grants on this Mac, from core's `pane.controlled {machine, extension, pane, by: {person, device}, until}` to
/// every app of the person (shipwright, channel 649 [18207]): the Mac it names, matched against this Mac's node,
/// shows a banner while one holds (macos/…/ControlledBanner.swift). On the iPhone and iPad, never one.
@MainActor @Observable
final class ControlledHere {
    static let shared = ControlledHere()

    struct Grant: Equatable, Identifiable {
        let pane: String
        let ext: String
        /// who has it (a handle), and from which device
        let person: String?
        let device: String?
        let until: Date
        var id: String { pane }
    }

    private(set) var grants: [Grant] = []
    /// the machine this Mac's node is, as core names it (agent.toml's `name`); nil where there's none
    @ObservationIgnored var machine: () -> String? = { nil }
    @ObservationIgnored private var ending: [String: Task<Void, Never>] = [:]

    /// One `pane.controlled`: kept while it holds and names this Mac, gone when it ends.
    func take(machine: String?, pane: String?, ext: String?, person: String?, device: String?, until: Double?, now: Date = Date()) {
        guard let pane, let machine, let here = self.machine(), machine == here else { return }
        end(pane)
        guard let until, until > now.timeIntervalSince1970 else { return }
        let grant = Grant(pane: pane, ext: ext ?? "screen", person: person, device: device, until: Date(timeIntervalSince1970: until))
        grants.append(grant)
        let left = until - now.timeIntervalSince1970
        ending[pane] = Task { [weak self] in                   // the node ends it then; the banner doesn't wait to hear
            try? await Task.sleep(for: .seconds(left))
            guard !Task.isCancelled else { return }
            self?.end(pane)
        }
    }

    /// stopped here (the banner's Stop), or ended
    func end(_ pane: String) {
        ending.removeValue(forKey: pane)?.cancel()
        grants.removeAll { $0.pane == pane }
    }

    /// "James is controlling this Mac from James's iPad"
    static func words(_ g: Grant, name: String?) -> String {
        let who = name ?? g.person.map { "@\($0)" } ?? "Someone"
        guard let device = g.device, !device.isEmpty else { return "\(who) is controlling this Mac" }
        return "\(who) is controlling this Mac from \(device)"
    }
}
