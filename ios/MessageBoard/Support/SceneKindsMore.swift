import SwiftUI

// The scene layer kinds beyond today's (MB-381, docs/dev/themes.md › Scene layers): flow, grid,
// scanlines, waves, blobs, grain, pixels, marble. Each is a SceneKind (SceneLayers.swift) whose keys are a
// `[layer.<kind>]` in themes/schema.toml, which fills in their defaults. The theme gallery draws the same
// with the same numbers (docs/dev/tools/themes/scene.js), so keep the two in step. Shared with the Mac.
//
// A moving scene calls these up to 30 times a second: they keep to arithmetic, paths and gradients,
// and what can be made once (grain's tile) is made once.

extension SceneKinds {
    static let more = [flow, grid, scanlines, waves, blobs, grain, pixels, marble]

    /// Rings round a centre (often off the scene), glowing, coloured by angle (channel 5827 [6198]'s
    /// picture): `colors` spread over `sweep` degrees clockwise from `angle` (0 to the right, -90 straight
    /// up), then back to the first over the rest of the turn. Moving, they spread outward, `speed` rings a
    /// second, the first fading in and the last out.
    static let flow = SceneKind(name: "flow") { ctx, size, layer, time in
        let w = size.width, h = size.height
        let c = CGPoint(x: w * layer.held("x"), y: h * layer.held("y"))
        let inner = layer.held("inner"), gap = layer.held("gap"), rings = layer.heldInt("rings"), squash = layer.held("squash")
        let width = layer.held("width"), glow = layer.held("glow")
        let colors = layer.colors("colors"), sweep = layer.held("sweep") / 360
        let p = fract(time * layer.held("speed"))
        guard rings > 0, let first = colors.first else { return }
        var stops = colors.enumerated().map { k, color in
            Gradient.Stop(color: color, location: colors.count > 1 ? sweep * Double(k) / Double(colors.count - 1) : 0)
        }
        stops.append(.init(color: first, location: 1))
        let shading = GraphicsContext.Shading.conicGradient(Gradient(stops: stops), center: c, angle: .degrees(layer.held("angle")))
        func path(_ from: Int, _ to: Int) -> Path {
            var path = Path()
            for i in from..<to {
                let r = w * (inner + (Double(i) + p) * gap)
                path.addEllipse(in: CGRect(x: c.x - r, y: c.y - r * squash, width: r * 2, height: r * 2 * squash))
            }
            return path
        }
        // while they move, three strokes: the first ring fading in, the last fading out, the rest
        let groups: [(Int, Int, Double)] = p == 0 || rings < 2 ? [(0, rings, 1)]
            : [(0, 1, p), (1, rings - 1, 1), (rings - 1, rings, 1 - p)]
        var lit = ctx
        lit.blendMode = .plusLighter
        if glow > 0 {
            lit.drawLayer { layer in                // blurred as one, as a context's filters apply to each thing drawn
                layer.addFilter(.blur(radius: glow * 0.6))
                layer.drawLayer { layer in
                    for (a, b, alpha) in groups where b > a {
                        var ring = layer
                        ring.opacity = 0.45 * alpha
                        ring.stroke(path(a, b), with: shading, lineWidth: glow)
                    }
                }
            }
        }
        for (a, b, alpha) in groups where b > a {
            var ring = lit
            ring.opacity = alpha
            ring.stroke(path(a, b), with: shading, lineWidth: width)
        }
    }

