import SwiftUI

// Background images (James, channel 649 [2054], [2059]: "similar to oura… each theme should have
// background either on or off"): every theme has a scene of its own, drawn here (so there's nothing
// to license), and a switch in Settings › Theme, off until you turn it on. On, the scene sits
// behind the top of Today, fading into the theme's sky under a veil so the rings stay readable; the
// lists below stay on the plain sky. Since MB-380 a scene is its theme file's `[scene]`: a sky and
// layers, each drawn by its kind (SceneLayers.swift; today's kinds below). Scenes with layers that move
// do while Motion is on (Settings › Theme). Shared with the Mac.

enum Backdrop {
    /// A theme's Background switch, by its id.
    static func key(_ theme: String) -> String { "backgroundOn.\(theme)" }

    /// A theme's Background is on until you turn it off (James, channel 5827 [6486]); one you set stays set.
    static let defaultOn = true

    /// Settings › Theme's Motion: a scene with layers that move moves (on until you turn it off).
    static let motionKey = "themeMotion"

    /// Whether scenes move: Motion on, and neither Reduce Motion nor Low Power Mode.
    static func moves(_ motion: Bool, reduceMotion: Bool, lowPower: Bool) -> Bool { motion && !reduceMotion && !lowPower }
}

/// Behind the top of Today: the theme's scene, if its background is on, fading into its sky.
/// Put it under the page and over the sky: `.background { TodayBackdrop() }.lookSky()`.
struct TodayBackdrop: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look

    var body: some View {
        let theme = look.resolved(scheme)
        BackdropLayer(theme: theme).id(theme.id)
    }
}

private struct BackdropLayer: View {
    let theme: Theme
    @AppStorage private var on: Bool

    init(theme: Theme) {
        self.theme = theme
        _on = AppStorage(wrappedValue: Backdrop.defaultOn, Backdrop.key(theme.id))
    }

