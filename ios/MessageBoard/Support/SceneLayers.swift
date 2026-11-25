import SwiftUI

// A theme's scene, as its file has it (MB-380, docs/dev/themes.md): its own sky, then `[[scene.layer]]`s
// drawn back to front, each by its kind. A kind's keys are in themes/schema.toml (`[layer.<kind>]`),
// which checks them and fills in their defaults; here a kind only draws. Today's kinds are in
// Backdrops.swift, the new ones in SceneKindsMore.swift. Shared with the Mac.

/// A colour from a theme file: "#RRGGBB", "#RRGGBBAA" (alpha last) or "system.<name>", the system's own.
struct ThemeColor: Equatable, Hashable {
    enum Spec: Equatable, Hashable {
        case rgba(UInt8, UInt8, UInt8, UInt8)
        case system(String)
    }

    let spec: Spec
    /// made once, so drawing a frame makes none
    let color: Color

    static let systemNames = ["red", "orange", "yellow", "green", "mint", "teal", "cyan", "blue", "indigo", "purple",
                              "pink", "brown", "gray"]

    init?(_ text: String) {
        if text.hasPrefix("system.") {
            let name = String(text.dropFirst(7))
            guard let color = ThemeColor.system(name) else { return nil }
            self.init(spec: .system(name), color: color)
            return
        }
        let digits = Array(text.utf8.dropFirst())
        guard text.hasPrefix("#"), digits.count == 6 || digits.count == 8, let v = UInt64(String(text.dropFirst()), radix: 16) else {
            return nil
        }
        let rgba = digits.count == 6 ? v << 8 | 0xFF : v
        self.init(r: UInt8(rgba >> 24 & 0xFF), g: UInt8(rgba >> 16 & 0xFF), b: UInt8(rgba >> 8 & 0xFF), a: UInt8(rgba & 0xFF))
    }

    init(r: UInt8, g: UInt8, b: UInt8, a: UInt8 = 255) {
        self.init(spec: .rgba(r, g, b, a),
                  color: Color(.sRGB, red: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255, opacity: Double(a) / 255))
    }

    private init(spec: Spec, color: Color) {
        self.spec = spec
        self.color = color
    }

    /// As a file writes it.
    var text: String {
        switch spec {
        case .system(let name): return "system.\(name)"
        case .rgba(let r, let g, let b, let a):
            let rgb = String(format: "#%02X%02X%02X", r, g, b)
            return a == 255 ? rgb : rgb + String(format: "%02X", a)
        }
    }

    static func == (a: ThemeColor, b: ThemeColor) -> Bool { a.spec == b.spec }
    func hash(into hasher: inout Hasher) { hasher.combine(spec) }

    private static func system(_ name: String) -> Color? {
        switch name {
        case "red": .red
        case "orange": .orange
        case "yellow": .yellow
        case "green": .green
        case "mint": .mint
        case "teal": .teal
        case "cyan": .cyan
        case "blue": .blue
        case "indigo": .indigo
        case "purple": .purple
        case "pink": .pink
        case "brown": .brown
        case "gray": .gray
        default: nil
        }
    }
}

/// A value of a layer's key, checked against its type in themes/schema.toml.
enum ThemeValue: Equatable {
    case number(Double)
    case int(Int)
    case bool(Bool)
    case string(String)
    case color(ThemeColor)
    case colors([ThemeColor])
    /// an optional colour left out (its default is "")
    case none
    /// a sky's gradient
    case stops([ThemeStop])
    /// its soft lights
    case glows([ThemeGlow])
    /// a scene's layers
    case layers([SceneLayer])
}

/// A stop of a sky's gradient: its colour, and where it is, 0 at the top to 1 at the bottom.
struct ThemeStop: Equatable {
    let color: ThemeColor
    let at: Double
}

/// A soft light at the top of a sky: its colour and its middle, as fractions of the sky.
struct ThemeGlow: Equatable {
    let color: ThemeColor
    let x: Double
    let y: Double
}

