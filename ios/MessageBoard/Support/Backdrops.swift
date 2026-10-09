import SwiftUI

// Background images (James, thread 649 [2054], [2059]: "similar to oura… each theme should have
// background either on or off"): every theme has a scene of its own, drawn here (so there's nothing
// to license), and a switch in Settings › Theme, off until you turn it on. On, the scene sits
// behind the top of Today, fading into the theme's sky under a veil so the rings stay readable; the
// lists below stay on the plain sky. Shared with the Mac.

enum Backdrop {
    static func key(_ theme: Look) -> String { "backgroundOn.\(theme.rawValue)" }

    /// The first build (9cbeccd) kept a choice per theme, and your photos: a theme set to its scene
    /// or a photo keeps its background on; the rest is cleared. Once.
    static func migrate() {
        let defaults = UserDefaults.standard
        guard !defaults.bool(forKey: "backgroundMigrated") else { return }
        for theme in Look.allCases {
            let old = "background.\(theme.rawValue)"
            if let choice = defaults.string(forKey: old), choice != "none" { defaults.set(true, forKey: key(theme)) }
            defaults.removeObject(forKey: old)
        }
        defaults.removeObject(forKey: "background.version")
        try? FileManager.default.removeItem(at: URL.applicationSupportDirectory.appending(path: "MessageBoard/backgrounds"))
        defaults.set(true, forKey: "backgroundMigrated")
    }
}

extension Look {
    /// The theme that's showing: Automatic is its day theme in light and its night theme in dark.
    func resolved(_ scheme: ColorScheme) -> Look { self == .automatic ? ActiveLook.shared.shown(scheme).look : self }

    /// Its scene's name.
    var sceneName: String {
        switch self {
        case .dawn: "Hills at sunrise"
        case .pulse, .automatic: "Night over the ridges"
        case .dusk: "Last light"
        case .aurora: "Northern lights"
        case .loft: "The city at night"
        case .hackerman: "Falling code"
        case .catppuccin: "Pastel hills"
        }
    }
}

/// Behind the top of Today: the theme's scene, if its background is on, fading into its sky.
/// Put it under the page and over the sky: `.background { TodayBackdrop() }.lookSky()`.
struct TodayBackdrop: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look

    var body: some View {
        let theme = look.resolved(scheme)
        BackdropLayer(theme: theme).id(theme)
            .onAppear { Backdrop.migrate() }
    }
}

private struct BackdropLayer: View {
    let theme: Look
    @AppStorage private var on: Bool

    init(theme: Look) {
        self.theme = theme
        _on = AppStorage(wrappedValue: false, Backdrop.key(theme))
    }

