import Foundation
import SwiftUI

// The engagement log from the apps (James, channel 9495: search and recsys; core's engage.py). A visit opens when
// a channel or a task comes on screen, saying where it was opened from, and closes when it goes, with the seconds
// it was on screen and whether its end was seen. Core counts each closed visit good or bad for what it showed,
// and that ranks search. A screen makes one call, `.engagement(subject)`, and says where its end is with
// `.readToEnd(_:)`; what opens a channel or a task says how first (`note`), or a row on screen offers it
// (`offer`, RouteLink). Nothing here is retried or shown: a call that fails is dropped. Shared with the Mac.

@MainActor
final class Engagements {
    typealias Source = BoardV1.EngageSource

    /// Where a visit came from: a push, a mention (Needs you, the inbox), a search (with its words), a list
    /// (a channel's threads, a project's board), a link in a post, or anything else.
    struct From: Equatable {
        var source: Source
        var query: String? = nil
        static let other = From(source: .other)
    }

    /// What goes to core: a visit opening (answered with its id, nil when it didn't work), or closing.
    enum Call: Equatable {
        case open(subject: String, from: From)
        case close(id: String, dwell: Double, readToEnd: Bool)
    }

    /// One screen's visit to what it shows. Its clock runs while it's on screen with the app in front.
    @MainActor
    final class Visit {
        let subject: String
        /// where it came from; `other` once the background has closed it (back to the app, not sent to it)
        fileprivate(set) var from: From
        /// core's id for it, once the open's answered (nil: it wasn't)
        fileprivate var id: Task<String?, Never>?
        /// seconds on screen so far, and since when it's been counting (nil: it isn't now)
        fileprivate var counted: TimeInterval = 0
        fileprivate var since: TimeInterval?
        fileprivate var onScreen = true
        /// its end is on screen now (a channel's newest post, a task's last line), and was during this visit
        fileprivate var atEnd = false
        fileprivate(set) var readToEnd = false
        /// open; closed by the background (it opens again when it's back on screen); or over
        fileprivate var state = State.open
        fileprivate enum State { case open, away, closed }

        fileprivate init(subject: String, from: From) {
            self.subject = subject
            self.from = from
        }
    }

    /// sends a call to core instead of `api` (tests record them)
    private let send: ((Call) async -> String?)?
    /// seconds on a clock that doesn't jump with the date (tests move their own)
    private let clock: () -> TimeInterval
    /// the app's board, for its calls
    var api: () -> API? = { nil }
    /// how what's about to open was opened, and when that was said
    private var notes: [String: (from: From, at: TimeInterval)] = [:]
    /// what the rows on screen open, and from where (`offer`), and until when once their row has gone
    private var offers: [String: (from: From, until: TimeInterval?)] = [:]
    /// the visits not over yet: open, or closed by the background to open again
    private var visits: [ObjectIdentifier: Visit] = [:]
    /// the app's in the background (or the Mac asleep): its visits closed, to open again when it's back
    private var away = false
    /// the Mac app is behind another one: the clocks stop
    private var paused = false
    /// the calls under way, for tests to wait on (`sent`)
    private var calls: [Task<Void, Never>] = []

    /// A note's good this long: what it was said for comes on screen at once, or it didn't open from there.
    static let noteFor: TimeInterval = 20
    /// An offer's good this long after its row went: the row may go before what it opened comes on screen.
    static let offerFor: TimeInterval = 2

