import AVFoundation
import Observation

/// One AVPlayer per asset screen, shared by the video view, the audio scrubber,
/// the timeline strip and the note composer (which stamps notes with `time`).
@MainActor
@Observable
final class PlayerModel {
    let player = AVPlayer()
    var time: Double = 0
    var duration: Double = 0
    var isPlaying = false
    private(set) var url: URL?
    @ObservationIgnored private var observer: Any?
    @ObservationIgnored private var pendingSeek: Double?

    init() {
        observer = player.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.2, preferredTimescale: 600),
                                                  queue: .main) { [weak self] t in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.time = t.seconds.isFinite ? t.seconds : 0
                self.isPlaying = self.player.rate != 0
                if let d = self.player.currentItem?.duration.seconds, d.isFinite, d > 0 { self.duration = d }
            }
        }
    }

    func load(_ url: URL, duration: Double?, seek: Double? = nil) {
        guard url != self.url else {
            if let seek { self.seek(seek) }
            return
        }
        self.url = url
        self.duration = duration ?? 0
        time = 0
        let item = AVPlayerItem(url: url)
        player.replaceCurrentItem(with: item)
        if let seek { self.seek(seek) }
    }

    func seek(_ seconds: Double, play: Bool = false) {
        time = seconds
        player.seek(to: CMTime(seconds: seconds, preferredTimescale: 600), toleranceBefore: .zero, toleranceAfter: .zero)
        if play { player.play() }
    }

    func toggle() {
        if player.rate != 0 { player.pause() } else {
            if duration > 0, time >= duration - 0.1 { seek(0) }
            player.play()
        }
        isPlaying = player.rate != 0
    }

    func stop() {
        player.pause()
        player.replaceCurrentItem(with: nil)
        url = nil
    }
}
