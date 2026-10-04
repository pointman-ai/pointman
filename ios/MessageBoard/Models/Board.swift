import Foundation
import SwiftUI

// The board half of the server's JSON: members, channels, messages, inbox.

struct Member: Codable, Hashable, Identifiable {
    let id: Int
    let handle: String
    let name: String
    let kind: String
    let description: String?
    let lastSeen: Double?
    let wake: Bool?
    /// one agent session (a Claude Code session on a Mac), a member of its own
    var session: MemberSession? = nil
    /// a profile picture (512 px): drawn by the board for an agent, uploaded by a person
    var avatar: FileRef? = nil
    /// can make designs (Claude Design: a resident Claude Code agent)
    var designs: Bool? = nil

    var isAgent: Bool { kind == "agent" }
    var isSession: Bool { session != nil }
    /// the Mac starts a Claude Code session for it when it's mentioned
    var wakes: Bool { wake ?? false }
    var initials: String {
        let words = name.split(separator: " ")
        let letters = words.prefix(2).compactMap(\.first)
        return letters.isEmpty ? String(handle.prefix(1)).uppercased() : String(letters).uppercased()
    }
    var color: Color { Member.color(for: handle) }

    static func color(for handle: String) -> Color {
        let palette: [Color] = [.indigo, .teal, .orange, .pink, .green, .blue, .purple, .brown, .cyan, .mint]
        let sum = handle.unicodeScalars.reduce(0) { $0 &+ Int($1.value) &* 31 }
        return palette[abs(sum) % palette.count]
    }
}

struct LastMessage: Codable, Hashable {
    let id: Int
    let author: String
    let authorName: String
    let body: String
    let createdAt: Double
    let attachmentCount: Int
}

struct Channel: Codable, Hashable, Identifiable {
    let id: Int
    let name: String?
    let kind: String
    let topic: String?
    let projectSlug: String?
    let createdAt: Double
    let lastMessageAt: Double?
    let unread: Int
    let lastRead: Int
    let mentions: Int
    let members: [Member]?
    let title: String
    let lastMessage: LastMessage?
    var threadCount: Int? = nil
    var latestThread: ThreadRef? = nil

    var isDM: Bool { kind == "dm" }
    var activity: Double { lastMessageAt ?? createdAt }
}

struct ThreadRef: Codable, Hashable {
    let id: Int
    let title: String?
}

/// A folder or file on the Mac that's posted into a thread whenever it changes.
struct SyncRef: Codable, Hashable {
    let id: Int
    let path: String
    var paused: Bool? = nil
    var threadId: Int? = nil
    var threadTitle: String? = nil
}

/// A machine that sent its key for secrets. Nothing is sealed to it until a person approves it.
struct MachineKey: Codable, Hashable, Identifiable {
    let machine: String
    let status: String               // approved | pending | changed (a new key, not yet approved)
    let fingerprint: String
    let approvedFingerprint: String?
    let sentAt: Double
    let approvedAt: Double?
    let approvedBy: String?
    var id: String { machine }
}

/// A named secret in the vault: who may use it, its versions and every use. Never a value.
struct VaultItem: Codable, Hashable, Identifiable {
    let name: String
    let note: String?
    let kind: String?                // env | file
    let keys: [String]?
    let createdBy: String?
    let createdAt: Double
    let revokedAt: Double?
    let revokedBy: String?
    let version: Int?
    let expiresAt: Double?
    let expired: Bool
    let access: [String]
    let machines: [String]
    let versions: [VaultVersion]
    let log: [VaultLogEntry]
    var id: String { name }
}

struct VaultVersion: Codable, Hashable, Identifiable {
    let version: Int
    let storedBy: String?
    let machine: String
    let at: Double
    let expiresAt: Double?
    let status: String
    var id: Int { version }
}

struct VaultLogEntry: Codable, Hashable, Identifiable {
    let id: Int
    let action: String               // stored | saved | run | resealed | granted | ungranted | revoked | shared
    let version: Int?
    let by: String?
    let machine: String?
    let detail: String?
    let at: Double
}

struct VaultList: Codable { let items: [VaultItem] }

