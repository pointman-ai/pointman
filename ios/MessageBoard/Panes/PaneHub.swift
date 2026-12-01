import Foundation
import os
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
// (shipwright's review, channel 5179 [5451]). What the person is looking at goes with every open and to
// every pane. Shared with the Mac.
//
// One open pane per view (shipwright, 5179 [6157]: the rota and GitHub panes piled up on core, about 45
// opens and no closes in three hours). An open already under way is shared by whoever asks for the same
// view; a view already open is shared by every slot that shows it, and closes on core only when the last
// slot goes; an open runs to its answer even if the view that asked has gone, and is closed at once if
// nobody wants it then; and a close goes to core over HTTP as well as the stream, so one made while the
// stream is down isn't lost. Each open and close is logged (subsystem ai.aurelio.messageboard, category
// panes).
//
// The stream's frames are stream.proto's (StreamFrames). A core that turns this app's stream down at hello
// (StreamRefused: it needs an update) is taken at its word: every pane says why, and nothing tries again.

/// What to open: one of an extension's `[[panes]]` (its manifest id), on what, with what the person is
/// looking at. `machine` nil lets core pick, the asker's own first. A call's pane (VOICE-16) is no extension's: it
/// names the call, and its node answers it.
struct PaneRequest: Hashable {
    var ext: String
    var open: String
    var target: JSONValue
    var machine: String?
    var context = PaneContext()
    /// a call's pane: `call_N`, with no extension or pane of its
    var call: String? = nil

    /// A call's pane, on the machine that hosts it.
    static func call(_ id: String, machine: String?, context: PaneContext = PaneContext()) -> PaneRequest {
        PaneRequest(ext: "", open: "", target: .object(["call": .string(id)]), machine: machine, context: context, call: id)
    }
}

@MainActor @Observable
final class PaneHub: PaneLink {
    /// open panes by slot: a place in a layout keeps its slot while its pane is opened again
    private(set) var panes: [UUID: PaneSession] = [:]
    /// the stream is up (else what shows may be behind, and inputs wait)
    private(set) var connected = false
    private(set) var reconnected = 0
    /// core turned the stream down (an app it can't talk to), in its words: every pane shows them, and no open, retry
    /// or reconnect asks again (a new sign-in's hub does)
    private(set) var refused: String?

