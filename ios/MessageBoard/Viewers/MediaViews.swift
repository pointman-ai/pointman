import AVKit
import PDFKit
import QuickLook
import SceneKit
import SwiftUI
import WebKit

// MARK: - video

struct VideoView: UIViewControllerRepresentable {
    let player: AVPlayer

    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let vc = AVPlayerViewController()
        vc.player = player
        vc.allowsPictureInPicturePlayback = true
        vc.canStartPictureInPictureAutomaticallyFromInline = true
        vc.videoGravity = .resizeAspect
        return vc
    }

    func updateUIViewController(_ vc: AVPlayerViewController, context: Context) {
        if vc.player !== player { vc.player = player }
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
                        RemoteImage(file: waveform, maxPixel: 1600, contentMode: .fit)
                            .opacity(0.35)
                        RemoteImage(file: waveform, maxPixel: 1600, contentMode: .fit)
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
            .frame(height: 110)
            HStack {
                Text(Fmt.timecode(player.time)).font(.mono(.caption))
                Spacer()
                Button { player.seek(max(0, player.time - 5)) } label: { Image(systemName: "gobackward.5") }
                Button { player.toggle() } label: {
                    Image(systemName: player.isPlaying ? "pause.circle.fill" : "play.circle.fill").font(.system(size: 44))
                }
                Button { player.seek(min(player.duration, player.time + 5)) } label: { Image(systemName: "goforward.5") }
                Spacer()
                Text(Fmt.timecode(player.duration)).font(.mono(.caption))
            }
            .foregroundStyle(.primary)
        }
        .padding()
        .background(Color(white: 0.08), in: RoundedRectangle(cornerRadius: 14))
        .environment(\.colorScheme, .dark)
    }
}

// MARK: - images with pins

struct PinnedImage: View {
    let file: FileRef?
    var placeholder: FileRef? = nil
    var notes: [Note] = []
    var pinMode = false
    var pending: CGPoint?
    var onTap: (CGPoint) -> Void = { _ in }
    var onOpen: () -> Void = {}

    var body: some View {
        let aspect = file?.aspect ?? 16 / 9
        RemoteImage(file: file, maxPixel: AssetDetailView.imagePixels, contentMode: .fit, placeholder: placeholder)
            .aspectRatio(aspect, contentMode: .fit)
            .overlay {
                GeometryReader { geo in
                    ZStack {
                        ForEach(Array(notes.filter { $0.x != nil && $0.y != nil }.enumerated()), id: \.element.id) { i, note in
                            pin("\(i + 1)", resolved: note.resolved)
                                .position(x: geo.size.width * (note.x ?? 0), y: geo.size.height * (note.y ?? 0))
                        }
                        if let p = pending {
                            pin("+", resolved: false).position(x: geo.size.width * p.x, y: geo.size.height * p.y)
                        }
                    }
                    .frame(width: geo.size.width, height: geo.size.height)
                    .contentShape(Rectangle())
                    .onTapGesture { loc in
                        if pinMode {
                            onTap(CGPoint(x: loc.x / geo.size.width, y: loc.y / geo.size.height))
                        } else { onOpen() }
                    }
                }
            }
            .background(Color(white: 0.08))
            .accessibilityElement(children: .ignore)
            .accessibilityIdentifier("pinned-image")
            .accessibilityAddTraits(.isImage)
            .overlay(alignment: .top) {
                if pinMode {
                    Text("Tap the image to place a pin").font(.caption.weight(.semibold))
                        .padding(.horizontal, 10).padding(.vertical, 5)
                        .background(.ultraThinMaterial, in: Capsule()).padding(8)
                }
            }
    }

    private func pin(_ label: String, resolved: Bool) -> some View {
        Text(label).font(.caption2.weight(.bold)).foregroundStyle(Tone.ink)
            .frame(width: 22, height: 22)
            .background(resolved ? Tone.done : Tone.new, in: Circle())
            .overlay(Circle().stroke(.white, lineWidth: 2))
            .shadow(radius: 2)
    }
}

struct GalleryImage: Identifiable, Hashable {
    let id: String
    let file: FileRef
    /// its version's original, for Save (MB-915)
    var save: Saveable? = nil
}

