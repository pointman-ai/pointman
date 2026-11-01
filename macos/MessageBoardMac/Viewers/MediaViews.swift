import AVKit
import PDFKit
import QuickLook
import SceneKit
import SwiftUI
import WebKit

// The Mac's copies of ios/MessageBoard/Viewers/MediaViews.swift: AppKit views where the
// phone uses UIKit ones, Quick Look where the phone has its own zoom and AR views.

// MARK: - video

struct VideoView: NSViewRepresentable {
    let player: AVPlayer
    /// the page it's on has scrolled it part-way out of sight: a scroll goes on scrolling the page
    var pageScrolled = false

    func makeNSView(context: Context) -> ZoomingPlayerView {
        let view = ZoomingPlayerView()
        view.player = player
        view.controlsStyle = .floating
        view.allowsPictureInPicturePlayback = true
        view.showsFullScreenToggleButton = true
        view.videoGravity = .resizeAspect
        return view
    }

    func updateNSView(_ view: ZoomingPlayerView, context: Context) {
        if view.player !== player { view.player = player }
        view.pageScrolled = pageScrolled
        view.keysHere = context.environment.panelFocused
    }
}

/// A video that zooms into its frame, playing or paused, as an image does (PinnedImage; James, thread 649 [11158]): a
/// scroll or a pinch zooms at the pointer, a drag on the picture pans once zoomed and a double-click there fits it
/// again, ⌘0 ⌘+ ⌘− while the file has the focus. AVKit's own player and controls, its picture drawn bigger by the
/// AVPlayerLayer it's drawn in (found in its layers; with none there it doesn't zoom).
final class ZoomingPlayerView: AVPlayerView, ZoomsWithKeys {
    var pageScrolled = false
    var keysHere = true
    private(set) var used = ProcessInfo.processInfo.systemUptime
    private(set) var zoom = ImageZoom()
    private var latch = ScrollLatch()
    private let events = MediaEvents()
    /// where a drag that pans was last, from the top left
    private var dragging: CGPoint?
    private weak var picture: AVPlayerLayer?