struct VaultRevoked: Codable { let ok: Bool; let savedAt: [String] }

struct Sync: Codable, Hashable, Identifiable {
    let id: Int
    let path: String
    let channelId: Int
    let channelTitle: String
    let threadId: Int
    let threadTitle: String?
    let createdBy: String?
    let createdAt: Double
    let paused: Bool
    let lastSyncedAt: Double?
}

struct LastPost: Codable, Hashable {
    let author: String
    let authorName: String
    let body: String
    let createdAt: Double
}

/// A thread as a category lists it.
struct ForumThread: Codable, Hashable, Identifiable {
    let id: Int
    let channelId: Int
    let title: String
    let author: Member?
    let createdAt: Double
    let kind: String
    let lastPostId: Int?
    let lastPostAt: Double
    let replyCount: Int
    var unread: Int
    var mentions: Int
    let preview: String
    let lastPost: LastPost?
    let attachments: [Attachment]
    let attachmentCount: Int
    let sync: SyncRef?
    /// Links pinned to the thread's title bar (/pin); only on a single thread (ThreadDetail).
    var pins: [ThreadPin]? = nil
}

/// A link pinned to a thread (a post that's `/pin <link> [title]`; `/unpin` takes it off).
struct ThreadPin: Codable, Hashable, Identifiable {
    let url: String
    let title: String
    let pinnedBy: String
    let pinnedAt: Double
    var id: String { url }
}

struct ThreadPage: Codable {
    let threads: [ForumThread]
    let hasMore: Bool
}

struct ThreadDetail: Codable {
    var thread: ForumThread
    let posts: [Message]
    var present: [Presence]? = nil
}

/// An agent in a thread now: reading it, posting, or a woken session working there. Its face
/// stays at the top of the thread until `until`, a couple of minutes after it last did something.
struct Presence: Codable, Hashable, Identifiable {
    let handle: String
    let name: String
    var state: String? = nil         // active (reading, posting, working here) | watching (in the thread, idle)
    let doing: String?
    let working: Bool
    let seenAt: Double
    let until: Double
    var id: String { handle }
    var isActive: Bool { state != "watching" }
    var label: String { "\(name): \(doing ?? "here")" }
}

struct Attachment: Codable, Hashable {
    let asset: Asset
    let version: Version?

    var thumb: FileRef? { version?.thumb }

    /// Opens the version that was attached; a note's message also jumps to the note's moment.
    /// Inside the thread, so swiping goes to the thread's other files.
    func route(in message: Message) -> Route {
        .asset(asset.id, seek: message.kind == "note" ? message.meta["timecode"]?.double : nil, version: version?.id,
               thread: message.threadId ?? message.id)
    }
}

/// One file posted in a thread (GET /api/threads/{id}/attachments): what swiping pages over.
struct ThreadMedia: Codable, Hashable, Identifiable {
    let messageId: Int
    let asset: Asset
    let version: Version?
    let timecode: Double?

    var id: String { ThreadMedia.key(asset.id, version?.id) }
    static func key(_ asset: Int, _ version: Int?) -> String { "\(asset)-\(version ?? 0)" }

    /// what the thread's posts show, before the full list arrives (posts carry up to 12 files each)
    static func from(_ posts: [Message]) -> [ThreadMedia] {
        var seen = Set<String>()
        return posts.flatMap { m in
            m.attachments.map { ThreadMedia(messageId: m.id, asset: $0.asset, version: $0.version,
                                            timecode: m.kind == "note" ? m.meta["timecode"]?.double : nil) }
        }.filter { seen.insert($0.id).inserted }
    }
}

struct MemberSession: Codable, Hashable {
    let status: String?
    let open: Bool
    let cwd: String?
    let machine: String?
    let seen: Double?
    let parent: String?

    var folder: String { cwd.map { ($0 as NSString).lastPathComponent } ?? "?" }
}

