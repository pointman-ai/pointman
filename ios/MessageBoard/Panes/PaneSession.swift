import Foundation

// One open pane (docs/dev/panes.md, "Opening a pane", "Frames", "Kept when the node is away"): what
// core answered the open with, then the node's frames by id. It draws at once from the open's answer
// (the pane's last content, kept by core), and the node's own content replaces it when it comes.
// Frames are stream.proto's (StreamFrames): the content is kept as the node sent it (PaneContent), edits
// apply to that (PaneEdits), and it's drawn as today's blocks and boards (TypedBlocks, BoardV1.plain).
// Inputs go out with this side's seq; the node answers with an edit, or `refused` and why, and then
// what showed early snaps back (`revision` moves, and the views drop their local state).
// Shared with the Mac.

/// Where a pane's frames go: the stream (shared by the app's panes), or a test's fake.
protocol PaneLink: AnyObject {
    func send(_ frame: Frame)
}

/// What the person is looking at, as ids only (panes.md, "Context"): sent with the open and to every
/// open pane as it changes.
struct PaneContext: Hashable {
    var channel: String?
    var item: String?
    var agent: String?
    var post: String?
    var file: String?

    /// As stream.proto and CreatePane carry it: ids as messages, the agent by its handle (without the @) and the item by its
    /// ref, as their names.
    var typed: Components.Schemas.PaneContext {
        .init(agent: agent.map { a in .init(String(a.drop { $0 == "@" })) }, channel: channel.map { .init($0) }, file: file.map { .init($0) },
              item: item.map { .init($0) }, post: post.map { .init($0) })
    }
}

/// Core's answer to CreatePane (channel 5179 [5239]): the pane, and its last content when core has
/// it (`snapshot`), so it draws at once. `state` is opening, open, away or closed; an away pane (its
/// node gone) has no id, only the snapshot.
struct PaneOpened: Decodable, Hashable {
    var id: String?
    let `extension`: String
    var open: String?
    var machine: String?
    var state: String?
    var format: PaneFormat?
    var title: String?
    var openedBy: String?
    var snapshot: Snapshot?
    /// a video pane's key, from this app's own open (core's answer never has it)
    var video: VideoKey? = nil
    /// a call pane's, the same way
    var call: VideoKey? = nil
    /// a pane opened on every machine that runs its extension (`machines = "all"`; EXT-65): each machine's open
    /// answer, this one's first among them
    var group: [PaneOpened]? = nil

    struct Snapshot: Codable, Hashable {
        var format: PaneFormat?
        var title: String?
        /// when it was last the node's own (ISO, as every /v1 time)
        var asOf: String?
        /// as it's drawn: today's blocks, or the board
        var blocks: JSONValue?
        var board: JSONValue?
        /// as core keeps it, the node's edits' base (CreatePane's answer has it; what this device kept, PaneMemory, doesn't)
        var content: Components.Schemas.PaneContent? = nil

        enum CodingKeys: String, CodingKey {
            case format, title, blocks, board
            case asOf = "as_of"
        }
    }

    enum CodingKeys: String, CodingKey {
        case id, `extension`, open, machine, state, format, title, snapshot, group
        case openedBy = "opened_by"
    }

    init(id: String? = nil, extension ext: String, open: String? = nil, machine: String? = nil, state: String? = nil,
         format: PaneFormat? = nil, title: String? = nil, openedBy: String? = nil, snapshot: Snapshot? = nil, video: VideoKey? = nil,
         group: [PaneOpened]? = nil) {
        self.id = id
        self.extension = ext
        self.open = open
        self.machine = machine
        self.state = state
        self.format = format
        self.title = title
        self.openedBy = openedBy
        self.snapshot = snapshot
        self.video = video
        self.group = group
    }

    /// CreatePane's pane: states and formats as words, who opened it from `linked`, a snapshot's blocks as today's block
    /// dicts (TypedBlocks) and its time as /v1 wrote it.
    init(_ p: Components.Schemas.Pane, linked: Linked) {
        func format(_ f: String?) -> PaneFormat? { BoardV1.word(f, "PANE_FORMAT_").flatMap(PaneFormat.init(rawValue:)) }
        let snapshot = p.snapshot.map { s in
            Snapshot(format: format(s.format), title: s.title, asOf: s.asOf.map { BoardV1.fractional.string(from: $0) },
                     blocks: s.blocks.map { .array($0.compactMap { TypedBlocks.dict($0, linked: linked) }) },
                     board: s.board.flatMap { BoardV1.plain($0) }, content: .init(blocks: s.blocks, board: s.board))
        }
        self.init(id: p.id, extension: p._extension?.id ?? "", open: p.open, machine: MachineNames.shared.key(p.machine), state: BoardV1.word(p.state, "STATE_"),
                  format: format(p.format), title: p.title, openedBy: linked.member(p.openedBy)?.handle, snapshot: snapshot,
                  group: p.group.map { $0.map { PaneOpened($0, linked: linked) } })
    }
}

