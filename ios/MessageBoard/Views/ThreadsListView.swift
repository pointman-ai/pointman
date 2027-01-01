import SwiftUI

// Threads (MB-972): the threads you follow, the newest reply first, as the prototype James approved draws them
// (pointman://asset/7758). A row is its channel, its first post's words, how many replies and the newest; a tap opens the
// thread, a swipe is Done. It opens on what this device kept and refreshes underneath (FollowedThreads).

struct ThreadsListView: View {
    @Environment(AppModel.self) private var model

    private var followed: FollowedThreads { model.followed }

    var body: some View {
        let shown = followed.shown(model)
        List {
            ForEach(shown ?? []) { follow in
                ThreadFollowLink(follow: follow) { ThreadFollowRow(follow: follow) }
                    .listRowBackground(Color.clear)
                    .swipeActions(edge: .trailing, allowsFullSwipe: true) {
                        Button { Task { await followed.finish(follow, model) } } label: { Label("Done", systemImage: "checkmark") }
                            .tint(Tone.done)
                    }
                    .contextMenu { ThreadFollowItems(follow: follow) }
                    .accessibilityAction(named: "Done") { Task { await followed.finish(follow, model) } }
                    .accessibilityIdentifier("followed-\(follow.id)")
                    .task { await followed.count(follow.id, model) }
            }
        }
        .listStyle(.plain)
        .environment(\.defaultMinListRowHeight, 44)
        .animation(.snappy(duration: 0.2), value: shown?.map(\.id))
        .timesScrolling("threads")
        .lookSky()
        .overlay {
            if let shown, shown.isEmpty, followed.failure == nil || model.follows != nil {
                ContentUnavailableView("No threads yet", systemImage: ThreadsListView.symbol,
                                       description: Text("Follow a thread and it shows up here."))
            } else if shown?.isEmpty != false {
                if let failure = followed.failure {
                    LoadFailedView(failure: failure) { await followed.load(model) }
                } else {
                    LoadingView()
                }
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {            // what's here may be out of date
            if let failure = followed.failure, shown?.isEmpty == false {
                StaleBanner(failure: failure) { await followed.load(model) }
            }
        }
        .navigationTitle("Threads")
        .refreshable { await followed.load(model) }
        .toolbar {
            if model.columns {                              // the middle column: back to the list its row is in
                ToolbarItem(placement: .topBarLeading) {
                    Button { model.sidebarPick = .board } label: { Label("Home", systemImage: "chevron.backward") }
                        .accessibilityIdentifier("threads-back")
                }
            } else {
                ToolbarItem(placement: .topBarTrailing) { SettingsButton() }
            }
        }
    }

    static let symbol = RefKind.thread.glyph
}

/// A row that opens its thread: pushed on the iPhone, beside its channel on the iPad.
private struct ThreadFollowLink<Label: View>: View {
    @Environment(AppModel.self) private var model
    @Environment(\.opensInPane) private var opensInPane
    let follow: ThreadFollow
    @ViewBuilder var label: Label

    var body: some View {
        if model.columns {
            Button {
                if let opensInPane { return opensInPane(.thread(follow.channel.id, root: follow.id)) }
                model.show(PostJump(channel: follow.channel.id, post: follow.id, root: follow.id))
            } label: {
                label.frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        } else {
            NavigationLink(value: Route.thread(follow.channel.id, root: follow.id)) { label }
        }
    }
}

struct ThreadFollowRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    let follow: ThreadFollow

    var body: some View {
        let big = typeSize.isAccessibilitySize
        let when = Fmt.ago(FollowedThreads.newest(follow, model.threads))
        HStack(alignment: .top, spacing: Space.m) {
            Avatar(member: follow.root.author, size: 34).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                    Text(channel).font(.body.weight(follow.unread > 0 ? .semibold : .medium)).lineLimit(big ? 3 : 1)
                    Spacer(minLength: 0)
                    if !big { Text(when).font(.mono(.caption)).foregroundStyle(.secondary) }
                }
                if big { Text(when).font(.mono(.caption)).foregroundStyle(.secondary) }    // the largest sizes: under the name
                Text(Self.words(follow.root.body, me: model.me?.handle))
                    .font(.subheadline).lineLimit(big ? 4 : 2).linksUntapped()
                HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                    last.font(.footnote).foregroundStyle(.secondary).lineLimit(big ? 3 : 1).linksUntapped()
                    Spacer(minLength: 0)
                    if !big { CountBadge(unread: follow.unread, mentions: 0) }
                }
                if big { CountBadge(unread: follow.unread, mentions: 0) }
            }
        }
        .padding(.vertical, Space.xs)
        .frame(minHeight: 44)
        .accessibilityElement(children: .combine)
    }

    /// A post's words, drawn as they are in its thread. Their links aren't tapped (linksUntapped): a tap anywhere on a row opens
    /// its thread.
    static func words(_ body: String, me: String?) -> AttributedString {
        TextMemo.attributed(PostLinks.shorten(body), me: me)
    }

    /// its name as the app has it now, else as the list named it
    private var channel: String {
        model.knownChannel(follow.channel.id)?.title ?? follow.channel.title ?? "Channel \(follow.channel.id)"
    }

    /// "4 replies, Atlas: the render is up"
    private var last: Text {
        let count = model.followed.replies(follow.id, model).map { "\($0) repl\($0 == 1 ? "y" : "ies")" }
        guard let latest = follow.latest, latest.id != follow.id else { return Text(count ?? "No replies yet") }
        let who = latest.author?.id == model.me?.id ? "You" : latest.author?.name ?? "Someone"
        let said = Text(Self.words(latest.body, me: model.me?.handle))
        return Text([count.map { "\($0), " }, "\(who): "].compactMap { $0 }.joined()) + said
    }
}

/// A row's menu: Done, Mark as Read, Unfollow, and its channel.
private struct ThreadFollowItems: View {
    @Environment(AppModel.self) private var model
    let follow: ThreadFollow

    var body: some View {
        Button { Task { await model.followed.finish(follow, model) } } label: { Label("Done", systemImage: "checkmark") }
        if follow.unread > 0, let latest = follow.latest {
            Button { model.markRead(.thread(root: follow.id, channel: follow.channel.id, through: latest.id)) } label: {
                Label("Mark as Read", systemImage: "envelope.open")
            }
        }
        Button {
            Task {
                do { try await model.setFollowing(follow.id, false) } catch { model.notice = LoadFailure.line("Couldn't unfollow", error) }
            }
        } label: { Label("Unfollow", systemImage: "bell.slash") }
        Button { model.open(.channel(follow.channel.id)) } label: {
            Label("Open Channel", systemImage: RefKind.channel.glyph)
        }
    }
}
