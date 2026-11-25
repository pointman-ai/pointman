import SwiftUI

/// A channel's files, one page each: swipe left for the next, right for the previous. It opens
/// on the file you tapped using what the channel already showed (so it appears at once), then
/// loads the channel's full list (posts carry up to 12 files each) without moving you.
struct AssetPager: View {
    @Environment(AppModel.self) private var model
    let channelId: Int
    let assetId: Int
    var version: Int?
    var seek: Double?

    @State private var pages: [Page]
    @State private var selection: String
    private let startKey: String

    struct Page: Identifiable, Hashable {
        let id: String
        let assetId: Int
        let version: Int?
        let media: ChannelMedia?
    }

    init(channelId: Int, assetId: Int, version: Int?, seek: Double?, known: [ChannelMedia]) {
        self.channelId = channelId
        self.assetId = assetId
        self.version = version
        self.seek = seek
        let key = ChannelMedia.key(assetId, version)
        startKey = key
        _selection = State(initialValue: key)
        _pages = State(initialValue: AssetPager.pages(from: known, start: key, assetId: assetId, version: version))
    }

    /// The channel's files as pages; the one you opened keeps its key, so its page (and anything
    /// playing on it) stays put when the list is replaced.
    private static func pages(from media: [ChannelMedia], start: String, assetId: Int, version: Int?) -> [Page] {
        var pages = media.map { Page(id: $0.id, assetId: $0.asset.id, version: $0.version?.id, media: $0) }
        if let i = pages.firstIndex(where: { $0.id == start })
            ?? pages.firstIndex(where: { version == nil && $0.assetId == assetId }) {
            let p = pages[i]
            pages[i] = Page(id: start, assetId: p.assetId, version: p.version, media: p.media)
        } else {
            pages = [Page(id: start, assetId: assetId, version: version, media: nil)]
        }
        return pages
    }

    private var index: Int { pages.firstIndex { $0.id == selection } ?? 0 }
    private var gallery: [ChannelMedia] { pages.compactMap(\.media).filter { $0.asset.kind == "image" || $0.version?.asIs == .image } }

    var body: some View {
        TabView(selection: $selection) {
            ForEach(pages) { page in
                AssetDetailView(assetId: page.assetId,
                                initialSeek: page.id == startKey ? seek : page.media?.timecode,
                                initialVersion: page.version, preview: page.media,
                                isCurrent: page.id == selection, gallery: gallery,
                                onShow: { id in selection = pages.first { $0.media?.id == id }?.id ?? selection })
                    .tag(page.id)
            }
        }
        .tabViewStyle(.page(indexDisplayMode: .never))
        .background(Color(.systemBackground))
        .toolbar {
            if pages.count > 1 {
                ToolbarItem(placement: .principal) {
                    VStack(spacing: 0) {
                        Text(pages[index].media?.asset.title ?? "").font(.subheadline.weight(.semibold)).lineLimit(1)
                        Text("\(index + 1) of \(pages.count)").font(.caption2.monospacedDigit()).foregroundStyle(.secondary)
                            .accessibilityIdentifier("pager-position")
                    }
                }
            }
        }
        .task { await load() }
        .task(id: selection) { prefetchNeighbours() }
    }

    private func load() async {
        guard let api = model.api, let media = try? await api.channelMedia(channelId) else { return }
        model.channelMedia[channelId] = media
        let fresh = AssetPager.pages(from: media, start: startKey, assetId: assetId, version: version)
        if fresh != pages { pages = fresh }
        prefetchNeighbours()
    }

    /// The files either side, at the size they'll be shown, so a swipe lands on a finished page.
    private func prefetchNeighbours() {
        guard let api = model.api else { return }
        let near = [index + 1, index - 1, index + 2, index - 2].filter { pages.indices.contains($0) }
        api.prefetchImages(near.compactMap { pages[$0].media?.version }.map { v in
            v.file("image").map { ($0, AssetDetailView.imagePixels) } ?? (v.thumb, 800)
        })
    }
}
