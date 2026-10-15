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

    func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
        view.player = player
        view.controlsStyle = .floating
        view.allowsPictureInPicturePlayback = true
        view.showsFullScreenToggleButton = true
        view.videoGravity = .resizeAspect
        return view
    }

    func updateNSView(_ view: AVPlayerView, context: Context) {
        if view.player !== player { view.player = player }
    }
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

/// How far into an image you've looked (MB-258): `scale` 1 fits it to its box; `offset` moves its
/// centre from the box's centre, in points.
struct ImageZoom: Equatable {
    var scale: CGFloat = 1
    var offset: CGSize = .zero

    static let most: CGFloat = 12

    /// The image fitted to the box, whole.
    static func fitted(aspect: CGFloat, in box: CGSize) -> CGSize {
        guard aspect > 0, box.width > 0, box.height > 0 else { return .zero }
        return box.width / box.height > aspect ? CGSize(width: box.height * aspect, height: box.height)
                                               : CGSize(width: box.width, height: box.width / aspect)
    }

    /// The scale that shows the image's pixels one to one on this screen.
    static func actualSize(pixels: CGFloat?, fit: CGSize, backing: CGFloat) -> CGFloat? {
        guard let pixels, pixels > 0, fit.width > 0 else { return nil }
        return pixels / backing / fit.width
    }

    /// Never smaller than the box, never so far over that the image leaves it.
    func clamped(fit: CGSize, box: CGSize) -> ImageZoom {
        let s = min(max(scale, 1), Self.most)
        let room = CGSize(width: max(0, (fit.width * s - box.width) / 2), height: max(0, (fit.height * s - box.height) / 2))
        return ImageZoom(scale: s, offset: CGSize(width: min(max(offset.width, -room.width), room.width),
                                                  height: min(max(offset.height, -room.height), room.height)))
    }

    /// Zoomed to `to`, keeping what's under `point` (from the box's centre) where it is.
    func zoomed(to: CGFloat, at point: CGSize, fit: CGSize, box: CGSize) -> ImageZoom {
        let s = min(max(to, 1), Self.most), k = s / scale
        return ImageZoom(scale: s, offset: CGSize(width: point.width - (point.width - offset.width) * k,
                                                  height: point.height - (point.height - offset.height) * k))
            .clamped(fit: fit, box: box)
    }

    /// Where a spot on the image (0…1 across and down) is in the box, from its top left.
    func place(_ spot: CGPoint, fit: CGSize, box: CGSize) -> CGPoint {
        CGPoint(x: box.width / 2 + offset.width + (spot.x - 0.5) * fit.width * scale,
                y: box.height / 2 + offset.height + (spot.y - 0.5) * fit.height * scale)
    }

    /// The spot on the image (0…1) at a point in the box, or nil off the image.
    func spot(at p: CGPoint, fit: CGSize, box: CGSize) -> CGPoint? {
        guard fit.width > 0, fit.height > 0 else { return nil }
        let x = (p.x - box.width / 2 - offset.width) / (fit.width * scale) + 0.5
        let y = (p.y - box.height / 2 - offset.height) / (fit.height * scale) + 0.5
        return (0...1).contains(x) && (0...1).contains(y) ? CGPoint(x: x, y: y) : nil
    }
}

/// An image to look into where it is (MB-258; James, thread 649 [3729]): it fits its box; pinch or
/// ⌘-scroll zooms around the pointer, dragging (or scrolling, once zoomed) pans, a double-click goes
/// between fit and 100%. Pinned notes stay on their spot at any zoom. Quick Look is a button now.
struct PinnedImage: View {
    let file: FileRef?
    var placeholder: FileRef? = nil
    var notes: [Note] = []
    var pinMode = false
    var pending: CGPoint?
    var onTap: (CGPoint) -> Void = { _ in }
    var onOpen: () -> Void = {}
    @State var zoom = ImageZoom()
    @GestureState private var pinch: CGFloat = 1
    @GestureState private var drag: CGSize = .zero

    private var backing: CGFloat { NSScreen.main?.backingScaleFactor ?? 2 }

