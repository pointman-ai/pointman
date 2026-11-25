import AVKit
import QuickLook
import SwiftUI
import UniformTypeIdentifiers

// Videos play in the channel (MB-268; James, channel 649 [3896]): the play button on a video's card
// starts it right there, with the system's controls, in the clip's own shape (a vertical clip stays
// vertical). One plays at a time: the app has one player for them, so starting another stops the
// first. It pauses when it's scrolled out of view or its channel closes. The file page stays one tap
// away: the card's expand button, its title bar and its menu. Shared with the Mac.

@MainActor
@Observable
final class InlineVideo {
    static let shared = InlineVideo()

    /// A card that can play: its post and its file.
    struct Key: Hashable {
        let message: Int
        let asset: Int
    }

    let player = AVPlayer()
    /// the card playing, or the last one played (paused); nil before any
    private(set) var current: Key?

    func play(_ key: Key, url: URL) {
        if current != key {
            player.replaceCurrentItem(with: AVPlayerItem(url: url))
            current = key
        }
        player.play()
    }

    func pause(_ key: Key) {
        if current == key { player.pause() }
    }

    /// The video file a card plays (or the original of one shared as it is): the offline copy if there is one.
    static func url(_ attachment: Attachment, api: API) -> URL? {
        guard let file = attachment.version?.videoFile else { return nil }
        return MediaCache.shared.isOffline(file) ? MediaCache.shared.offlineURL(for: file) : api.media(file)
    }

    /// A card's shape for a video: its own, from vertical 9:16 to wide 2.2:1.
    static func aspect(_ attachment: Attachment) -> CGFloat {
        let v = attachment.version
        return min(max(v?.videoFile?.aspect ?? v?.thumb?.aspect ?? 16 / 9, 9 / 16), 2.2)
    }

    /// The widest a video's card gets: its height kept under `tallest`, so a vertical clip is narrow.
    static func width(_ attachment: Attachment, widest: CGFloat, tallest: CGFloat = 480) -> CGFloat {
        min(widest, tallest * aspect(attachment))
    }
}

/// A video card's picture: the still with a play button, and once played, the player in its place.
struct InlineVideoArea<Still: View>: View {
    @Environment(AppModel.self) private var model
    let attachment: Attachment
    let message: Message
    @ViewBuilder var still: Still

    private var key: InlineVideo.Key { .init(message: message.id, asset: attachment.asset.id) }