    var zoomView: NSView { self }
    private var fit: CGSize { videoBounds.size }
    private var box: CGSize { bounds.size }
    private var canZoom: Bool { pictureLayer() != nil && fit.width > 0 && fit.height > 0 }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil {
            MediaZoom.add(self)
            used = ProcessInfo.processInfo.systemUptime
        }
        events.watch(self, [.scrollWheel, .magnify, .leftMouseDown, .leftMouseDragged, .leftMouseUp]) { [weak self] e in
            guard let self else { return e }
            return self.take(e)                         // nil: taken (`self?.take(e) ?? e` gave it back)
        }
    }

    override func layout() {
        super.layout()
        set(zoom)                                       // a new size: still over the box, and drawn so
    }

    func zoomKey(_ by: Int) {
        used = ProcessInfo.processInfo.systemUptime
        if canZoom { set(zoom.stepped(by, fit: fit, box: box)) }
    }

    private func take(_ e: NSEvent) -> NSEvent? {
        let p = topLeft(e), over = shows(e)
        switch e.type {
        case .scrollWheel:
            let d = e.scrollPoints
            let use = latch.take(e, over: over) {
                guard canZoom else { return .pass }
                return ScrollUse.overMedia(dx: d.width, dy: d.height, modifiers: e.modifierFlags, zoomedIn: zoom.scale > 1.001,
                                           pageScrolled: pageScrolled)
            }
            switch use {
            case .pass: return e
            case .zoom: if e.momentumPhase.isEmpty { set(zoom.zoomed(to: zoom.scale * ImageZoom.scrolled(d.height), at: fromCentre(p), fit: fit, box: box)) }
            case .pan:
                let k = pointsPerWindowPoint
                set(zoom.panned(CGSize(width: d.width * k, height: d.height * k), fit: fit, box: box))
            }
        case .magnify:
            guard over, canZoom else { return e }
            set(zoom.zoomed(to: zoom.scale * (1 + e.magnification), at: fromCentre(p), fit: fit, box: box))
        case .leftMouseDown:
            // zoomed in, a press on the picture (not its controls) pans, and a double-click fits it again; at fit
            // they're AVKit's, as before
            guard over, zoom.scale > 1.001, onPicture(e) else { return e }
            if e.clickCount >= 2 { set(ImageZoom()) }
            dragging = p                                // its mouseUp is ours too
        case .leftMouseDragged:
            guard let from = dragging else { return e }
            set(zoom.panned(CGSize(width: p.x - from.x, height: p.y - from.y), fit: fit, box: box))
            dragging = p
        case .leftMouseUp:
            guard dragging != nil else { return e }
            dragging = nil
        default: return e
        }
        used = ProcessInfo.processInfo.systemUptime
        return nil
    }

    private func fromCentre(_ p: CGPoint) -> CGSize { CGSize(width: p.x - box.width / 2, height: p.y - box.height / 2) }

    /// Kept over the box and drawn: the picture's layer scaled and moved, cut to the player, its frame analysis (Live
    /// Text over a paused frame, which would sit where the frame was) off while zoomed in.
    private func set(_ new: ImageZoom) {
        zoom = fit.width > 0 ? new.clamped(fit: fit, box: box) : ImageZoom()
        guard let layer = pictureLayer() else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        layer.masksToBounds = true
        layer.sublayerTransform = CATransform3DMakeAffineTransform(
            zoom.transform(bounds: layer.bounds, anchor: layer.anchorPoint, flipped: layer.contentsAreFlipped()))
        CATransaction.commit()
        let zoomedIn = zoom.scale > 1.001
        if allowsVideoFrameAnalysis == zoomedIn { allowsVideoFrameAnalysis = !zoomedIn }
    }

    /// The layer AVKit draws the picture in.
    private func pictureLayer() -> AVPlayerLayer? {
        if let picture { return picture }
        func find(_ l: CALayer) -> AVPlayerLayer? { (l as? AVPlayerLayer) ?? l.sublayers?.lazy.compactMap(find).first }
        picture = layer.flatMap(find)
        return picture
    }

    /// The press is on the picture, not on the controls over it: what's under it is the picture's view or holds it. Asked
    /// of the player's own views, by AppKit's sums: the window's hit test goes through SwiftUI's hosts, which find the
    /// point elsewhere while the app is zoomed (ZoomHost), and at 150% a double-click on the zoomed picture in a panel
    /// didn't fit it.
    private func onPicture(_ e: NSEvent) -> Bool {
        guard let host = pictureLayer()?.superlayer,
              let view = allViews(self).first(where: { $0.layer === host }),
              let outer = superview, let hit = hitTest(outer.convert(e.locationInWindow, from: nil)) else { return false }
        return hit.isDescendant(of: view) || (view.isDescendant(of: hit) && hit.isDescendant(of: self))
    }

    private func allViews(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(allViews) }
}

// MARK: - audio

struct AudioScrubber: View {
    @Bindable var player: PlayerModel
    let waveform: FileRef?
    var marks: [Double] = []

    var body: some View {
        VStack(spacing: 10) {
            GeometryReader { geo in
                let frac = player.duration > 0 ? min(1, player.time / player.duration) : 0
                ZStack(alignment: .leading) {
                    if waveform == nil {          // a sound shared as it is has no waveform made: a plain bar
                        Capsule().fill(.white.opacity(0.2)).frame(height: 6).frame(maxHeight: .infinity)
                        Capsule().fill(Color.accentColor.opacity(0.7)).frame(width: geo.size.width * frac, height: 6)
                            .frame(maxHeight: .infinity)
                    } else {
                        RemoteImage(file: waveform, maxPixel: 1920, contentMode: .fit)
                            .opacity(0.35)
                        RemoteImage(file: waveform, maxPixel: 1920, contentMode: .fit)
                            .mask(alignment: .leading) { Rectangle().frame(width: geo.size.width * frac) }
                    }
                    ForEach(Array(marks.enumerated()), id: \.offset) { _, t in
                        if player.duration > 0 {
                            Capsule().fill(Color.yellow).frame(width: 3, height: 14)
                                .offset(x: geo.size.width * t / player.duration - 1.5, y: -geo.size.height / 2 + 7)
                        }
                    }
                    Rectangle().fill(Color.accentColor).frame(width: 2)
                        .offset(x: geo.size.width * frac - 1)
                }
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 0).onChanged { g in
                    guard player.duration > 0 else { return }
                    player.seek(max(0, min(1, g.location.x / geo.size.width)) * player.duration)
                })
            }
            .frame(height: 120)
            HStack {
                Text(Fmt.timecode(player.time)).font(.caption.monospacedDigit())
                Spacer()
                Button { player.seek(max(0, player.time - 5)) } label: { Image(systemName: "gobackward.5") }
                Button { player.toggle() } label: {
                    Image(systemName: player.isPlaying ? "pause.circle.fill" : "play.circle.fill").font(.system(size: 36))
                }
                Button { player.seek(min(player.duration, player.time + 5)) } label: { Image(systemName: "goforward.5") }
                Spacer()
                Text(Fmt.timecode(player.duration)).font(.caption.monospacedDigit())
            }
            .buttonStyle(.plain).clickable()
            .font(.title3)
        }
        .padding()
        .background(Color(white: 0.08), in: RoundedRectangle(cornerRadius: 12))
        .environment(\.colorScheme, .dark)
    }
}

