import SwiftUI

// Archived channels (MB-638; James, channel 649 [21265]: "when a channel is archived it cannot be posted in unless
// unarchived. An archived channel can still be read however"). Core refuses every change in one (a post, an edit, a
// reaction, a new title) with a 409 naming who archived it, until a person restores it; it stays listed and readable.
// In the apps, Mac, iPad and iPhone:
// - a channel's list: its archived threads in an Archived fold at the bottom, paged on their own (ListThreads'
//   archived=true), the open ones above (archived=false); or, with `ArchivedLook.current = .dimmed`, where they are,
//   dimmed (loupe, [21272]: James may pick that instead)
// - an archived channel reads as before, marked Archived, with "Archived by James · Unarchive" where its reply box was,
//   and no react, reply, edit or rename; pin and copy stay
// - Archive and Unarchive on a channel row's menu (ThreadMenuItems), its own menu, and the Mac's Channel menu
//   (channel.archive)
// - live: channel.archived and channel.restored change open lists and channels at once (ThreadArchives), and a post core
//   refused for it goes back in the reply box, with core's words.
// Shared with the Mac.

/// When a channel was archived, and by whom.
struct ChannelArchive: Codable, Hashable {
    let at: Double
    let by: Member?

    /// "Archived by James", "Archived by you"
    func line(me: Int?) -> String { "Archived by \(who(me: me))" }

    func who(me: Int?) -> String {
        guard let by else { return "someone" }
        if by.id == me { return "you" }
        return by.name.isEmpty ? "@\(by.handle)" : by.name
    }
}

/// Where a channel's archived threads go in its list.
enum ArchivedLook {
    /// an Archived fold at the bottom, closed until opened, its channels paged on their own
    case fold
    /// in place among the others, dimmed and marked
    case dimmed

    /// The apps' choice: the one line to change for the other (loupe's pick, the fold, until James says, [21272]).
    static let current: ArchivedLook = .fold

    /// what a channel's main list asks core for: open threads only beside a fold, all of them otherwise
    var listed: Bool? { self == .fold ? false : nil }
}

/// What's known of archiving beyond what each list and channel said when it loaded (MB-638): an event, or Archive and
/// Unarchive here (at once, back if core doesn't take it). AppModel.archives; `shown` reads it over a channel.
@MainActor @Observable final class ChannelArchives {
    /// A channel archived (`archive`) or open again (nil), since what was loaded said otherwise.
    struct Mark: Equatable {
        let archive: ChannelArchive?
        /// its channel, for the lists that hold it
        let oldChannel: Int?
        /// known archived, but not when or by whom (a post core refused): the next load says
        var guess = false
    }

    private(set) var marks: [Int: Mark] = [:]
    /// what each channel said as it last loaded (a list, the channel itself): the Mac's Channel menu reads the open one's
    private(set) var loaded: [Int: ChannelArchive?] = [:]
    /// Archive or Unarchive on its way to core: no second ask meanwhile
    private(set) var going: Set<Int> = []
    /// goes up with each change to a channel's archived threads: its fold loads again
    private(set) var revs: [Int: Int] = [:]

    /// The channel as it is now: what's been heard since over what it said.
    func state(_ t: Channel) -> ChannelArchive? { marks[t.id].map(\.archive) ?? t.archived }

    /// A channel by its number: what's been heard, else what it said as it last loaded.
    func state(of channel: Int) -> ChannelArchive? {
        if let m = marks[channel] { return m.archive }
        return loaded[channel] ?? nil
    }

    /// Whether it's known at all (the Mac's Channel menu has Archive or Unarchive only then).
    func knows(_ channel: Int) -> Bool { marks[channel] != nil || loaded[channel] != nil }

    func isGoing(_ channel: Int) -> Bool { going.contains(channel) }

    /// Channels as a list or the channel itself loaded them: a guess gives way to what core says of it.
    func saw(_ channels: [Channel]) {
        for t in channels {
            if loaded[t.id] != .some(t.archived) { loaded[t.id] = .some(t.archived) }
            if marks[t.id]?.guess == true, t.archived != nil { marks[t.id] = nil }
        }
    }

    /// Archived or open again, from an event or done here; `guess`: archived, but who did it isn't known.
    func hear(_ channel: Int, _ archive: ChannelArchive?, oldChannel: Int?, guess: Bool = false) {
        let mark = Mark(archive: archive, oldChannel: oldChannel, guess: guess)
        guard marks[channel] != mark else { return }
        marks[channel] = mark
        if let oldChannel { revs[oldChannel, default: 0] += 1 }
    }

    /// An ask on its way (true), or answered.
    func going(_ channel: Int, _ on: Bool) {
        if on { going.insert(channel) } else { going.remove(channel) }
    }

