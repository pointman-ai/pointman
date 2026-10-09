import SwiftUI
import XCTest
@testable import MessageBoard

/// The scene layer kinds (MB-381; docs/dev/themes.md › Scene layers), each loaded from a theme file
/// through the app's loader: each draws something; each moving key moves the picture and nothing moves
/// without one; goo merges; and the built-in themes say `motion = true` exactly when a layer moves.
/// (ThemeTests checks the schema lists every kind, and that every built-in loads.)
@MainActor
final class SceneKindsTests: XCTestCase {
    /// A layer as a theme file would have it, loaded by the app's own loader (Themes.swift), so its
    /// defaults are the schema's: a minimal theme with a scene of just this layer.
    private func layer(_ kind: String, _ values: [String: String]) throws -> SceneLayer {
        let keys = values.sorted { $0.key < $1.key }.map { "\($0.key) = \($0.value)" }.joined(separator: "\n")
        let text = """
        format = 1
        [theme]
        id = "kinds"
        name = "Kinds"
        summary = "One layer"
        scheme = "dark"
        [sky]
        stops = [{ color = "#000000", at = 0.0 }, { color = "#000000", at = 1.0 }]
        surface = "#FFFFFF0E"
        edge = "#FFFFFF17"
        track = "#FFFFFF1A"
        [hues]
        accent = "#FF2E97"
        highlight = "#00E5FF"
        series = ["#FF2E97", "#00E5FF", "#FFB000"]
        [scene]
        caption = "One layer"
        sky = ["#000000", "#000000"]
        [[scene.layer]]
        kind = "\(kind)"
        \(keys)
        """
        switch Theme.load(text, id: "kinds", builtIn: false) {
        case .success(let theme): return try XCTUnwrap(theme.scene?.layers.first)
        case .failure(let problems):
            XCTFail("\(kind): \(problems.all.map(\.description).joined(separator: "; "))")
            throw XCTSkip()
        }
    }

    /// Each kind with what it needs: its required keys, picked to show on a black sky, as TOML.
    private let needs: [String: [String: String]] = {
        func c(_ hex: String) -> String { "\"\(hex)\"" }
        func cs(_ hex: String...) -> String { "[" + hex.map(c).joined(separator: ", ") + "]" }
        return [
            "sun": ["x": "0.5", "y": "0.5", "size": "0.1", "disc": cs("#FFE66D", "#FF2E97"), "glow": c("#FF2E9766"), "stripes": "5"],
            "stars": ["count": "120"],
            "ribbon": ["y": "0.1", "depth": "0.3", "phase": "1.0", "color": c("#4FE0A8")],
            "ridge": ["base": "0.7", "rise": "0.1", "waves": "4.0", "phase": "1.0", "top": c("#26385E"), "bottom": c("#1B2A49"),
                      "stroke": c("#00E5FF"), "mesh": "2"],
            "rain": ["color": c("#00FF41"), "size": "13.0"],
            "skyline": ["base": "1.0", "rise": "0.3", "color": c("#40302A"), "window": c("#FFC877")],
            "flow": ["x": "-0.3", "y": "0.6", "rings": "10", "colors": cs("#3046FF", "#46F0FF", "#FF6A2A"), "sweep": "180.0"],
            "grid": ["horizon": "0.5", "color": c("#FF2E97"), "glow": c("#FF2E97")],
            "scanlines": ["color": c("#FFFFFF"), "opacity": "0.5"],
            "waves": ["count": "5", "top": "0.3", "bottom": "0.8", "color": cs("#2DE2E6", "#FF6AD5")],
            "blobs": ["colors": cs("#FF5E3A", "#FF2E63"), "count": "6"],
            "grain": ["color": c("#FFFFFF"), "opacity": "0.3"],
            "pixels": ["color": c("#FFB000")],
        ]
    }()

    /// Each moving key, set: what moves the kind.
    private let moving: [(kind: String, key: String, value: String)] = [
        ("stars", "twinkle", "true"), ("ribbon", "drift", "0.8"), ("rain", "speed", "6.0"),
        ("flow", "speed", "0.3"), ("grid", "speed", "0.6"), ("scanlines", "roll", "0.2"),
        ("waves", "speed", "1.0"), ("blobs", "speed", "0.5"), ("grain", "speed", "12.0"), ("pixels", "speed", "0.5"),
    ]

