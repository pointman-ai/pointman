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
    /// a robot that's an extension's own account: the extension's id (EXT-83)
    var extensionId: String? = nil
    /// an agent's: the machine its node runs it on (VOICE-23: a call takes agents from any machine)
    var machine: String? = nil
    /// in the workspace's agent registry (ListAgents); nil when the app hasn't read it with this member
    var registered: Bool? = nil
    /// The harness extension this agent runs on, as linked members carry it.
    var harness: String? = nil
    /// their handle as shown, when they chose one (Atlas [Grokbot], MB-948): what a post writes after @ for them
    var mention: String? = nil

    var isAgent: Bool { kind == "agent" }
    /// automated, not an LLM (EXT-83; James, thread 6914 [21169]): core's @board, a machine's node (@mac), an
    /// extension's own account (@spacesheep). A mention wakes none, and they're listed apart from agents.
    var isRobot: Bool { kind == "robot" }
    /// a session of its own, not an agent: one that began as a session and was registered since (@boardsmith,
    /// @shipwright: core still gives them their session) is an agent (MB-687)
    var isSession: Bool { session != nil && registered != true }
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

/// A channel (MB-822, docs/dev/flatter-board.md): a list of posts, each with its thread. Open to its workspace, or a DM,
/// seen only by its members.
struct Channel: Codable, Hashable, Identifiable {
    let id: Int
    /// `channel` or `dm`
    let kind: String
    /// its name; a DM's is who it's with, besides you
    var title: String
    var topic: String? = nil
    /// a DM: who it's with
    var members: [Member]? = nil
    /// who made it
    var author: Member? = nil
    let createdAt: Double
    /// its newest post or reply
    var lastPostId: Int? = nil
    var lastPostAt: Double
    var lastPost: LastPost? = nil
    /// posts in the channel itself: replies in threads aren't counted
    var postCount = 0
    /// posts from others you haven't read, and those of them that @mention you
    var unread = 0
    var mentions = 0
    /// the last post you've read: its mentions of you past it are what you haven't seen
    var readThrough: Int? = nil
    /// you're in it: it's in your sidebar
    var joined = false
    /// your group it's in (ChannelGroup.id)
    var group: Int? = nil
    var sync: SyncRef? = nil
    /// Links pinned to the channel's title bar (/pin); only on a single channel (ChannelDetail).
    var pins: [ChannelPin]? = nil
    /// the task, epic or project it's for
    var item: ChannelItem? = nil
    /// that item when it's a task (MB-526): posts about that task leave their chip off
    var task: PostTask? = nil
    /// archived (MB-638): readable, but nothing changes in it until a person unarchives it
    var archived: ChannelArchive? = nil

    var isDM: Bool { kind == "dm" }
    var brief: ChannelBrief { ChannelBrief(id: id, title: title, kind: kind) }
}

/// What a channel is for: a task, an epic or a project.
struct ChannelItem: Codable, Hashable {
    /// `task`, `epic` or `project`
    let level: String
    /// MB-12; a project's key
    let ref: String
    let title: String

    /// what its link opens: its card, or a project's board
    var url: URL { level == "project" ? Ref.project(ref) : URL(string: "pointman://item/\(ref)")! }
}

/// A channel something only names: what it's called, and whether it's a DM. No title: one the app doesn't know.
struct ChannelBrief: Codable, Hashable, Identifiable {
    let id: Int
    let title: String?
    let kind: String

    var isDM: Bool { kind == "dm" }
}

/// One of your groups: a name and an order of channels, seen by nobody else.
struct ChannelGroup: Codable, Hashable, Identifiable {
    /// core's number (`grp_3`)
    let id: Int
    var name: String
    /// its channels, in your order
    var channels: [Int]
    /// shown folded in your sidebar
    var folded: Bool
}