/// /v1's times: ISO 8601, with or without fractions of a second.
enum PaneTime {
    static func date(_ text: String?) -> Date? {
        guard let text else { return nil }
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: text) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: text)
    }

    /// A time as the node reads one: ISO 8601 with milliseconds, in UTC (a `traces` list's `before`).
    static func text(_ date: Date) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: date)
    }
}

@MainActor @Observable
final class PaneSession: Identifiable {
    enum Phase: Equatable {
        /// asked for; the node hasn't said `opened` yet (the snapshot may show meanwhile)
        case opening
        case live
        /// the node is away: its last content shows greyed, inputs off
        case away(asOf: Date?)
        case closed(String)

        var takesInput: Bool { self == .live }
    }

    nonisolated let id: String
    /// how it was asked for, so the hub can open it again (after the stream was gone too long)
    let request: PaneRequest?
    let ext: String
    let machine: String?
    /// who opened it (a handle): an agent's pane says so
    let openedBy: String?
    private(set) var phase: Phase
    private(set) var format: PaneFormat?
    private(set) var title: String?
    /// as it's drawn: `blocks`, the array of today's blocks; `board`, the board object
    private(set) var content: JSONValue?
    /// as the node sent it, which its edits apply to (nil while only what this device kept shows)
    @ObservationIgnored private(set) var typed: Components.Schemas.PaneContent?
    /// moves on whenever the content is the node's anew, and on a refusal: views key local state to it
    private(set) var revision = 0
    /// the node's reason for the last input it refused, until the next input
    private(set) var refusal: String?
    /// an edit didn't apply: what shows may be wrong until the node sends the whole content again
    private(set) var stale = false
    private(set) var asOf: Date?
    /// why core or the node closed it, as the code came (`gone`, `node_gone`, `idle`…)
    private(set) var closedCode: String?
    /// a page pane's file under the pane (`opened`'s `path`)
    private(set) var pagePath: String?
    /// the node's `message`s for a page pane's page, held until it has loaded (EXT-220)
    @ObservationIgnored var pageInbox = PanePageInbox()
    /// a video pane's frames, on a path of their own (Panes/PaneVideo.swift)
    let video: VideoFeed?
    /// a call pane's sound and events, on a path of their own (Panes/PaneCall.swift)
    let call: CallFeed?
    /// the same pane on the group's other machines (EXT-65): each an ordinary pane, its frames by its own id, drawn
    /// with this one as one view (PaneGroupView)
    let members: [PaneSession]
    /// its machine's control (Panes/PaneControl.swift, EXT-60): a video pane whose `opened` says `control` (EXT-156 §4)
    private(set) var control: PaneControl?
    /// its pointer moves and scrolls, at most 30 a second
    @ObservationIgnored private(set) var remotePacer: RemotePacer?

    private var seqIn: UInt64?
    private var seqOut: UInt64 = 0
    private weak var link: PaneLink?
    /// told each time the node's content arrives (the hub keeps it for next time: PaneMemory)
    @ObservationIgnored var onContent: ((PaneSession) -> Void)?

    /// A page's file, as its node sent it (`pane.file`, in parts of up to 1 MiB).
    struct File: Equatable {
        let status: Int
        let type: String
        let data: Data
    }

    /// a page's files on their way, by this app's own request number
    @ObservationIgnored private var files: [Int: (parts: [Data], status: Int, type: String, done: CheckedContinuation<File, Error>)] = [:]
    @ObservationIgnored private var lastReq = 0

    init(_ opened: PaneOpened, request: PaneRequest? = nil, link: PaneLink?) {
        id = opened.id ?? ""
        self.request = request
        ext = opened.extension
        machine = opened.machine
        openedBy = opened.openedBy
        format = opened.video != nil ? .video : opened.call != nil ? .call : opened.format ?? opened.snapshot?.format
        title = opened.title ?? opened.snapshot?.title
        content = opened.snapshot.flatMap { $0.blocks ?? $0.board }
        typed = opened.snapshot?.content
        let asOf = PaneTime.date(opened.snapshot?.asOf)
        self.asOf = asOf
        switch opened.state {
        case "away": phase = .away(asOf: asOf)
        case "open": phase = .live
        case "closed": phase = .closed(TermFrame.reason(nil))
        default: phase = .opening
        }
        self.link = link
        video = opened.id == nil ? nil : opened.video.map { VideoFeed(paneID: opened.id ?? "", machine: $0.machine, key: $0.key) }
        call = opened.id == nil ? nil : opened.call.map { CallFeed(paneID: opened.id ?? "", machine: $0.machine, key: $0.key) }
        // every machine but this one's (core lists it first too); an away one has no id, only its snapshot
        members = (opened.group ?? []).filter { $0.machine != opened.machine }.map { PaneSession($0, link: link) }
    }