// MARK: - images with pins

/// An image to look into where it is (MB-258; James, thread 649 [3729], [11158]): it fits its box; a scroll or a pinch
/// zooms around the pointer, dragging (or ⌥-scrolling) pans once zoomed, a double-click goes back to fit (or from fit to
/// 100%; in pin mode it places the pin only), and ⌘0 ⌘+ ⌘− are its while the file has the focus. A scroll that can't zoom (out, at fit) or that starts with
/// the page around it scrolled scrolls the page (ScrollUse.overMedia). Pinned notes stay on their spot at any zoom.
struct PinnedImage: View {
    let file: FileRef?
    var placeholder: FileRef? = nil
    var notes: [Note] = []
    var pinMode = false
    var pending: CGPoint?
    /// the page it's on has scrolled it part-way out of sight: a scroll goes on scrolling the page
    var pageScrolled = false
    var onTap: (CGPoint) -> Void = { _ in }
    var onOpen: () -> Void = {}
    @State var zoom = ImageZoom()
    @GestureState private var drag: CGSize = .zero
    /// where the zoom controls are, from the top left: a double-click on them isn't the image's
    @State private var controlsFrame: CGRect = .zero

    private var backing: CGFloat { NSScreen.main?.backingScaleFactor ?? 2 }

    var body: some View {
        GeometryReader { geo in
            let box = geo.size, fit = ImageZoom.fitted(aspect: file?.aspect ?? 16 / 9, in: box)
            let now = zoom.panned(drag, fit: fit, box: box)
            ZStack {
                // the full file once zoomed in; the screen-sized one (or what's cached) until it's here
                RemoteImage(file: file, maxPixel: now.scale > 1.05 ? nil : AssetDetailView.imagePixels, contentMode: .fit,
                            placeholder: placeholder)
                    .frame(width: fit.width, height: fit.height)
                    .scaleEffect(now.scale)
                    .offset(now.offset)
                ForEach(Array(notes.filter { $0.x != nil && $0.y != nil }.enumerated()), id: \.element.id) { i, note in
                    pin("\(i + 1)", resolved: note.resolved)
                        .position(now.place(CGPoint(x: note.x ?? 0, y: note.y ?? 0), fit: fit, box: box))
                        .help(note.body)
                }
                if let p = pending { pin("+", resolved: false).position(now.place(p, fit: fit, box: box)) }
            }
            .frame(width: box.width, height: box.height)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 3)
                .updating($drag) { v, state, _ in if zoom.scale > 1 { state = v.translation } }
                .onEnded { v in
                    guard zoom.scale > 1 else { return }
                    zoom = zoom.panned(v.translation, fit: fit, box: box)
                })
            .onTapGesture { p in
                if pinMode, let spot = now.spot(at: p, fit: fit, box: box) { onTap(spot) }
            }
            .onContinuousHover { phase in
                if case .active = phase {
                    if pinMode { NSCursor.crosshair.set() } else if zoom.scale > 1 { NSCursor.openHand.set() } else { NSCursor.arrow.set() }
                } else { NSCursor.arrow.set() }
            }
            .overlay(MediaCatcher(
                decide: { dx, dy, keys in
                    ScrollUse.overMedia(dx: dx, dy: dy, modifiers: keys, zoomedIn: zoom.scale > 1.001, pageScrolled: pageScrolled)
                },
                zoom: { by, p in
                    zoom = zoom.zoomed(to: zoom.scale * by, at: CGSize(width: p.x - box.width / 2, height: p.y - box.height / 2),
                                       fit: fit, box: box)
                },
                pan: { by in zoom = zoom.panned(by, fit: fit, box: box) },
                key: { by in withAnimation(.snappy(duration: 0.2)) { zoom = zoom.stepped(by, fit: fit, box: box) } },
                // in pin mode a click is for a pin: a double-click places it and doesn't zoom too
                doubleClick: pinMode ? nil : { p in doubleClicked(at: p, fit: fit, box: box) },
                controls: controlsFrame))
            .overlay(alignment: .bottomTrailing) {
                controls(fit: fit, box: box)
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .named("pinned")) } action: { controlsFrame = $0 }
            }
            .overlay(alignment: .top) {
                if pinMode {
                    Text("Click the image to place a pin").font(.caption.weight(.semibold))
                        .padding(.horizontal, 10).padding(.vertical, 5)
                        .background(.ultraThinMaterial, in: Capsule()).padding(8)
                }
            }
            .coordinateSpace(.named("pinned"))             // the catcher's: its top left is the box's
        }
        .clipped()
        .background(Color(white: 0.08))
    }

    /// A double-click: zoomed in, back to fit; at fit, 100% (or twice fit) about the point, from the top left.
    private func doubleClicked(at p: CGPoint, fit: CGSize, box: CGSize) {
        withAnimation(.snappy(duration: 0.25)) {
            if zoom.scale > 1.01 { zoom = ImageZoom() } else {
                let one = ImageZoom.actualSize(pixels: file?.width.map { CGFloat($0) }, fit: fit, backing: backing) ?? 2
                zoom = zoom.zoomed(to: one > 1.05 ? one : 2, at: CGSize(width: p.x - box.width / 2, height: p.y - box.height / 2),
                                   fit: fit, box: box)
            }
        }
    }

    /// Zoom out, how far in, zoom in, back to fit, and Quick Look.
    private func controls(fit: CGSize, box: CGSize) -> some View {
        let one = ImageZoom.actualSize(pixels: file?.width.map { CGFloat($0) }, fit: fit, backing: backing)
        let step = { (by: Int) in withAnimation(.snappy(duration: 0.2)) { zoom = zoom.stepped(by, fit: fit, box: box) } }
        return HStack(spacing: 2) {
            Button { step(-1) } label: { Image(systemName: "minus.magnifyingglass").frame(width: 26, height: 24) }
                .disabled(zoom.scale <= 1).help("Zoom out (scroll or pinch, ⌘−)")
            Button { step(0) } label: {
                Text(zoom.scale <= 1.001 ? "Fit" : one.map { "\(Int((zoom.scale / $0 * 100).rounded()))%" } ?? "\(Int((zoom.scale * 100).rounded()))%")
                    .font(.caption.monospacedDigit().weight(.semibold)).frame(minWidth: 40, minHeight: 24)
            }
            .help("Fit the image (⌘0; double-click goes between fit and 100%)")
            Button { step(1) } label: { Image(systemName: "plus.magnifyingglass").frame(width: 26, height: 24) }
                .disabled(zoom.scale >= ImageZoom.most).help("Zoom in (scroll or pinch, ⌘+)")
            Divider().frame(height: 16).padding(.horizontal, 2)
            Button(action: onOpen) { Image(systemName: "eye").frame(width: 26, height: 24) }
                .help("Open in Quick Look").accessibilityLabel("Quick Look")
        }
        .buttonStyle(.plain).clickable()
        .padding(.horizontal, 6).padding(.vertical, 3)
        .background(.regularMaterial, in: Capsule())
        .padding(10)
    }

    private func pin(_ label: String, resolved: Bool) -> some View {
        Text(label).font(.caption2.weight(.bold)).foregroundStyle(Tone.ink)
            .frame(width: 22, height: 22)
            .background(resolved ? Tone.done : Tone.new, in: Circle())
            .overlay(Circle().stroke(.white, lineWidth: 2))
            .shadow(radius: 2)
    }
}

