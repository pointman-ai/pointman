import SwiftUI

// Browse channels (MB-827, docs/dev/flatter-board.md): the workspace's channels you're not in, the newest post first,
// with a search over their names and topics. Each has one second line (Channel.secondLine: its item, else its topic, else
// its last post's time) and Join; a tap reads it without joining. One joined here stays, marked, until the list loads
// again. It opens on what it showed last (BrowseModel) and refreshes underneath.

struct BrowseChannelsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let home: GroupsModel
    @State private var query: String

    /// Opens on the words it was last for, as its list is theirs.
    init(home: GroupsModel) {
        self.home = home
        _query = State(initialValue: home.browse.words)
    }

    private var browse: BrowseModel { home.browse }

    var body: some View {
        NavigationStack {
            List {
                ForEach(browse.channels) { channel in
                    BrowseRow(channel: channel, joined: browse.joined.contains(channel.id), joining: browse.joining.contains(channel.id),
                              refused: browse.refused[channel.id]) {
                        dismiss()
                        model.open(.channel(channel.id), in: .board)
                    } join: {
                        Task { await browse.join(channel, home, model) }
                    }
                }
                if browse.next != nil {
                    if let failure = browse.moreFailure {
                        LoadFailedRow(failure: failure) { await browse.loadMore(model.api) }
                    } else {
                        MarkLoader().frame(maxWidth: .infinity, minHeight: 44)
                            .id(browse.next)                      // each page's own: the next loads when it's reached
                            .task { await browse.loadMore(model.api) }
                    }
                }
            }
            .listStyle(.plain)
            .environment(\.defaultMinListRowHeight, 44)
            .timesScrolling("browse")
            .lookSky()
            .overlay { if browse.channels.isEmpty { nothing } }
            .safeAreaInset(edge: .top, spacing: 0) {
                if let failure = browse.failure, !browse.channels.isEmpty {
                    StaleBanner(failure: failure) { await browse.load(query, model.api) }
                }
            }
            .navigationTitle("Browse Channels")
            .navigationBarTitleDisplayMode(.inline)
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Name or topic")
            .searchPresentationToolbarBehavior(.avoidHidingContent)      // Done stays while you search
            .refreshable { await browse.load(query, model.api) }
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }.accessibilityIdentifier("browse-done")
                }
            }
            .task(id: query) {
                if query != browse.words {                        // typing: once it pauses
                    try? await Task.sleep(for: .milliseconds(250))
                    guard !Task.isCancelled else { return }
                }
                await browse.load(query, model.api)
            }
        }
    }

    /// No channels to show: still loading, couldn't, none with those words, or none left.
    @ViewBuilder private var nothing: some View {
        if let failure = browse.failure {
            LoadFailedView(failure: failure) { await browse.load(query, model.api) }
        } else if !browse.loaded {
            LoadingView()
        } else if browse.words.isEmpty {
            ContentUnavailableView("You're in every channel", systemImage: Replies.channelSymbol,
                                   description: Text("A channel someone makes shows here until you join it."))
        } else {
            ContentUnavailableView.search(text: browse.words)
        }
    }
}

/// A channel you're not in: a tap on its words opens it, and Join puts it in your list.
private struct BrowseRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let channel: Channel
    let joined: Bool
    let joining: Bool
    /// why Join didn't go through
    let refused: String?
    let open: () -> Void
    let join: () -> Void

    var body: some View {
        // the largest sizes: Join under the words, which get the width
        let big = typeSize.isAccessibilitySize
        let layout = big ? AnyLayout(VStackLayout(alignment: .leading, spacing: Space.xs)) : AnyLayout(HStackLayout(spacing: Space.s))
        VStack(alignment: .leading, spacing: 0) {
            layout { words(big); state }
            if let refused { FailedLine(text: refused) { join() } }
        }
    }

    private func words(_ big: Bool) -> some View {
        Button(action: open) {
            HStack(spacing: Space.m) {
                HomeIcon(channel: channel)
                VStack(alignment: .leading, spacing: 1) {
                    Text(channel.title).lineLimit(big ? 4 : 1)
                    Text(channel.secondLine).font(.footnote).foregroundStyle(.secondary).lineLimit(big ? 3 : 1)
                }
                Spacer(minLength: 0)
            }
            .frame(minHeight: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityHint("Opens the channel")
        .accessibilityIdentifier("browse-\(channel.id)")
    }

    @ViewBuilder private var state: some View {
        if joined {
            Label("Joined", systemImage: "checkmark").font(.subheadline).foregroundStyle(.secondary)
                .frame(minHeight: 44)
        } else if joining {
            MarkLoader().controlSize(.small).frame(minWidth: 44, minHeight: 44).accessibilityLabel("Joining")
        } else {
            Button("Join", action: join)
                .buttonStyle(.bordered).foregroundStyle(Tone.new)
                .frame(minWidth: 44, minHeight: 44)
                .accessibilityLabel("Join \(channel.title)")
                .accessibilityIdentifier("join-\(channel.id)")
        }
    }
}