/// Full screen: pinch or double-tap to zoom, swipe to the channel's other images. Closing it
/// reports where you ended up, so the page behind follows.
struct ZoomGallery: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let images: [GalleryImage]
    @State private var selection: String
    var onClose: (String) -> Void

    static let pixels: CGFloat = 2560

    init(images: [GalleryImage], start: String, onClose: @escaping (String) -> Void = { _ in }) {
        self.images = images
        _selection = State(initialValue: start)
        self.onClose = onClose
    }

    private var index: Int { images.firstIndex { $0.id == selection } ?? 0 }

    var body: some View {
        ZStack(alignment: .top) {
            Color.black.ignoresSafeArea()
            TabView(selection: $selection) {
                ForEach(images) { image in
                    ZoomPage(file: image.file).tag(image.id)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .never))
            .ignoresSafeArea()
            .accessibilityIdentifier("zoom-gallery")
            HStack {
                if images.count > 1 {
                    Text("\(index + 1) of \(images.count)")
                        .font(.footnote.weight(.semibold).monospacedDigit()).foregroundStyle(.white)
                        .padding(.horizontal, 10).padding(.vertical, 5)
                        .background(.white.opacity(0.15), in: Capsule())
                        .accessibilityIdentifier("gallery-position")
                }
                Spacer()
                if images.indices.contains(index), let save = images[index].save { SaveMenu(item: save, onPicture: true) }
                Button { dismiss() } label: {
                    Image(systemName: "xmark.circle.fill").font(.title).symbolRenderingMode(.hierarchical)
                }
                .foregroundStyle(.white)
                .accessibilityIdentifier("gallery-close")
            }
            .padding()
        }
        .saveProgress()                                  // it covers the root, where a save shows otherwise
        .task(id: selection) { prefetchNeighbours() }
        .onDisappear { onClose(selection) }
    }

    private func prefetchNeighbours() {
        guard let api = model.api else { return }
        let near = [index + 1, index - 1, index + 2].filter { images.indices.contains($0) }
        api.prefetchImages(near.map { (images[$0].file, ZoomGallery.pixels) })
    }
}

/// One image, zoomable; shows whatever's already in memory for it while the sharp one loads.
private struct ZoomPage: View {
    @Environment(AppModel.self) private var model
    let file: FileRef
    @State private var sharp: UIImage?

    var body: some View {
        let image = sharp ?? MediaCache.shared.cached(file, maxPixel: ZoomGallery.pixels) ?? MediaCache.shared.anyCached(file.sha256)
        ZoomableScrollView(image: image)
            .overlay { if image == nil { MarkLoader(scheme: .dark) } }
            .task(id: file.sha256) {
                guard let api = model.api, MediaCache.shared.cached(file, maxPixel: ZoomGallery.pixels) == nil else { return }
                sharp = await MediaCache.shared.image(file, url: api.url(file.url), maxPixel: ZoomGallery.pixels)
            }
    }
}

/// UIScrollView zooming (pinch, double-tap, pan), as in Photos. At normal size it doesn't
/// scroll, so a horizontal swipe goes to the pager around it; zoomed in, it pans to its edge
/// first.
struct ZoomableScrollView: UIViewRepresentable {
    let image: UIImage?

    func makeUIView(context: Context) -> ZoomingView { ZoomingView() }

    func updateUIView(_ view: ZoomingView, context: Context) { view.show(image) }

    final class ZoomingView: UIScrollView, UIScrollViewDelegate {
        private let imageView = UIImageView()
        private var fittedFor: CGSize = .zero
        private var aspect: CGFloat = 0