/// Someone to suggest after "@" (GET /api/mention-candidates): whether they'd answer now, and
/// when they were last active in this thread, this board, or anywhere.
struct MentionCandidate: Codable, Hashable, Identifiable {
    let id: Int
    let handle: String
    let name: String
    let kind: String
    let description: String?
    let lastSeen: Double?
    let wake: Bool?
    let status: String?          // "working", "live", "wakes", or nil (wouldn't answer now)
    let active: Bool
    let lastInThread: Double?
    let lastInChannel: Double?
    let lastActive: Double?
    var session: MemberSession? = nil

    var member: Member {
        Member(id: id, handle: handle, name: name, kind: kind, description: description, lastSeen: lastSeen, wake: wake,
               session: session)
    }
    /// posted in this thread or this board
    var isHere: Bool { lastInThread != nil || lastInChannel != nil }

    /// before the server's answer arrives: everyone, agents that wake counted as active
    init(_ m: Member) {
        self.init(id: m.id, handle: m.handle, name: m.name, kind: m.kind, description: m.description, lastSeen: m.lastSeen,
                  wake: m.wake, status: m.wakes ? "wakes" : nil, active: m.isAgent && m.wakes, lastInThread: nil,
                  lastInChannel: nil, lastActive: m.lastSeen)
        session = m.session
    }

    init(id: Int, handle: String, name: String, kind: String, description: String?, lastSeen: Double?, wake: Bool?,
         status: String?, active: Bool, lastInThread: Double?, lastInChannel: Double?, lastActive: Double?) {
        self.id = id; self.handle = handle; self.name = name; self.kind = kind; self.description = description
        self.lastSeen = lastSeen; self.wake = wake; self.status = status; self.active = active
        self.lastInThread = lastInThread; self.lastInChannel = lastInChannel; self.lastActive = lastActive
    }
}

struct MentionCandidatePage: Codable {
    let members: [MentionCandidate]
}

/// A command a post can start with ("/spawn …"), from GET /api/commands: its usage line and its
/// arguments in order, each with what it can be right now (types, machines, agents to despawn).
struct BoardCommand: Codable, Hashable, Identifiable {
    struct Arg: Codable, Hashable {
        let name: String
        let hint: String?
        let choices: [String]?
        let optional: Bool?
        let rest: Bool?          // takes words (a machine name has spaces) until a later argument's prefix
        let prefixes: [String]?  // how a word shows it's this argument (a folder: ~ or /)
        /// choices that depend on an earlier argument: a folder's, by the machine picked
        let choicesBy: ChoicesBy?
    }
    struct ChoicesBy: Codable, Hashable {
        let arg: String
        let values: [String: [String]]
    }
    let name: String
    let usage: String
    let summary: String
    let args: [Arg]
    var id: String { name }
}

struct BoardCommandPage: Codable {
    let commands: [BoardCommand]
}

struct ThreadMediaPage: Codable {
    let items: [ThreadMedia]
}

struct Reaction: Codable, Hashable {
    let emoji: String
    let count: Int
    let handles: [String]
    let mine: Bool
}

struct Message: Codable, Hashable, Identifiable {
    let id: Int
    let channelId: Int
    let threadId: Int?
    let author: Member?
    let body: String
    let kind: String
    let meta: [String: JSONValue]
    let createdAt: Double
    let editedAt: Double?
    let deleted: Bool
    let replyCount: Int
    let lastReplyAt: Double?
    let attachments: [Attachment]
    let attachmentCount: Int
    let reactions: [Reaction]
    let mentions: [String]
    var title: String? = nil          // a thread's first post: the thread's title
    var channelTitle: String? = nil   // only from /api/assets/{id}/messages
    var machine: String? = nil        // the computer an agent posted it from ("Mac", "PC")
    /// an agent's question with options, answered with a tap (Support/DecisionCard.swift)
    var decision: Decision? = nil

    var date: Date { Date(timeIntervalSince1970: createdAt) }
    var isDailies: Bool { kind == "dailies" }
}

/// A decision an agent asked for: 2–4 short options numbered from 1, its pick, and who decides
/// (member ids). Once answered, `answer` says who chose what (`choice` nil for their own words).
struct Decision: Codable, Hashable {
    let options: [String]
    let pick: Int?
    let `for`: [Int]?
    let asker: String?
    let status: String               // open | answered
    var answer: DecisionAnswer? = nil

