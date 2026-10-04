import ImageIO
import SwiftUI
import UniformTypeIdentifiers
#if os(iOS)
import PhotosUI
#endif

// Background images, an option per theme (James, thread 649 [2054]: "similar to oura, but not all
// themes, just an option"): None, the theme's scene (drawn here, so there's nothing to license), or
// a photo of your own. It sits behind the top of Today, fading into the theme's sky, under a veil
// so the rings stay readable; the lists below stay on the plain sky. Loft, a room, takes only a
// photo. Shared with the Mac.

enum Backdrop: String {
    case none, scene, photo

    static func key(_ theme: Look) -> String { "background.\(theme.rawValue)" }
}

extension Look {
    /// The theme that's showing: Automatic is Dawn in light and Pulse in dark.
    func resolved(_ scheme: ColorScheme) -> Look { self == .automatic ? (scheme == .dark ? .pulse : .dawn) : self }

    /// Its drawn scene, if it has one.
    var sceneName: String? {
        switch self {
        case .dawn: "Hills at sunrise"
        case .pulse: "Night over the ridges"
        case .dusk: "Last light"
        case .aurora: "Northern lights"
        case .loft, .automatic: nil
        }
    }
}

/// Your photos, one per theme, kept in Application Support at most 2000 px on the long side.
enum BackdropPhotos {
    /// bumped when a photo changes, so what shows it reloads
    static let versionKey = "background.version"

    static var folder: URL { URL.applicationSupportDirectory.appending(path: "MessageBoard/backgrounds", directoryHint: .isDirectory) }
    static func url(_ theme: Look) -> URL { folder.appending(path: "\(theme.rawValue).jpg") }
    static func has(_ theme: Look) -> Bool { FileManager.default.fileExists(atPath: url(theme).path) }

    static func save(_ data: Data, for theme: Look) throws {
        let options = [kCGImageSourceCreateThumbnailFromImageAlways: true,
                       kCGImageSourceCreateThumbnailWithTransform: true,
                       kCGImageSourceThumbnailMaxPixelSize: 2000] as CFDictionary
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options)
        else { throw CocoaError(.fileReadCorruptFile) }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        guard let out = CGImageDestinationCreateWithURL(url(theme) as CFURL, UTType.jpeg.identifier as CFString, 1, nil)
        else { throw CocoaError(.fileWriteUnknown) }
        CGImageDestinationAddImage(out, image, [kCGImageDestinationLossyCompressionQuality: 0.85] as CFDictionary)
        guard CGImageDestinationFinalize(out) else { throw CocoaError(.fileWriteUnknown) }
    }

    static func load(_ theme: Look) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(url(theme) as CFURL, nil) else { return nil }
        return CGImageSourceCreateImageAtIndex(source, 0, nil)
    }
}

/// Behind the top of Today: the theme's background, if you've picked one, fading into its sky.
/// Put it under the page and over the sky: `.background { TodayBackdrop() }.lookSky()`.
struct TodayBackdrop: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look

    var body: some View {
        let theme = look.resolved(scheme)
        BackdropLayer(theme: theme).id(theme)
    }
}

private struct BackdropLayer: View {
    let theme: Look
    @AppStorage private var choice: Backdrop
    @AppStorage(BackdropPhotos.versionKey) private var version = 0
    @State private var photo: CGImage?
    @Environment(\.colorScheme) private var scheme

    init(theme: Look) {
        self.theme = theme
        _choice = AppStorage(wrappedValue: .none, Backdrop.key(theme))
    }