/// A folder or file on the Mac that's posted into a channel whenever it changes.
struct SyncRef: Codable, Hashable {
    let id: Int
    let path: String
    var paused: Bool? = nil
    var channelId: Int? = nil
    var channelTitle: String? = nil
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
    /// the approved public key (base64): what's sealed to, and what a fingerprint is worked out from
    var key: String? = nil
    /// the devices its node has pinned, by fingerprint, as its heartbeat last said (MB-323)
    var devices: [String]? = nil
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

struct VaultRevoked: Codable { let ok: Bool; let savedAt: [String] }

struct Sync: Codable, Hashable, Identifiable {
    let id: Int
    let path: String
    let channelId: Int
    let channelTitle: String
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

/// A link pinned to a channel (a post that's `/pin <link> [title]`; `/unpin` takes it off).
struct ChannelPin: Codable, Hashable, Identifiable {
    let url: String
    let title: String
    let pinnedBy: String
    let pinnedAt: Double
    var id: String { url }
}

struct ChannelPage: Codable {
    let channels: [Channel]
    let hasMore: Bool
    /// where the next page starts (API v1's cursor)
    var next: String? = nil
}

struct ChannelDetail: Codable {
    var channel: Channel
    let posts: [Message]
    var present: [Presence]? = nil
    /// what's going on in it (Support/ChannelStatus.swift)
    var status: [StatusLine]? = nil
    /// the cursor for the posts before these (Support/ChannelPages.swift); nil when they start at the
    /// channel's first post
    var earlier: String? = nil
}

/// An agent in a channel now: reading it, posting, or a woken session working there. Its face
/// stays at the top of the channel until `until`, a couple of minutes after it last did something.
struct Presence: Codable, Hashable, Identifiable {
    let handle: String
    let name: String
    var state: String? = nil         // active (reading, posting, working here) | watching (in the channel, idle)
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
    /// What it's drawn as: its kind, or for a file shared as it is, what the file is (`Version.asIs`).
    /// The version decides, not the asset: v1 of asset 1741 was an mp4 as is and v2 a video.
    var shows: String { version?.asIs?.kind ?? asset.kind }
    /// The file to show as a card (FileCard) when there's no picture: one shared as it is that's no image,
    /// video or sound this device plays, or any other "other" file without a thumb. Never an empty box.
    var fileCard: FileRef? { shows == "other" && thumb == nil ? (version?.original ?? version?.files.first) : nil }

    /// Opens the version that was attached; a note's message also jumps to the note's moment.
    /// Inside the channel, so swiping goes to the channel's other files.
    func route(in message: Message) -> Route {
        .asset(asset.id, seek: message.kind == "note" ? message.meta["timecode"]?.double : nil, version: version?.id,
               channel: message.channelId)
    }
}

/// One file posted in a channel (GET /v1/workspaces/{ws}/channels/{ch}/files): what swiping pages over.
struct ChannelMedia: Codable, Hashable, Identifiable {
    let messageId: Int
    let asset: Asset
    let version: Version?
    let timecode: Double?

    var id: String { ChannelMedia.key(asset.id, version?.id) }
    static func key(_ asset: Int, _ version: Int?) -> String { "\(asset)-\(version ?? 0)" }