    var body: some View {
        GeometryReader { geo in
            let box = geo.size, fit = ImageZoom.fitted(aspect: file?.aspect ?? 16 / 9, in: box)
            let now = ImageZoom(scale: zoom.scale * pinch,
                                offset: CGSize(width: zoom.offset.width + drag.width, height: zoom.offset.height + drag.height))
                .clamped(fit: fit, box: box)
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
                    zoom = ImageZoom(scale: zoom.scale, offset: CGSize(width: zoom.offset.width + v.translation.width,
                                                                        height: zoom.offset.height + v.translation.height))
                        .clamped(fit: fit, box: box)
                })
            .simultaneousGesture(MagnifyGesture()
                .updating($pinch) { v, state, _ in state = v.magnification }
                .onEnded { v in
                    let at = CGSize(width: v.startLocation.x - box.width / 2, height: v.startLocation.y - box.height / 2)
                    zoom = zoom.zoomed(to: zoom.scale * v.magnification, at: at, fit: fit, box: box)
                })
            .onTapGesture(count: 2) { p in
                withAnimation(.snappy(duration: 0.25)) {
                    if zoom.scale > 1.01 { zoom = ImageZoom() } else {
                        let one = ImageZoom.actualSize(pixels: file?.width.map { CGFloat($0) }, fit: fit, backing: backing) ?? 2
                        zoom = zoom.zoomed(to: one > 1.05 ? one : 2, at: CGSize(width: p.x - box.width / 2, height: p.y - box.height / 2),
                                           fit: fit, box: box)
                    }
                }
            }
            .onTapGesture { p in
                if pinMode, let spot = now.spot(at: p, fit: fit, box: box) { onTap(spot) }
            }
            .onContinuousHover { phase in
                if case .active = phase {
                    if pinMode { NSCursor.crosshair.set() } else if zoom.scale > 1 { NSCursor.openHand.set() } else { NSCursor.arrow.set() }
                } else { NSCursor.arrow.set() }
            }
            .overlay(ScrollCatcher { event, p in scroll(event, at: p, fit: fit, box: box) })
            .overlay(alignment: .bottomTrailing) { controls(fit: fit, box: box) }
            .overlay(alignment: .top) {
                if pinMode {
                    Text("Click the image to place a pin").font(.caption.weight(.semibold))
                        .padding(.horizontal, 10).padding(.vertical, 5)
                        .background(.ultraThinMaterial, in: Capsule()).padding(8)
                }
            }
        }
        .clipped()
        .background(Color(white: 0.08))
    }

    /// ⌘-scroll zooms at the pointer; once zoomed, scrolling pans. Unzoomed, the page scrolls as before.
    private func scroll(_ e: NSEvent, at p: CGPoint, fit: CGSize, box: CGSize) -> Bool {
        let dx = e.hasPreciseScrollingDeltas ? e.scrollingDeltaX : e.scrollingDeltaX * 12
        let dy = e.hasPreciseScrollingDeltas ? e.scrollingDeltaY : e.scrollingDeltaY * 12
        if e.modifierFlags.contains(.command) {
            zoom = zoom.zoomed(to: zoom.scale * exp(dy * 0.01), at: CGSize(width: p.x - box.width / 2, height: p.y - box.height / 2),
                               fit: fit, box: box)
            return true
        }
        guard zoom.scale > 1 else { return false }
        zoom = ImageZoom(scale: zoom.scale, offset: CGSize(width: zoom.offset.width + dx, height: zoom.offset.height + dy))
            .clamped(fit: fit, box: box)
        return true
    }

    /// Zoom out, how far in, zoom in, back to fit, and Quick Look.
    private func controls(fit: CGSize, box: CGSize) -> some View {
        let one = ImageZoom.actualSize(pixels: file?.width.map { CGFloat($0) }, fit: fit, backing: backing)
        let step = { (k: CGFloat) in withAnimation(.snappy(duration: 0.2)) { zoom = zoom.zoomed(to: zoom.scale * k, at: .zero, fit: fit, box: box) } }
        return HStack(spacing: 2) {
            Button { step(1 / 1.5) } label: { Image(systemName: "minus.magnifyingglass").frame(width: 26, height: 24) }
                .disabled(zoom.scale <= 1).help("Zoom out (⌘-scroll or pinch)")
            Button { withAnimation(.snappy(duration: 0.2)) { zoom = ImageZoom() } } label: {
                Text(zoom.scale <= 1.001 ? "Fit" : one.map { "\(Int((zoom.scale / $0 * 100).rounded()))%" } ?? "\(Int((zoom.scale * 100).rounded()))%")
                    .font(.caption.monospacedDigit().weight(.semibold)).frame(minWidth: 40, minHeight: 24)
            }
            .help("Fit the image (double-click goes between fit and 100%)")
            Button { step(1.5) } label: { Image(systemName: "plus.magnifyingglass").frame(width: 26, height: 24) }
                .disabled(zoom.scale >= ImageZoom.most).help("Zoom in")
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

/// The trackpad over a view, for SwiftUI, which has no scroll gesture on the Mac: `handle` gets each
/// scroll (and where, from the top left) and says whether it took it; one it doesn't goes on as before.
/// The view itself takes no clicks.
struct ScrollCatcher: NSViewRepresentable {
    var handle: (NSEvent, CGPoint) -> Bool

    func makeNSView(context: Context) -> CatcherView { CatcherView() }
    func updateNSView(_ view: CatcherView, context: Context) { view.handle = handle }

    final class CatcherView: NSView {
        var handle: ((NSEvent, CGPoint) -> Bool)?
        private var monitor: Any?

        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { [weak self] event in
                guard let self, event.window === self.window, let handle = self.handle else { return event }
                let p = self.convert(event.locationInWindow, from: nil)
                return self.bounds.contains(p) && handle(event, p) ? nil : event
            }
        }

        deinit { if let monitor { NSEvent.removeMonitor(monitor) } }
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
        let view = WKWebView(frame: .zero, configuration: config)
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
        } catch { self.error = error.localizedDescription }
    }
}

// MARK: - documents

struct DocumentViewer: View {
    @Environment(AppModel.self) private var model
    let file: FileRef
    @State private var text: String?
    @State private var pdf: PDFDocument?
    @State private var error: String?

    var body: some View {
        Group {
            if let pdf {
                PDFKitView(document: pdf).frame(height: 640).clipShape(RoundedRectangle(cornerRadius: 10))
            } else if let text {
                ScrollView {
                    if file.fileExtension == "md", let md = try? AttributedString(
                        markdown: text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) {
                        Text(md).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                    } else {
                        Text(text).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .frame(maxHeight: 640)
                .padding(12)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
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
            } catch { self.error = error.localizedDescription }
        }
    }
}

struct PDFKitView: NSViewRepresentable {
    let document: PDFDocument

    func makeNSView(context: Context) -> PDFView {
        let view = PDFView()
        view.autoScales = true
        view.document = document
        return view
    }

    func updateNSView(_ view: PDFView, context: Context) {
        if view.document !== document { view.document = document }
    }
}
