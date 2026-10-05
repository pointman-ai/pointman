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
                    RemoteImage(file: waveform, maxPixel: 1920, contentMode: .fit)
                        .opacity(0.35)
                    RemoteImage(file: waveform, maxPixel: 1920, contentMode: .fit)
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
                                .help(note.body)
                        }
                        if let p = pending {
                            pin("+", resolved: false).position(x: geo.size.width * p.x, y: geo.size.height * p.y)
                        }
                    }
                    .frame(width: geo.size.width, height: geo.size.height)
                    .contentShape(Rectangle())
                    .clickable()
                    .onTapGesture { loc in
                        if pinMode {
                            onTap(CGPoint(x: loc.x / geo.size.width, y: loc.y / geo.size.height))
                        } else { onOpen() }
                    }
                    .onContinuousHover { phase in
                        if case .active = phase, pinMode { NSCursor.crosshair.set() } else { NSCursor.arrow.set() }
                    }
                }
            }
            .background(Color(white: 0.08))
            .overlay(alignment: .top) {
                if pinMode {
                    Text("Click the image to place a pin").font(.caption.weight(.semibold))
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
        let config = WKWebViewConfiguration()
        config.mediaTypesRequiringUserActionForPlayback = []
        let view = WKWebView(frame: .zero, configuration: config)
        view.allowsBackForwardNavigationGestures = true
        view.allowsMagnification = true
        view.load(URLRequest(url: url))
        return view
    }

    func updateNSView(_ view: WKWebView, context: Context) {
        if view.url?.path != url.path { view.load(URLRequest(url: url)) }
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
                if loading { ProgressView().tint(.white) }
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
                ProgressView().frame(height: 200)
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