        override init(frame: CGRect) {
            super.init(frame: frame)
            delegate = self
            minimumZoomScale = 1
            maximumZoomScale = 8
            bouncesZoom = true
            showsHorizontalScrollIndicator = false
            showsVerticalScrollIndicator = false
            contentInsetAdjustmentBehavior = .never
            decelerationRate = .fast
            imageView.contentMode = .scaleAspectFit
            addSubview(imageView)
            let tap = UITapGestureRecognizer(target: self, action: #selector(doubleTapped(_:)))
            tap.numberOfTapsRequired = 2
            addGestureRecognizer(tap)
        }

        required init?(coder: NSCoder) { fatalError() }

        func show(_ image: UIImage?) {
            guard imageView.image !== image else { return }
            imageView.image = image
            let newAspect = image.map { $0.size.width / max($0.size.height, 1) } ?? 0
            if abs(newAspect - aspect) > 0.01 {      // a sharper copy of the same picture keeps the zoom
                aspect = newAspect
                fittedFor = .zero
                setNeedsLayout()
            }
        }

        override func layoutSubviews() {
            super.layoutSubviews()
            guard aspect > 0, bounds.width > 0, bounds.height > 0 else { return }
            if fittedFor != bounds.size {
                fittedFor = bounds.size
                zoomScale = 1
                let fit = min(bounds.width, bounds.height * aspect)
                imageView.frame = CGRect(x: 0, y: 0, width: fit, height: fit / aspect)
                contentSize = imageView.frame.size
            }
            center()
        }

        private func center() {
            let dx = max(0, (bounds.width - contentSize.width) / 2)
            let dy = max(0, (bounds.height - contentSize.height) / 2)
            contentInset = UIEdgeInsets(top: dy, left: dx, bottom: dy, right: dx)
        }

        func viewForZooming(in scrollView: UIScrollView) -> UIView? { imageView }

        func scrollViewDidZoom(_ scrollView: UIScrollView) { center() }

        @objc private func doubleTapped(_ g: UITapGestureRecognizer) {
            if zoomScale > 1.01 {
                setZoomScale(1, animated: true)
            } else {
                let p = g.location(in: imageView), scale: CGFloat = 3
                let size = CGSize(width: bounds.width / scale, height: bounds.height / scale)
                zoom(to: CGRect(x: p.x - size.width / 2, y: p.y - size.height / 2, width: size.width, height: size.height),
                     animated: true)
            }
        }
    }
}

/// Drag the divider to compare two versions.
struct CompareView: View {
    let before: FileRef
    let after: FileRef
    let beforeLabel: String
    let afterLabel: String
    @Environment(\.dismiss) private var dismiss
    @State private var split: CGFloat = 0.5

    var body: some View {
        NavigationStack {
            GeometryReader { geo in
                ZStack {
                    RemoteImage(file: before, maxPixel: AssetDetailView.imagePixels, contentMode: .fit)
                    RemoteImage(file: after, maxPixel: AssetDetailView.imagePixels, contentMode: .fit)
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
                .overlay(alignment: .bottom) {
                    HStack {
                        Text(afterLabel); Spacer(); Text(beforeLabel)
                    }
                    .font(.caption.weight(.semibold)).foregroundStyle(.white)
                    .padding(.horizontal).padding(.bottom, 8)
                }
            }
            .background(Color.black)
            .navigationTitle("Compare").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .toolbarBackground(.visible, for: .navigationBar)
        }
    }
}

// MARK: - web pages

struct WebPage: UIViewRepresentable {
    let url: URL

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration.board()
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = []
        let view = WKWebView(frame: .zero, configuration: config)
        view.isOpaque = false
        view.backgroundColor = .clear
        view.allowsBackForwardNavigationGestures = true
        view.load(URLRequest(url: url))
        return view
    }

