import AVKit
import SwiftUI

// Videos play in the thread (MB-268; James, thread 649 [3896]): the play button on a video's card
// starts it right there, with the system's controls, in the clip's own shape (a vertical clip stays
// vertical). One plays at a time: the app has one player for them, so starting another stops the
// first. It pauses when it's scrolled out of view or its thread closes. The file page stays one tap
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

    /// The video file a card plays: the offline copy if there is one.
    static func url(_ attachment: Attachment, api: API) -> URL? {
        guard let file = attachment.version?.file("video") else { return nil }
        return MediaCache.shared.isOffline(file) ? MediaCache.shared.offlineURL(for: file) : api.media(file)
    }

    /// A card's shape for a video: its own, from vertical 9:16 to wide 2.2:1.
    static func aspect(_ attachment: Attachment) -> CGFloat {
        let v = attachment.version
        return min(max(v?.file("video")?.aspect ?? v?.thumb?.aspect ?? 16 / 9, 9 / 16), 2.2)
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
        NavigationLink(value: route) {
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
}
