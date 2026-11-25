import SwiftUI

// Archived channels (MB-638; James, channel 649 [21265]: "when a channel is archived it cannot be posted in unless
// unarchived. An archived channel can still be read however"). Core refuses every change in one (a post, an edit, a
// reaction, a new title) with a 409 naming who archived it, until a person restores it; it stays listed and readable.
// In the apps, Mac, iPad and iPhone:
// - your channels' list holds the open ones; the archived ones are in an Archived fold (ArchivedFold, ListChannels'
//   archived=true)
// - an archived channel reads as before, marked Archived, with "Archived by James · Unarchive" where its reply box was,
//   and no react, reply, edit or rename; pin and copy stay
// - Archive and Unarchive on a channel row's menu (ChannelMenuItems), its own menu, and the Mac's Channel menu
//   (channel.archive)
// - live: channel.archived and channel.restored change open lists and channels at once (ChannelArchives), and a post core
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

/// What's known of archiving beyond what each list and channel said when it loaded (MB-638): an event, or Archive and
/// Unarchive here (at once, back if core doesn't take it). AppModel.archives; `shown` reads it over a channel.
@MainActor @Observable final class ChannelArchives {
    /// A channel archived (`archive`) or open again (nil), since what was loaded said otherwise.
    struct Mark: Equatable {
        let archive: ChannelArchive?
        /// known archived, but not when or by whom (a post core refused): the next load says
        var guess = false
    }

    private(set) var marks: [Int: Mark] = [:]
    /// what each channel said as it last loaded (a list, the channel itself): the Mac's Channel menu reads the open one's
    private(set) var loaded: [Int: ChannelArchive?] = [:]
    /// Archive or Unarchive on its way to core: no second ask meanwhile
    private(set) var going: Set<Int> = []
    /// goes up with each channel archived or restored: the fold loads again
    private(set) var rev = 0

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
    func hear(_ channel: Int, _ archive: ChannelArchive?, guess: Bool = false) {
        let mark = Mark(archive: archive, guess: guess)
        guard marks[channel] != mark else { return }
        marks[channel] = mark
        rev += 1
    }

    /// An ask on its way (true), or answered.
    func going(_ channel: Int, _ on: Bool) {
        if on { going.insert(channel) } else { going.remove(channel) }
    }

    /// Back to what it was before an ask core didn't take.
    func undo(_ channel: Int, to mark: Mark?) {
        marks[channel] = mark
        rev += 1
    }

    /// Another board, or none.
    func forget() {
        marks = [:]
        loaded = [:]
        going = []
        rev += 1
    }
}

extension AppModel {
    /// Whether you can archive and unarchive channels: a person in the workspace, not a guest (core's rule).
    var canArchiveChannels: Bool { api != nil && workspaceRole != "guest" }

    /// Archives a channel, or unarchives it (`on` false): its lists and its screen change at once, then the call. If core
    /// doesn't take it, it's back as it was, with core's words.
    func archive(_ channel: Int, _ on: Bool = true) {
        guard let api, !archives.isGoing(channel) else { return }
        let was = archives.marks[channel]
        let now = on ? ChannelArchive(at: Date().timeIntervalSince1970, by: me) : nil
        archives.hear(channel, now)
        archives.going(channel, true)
        let board = boardGeneration
        Task {
            defer { archives.going(channel, false) }
            do {
                let t: Channel
                if on { t = try await api.archiveChannel(channel) } else { t = try await api.restoreChannel(channel) }
                guard board == boardGeneration else { return }
                archives.hear(channel, t.archived)     // core's: when, and by whom
                channels.removeAll { $0.id == channel }  // your list holds the open ones
                if t.archived == nil, t.joined { channels.append(t) }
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
        let archive = e.type == "channel.archived" ? (e.channelInfo?.archived ?? ChannelArchive(at: Date().timeIntervalSince1970, by: nil)) : nil
        archives.hear(id, archive, guess: archive != nil && e.channelInfo?.archived == nil)
    }

    /// A post core refused because its channel is archived (a 409 on `channel`, MB-638): the channel shows archived at
    /// once (who did it comes with its next load).
    func refusedArchived(_ channel: Int) {
        guard archives.state(of: channel) == nil else { return }
        archives.hear(channel, ChannelArchive(at: Date().timeIntervalSince1970, by: nil), guess: true)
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
    var archivedChannel: Bool { status == 409 && field == "channel" }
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
                Button("Unarchive") { model.archive(channel, false) }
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

/// Your archived channels, in the fold at the bottom of your list: closed until opened.
@MainActor @Observable final class ArchivedFold {
    /// opened or closed: as you left it while the app runs
    var open = ArchivedFold.opened { didSet { Self.opened = open } }
    private(set) var channels: [Channel] = []
    private(set) var loaded = false

    private static var opened = false

    func load(_ api: API) async {
        guard let list = try? await api.channels(archived: true) else { return }
        if list != channels { channels = list }
        loaded = true
    }

    /// What it shows: the archived ones as last heard, newest first.
    func shown(_ model: AppModel) -> [Channel] {
        channels.map(model.shown).filter { $0.archived != nil }.sorted { $0.lastPostAt > $1.lastPostAt }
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
                Text("\(count)").monospacedDigit().foregroundStyle(.tertiary)
                Spacer(minLength: 0)
            }
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(.secondary)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Archived channels, \(count)")
        .accessibilityValue(fold.open ? "open" : "closed")
        .accessibilityIdentifier("archived-fold")
    }
}
