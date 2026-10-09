import SwiftUI

// Background images (James, thread 649 [2054], [2059]: "similar to oura… each theme should have
// background either on or off"): every theme has a scene of its own, drawn here (so there's nothing
// to license), and a switch in Settings › Theme, off until you turn it on. On, the scene sits
// behind the top of Today, fading into the theme's sky under a veil so the rings stay readable; the
// lists below stay on the plain sky. Since MB-380 a scene is its theme file's `[scene]`: a sky and
// layers, each drawn by its kind (SceneLayers.swift; today's kinds below). Scenes with layers that move
// do while Motion is on (Settings › Theme). Shared with the Mac.

enum Backdrop {
    /// A theme's Background switch, by its id.
    static func key(_ theme: String) -> String { "backgroundOn.\(theme)" }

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
        _on = AppStorage(wrappedValue: false, Backdrop.key(theme.id))
    }

    var body: some View {
        GeometryReader { geo in
            if on && theme.scene != nil {
                BackdropScene(theme: theme)
                    .frame(width: geo.size.width, height: min(geo.size.height * 0.62, 620))
                    .clipped()
                    .mask(LinearGradient(stops: [.init(color: .black, location: 0), .init(color: .black, location: 0.7),
                                                 .init(color: .clear, location: 1)], startPoint: .top, endPoint: .bottom))
            }
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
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
            Group {
                if moving {
                    TimelineView(.animation(minimumInterval: 1.0 / 30)) { context in
                        Self.canvas(scene, time: context.date.timeIntervalSince(start))
                    }
                } else {
                    Self.canvas(scene, time: 0)
                }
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

    static func canvas(_ scene: ScenePalette, time: Double) -> some View {
        Canvas { ctx, size in
            SceneKinds.draw(sky: scene.sky, layers: scene.layers, in: ctx, size: size, time: time)
        }
    }
}

// Today's kinds of scene layer (docs/dev/themes.md › Scene layers): their keys are in themes/schema.toml.

extension SceneKinds {
    static let today = [sun, stars, ribbon, ridge, rain, skyline]

    /// A low sun or moon with its glow.
    static let sun = SceneKind(name: "sun") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let r = w * layer.number("size")
        let c = CGPoint(x: w * layer.number("x"), y: h * layer.number("y"))
        let glow = layer.color("glow")
        ctx.fill(Path(ellipseIn: CGRect(x: c.x - r * 3, y: c.y - r * 3, width: r * 6, height: r * 6)),
                 with: .radialGradient(Gradient(colors: [glow, glow.opacity(0)]), center: c, startRadius: 0, endRadius: r * 3))
        ctx.fill(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)),
                 with: .color(layer.colors("disc").first ?? .clear))
    }

    /// Stars in the top 60%.
    static let stars = SceneKind(name: "stars") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let color = layer.color("color")
        var seed = Seeded(state: UInt64(truncatingIfNeeded: layer.int("seed")))
        for _ in 0..<max(0, layer.int("count")) {
            let x = seed.next() * w, y = seed.next() * h * 0.6, d = 0.6 + seed.next() * 1.4
            ctx.fill(Path(ellipseIn: CGRect(x: x, y: y, width: d, height: d)), with: .color(color.opacity(0.3 + seed.next() * 0.55)))
        }
    }

    /// A band of northern lights.
    static let ribbon = SceneKind(name: "ribbon") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let y = layer.number("y"), depth = layer.number("depth"), phase = layer.number("phase"), color = layer.color("color")
        ctx.drawLayer { ctx in
            ctx.addFilter(.blur(radius: w * 0.05))
            var band = Path()
            let top = { (t: Double) in h * (y + 0.05 * sin(t * 7 + phase) + 0.03 * sin(t * 13)) }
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

    /// A range of hills: `base` is where it sits (0 top, 1 bottom), `rise` how high its peaks go.
    static let ridge = SceneKind(name: "ridge") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let base = layer.number("base"), rise = layer.number("rise"), waves = layer.number("waves"), phase = layer.number("phase")
        var path = Path()
        path.move(to: CGPoint(x: 0, y: h))
        for i in 0...90 {
            let t = Double(i) / 90
            let y = h * (base - rise * (0.6 * sin(t * waves + phase) + 0.3 * sin(t * waves * 2.3 + phase * 1.7)
                                        + 0.1 * sin(t * waves * 5.1)))
            path.addLine(to: CGPoint(x: w * t, y: y))
        }
        path.addLine(to: CGPoint(x: w, y: h))
        path.closeSubpath()
        ctx.fill(path, with: .linearGradient(Gradient(colors: [layer.color("top"), layer.color("bottom")]),
                                             startPoint: CGPoint(x: 0, y: h * (base - rise)), endPoint: CGPoint(x: 0, y: h)))
    }

    /// Code falling in columns (Hackerman), each a trail fading up from a bright head.
    static let rain = SceneKind(name: "rain") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let glyphs = Array(layer.string("glyphs")), color = layer.color("color")
        guard !glyphs.isEmpty else { return }
        let size = layer.number("size"), step = size * 1.25
        var code = Seeded(state: 1999)
        var x = size * 0.3
        while x < w {
            let length = 6 + Int(code.next() * 18)
            let head = h * (0.15 + code.next() * 0.95)
            for i in 0..<length {
                let y = head - Double(length - 1 - i) * step
                let glyph = glyphs[Int(code.next() * Double(glyphs.count)) % glyphs.count]
                guard y > -step, y < h + step else { continue }
                let last = i == length - 1
                var cell = ctx
                cell.opacity = last ? 0.95 : 0.12 + 0.6 * pow(Double(i) / Double(length), 1.6)
                cell.draw(Text(String(glyph)).font(.system(size: size, weight: last ? .semibold : .regular, design: .monospaced))
                            .foregroundColor(last ? Color(white: 0.9).mix(with: color, by: 0.4) : color),
                          at: CGPoint(x: x, y: y))
            }
            x += size * (1.05 + code.next() * 0.5)
        }
    }

    /// Buildings along the bottom, left to right, with lit windows: `base` is the street, `rise` the tallest.
    static let skyline = SceneKind(name: "skyline") { ctx, size, layer, _ in
        let w = size.width, h = size.height
        let base = layer.number("base"), rise = layer.number("rise"), color = layer.color("color"), window = layer.color("window")
        var x = -w * 0.02
        var lots = Seeded(state: UInt64(truncatingIfNeeded: layer.int("seed")))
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

/// A fixed sequence of numbers in 0..<1, so stars land in the same places every time.
struct Seeded {
    var state: UInt64
    mutating func next() -> Double {
        state = state &* 6364136223846793005 &+ 1442695040888963407
        return Double(state >> 11) / Double(1 << 53)
    }
}

/// Settings › Theme › Background, for the theme in use: its scene, on or off. With Automatic, the
/// day theme's and the night theme's switch together, so it doesn't change with the time of day. Then
/// Motion, for every theme on this device.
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
        _on = AppStorage(wrappedValue: false, Backdrop.key(theme.id))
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
            if on {
                BackdropScene(theme: theme)
                    .frame(height: 120)
                    .clipShape(RoundedRectangle(cornerRadius: Radius.card))
                    .accessibilityHidden(true)
            }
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