    var body: some View {
        GeometryReader { geo in
            BackdropImage(theme: theme, choice: choice, photo: photo)
                .frame(width: geo.size.width, height: min(geo.size.height * 0.62, 620))
                .clipped()
                .mask(LinearGradient(stops: [.init(color: .black, location: 0), .init(color: .black, location: 0.7),
                                             .init(color: .clear, location: 1)], startPoint: .top, endPoint: .bottom))
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .task(id: "\(choice.rawValue)-\(version)") { photo = choice == .photo ? BackdropPhotos.load(theme) : nil }
    }
}

/// The picked background with its veil: dark themes dim it, Dawn lightens it.
struct BackdropImage: View {
    let theme: Look
    let choice: Backdrop
    var photo: CGImage?
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        switch choice {
        case .none:
            Color.clear
        case .scene:
            if theme.sceneName != nil { ThemeScene(theme: theme).overlay(veil) } else { Color.clear }
        case .photo:
            if let photo {
                Image(decorative: photo, scale: 1).resizable().scaledToFill().overlay(veil)
            } else {
                Color.clear
            }
        }
    }

    private var veil: Color { scheme == .dark ? .black.opacity(0.18) : .white.opacity(0.25) }
}

/// A theme's scene, drawn: layered ridges under its sky, with stars at night, the sun low at dawn
/// and dusk, and the northern lights for Aurora. The same every time (no randomness at draw).
struct ThemeScene: View {
    let theme: Look

    var body: some View {
        let p = ScenePalette.of(theme)
        Canvas { ctx, size in
            let w = size.width, h = size.height
            ctx.fill(Path(CGRect(origin: .zero, size: size)),
                     with: .linearGradient(Gradient(colors: p.sky), startPoint: .zero, endPoint: CGPoint(x: 0, y: h)))
            if let sun = p.sun {
                let r = w * sun.size
                let c = CGPoint(x: w * sun.at.x, y: h * sun.at.y)
                ctx.fill(Path(ellipseIn: CGRect(x: c.x - r * 3, y: c.y - r * 3, width: r * 6, height: r * 6)),
                         with: .radialGradient(Gradient(colors: [sun.glow, sun.glow.opacity(0)]), center: c,
                                               startRadius: 0, endRadius: r * 3))
                ctx.fill(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)), with: .color(sun.disc))
            }
            var seed = Seeded(state: 7)
            for _ in 0..<p.stars {
                let x = seed.next() * w, y = seed.next() * h * 0.6, d = 0.6 + seed.next() * 1.4
                ctx.fill(Path(ellipseIn: CGRect(x: x, y: y, width: d, height: d)), with: .color(.white.opacity(0.3 + seed.next() * 0.55)))
            }
            for ribbon in p.ribbons {
                ctx.drawLayer { layer in
                    layer.addFilter(.blur(radius: w * 0.05))
                    var band = Path()
                    let top = { (t: Double) in h * (ribbon.y + 0.05 * sin(t * 7 + ribbon.phase) + 0.03 * sin(t * 13)) }
                    band.move(to: CGPoint(x: 0, y: top(0)))
                    for i in 1...60 { let t = Double(i) / 60; band.addLine(to: CGPoint(x: w * t, y: top(t))) }
                    for i in stride(from: 60, through: 0, by: -1) {
                        let t = Double(i) / 60
                        band.addLine(to: CGPoint(x: w * t, y: top(t) + h * ribbon.depth * (0.6 + 0.4 * sin(t * 5 + ribbon.phase))))
                    }
                    band.closeSubpath()
                    layer.fill(band, with: .linearGradient(Gradient(colors: [ribbon.color, ribbon.color.opacity(0)]),
                                                           startPoint: CGPoint(x: 0, y: h * ribbon.y),
                                                           endPoint: CGPoint(x: 0, y: h * (ribbon.y + ribbon.depth))))
                }
            }
            for ridge in p.ridges {
                var path = Path()
                path.move(to: CGPoint(x: 0, y: h))
                for i in 0...90 {
                    let t = Double(i) / 90
                    let y = h * (ridge.base - ridge.rise * (0.6 * sin(t * ridge.waves + ridge.phase)
                                                            + 0.3 * sin(t * ridge.waves * 2.3 + ridge.phase * 1.7)
                                                            + 0.1 * sin(t * ridge.waves * 5.1)))
                    path.addLine(to: CGPoint(x: w * t, y: y))
                }
                path.addLine(to: CGPoint(x: w, y: h))
                path.closeSubpath()
                ctx.fill(path, with: .linearGradient(Gradient(colors: [ridge.top, ridge.bottom]),
                                                     startPoint: CGPoint(x: 0, y: h * (ridge.base - ridge.rise)),
                                                     endPoint: CGPoint(x: 0, y: h)))
            }
        }
    }
}