    var body: some View {
        GeometryReader { geo in
            if on, let scene = theme.scene {
                // the top, fading into the sky; or with `reach = "full"`, all of Today, no fade
                let full = scene.reach == .full
                BackdropScene(theme: theme)
                    .frame(width: geo.size.width, height: full ? geo.size.height : min(geo.size.height * 0.62, 620))
                    .clipped()
                    .overlay { VignetteShade() }                // as the sky under it darkens (app.vignette)
                    .mask(LinearGradient(stops: [.init(color: .black, location: 0), .init(color: .black, location: full ? 1 : 0.7),
                                                 .init(color: full ? .black : .clear, location: 1)], startPoint: .top, endPoint: .bottom))
            }
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

// The Mac's panes, and see-through panels on the Mac and the iPad (MB-76; app.panes.opacity): with the
// theme's Background on, the sky with its horizon softly along the bottom; with it off, the sky alone.

enum PaneStyle: String, CaseIterable {
    case flat, sky, scene
}

/// What sits behind a pane's list: the scene while the theme's Background is on, else its sky.
struct PaneBackdrop: View {
    /// a given look (the renders); nil follows the theme's Background switch
    var style: PaneStyle? = nil
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look
    @Environment(\.paneSky) private var paneSky

    var body: some View {
        if paneSky != nil {
            Color.clear            // in a see-through panel: the backdrop behind the panels shows through it
        } else if let style {
            drawn(style)
        } else {
            let theme = look.resolved(scheme)
            FollowsBackground(theme: theme) { on in drawn(on && theme.scene != nil ? .scene : .sky) }.id(theme.id)
        }
    }

    @ViewBuilder private func drawn(_ style: PaneStyle) -> some View {
        switch style {
        case .flat:
            Color.clear
        case .sky:
            SkyBackground()
        case .scene:
            // the sky, with the scene's horizon (its ridges, sun or lights) along the bottom of the
            // pane, softly blurred and fading up into the sky, so the rows above stay on the plain sky;
            // with `reach = "full"`, the whole scene behind the whole pane, still soft, no fade
            GeometryReader { geo in
                let theme = look.resolved(scheme), full = theme.scene?.reach == .full
                ZStack(alignment: .bottom) {
                    SkyBackground().environment(\.vignette, .off)      // the vignette goes over both, once
                    BackdropScene(theme: theme)
                        .frame(width: geo.size.width, height: full ? geo.size.height : max(geo.size.height * 0.55, 260))
                        .blur(radius: 6)
                        .opacity(0.6)                      // under rows of text: there, not loud
                        .mask(LinearGradient(stops: [.init(color: full ? .black : .clear, location: 0),
                                                     .init(color: .black.opacity(full ? 1 : 0.7), location: 0.45),
                                                     .init(color: .black, location: 1)], startPoint: .top, endPoint: .bottom))
                }
                .frame(width: geo.size.width, height: geo.size.height)
                .clipped()
                .overlay { VignetteShade() }
            }
            .accessibilityHidden(true)
        }
    }
}

// The vignette (`app.vignette`; James, channel 649 [6942]): for the app through VR or AR glasses, the
// background fades to black toward the window's edges, so the window has no edges, just panels and cards
// floating. Only backgrounds wear it: the theme's sky and scene, and the bars painted in the sky's colour
// over them (SkyEdge). Each column draws its own, so each piece darkens by where it sits in the window (its
// frame in global coordinates), and together they read as one.

/// How strongly a window's background darkens toward its edges, and the window it's measured in.
struct Vignette: Equatable, Sendable {
    /// 0 (none) to 1 (black at the edges)
    var strength: Double = 0
    /// the window, in global coordinates
    var window: CGRect = .zero

    static let off = Vignette()

    var on: Bool { strength > 0 && window.width > 0 && window.height > 0 }

    /// How far in from each edge the fade reaches, as a share of the window's shorter side: the same band
    /// along all four edges, so it keeps to the window's rectangle (James, 649 [6991]: not a circle).
    static let band = 0.2

    /// the band, in points, for this window
    var depth: Double { min(window.width, window.height) * Self.band }

    /// How dark one edge's fade is `d` points in from it: `strength` at the edge, easing out to nothing at
    /// `depth`.
    static func edge(_ d: Double, depth: Double, strength: Double) -> Double {
        let x = min(1, max(0, 1 - d / depth))
        return strength * x * x * (3 - 2 * x)
    }

    /// How dark it is at a point of the window, in global coordinates: the sides' fade over the top and
    /// bottom's, so where both reach, the corners round off softly and are darkest.
    func darkness(at p: CGPoint) -> Double {
        guard on else { return 0 }
        let across = Self.edge(min(p.x - window.minX, window.maxX - p.x), depth: depth, strength: strength)
        let down = Self.edge(min(p.y - window.minY, window.maxY - p.y), depth: depth, strength: strength)
        return 1 - (1 - across) * (1 - down)
    }

    /// One of the two fades over the whole window, across it or down it: black at the edge's darkness, in from
    /// both ends. One drawn over the other makes `darkness`.
    func gradient(_ axis: Axis) -> LinearGradient {
        let length = axis == .horizontal ? window.width : window.height
        let steps = 12
        let edge = (0...steps).map { i in
            let d = depth * Double(i) / Double(steps)
            return (at: d / length, color: Color.black.opacity(Self.edge(d, depth: depth, strength: strength)))
        }
        let stops = edge.map { Gradient.Stop(color: $0.color, location: $0.at) }
            + edge.reversed().map { Gradient.Stop(color: $0.color, location: 1 - $0.at) }
        return axis == .horizontal ? LinearGradient(stops: stops, startPoint: .leading, endPoint: .trailing)
            : LinearGradient(stops: stops, startPoint: .top, endPoint: .bottom)
    }
}

extension EnvironmentValues {
    /// The window's vignette (`.vignetteWindow`): its backgrounds darken toward its edges. Off in a panel
    /// (a pane with a sky of its own), which floats on it as it is.
    @Entry var vignette: Vignette = .off
}

extension View {
    /// A window whose background darkens toward its edges, `strength` of the way to black (`app.vignette`).
    /// At 0 nothing's drawn.
    func vignetteWindow(_ strength: Double) -> some View { modifier(VignetteWindow(strength: strength)) }
}

private struct VignetteWindow: ViewModifier {
    let strength: Double
    @State private var window = CGRect.zero

    func body(content: Content) -> some View {
        content
            .environment(\.vignette, strength > 0 ? Vignette(strength: strength, window: window) : .off)
            .background {
                // the whole window, under its bars too: a view's own geometry is its safe area, even one that
                // ignores it (the iPad's status bar and the Mac's toolbar were left out); a reader's isn't
                GeometryReader { geo in
                    Color.clear.onChange(of: geo.frame(in: .global), initial: true) { _, frame in window = frame }
                }
                .ignoresSafeArea()
                .allowsHitTesting(false)
            }
    }
}

/// The vignette over one piece of the window's background: the window's whole fade, placed where the
/// window is and cut to the piece. Put it over the piece: `.overlay { VignetteShade() }`. Takes no clicks.
struct VignetteShade: View {
    @Environment(\.vignette) private var vignette

    var body: some View {
        if vignette.on {
            let v = vignette
            Color.clear
                .overlay(alignment: .topLeading) {
                    ZStack { v.gradient(.horizontal); v.gradient(.vertical) }
                        .frame(width: v.window.width, height: v.window.height)
                        .visualEffect { content, proxy in
                            let at = proxy.frame(in: .global).origin
                            return content.offset(x: v.window.minX - at.x, y: v.window.minY - at.y)
                        }
                }
                .clipped()
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }
}

/// The theme's Background switch (Settings › Theme), read for one theme.
private struct FollowsBackground<Content: View>: View {
    @AppStorage private var on: Bool
    let content: (Bool) -> Content

    init(theme: Theme, @ViewBuilder content: @escaping (Bool) -> Content) {
        _on = AppStorage(wrappedValue: Backdrop.defaultOn, Backdrop.key(theme.id))
        self.content = content
    }

    var body: some View { content(on) }
}

/// A theme's scene under its veil: dark themes dim it, light ones lighten it.
struct BackdropScene: View {
    let theme: Theme
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        ThemeScene(theme: theme).overlay(scheme == .dark ? Color.black.opacity(0.18) : Color.white.opacity(0.25))
    }
}

/// A theme's scene, drawn: its sky, then its layers back to front, each by its kind. The same every
/// time (no randomness at draw). It moves while its scene has `motion`, Motion is on, Reduce Motion and
/// Low Power Mode are off, and it's on screen, at most 30 frames a second; otherwise it's its still frame
/// (time 0), as screenshots take it.
struct ThemeScene: View {
    let theme: Theme
    @AppStorage(Backdrop.motionKey) private var motion = true
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var phase
    @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
    @State private var onScreen = false
    @State private var start = Date()

    var body: some View {
        if let scene = theme.scene {
            let moving = scene.motion && onScreen && phase != .background
                && Backdrop.moves(motion, reduceMotion: reduceMotion, lowPower: lowPower)
            // one view, still or moving: a timeline, paused while it's still. A still canvas swapped for a moving
            // one was a new view each time, and in a list its onAppear and the old one's onDisappear flipped
            // `onScreen` back and forth for ever (Settings › Theme froze as Background's preview came on
            // screen, with Motion on: channel 9175)
            TimelineView(.animation(minimumInterval: 1.0 / 30, paused: !moving)) { context in
                Self.canvas(scene, time: moving ? context.date.timeIntervalSince(start) : 0)
            }
            .onAppear {
                onScreen = true
                start = Date()
            }
            .onDisappear { onScreen = false }
            .onReceive(NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange).receive(on: RunLoop.main)) { _ in
                lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
            }
        }
    }

    /// One Canvas: the sky and the layers. A soft layer (marble's paint) is drawn on its own at half the
    /// screen's resolution, scaled up and added to what's below, as it adds its light in one Canvas; layers
    /// above it are drawn together, then over it (channel 3621 [12584]).
    @ViewBuilder static func canvas(_ scene: ScenePalette, time: Double) -> some View {
        let runs = SceneKinds.runs(scene.layers)
        if runs.count == 1 {
            Canvas { ctx, size in
                SceneKinds.draw(sky: scene.sky, layers: scene.layers, in: ctx, size: size, time: time)
            }
        } else {
            ZStack(alignment: .topLeading) {
                Canvas { ctx, size in
                    SceneKinds.draw(sky: scene.sky, layers: runs[0].layers, in: ctx, size: size, time: time)
                }
                ForEach(1..<runs.count, id: \.self) { i in
                    let layers = runs[i].layers
                    if runs[i].soft {
                        GeometryReader { geo in
                            Canvas { ctx, size in SceneKinds.draw(layers, in: ctx, size: size, time: time) }
                                .frame(width: geo.size.width / 2, height: geo.size.height / 2)
                                .drawingGroup()
                                .scaleEffect(2, anchor: .topLeading)
                        }
                        .blendMode(.plusLighter)
                    } else {
                        Canvas { ctx, size in SceneKinds.draw(layers, in: ctx, size: size, time: time) }
                    }
                }
            }
        }
    }
}

// Today's kinds of scene layer (docs/dev/themes.md › Scene layers): their keys are in themes/schema.toml.

extension SceneKinds {
    static let today = [sun, stars, ribbon, ridge, rain, skyline]

    /// A low sun or moon with its glow; its face a colour, or 2+ top to bottom; with `stripes`, bands cut
    /// out of its lower half, wider toward the bottom (an outrun sun).
    static let sun = SceneKind(name: "sun") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let r = w * layer.held("size")
        let c = CGPoint(x: w * layer.held("x"), y: h * layer.held("y"))
        let glow = layer.color("glow")
        ctx.fill(Path(ellipseIn: CGRect(x: c.x - r * 3, y: c.y - r * 3, width: r * 6, height: r * 6)),
                 with: .radialGradient(Gradient(colors: [glow, glow.opacity(0)]), center: c, startRadius: 0, endRadius: r * 3))
        var face = ctx
        let stripes = layer.heldInt("stripes")
        if stripes > 0 {
            var kept = Path(CGRect(x: c.x - r - 1, y: c.y - r - 1, width: r * 2 + 2, height: r + 1))
            let slot = r / Double(stripes)
            for k in 0..<stripes {
                let gap = slot * (0.25 + 0.5 * Double(k + 1) / Double(stripes))
                kept.addRect(CGRect(x: c.x - r - 1, y: c.y + Double(k) * slot, width: r * 2 + 2, height: slot - gap))
            }
            face.clip(to: kept)
        }
        let disc = layer.colors("disc"), round = Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2))
        if disc.count > 1 {
            face.fill(round, with: .linearGradient(Gradient(colors: disc), startPoint: CGPoint(x: c.x, y: c.y - r), endPoint: CGPoint(x: c.x, y: c.y + r)))
        } else {
            face.fill(round, with: .color(disc.first ?? .clear))
        }
    }

    /// Stars in the top 60%; with `twinkle`, each brightening and dimming at its own pace.
    static let stars = SceneKind(name: "stars") { ctx, size, layer, time in
        let w = size.width, h = size.height
        let color = layer.color("color"), twinkle = layer.bool("twinkle")
        var seed = Seeded(state: UInt64(truncatingIfNeeded: layer.heldInt("seed")))
        for _ in 0..<max(0, layer.heldInt("count")) {
            let ux = seed.next(), uy = seed.next(), ud = seed.next(), ua = seed.next()
            let x = ux * w, y = uy * h * 0.6, d = 0.6 + ud * 1.4
            var a = 0.3 + ua * 0.55
            if twinkle { a *= 0.65 + 0.35 * sin(time * (0.8 + 2.4 * fract(ux * 7.31 + uy * 3.17)) + 2 * .pi * fract(ux * 13.7 + ud * 5.3)) }
            ctx.fill(Path(ellipseIn: CGRect(x: x, y: y, width: d, height: d)), with: .color(color.opacity(a)))
        }
    }

    /// A band of northern lights; with `drift`, swaying, that many radians a second.
    static let ribbon = SceneKind(name: "ribbon") { ctx, size, layer, time in
        let w = size.width, h = size.height
        let y = layer.held("y"), depth = layer.held("depth"), color = layer.color("color")
        let sway = time * layer.held("drift"), phase = layer.held("phase") + sway
        ctx.drawLayer { ctx in
            ctx.addFilter(.blur(radius: w * 0.05))
            var band = Path()
            let top = { (t: Double) in h * (y + 0.05 * sin(t * 7 + phase) + 0.03 * sin(t * 13 + sway * 0.6)) }
            band.move(to: CGPoint(x: 0, y: top(0)))
            for i in 1...60 { let t = Double(i) / 60; band.addLine(to: CGPoint(x: w * t, y: top(t))) }
            for i in stride(from: 60, through: 0, by: -1) {
                let t = Double(i) / 60
                band.addLine(to: CGPoint(x: w * t, y: top(t) + h * depth * (0.6 + 0.4 * sin(t * 5 + phase))))
            }
            band.closeSubpath()
            ctx.fill(band, with: .linearGradient(Gradient(colors: [color, color.opacity(0)]), startPoint: CGPoint(x: 0, y: h * y),
                                                 endPoint: CGPoint(x: 0, y: h * (y + depth))))
        }
    }

    /// A range of hills: `base` is where it sits (0 top, 1 bottom), `rise` how high its peaks go. With
    /// `stroke`, a line along its top, and with `mesh` too, a wireframe: the top's line again lower down,
    /// and lines straight down.
    static let ridge = SceneKind(name: "ridge") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let base = layer.held("base"), rise = layer.held("rise"), waves = layer.held("waves"), phase = layer.held("phase")
        let top = { (t: Double) in
            h * (base - rise * (0.6 * sin(t * waves + phase) + 0.3 * sin(t * waves * 2.3 + phase * 1.7) + 0.1 * sin(t * waves * 5.1)))
        }
        var path = Path()
        path.move(to: CGPoint(x: 0, y: h))
        for i in 0...90 {
            let t = Double(i) / 90
            path.addLine(to: CGPoint(x: w * t, y: top(t)))
        }
        path.addLine(to: CGPoint(x: w, y: h))
        path.closeSubpath()
        ctx.fill(path, with: .linearGradient(Gradient(colors: [layer.color("top"), layer.color("bottom")]),
                                             startPoint: CGPoint(x: 0, y: h * (base - rise)), endPoint: CGPoint(x: 0, y: h)))
        guard let stroke = layer.colorIfAny("stroke") else { return }
        let mesh = layer.heldInt("mesh")
        if mesh > 0 {
            var wire = Path()
            for m in 1...mesh {
                let k = pow(Double(m) / Double(mesh + 1), 1.5)
                for i in 0...90 {
                    let t = Double(i) / 90, y = top(t), at = CGPoint(x: w * t, y: y + (h - y) * k)
                    if i == 0 { wire.move(to: at) } else { wire.addLine(to: at) }
                }
            }
            for j in 0..<(mesh * 3) {
                let t = (Double(j) + 0.5) / Double(mesh * 3)
                wire.move(to: CGPoint(x: w * t, y: top(t)))
                wire.addLine(to: CGPoint(x: w * t, y: h))
            }
            ctx.stroke(wire, with: .color(stroke.opacity(0.5)), style: StrokeStyle(lineWidth: 1, lineJoin: .round))
        }
        var edge = Path()
        for i in 0...90 {
            let t = Double(i) / 90
            if i == 0 { edge.move(to: CGPoint(x: 0, y: top(t))) } else { edge.addLine(to: CGPoint(x: w * t, y: top(t))) }
        }
        ctx.stroke(edge, with: .color(stroke), style: StrokeStyle(lineWidth: 1.5, lineJoin: .round))
    }

    /// Code falling in columns (Hackerman), each a trail fading up from a bright head; with `speed`,
    /// falling that many glyphs a second, each column at its own pace, and round again from the top.
    static let rain = SceneKind(name: "rain") { ctx, size, layer, time in
        let w = size.width, h = size.height
        let glyphs = Array(layer.string("glyphs")), color = layer.color("color"), speed = layer.held("speed")
        guard !glyphs.isEmpty else { return }
        let size = layer.held("size"), step = size * 1.25
        var code = Seeded(state: 1999)
        var x = size * 0.3
        while x < w {
            let length = 6 + Int(code.next() * 18)
            var head = h * (0.15 + code.next() * 0.95)
            if speed != 0 {
                let low = -step, span = h * 1.2 + Double(length) * step - low
                let fallen = (head - low + time * speed * step * (0.6 + 0.8 * fract(Double(length) * 0.618))).truncatingRemainder(dividingBy: span)
                head = low + (fallen < 0 ? fallen + span : fallen)
            }
            for i in 0..<length {
                let y = head - Double(length - 1 - i) * step
                let glyph = glyphs[Int(code.next() * Double(glyphs.count)) % glyphs.count]
                guard y > -step, y < h + step else { continue }
                let last = i == length - 1
                var cell = ctx
                cell.opacity = last ? 0.95 : 0.12 + 0.6 * pow(Double(i) / Double(length), 1.6)
                cell.draw(RainGlyphs.text(glyph, head: last, color: color, size: size, in: ctx), at: CGPoint(x: x, y: y))
            }
            x += size * (1.05 + code.next() * 0.5)
        }
    }

    /// Buildings along the bottom, left to right, with lit windows: `base` is the street, `rise` the tallest.
    static let skyline = SceneKind(name: "skyline") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let base = layer.held("base"), rise = layer.held("rise"), color = layer.color("color"), window = layer.color("window")
        var x = -w * 0.02
        var lots = Seeded(state: UInt64(truncatingIfNeeded: layer.heldInt("seed")))
        while x < w {
            let width = w * (0.06 + lots.next() * 0.09)
            let top = h * (base - rise * (0.3 + lots.next() * 0.7))
            ctx.fill(Path(CGRect(x: x, y: top, width: width, height: h - top)), with: .color(color))
            let pane = max(2, w * 0.008), step = pane * 2.6
            var wy = top + step
            while wy < h * base {
                var wx = x + step * 0.6
                while wx + pane < x + width - step * 0.4 {
                    if lots.next() < 0.22 {             // a few lit, softly, so cards over them stay calm
                        ctx.fill(Path(CGRect(x: wx, y: wy, width: pane, height: pane * 1.3)),
                                 with: .color(window.opacity(0.25 + lots.next() * 0.35)))
                    }
                    wx += step
                }
                wy += step * 1.3
            }
            x += width + w * 0.006
        }
        ctx.fill(Path(CGRect(x: 0, y: h * base, width: w, height: h * (1 - base))), with: .color(color))
    }
}