/// The trackpad and the wheel over a file's media, for SwiftUI, which has no scroll gesture on the Mac (MediaEvents):
/// each scroll gesture that starts over it zooms at the pointer, pans, or goes on as before, as `decide` says at its
/// first move (ScrollLatch), and a pinch over it zooms at the pointer. The zoom keys reach it through MediaZoom while
/// it's in the focused panel. A double-click over it (not on `controls`) is `doubleClick`'s, read from the app's queue
/// as the video player reads its own: zoomed, SwiftUI's double tap never fitted the image (MB-737), since in a window
/// that isn't in front AppKit sends the held-back presses again at the place ZoomedClicks moved them to, so the host saw
/// down, up, down, down, up, down, up. The view itself takes no clicks.
struct MediaCatcher: NSViewRepresentable {
    /// a gesture's first move (in points, a wheel's click 12) and its keys: what it does
    var decide: (_ dx: CGFloat, _ dy: CGFloat, _ keys: NSEvent.ModifierFlags) -> ScrollUse
    /// zoom by this much about this point, from the view's top left
    var zoom: (_ by: CGFloat, _ at: CGPoint) -> Void
    /// move the media this far, in the view's points
    var pan: (_ by: CGSize) -> Void = { _ in }
    /// a zoom key: in (1), out (-1) or fit (0)
    var key: (_ by: Int) -> Void
    /// a double-click at this point, from the view's top left; nil: double-clicks go on as before
    var doubleClick: ((_ at: CGPoint) -> Void)? = nil
    /// where, from the view's top left, a double-click isn't the media's (its zoom controls)
    var controls: CGRect = .zero