/// One `[[scene.layer]]`: its kind and its keys, checked, with every default filled in, so a kind's
/// `draw` reads them with the getters below and never needs a default of its own.
struct SceneLayer: Equatable {
    let kind: String
    var values: [String: ThemeValue]
    /// where it is in its file
    var line = 0

    init(kind: String, values: [String: ThemeValue], line: Int = 0) {
        self.kind = kind
        self.values = values
        self.line = line
    }

    /// A number (an integer counts).
    func number(_ key: String) -> Double {
        switch values[key] {
        case .number(let n): n
        case .int(let n): Double(n)
        default: 0
        }
    }

    func int(_ key: String) -> Int {
        switch values[key] {
        case .int(let n): n
        case .number(let n): Int(n)
        default: 0
        }
    }

    func bool(_ key: String) -> Bool {
        if case .bool(let b) = values[key] { return b }
        return false
    }

    func string(_ key: String) -> String {
        if case .string(let s) = values[key] { return s }
        return ""
    }

    /// A colour; clear if it's left out.
    func color(_ key: String) -> Color { colorIfAny(key) ?? .clear }

    /// An optional colour (`stroke`): nil when it's left out.
    func colorIfAny(_ key: String) -> Color? {
        switch values[key] {
        case .color(let c): c.color
        case .colors(let list): list.first?.color
        default: nil
        }
    }

    /// A colour or a list of them (`disc`): one colour is a list of one.
    func colors(_ key: String) -> [Color] {
        switch values[key] {
        case .color(let c): [c.color]
        case .colors(let list): list.map(\.color)
        default: []
        }
    }
}

/// A kind of scene layer: its name (a `[layer.<name>]` in themes/schema.toml, which has its keys) and how
/// it draws. `draw(ctx, size, layer, time)` paints one layer over what's below it; `time` is seconds
/// since the scene started moving, 0 for a still frame (Motion off, Reduce Motion, screenshots). It's
/// called each frame of a moving scene (at most 30 a second), so it makes nothing it can make once.
struct SceneKind {
    let name: String
    /// a soft picture of light (marble's paint): ThemeScene draws it on its own at half the screen's
    /// resolution, scaled up and added to what's below, for a third of the GPU (channel 3621 [12584])
    var soft = false
    let draw: (GraphicsContext, CGSize, SceneLayer, Double) -> Void
}

enum SceneKinds {
    /// Every kind, by name: today's (Backdrops.swift) and the new ones (SceneKindsMore.swift).
    static let all: [String: SceneKind] = Dictionary((today + more).map { ($0.name, $0) }, uniquingKeysWith: { a, _ in a })

    /// A scene: its sky top to bottom, then its layers back to front. A kind the app doesn't know (a file
    /// from a newer app) isn't drawn; the file check names it first.
    static func draw(sky: [Color], layers: [SceneLayer], in ctx: GraphicsContext, size: CGSize, time: Double) {
        ctx.fill(Path(CGRect(origin: .zero, size: size)),
                 with: .linearGradient(Gradient(colors: sky), startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)))
        draw(layers, in: ctx, size: size, time: time)
    }

    /// Layers back to front, over what's drawn already.
    static func draw(_ layers: [SceneLayer], in ctx: GraphicsContext, size: CGSize, time: Double) {
        for layer in layers {
            all[layer.kind]?.draw(ctx, size, layer, time)
        }
    }

    /// A scene's layers as ThemeScene draws them: each soft one on its own, the others together between them
    /// (the first run, drawn over the sky, can be empty).
    static func runs(_ layers: [SceneLayer]) -> [SceneRun] {
        var runs = [SceneRun(soft: false, layers: [])]
        for layer in layers {
            if all[layer.kind]?.soft == true {
                runs.append(SceneRun(soft: true, layers: [layer]))
            } else if runs[runs.count - 1].soft {
                runs.append(SceneRun(soft: false, layers: [layer]))
            } else {
                runs[runs.count - 1].layers.append(layer)
            }
        }
        return runs
    }
}

/// Layers drawn together: one soft layer, or the others between soft ones.
struct SceneRun {
    let soft: Bool
    var layers: [SceneLayer]
}
