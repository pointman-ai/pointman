import Foundation
import UserNotifications

// Answering from a notification, without opening the app (iPhone): Reply on mentions, DMs and
// replies, and a decision's options as buttons, with Other… opening its card. The phone has to be
// unlocked for any of them; then the board call runs in the background, and if it fails a
// notification says so, with your words in it, so nothing is lost quietly. An approval (a command
// asking to act as you, Support/Approvals.swift) has Deny, done from the notification, and Approve,
// which opens its card in the app: signing asks Face ID there.

enum NotificationActions {
    static let postCategory = "post"
    static let reply = "reply"
    static let other = "other"
    /// core's approval push (`aps.category`, with `approval: "apr_N"`)
    static let approvalCategory = "approval"
    static let approve = "approval-approve"
    static let deny = "approval-deny"
    static let keptDecisions = 20

    static func choice(_ n: Int) -> String { "choice-\(n)" }
    static func decisionCategory(_ message: Int) -> String { "decision-\(message)" }

    /// A mention, DM or reply: Reply, typed right in the notification.
    static var postActions: UNNotificationCategory {
        UNNotificationCategory(identifier: postCategory, actions: [replyAction], intentIdentifiers: [], options: [])
    }

    static var replyAction: UNTextInputNotificationAction {
        UNTextInputNotificationAction(identifier: reply, title: "Reply", options: [.authenticationRequired],
                                      textInputButtonTitle: "Send", textInputPlaceholder: "Reply")
    }

    /// An approval: Approve opens the app (Face ID, then this device signs it there); Deny is done from
    /// the notification, once the phone's unlocked.
    static var approvalActions: UNNotificationCategory {
        UNNotificationCategory(identifier: approvalCategory, actions: [
            UNNotificationAction(identifier: approve, title: "Approve…", options: [.foreground]),
            UNNotificationAction(identifier: deny, title: "Deny", options: [.destructive, .authenticationRequired]),
        ], intentIdentifiers: [], options: [])
    }

    /// A decision: its options (numbered from 1, the agent's pick starred), then Other… for your
    /// own words in the app.
    static func decisionActions(message: Int, decision: Decision) -> UNNotificationCategory {
        var actions: [UNNotificationAction] = decision.options.prefix(4).enumerated().map { i, label in
            UNNotificationAction(identifier: choice(i + 1),
                                 title: "\(i + 1). \(label)\(decision.pick == i + 1 ? " ★" : "")",
                                 options: [.authenticationRequired])
        }
        actions.append(UNNotificationAction(identifier: other, title: "Other…", options: [.foreground]))
        return UNNotificationCategory(identifier: decisionCategory(message), actions: actions,
                                      intentIdentifiers: [], options: [])
    }

    /// The categories to register: Reply, and the newest decisions' buttons, keeping the ones
    /// already there (a category has to exist before its notification is posted).
    static func categories(existing: Set<UNNotificationCategory>,
                           adding decisions: [(message: Int, decision: Decision)]) -> Set<UNNotificationCategory> {
        let fresh = decisions.map { decisionActions(message: $0.message, decision: $0.decision) }
        let freshIds = Set(fresh.map(\.identifier))
        let kept = existing.filter { $0.identifier.hasPrefix("decision-") && !freshIds.contains($0.identifier) }
            .sorted { (Int($0.identifier.dropFirst(9)) ?? 0) > (Int($1.identifier.dropFirst(9)) ?? 0) }
        return Set([postActions, approvalActions, NeedsBanner.postActions(reply: replyAction), NeedsBanner.recordActions]
                   + fresh + kept.prefix(max(0, keptDecisions - fresh.count)))
    }

    static func register(decisions: [(message: Int, decision: Decision)] = []) async {
        let center = UNUserNotificationCenter.current()
        center.setNotificationCategories(categories(existing: await center.notificationCategories(), adding: decisions))
    }

    /// What a tap on an action stands for (worked out without the network, so it can be tested).
    enum Act: Equatable {
        case reply(channel: Int, body: String)
        case answer(message: Int, choice: Int)
        case open(channel: Int, focus: Int?)
        /// opens the approval's card, approving (the app asks Face ID, then signs)
        case approve(approval: String)
        case deny(approval: String)
    }