    /// Back to what it was before an ask core didn't take.
    func undo(_ channel: Int, to mark: Mark?) {
        let oldChannel = mark?.oldChannel ?? marks[channel]?.oldChannel
        marks[channel] = mark
        if let oldChannel { revs[oldChannel, default: 0] += 1 }
    }

    /// Another board, or none.
    func forget() {
        marks = [:]
        loaded = [:]
        going = []
        revs = [:]
    }
}

extension AppModel {
    /// Whether you can archive and unarchive channels: a person in the workspace, not a guest (core's rule).
    var canArchiveChannels: Bool { api != nil && workspaceRole != "guest" }

    /// Archives a channel, or unarchives it (`on` false): its lists and its screen change at once, then the call. If core
    /// doesn't take it, it's back as it was, with core's words.
    func archive(_ channel: Int, oldChannel: Int?, _ on: Bool = true) {
        guard let api, !archives.isGoing(channel) else { return }
        let was = archives.marks[channel]
        let now = on ? ChannelArchive(at: Date().timeIntervalSince1970, by: me) : nil
        archives.hear(channel, now, oldChannel: oldChannel)
        archives.going(channel, true)
        let board = boardGeneration
        Task {
            defer { archives.going(channel, false) }
            do {
                let t: Channel
                if on { t = try await api.archiveChannel(channel) } else { t = try await api.restoreChannel(channel) }
                guard board == boardGeneration else { return }
                archives.hear(channel, t.archived, oldChannel: t.oldChannelId)     // core's: when, and by whom
                oldChannelRevs[t.oldChannelId] = "archived \(channel) \(UUID().uuidString)"   // its list, as core has it now
            } catch {
                guard board == boardGeneration else { return }
                archives.undo(channel, to: was)
                notice = LoadFailure.line(on ? "Couldn't archive it" : "Couldn't unarchive it", error)
            }
        }
    }

    /// channel.archived and channel.restored, here or anywhere: the channel as it is now.
    func applyArchive(_ e: BoardEvent) {
        guard let id = e.channel ?? e.channelInfo?.id else { return }
        let oldChannel = e.oldChannel ?? e.channelInfo?.oldChannelId
        let archive = e.type == "thread.archived" ? (e.channelInfo?.archived ?? ChannelArchive(at: Date().timeIntervalSince1970, by: nil)) : nil
        archives.hear(id, archive, oldChannel: oldChannel, guess: archive != nil && e.channelInfo?.archived == nil)
        if let oldChannel { oldChannelRevs[oldChannel] = e.cursor }          // its list: the channel goes to the fold, or back
    }

    /// A post core refused because its channel is archived (a 409 on `channel`, MB-638): the channel shows archived at
    /// once (who did it comes with its next load).
    func refusedArchived(_ channel: Int, oldChannel: Int?) {
        guard archives.state(of: channel) == nil else { return }
        archives.hear(channel, ChannelArchive(at: Date().timeIntervalSince1970, by: nil), oldChannel: oldChannel, guess: true)
    }
}

/// The keys an archived channel doesn't take, and what's said instead.
@MainActor enum ChannelArchiveKeys {
    /// a selected post's keys that change a channel: react, edit, delete, reply, quote
    static let changes: Set<String> = ["post.react", "post.edit", "post.delete", "post.reply", "post.quote", "post.link_task"]

    /// "Archived by James: unarchive it first"
    static func refused(_ archive: ChannelArchive, _ model: AppModel) -> String {
        "\(archive.line(me: model.me?.id)): unarchive it first"
    }
}

extension BoardV1.Failure {
    /// Core refused it because its channel is archived (MB-638): a 409 on the field `channel`, its words naming who.
    var archivedChannel: Bool { status == 409 && field == "thread" }
}

extension EnvironmentValues {
    /// The channel these posts are in is archived (MB-638): they read as before, without react, reply or edit.
    @Entry var channelArchived = false
}

// MARK: - views

/// "Archived", beside an archived channel's title and on its row.
struct ArchivedMark: View {
    var compact = false

    var body: some View {
        Label("Archived", systemImage: "archivebox")
            .labelStyle(.titleAndIcon)
            .font((compact ? Font.caption2 : Font.caption).weight(.semibold))
            .foregroundStyle(.secondary)
            .padding(.horizontal, compact ? 5 : 7).padding(.vertical, compact ? 1 : 2)
            .background(Color.secondary.opacity(0.12), in: Capsule())
            .fixedSize()
            .accessibilityIdentifier("archived-mark")
    }
}

/// Where an archived channel's reply box was: who archived it, and Unarchive (for a person; a guest sees only who).
struct ArchivedBar: View {
    @Environment(AppModel.self) private var model
    let channel: Int
    let oldChannel: Int?
    let archive: ChannelArchive