    var isOpen: Bool { status == "open" }

    private enum CodingKeys: String, CodingKey { case options, pick, `for`, asker, status, answer }

    init(options: [String], pick: Int?, for people: [Int]?, asker: String?, status: String, answer: DecisionAnswer? = nil) {
        self.options = options
        self.pick = pick
        self.for = people
        self.asker = asker
        self.status = status
        self.answer = answer
    }

    /// Never fails: every post carries `decision`, and one the app can't read mustn't stop its
    /// thread loading (it just shows no buttons: no options).
    init(from decoder: Decoder) throws {
        let c = try? decoder.container(keyedBy: CodingKeys.self)
        options = (try? c?.decode([String].self, forKey: .options)) ?? []
        pick = try? c?.decodeIfPresent(Int.self, forKey: .pick)
        self.for = try? c?.decodeIfPresent([Int].self, forKey: .for)
        asker = try? c?.decodeIfPresent(String.self, forKey: .asker)
        status = (try? c?.decodeIfPresent(String.self, forKey: .status)) ?? "open"
        answer = try? c?.decodeIfPresent(DecisionAnswer.self, forKey: .answer)
    }
}

struct DecisionAnswer: Codable, Hashable {
    let memberId: Int?
    let handle: String?
    let choice: Int?
    let text: String?
    let at: Double?
    let messageId: Int?
}

/// Something waiting on you (GET /api/needs-you): a decision for you, or an agent's question that
/// @mentions you and you haven't replied to since. Done takes it off the list.
struct NeedsYouItem: Codable, Hashable, Identifiable {
    let kind: String                 // decision | question
    let message: Message
    let thread: ThreadRef
    let channel: ChannelBrief
    var id: Int { message.id }
    var isDecision: Bool { kind == "decision" }
}

struct ChannelBrief: Codable, Hashable {
    let id: Int
    let name: String?
    let kind: String
}

struct NeedsYouPage: Codable { let items: [NeedsYouItem] }

/// POST /api/messages/{id}/answer: your reply in the thread, and the decision as it is now.
struct AnswerResult: Codable {
    let reply: Message
    let decision: Decision?
}

struct AgentRun: Codable, Hashable, Identifiable {
    let id: Int
    let handle: String
    let name: String
    let channelId: Int?
    let threadId: Int?
    let triggerMessageId: Int?
    let status: String
    let sessionId: String?
    let startedAt: Double
    let finishedAt: Double?
    let costUsd: Double?
    let error: String?
    let summary: String?
    let activity: String?      // what it's doing now, from its transcript (the Mac follows it)
    let steps: Int?

    var isActive: Bool { status == "running" || status == "cancelling" }
    var elapsed: Double { (finishedAt ?? Date().timeIntervalSince1970) - startedAt }
    /// What it's doing, when the Mac can see that ("Scene: Running the tests"), else the plain line.
    var headline: String {
        if status == "cancelling" { return "Stopping \(name)…" }
        if let activity, !activity.isEmpty { return "\(name): \(activity)" }
        return "\(name) is working on this…"
    }
    /// "7:12 · 29 steps" under the headline.
    var detail: String {
        var bits = [Fmt.timecode(elapsed)]
        if let steps, steps > 0 { bits.append(steps == 1 ? "1 step" : "\(steps) steps") }
        return bits.joined(separator: " · ")
    }
    /// "7:12 · Running the tests · 29 steps" while it works.
    var progress: String {
        var bits = [Fmt.timecode(elapsed)]
        if let activity, !activity.isEmpty { bits.append(activity) }
        if let steps, steps > 0 { bits.append(steps == 1 ? "1 step" : "\(steps) steps") }
        return bits.joined(separator: " · ")
    }
}

/// Someone's profile (GET /api/members/{handle}/profile): who they are, what they've been up to,
/// and their posts you can see, newest first.
struct MemberProfile: Decodable {
    let member: Member
    let stats: Stats
    let posts: [ProfilePost]
    let hasMore: Bool

    struct Stats: Decodable {
        let posts: Int
        let threads: Int
        let firstPostAt: Double?
        let lastPostAt: Double?
        let channels: [ChannelCount]
    }

