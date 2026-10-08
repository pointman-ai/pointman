import Foundation
#if os(iOS)
import UIKit
#endif

// All of an app's panes on one stream (docs/dev/panes.md, "Frames"): the hub opens each through core,
// keeps them by the place they're shown in (a slot, which outlives a pane's id), and routes the stream's
// `pane` and `pane_ctl` frames to them by id. A frame that beats core's answer to the open waits for it.
// When the stream drops it comes back by itself, and each pane asks its node for its whole content
// again, since frames sent meanwhile are lost. A pane core closed for a reason that passes (`gone`
// after a deploy or the app away, its node away, idle) opens again in its place, drawn at once from
// core's snapshot, and so does one opened while its node was away, every 15 s until a node takes it
// (shipwright's review, thread 5179 [5451]). What the person is looking at goes with every open and to
// every pane. Shared with the Mac.

/// What to open: one of an extension's `[[panes]]` (its manifest id), on what, with what the person is
/// looking at. `machine` nil lets core pick, the asker's own first.
struct PaneRequest: Hashable {
    var ext: String
    var open: String
    var target: JSONValue
    var machine: String?
    var context = PaneContext()

    /// `POST …/panes`'s body
    var body: [String: Any] {
        var b: [String: Any] = ["extension": ext, "open": open, "target": PaneJSON.any(target) ?? [:], "context": context.json]
        if let machine { b["machine"] = machine }
        return b
    }
}

@MainActor @Observable
final class PaneHub: PaneLink {
    /// open panes by slot: a place in a layout keeps its slot while its pane is opened again
    private(set) var panes: [UUID: PaneSession] = [:]
    /// the stream is up (else what shows may be behind, and inputs wait)
    private(set) var connected = false
    private(set) var reconnected = 0

    @ObservationIgnored private let connect: () async throws -> TermSocket
    @ObservationIgnored private let opener: (PaneRequest) async throws -> PaneOpened
    @ObservationIgnored private var socket: TermSocket?
    @ObservationIgnored private var reader: Task<Void, Never>?
    @ObservationIgnored private var connecting: Task<TermSocket, Error>?
    /// frames for a pane whose open hasn't answered yet (kept only while an open is out: the person's
    /// other apps' panes come on this stream too)
    @ObservationIgnored private var early: [[String: Any]] = []
    @ObservationIgnored private var opening = 0
    @ObservationIgnored private var retry: Task<Void, Never>?
    @ObservationIgnored private var awaySince: Date?
    /// what the person is looking at now, for opens and every pane (context(_:))
    @ObservationIgnored private(set) var looking = PaneContext()
    /// the stream stays a while after the last pane goes, so the next open doesn't wait for it
    @ObservationIgnored private var linger: Task<Void, Never>?
    @ObservationIgnored private var reconnecting = false
    static var lingerFor: Duration = .seconds(120)

    init(connect: @escaping () async throws -> TermSocket, open: @escaping (PaneRequest) async throws -> PaneOpened) {
        self.connect = connect
        self.opener = open
    }

    func session(_ slot: UUID) -> PaneSession? { panes[slot] }

    /// Extensions no node would open a pane for, a moment ago: the app's own view shows instead for a
    /// minute before it asks again (PaneOrNative; a node restarting is often back by then).
    @ObservationIgnored private var unavailable: [String: Date] = [:]

    func isUnavailable(_ ext: String) -> Bool { unavailable[ext].map { Date().timeIntervalSince($0) < 60 } ?? false }

    func markUnavailable(_ ext: String) { unavailable[ext] = Date() }

    /// Opens a pane in a slot (a new one by default), with what the person is looking at. The stream
    /// connects while core opens it; if it came up after, the pane asks for its content again, so
    /// nothing the node sent first is missed.
    @discardableResult
    func open(_ asked: PaneRequest, in slot: UUID = UUID()) async throws -> UUID {
        // the pane keeps the request as it was asked for (what views compare it with); core gets it with
        // what the person is looking at now
        var r = asked
        if r.context == PaneContext() { r.context = looking }
        linger?.cancel()
        linger = nil
        let wasUp = socket != nil
        let streaming = Task { try await self.stream() }
        opening += 1
        defer {
            opening -= 1
            if opening == 0 { early.removeAll() }
        }
        let opened: PaneOpened
        do { opened = try await opener(r) } catch {
            if panes.isEmpty { stopSoon() }
            throw error
        }
        let pane = PaneSession(opened, request: asked, link: self)
        panes[slot]?.close()
        panes[slot] = pane
        if (try? await streaming.value) == nil, !reconnecting {         // no stream yet: it comes back by itself
            Task { await self.dropped() }
        }
        let mine = early.filter { $0["id"] as? String == pane.id }
        early.removeAll { $0["id"] as? String == pane.id }
        mine.forEach(pane.receive)
        if !wasUp, !pane.unopened, mine.isEmpty { pane.resend() }
        if pane.unopened { retryWaiting() }
        return slot
    }

    /// Panes waiting to open again (their node away, or closed by core for a reason that passes) are
    /// asked for every 15 s, the first soon, until a node takes them.
    private func retryWaiting(first: Duration = .seconds(15)) {
        guard retry == nil else { return }
        retry = Task { [weak self] in
            var wait = first
            while !Task.isCancelled {
                try? await Task.sleep(for: wait)
                wait = .seconds(15)
                guard let self, !Task.isCancelled else { return }
                let waiting = self.panes.filter { $0.value.unopened || $0.value.reopens }
                if waiting.isEmpty { break }
                for (slot, pane) in waiting {
                    guard let r = pane.request, self.panes[slot] === pane else { continue }
                    _ = try? await self.open(r, in: slot)
                }
            }
            self?.retry = nil
        }
    }