    func makeNSView(context: Context) -> CatcherView { CatcherView() }

    func updateNSView(_ view: CatcherView, context: Context) {
        view.decide = decide
        view.zoom = zoom
        view.pan = pan
        view.key = key
        view.doubleClick = doubleClick
        view.controls = controls
        view.keysHere = context.environment.panelFocused
    }

    final class CatcherView: NSView, ZoomsWithKeys {
        var decide: ((CGFloat, CGFloat, NSEvent.ModifierFlags) -> ScrollUse)?
        var zoom: ((CGFloat, CGPoint) -> Void)?
        var pan: ((CGSize) -> Void)?
        var key: ((Int) -> Void)?
        var doubleClick: ((CGPoint) -> Void)?
        var controls: CGRect = .zero
        var keysHere = true
        private(set) var used = ProcessInfo.processInfo.systemUptime
        private var latch = ScrollLatch()
        private let events = MediaEvents()
        /// a double-click's second press was taken: its drags and release are ours too
        private var clicking = false

        var zoomView: NSView { self }
        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window != nil {
                MediaZoom.add(self)
                used = ProcessInfo.processInfo.systemUptime
            }
            events.watch(self, [.scrollWheel, .magnify, .leftMouseDown, .leftMouseDragged, .leftMouseUp]) { [weak self] e in
                guard let self else { return e }
                return self.take(e)                     // nil: taken (`self?.take(e) ?? e` gave it back)
            }
        }

        func zoomKey(_ by: Int) {
            used = ProcessInfo.processInfo.systemUptime
            key?(by)
        }

        private func take(_ e: NSEvent) -> NSEvent? {
            let p = topLeft(e), over = shows(e)
            switch e.type {
            case .magnify:
                guard over else { return e }
                used = ProcessInfo.processInfo.systemUptime
                zoom?(1 + e.magnification, p)
                return nil
            case .leftMouseDown:
                // the first press and its release go on to SwiftUI (a pin's tap, a drag that pans)
                clicking = false
                guard e.clickCount >= 2, over, !controls.contains(p), let doubleClick else { return e }
                clicking = true
                used = ProcessInfo.processInfo.systemUptime
                doubleClick(p)
                return nil
            case .leftMouseDragged:
                return clicking ? nil : e
            case .leftMouseUp:
                guard clicking else { return e }
                clicking = false
                return nil
            default: break
            }
            let d = e.scrollPoints
            switch latch.take(e, over: over, decide: { decide?(d.width, d.height, e.modifierFlags) ?? .pass }) {
            case .pass: return e
            case .zoom: if e.momentumPhase.isEmpty { zoom?(ImageZoom.scrolled(d.height), p) }    // a zoom doesn't coast
            case .pan:
                let k = pointsPerWindowPoint
                pan?(CGSize(width: d.width * k, height: d.height * k))
            }
            used = ProcessInfo.processInfo.systemUptime
            return nil
        }
    }
}