/// What a scene is made of.
struct ScenePalette {
    struct Sun { let at: UnitPoint; let size: Double; let disc: Color; let glow: Color }
    struct Ribbon { let y: Double; let depth: Double; let phase: Double; let color: Color }
    /// back to front: `base` is where it sits (0 top, 1 bottom), `rise` how high its peaks go
    struct Ridge { let base: Double; let rise: Double; let waves: Double; let phase: Double; let top: Color; let bottom: Color }

    var sky: [Color]
    var sun: Sun? = nil
    var stars = 0
    var ribbons: [Ribbon] = []
    var ridges: [Ridge]

    static func of(_ theme: Look) -> ScenePalette {
        let c = Sky.hex
        switch theme {
        case .dawn:
            return ScenePalette(sky: [c(0xE4DDF3), c(0xFFD9C4), c(0xFDECD1)],
                                sun: Sun(at: UnitPoint(x: 0.8, y: 0.68), size: 0.065, disc: c(0xFFF4E0), glow: c(0xFFC796)),
                                ridges: [Ridge(base: 0.6, rise: 0.09, waves: 5, phase: 0.4, top: c(0xE8C4BA), bottom: c(0xF1D6CB)),
                                         Ridge(base: 0.72, rise: 0.1, waves: 4, phase: 2.1, top: c(0xD9AC97), bottom: c(0xE6C1AD)),
                                         Ridge(base: 0.86, rise: 0.09, waves: 3, phase: 4.0, top: c(0xC4937A), bottom: c(0xD7AB92))])
        case .pulse, .automatic:
            return ScenePalette(sky: [c(0x0B1530), c(0x13223F), c(0x0A1224)],
                                sun: Sun(at: UnitPoint(x: 0.64, y: 0.17), size: 0.022, disc: c(0xF2F4FF), glow: c(0x9FB4FF).opacity(0.4)),
                                stars: 130,
                                ridges: [Ridge(base: 0.6, rise: 0.12, waves: 6, phase: 1.2, top: c(0x26385E), bottom: c(0x1B2A49)),
                                         Ridge(base: 0.73, rise: 0.11, waves: 4, phase: 3.3, top: c(0x172542), bottom: c(0x101B33)),
                                         Ridge(base: 0.87, rise: 0.09, waves: 3, phase: 5.2, top: c(0x0C1427), bottom: c(0x070C18))])
        case .dusk:
            return ScenePalette(sky: [c(0x47284F), c(0x8E4F74), c(0xE58E73)],
                                sun: Sun(at: UnitPoint(x: 0.76, y: 0.71), size: 0.06, disc: c(0xFFD7A8), glow: c(0xFF9F7A)),
                                stars: 30,
                                ridges: [Ridge(base: 0.64, rise: 0.09, waves: 5, phase: 0.9, top: c(0x7A3F64), bottom: c(0x653558)),
                                         Ridge(base: 0.76, rise: 0.1, waves: 4, phase: 2.8, top: c(0x4E2A50), bottom: c(0x3C2042)),
                                         Ridge(base: 0.89, rise: 0.08, waves: 3, phase: 4.6, top: c(0x2A1A33), bottom: c(0x170E1F))])
        case .aurora:
            return ScenePalette(sky: [c(0x041014), c(0x08232A), c(0x0C3433)],
                                stars: 80,
                                ribbons: [Ribbon(y: 0.08, depth: 0.36, phase: 0.6, color: c(0x4FE0A8).opacity(0.85)),
                                          Ribbon(y: 0.2, depth: 0.26, phase: 2.4, color: c(0x3CC8D0).opacity(0.65)),
                                          Ribbon(y: 0.02, depth: 0.18, phase: 4.2, color: c(0x9B8CFF).opacity(0.35))],
                                ridges: [Ridge(base: 0.64, rise: 0.13, waves: 7, phase: 2.0, top: c(0x143A3B), bottom: c(0x0E2B2E)),
                                         Ridge(base: 0.77, rise: 0.1, waves: 5, phase: 4.1, top: c(0x0A2125), bottom: c(0x061518)),
                                         Ridge(base: 0.9, rise: 0.07, waves: 3, phase: 0.3, top: c(0x040C0F), bottom: c(0x020607))])
        case .loft:
            return ScenePalette(sky: Sky.loft.stops.map(\.color), ridges: [])
        }
    }
}