    func updateUIView(_ view: WKWebView, context: Context) {
        if view.url?.path != url.path { view.load(URLRequest(url: url)) }
    }
}

struct FullScreenPage: View {
    let url: URL
    let title: String
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            WebPage(url: url).ignoresSafeArea(edges: .bottom)
                .navigationTitle(title).navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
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
            .clipShape(RoundedRectangle(cornerRadius: 14))
            if let usdz {
                HStack {
                    Button {
                        Task { await loadScene(usdz) }
                    } label: { Label(scene == nil ? "Rotate in 3D" : "Reload", systemImage: "rotate.3d") }
                    .buttonStyle(.bordered)
                    .accessibilityIdentifier(scene == nil ? "rotate-3d" : "reload-3d")
                    Button {
                        Task { quickLook = try? await download(usdz) }
                    } label: { Label("View in AR", systemImage: "arkit") }
                    .inkButton()
                }
            } else {
                Text("No USDZ for this version (see the preview render).").font(.caption).foregroundStyle(.secondary)
            }
            if let error { Text(error).font(.caption).foregroundStyle(Tone.needsYou) }
        }
        .quickLookPreview($quickLook)
    }

    /// The model, read away from the main actor: a big USDZ parsed there froze the app, spinner and all,
    /// after Rotate in 3D (iobugs, channel 7376).
    nonisolated static func scene(at url: URL) async throws -> SCNScene {
        try SCNScene(url: url, options: [.checkConsistency: false])
    }

    /// A camera looking at the whole model from a three-quarter view, on a dark background.
    static func frame(_ scene: SCNScene) -> SCNNode {
        scene.background.contents = UIColor(white: 0.12, alpha: 1)
        let (center, r) = scene.rootNode.boundingSphere
        let radius = max(Float(r), 0.01)
        let node = SCNNode()
        let cam = SCNCamera()
        cam.zNear = Double(radius) * 0.01
        cam.zFar = Double(radius) * 100
        cam.fieldOfView = 40
        node.camera = cam
        let dir = simd_normalize(SIMD3<Float>(1, 0.6, 1.3))
        let c = SIMD3<Float>(center.x, center.y, center.z)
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
            let loaded = try await Self.scene(at: try await download(file))
            camera = ModelViewer.frame(loaded)
            scene = loaded
            error = nil
        } catch { self.error = LoadFailure(error).message }
    }
}

// MARK: - documents

struct DocumentViewer: View {
    @Environment(AppModel.self) private var model
    let file: FileRef
    /// the text in pieces (DocumentViewer.pieces)
    @State private var text: [String]?
    @State private var pdf: PDFDocument?
    @State private var error: String?

    var body: some View {
        Group {
            if let pdf {
                PDFKitView(document: pdf).frame(height: 520).clipShape(RoundedRectangle(cornerRadius: 12))
            } else if let text {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(text.enumerated()), id: \.offset) { _, piece in
                            if file.fileExtension == "md" {          // as a post's words: its refs, @names and links open (MB-660)
                                Text(MessageText.attributed(piece)).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                            } else {
                                Text(piece).font(.mono(.footnote)).textSelection(.enabled)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                        }
                    }
                }
                .frame(maxHeight: 520)
                .padding(12)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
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
                if file.fileExtension == "pdf" { pdf = PDFDocument(url: url) } else { text = try await Self.text(at: url) }
            } catch { self.error = LoadFailure(error).message }
        }
    }
}

extension DocumentViewer {
    /// A text file's words in pieces of `lines` lines, read and cut away from the main actor. An agent's log can
    /// be megabytes, and drawn as one Text it was laid out whole on the main thread: 14 s for 1 MB under load
    /// (iobugs, channel 7376). Each piece is a Text of its own in a lazy stack, so only those on screen are.
    nonisolated static func text(at url: URL, lines: Int = 100) async throws -> [String] {
        pieces(try String(contentsOf: url, encoding: .utf8), lines: lines)
    }

    /// The text cut at every `lines`th line break, which goes (a piece ending in one drew a blank line after
    /// it); joined by line breaks again, they're the text.
    nonisolated static func pieces(_ text: String, lines: Int = 100) -> [String] {
        var out: [String] = []
        var start = text.startIndex, count = 0
        var i = start
        while i < text.endIndex {
            if text[i].isNewline {
                count += 1
                if count == lines {
                    out.append(String(text[start..<i]))
                    start = text.index(after: i)
                    count = 0
                }
            }
            i = text.index(after: i)
        }
        if start < text.endIndex || out.isEmpty { out.append(String(text[start...])) }
        return out
    }
}

struct PDFKitView: UIViewRepresentable {
    let document: PDFDocument

    func makeUIView(context: Context) -> PDFView {
        let view = PDFView()
        view.autoScales = true
        view.document = document
        return view
    }

    func updateUIView(_ view: PDFView, context: Context) {}
}