    /// One frame of a layer over black, as RGBA bytes.
    private func frame(_ layer: SceneLayer, time: Double, size: CGSize = CGSize(width: 120, height: 160)) throws -> [UInt8] {
        let view = Canvas { ctx, size in
            SceneKinds.draw(sky: [.black, .black], layers: [layer], in: ctx, size: size, time: time)
        }
        .frame(width: size.width, height: size.height)
        let renderer = ImageRenderer(content: view)
        renderer.scale = 1
        let image = try XCTUnwrap(renderer.cgImage)
        var bytes = [UInt8](repeating: 0, count: image.width * image.height * 4)
        let drawn = bytes.withUnsafeMutableBytes { raw in
            CGContext(data: raw.baseAddress, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: image.width * 4,
                      space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
                .map { $0.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height)); return true } ?? false
        }
        XCTAssertTrue(drawn)
        return bytes
    }

    private func lit(_ bytes: [UInt8]) -> Int {
        stride(from: 0, to: bytes.count, by: 4).filter { bytes[$0] > 8 || bytes[$0 + 1] > 8 || bytes[$0 + 2] > 8 }.count
    }

    func testTheNewKinds() {
        XCTAssertEqual(Set(SceneKinds.more.map(\.name)), ["flow", "grid", "scanlines", "waves", "blobs", "grain", "pixels"])
        XCTAssertEqual(Set(needs.keys), Set(SceneKinds.all.keys), "a kind here for each kind there")
    }

    func testEachKindDrawsSomething() throws {
        for (kind, values) in needs {
            XCTAssertGreaterThan(lit(try frame(layer(kind, values), time: 0)), 20, "\(kind) drew nothing")
        }
    }

    func testMovingKeysMoveAndNothingElseDoes() throws {
        for m in moving {
            let still = try layer(m.kind, needs[m.kind] ?? [:])
            XCTAssertEqual(try frame(still, time: 0), try frame(still, time: 1.3), "\(m.kind) moved without \(m.key)")
            var values = needs[m.kind] ?? [:]
            values[m.key] = m.value
            let moves = try layer(m.kind, values)
            XCTAssertNotEqual(try frame(moves, time: 0), try frame(moves, time: 1.3), "\(m.kind).\(m.key) didn't move it")
        }
    }

    /// Goo merges discs that nearly touch, as a lava lamp's wax: seed 82's two blobs are 3.6 points apart
    /// (scene.js has the same numbers), and the point between them lights up with goo, not without.
    func testGooMergesBlobs() throws {
        var values = needs["blobs"]!
        values["count"] = "2"
        values["size"] = "0.2"
        values["softness"] = "0.0"
        values["seed"] = "82"
        func between(_ bytes: [UInt8]) -> Int { let i = (77 * 120 + 28) * 4; return Int(bytes[i]) + Int(bytes[i + 1]) + Int(bytes[i + 2]) }
        func centre(_ bytes: [UInt8]) -> Int { let i = (61 * 120 + 38) * 4; return Int(bytes[i]) + Int(bytes[i + 1]) + Int(bytes[i + 2]) }
        let apart = try frame(layer("blobs", values), time: 0)
        XCTAssertGreaterThan(centre(apart), 200, "a blob")
        XCTAssertLessThan(between(apart), 30, "and a gap")
        values["goo"] = "true"
        let merged = try frame(layer("blobs", values), time: 0)
        XCTAssertGreaterThan(between(merged), 200, "joined")
    }

    /// Rain's glyphs, laid out once and kept, draw as they did laid out each time.
    func testRainKeepsItsGlyphs() throws {
        let rain = try layer("rain", needs["rain"]!)
        XCTAssertEqual(try frame(rain, time: 0), try frame(rain, time: 0))
    }

    /// The built-in themes' scenes say `motion = true` exactly when one of their layers moves.
    func testBuiltInsSayWhenTheyMove() throws {
        let registry = ThemeRegistry(cache: nil)
        XCTAssertGreaterThanOrEqual(registry.builtIns.count, 23, "today's ten and MB-381's thirteen")
        for theme in registry.builtIns {
            guard let scene = theme.scene else { continue }
            let moves = scene.layers.contains { layer in
                moving.contains { m in
                    m.kind == layer.kind && (m.value == "true" ? layer.bool(m.key) : layer.number(m.key) != 0)
                }
            }
            XCTAssertEqual(scene.motion, moves, "\(theme.id): motion should be \(moves)")
        }
    }
}
