import SwiftUI
import UserNotifications

// Mark complete and Dismiss on every Needs-you item (MB-616; James, channel 649 [18966]: "the "needs you" ones - right
// click > dismiss / mark complete"), wherever it shows: Needs you's list (the iPhone's tab, the iPad's column and tile,
// the Mac's panel), the Inbox's Needs you, Today's Waiting on you, a post that's in your Needs you, and its banner.
// Right-click on the Mac, a long press on the iPhone and iPad, a row's swipe there, and ⌘↩ and ⌘⌫ on the Mac's
// selected row (keys.toml's needs.*). It leaves at once, with Undo for 5 s; then the call goes. If core doesn't take
// it, it's back, with core's words. AppModel.needs does it; these are its words and views. Shared with the Mac.

/// What you did with it. Core keeps which for a post (`reason`), so the two read differently later.
enum NeedsAct: String, CaseIterable, Sendable {
    /// you dealt with it
    case complete
    /// taken off without acting
    case dismissed

    /// a menu's and Settings › Keys' words
    var title: String { self == .complete ? "Mark Complete" : "Dismiss" }
    /// a swipe's button, narrower
    var short: String { self == .complete ? "Complete" : "Dismiss" }
    /// the toast's
    var said: String { self == .complete ? "Marked complete" : "Dismissed" }
    /// the toast's for `n` at once (a channel's, MB-623)
    func said(_ n: Int) -> String { n == 1 ? said : self == .complete ? "Marked \(n) complete" : "Dismissed \(n)" }
    var symbol: String { self == .complete ? "checkmark.circle" : "xmark.circle" }
    /// its key's action in keys.toml
    var key: String { self == .complete ? "needs.complete" : "needs.dismiss" }

    init?(key: String) {
        guard let act = Self.allCases.first(where: { $0.key == key }) else { return nil }
        self = act
    }
}

/// What an act is on: a post (a decision for you, an agent's question), or a record at the version shown. A done
/// record goes to core as seen; a blocked or failed one as a dismiss, which only a core from release 45 has.
enum NeedsTarget: Hashable, Sendable {
    case post(Int)
    case record(id: String, version: Int, done: Bool)

    init(_ entry: NeedsEntry) {
        switch entry {
        case .post(let p): self = .post(p.id)
        case .record(let r): self = .record(r)
        }
    }

    static func record(_ r: NeedRecord) -> NeedsTarget { .record(id: r.id, version: r.version, done: r.isDone) }

    /// Today's card for it: its item's id is the post's (`post_12`)
    init?(card id: String) {
        guard let post = BoardV1.number(id), id.hasPrefix("post_") else { return nil }
        self = .post(post)
    }

    /// A list's row by its NeedsEntry id (`post_12`, `record:mac-m4/…`), enough for `AppModel.hidesNeeds`: a record's
    /// version and state aren't in it.
    init?(entry id: String) {
        if id.hasPrefix("post_"), let post = Int(id.dropFirst(5)) { self = .post(post) }
        else if id.hasPrefix("record:") { self = .record(id: String(id.dropFirst(7)), version: 0, done: false) }
        else { return nil }
    }

    /// whether it's a record that needs core's dismiss
    var needsDismiss: Bool { if case .record(_, _, false) = self { true } else { false } }
}

/// One act waiting for its Undo to run out, then on its way to core: its item is off every list and the badge
/// until core has answered.
struct NeedsPending: Identifiable, Equatable {
    let id = UUID()
    let target: NeedsTarget
    let act: NeedsAct
    /// the board it was done on (AppModel's generation): nothing goes to another
    let board: Int
    /// it offers Undo (not from a banner's button, where there's nothing to show it on)
    let undoable: Bool
    /// on its way to core: too late to undo
    var going = false
    /// the acts done together (a channel's Needs-you posts from its row's menu, MB-623): one Undo takes them all back
    var batch = UUID()
    /// when it was done: the toast shows the newest
    let at = Date()
}

/// Both acts, for a context menu (right-click, a long press). A blocked or failed record says it can't be dismissed
/// yet while core has no dismiss.
struct NeedsMenuItems: View {
    @Environment(AppModel.self) private var model
    let target: NeedsTarget

    var body: some View {
        if model.canAct(on: target) {
            ForEach(NeedsAct.allCases, id: \.self) { act in
                Button { model.needs(act, target) } label: { Label(act.title, systemImage: act.symbol) }
            }
        } else {
            Button {} label: { Label("Can't Be Dismissed Yet", systemImage: "clock") }.disabled(true)
        }
    }
}

/// Both as a row's swipe (the iPhone's and iPad's lists): Mark complete, the full swipe, then Dismiss.
struct NeedsSwipe: ViewModifier {
    @Environment(AppModel.self) private var model
    let target: NeedsTarget

    func body(content: Content) -> some View {
        content.swipeActions(edge: .trailing, allowsFullSwipe: true) {
            if model.canAct(on: target) {
                Button { model.needs(.complete, target) } label: { Label(NeedsAct.complete.short, systemImage: "checkmark") }
                    .tint(Tone.done)
                Button { model.needs(.dismissed, target) } label: { Label(NeedsAct.dismissed.short, systemImage: "xmark") }
                    .tint(.gray)
            }
        }
        .modifier(NeedsVoiceActions(target: target))
    }
}