    static func act(action: String, text: String?, info: [AnyHashable: Any]) -> Act? {
        func int(_ key: String) -> Int? { (info[key] as? Int) ?? (info[key] as? NSNumber)?.intValue }
        let message = int("message_id")
        let channel = int("thread_id") ?? message
        switch action {
        case reply:
            let words = (text ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            guard let channel, !words.isEmpty else { return nil }
            let author = info["author"] as? String
            let mine = author != nil && author == (info["me"] as? String)
            // like Reply in the app: to someone else's post, it starts with their @handle
            let body = author.map { mine || words.contains("@\($0)") ? words : "@\($0) \(words)" } ?? words
            return .reply(channel: channel, body: body)
        case other:
            return channel.map { .open(channel: $0, focus: message) }
        case approve:
            return (info["approval"] as? String).map { .approve(approval: $0) }
        case deny:
            return (info["approval"] as? String).map { .deny(approval: $0) }
        default:
            guard action.hasPrefix("choice-"), let n = Int(action.dropFirst(7)), let message else { return nil }
            return .answer(message: message, choice: n)
        }
    }

    /// Do it on the board. If it can't, a notification says so, keeping what you typed.
    static func perform(_ act: Act, api: API) async {
        do {
            switch act {
            case .reply(let channel, let body):
                _ = try await api.reply(in: channel, body: body)
                try? await api.markChannelRead(channel)
            case .answer(let message, let choice):
                _ = try await api.answer(message, choice: choice)
            case .deny(let approval):
                let v1 = BoardV1(api)
                _ = try await v1.deny(approval, in: try await v1.workspace().id)
            case .open, .approve:
                return
            }
        } catch {
            let content = UNMutableNotificationContent()
            switch act {
            case .reply(let channel, let body):
                content.title = "Your reply didn't send"
                content.body = body
                content.userInfo = ["thread_id": channel]
            case .answer(let message, let choice):
                content.title = "Your answer didn't send"
                content.body = "Option \(choice). Tap to answer in the app."
                content.userInfo = ["message_id": message]
                // too late: someone answered or settled it first
                if let d = (try? await api.message(message))?.decision, !d.isOpen, let a = d.answer {
                    content.title = "Already decided"
                    content.body = "\(a.handle.map { "@\($0)" } ?? "Someone") \(d.isSettled ? "settled" : "answered") it"
                        + (a.text.map { ": “\($0)”" } ?? ".")
                }
            case .deny(let approval):
                // denied after all: its first send got there and only the answer was lost (Wire sent it again)
                let v1 = BoardV1(api)
                if let ws = try? await v1.workspace().id, (try? await v1.approval(approval, in: ws))?.state == "denied" { return }
                content.title = "It wasn't denied"
                content.body = "Tap to see it in the app."
                content.userInfo = ["approval": approval]
            case .open, .approve:
                return
            }
            if content.title != "Already decided" { content.subtitle = LoadFailure(error).message }
            content.sound = .default
            try? await UNUserNotificationCenter.current().add(
                UNNotificationRequest(identifier: UUID().uuidString, content: content, trigger: nil))
        }
    }

    /// A notification for one inbox item: its post, with Reply, or its decision's buttons; one in your Needs you
    /// (`needs`) Mark Complete and Dismiss beside Reply (MB-616).
    static func content(for m: Message, channelTitle: String?, me: (id: Int, handle: String)?,
                        needs: Bool = false) -> UNMutableNotificationContent {
        let content = UNMutableNotificationContent()
        content.title = m.author?.name ?? "Pointman"
        if let channelTitle { content.subtitle = channelTitle }
        content.body = m.body.isEmpty ? "Shared \(m.attachmentCount) file\(m.attachmentCount == 1 ? "" : "s")" : m.body
        let channel = m.channelId ?? m.id
        var info: [String: Any] = ["channel_id": m.oldChannelId, "message_id": m.id, "thread_id": channel]
        if let author = m.author?.handle { info["author"] = author }
        if let me { info["me"] = me.handle }
        content.userInfo = info
        if let d = m.decision, d.isOpen, d.options.count >= 2, let me, d.for?.contains(me.id) ?? false {
            content.categoryIdentifier = decisionCategory(m.id)
            content.subtitle = [channelTitle, "Your call: \(d.options.count) options"].compactMap { $0 }.joined(separator: " · ")
        } else {
            content.categoryIdentifier = needs ? NeedsBanner.postCategory : postCategory
        }
        content.threadIdentifier = "thread-\(channel)"
        content.sound = .default
        return content
    }
}