    /// A floor of lines running to the horizon from a vanishing point at `x`, `spacing` apart along the
    /// bottom, with `rows` across; `floor` under them, and `glow` along the horizon and the lines. Moving,
    /// it comes toward you, `speed` rows a second.
    static let grid = SceneKind(name: "grid") { ctx, size, layer, time in
        let w = size.width, h = size.height
        let hy = h * layer.held("horizon"), vx = w * layer.held("x"), deep = h - hy
        let spacing = max(1, w * layer.held("spacing")), rows = layer.heldInt("rows"), line = layer.held("line")
        let p = fract(time * layer.held("speed"))
        let floor = CGRect(x: 0, y: hy, width: w, height: deep)
        let colors = layer.colors("floor")
        if colors.count == 1 {
            ctx.fill(Path(floor), with: .color(colors[0]))
        } else if colors.count > 1 {
            ctx.fill(Path(floor), with: .linearGradient(Gradient(colors: colors), startPoint: CGPoint(x: 0, y: hy), endPoint: CGPoint(x: 0, y: h)))
        }
        var lines = Path()
        for k in 0...max(0, rows) {                      // across, the nearer further apart
            let y = hy + deep / (Double(k) + 1 - p)
            if y > h + line { continue }
            lines.move(to: CGPoint(x: 0, y: y))
            lines.addLine(to: CGPoint(x: w, y: y))
        }
        let reach = Int((max(vx, w - vx) / spacing).rounded(.up)) * 4
        for k in -reach...reach {                         // toward the vanishing point
            lines.move(to: CGPoint(x: vx, y: hy))
            lines.addLine(to: CGPoint(x: vx + Double(k) * spacing * 4, y: hy + deep * 4))
        }
        func fade(_ color: Color) -> GraphicsContext.Shading {
            .linearGradient(Gradient(stops: [.init(color: color.opacity(0), location: 0), .init(color: color, location: 0.35),
                                             .init(color: color, location: 1)]),
                            startPoint: CGPoint(x: 0, y: hy), endPoint: CGPoint(x: 0, y: h))
        }
        if let glow = layer.colorIfAny("glow") {
            let band = CGRect(x: 0, y: hy - h * 0.08, width: w, height: h * 0.12)
            ctx.fill(Path(band), with: .linearGradient(Gradient(stops: [.init(color: glow.opacity(0), location: 0),
                                                                        .init(color: glow, location: 0.67),
                                                                        .init(color: glow.opacity(0), location: 1)]),
                                                       startPoint: CGPoint(x: 0, y: band.minY), endPoint: CGPoint(x: 0, y: band.maxY)))
            ctx.drawLayer { layer in
                layer.addFilter(.blur(radius: line * 2.5))
                layer.clip(to: Path(floor))
                layer.stroke(lines, with: fade(glow), lineWidth: line * 3)
            }
        }
        var on = ctx
        on.clip(to: Path(floor))
        on.stroke(lines, with: fade(layer.color("color")), lineWidth: line)
    }

    /// A CRT's lines, `spacing` apart and `weight` of each step thick (ruled paper's, thin and far apart);
    /// its aperture grille (`rgb`, red, green and blue stripes); a vignette; and, moving, a bright band
    /// rolling down, `roll` screens a second.
    static let scanlines = SceneKind(name: "scanlines") { ctx, size, layer, time in
        let w = size.width, h = size.height
        let spacing = layer.held("spacing"), weight = layer.held("weight")
        var lines = Path()
        var y = 0.0
        while y < h {
            lines.addRect(CGRect(x: 0, y: y, width: w, height: spacing * weight))
            y += spacing
        }
        ctx.fill(lines, with: .color(layer.color("color").opacity(layer.held("opacity"))))
        let rgb = layer.held("rgb")
        if rgb > 0 {
            var grille = ctx
            grille.blendMode = .multiply
            let third = spacing / 3
            for (n, tint) in grilleTints.enumerated() {
                var stripes = Path()
                var x = Double(n) * third
                while x < w {
                    stripes.addRect(CGRect(x: x, y: 0, width: third, height: h))
                    x += spacing
                }
                grille.fill(stripes, with: .color(tint.opacity(rgb * 0.5)))
            }
        }
        let roll = layer.held("roll")
        if roll != 0 {
            let y = fract(time * roll) * h * 1.3 - h * 0.15
            let band = CGRect(x: 0, y: y - h * 0.15, width: w, height: h * 0.3)
            ctx.fill(Path(band), with: .linearGradient(Gradient(colors: [.white.opacity(0), .white.opacity(0.05), .white.opacity(0)]),
                                                       startPoint: CGPoint(x: 0, y: band.minY), endPoint: CGPoint(x: 0, y: band.maxY)))
        }
        let vignette = layer.held("vignette")
        if vignette > 0 {
            let reach = hypot(w, h) / 2
            ctx.fill(Path(CGRect(origin: .zero, size: size)),
                     with: .radialGradient(Gradient(colors: [.black.opacity(0), .black.opacity(vignette)]),
                                           center: CGPoint(x: w / 2, y: h / 2), startRadius: reach * 0.45, endRadius: reach))
        }
    }