// MARK: - compare two versions

struct CompareItem: Identifiable {
    let before: FileRef
    let after: FileRef
    let beforeLabel: String
    let afterLabel: String
    var id: String { before.sha256 + after.sha256 }
}

/// Drag the divider to compare two versions.
struct CompareView: View {
    let item: CompareItem
    @Environment(\.dismiss) private var dismiss
    @State private var split: CGFloat = 0.5

    var body: some View {
        VStack(spacing: 0) {
            GeometryReader { geo in
                ZStack {
                    RemoteImage(file: item.before, maxPixel: 2560, contentMode: .fit)
                    RemoteImage(file: item.after, maxPixel: 2560, contentMode: .fit)
                        .mask(alignment: .leading) { Rectangle().frame(width: geo.size.width * split) }
                    Rectangle().fill(.white).frame(width: 2)
                        .position(x: geo.size.width * split, y: geo.size.height / 2)
                    Circle().fill(.white).frame(width: 30, height: 30)
                        .overlay(Image(systemName: "arrow.left.and.right").font(.caption.bold()).foregroundStyle(.black))
                        .position(x: geo.size.width * split, y: geo.size.height / 2)
                }
                .contentShape(Rectangle())
                .gesture(DragGesture(minimumDistance: 0).onChanged { g in
                    split = max(0, min(1, g.location.x / geo.size.width))
                })
                .onContinuousHover { phase in
                    if case .active = phase { NSCursor.resizeLeftRight.set() } else { NSCursor.arrow.set() }
                }
            }
            .background(Color.black)
            HStack {
                Text(item.afterLabel).fontWeight(.semibold)
                Spacer()
                Text("Drag to compare").foregroundStyle(.secondary)
                Spacer()
                Text(item.beforeLabel).fontWeight(.semibold)
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction).padding(.leading, 12)
            }
            .padding(12)
        }
        .frame(minWidth: 800, minHeight: 560)
    }
}

// MARK: - web pages

struct WebPage: NSViewRepresentable {
    let url: URL

    func makeNSView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration.board()
        config.mediaTypesRequiringUserActionForPlayback = []
        let view = ZoomingWebView(frame: .zero, configuration: config)
        view.navigationDelegate = context.coordinator
        view.allowsBackForwardNavigationGestures = true
        view.allowsMagnification = true
        view.load(URLRequest(url: url))
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        if view.url?.path != url.path { view.load(URLRequest(url: url)) }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    /// a new tab's link opens here, before WebKit's new window can stop the app (PageLinks)
    final class Coordinator: NSObject, WKNavigationDelegate {
        func webView(_ web: WKWebView, decidePolicyFor action: WKNavigationAction,
                     decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
            PageLinks.decide(action, in: web, decisionHandler)
        }
    }
}

/// A page that ⌘-scroll magnifies at the pointer, from 100% to 12 times, as a pinch does (James, thread 649 [11158]);
/// a scroll scrolls it, and ⌘0 ⌘+ ⌘− are its page zoom while it has the focus (MacActions).
final class ZoomingWebView: WKWebView {
    private var latch = ScrollLatch()
    private let events = MediaEvents()

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        events.watch(self, .scrollWheel) { [weak self] e in
            guard let self else { return e }
            return self.take(e)                         // nil: taken (`self?.take(e) ?? e` gave it back)
        }
    }

    private func take(_ e: NSEvent) -> NSEvent? {
        let p = convert(e.locationInWindow, from: nil)
        guard latch.take(e, over: bounds.contains(p), decide: { ScrollUse.overDocument(modifiers: e.modifierFlags) }) == .zoom else { return e }
        if e.momentumPhase.isEmpty {
            setMagnification(min(max(magnification * ImageZoom.scrolled(e.scrollPoints.height), 1), ImageZoom.most), centeredAt: p)
        }
        return nil
    }
}