/// Rain's glyphs, laid out once each (glyph, head or trail, colour and size) rather than every frame:
/// falling code draws a few hundred a frame.
enum RainGlyphs {
    private struct Key: Hashable {
        let glyph: Character
        let head: Bool
        let color: Color
        let size: Double
    }

    nonisolated(unsafe) private static var laid: [Key: GraphicsContext.ResolvedText] = [:]
    private static let lock = NSLock()

    static func text(_ glyph: Character, head: Bool, color: Color, size: Double, in ctx: GraphicsContext) -> GraphicsContext.ResolvedText {
        let key = Key(glyph: glyph, head: head, color: color, size: size)
        lock.lock()
        defer { lock.unlock() }
        if let text = laid[key] { return text }
        if laid.count > 4000 { laid.removeAll() }      // themes changed many times over: start again
        let text = ctx.resolve(Text(String(glyph)).font(.system(size: size, weight: head ? .semibold : .regular, design: .monospaced))
                                .foregroundColor(head ? Color(white: 0.9).mix(with: color, by: 0.4) : color))
        laid[key] = text
        return text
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

/// Settings › Theme › Background, for the theme in use: its scene, on or off (named, not drawn: Settings draws
/// nothing that moves, channel 7777 [7779]). With Automatic, the day theme's and the night theme's switch
/// together, so it doesn't change with the time of day. Then Motion, for every theme on this device.
struct BackdropPicker: View {
    let keys: ThemeKeys
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let picked = look.known
        let theme = picked.resolved(scheme)
        let active = ActiveLook.shared
        BackdropSwitch(theme: theme, together: picked == .automatic ? [active.day.id, active.night.id] : [theme.id], keys: keys)
            .id(theme.id)
        MotionSwitch(keys: keys)
    }
}

private struct BackdropSwitch: View {
    let theme: Theme
    let together: [String]
    let keys: ThemeKeys
    @AppStorage private var on: Bool