    /// `count` lines rippling across, from `top` to `bottom`, the lower ones larger (nearer), coloured
    /// along `color` top to bottom; with `fill`, each filled down to the bottom, a sea of layers. Moving,
    /// they roll, `speed` radians a second.
    static let waves = SceneKind(name: "waves") { ctx, size, layer, time in
        let w = size.width, h = size.height
        let n = layer.heldInt("count"), top = layer.held("top"), bottom = layer.held("bottom"), colors = rgba(layer, "color")
        let amp = h * layer.held("amplitude"), length = max(1, w * layer.held("length")), phase = layer.held("phase")
        let fill = layer.bool("fill"), line = layer.held("line"), s = time * layer.held("speed")
        guard !colors.isEmpty else { return }
        for i in 0..<max(0, n) {
            let u = n > 1 ? Double(i) / Double(n - 1) : 0
            let y0 = h * (top + (bottom - top) * u), a = amp * (0.5 + 0.5 * u)
            var path = Path()
            for k in 0...48 {
                let x = w * Double(k) / 48, th = 2 * .pi * x / length
                let y = y0 + a * (0.7 * sin(th + phase + Double(i) * 0.9 + s) + 0.3 * sin(th * 2.3 - phase * 1.3 + Double(i) * 2.1 - s * 1.6))
                if k == 0 { path.move(to: CGPoint(x: x, y: y)) } else { path.addLine(to: CGPoint(x: x, y: y)) }
            }
            let color = along(colors, u)
            if fill {
                path.addLine(to: CGPoint(x: w, y: h))
                path.addLine(to: CGPoint(x: 0, y: h))
                path.closeSubpath()
                ctx.fill(path, with: .color(color))
            } else {
                ctx.stroke(path, with: .color(color), lineWidth: line)
            }
        }
    }