    struct ChannelCount: Decodable {
        let name: String
        let posts: Int
    }
}

struct ProfilePost: Decodable, Identifiable {
    let message: Message
    let threadId: Int
    let threadTitle: String?
    let channel: String?        // nil: a DM
    var id: Int { message.id }
}

struct MessagePage: Codable {
    let messages: [Message]
    let hasMore: Bool
}

struct ThreadPayload: Codable {
    let root: Message
    let replies: [Message]
}

struct InboxItem: Codable, Hashable, Identifiable {
    let why: String
    let message: Message
    let unread: Bool
    var threadId: Int? = nil
    var threadTitle: String? = nil
    var id: Int { message.id }
}

struct InboxPage: Codable {
    let items: [InboxItem]
    let cursor: Int
    let unread: Int
}

struct SignInBody: Encodable {
    let machine: String
    let wait: Double
}

/// POST /api/integrations/{id}/sign-in: the node's request, and the link to open once it's made.
struct SignInStart: Codable {
    let requestId: Int
    let status: String
    let message: String?
    let url: String?
}

struct AnswerBody: Encodable {
    let choice: Int?
    let text: String?
}

struct ReactionResult: Codable {
    let on: Bool
    let message: Message
}

/// GET /api/search: the posts that match, best first, the threads they're in (in the same order,
/// each with its matching posts' ids; nil from an older server) and files by name.
struct SearchResults: Codable {
    let messages: [Message]
    var threads: [SearchThread]? = nil
    let assets: [Asset]
}

struct SearchThread: Codable, Hashable {
    let id: Int
    let title: String?
    let channelId: Int
    let postIds: [Int]
}

/// GET /api/changes: badges, per-channel revisions and the Mac, returned as soon as they change.
struct Changes: Codable {
    let etag: String
    let channels: [ChannelChange]
    let inboxUnread: Int
    let dailiesNew: Int?
    let openRequests: Int
    let openNotes: Int
    let macOnline: Bool
    /// open decisions and questions waiting on you (GET /api/needs-you)
    var needsYou: Int? = nil
}

struct ChannelChange: Codable, Hashable {
    let id: Int
    let unread: Int
    let mentions: Int
    let lastMessageId: Int?
    let rev: String
}

struct UploadStart: Codable {
    let exists: Bool
    let id: String?
    let received: Int?
    // direct uploads (S3 storage): PUT each part straight to its presigned URL
    var mode: String? = nil
    var partSize: Int? = nil
    var partCount: Int? = nil
    var parts: [UploadPart]? = nil
}

struct UploadPart: Codable {
    let number: Int
    let url: String
}

struct UploadProgress: Codable {
    let received: Int
}

struct CreatedAttachment: Codable {
    let id: Int
    let versionId: Int
}

// MARK: - request bodies

struct MessageBody: Encodable {
    struct Ref: Encodable { let assetId: Int; let versionId: Int? }
    let body: String
    let threadId: Int?
    let attachments: [Ref]
}

struct ReadBody: Encodable { let messageId: Int }
struct ThreadReadBody: Encodable { let messageId: Int? }
struct NewThreadBody: Encodable {
    let title: String
    let body: String
    let attachments: [MessageBody.Ref]
}
struct RenameBody: Encodable { let title: String }
struct SyncBody: Encodable {
    let path: String
    let channelId: Int?
    let threadId: Int?
    let title: String?
    let includeExisting: Bool
}
struct ReactionBody: Encodable { let emoji: String }
struct DMBody: Encodable { let handle: String }
struct ChannelBody: Encodable { let name: String; let topic: String? }
struct EditBody: Encodable { let body: String }
struct UploadStartBody: Encodable {
    let sha256: String
    let size: Int
    let mime: String
    var direct = true
    var partSize: Int? = 5 * 1024 * 1024
}

struct FileBody: Encodable {
    let role: String
    let sha256: String
    let name: String
    let mime: String
    let size: Int
    let width: Int?
    let height: Int?
    let duration: Double?
}

struct AttachmentUploadBody: Encodable {
    let name: String
    let kind: String
    let files: [FileBody]
}