    var body: some View {
        GeometryReader { geo in
            if on {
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

/// A theme's scene under its veil: dark themes dim it, Dawn lightens it.
struct BackdropScene: View {
    let theme: Look
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        ThemeScene(theme: theme).overlay(scheme == .dark ? Color.black.opacity(0.18) : Color.white.opacity(0.25))
    }
}

/// A theme's scene, drawn: layered ridges under its sky, with stars at night, the sun low at dawn
/// and dusk, and the northern lights for Aurora. The same every time (no randomness at draw).
struct ThemeScene: View {
    let theme: Look
    @Environment(\.flavour) private var flavour
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let p = ScenePalette.of(theme, flavour: flavour)
        let layers = p.layers
        Canvas { ctx, size in
            SceneKinds.draw(sky: p.sky, layers: layers, in: ctx, size: size, time: 0)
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
    /// buildings along the bottom, with lit windows: `base` is the street, `rise` the tallest
    struct Skyline { let base: Double; let rise: Double; let color: Color; let window: Color }
    var skyline: Skyline? = nil
    /// code falling in columns (Hackerman): the glyphs' green, and how big
    struct Rain { let color: Color; let size: Double }
    var rain: Rain? = nil

    /// Its layers in today's draw order: sun, stars, ribbons, ridges, rain, skyline.
    var layers: [SceneLayer] {
        func c(_ color: Color) -> ThemeValue {
            let r = color.resolve(in: EnvironmentValues())
            func b(_ v: Float) -> UInt8 { UInt8(max(0, min(255, (Double(v) * 255).rounded()))) }
            return .color(ThemeColor(r: b(r.red), g: b(r.green), b: b(r.blue), a: b(r.opacity)))
        }
        var out: [SceneLayer] = []
        if let sun {
            out.append(SceneLayer(kind: "sun", values: ["x": .number(sun.at.x), "y": .number(sun.at.y), "size": .number(sun.size),
                                                        "disc": c(sun.disc), "glow": c(sun.glow), "stripes": .int(0)]))
        }
        if stars > 0 {
            out.append(SceneLayer(kind: "stars", values: ["count": .int(stars), "color": .color(ThemeColor("#FFFFFF")!), "seed": .int(7),
                                                          "twinkle": .bool(false)]))
        }
        for r in ribbons {
            out.append(SceneLayer(kind: "ribbon", values: ["y": .number(r.y), "depth": .number(r.depth), "phase": .number(r.phase),
                                                           "color": c(r.color), "drift": .number(0)]))
        }
        for r in ridges {
            out.append(SceneLayer(kind: "ridge", values: ["base": .number(r.base), "rise": .number(r.rise), "waves": .number(r.waves),
                                                          "phase": .number(r.phase), "top": c(r.top), "bottom": c(r.bottom),
                                                          "stroke": .none]))
        }
        if let rain {
            out.append(SceneLayer(kind: "rain", values: ["color": c(rain.color), "size": .number(rain.size), "speed": .number(0),
                                                         "glyphs": .string("ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾜﾝ0123456789Z:.=*+<>")]))
        }
        if let skyline {
            out.append(SceneLayer(kind: "skyline", values: ["base": .number(skyline.base), "rise": .number(skyline.rise),
                                                            "color": c(skyline.color), "window": c(skyline.window), "seed": .int(21)]))
        }
        return out
    }

    static func of(_ theme: Look, flavour: Catppuccin = .mocha) -> ScenePalette {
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
        case .catppuccin:                               // pastel hills in the flavour's own colours
            let f = flavour.palette, light = flavour == .latte
            let hill = { (color: Color, by: Double) in color.mix(with: f.base, by: by) }
            return ScenePalette(sky: [f.crust, f.base, f.mantle],
                                sun: Sun(at: UnitPoint(x: light ? 0.8 : 0.64, y: light ? 0.72 : 0.17), size: light ? 0.055 : 0.022,
                                         disc: light ? f.peach.mix(with: .white, by: 0.5) : f.rosewater,
                                         glow: (light ? f.peach : f.lavender).opacity(light ? 0.45 : 0.3)),
                                stars: light ? 0 : 60,
                                ridges: [Ridge(base: 0.62, rise: 0.1, waves: 5, phase: 1.4, top: hill(f.lavender, light ? 0.6 : 0.55), bottom: hill(f.lavender, light ? 0.75 : 0.7)),
                                         Ridge(base: 0.75, rise: 0.1, waves: 4, phase: 3.0, top: hill(f.mauve, light ? 0.55 : 0.5), bottom: hill(f.mauve, light ? 0.7 : 0.65)),
                                         Ridge(base: 0.88, rise: 0.08, waves: 3, phase: 4.9, top: hill(f.pink, light ? 0.5 : 0.45), bottom: hill(f.pink, light ? 0.65 : 0.6))])
        case .hackerman:
            return ScenePalette(sky: [c(0x021A0B), c(0x010C05), c(0x000000)], ridges: [],
                                rain: Rain(color: c(0x00FF41), size: 13))
        case .loft:                                     // from the studio's window: the city at night, the lamp's glow
            return ScenePalette(sky: [c(0x140E0A), c(0x2A1B12), c(0x6A4220)],
                                sun: Sun(at: UnitPoint(x: 0.1, y: 0.1), size: 0.12, disc: .clear, glow: c(0xFFB866).opacity(0.3)),
                                stars: 12,
                                ridges: [],
                                skyline: Skyline(base: 1.0, rise: 0.34, color: c(0x120B07), window: c(0xFFC877)))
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

/// Settings › Theme › Background, for the theme in use: its scene, on or off. With Automatic, the
/// day theme's and the night theme's switch together, so it doesn't change with the time of day.
struct BackdropPicker: View {
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(LookPick.dayKey) private var day = LookPick.day
    @AppStorage(LookPick.nightKey) private var night = LookPick.night
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let theme = look == .automatic ? (scheme == .dark ? night : day).look : look
        BackdropSwitch(theme: theme, together: look == .automatic ? [day.look, night.look] : [theme]).id(theme)
    }
}

private struct BackdropSwitch: View {
    let theme: Look
    let together: [Look]
    @AppStorage private var on: Bool

    init(theme: Look, together: [Look]) {
        self.theme = theme
        self.together = together
        _on = AppStorage(wrappedValue: false, Backdrop.key(theme))
    }

    var body: some View {
        Toggle(isOn: Binding(get: { on }, set: { value in
            for t in together { UserDefaults.standard.set(value, forKey: Backdrop.key(t)) }
        })) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Background")
                Text(theme.sceneName).font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityIdentifier("background-switch")
        .onAppear { Backdrop.migrate() }
        if on {
            BackdropScene(theme: theme)
                .frame(height: 120)
                .clipShape(RoundedRectangle(cornerRadius: Radius.card))
                .accessibilityHidden(true)
        }
    }
}