    /// what the channel's posts show, before the full list arrives (posts carry up to 12 files each)
    static func from(_ posts: [Message]) -> [ChannelMedia] {
        var seen = Set<String>()
        return posts.flatMap { m in
            m.attachments.map { ChannelMedia(messageId: m.id, asset: $0.asset, version: $0.version,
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

/// Someone to suggest after "@" (GET /v1/workspaces/{ws}/available): whether they'd answer now, and
/// when they were last active in this channel, or anywhere.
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
    let lastInChannel: Double?
    let lastActive: Double?
    var session: MemberSession? = nil
    /// their handle as shown, when they chose one (Atlas [Grokbot], MB-948)
    var mention: String? = nil
    /// what the picker types after @: the handle as shown, else the handle
    var typed: String { mention ?? handle }

    var member: Member {
        Member(id: id, handle: handle, name: name, kind: kind, description: description, lastSeen: lastSeen, wake: wake,
               session: session)
    }
    /// posted in this channel
    var isHere: Bool { lastInChannel != nil }
    var isRobot: Bool { kind == "robot" }

    /// The @ picker's list (EXT-83): the people and agents it suggests, at most `most`, then the robots, at most three,
    /// apart under their own heading, since a mention wakes none of them.
    static func apart(_ list: [MentionCandidate], most: Int = 8) -> [MentionCandidate] {
        Array(list.filter { !$0.isRobot }.prefix(most)) + Array(list.filter(\.isRobot).prefix(3))
    }

    /// before the server's answer arrives: everyone, agents that wake counted as active
    init(_ m: Member) {
        self.init(id: m.id, handle: m.handle, name: m.name, kind: m.kind, description: m.description, lastSeen: m.lastSeen,
                  wake: m.wake, status: m.wakes ? "wakes" : nil, active: m.isAgent && m.wakes,
                  lastInChannel: nil, lastActive: m.lastSeen)
        session = m.session
    }

    init(id: Int, handle: String, name: String, kind: String, description: String?, lastSeen: Double?, wake: Bool?,
         status: String?, active: Bool, lastInChannel: Double?, lastActive: Double?) {
        self.id = id; self.handle = handle; self.name = name; self.kind = kind; self.description = description
        self.lastSeen = lastSeen; self.wake = wake; self.status = status; self.active = active
        self.lastInChannel = lastInChannel; self.lastActive = lastActive
    }
}

/// A command a post can start with ("/spawn …"), from GET /v1/workspaces/{ws}/commands: its usage
/// line and its arguments in order, each with what it can be right now (types, machines, agents to
/// despawn).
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
        /// an extension's: the verbs it belongs to (`/rota usage` has its own); nil for every verb
        var verbs: [String]? = nil
        /// an option written `<flag> <value>` (`--profile loupe`), after any of the arguments before it
        var flag: String? = nil
        /// an extension's param: its schema's title, the label the forms give it (EXT-197)
        var title: String? = nil
        /// an extension's param written over several lines (a checklist)
        var lines: Bool? = nil
    }
    /// One of an extension's slash commands: `/rota usage` (MB-276)
    struct Verb: Codable, Hashable {
        let name: String
        let summary: String?
        /// the extension's credentials form this verb opens in the apps, never posted (`/rota add`;
        /// patchbay's bf5ddaa, James 1018 [4459]: the command is the extension's, not the apps')
        var form: String? = nil
        /// "one": a machine is named when it's on several, so the apps ask which (MachinePicks.swift); "any"
        var machines: String? = nil
        /// the params it can't run without, which the machine picker asks for too (EXT-197)
        var required: [String]? = nil
    }
    struct ChoicesBy: Codable, Hashable {
        let arg: String
        let values: [String: [String]]
    }
    let name: String
    let usage: String
    let summary: String
    let args: [Arg]
    /// run as you and never posted, its answer for you only (MB-224: /member, /token, /machine, /pair)
    var isPrivate: Bool? = nil
    /// an extension's entry (MB-276): its id, and its verbs; the first argument is the verb
    var extensionID: String? = nil
    var verbs: [Verb]? = nil
    var id: String { name }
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
    let author: Member?
    let body: String
    let kind: String
    let meta: [String: JSONValue]
    let createdAt: Double
    let editedAt: Double?
    let deleted: Bool
    let attachments: [Attachment]
    let attachmentCount: Int
    var reactions: [Reaction]
    let mentions: [String]
    var channelTitle: String? = nil   // its channel's: only on one read by itself, and the posts a file is on (API.assetMessages)
    var machine: String? = nil        // the computer an agent posted it from ("Mac", "PC")
    /// an agent's question with options, answered with a tap (Support/DecisionCard.swift)
    var decision: Decision? = nil
    /// an agent asking for a secret, answered with its form (Support/Secrets.swift)
    var secretRequest: SecretRequest? = nil
    /// an extension's answer to a slash command or a button, and what to draw (Support/ExtensionBlocks.swift)
    var extensionAnswer: ExtensionAnswer? = nil
    var blocks: [PostBlock]? = nil
    /// its components (blocks version 2), drawn under its text (Support/ExtensionBlocks.swift)
    var components: PostComponents? = nil
    /// a resident session stopped on a prompt, answered with a tap (Support/QuestionCard.swift)
    var question: SessionQuestion? = nil
    /// a permission rule asked for in a machine's ~/.claude/settings.json, approved signed (Support/PermissionCard.swift)
    var permission: PermissionRequest? = nil
    /// what it answers, and that post's start to draw as a quote above it (docs/dev/replies.md, Support/Replies.swift)
    var replyTo: Int? = nil
    var replyQuote: ReplyQuote? = nil
    /// a reply: the post whose thread it's in; nil: in the channel itself
    var inThread: Int? = nil
    /// a reply shown in the channel too
    var alsoInChannel: Bool? = nil
    /// its thread: its replies (none until it has one)
    var thread: ThreadInfo? = nil
    /// the task it's about (its task_id, or the task its channel is for; MB-526): its chip opens the task
    var task: PostTask? = nil
    /// every task it's about, `task` first, then those its text names (MB-618); nil from a core before that (`tasks`)
    var items: [PostTask]? = nil
    /// the pages outside Pointman it links, by their https link (EXT-83): chips beside its tasks' that open them
    var links: [String]? = nil
    /// the tasks its words name, in any of its text blocks, by ref (core's own references: Unlink isn't offered for them, MB-536)
    var named: [String]? = nil
    /// you pinned it, alone or with its thread (MB-624, Support/PostPins.swift); nil from a core before pins
    var pinned: PinKind? = nil
    /// the call it's about (VOICE-16, Support/CallCard.swift), `call_N`: the call's card, or something shown in the call
    var call: String? = nil
    /// the sign-ins its text names, drawn as one card under its words (MB-1056, Support/SignInCard.swift)
    var signIns: [SignInRow]? = nil
    /// its words as stored, when `body` leaves out what a card draws (the sign-ins' go links and sgn_N): what an edit starts from
    var source: String? = nil

    var date: Date { Date(timeIntervalSince1970: createdAt) }
    var isDailies: Bool { kind == "dailies" }
    /// What an edit starts from: its stored words, so saving keeps the links its cards draw
    var editable: String { source ?? body }

    /// This post with your reaction put on or taken off (core answers a reaction with no post).
    func reacting(_ emoji: String, on: Bool, as handle: String) -> Message {
        var m = self
        var list = reactions
        if let i = list.firstIndex(where: { $0.emoji == emoji }) {
            let r = list[i]
            let handles = on ? r.handles + [handle] : r.handles.filter { $0 != handle }
            if handles.isEmpty && !on { list.remove(at: i) }
            else { list[i] = Reaction(emoji: emoji, count: max(0, r.count + (on ? 1 : -1)), handles: handles, mine: on) }
        } else if on {
            list.append(Reaction(emoji: emoji, count: 1, handles: [handle], mine: true))
        }
        m.reactions = list
        return m
    }
}

/// An agent's ask_secret (MB-67): the vault item it needs and why. Open until a person stores
/// it from the card; then `storedBy` says who.
struct SecretRequest: Codable, Hashable {
    let name: String
    let why: String
    let by: String
    let status: String
    var storedBy: String? = nil
    /// the values it asked for by name (MB-926): the card's form starts with them as rows, and seals one record
    var fields: [CredentialField]? = nil
    /// what its form is called, in plain words (MB-935); none: its name
    var title: String? = nil

    enum CodingKeys: String, CodingKey { case name, why, by, status, storedBy = "stored_by", fields, title }

    var isOpen: Bool { status == "open" }
}

/// A resident session's prompt (MB-259): its node read the pane when its hooks said it was blocked, and
/// core posted it as a card. A tap sends the option's key, which the node types into the pane.
/// Gone: the pane moved on without a tap (answered in the terminal, or the session ended).
struct SessionQuestion: Codable, Hashable {
    struct Option: Codable, Hashable { let key: String; let label: String }
    let id: String
    let text: String
    let kind: String                 // permission | question
    let options: [Option]
    var state: String                // open | answered | gone
    var answeredBy: String? = nil    // a handle
    var answer: String? = nil        // the key chosen
    var answeredAt: Double? = nil
    /// where it's asked: what a signed answer names (MB-274)
    var machine: String? = nil
    var pane: String? = nil

    var isOpen: Bool { state == "open" }
    var isGone: Bool { state == "gone" }
    var isPermission: Bool { kind == "permission" }
    /// the option that was chosen, once it's answered
    var chosen: Option? { options.first { $0.key == answer } }
}

/// A decision an agent asked for: 2–4 short options numbered from 1, its pick, and who decides
/// (member ids). Once answered, `answer` says who chose what (`choice` nil for their own words).
/// Settled: decided in the conversation instead (`answer.how` says how).
struct Decision: Codable, Hashable {
    let options: [String]
    let pick: Int?
    let `for`: [Int]?
    let asker: String?
    let status: String               // open | answered | settled
    var answer: DecisionAnswer? = nil
    /// an extension to add that a person signs in to, and the machine it goes on (EXT-173): picked 1, "Sign in to <it>"
    var signIn: SignIn? = nil
    struct SignIn: Codable, Hashable { let ext: String; let machine: String? }

    var isOpen: Bool { status == "open" }
    var isSettled: Bool { status == "settled" }

    private enum CodingKeys: String, CodingKey { case options, pick, `for`, asker, status, answer, signIn }

    init(options: [String], pick: Int?, for people: [Int]?, asker: String?, status: String, answer: DecisionAnswer? = nil,
         signIn: SignIn? = nil) {
        self.options = options
        self.pick = pick
        self.for = people
        self.asker = asker
        self.status = status
        self.answer = answer
        self.signIn = signIn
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
        signIn = try? c?.decodeIfPresent(SignIn.self, forKey: .signIn)
    }
}

struct DecisionAnswer: Codable, Hashable {
    let memberId: Int?
    let handle: String?
    let choice: Int?
    let text: String?
    let at: Double?
    /// their reply in the thread, or the post that settled it (none when it was marked decided)
    let messageId: Int?
    /// answer (a tap or own words) | asker (the agent that asked said so) | reply (a reply named an
    /// option) | asked_again (a newer question replaced it) | marked (someone it's for marked it)
    var how: String? = nil
}

/// Something waiting on you (GET /v1/workspaces/{ws}/needs-you): a decision for you, or a run your post woke that's
/// stuck or lost its machine. Or something asked of you (GET …/asked, MB-849), the same shape: an agent's question or
/// request that @mentions you, or a post that names you, that you haven't replied to since. Done takes it off its list.
struct NeedsYouItem: Codable, Hashable, Identifiable {
    let kind: String                 // decision | stuck | offline; Asked of you's: question | request (asks you to act: MB-73)
    let message: Message
    let channel: ChannelBrief
    var id: Int { message.id }
    var isDecision: Bool { kind == "decision" }
    var isRequest: Bool { kind == "request" }
    /// a run your post woke: stuck, or its machine's node gone
    var isRun: Bool { kind == "stuck" || kind == "offline" }
    /// "Decision", "Request", "Question", "Stuck" or "Offline", as Today's cards badge them
    var label: String {
        switch kind {
        case "decision": "Decision"
        case "request": "Request"
        case "stuck": "Stuck"
        case "offline": "Offline"
        default: "Question"
        }
    }
    /// its mark, as Today's cards have it: a decision's hand, a request's raised hand, a question's bubble, a stuck run's
    /// hourglass, an offline one's
    var symbol: String {
        switch kind {
        case "decision": "hand.point.up.left.fill"
        case "request": "hand.raised.fill"
        case "stuck": "hourglass"
        case "offline": "wifi.slash"
        default: "questionmark.bubble.fill"
        }
    }
}

/// A record waiting on you (GET /v1/workspaces/{ws}/needs-you/records; docs/dev/needs-you.md, MB-417): a program in
/// one of your shells, an agent's session, a node or an agent says it's blocked, failed or done, with one button.
/// Core sends blocked and error ones, and done ones until you've seen that version.
struct NeedRecord: Codable, Hashable, Identifiable {
    /// `<machine>/…` from a node, `core/…`, `agents/<handle>/…`
    let id: String
    /// blocked | error | done
    let state: String
    /// with blocked: permission | question | auth | setup | decision
    var kind: String? = nil
    /// who's reporting: claude-code, cargo, terraform
    var app: String? = nil
    var title: String? = nil
    var msg: String? = nil
    /// 0–100, when it's known
    var progress: Int? = nil
    var action: NeedAction? = nil
    /// core's: goes up each time it changes, and seen says which one you were shown
    let version: Int
    let updatedAt: Double
    /// core's: whether it notifies you (Banners)
    var alert: Bool? = nil
    /// core's: the node it's from (its name) and the agent it's about, from its source (MB-611); a core from before says
    /// neither, and they're read from its id
    var node: String? = nil
    var agentHandle: String? = nil
    /// the channel its button opens (core's, MB-611): its row's menu there has its acts too (MB-623)
    var channel: Int? = nil
    /// the post its button opens (core's, MB-611): a tap on its row opens it, in its thread (MB-1159)
    var post: Int? = nil

    /// the states Needs you shows (core sends no others)
    static let shown: Set<String> = ["blocked", "error", "done"]

    var isDone: Bool { state == "done" }

    /// the machine it's on: core's node, else the id's first segment, unless it's core's, an agent's or a workflow's
    /// (core's `workflows/<name>…`, which no node sends: MB-677)
    var machine: String? {
        if let node { return node }
        let first = id.prefix { $0 != "/" }
        return first.isEmpty || first == "core" || first == "agents" || WorkflowRefs.workflow(of: self) != nil ? nil : String(first)
    }

    /// the agent it's about: one that raised it (`agents/<handle>/…`), or whose session on a machine is blocked or
    /// failed (`<machine>/sessions/<handle>/…`)
    var agent: String? {
        if let agentHandle { return agentHandle }
        let parts = id.split(separator: "/", maxSplits: 3, omittingEmptySubsequences: false)
        if parts.count > 1, parts[0] == "agents" { return String(parts[1]) }
        if parts.count > 2, parts[1] == "sessions", machine != nil { return String(parts[2]) }
        return nil
    }

    /// a terminal's link, when its button opens one
    var opensTerminal: Bool { button.map { AppModel.terminalID(in: $0.url) != nil } ?? false }

    /// the call an agent started, waiting for a person (`core/calls/call_N`, VOICE-25): its Join joins it as well as
    /// opening its card
    var call: String? {
        guard id.hasPrefix("core/calls/call_") else { return nil }
        return String(id.dropFirst("core/calls/".count))
    }

    /// "Blocked", "Error", "Done"; an agent's call waiting for a person is "Call", not blocked (VOICE-29: core raises
    /// it as blocked, having only blocked, error and done)
    var stateLabel: String {
        if call != nil { return "Call" }
        return switch state {
        case "blocked": "Blocked"
        case "error": "Error"
        case "done": "Done"
        default: state.capitalized
        }
    }

    /// blocked's kind in words: "waiting for permission", "a question", "sign in"
    var kindWords: String? {
        guard state == "blocked" else { return nil }
        switch kind {
        case "permission": return "waiting for permission"
        case "question": return "a question"
        case "auth": return "sign in"
        case "setup": return "setup"
        case "decision": return "a decision"
        default: return nil
        }
    }

    /// what it's called: its title, else its app, else its id's last part
    var name: String { title ?? app ?? String(id.split(separator: "/").last ?? "") }

    /// its button, when it's one the apps draw: a link to open (a command waits for MB-276's way of running one)
    var button: (label: String, url: URL)? {
        guard let action, let url = action.opens else { return nil }
        return (action.label, url)
    }

    /// an agent's session on a machine, blocked on you or stopped (`<machine>/sessions/<handle>/…`): Claude Code asks
    /// its question, permission or sign-in in that session's terminal
    var isSession: Bool {
        let parts = id.split(separator: "/", omittingEmptySubsequences: false)
        return parts.count > 2 && parts[1] == "sessions" && machine != nil
    }

    /// the machine core's own record is about, where only its id says so: `core/read-cards/<machine>`, a machine reading
    /// your Needs you and DMs (PT-10)
    private var readCardMachine: String? {
        let prefix = "core/read-cards/"
        guard id.hasPrefix(prefix), id.count > prefix.count else { return nil }
        return String(id.dropFirst(prefix.count))
    }

    /// What a tap on its row opens (MB-1159; James, 1018 [112406]: "alerts I can't do anything about / click"): the post
    /// or channel its button links, else the button's own link (a terminal, a call, a page), its workflow, an agent's
    /// blocked session (where it asks; `sessions` false: the agent, for someone who can't open sessions), the agent
    /// that raised it, the machine. Nil: nothing to open, and it isn't shown.
    func target(sessions: Bool) -> RecordTarget? {
        if let post { return .link(Ref.message(post)) }
        if let channel { return .link(Ref.channel(channel)) }
        if let button { return .link(button.url) }
        if let workflow = WorkflowRefs.workflow(of: self) { return .link(WorkflowRefs.url(workflow)) }
        if let agent { return isSession && sessions ? .session(agent) : .link(Ref.member(agent)) }
        if let machine = machine ?? readCardMachine { return .link(Ref.machine(machine)) }
        return nil
    }

    /// Needs you shows it, and counts it: it opens something, or it says something (core/relays/bytes, words only: its
    /// row has Done). Left out: nothing to open and no title or message.
    var isShown: Bool { target(sessions: false) != nil || !(title ?? "").isEmpty || !(msg ?? "").isEmpty }
}

/// Where a Needs you record's row goes (NeedRecord.target).
enum RecordTarget: Equatable {
    /// a link the app opens as any other: a post, a channel, a terminal, a call, a page, a workflow, an agent, a machine
    case link(URL)
    /// the agent's session, by handle: its terminal, where it waits for you
    case session(String)

    /// what a tap does, for VoiceOver: "Opens the post"
    var hint: String {
        switch self {
        case .session(let handle): return "Opens @\(handle)'s session, where it's waiting"
        case .link(let url):
            if AppModel.terminalID(in: url) != nil { return "Opens the terminal" }
            switch url.scheme == "https" ? "https" : url.host {
            case "https": return "Opens the page"
            case "message", "post": return "Opens the post"
            case "channel": return url.query?.contains("post=") == true || url.query?.contains("thread=") == true ? "Opens the post" : "Opens the channel"
            case "member": return "Opens @\(url.lastPathComponent)'s profile"
            case "machine": return "Opens the machine"
            case "workflow": return "Opens the workflow"
            case "call": return "Opens the call"
            default: return "Opens it"
            }
        }
    }
}

/// A record's one button: a link to open (https://, or the board's own, like pointman://terminal/term_42), or a
/// command for its machine's node.
struct NeedAction: Codable, Hashable {
    let label: String
    var open: String? = nil
    var command: String? = nil
    var machine: String? = nil

    /// the link, when it's one the app opens: a web page, or one of the board's own
    var opens: URL? {
        guard command == nil, let open, let url = URL(string: open), let scheme = url.scheme?.lowercased() else { return nil }
        return scheme == "https" || AppModel.schemes.contains(scheme) ? url : nil
    }
}

/// One row of Needs you: a post (a decision, question or request) or a record.
enum NeedsEntry: Hashable, Identifiable {
    case post(NeedsYouItem)
    case record(NeedRecord)

    var id: String {
        switch self {
        case .post(let p): "post_\(p.id)"
        case .record(let r): "record:\(r.id)"
        }
    }

    var at: Double {
        switch self {
        case .post(let p): p.message.createdAt
        case .record(let r): r.updatedAt
        }
    }

    var record: NeedRecord? { if case .record(let r) = self { r } else { nil } }
    var post: NeedsYouItem? { if case .post(let p) = self { p } else { nil } }

    /// Core's two lists (each newest first) as one, newest first: each keeps its own order, and at the same moment
    /// a record comes before a post.
    static func merge(posts: [NeedsYouItem], records: [NeedRecord]) -> [NeedsEntry] {
        var out: [NeedsEntry] = []
        out.reserveCapacity(posts.count + records.count)
        var p = 0, r = 0
        while p < posts.count || r < records.count {
            if r < records.count, p == posts.count || records[r].updatedAt >= posts[p].message.createdAt {
                out.append(.record(records[r]))
                r += 1
            } else {
                out.append(.post(posts[p]))
                p += 1
            }
        }
        return out
    }
}

/// Answering a decision (POST …/posts/{post}/answer): your reply in the channel, and the decision as it is now.
struct AnswerResult: Codable {
    let reply: Message
    let decision: Decision?
}

struct AgentRun: Codable, Hashable, Identifiable {
    let id: Int
    let handle: String
    let name: String
    let channelId: Int?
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
        // its first line only: a node can report a run's latest text, reasoning and all (thread 1018)
        if let line = activity?.split(whereSeparator: \.isNewline).first.map({ $0.trimmingCharacters(in: .whitespaces) }),
           !line.isEmpty {
            return "\(name): \(line)"
        }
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

/// Someone's profile (GET /v1/workspaces/{ws}/members/{handle}): who they are, what they've been
/// up to, and a page of their posts you can see, newest first.
struct MemberProfile {
    let member: Member
    let stats: Stats
    let posts: [ProfilePost]
    /// where the next page starts (API v1's cursor); nil: there's no more
    let next: String?
    var hasMore: Bool { next != nil }

    struct Stats {
        let posts: Int
        let channelsMade: Int
        let firstPostAt: Double?
        let lastPostAt: Double?
        let channels: [ChannelCount]
    }

    struct ChannelCount {
        let id: Int
        let name: String
        let posts: Int
    }
}

struct ProfilePost: Identifiable {
    let message: Message
    let channel: ChannelBrief?
    var id: Int { message.id }
}

/// The post a reply answers, as its quote draws it: who wrote it and its first 140 characters ("" once
/// it's deleted).
struct ReplyQuote: Codable, Hashable {
    let id: Int
    let handle: String
    let name: String
    let text: String
}

/// The task a post is about, as core gives it (`item`, MB-526): what its chip says and opens.
struct PostTask: Codable, Hashable {
    let id: String
    let ref: String?
    let title: String
    let state: String
    let category: String

    /// what opens its card: `pointman://item/MB-12`, as a ref typed in a post does
    var link: URL? { URL(string: "pointman://item/\(ref ?? id)") }
    /// where that link goes: its card (search's task rows open it so, noting they were found by search)
    var route: Route { .item(ref ?? id) }

    /// Whether a post's chip shows: on any post about a task, but not on one about the task its channel is for, which
    /// the channel itself says.
    static func chip(on m: Message, channelTask: String?) -> PostTask? {
        guard let task = m.task, task.id != channelTask else { return nil }
        return task
    }
}

/// A post's thread: how many replies, the newest, who replied (at most 5 handles) and how
/// many you haven't read.
struct ThreadInfo: Codable, Hashable {
    let count: Int
    let lastAt: Double?
    let lastId: Int?
    let people: [String]
    var unread: Int
    /// you follow it (you posted or were @mentioned in it, or followed it by hand)
    var following = false
}

/// A thread you follow (GET …/follows): its first post, the channel it's in, its newest reply, what you
/// haven't read, whether you're done with it, and why you follow it (started, replied, mentioned, manual).
struct ThreadFollow: Codable, Hashable, Identifiable {
    let root: Message
    let channel: ChannelBrief
    let latest: Message?
    var unread: Int
    var done: Bool
    let reason: String
    var id: Int { root.id }
}

struct InboxItem: Codable, Hashable, Identifiable {
    let why: String
    let message: Message
    var unread: Bool
    var channelTitle: String? = nil
    /// core's: whether it notifies you (Banners)
    var alert: Bool? = nil
    var id: Int { message.id }
}

struct InboxPage: Codable {
    let items: [InboxItem]
    let cursor: Int
    let unread: Int
}

/// What puts up a banner, on every device (MB-547; James, thread 649 [16830]: "notifications on the app should not
/// be for every agent message - just those that mention us, flag for attention etc - ie the notifications that end
/// up in needs you"): only what core marks `alert` (alerts.py), so the Mac, the iPhone and the iPad never disagree.
/// A post in your Needs you, an @mention of you or a DM; a record blocked on you (a sign-in, a permission, a
/// question) or failed. A reply to your post, a thread you follow or a job's end waits in the inbox unannounced.
enum Banners {
    /// The unread inbox posts newer than `since` that notify you, in the page's order.
    static func posts(_ items: [InboxItem], since: Int) -> [InboxItem] {
        items.filter { $0.unread && $0.alert == true && $0.message.id > since }
    }

    /// The records that notify you and haven't had a banner as they are now: `told` is what each one's last said
    /// (`told(_:)`), so a record that only changes its words or progress isn't announced again, and one cleared and
    /// raised again is.
    static func records(_ records: [NeedRecord], told: [String: String]) -> [NeedRecord] {
        records.filter { $0.alert == true && told[$0.id] != said($0) }
    }

    /// What to remember once these have been shown: each record that notifies you, as it is now.
    static func told(_ records: [NeedRecord]) -> [String: String] {
        Dictionary(records.filter { $0.alert == true }.map { ($0.id, said($0)) }, uniquingKeysWith: { a, _ in a })
    }

    private static func said(_ r: NeedRecord) -> String { "\(r.state) \(r.kind ?? "")" }

    /// A record's banner: who's blocked on what (or failed) and where, in its own words: "@scene on studio: sign in".
    static func content(for r: NeedRecord) -> (title: String, body: String) {
        if r.call != nil { return (r.name, r.msg ?? "") }        // "@loupe started a call in “v1”" (VOICE-25)
        let who = (r.agent.map { "@\($0)" } ?? r.app ?? "Pointman") + (r.machine.map { " on \($0)" } ?? "")
        let what = r.kindWords ?? (r.state == "error" ? "failed" : r.stateLabel.lowercased())
        return ("\(who): \(what)", ([r.name] + [r.msg].compactMap { $0 }).joined(separator: " · "))
    }
}

struct ReactionResult: Codable {
    let on: Bool
    let message: Message
}

/// Search (GET /v1/workspaces/{ws}/search): the posts that match, best first, the channels they're in
/// (in the same order, each with its matching posts' ids), files by name, and the tasks that match by words, in core's
/// order: a ref typed whole (AGC-16) is that task, first (James, thread 9495 [16508]). An older core sends no tasks.
struct SearchResults: Codable {
    let messages: [Message]
    var channels: [SearchChannel]? = nil
    let assets: [Asset]
    var tasks: [PostTask]? = nil
}

struct SearchChannel: Codable, Hashable {
    let id: Int
    let title: String?
    let kind: String
    let postIds: [Int]
}

struct CreatedAttachment: Codable {
    let id: Int
    let versionId: Int
}

// MARK: - request bodies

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