    var body: some View {
        let video = InlineVideo.shared
        if video.current == key {
            VideoView(player: video.player)
                .onScrollVisibilityChange(threshold: 0.3) { visible in if !visible { video.pause(key) } }
                .onDisappear { video.pause(key) }
                .accessibilityIdentifier("inline-video-\(attachment.asset.id)")
        } else {
            Button {
                guard let api = model.api, let url = InlineVideo.url(attachment, api: api) else { return }
                video.play(key, url: url)
            } label: {
                still.overlay {
                    Image(systemName: "play.fill").font(.title2).foregroundStyle(.white)
                        .padding(14).background(.black.opacity(0.45), in: Circle())
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Play \(attachment.asset.title)")
            .accessibilityIdentifier("play-\(attachment.asset.id)")
        }
    }
}

/// The card's expand button: the file page.
struct ExpandFileButton: View {
    let route: Route

    var body: some View {
        link {
            Image(systemName: "arrow.up.left.and.arrow.down.right").font(.caption.weight(.bold)).foregroundStyle(.white)
                .padding(8).background(.black.opacity(0.5), in: Circle())
                #if os(iOS)
                .frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                #endif
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Open the file")
        .accessibilityIdentifier("expand-file")
    }

    /// on the Mac its panel (MB-737); on the iPhone and iPad a push onto the stack the card is in
    @ViewBuilder private func link<Label: View>(@ViewBuilder _ label: @escaping () -> Label) -> some View {
        #if os(macOS)
        RouteLink(route: route, label: label)
        #else
        NavigationLink(value: route, label: label)
        #endif
    }
}

// MARK: - files shared as they are

/// A file's picture: its thumb, or for a file shared as it is (`Version.asIs`), the image itself or a
/// video's first frame, made here (James, 1018 [10831]: an mp4 shared so was an empty box).
struct FileStill: View {
    let version: Version?
    var maxPixel: CGFloat
    var contentMode: ContentMode = .fill

    var body: some View {
        switch version?.asIs {
        case .image: RemoteImage(file: version?.original, maxPixel: maxPixel, contentMode: contentMode)
        case .video: RemoteImage(file: version?.original, maxPixel: maxPixel, contentMode: contentMode, still: true)
        default: RemoteImage(file: version?.thumb, maxPixel: maxPixel, contentMode: contentMode)
        }
    }
}

/// A sound's waveform; for one shared as it is, which has none made, the waveform symbol in a tile and
/// nothing in a card (its play mark is there).
struct Waveform: View {
    let file: FileRef?
    var maxPixel: CGFloat
    var symbol = true

    var body: some View {
        if let file {
            RemoteImage(file: file, maxPixel: maxPixel, contentMode: .fit)
        } else if symbol {
            Image(systemName: "waveform").font(.largeTitle).foregroundStyle(.white.opacity(0.45))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            Color.clear
        }
    }
}

/// A file with no picture (one shared as it is that's no image, video or sound this device plays: a .zip,
/// a .blend, a .webm): its icon, name, sort and size, and Open, which shows it in Quick Look. A grid's
/// tile has no Open: tapping it opens the file's page, which has.
struct FileCard: View {
    @Environment(AppModel.self) private var model
    let file: FileRef
    /// what to call it (the asset's title); nil in a card whose title bar names it: its sort and size then
    var name: String? = nil
    var tile = false
    @State private var opening: URL?
    @State private var loading = false
    @State private var failed: String?

    var body: some View {
        Group {
            if tile {
                VStack(spacing: Space.xs) {
                    Image(systemName: Self.symbol(file)).font(.title2).foregroundStyle(.secondary)
                    Text(name ?? file.name).font(.caption2.weight(.semibold)).lineLimit(2).multilineTextAlignment(.center)
                    Text(Fmt.bytes(file.size)).font(.mono(.caption2)).foregroundStyle(.secondary).lineLimit(1)
                }
                .padding(Space.s)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                HStack(spacing: Space.m) {
                    Image(systemName: Self.symbol(file)).font(.title).foregroundStyle(.secondary).frame(width: 40)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(name ?? Self.sort(file)).font(.subheadline.weight(.semibold)).lineLimit(1)
                        Text(failed ?? (name == nil ? Fmt.bytes(file.size) : Self.about(file))).font(.caption)
                            .foregroundStyle(failed == nil ? Color.secondary : Tone.needsYou).lineLimit(1)
                    }
                    Spacer(minLength: Space.s)
                    Button { Task { await open() } } label: {
                        if loading { MarkLoader().controlSize(.small) } else { Text("Open") }
                    }
                    .buttonStyle(.bordered).clickable()
                    .disabled(loading)
                    .accessibilityIdentifier("open-file")
                }
                .padding(Space.m)
            }
        }
        .background(.quaternary.opacity(0.5))
        .quickLookPreview($opening)
        .accessibilityElement(children: tile ? .combine : .contain)
    }

    /// Downloaded once (kept by its hash, as "Save offline" keeps files) and shown in Quick Look.
    private func open() async {
        guard let api = model.api else { return }
        loading = true
        defer { loading = false }
        do {
            opening = try await MediaCache.shared.download(file, from: api.media(file))
            failed = nil
        } catch { failed = LoadFailure(error).message }
    }

    private nonisolated static func type(_ file: FileRef) -> UTType? {
        UTType(filenameExtension: file.fileExtension) ?? file.mime.flatMap { UTType(mimeType: $0) }
    }

    /// "ZIP archive"
    nonisolated static func sort(_ file: FileRef) -> String {
        type(file)?.localizedDescription ?? (file.fileExtension.isEmpty ? "File" : file.fileExtension.uppercased())   // error-words: a file type's name
    }

    /// "ZIP archive · 4.2 MB"
    nonisolated static func about(_ file: FileRef) -> String {
        file.size.map { "\(sort(file)) · \(Fmt.bytes($0))" } ?? sort(file)
    }

    nonisolated static func symbol(_ file: FileRef) -> String {
        guard let t = type(file) else { return "doc" }
        if t.conforms(to: .pdf) { return "doc.richtext" }
        if t.conforms(to: .archive) { return "doc.zipper" }
        if t.conforms(to: .movie) { return "film" }
        if t.conforms(to: .audio) { return "waveform" }
        if t.conforms(to: .image) { return "photo" }
        if t.conforms(to: .threeDContent) { return "cube.transparent" }
        if t.conforms(to: .text) || t.conforms(to: .sourceCode) { return "doc.plaintext" }
        return "doc"
    }
}