    func close(_ slot: UUID) {
        panes.removeValue(forKey: slot)?.close()
        if panes.isEmpty { stopSoon() }
    }

    /// What the person is looking at changed (the thread or item in front): every open pane hears it,
    /// and the next open carries it.
    func context(_ c: PaneContext) {
        guard c != looking else { return }
        looking = c
        for pane in panes.values { pane.context(c) }
    }

    /// The stream goes a while after the last pane, unless another opens meanwhile.
    private func stopSoon() {
        linger?.cancel()
        linger = Task { [weak self] in
            try? await Task.sleep(for: Self.lingerFor)
            guard let self, !Task.isCancelled, self.panes.isEmpty else { return }
            self.stop()
        }
    }

    func send(_ frame: [String: Any]) { socket?.send(frame) }

    // MARK: the stream

    private func stream() async throws -> TermSocket {
        if let socket { return socket }
        if let connecting { return try await connecting.value }
        let task = Task { try await connect() }
        connecting = task
        defer { connecting = nil }
        let s = try await task.value
        attach(s)
        return s
    }

    private func attach(_ s: TermSocket) {
        socket = s
        connected = true
        reader = Task { [weak self] in await self?.read(s) }
    }

    private func stop() {
        linger?.cancel()
        linger = nil
        retry?.cancel()
        retry = nil
        reader?.cancel()
        reader = nil
        socket?.close()
        socket = nil
        connected = false
        early.removeAll()
    }

    private func read(_ s: TermSocket) async {
        while !Task.isCancelled {
            let frame: [String: Any]
            do { frame = try await s.receive() } catch {
                guard !Task.isCancelled, socket === s else { return }
                await dropped()
                return
            }
            take(frame)
        }
    }

    /// A frame from the stream: to its pane, or kept for an open that hasn't answered yet. A pane core
    /// closed for a reason that passes opens again, `gone` (core no longer holds it) at once.
    func take(_ frame: [String: Any]) {
        guard let t = frame["t"] as? String, t == "pane" || t == "pane_ctl", let id = frame["id"] as? String else { return }
        if let pane = panes.values.first(where: { $0.id == id }) {
            pane.receive(frame)
            if t == "pane_ctl", frame["op"] as? String == "closed", pane.reopens {
                retryWaiting(first: frame["reason"] as? String == "gone" ? .milliseconds(200) : .seconds(15))
            }
        } else if opening > 0, early.count < 256 {
            early.append(frame)
        }
    }

    /// The stream dropped: tries 1, 3 and 8 s on, then every 15 s while panes are open. Back within the
    /// 30 s core holds panes, each asks for its content again; later, they're opened again.
    private func dropped() async {
        guard !reconnecting else { return }
        reconnecting = true
        defer { reconnecting = false }
        socket = nil
        connected = false
        let since = Date()
        var tries = 0
        while !Task.isCancelled, !panes.isEmpty {
            try? await Task.sleep(for: .seconds(tries < 3 ? [1.0, 3.0, 8.0][tries] : 15))
            tries += 1
            guard !Task.isCancelled, !panes.isEmpty, let s = try? await connect() else { continue }
            reconnected += 1
            attach(s)
            if Date().timeIntervalSince(since) < 25 {
                for pane in panes.values { pane.resend() }        // one core no longer holds answers `gone`
            } else {
                await reopenAll()
            }
            return
        }
    }

    /// Every pane opened again from how it was asked for, in the same slot.
    func reopenAll() async {
        for (slot, pane) in panes {
            guard let r = pane.request else { continue }
            _ = try? await open(r, in: slot)
        }
    }

    /// The app went to the background (the iPhone suspends its sockets).
    func wentAway() { awaySince = Date() }

    /// Back (the app to the front, the Mac awake): away longer than core holds a pane, so they're opened
    /// again (drawn at once from core's snapshots); a shorter time, each asks for its content again,
    /// and one core no longer holds answers `gone` and opens again.
    func cameBack() async {
        let since = awaySince
        awaySince = nil
        guard !panes.isEmpty else { return }
        if let since, Date().timeIntervalSince(since) > 25 {
            stop()
            await reopenAll()
        } else {
            for pane in panes.values { pane.resend() }
            if panes.values.contains(where: { $0.reopens || $0.unopened }) { retryWaiting(first: .milliseconds(200)) }
        }
    }
}

extension AppModel {
    /// The panes' hub for the board signed in to: one stream for all of this app's panes, opened
    /// through core. A new sign-in gets a new hub.
    var paneHub: PaneHub? {
        guard let api else { return nil }
        if let kept = paneHubFor, kept.token == api.token { return kept.hub }
        #if os(iOS)
        let app = UIDevice.current.userInterfaceIdiom == .pad ? "iPad" : "iPhone"
        #else
        let app = "Mac"
        #endif
        let hub = PaneHub(connect: { try await StreamSocket.connect(api, app: app) },
                          open: { try await api.openPane($0) })
        paneHubFor = (api.token, hub)
        return hub
    }
}