    /// Discs of colour drifting up and down: `softness` 1 fades from the middle, 0 is a hard edge. With
    /// `goo` they merge like a lava lamp's wax: drawn blurred, cut at half strength, and filled with
    /// `colors` top to bottom.
    static let blobs = SceneKind(name: "blobs") { ctx, size, layer, time in
        let w = size.width, h = size.height
        let colors = layer.colors("colors"), count = layer.heldInt("count") > 0 ? layer.heldInt("count") : colors.count
        let radius = layer.held("size"), soft = layer.held("softness")
        let top = layer.held("top"), bottom = layer.held("bottom"), s = time * layer.held("speed")
        guard !colors.isEmpty else { return }
        var seed = Seeded(state: UInt64(truncatingIfNeeded: layer.heldInt("seed")))
        func each(_ draw: (CGPoint, Double, Color) -> Void) {
            for i in 0..<count {
                let bx = seed.next(), by = seed.next(), bs = seed.next(), ph = seed.next()
                let r = w * radius * (0.6 + 0.8 * bs)
                let cx = w * bx + w * 0.05 * sin(s * 0.7 * (0.5 + bs) + ph * 12)
                let cy = h * (top + (bottom - top) * by) + h * (bottom - top) * 0.25 * sin(s * (0.5 + ph) + ph * 2 * .pi)
                draw(CGPoint(x: cx, y: cy), r, colors[i % colors.count])
            }
        }
        var ctx = ctx
        ctx.blendMode = blend(layer.string("blend"))
        if layer.bool("goo") {
            ctx.drawLayer { wax in
                // a context's filters apply to each thing drawn (so the discs go in as one layer), the last
                // added first: blurred, then cut
                wax.drawLayer { shape in
                    shape.addFilter(.alphaThreshold(min: 0.5, color: .white))
                    shape.addFilter(.blur(radius: w * radius * 0.4))
                    shape.drawLayer { discs in
                        each { c, r, _ in discs.fill(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)), with: .color(.white)) }
                    }
                }
                wax.blendMode = .sourceAtop
                wax.fill(Path(CGRect(origin: .zero, size: size)),
                         with: .linearGradient(Gradient(colors: colors), startPoint: CGPoint(x: 0, y: h * top), endPoint: CGPoint(x: 0, y: h * bottom)))
            }
            return
        }
        each { c, r, color in
            ctx.fill(Path(ellipseIn: CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)),
                     with: .radialGradient(Gradient(stops: [.init(color: color, location: 0), .init(color: color, location: max(0.001, 1 - soft)),
                                                            .init(color: color.opacity(0), location: 1)]),
                                           center: c, startRadius: 0, endRadius: r))
        }
    }

    /// Film grain: a tile of noise in `color`, made once and laid over the scene, each speck `size`
    /// points. Moving, it jumps `speed` times a second.
    static let grain = SceneKind(name: "grain") { ctx, size, layer, time in
        let seed = layer.heldInt("seed"), cell = layer.held("size"), speed = layer.held("speed")
        guard case .color(let color) = layer.values["color"],
              let tile = GrainTile.of(.init(seed: seed, color: color, opacity: layer.held("opacity"))) else { return }
        var origin = CGPoint.zero
        if speed != 0 {
            let frame = Int((time * speed).truncatingRemainder(dividingBy: 1e9).rounded(.down))
            var jump = Seeded(state: UInt64(truncatingIfNeeded: seed &+ frame &* 7919))
            origin = CGPoint(x: jump.next() * Double(GrainTile.side) * cell, y: jump.next() * Double(GrainTile.side) * cell)
        }
        ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .tiledImage(tile, origin: origin, scale: cell))
    }

    /// A grid of dots (or squares) `spacing` apart over a band from `top` to `bottom`, each `from` of a
    /// step wide at the band's top and `to` at its bottom (a halftone), turned `angle` degrees and blended
    /// as `blend` says (two inks overprinting: multiply). Moving, a ripple runs through them.
    static let pixels = SceneKind(name: "pixels") { ctx, size, layer, time in
        let w = size.width, h = size.height
        var spacing = layer.held("spacing"), from = layer.held("from"), to = layer.held("to")
        let square = layer.string("shape") == "square", s = time * layer.held("speed")
        let top = h * layer.held("top"), bottom = h * layer.held("bottom")
        let angle = layer.held("angle") * .pi / 180, cosA = cos(angle), sinA = sin(angle)
        let reach = hypot(w, bottom - top) / 2
        spacing = max(spacing, reach / 250)              // at most 501 × 501 places to look at, however big the scene
        let cx = w / 2, cy = (top + bottom) / 2, n = Int((reach / spacing).rounded(.up))
        var dots = Path()
        for j in -n...n {
            for i in -n...n {
                let gx = Double(i) * spacing, gy = Double(j) * spacing
                let x = cx + gx * cosA - gy * sinA, y = cy + gx * sinA + gy * cosA
                if x < -spacing || x > w + spacing || y < top || y > bottom { continue }
                var d = spacing * (from + (to - from) * (bottom > top ? (y - top) / (bottom - top) : 0))
                if s != 0 { d *= 0.75 + 0.25 * sin((x + y) * 0.035 - s * 2 * .pi) }
                if d < 0.3 { continue }
                let cell = CGRect(x: x - d / 2, y: y - d / 2, width: d, height: d)
                if square { dots.addRect(cell) } else { dots.addEllipse(in: cell) }
            }
        }
        var ctx = ctx
        ctx.blendMode = blend(layer.string("blend"))
        ctx.fill(dots, with: .color(layer.color("color")))
    }

    /// Fluorescent paint folding through itself (Blacklight's: #youtube "ideas" 3621 [12493]), drawn by the
    /// GPU (Marble.metal, which scene.js's WebGL matches number for number). `colors` are its bands in order,
    /// `cover` how much of the scene is paint, `x` and `y` the point it folds round and `swirl` how hard,
    /// `calm` keeps the top dark. Its light adds to what's below, so the sky shows between the bands.
    /// Moving, it flows, `speed` a second. Its clock starts at 20 seconds, as the page James picked it
    /// from did, so its still frame is that page's first. Soft: a scene draws it at half resolution.
    static let marble = SceneKind(name: "marble", soft: true) { ctx, size, layer, time in
        let bands = rgba(layer, "colors")
        guard bands.count > 1, size.width > 0, size.height > 0 else { return }
        func dots(_ key: String) -> Shader.Argument {
            guard case .color(let c) = layer.values[key] else { return .float4(0, 0, 0, 0) }
            let v = c.components
            return .float4(v.x, v.y, v.z, v.w)
        }
        let seed = Double(layer.heldInt("seed"))
        let paint = ShaderLibrary.marble(
            .float4(size.width, size.height, (time + 20) * layer.held("speed"), layer.held("calm")),
            .float4(layer.held("scale"), layer.held("warp"), layer.held("sharp"), 0.75 - 0.5 * layer.held("cover")),
            .float4(layer.held("x"), layer.held("y"), layer.held("swirl"), layer.held("glow")),
            .float2(fract(seed * 0.618034) * 64, fract(seed * 0.414214) * 64),
            dots("specks"), dots("sparks"),
            .floatArray(bands.flatMap { [Float($0.x), Float($0.y), Float($0.z), Float($0.w)] }))
        var lit = ctx
        lit.blendMode = .plusLighter
        lit.fill(Path(CGRect(origin: .zero, size: size)), with: .style(paint))
    }

    // MARK: the kinds' helpers

    /// What's after the point: 0 up to 1, below zero too.
    static func fract(_ v: Double) -> Double { v - v.rounded(.down) }

    /// A layer's `blend`: normal, add (light adds up, for glows), screen or multiply (inks).
    private static func blend(_ name: String) -> GraphicsContext.BlendMode {
        switch name {
        case "add": .plusLighter
        case "screen": .screen
        case "multiply": .multiply
        default: .normal
        }
    }

    /// A CRT grille's red, green and blue.
    private static let grilleTints = [Color(.sRGB, red: 1, green: 0, blue: 0), Color(.sRGB, red: 0, green: 1, blue: 0),
                                 Color(.sRGB, red: 0, green: 0, blue: 1)]

    /// A colour key's colours as sRGB components 0 to 1, to go between them as a gradient does: a file's
    /// own bytes, or the system colour's.
    private static func rgba(_ layer: SceneLayer, _ key: String) -> [SIMD4<Double>] {
        let colors: [ThemeColor] = switch layer.values[key] {
        case .color(let c): [c]
        case .colors(let list): list
        default: []
        }
        return colors.map(\.components)
    }

    /// Along colours spread evenly, at u (0 to 1), in sRGB as a gradient goes.
    private static func along(_ colors: [SIMD4<Double>], _ u: Double) -> Color {
        var c = colors[0]
        if colors.count > 1 {
            let x = min(max(u, 0), 1) * Double(colors.count - 1)
            let i = min(colors.count - 2, Int(x))
            c = colors[i] + (colors[i + 1] - colors[i]) * (x - Double(i))
        }
        return Color(.sRGB, red: c.x, green: c.y, blue: c.z, opacity: c.w)
    }
}