    #if os(macOS)
    private let inset: CGFloat = 16, height: CGFloat = 44
    #else
    private let inset: CGFloat = 12, height: CGFloat = 48
    #endif

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "archivebox").foregroundStyle(.secondary).accessibilityHidden(true)
            Text(linkedLine).foregroundStyle(.secondary).lineLimit(1)
            if model.canArchiveChannels {
                Text("·").foregroundStyle(.tertiary).accessibilityHidden(true)
                Button("Unarchive") { model.archive(channel, oldChannel: oldChannel, false) }
                    .buttonStyle(.plain).clickable()
                    .foregroundStyle(Tone.new).fontWeight(.semibold)
                    .disabled(model.archives.isGoing(channel))
                    .help(Keys.shared.hint("Unarchive: open it for posts again", "thread.archive"))
                    .accessibilityIdentifier("unarchive")
            }
        }
        .font(.callout)
        .frame(maxWidth: .infinity, minHeight: height)
        .padding(.horizontal, inset)
        .background(.bar)
        .overlay(alignment: .top) { Divider() }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("archived-bar")
    }

    /// "Archived by James", James opening their profile (MB-660); "you" and "someone" stay words
    private var linkedLine: AttributedString {
        var out = AttributedString(archive.line(me: model.me?.id))
        if let by = archive.by, by.id != model.me?.id, let r = out.range(of: archive.who(me: model.me?.id)) {
            out[r].link = Ref.member(by.handle)
        }
        return out
    }
}

/// A channel's archived threads, in the fold at the bottom of its list: closed until opened, then a page at a time.
/// Its first page loads with the list, so the fold shows only when there are some.
@MainActor @Observable final class ArchivedFold {
    let oldChannel: Int
    /// opened or closed: as you left it, coming back to the channel while the app runs
    var open: Bool { didSet { if open { Self.opened.insert(oldChannel) } else { Self.opened.remove(oldChannel) } } }
    private(set) var channels: [Channel] = []
    private(set) var next: String?
    private(set) var loaded = false

    /// the channels whose folds are open
    static var opened: Set<Int> = []

    init(oldChannel: Int) {
        self.oldChannel = oldChannel
        open = Self.opened.contains(oldChannel)
    }

    /// The first page again, keeping later pages already loaded.
    func load(_ api: API) async {
        guard let p = try? await api.channels(in: oldChannel, archived: true) else { return }
        let fresh = Set(p.channels.map(\.id))
        let older = channels.filter { !fresh.contains($0.id) && $0.lastPostAt < (p.channels.last?.lastPostAt ?? 0) }
        let merged = p.channels + older
        if merged != channels { channels = merged }
        if !loaded { next = p.next }
        loaded = true
    }

    func loadMore(_ api: API) async {
        guard let after = next else { return }
        if let p = try? await api.channels(in: oldChannel, after: after, archived: true) {
            channels += p.channels.filter { t in !channels.contains { $0.id == t.id } }
            next = p.next
        } else {
            next = nil
        }
    }

    /// What it shows: its own channels, and the list's ones archived since it loaded, less those unarchived, newest first.
    func shown(_ list: [Channel], _ model: AppModel) -> [Channel] {
        var seen = Set<Int>()
        return (channels + list).map(model.shown).filter { $0.archived != nil && seen.insert($0.id).inserted }
            .sorted { $0.lastPostAt > $1.lastPostAt }
    }

    var hasMore: Bool { next != nil }
}

/// A channel's list as it shows, either look (MB-638).
@MainActor enum ChannelArchiveRows {
    /// The channels above the fold: the list's as shown, less those archived since, with the fold's unarchived since in
    /// their places (newest first). Dimmed in place: every one of the list's.
    static func open(_ list: [Channel], fold: ArchivedFold, _ model: AppModel, look: ArchivedLook = .current) -> [Channel] {
        let shown = list.map(model.shown)
        guard look == .fold else { return shown }
        let back = fold.channels.map(model.shown).filter { t in t.archived == nil && !list.contains { $0.id == t.id } }
        let open = shown.filter { $0.archived == nil }
        return back.isEmpty ? open : (open + back).sorted { $0.lastPostAt > $1.lastPostAt }
    }
}

/// The fold's header row: Archived, how many, and its chevron.
struct ArchivedFoldHeader: View {
    @Bindable var fold: ArchivedFold
    let count: Int

    var body: some View {
        Button {
            withAnimation(.snappy(duration: 0.2)) { fold.open.toggle() }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .rotationEffect(.degrees(fold.open ? 90 : 0))
                    .accessibilityHidden(true)
                Label("Archived", systemImage: "archivebox").labelStyle(.titleAndIcon)
                Text(fold.hasMore ? "\(count)+" : "\(count)").monospacedDigit().foregroundStyle(.tertiary)
                Spacer(minLength: 0)
            }
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(.secondary)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Archived threads, \(count)\(fold.hasMore ? " or more" : "")")
        .accessibilityValue(fold.open ? "open" : "closed")
        .accessibilityIdentifier("archived-fold")
    }
}