    /// core had no node to open it on: only its snapshot shows, until it's opened again
    var unopened: Bool { id.isEmpty }

    // MARK: from the node (through core)

    func receive(_ frame: Frame) {
        if let p = frame.pane, p.pane?.id == id { pane(p) }
        if let c = frame.paneCtl, c.pane?.id == id { control(c) }
    }

    private func pane(_ frame: Components.Schemas.PaneFrame) {
        guard let seq = StreamFrames.number(frame.seq) else { return }
        if let last = seqIn, seq <= last { return }                 // an old or repeated frame
        seqIn = seq
        if let set = frame.set {
            if format == nil { format = set.board != nil ? .board : .blocks }   // its opened came before the stream did
            if phase == .opening { phase = .live }
            show(set)
            stale = false
            fresh()
        } else if let edit = frame.edit {
            // all or none, on the content as the node sent it: one that can't apply is dropped whole
            guard let base = typed, let after = try? PaneEdits.apply(base, edit.edits) else {
                stale = true                                         // the node's next set puts it right
                resend()
                return
            }
            show(after)
            fresh()
        } else if let file = frame.file {
            self.file(file)
        } else if let refused = frame.refused {
            refusal = refused.reason.flatMap { $0.isEmpty ? nil : $0 } ?? "That didn't go through."
            revision += 1                                            // what showed early snaps back
        } else if let message = frame.message, format == .page {
            // data for the page, as JSON's own values (null as NSNull): only a page has one to hand it to
            let json = (try? JSONEncoder().encode(message.data)).flatMap { try? JSONSerialization.jsonObject(with: $0, options: .fragmentsAllowed) }
            pageInbox.take(json ?? NSNull())
        }
    }

    /// The node's content, kept as it came and drawn as today's blocks (or the board).
    private func show(_ c: Components.Schemas.PaneContent) {
        typed = c
        content = format == .board ? BoardV1.plain(c.board ?? .init()) : .array((c.blocks ?? []).compactMap { TypedBlocks.dict($0) })
    }

    private func control(_ frame: Components.Schemas.PaneCtlFrame) {
        if let opened = frame.opened {
            if let f = BoardV1.word(opened.format, "PANE_FORMAT_").flatMap(PaneFormat.init) { format = f }
            if let t = opened.title { title = t }
            if let p = opened.path { pagePath = p }
            phase = .live
            if control == nil, Self.controllable(opened, video: video != nil) {
                control = PaneControl()
                remotePacer = RemotePacer { [weak self] in self?.put($0) }
            }
            video?.opened(opened)
            call?.opened(opened)
        } else if let direct = frame.direct {
            video?.reachable(direct)                                 // where the node can be reached now
            call?.reachable(direct)
        } else if let t = frame.title {
            if let t = t.title { title = t }
        } else if let controlled = frame.controlled {
            control?.controlled(controlled)                          // the grant the node holds now, or none and why
            if control?.on != true { remotePacer?.drop() }
        } else if let closed = frame.closed {
            let reason = closed.reason
            closedCode = reason
            let keeps = format == .blocks || format == .board
            if reason == "node_gone", keeps, content != nil {
                if let at = closed.asOf { asOf = at }
                phase = .away(asOf: asOf ?? Date())
            } else {
                phase = .closed(Self.reason(reason))
            }
            dropFiles()
            video?.stop()
            call?.stop()
            control?.stop()
        }
    }

    /// The node's content is current: the time shown greyed later is now.
    private func fresh() {
        asOf = Date()
        revision += 1
        if case .away = phase { phase = .live }
        onContent?(self)
    }

    /// One part of a page's file: kept until the last, then handed to whoever asked.
    private func file(_ frame: Components.Schemas.PaneFrameFile) {
        guard let req = StreamFrames.number(frame.req).flatMap({ Int(exactly: $0) }), var f = files[req] else { return }
        if let b64 = frame.data, let d = Data(base64Encoded: b64) { f.parts.append(d) }
        if let status = frame.status { f.status = Int(status) }
        if let type = frame.contentType { f.type = type }
        if frame.more != true {
            files[req] = nil
            f.done.resume(returning: File(status: f.status, type: f.type, data: f.parts.reduce(Data(), +)))
        } else {
            files[req] = f
        }
    }