    init(theme: Theme, together: [String], keys: ThemeKeys) {
        self.theme = theme
        self.together = together
        self.keys = keys
        _on = AppStorage(wrappedValue: Backdrop.defaultOn, Backdrop.key(theme.id))
    }

    var body: some View {
        if let scene = theme.scene {
            let set = { (value: Bool) in for t in together { UserDefaults.standard.set(value, forKey: Backdrop.key(t)) } }
            Toggle(isOn: Binding(get: { on }, set: set)) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Background")
                    Text(scene.caption).font(.caption).foregroundStyle(.secondary)
                }
            }
            .accessibilityIdentifier("background-switch")
            .themeStop(.background, keys, activate: { set(!on) })
        }
    }
}

/// Motion: scenes that move do, while they're on screen. Off with Reduce Motion or Low Power Mode, whatever it's set to.
private struct MotionSwitch: View {
    let keys: ThemeKeys
    @AppStorage(Backdrop.motionKey) private var motion = true
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled

    var body: some View {
        Toggle(isOn: $motion) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Motion")
                Text(reduceMotion ? "Still while Reduce Motion is on" : lowPower ? "Still in Low Power Mode" : "Scenes that move, while they're on screen")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityIdentifier("motion-switch")
        .themeStop(.motion, keys, activate: { motion.toggle() })
        .onReceive(NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange).receive(on: RunLoop.main)) { _ in
            lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        }
    }
}