/// A fixed sequence of numbers in 0..<1, so stars land in the same places every time.
struct Seeded {
    var state: UInt64
    mutating func next() -> Double {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return Double(state >> 11) / Double(1 << 53)
    }
}

/// Settings › Theme › Background, for the theme in use: None, its scene, or your photo.
struct BackdropPicker: View {
    @AppStorage(Look.key) private var look = Look.automatic
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let theme = look.resolved(scheme)
        BackdropChoices(theme: theme).id(theme)
    }
}

private struct BackdropChoices: View {
    let theme: Look
    @AppStorage private var choice: Backdrop
    @AppStorage(BackdropPhotos.versionKey) private var version = 0
    @State private var failed: String?
    #if os(iOS)
    @State private var item: PhotosPickerItem?
    #else
    @State private var importing = false
    #endif

    init(theme: Look) {
        self.theme = theme
        _choice = AppStorage(wrappedValue: .none, Backdrop.key(theme))
    }

    var body: some View {
        let hasPhoto = version >= 0 && BackdropPhotos.has(theme)
        Picker("Background for \(theme.name)", selection: $choice) {
            Text("None").tag(Backdrop.none)
            if let scene = theme.sceneName { Text(scene).tag(Backdrop.scene) }
            if hasPhoto { Text("Your photo").tag(Backdrop.photo) }
        }
        .accessibilityIdentifier("background-picker")
        if choice != .none {
            BackdropImage(theme: theme, choice: choice, photo: choice == .photo ? BackdropPhotos.load(theme) : nil)
                .frame(height: 120)
                .clipShape(RoundedRectangle(cornerRadius: Radius.card))
                .accessibilityHidden(true)
        }
        chooser
        if let failed { Text(failed).font(.caption).foregroundStyle(Tone.needsYou) }
    }

    @ViewBuilder private var chooser: some View {
        #if os(iOS)
        PhotosPicker(selection: $item, matching: .images) {
            Label(BackdropPhotos.has(theme) ? "Choose another photo…" : "Choose a photo…", systemImage: "photo")
        }
        .onChange(of: item) { _, picked in
            guard let picked else { return }
            Task {
                if let data = try? await picked.loadTransferable(type: Data.self) { keep(data) }
                item = nil
            }
        }
        #else
        Button(BackdropPhotos.has(theme) ? "Choose Another Photo…" : "Choose a Photo…") { importing = true }
            .fileImporter(isPresented: $importing, allowedContentTypes: [.image]) { result in
                guard case .success(let url) = result else { return }
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                if let data = try? Data(contentsOf: url) { keep(data) } else { failed = "That file couldn't be read." }
            }
        #endif
    }

    private func keep(_ data: Data) {
        do {
            try BackdropPhotos.save(data, for: theme)
            failed = nil
            version += 1
            choice = .photo
        } catch {
            failed = "That photo couldn't be used."
        }
    }
}