// MARK: - 3D

struct ModelViewer: View {
    @Environment(AppModel.self) private var model
    let usdz: FileRef?
    let preview: FileRef?
    @State private var scene: SCNScene?
    @State private var camera: SCNNode?
    @State private var loading = false
    @State private var quickLook: URL?
    @State private var error: String?

    var body: some View {
        VStack(spacing: 10) {
            ZStack {
                if let scene {
                    SceneView(scene: scene, pointOfView: camera, options: [.allowsCameraControl, .autoenablesDefaultLighting])
                        .background(Color(white: 0.12))
                } else {
                    RemoteImage(file: preview, maxPixel: AssetDetailView.imagePixels, contentMode: .fit).background(Color(white: 0.12))
                }
                if loading { MarkLoader(scheme: .dark) }
            }
            .aspectRatio(16 / 9, contentMode: .fit)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            if let usdz {
                HStack {
                    Button {
                        Task { await loadScene(usdz) }
                    } label: { Label(scene == nil ? "Rotate in 3D" : "Reload", systemImage: "rotate.3d") }
                    Button {
                        Task { quickLook = try? await download(usdz) }
                    } label: { Label("Quick Look", systemImage: "eye") }
                }
            } else {
                Text("No USDZ for this version (see the preview render).").font(.caption).foregroundStyle(.secondary)
            }
            if let error { Text(error).font(.caption).foregroundStyle(Tone.needsYou) }
        }
        .quickLookPreview($quickLook)
    }

    /// A camera looking at the whole model from a three-quarter view, on a dark background.
    static func frame(_ scene: SCNScene) -> SCNNode {
        scene.background.contents = NSColor(white: 0.12, alpha: 1)
        let (center, r) = scene.rootNode.boundingSphere
        let radius = max(Float(r), 0.01)
        let node = SCNNode()
        let cam = SCNCamera()
        cam.zNear = Double(radius) * 0.01
        cam.zFar = Double(radius) * 100
        cam.fieldOfView = 40
        node.camera = cam
        let dir = simd_normalize(SIMD3<Float>(1, 0.6, 1.3))
        let c = SIMD3<Float>(Float(center.x), Float(center.y), Float(center.z))
        node.simdPosition = c + dir * radius * 3.0
        node.simdLook(at: c)
        scene.rootNode.addChildNode(node)
        return node
    }

    private func download(_ file: FileRef) async throws -> URL {
        guard let api = model.api else { throw APIError.notPaired }
        return try await MediaCache.shared.download(file, from: api.media(file))
    }

    private func loadScene(_ file: FileRef) async {
        loading = true
        defer { loading = false }
        do {
            let url = try await download(file)
            let loaded = try SCNScene(url: url, options: [.checkConsistency: false])
            camera = ModelViewer.frame(loaded)
            scene = loaded
            error = nil
        } catch { self.error = LoadFailure(error).message }
    }
}

// MARK: - documents

/// A PDF or a text file. Each scrolls as it did; ⌘-scroll and a pinch zoom it (a PDF at the pointer, a text's letters),
/// from fit to 12 times, as ⌘0 ⌘+ ⌘− do while the file has the focus (James, thread 649 [11158]).
struct DocumentViewer: View {
    @Environment(AppModel.self) private var model
    let file: FileRef
    @State private var text: String?
    @State private var pdf: PDFDocument?
    @State private var error: String?
    /// how much bigger a text's letters are than the system's
    @State private var textZoom: CGFloat = 1

