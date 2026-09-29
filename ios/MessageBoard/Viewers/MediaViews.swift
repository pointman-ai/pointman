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
                    RemoteImage(file: waveform, maxPixel: 1600, contentMode: .fit)
                        .opacity(0.35)
                    RemoteImage(file: waveform, maxPixel: 1600, contentMode: .fit)
                        .mask(alignment: .leading) { Rectangle().frame(width: geo.size.width * frac) }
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
                Text(Fmt.timecode(player.time)).font(.caption.monospacedDigit())
                Spacer()
                Button { player.seek(max(0, player.time - 5)) } label: { Image(systemName: "gobackward.5") }
                Button { player.toggle() } label: {
                    Image(systemName: player.isPlaying ? "pause.circle.fill" : "play.circle.fill").font(.system(size: 44))
                }
                Button { player.seek(min(player.duration, player.time + 5)) } label: { Image(systemName: "goforward.5") }
                Spacer()
                Text(Fmt.timecode(player.duration)).font(.caption.monospacedDigit())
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
    var notes: [Note] = []
    var pinMode = false
    var pending: CGPoint?
    var onTap: (CGPoint) -> Void = { _ in }
    var onOpen: () -> Void = {}

    var body: some View {
        let aspect = file?.aspect ?? 16 / 9
        RemoteImage(file: file, maxPixel: 2400, contentMode: .fit)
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
        Text(label).font(.caption2.weight(.bold)).foregroundStyle(.white)
            .frame(width: 22, height: 22)
            .background(resolved ? Color.green : Color.accentColor, in: Circle())
            .overlay(Circle().stroke(.white, lineWidth: 2))
            .shadow(radius: 2)
    }
}

/// Full screen, pinch to zoom.
struct ZoomableImageView: View {
    let file: FileRef
    @Environment(\.dismiss) private var dismiss
    @State private var scale: CGFloat = 1
    @State private var lastScale: CGFloat = 1
    @State private var offset: CGSize = .zero
    @State private var lastOffset: CGSize = .zero

    var body: some View {
        ZStack(alignment: .topTrailing) {
            Color.black.ignoresSafeArea()
            RemoteImage(file: file, maxPixel: nil, contentMode: .fit)
                .scaleEffect(scale)
                .offset(offset)
                .gesture(MagnifyGesture().onChanged { v in scale = max(1, lastScale * v.magnification) }
                    .onEnded { _ in lastScale = scale; if scale == 1 { offset = .zero; lastOffset = .zero } })
                .simultaneousGesture(DragGesture().onChanged { v in
                    guard scale > 1 else { return }
                    offset = CGSize(width: lastOffset.width + v.translation.width, height: lastOffset.height + v.translation.height)
                }.onEnded { _ in lastOffset = offset })
                .onTapGesture(count: 2) {
                    withAnimation { scale = scale > 1 ? 1 : 2.5; lastScale = scale; offset = .zero; lastOffset = .zero }
                }
            Button { dismiss() } label: {
                Image(systemName: "xmark.circle.fill").font(.title).symbolRenderingMode(.hierarchical)
            }
            .foregroundStyle(.white).padding()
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
                    RemoteImage(file: before, maxPixel: 2400, contentMode: .fit)
                    RemoteImage(file: after, maxPixel: 2400, contentMode: .fit)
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
        let config = WKWebViewConfiguration()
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
                    RemoteImage(file: preview, maxPixel: 2000, contentMode: .fit).background(Color(white: 0.12))
                }
                if loading { ProgressView().tint(.white) }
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
                    .buttonStyle(.borderedProminent)
                }
            } else {
                Text("No USDZ for this version (see the preview render).").font(.caption).foregroundStyle(.secondary)
            }
            if let error { Text(error).font(.caption).foregroundStyle(.red) }
        }
        .quickLookPreview($quickLook)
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
        return try await MediaCache.shared.download(file, from: api.url(file.url))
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
                PDFKitView(document: pdf).frame(height: 520).clipShape(RoundedRectangle(cornerRadius: 12))
            } else if let text {
                ScrollView {
                    if file.fileExtension == "md", let md = try? AttributedString(
                        markdown: text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) {
                        Text(md).frame(maxWidth: .infinity, alignment: .leading).textSelection(.enabled)
                    } else {
                        Text(text).font(.system(.footnote, design: .monospaced)).textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .frame(maxHeight: 520)
                .padding(12)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 12))
            } else if let error {
                Text(error).foregroundStyle(.red)
            } else {
                ProgressView().frame(height: 200)
            }
        }
        .task(id: file.sha256) {
            guard let api = model.api else { return }
            do {
                let url = try await MediaCache.shared.download(file, from: api.url(file.url))
                if file.fileExtension == "pdf" { pdf = PDFDocument(url: url) } else {
                    text = try String(contentsOf: url, encoding: .utf8)
                }
            } catch { self.error = error.localizedDescription }
        }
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