    init(send: ((Call) async -> String?)? = nil, clock: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }) {
        self.send = send
        self.clock = clock
    }

    /// One call to core, on the board the app has now.
    private func post(_ call: Call) async -> String? {
        if let send { return await send(call) }
        guard let api = api() else { return nil }
        switch call {
        case .open(let subject, let from):
            return try? await api.openEngagement(subject, from: from.source, query: from.query)
        case .close(let id, let dwell, let readToEnd):
            try? await api.closeEngagement(id, dwell: dwell, readToEnd: readToEnd)
            return nil
        }
    }

    /// What a route's visit is to: a channel (`thr_12`) or an item (its id or ref); nil for anything else.
    nonisolated static func subject(_ route: Route) -> String? {
        switch route {
        case .channel(let id, _): "thr_\(id)"
        case .item(let id): id
        default: nil
        }
    }

    /// How what opens next was opened: said just before it opens (a push, a mention, a link…), and taken once
    /// as it comes on screen. Anything opened with neither a note nor an offer opened from `other`.
    func note(_ route: Route, _ source: Source, query: String? = nil) {
        guard let subject = Self.subject(route) else { return }
        notes[subject] = (Self.from(source, query), clock())
    }

    /// A row on screen opens this, from there (a channel's list, a search's results): the iPhone's rows open by
    /// NavigationLink, whose tap the app doesn't hear, so what it opens takes the offer if nothing noted otherwise.
    func offer(_ route: Route, _ source: Source, query: String? = nil) {
        guard let subject = Self.subject(route) else { return }
        offers[subject] = (Self.from(source, query), nil)
    }

    /// The row's gone (what it opened covers it, or it scrolled away): its offer lasts a moment more.
    func withdraw(_ route: Route) {
        guard let subject = Self.subject(route), let offer = offers[subject], offer.until == nil else { return }
        offers[subject] = (offer.from, clock() + Self.offerFor)
    }

    private static func from(_ source: Source, _ query: String?) -> From {
        let words = query?.trimmingCharacters(in: .whitespacesAndNewlines)
        return From(source: source, query: source == .search && words?.isEmpty == false ? words : nil)
    }

    // MARK: a screen's visit

    /// A screen came on screen showing `subject`: its visit starts, from where its note says.
    func open(_ subject: String) -> Visit {
        let visit = Visit(subject: subject, from: take(subject))
        visits[ObjectIdentifier(visit)] = visit
        start(visit)
        return visit
    }

    /// Its screen's covered, or its tab left: the clock stops, and the visit goes on.
    func hide(_ visit: Visit) {
        stopClock(visit)
        visit.onScreen = false
    }

    /// Its screen's back: the clock runs again. One the background closed opens again (`again`).
    func show(_ visit: Visit) {
        visit.onScreen = true
        switch visit.state {
        case .open: if visit.since == nil, !paused, !away { visit.since = clock() }
        case .away: if !away { again(visit) }
        case .closed: break
        }
    }

    /// Whether the screen shows its end now: once it has, the visit was read to the end.
    func atEnd(_ visit: Visit, _ at: Bool) {
        visit.atEnd = at
        if at { visit.readToEnd = true }
    }

    /// The visit's over (its screen went, or something else took its place there): closed once, with the
    /// seconds it was on screen and whether its end was seen.
    func close(_ visit: Visit) {
        let open = visit.state == .open
        visit.state = .closed
        visits[ObjectIdentifier(visit)] = nil
        if open { finish(visit) }
    }

    // MARK: the app

    /// The app went to the background (the Mac to sleep): every visit closes now, since the app may not come
    /// back; those still on screen when it does open again (`again`).
    func wentAway() {
        guard !away else { return }
        for visit in visits.values where visit.state == .open {
            finish(visit)
            visit.state = .away
        }
        away = true
    }

    /// Back in front.
    func cameBack() {
        guard away else { return }
        away = false
        for visit in visits.values where visit.state == .away && visit.onScreen { again(visit) }
    }

    /// The Mac app went behind another, or came back in front: its visits' clocks stop while it's behind.
    func pause(_ on: Bool) {
        guard on != paused else { return }
        paused = on
        for visit in visits.values where visit.state == .open && visit.onScreen {
            if on { stopClock(visit) } else if visit.since == nil, !away { visit.since = clock() }
        }
    }

    /// Tests: returns once every call made so far has been answered.
    func sent() async {
        while let next = calls.first {
            await next.value
            calls.removeFirst()
        }
    }

    // MARK: inside

    /// Where a visit opening now came from: its note, else its row's offer, else `other`; each taken once.
    private func take(_ subject: String) -> From {
        let now = clock()
        notes = notes.filter { now - $0.value.at < Self.noteFor }
        offers = offers.filter { $0.value.until.map { now < $0 } ?? true }
        let offered = offers.removeValue(forKey: subject)?.from
        return notes.removeValue(forKey: subject)?.from ?? offered ?? .other
    }

    /// A visit the background closed, open again now it's on screen with the app in front: from `other`, since
    /// coming back to the app isn't being sent to it (core counts a quick look bad only for a mention, push or
    /// search), and a search's words aren't counted twice.
    private func again(_ visit: Visit) {
        visit.from = .other
        start(visit)
    }

    /// Opens a visit with core, its clock at 0 and running if it's on screen and the app in front; read to the
    /// end only if its end is on screen. In the background it waits to be back.
    private func start(_ visit: Visit) {
        visit.counted = 0
        visit.readToEnd = visit.atEnd
        visit.since = nil
        guard !away else {
            visit.state = .away
            return
        }
        visit.state = .open
        let call = Call.open(subject: visit.subject, from: visit.from)
        let opening = Task { await post(call) }
        visit.id = opening
        calls.append(Task { _ = await opening.value })
        if visit.onScreen, !paused { visit.since = clock() }
    }

    /// Sends its close, once core has answered its open (none if the open didn't work).
    private func finish(_ visit: Visit) {
        stopClock(visit)
        guard let opening = visit.id else { return }
        visit.id = nil
        let dwell = visit.counted, read = visit.readToEnd
        calls.append(Task {
            guard let id = await opening.value else { return }
            _ = await post(.close(id: id, dwell: dwell, readToEnd: read))
        })
    }

    private func stopClock(_ visit: Visit) {
        if let since = visit.since { visit.counted += max(0, clock() - since) }
        visit.since = nil
    }
}