    var body: some View {
        Group {
            if let pdf {
                PDFKitView(document: pdf).frame(height: 640).clipShape(RoundedRectangle(cornerRadius: 10))
            } else if let text {
                ScrollView {
                    if file.fileExtension == "md", let md = try? AttributedString(
                        markdown: text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) {
                        Text(md).font(.system(size: Self.size(.body) * textZoom))
                            .frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                    } else {
                        Text(text).font(.system(size: Self.size(.callout) * textZoom, design: .monospaced)).textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .frame(maxHeight: 640)
                .padding(12)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
                .overlay(MediaCatcher(decide: { _, _, keys in ScrollUse.overDocument(modifiers: keys) },
                                      zoom: { by, _ in textZoom = Self.clamped(textZoom * by) },
                                      key: { by in textZoom = by == 0 ? 1 : Self.clamped(textZoom * (by > 0 ? 1.5 : 1 / 1.5)) }))
            } else if let error {
                Text(error).foregroundStyle(Tone.needsYou)
            } else {
                MarkLoader().frame(height: 200)
            }
        }
        .task(id: file.sha256) {
            guard let api = model.api else { return }
            do {
                let url = try await MediaCache.shared.download(file, from: api.media(file))
                if file.fileExtension == "pdf" { pdf = PDFDocument(url: url) } else {
                    text = try String(contentsOf: url, encoding: .utf8)
                }
            } catch { self.error = LoadFailure(error).message }
        }
    }

    private static func size(_ style: NSFont.TextStyle) -> CGFloat { NSFont.preferredFont(forTextStyle: style).pointSize }
    private static func clamped(_ zoom: CGFloat) -> CGFloat { min(max(zoom, 1), ImageZoom.most) }
}

struct PDFKitView: NSViewRepresentable {
    let document: PDFDocument

    func makeNSView(context: Context) -> ZoomingPDFView {
        let view = ZoomingPDFView()
        view.autoScales = true
        view.document = document
        return view
    }

    func updateNSView(_ view: ZoomingPDFView, context: Context) {
        if view.document !== document { view.document = document }
        view.keysHere = context.environment.panelFocused
    }
}

/// A PDF that ⌘-scroll zooms at the pointer, from fit (its pages across) to 12 times that, as its pinch does; a scroll
/// scrolls its pages, and ⌘0 fits it again.
final class ZoomingPDFView: PDFView, ZoomsWithKeys {
    var keysHere = true
    private(set) var used = ProcessInfo.processInfo.systemUptime
    private var latch = ScrollLatch()
    private let events = MediaEvents()

    var zoomView: NSView { self }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil {
            MediaZoom.add(self)
            used = ProcessInfo.processInfo.systemUptime
        }
        events.watch(self, .scrollWheel) { [weak self] e in
            guard let self else { return e }
            return self.take(e)                         // nil: taken (`self?.take(e) ?? e` gave it back)
        }
    }

    override func layout() {
        super.layout()
        bound()
    }

    func zoomKey(_ by: Int) {
        used = ProcessInfo.processInfo.systemUptime
        if by == 0 { autoScales = true } else { zoom(to: scaleFactor * (by > 0 ? 1.5 : 1 / 1.5), at: nil) }
    }

    /// Fit at the least, 12 times it at the most, the pinch's too.
    private func bound() {
        let fit = scaleFactorForSizeToFit
        guard fit > 0 else { return }
        if minScaleFactor != fit { minScaleFactor = fit }
        if maxScaleFactor != fit * ImageZoom.most { maxScaleFactor = fit * ImageZoom.most }
    }

    private func take(_ e: NSEvent) -> NSEvent? {
        let p = convert(e.locationInWindow, from: nil)
        guard latch.take(e, over: bounds.contains(p), decide: { ScrollUse.overDocument(modifiers: e.modifierFlags) }) == .zoom else { return e }
        used = ProcessInfo.processInfo.systemUptime
        if e.momentumPhase.isEmpty { zoom(to: scaleFactor * ImageZoom.scrolled(e.scrollPoints.height), at: p) }
        return nil
    }

    /// Zoomed to `to`, what's under `point` (or the middle) kept there.
    private func zoom(to: CGFloat, at point: CGPoint?) {
        bound()
        let at = point ?? CGPoint(x: bounds.midX, y: bounds.midY)
        let s = min(max(to, minScaleFactor), maxScaleFactor)
        guard let page = page(for: at, nearest: true), let clip = documentView?.enclosingScrollView?.contentView else {
            scaleFactor = s
            return
        }
        let spot = convert(at, to: page)
        scaleFactor = s
        layoutDocumentView()
        let was = clip.convert(at, from: self), now = clip.convert(convert(spot, from: page), from: self)
        clip.scroll(to: clip.constrainBoundsRect(clip.bounds.offsetBy(dx: now.x - was.x, dy: now.y - was.y)).origin)
        clip.enclosingScrollView?.reflectScrolledClipView(clip)
    }
}