    /// A page's file under the pane (`pane_ctl.get {path, req}`), from its node through core.
    /// Fails if the pane closes first, or after 30 s with no last part.
    func get(_ path: String) async throws -> File {
        guard phase.takesInput || phase == .opening, let link else { throw URLError(.resourceUnavailable) }
        lastReq += 1
        let req = lastReq
        Task { [weak self] in
            try? await Task.sleep(for: .seconds(30))
            self?.files.removeValue(forKey: req)?.done.resume(throwing: URLError(.timedOut))
        }
        return try await withCheckedThrowingContinuation { done in
            files[req] = ([], 200, "application/octet-stream", done)
            link.send(Frame(paneCtl: .init(get: .init(path: path, req: String(req)), pane: .init(id))))
        }
    }

    // MARK: to the node

    /// An input from the content. Ignored unless the pane is live.
    func send(_ input: PaneInput) {
        guard phase.takesInput, let link, let typed = input.typed else { return }
        refusal = nil
        link.send(Frame(pane: .init(input: typed, pane: .init(id), seq: StreamFrames.text(seqOut))))
        seqOut += 1
    }

    /// An input to the controlled Mac (EXT-60): only while the grant holds; moves and scrolls paced.
    func sendRemote(_ event: RemoteEvent) {
        guard control?.on == true, phase.takesInput else { return }
        remotePacer?.take(event)
    }

    /// what the pacer lets go, as a `pane.input`
    private func put(_ event: RemoteEvent) {
        guard control?.on == true, phase.takesInput, let link, let typed = event.typed else { return }
        link.send(Frame(pane: .init(input: typed, pane: .init(id), seq: StreamFrames.text(seqOut))))
        seqOut += 1
    }

    /// Closed by core for a reason that passes (its node or this app away, idle, core restarted): the hub
    /// opens it again in its place. One the node or extension closed itself, or this app did, stays shut.
    var reopens: Bool {
        if format == .call { return false }                          // a call is joined by asking, never again by itself (CallStore)
        if case .away = phase { return true }
        guard case .closed = phase, let code = closedCode else { return false }
        return Self.passing.contains(code)
    }

    /// `no_viewer`: a video pane's node closed it after a minute with no path attached (docs/dev/video.md);
    /// shown again, it opens again and keeps looking for one
    static let passing: Set<String> = ["gone", "node_gone", "idle", "too long", "app gone", "app_gone", "no node took it", "no_viewer"]

    /// A pane's close reasons in words (core's sweep and the node's; terminals keep their own).
    static func reason(_ code: String?) -> String {
        switch code {
        case "idle": return "Closed after 30 minutes with nothing done in it."
        case "too long": return "Closed after 24 hours open."
        case "gone", "app gone", "app_gone": return "It closed while this app was away."
        case "no node took it": return "No machine took it in time."
        case "node_gone": return "The machine's node went offline."
        case "no_viewer": return "Closed after a minute with no direct path to it."
        default: return TermFrame.reason(code)
        }
    }

    /// Ask the node for the whole content again: an edit didn't apply, or frames may have been missed
    /// while the stream was down.
    /// Every pane of its group's ids, this one's first (an away one has none).
    var everyID: [String] { ([id] + members.map(\.id)).filter { !$0.isEmpty } }

    /// The pane with this id: this one, or one of its group's.
    func session(for paneID: String) -> PaneSession? {
        paneID == id ? self : members.first { $0.id == paneID }
    }

    func resend() {
        members.forEach { $0.resend() }
        guard phase.takesInput || phase == .opening, format == nil || format == .blocks || format == .board else { return }
        link?.send(Frame(paneCtl: .init(pane: .init(id), resend: .init())))
    }

    func context(_ c: PaneContext) {
        members.forEach { $0.context(c) }
        guard phase.takesInput else { return }
        link?.send(Frame(paneCtl: .init(context: .init(context: c == PaneContext() ? nil : c.typed), pane: .init(id))))
    }

    func close() {
        members.forEach { $0.close() }
        if case .closed = phase { return }
        guard !unopened else { phase = .closed(TermFrame.reason("closed")); return }
        link?.send(Frame(paneCtl: .init(close: .init(reason: "closed"), pane: .init(id))))
        phase = .closed(TermFrame.reason("closed"))
        dropFiles()
        video?.stop()
        call?.stop()
        control?.stop()
    }

    /// Core turned this app's stream down (PaneHub.refused): closed, saying why, and not opened again.
    func refuse(_ why: String) {
        members.forEach { $0.refuse(why) }
        closedCode = nil
        phase = .closed(why)
        dropFiles()
        video?.stop()
        control?.stop()
    }

    private func dropFiles() {
        let waiting = files
        files.removeAll()
        for f in waiting.values { f.done.resume(throwing: URLError(.cancelled)) }
    }
}
