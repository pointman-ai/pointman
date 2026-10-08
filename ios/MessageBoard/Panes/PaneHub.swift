import Foundation
#if os(iOS)
import UIKit
#endif

// All of an app's panes on one stream (docs/dev/panes.md, "Frames"): the hub opens each through core,
// keeps them by the place they're shown in (a slot, which outlives a pane's id), and routes the stream's
// `pane` and `pane_ctl` frames to them by id. A frame that beats core's answer to the open waits for it.
// When the stream drops it comes back by itself, and each pane asks its node for its whole content
// again, since frames sent meanwhile are lost. Gone longer than core holds a pane (30 s), or the app
// was away that long, every pane is opened again from how it was asked for, and draws at once from
// core's snapshot. Shared with the Mac.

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

    init(connect: @escaping () async throws -> TermSocket, open: @escaping (PaneRequest) async throws -> PaneOpened) {
        self.connect = connect
        self.opener = open
    }

    func session(_ slot: UUID) -> PaneSession? { panes[slot] }

    /// Extensions no node would open a pane for, a little while ago: the app's own view shows instead
    /// for 10 minutes before it asks again (PaneOrNative).
    @ObservationIgnored private var unavailable: [String: Date] = [:]

    func isUnavailable(_ ext: String) -> Bool { unavailable[ext].map { Date().timeIntervalSince($0) < 600 } ?? false }

    func markUnavailable(_ ext: String) { unavailable[ext] = Date() }

    /// Opens a pane in a slot (a new one by default). The stream comes first, so no frame is missed.
    @discardableResult
    func open(_ r: PaneRequest, in slot: UUID = UUID()) async throws -> UUID {
        _ = try await stream()
        opening += 1
        defer {
            opening -= 1
            if opening == 0 { early.removeAll() }
        }
        let opened = try await opener(r)
        let pane = PaneSession(opened, request: r, link: self)
        panes[slot]?.close()
        panes[slot] = pane
        let mine = early.filter { $0["id"] as? String == pane.id }
        early.removeAll { $0["id"] as? String == pane.id }
        mine.forEach(pane.receive)
        if pane.unopened { retryUnopened() }
        return slot
    }

    /// Panes core couldn't open (their node away) show their snapshot; they're asked for again every
    /// 15 s until their node takes them.
    private func retryUnopened() {
        guard retry == nil else { return }
        retry = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(15))
                guard let self, !Task.isCancelled else { return }
                let waiting = self.panes.filter { $0.value.unopened }
                if waiting.isEmpty { break }
                for (slot, pane) in waiting {
                    guard let r = pane.request else { continue }
                    _ = try? await self.open(r, in: slot)
                }
            }
            self?.retry = nil
        }
    }

    func close(_ slot: UUID) {
        panes.removeValue(forKey: slot)?.close()
        if panes.isEmpty { stop() }
    }

    /// What the person is looking at changed: every open pane hears it.
    func context(_ c: PaneContext) {
        for pane in panes.values { pane.context(c) }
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

    /// A frame from the stream: to its pane, or kept for an open that hasn't answered yet.
    func take(_ frame: [String: Any]) {
        guard let t = frame["t"] as? String, t == "pane" || t == "pane_ctl", let id = frame["id"] as? String else { return }
        if let pane = panes.values.first(where: { $0.id == id }) {
            pane.receive(frame)
        } else if opening > 0, early.count < 256 {
            early.append(frame)
        }
    }

    /// The stream dropped: tries 1, 3 and 8 s on, then every 15 s while panes are open. Back within the
    /// 30 s core holds panes, each asks for its content again; later, they're opened again.
    private func dropped() async {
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
                for pane in panes.values { pane.resend() }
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

    /// Back: away longer than core holds a pane, so they're opened again (drawn at once from core's
    /// snapshots); a shorter blip, each asks for its content again.
    func cameBack() async {
        defer { awaySince = nil }
        guard let since = awaySince, !panes.isEmpty else { return }
        if Date().timeIntervalSince(since) > 25 {
            stop()
            await reopenAll()
        } else {
            for pane in panes.values { pane.resend() }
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