    @ObservationIgnored private let connect: () async throws -> CoreSocket
    @ObservationIgnored private let opener: (PaneRequest) async throws -> PaneOpened
    @ObservationIgnored private var socket: CoreSocket?
    @ObservationIgnored private var reader: Task<Void, Never>?
    @ObservationIgnored private var connecting: Task<CoreSocket, Error>?
    /// frames for a pane whose open hasn't answered yet (kept only while an open is out: the person's
    /// other apps' panes come on this stream too)
    @ObservationIgnored private var early: [Frame] = []
    @ObservationIgnored private var opening = 0
    @ObservationIgnored private var retry: Task<Void, Never>?
    @ObservationIgnored private var awaySince: Date?
    /// what the person is looking at now, for opens and every pane (context(_:))
    @ObservationIgnored private(set) var looking = PaneContext()
    /// the stream stays a while after the last pane goes, so the next open doesn't wait for it
    @ObservationIgnored private var linger: Task<Void, Never>?
    @ObservationIgnored private var reconnecting = false
    static var lingerFor: Duration = .seconds(120)
    /// closes a pane on core (`DELETE …/panes/{id}`), as well as the stream's `close`
    @ObservationIgnored private let closer: (String) async throws -> Void
    /// opens under way, by what's asked for: a second ask for the same view waits for the first
    @ObservationIgnored private var inFlight: [PaneRequest: Task<PaneSession, Error>] = [:]
    /// each slot's latest ask, and what for: an open that answers after its slot was closed, or asked for
    /// something else, isn't put there
    @ObservationIgnored private var asks: [UUID: (ticket: Int, request: PaneRequest)] = [:]
    @ObservationIgnored private var tickets = 0
    /// a view's pane just after its last slot went, kept a moment for the same view shown again (a panel
    /// drawn anew, a row recycled) before it's closed on core
    @ObservationIgnored private var parked: [PaneRequest: (pane: PaneSession, closing: Task<Void, Never>)] = [:]
    static var parkFor: Duration = .seconds(2)
    /// the stream is new and core hasn't heard which panes this app holds (heldReport)
    @ObservationIgnored private var heldDue = false
    @ObservationIgnored static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "panes")
    /// what each view showed last, drawn while its open is out (PaneMemory)
    @ObservationIgnored let memory: PaneMemory
    /// the channels whose traces show here, and how many views show each: the stream's `traces_held` (docs/dev/traces.md)
    @ObservationIgnored private var tracing: [String: Int] = [:]
    /// how often core has said each channel's runs did more (run.events, run.updated): a trace shown reads it again
    private(set) var traced: [String: Int] = [:]
    /// nothing keeps the stream: no pane, no trace
    private var idle: Bool { panes.isEmpty && tracing.isEmpty }

    init(connect: @escaping () async throws -> CoreSocket, open: @escaping (PaneRequest) async throws -> PaneOpened,
         close: @escaping (String) async throws -> Void = { _ in }, memory: PaneMemory? = nil) {
        self.connect = connect
        self.opener = open
        self.closer = close
        self.memory = memory ?? PaneMemory(file: nil)
    }

    /// The view as it showed last on this device, inputs off: for its slot until its pane is placed.
    func preview(_ r: PaneRequest) -> PaneSession? { memory.preview(r) }

    func session(_ slot: UUID) -> PaneSession? { panes[slot] }

    /// Extensions no node would open a pane for, a moment ago: a line says so for a minute before it
    /// asks again (ExtensionPane; a node restarting is often back by then).
    @ObservationIgnored private var unavailable: [String: Date] = [:]

    func isUnavailable(_ ext: String) -> Bool { unavailable[ext].map { Date().timeIntervalSince($0) < 60 } ?? false }

    func markUnavailable(_ ext: String) { unavailable[ext] = Date() }

    /// Opens a pane in a slot (a new one by default), with what the person is looking at. The view already
    /// open in another slot is shared (and one already in this slot is kept), unless `fresh`: a pane that
    /// needs opening again. The stream connects while core opens it; if it came up after, the pane asks
    /// for its content again, so nothing the node sent first is missed.
    @discardableResult
    func open(_ asked: PaneRequest, in slot: UUID = UUID(), fresh: Bool = false) async throws -> UUID {
        if let refused { throw StreamRefused(message: refused) }
        tickets += 1
        let ticket = tickets
        asks[slot] = (ticket, asked)
        linger?.cancel()
        linger = nil
        if !fresh, let held = panes.values.first(where: { $0.request == asked && Self.usable($0) }) {
            if panes[slot] !== held { place(held, in: slot, why: "shared") }
            return slot
        }
        if !fresh, let kept = parked.removeValue(forKey: asked) {
            kept.closing.cancel()
            if Self.usable(kept.pane) {
                place(kept.pane, in: slot, why: "shown again")
                kept.pane.resend()                                       // frames while it waited went nowhere
                return slot
            }
            retire(kept.pane, why: "unusable when shown again")
        }
        // an open of the same view under way is waited for, not asked again; and it runs to its answer
        // even if the asker goes (a cancelled view's open left a pane on core that nobody knew of)
        let task: Task<PaneSession, Error>
        if let going = inFlight[asked] {
            task = going
        } else {
            task = Task { [weak self] in
                guard let self else { throw CancellationError() }
                return try await self.openOnCore(asked)
            }
            inFlight[asked] = task
        }
        let pane: PaneSession
        do {
            pane = try await task.value
        } catch {
            if inFlight[asked] == task { inFlight[asked] = nil }
            if panes.isEmpty { stopSoon() }
            throw error
        }
        if inFlight[asked] == task { inFlight[asked] = nil }
        guard asks[slot]?.ticket == ticket else {
            // the slot was closed, or asked for something else, while core answered. Asked again for this
            // same view, the newer ask waits on this same open and puts it there, whichever wakes first: it
            // isn't closed meanwhile (closed on core while it showed, when the first woke first; iobugs, 7376)
            if !held(pane), asks[slot]?.request != asked { retire(pane, why: "answered after its slot went") }
            if panes.isEmpty { stopSoon() }
            return slot
        }
        place(pane, in: slot, why: fresh ? "opened again" : "opened")
        if pane.unopened { retryWaiting() }
        reportHeld()
        return slot
    }

    /// Tells core which panes this app holds, once per stream, when no open is under way (shipwright, 5179
    /// [6169]): core closes any other pane this app's token opened, left by a crash or a force-quit, which
    /// no close ever reached. A core that doesn't know the frame ignores it.
    private func reportHeld() {
        guard heldDue, let socket, inFlight.isEmpty, opening == 0 else { return }
        heldDue = false
        var ids = Set(panes.values.filter { !$0.unopened }.flatMap(\.everyID))         // a group's: each machine's
        for (_, kept) in parked where !kept.pane.unopened { ids.formUnion(kept.pane.everyID) }
        socket.send(Frame(panesHeld: .init(ids: ids.isEmpty ? nil : ids.sorted().map { .init($0) })))
        Self.log.notice("panes held, told core: \(ids.sorted().joined(separator: " "), privacy: .public)")
    }

    /// A pane to show still, or to share: not closed, its node not away.
    private static func usable(_ p: PaneSession) -> Bool {
        if p.unopened || p.reopens { return false }
        if case .closed = p.phase { return false }
        return true
    }

    /// The open itself: core's answer, the stream, and frames that beat the answer. Not tied to a slot.
    private func openOnCore(_ asked: PaneRequest) async throws -> PaneSession {
        // the pane keeps the request as it was asked for (what views compare it with); core gets it with
        // what the person is looking at now
        var r = asked
        if r.context == PaneContext() { r.context = looking }
        let wasUp = socket != nil
        let streaming = Task { try await self.stream() }
        opening += 1
        defer {
            opening -= 1
            if opening == 0 { early.removeAll() }
        }
        let opened = try await opener(r)
        let pane = PaneSession(opened, request: asked, link: self)
        do {
            _ = try await streaming.value
        } catch let no as StreamRefused {                              // opened on core, but this app can't use it
            refuse(no.message)
            retire(pane, why: "the stream was refused")
            throw no
        } catch {
            if !reconnecting { Task { await self.dropped() } }        // no stream yet: it comes back by itself
        }
        let ids = Set(pane.everyID)                                    // a group's other machines' frames too
        let mine = early.filter { Self.paneID($0).map(ids.contains) ?? false }
        early.removeAll { Self.paneID($0).map(ids.contains) ?? false }
        for frame in mine { if let id = Self.paneID(frame) { pane.session(for: id)?.receive(frame) } }
        if !wasUp, !pane.unopened, mine.isEmpty { pane.resend() }
        return pane
    }

    /// Puts a pane in a slot. What was there before goes (closed on core) unless another slot still shows
    /// it; another slot showing that same old pane gets the new one too.
    private func place(_ pane: PaneSession, in slot: UUID, why: String) {
        let old = panes[slot]
        panes[slot] = pane
        memory.keep(pane)
        pane.onContent = { [weak memory] in memory?.keep($0) }
        if let old, old !== pane {
            for (s, p) in panes where p === old && pane.request == old.request { panes[s] = pane }
            if !held(old) { retire(old, why: "replaced") }
        }
        Self.log.notice("pane \(pane.id, privacy: .public) \(why, privacy: .public): \(Self.name(pane.request), privacy: .public) in slot \(Self.short(slot), privacy: .public)")
    }

    /// some slot still shows it
    private func held(_ pane: PaneSession) -> Bool { panes.values.contains { $0 === pane } }

    /// Closes a pane nobody shows any more, on the stream and over HTTP (a frame sent while the stream is
    /// down, or just before it drops, never reaches core). One core closed already needs neither.
    private func retire(_ pane: PaneSession, why: String) {
        let wasOpen: Bool
        if case .closed = pane.phase { wasOpen = false } else { wasOpen = !pane.unopened }
        if case .away = pane.phase { pane.close(); return }             // its node went: core closed it already
        let ids = pane.everyID
        pane.close()
        guard wasOpen else { return }
        Self.log.notice("pane \(pane.id, privacy: .public) closed (\(why, privacy: .public)): \(Self.name(pane.request), privacy: .public)")
        let closer = closer
        Task { for id in ids { try? await closer(id) } }                // a group's: each machine's pane
    }

    private static func name(_ r: PaneRequest?) -> String { r.map { "\($0.ext)/\($0.open)" } ?? "?" }
    private static func short(_ slot: UUID) -> String { String(slot.uuidString.prefix(8)) }

    /// Panes waiting to open again (their node away, or closed by core for a reason that passes) are
    /// asked for every 15 s, the first soon, until a node takes them.
    private func retryWaiting(first: Duration = .seconds(15)) {
        guard retry == nil, refused == nil else { return }
        retry = Task { [weak self] in
            var wait = first
            while !Task.isCancelled {
                try? await Task.sleep(for: wait)
                wait = .seconds(15)
                guard let self, !Task.isCancelled, self.refused == nil else { return }
                let waiting = self.panes.filter { $0.value.unopened || $0.value.reopens }
                if waiting.isEmpty { break }
                for (slot, pane) in waiting {
                    guard let r = pane.request, self.panes[slot] === pane else { continue }   // a shared one, done already
                    _ = try? await self.open(r, in: slot, fresh: true)
                }
            }
            self?.retry = nil
        }
    }

    /// A slot's view went (a layout's slot: its pane left the layout, PanelNode.panesLeft): its pane closes on
    /// core unless another slot shows it, and an open under way for the slot is closed when it answers.
    func close(_ slot: UUID) {
        asks[slot] = nil
        if let pane = panes.removeValue(forKey: slot), !held(pane) { park(pane) }
        if panes.isEmpty { stopSoon() }
    }

    /// The last slot of a pane went: closed on core in a moment, unless its view is shown again first. A call's goes at
    /// once: its panel going is leaving the call, and the mic stops then, not a moment later.
    private func park(_ pane: PaneSession) {
        guard let r = pane.request, Self.usable(pane), pane.format != .call else { retire(pane, why: "its view went"); return }
        if let other = parked.removeValue(forKey: r) {
            other.closing.cancel()
            retire(other.pane, why: "parked twice")
        }
        let wait = Self.parkFor
        parked[r] = (pane, Task { [weak self] in
            try? await Task.sleep(for: wait)
            guard let self, !Task.isCancelled, self.parked[r]?.pane === pane else { return }
            self.parked[r] = nil
            self.retire(pane, why: "its view went")
        })
    }

    /// What the person is looking at changed (the channel or item in front): every open pane hears it,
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
            guard let self, !Task.isCancelled, self.idle else { return }
            self.stop()
        }
    }

    func send(_ frame: Frame) { socket?.send(frame) }

    /// A view shows `channel`'s trace (ch_N): core streams its runs' events here while one does.
    func hold(trace channel: String) {
        tracing[channel, default: 0] += 1
        linger?.cancel()
        linger = nil
        if tracing[channel] == 1 { reportTraces() }
        if socket == nil { Task { _ = try? await stream() } }
    }

    func release(trace channel: String) {
        tracing[channel, default: 1] -= 1
        guard tracing[channel] == 0 else { return }
        tracing[channel] = nil
        reportTraces()
        if idle { stopSoon() }
    }

    private func reportTraces() {
        socket?.send(Frame(tracesHeld: .init(channels: tracing.keys.sorted().prefix(50).map { .init(id: $0) })))
    }

    // MARK: the stream

    private func stream() async throws -> CoreSocket {
        if let refused { throw StreamRefused(message: refused) }
        if let socket { return socket }
        if let connecting { return try await connecting.value }
        let task = Task { try await connect() }
        connecting = task
        defer { connecting = nil }
        let s = try await task.value
        attach(s)
        return s
    }

    private func attach(_ s: CoreSocket) {
        socket = s
        connected = true
        reader = Task { [weak self] in await self?.read(s) }
        heldDue = true
        reportHeld()
        if !tracing.isEmpty {
            reportTraces()
            for c in tracing.keys { traced[c, default: 0] += 1 }       // what it missed while down
        }
    }

    private func stop() {
        for (_, kept) in parked {
            kept.closing.cancel()
            retire(kept.pane, why: "the stream stopped")
        }
        parked.removeAll()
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

    private func read(_ s: CoreSocket) async {
        while !Task.isCancelled {
            let frame: Frame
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
    func take(_ frame: Frame) {
        if let e = frame.event?.event, e.runEvents != nil || e.runUpdated != nil, let c = e.channel?.id { traced[c, default: 0] += 1 }
        guard let id = Self.paneID(frame) else { return }
        if let pane = panes.values.lazy.compactMap({ $0.session(for: id) }).first {   // a group's member too
            pane.receive(frame)
            if let closed = frame.paneCtl?.closed, pane.reopens {
                retryWaiting(first: closed.reason == "gone" ? .milliseconds(200) : .seconds(15))
            }
        } else if opening > 0, early.count < 256 {
            early.append(frame)
        }
    }

    /// The pane a `pane` or `pane_ctl` frame is for; nil for any other frame (events, terminals', none of this app's).
    private static func paneID(_ frame: Frame) -> String? {
        (frame.pane?.pane ?? frame.paneCtl?.pane)?.id.flatMap { $0.isEmpty ? nil : $0 }
    }

    /// Core turned the stream down: every pane closes saying why, and nothing asks again.
    private func refuse(_ why: String) {
        guard refused == nil else { return }
        refused = why
        Self.log.notice("stream refused: \(why, privacy: .public)")
        retry?.cancel()
        retry = nil
        for pane in panes.values { pane.refuse(why) }
        for (_, kept) in parked { kept.pane.refuse(why) }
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
        while !Task.isCancelled, !idle, refused == nil {
            try? await Task.sleep(for: .seconds(tries < 3 ? [1.0, 3.0, 8.0][tries] : 15))
            tries += 1
            guard !Task.isCancelled, !idle else { continue }
            let s: CoreSocket
            do { s = try await connect() } catch let no as StreamRefused {
                refuse(no.message)
                return
            } catch {
                continue
            }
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

    /// Every pane opened again from how it was asked for, in the same slot (a pane two slots share, once).
    func reopenAll() async {
        for (slot, pane) in panes {
            guard let r = pane.request, panes[slot] === pane else { continue }
            _ = try? await open(r, in: slot, fresh: true)
        }
    }

    /// The app went to the background (the iPhone suspends its sockets). Not while a call is live: its sound keeps the
    /// app running (the audio background mode), the stream with it, and opening its pane again would start a new call.
    func wentAway() {
        guard !panes.values.contains(where: { $0.format == .call && $0.phase.takesInput }) else { return }
        awaySince = Date()
    }

    /// Back (the app to the front, the Mac awake): away longer than core holds a pane, so they're opened
    /// again (drawn at once from core's snapshots); a shorter time, each asks for its content again,
    /// and one core no longer holds answers `gone` and opens again.
    func cameBack() async {
        let since = awaySince
        awaySince = nil
        guard !panes.isEmpty, refused == nil else { return }
        if let since, Date().timeIntervalSince(since) > 25 {
            stop()
            await reopenAll()
        } else {
            for pane in panes.values { pane.resend() }
            if panes.values.contains(where: { $0.reopens || $0.unopened }) { retryWaiting(first: .milliseconds(200)) }
        }
    }
}

extension PanelContent {
    /// The pane a panel with this shows in its slot (the panel's id): an extension's pane, or rota's accounts.
    var paneRequest: PaneRequest? {
        switch kind {
        case .pane: pane?.request()
        case .accounts: .accounts(source: source)
        default: nil
        }
    }
}

extension PanelNode {
    /// The panes its panels show, by slot.
    var paneSlots: [UUID: PaneRequest] {
        var slots: [UUID: PaneRequest] = [:]
        for p in leaves { if let r = p.content?.paneRequest { slots[p.id] = r } }
        return slots
    }

    /// The slots whose pane isn't in `new` any more: the panel closed, given something else (a channel picked into
    /// it), or not in the layout put up instead. Their panes close then, by the tiles (Panels, TouchTiles), not when
    /// their views go: a slot given other content keeps its panel, so a view's check for the panel kept a screen's
    /// video going for half an hour after a channel took its place (screenext, channel 11576 [12422]). One still in the
    /// layout, seen or not, stays.
    func panesLeft(for new: PanelNode) -> [UUID] {
        let had = paneSlots
        guard !had.isEmpty else { return [] }
        let now = new.paneSlots
        return had.compactMap { now[$0.key] == $0.value ? nil : $0.key }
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
                          open: { [weak self] r in                // a video pane seals a key and signs (PaneVideo.swift)
                              guard let self else { throw CancellationError() }
                              return try await self.openPane(r, on: api)
                          }, close: { try await api.closePane($0) },
                          memory: PaneMemory(file: disk?.folder.appending(path: "panes.json")))
        paneHubFor = (api.token, hub)
        return hub
    }
}