extension SceneLayer {
    /// A number held to its key's min and max in themes/schema.toml (a nan to the min). The file checks
    /// refuse a number outside them, and a kind reads each one held again, from the same schema, so
    /// nothing that slips past (1e300, nan) can trap or hang a draw.
    func held(_ key: String) -> Double {
        let n = number(key)
        let (lo, hi) = bounds(key)
        return n.isNaN ? (lo.isFinite ? lo : 0) : min(max(n, lo), hi)
    }

    /// A whole number held the same way.
    func heldInt(_ key: String) -> Int {
        let (lo, hi) = bounds(key)
        let n: Double = switch values[key] {
        case .int(let i): Double(i)
        case .number(let d) where !d.isNaN: d
        default: 0
        }
        return Int(min(max(n, max(lo, -1e15)), min(hi, 1e15)))
    }

    private func bounds(_ key: String) -> (Double, Double) {
        let spec = (try? ThemeSchema.bundled.get())?.layers[kind]?.keys[key]
        return (spec?.min ?? -.infinity, spec?.max ?? .infinity)
    }
}

extension ThemeColor {
    /// Its red, green, blue and opacity, 0 to 1 (a system colour's as the system draws it in light).
    var components: SIMD4<Double> {
        switch spec {
        case .rgba(let r, let g, let b, let a): return SIMD4(Double(r), Double(g), Double(b), Double(a)) / 255
        case .system:
            let c = color.resolve(in: EnvironmentValues())
            return SIMD4(Double(c.red), Double(c.green), Double(c.blue), Double(c.opacity))
        }
    }
}

/// Grain's tile: `side` × `side` specks of a colour, each a random strength up to `opacity`, made once
/// for each seed, colour and opacity.
enum GrainTile {
    struct Key: Hashable {
        let seed: Int
        let color: ThemeColor
        let opacity: Double
    }

    static let side = 96
    nonisolated(unsafe) private static var made: [Key: Image] = [:]
    private static let lock = NSLock()

    static func of(_ key: Key) -> Image? {
        lock.lock()
        defer { lock.unlock() }
        if let tile = made[key] { return tile }
        let c = key.color.components
        var noise = Seeded(state: UInt64(truncatingIfNeeded: key.seed))
        var bytes = [UInt8](repeating: 0, count: side * side * 4)
        for i in 0..<(side * side) {
            let a = noise.next() * key.opacity * c.w
            bytes[i * 4] = UInt8((c.x * a * 255).rounded())        // premultiplied, as the context wants
            bytes[i * 4 + 1] = UInt8((c.y * a * 255).rounded())
            bytes[i * 4 + 2] = UInt8((c.z * a * 255).rounded())
            bytes[i * 4 + 3] = UInt8((a * 255).rounded())
        }
        guard let provider = CGDataProvider(data: Data(bytes) as CFData),
              let image = CGImage(width: side, height: side, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: side * 4,
                                  space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                  bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
                                  provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
        else { return nil }
        let tile = Image(decorative: image, scale: 1).interpolation(.none)
        made[key] = tile
        return tile
    }
}