// MARK: - on a screen

extension View {
    /// This screen shows `subject` (a channel, `thr_12`; an item, its id or ref): a visit opens as it comes on
    /// screen, and closes when it goes or another subject takes its place. nil: it's no visit of its own (a
    /// channel under its task's card). `onScreen`: false while something covers it that SwiftUI doesn't say
    /// (the iPhone's pane cards).
    func engagement(_ subject: String?, onScreen: Bool = true) -> some View {
        modifier(EngagementVisit(subject: subject, onScreen: onScreen))
    }

    /// Whether the end of what this screen shows is on screen now, for its visit (`engagement`, above it).
    func readToEnd(_ at: Bool) -> some View {
        modifier(ReadToEnd(at: at))
    }
}

private struct EngagementVisit: ViewModifier {
    @Environment(AppModel.self) private var model
    let subject: String?
    let onScreen: Bool
    @State private var keeper = VisitKeeper()

    func body(content: Content) -> some View {
        content
            .onPreferenceChange(EndOnScreen.self) { at in keeper.atEnd(at) }
            .onAppear { keeper.appeared = true; follow() }
            .onDisappear { keeper.appeared = false; follow() }
            .onChange(of: subject) { _, _ in follow() }
            .onChange(of: onScreen) { _, _ in follow() }
    }

    private func follow() {
        keeper.follow(subject, visible: keeper.appeared && onScreen, in: model.engagements)
    }
}

/// A screen's visit, kept as long as the screen is: when it goes, so does its visit.
@MainActor
private final class VisitKeeper {
    var appeared = false
    private var visit: Engagements.Visit?
    private var log: Engagements?
    private var end = false

    func follow(_ subject: String?, visible: Bool, in log: Engagements) {
        self.log = log
        if let visit, visit.subject != subject {          // another took its place
            log.close(visit)
            self.visit = nil
        }
        guard let subject else { return }
        if let visit {
            if visible { log.show(visit) } else { log.hide(visit) }
        } else if visible {
            let made = log.open(subject)
            log.atEnd(made, end)
            visit = made
        }
    }

    func atEnd(_ at: Bool) {
        end = at
        if let visit { log?.atEnd(visit, at) }
    }

    deinit {
        guard let visit, let log else { return }
        Task { @MainActor in log.close(visit) }
    }
}

/// The end of what a screen shows is on screen.
private struct EndOnScreen: PreferenceKey {
    static let defaultValue = false
    static func reduce(value: inout Bool, nextValue: () -> Bool) { value = value || nextValue() }
}

/// Held a second before it counts: a channel opening at its end on its way to where you left off hasn't been
/// read to the end.
private struct ReadToEnd: ViewModifier {
    let at: Bool
    @State private var held = false

    func body(content: Content) -> some View {
        content
            .preference(key: EndOnScreen.self, value: held)
            .task(id: at) {
                guard at else { held = false; return }
                try? await Task.sleep(for: .seconds(1))
                if !Task.isCancelled { held = true }
            }
    }
}