/// Mark complete and Dismiss as VoiceOver's actions on a row (MB-1159), as the swipe has them: a row's settle is one
/// flick away, not only behind a swipe VoiceOver can't make.
struct NeedsVoiceActions: ViewModifier {
    /// optional: a row drawn without the app's model (a render test) has no acts
    @Environment(AppModel.self) private var model: AppModel?
    let target: NeedsTarget

    func body(content: Content) -> some View {
        if let model, model.canAct(on: target) {
            content
                .accessibilityAction(named: NeedsAct.complete.short) { model.needs(.complete, target) }
                .accessibilityAction(named: NeedsAct.dismissed.short) { model.needs(.dismissed, target) }
        } else {
            content
        }
    }
}

extension View {
    func needsSwipe(_ target: NeedsTarget) -> some View { modifier(NeedsSwipe(target: target)) }
}

/// "Dismissed · Undo" while the newest act waits to go: at the foot of the Mac's window and of the iPhone's and
/// iPad's screens, where ArrangedToast is. It goes when the call does. A channel's Needs-you posts done together are
/// one ("Dismissed 3"), and so is a Mark as Read (MB-623): Undo takes back the newest.
struct NeedsUndoToast: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let waiting = model.needsPending.filter { $0.undoable && !$0.going }
        let batches = Dictionary(grouping: waiting, by: \.batch)
        let reads = model.readPending.filter { !$0.going }
        let count = batches.count + reads.count
        if let last = waiting.last, reads.last.map({ $0.at <= last.at }) ?? true {
            let said = last.act.said(batches[last.batch]?.count ?? 1)
            MoveToast(text: count > 1 ? "\(said) · \(count) waiting" : said,
                      tone: Tone.new, action: ("Undo", { withAnimation(.snappy) { model.undoNeeds(last) } })) {}
                .id(last.batch)
                .accessibilityIdentifier("needs-undo")
        } else if let read = reads.last {
            MoveToast(text: count > 1 ? "\(read.said) · \(count) waiting" : read.said,
                      tone: Tone.new, action: ("Undo", { withAnimation(.snappy) { model.undoRead(read) } })) {}
                .id(read.id)
                .accessibilityIdentifier("needs-undo")
        }
    }
}

/// Mark Complete and Dismiss on a banner for something in your Needs you (MB-547's banners): under its Options on the
/// Mac, a long press on the iPhone and iPad. Done at once, as there's no Undo to show there; if core doesn't take it,
/// the app says so (a notification, when the app isn't open on the iPhone).
enum NeedsBanner {
    /// a post in your Needs you without buttons of its own (a question, a request; a decision's on the Mac)
    static let postCategory = "needs-post"
    /// a record blocked on you, or failed
    static let recordCategory = "needs-record"

    static func action(_ act: NeedsAct) -> String { "needs-\(act.rawValue)" }

    /// both, the phone unlocked first (as Reply and a decision's options are)
    static var actions: [UNNotificationAction] {
        NeedsAct.allCases.map { UNNotificationAction(identifier: action($0), title: $0.title, options: [.authenticationRequired]) }
    }

    /// a post's: `reply` first where there is one (the iPhone's and iPad's)
    static func postActions(reply: UNNotificationAction? = nil) -> UNNotificationCategory {
        UNNotificationCategory(identifier: postCategory, actions: [reply].compactMap { $0 } + actions,
                               intentIdentifiers: [], options: [])
    }

    static var recordActions: UNNotificationCategory {
        UNNotificationCategory(identifier: recordCategory, actions: actions, intentIdentifiers: [], options: [])
    }

    /// A record's banner's userInfo: what tapping it opens (`need`), and the version and state the acts send.
    static func info(_ r: NeedRecord) -> [String: Any] { ["need": r.id, "need_version": r.version, "need_done": r.isDone] }

    /// What a banner's action stands for: the act and its item (worked out without the network, for the tests).
    static func act(action: String, info: [AnyHashable: Any]) -> (NeedsAct, NeedsTarget)? {
        guard let act = NeedsAct.allCases.first(where: { Self.action($0) == action }) else { return nil }
        func int(_ key: String) -> Int? { (info[key] as? Int) ?? (info[key] as? NSNumber)?.intValue }
        if let id = info["need"] as? String, let version = int("need_version") {
            return (act, .record(id: id, version: version, done: (info["need_done"] as? Bool) ?? false))
        }
        return int("message_id").map { (act, .post($0)) }
    }

    /// Without the app's model (the iPhone's app woken for the banner): the call itself. If core doesn't take it, a
    /// notification says so.
    static func perform(_ act: NeedsAct, _ target: NeedsTarget, api: API) async {
        do {
            switch target {
            case .post(let id): try await api.needsYouDone(id, reason: act)
            case .record(let id, let version, true): try await api.needsRecordSeen(id, version: version)
            case .record(let id, let version, false): try await api.needsRecordDismiss(id, version: version)
            }
        } catch let e as BoardV1.Failure where e.status == 404 && !AppModel.noRoute(e) {
            return                                                   // gone already
        } catch {
            let content = UNMutableNotificationContent()
            content.title = act == .complete ? "It wasn't marked complete" : "It wasn't dismissed"
            content.body = LoadFailure(error).message
            content.threadIdentifier = "needs"
            try? await UNUserNotificationCenter.current().add(
                UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
        }
    }
}
