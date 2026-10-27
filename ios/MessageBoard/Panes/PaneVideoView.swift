import SwiftUI

// A video pane's picture (docs/dev/video.md; Panes/PaneVideo.swift): the newest frame, aspect-fit on black,
// and one line while there's no picture or no path. Its size goes to the node as a hint, and going out of
// sight (the panel gone, the app in the background, the Mac's window covered or minimised, its place hidden
// behind a zoomed panel) pauses it with `max_fps: 0`. A pane with sound has a speaker button
// (Panes/PaneSound.swift). The header (the panel's subtitle) says how it comes: VideoFeed.line. A screen pane can
// control its Mac (Panes/PaneControlView.swift, EXT-60): its layer goes over the picture, and on the iPhone a field
// for text under it while it's on. Shared with the Mac.

struct PaneVideoView: View {
    let pane: PaneSession
    let feed: VideoFeed
    @Environment(\.displayScale) private var scale
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.paneHidden) private var hidden
    @State private var onScreen = false
    @State private var width: CGFloat = 0
    /// the Mac's window is on screen and not covered (its occlusion state)
    @State private var windowShows = true

    var body: some View {
        VStack(spacing: 0) {
            picture
            #if os(iOS)
            if let control = pane.control, control.on, RemoteTextBar.wanted { RemoteTextBar(pane: pane) }
            #endif
        }
    }

    private var picture: some View {
        GeometryReader { geo in
            ZStack {
                Color.black
                if let image = feed.image {
                    Image(decorative: image, scale: 1)
                        .resizable()
                        .interpolation(.medium)
                        .aspectRatio(contentMode: .fit)
                        .accessibilityLabel(pane.title ?? "Video")
                        .accessibilityIdentifier("video-frame")
                }
                if let words = status {
                    VStack(spacing: Space.s) {
                        if feed.image == nil, !feed.noPath { MarkLoader(scheme: .dark) }        // on black
                        Text(RefLinks.linked(words, [(feed.machine, Ref.machine(feed.machine))]))     // its machine opens (MB-660)
                            .font(.callout).foregroundStyle(.white.opacity(0.85))
                            .multilineTextAlignment(.center)
                            .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
                            .background(.black.opacity(feed.image == nil ? 0 : 0.55), in: Capsule())
                            .accessibilityIdentifier("video-status")
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: feed.image == nil ? .center : .bottom)
                    .padding(Space.m)
                    .transition(.opacity)
                }
                if feed.hasSound { speaker }
                if let control = pane.control {
                    // the frame's own size, else what the extension said it sends, so it works before the first frame
                    PaneControlLayer(pane: pane, control: control, picture: feed.image.map { CGSize(width: $0.width, height: $0.height) }
                                     ?? feed.info.map { CGSize(width: $0.width, height: $0.height) })
                }
                #if os(macOS)
                if feed.image != nil { ShowVideoInCall(pane: pane) }           // in your call, its frames forwarded (VOICE-35)
                #endif
            }
            .onAppear {
                width = geo.size.width
                onScreen = true
                hint()
            }
            .onChange(of: geo.size.width) { _, w in
                width = w
                hint()
            }
        }
        .animation(.smooth(duration: 0.2), value: status)
        .onDisappear {
            onScreen = false
            hint()
        }
        .onChange(of: scenePhase) { hint() }
        .onChange(of: hidden) { hint() }
        #if os(macOS)
        .background(WindowShows { shows in
            windowShows = shows
            hint()
        })
        #endif
        .accessibilityIdentifier("video-pane")
    }

    /// The speaker, top right, on by default (docs/dev/video.md, "Sound"): off, the node stops the sound, and the
    /// extension its microphone once no one wants it.
    private var speaker: some View {
        Button {
            feed.setSpeaker(!feed.speaker)
        } label: {
            Image(systemName: feed.speaker ? "speaker.wave.2.fill" : "speaker.slash.fill")
                .font(.callout.weight(.semibold)).foregroundStyle(.white)
                .frame(width: 34, height: 30)
                .background(.black.opacity(0.55), in: Capsule())
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .clickable()
        .help(feed.speaker ? "Turn the sound off" : "Turn the sound on")
        .accessibilityLabel(feed.speaker ? "Sound on" : "Sound off")
        .accessibilityHint("Turns this video's sound on or off")
        .accessibilityIdentifier("video-speaker")
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
        .padding(Space.s)
    }

    /// what shows over the picture: how the path's going while there's none, nothing while frames come
    private var status: String? {
        if feed.noPath { return ["No direct path to \(MachineNames.shared.name(feed.machine))", IrohPaths.home.problem, "trying again"].compactMap { $0 }.joined(separator: " · ") }
        if feed.path == nil { return feed.image == nil ? "Connecting to \(MachineNames.shared.name(feed.machine))…" : "Reconnecting…" }
        if feed.image == nil { return "Waiting for the first frame…" }
        return nil
    }

    private var visible: Bool { onScreen && windowShows && !hidden && scenePhase != .background }

    private func hint() {
        guard width > 0 else { return }
        feed.want(width: Int((width * scale).rounded()), visible: visible)
    }
}

extension EnvironmentValues {
    /// Its place in the layout is kept but hidden (the Mac's panels with another zoomed): out of sight.
    @Entry var paneHidden = false
}

#if os(macOS)
/// Whether the view's window is on screen and not covered (minimised, behind others, on another Space),
/// told when it changes.
private struct WindowShows: NSViewRepresentable {
    let changed: (Bool) -> Void

    func makeNSView(context: Context) -> Watcher { Watcher(changed) }
    func updateNSView(_ view: Watcher, context: Context) { view.changed = changed }

    final class Watcher: NSView {
        var changed: (Bool) -> Void
        private var watching: NSObjectProtocol?

        init(_ changed: @escaping (Bool) -> Void) {
            self.changed = changed
            super.init(frame: .zero)
        }

        required init?(coder: NSCoder) { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let watching { NotificationCenter.default.removeObserver(watching) }
            watching = nil
            guard let window else { return }
            watching = NotificationCenter.default.addObserver(forName: NSWindow.didChangeOcclusionStateNotification, object: window,
                                                              queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.tell() }
            }
            DispatchQueue.main.async { [weak self] in self?.tell() }       // not while SwiftUI is drawing
        }

        private func tell() { changed(window?.occlusionState.contains(.visible) ?? false) }

        deinit { if let watching { NotificationCenter.default.removeObserver(watching) } }
    }
}
#endif
