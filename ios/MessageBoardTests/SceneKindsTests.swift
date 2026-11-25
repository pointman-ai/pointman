import SwiftUI
import XCTest
import UIKit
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
            "marble": ["colors": cs("#1A1FFF", "#FF149E", "#FF6B0A"), "specks": c("#33FF59"), "speed": "0.0"],
        ]
    }()

    /// Each moving key, set: what moves the kind.
    private let moving: [(kind: String, key: String, value: String)] = [
        ("stars", "twinkle", "true"), ("ribbon", "drift", "0.8"), ("rain", "speed", "6.0"),
        ("flow", "speed", "0.3"), ("grid", "speed", "0.6"), ("scanlines", "roll", "0.2"),
        ("waves", "speed", "1.0"), ("blobs", "speed", "0.5"), ("grain", "speed", "12.0"), ("pixels", "speed", "0.5"),
        ("marble", "speed", "0.06"),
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
        XCTAssertEqual(Set(SceneKinds.more.map(\.name)), ["flow", "grid", "scanlines", "waves", "blobs", "grain", "pixels", "marble"])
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
            XCTAssertTrue(try frame(still, time: 0) == frame(still, time: 1.3), "\(m.kind) moved without \(m.key)")
            var values = needs[m.kind] ?? [:]
            values[m.key] = m.value
            let moves = try layer(m.kind, values)
            XCTAssertTrue(try frame(moves, time: 0) != frame(moves, time: 1.3), "\(m.kind).\(m.key) didn't move it")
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

    /// Marble's paint, drawn by the GPU: its keys do what they say. More `cover` is more paint, `calm` keeps
    /// the top dark, `specks` add light, another `seed` is another picture, and it flows by default
    /// (`speed` 0.06, so a file that leaves it out says `motion = true`).
    func testMarbleKeys() throws {
        let base = needs["marble"]!
        func with(_ more: [String: String]) throws -> SceneLayer { try layer("marble", base.merging(more) { $1 }) }
        func light(_ bytes: [UInt8], rows: Range<Int> = 0..<160) -> Int {
            rows.reduce(0) { sum, y in (0..<120).reduce(sum) { sum, x in let i = (y * 120 + x) * 4; return sum + Int(bytes[i]) + Int(bytes[i + 1]) + Int(bytes[i + 2]) } }
        }
        XCTAssertGreaterThan(lit(try frame(with(["cover": "1.0"]), time: 0)), lit(try frame(with(["cover": "0.0"]), time: 0)) + 2000)
        let top = 0..<40
        XCTAssertLessThan(light(try frame(with(["calm": "1.0"]), time: 0), rows: top),
                          light(try frame(with([:]), time: 0), rows: top) / 4, "calm keeps the top dark")
        XCTAssertGreaterThan(light(try frame(with([:]), time: 0)), light(try frame(with(["specks": "\"\""]), time: 0)), "specks add light")
        XCTAssertTrue(try frame(with(["seed": "1"]), time: 0) != frame(with([:]), time: 0), "another seed, another picture")
        XCTAssertEqual(try layer("marble", ["colors": "[\"#1A1FFF\", \"#FF149E\"]"]).number("speed"), 0.06)
    }

    /// Marble alone is soft (channel 3621 [12584]): ThemeScene draws it on its own at half resolution, and the
    /// other layers together between soft ones, the first run over the sky.
    func testSoftLayersDrawOnTheirOwn() throws {
        XCTAssertEqual(SceneKinds.all.values.filter(\.soft).map(\.name), ["marble"])
        let stars = try layer("stars", needs["stars"]!), marble = try layer("marble", needs["marble"]!)
        func shape(_ layers: [SceneLayer]) -> [String] {
            SceneKinds.runs(layers).map { ($0.soft ? "soft:" : "") + $0.layers.map(\.kind).joined(separator: ",") }
        }
        XCTAssertEqual(shape([]), [""], "one run, the sky's")
        XCTAssertEqual(shape([stars, stars]), ["stars,stars"])
        XCTAssertEqual(shape([marble]), ["", "soft:marble"])
        XCTAssertEqual(shape([stars, marble, stars, stars, marble]), ["stars", "soft:marble", "stars,stars", "soft:marble"])
    }

    /// Rain's glyphs, laid out once and kept, draw as they did laid out each time.
    func testRainKeepsItsGlyphs() throws {
        let rain = try layer("rain", needs["rain"]!)
        XCTAssertTrue(try frame(rain, time: 0) == frame(rain, time: 0))
    }

    /// Each kind reads every bounded number held to themes/schema.toml's own min and max: a layer with a
    /// value far past either end (or nan) draws just as at that end, and at once.
    func testEveryKindHoldsNumbersToTheSchema() throws {
        let schema = try ThemeSchema.bundled.get()
        for (kind, values) in needs {
            let base = try layer(kind, values)
            for (key, spec) in try XCTUnwrap(schema.layers[kind]).keys where spec.type == "number" || spec.type == "int" {
                let lo = try XCTUnwrap(spec.min, "\(kind).\(key) has no min"), hi = try XCTUnwrap(spec.max, "\(kind).\(key) has no max")
                func with(_ v: ThemeValue) -> SceneLayer { var l = base; l.values[key] = v; return l }
                let int = spec.type == "int"
                let ends: [(ThemeValue, ThemeValue)] = int
                    ? [(.int(Int.max), .int(Int(hi))), (.int(Int.min), .int(Int(lo)))]
                    : [(.number(1e300), .number(hi)), (.number(-1e300), .number(lo)), (.number(.nan), .number(lo))]
                for (far, end) in ends {
                    XCTAssertTrue(try frame(with(far), time: 1.3) == frame(with(end), time: 1.3), "\(kind).\(key): \(far) isn't held to \(end)")
                }
            }
        }
    }

    /// What once trapped or hung the draw on the main thread, then crash-looped from the cache (channel
    /// 5827 [6372]): the file check refuses each, and drawn anyway, each finishes.
    func testValuesThatHungOrTrappedAreRefusedAndDrawAtOnce() throws {
        let cases: [(String, [String: String])] = [
            ("grain", ["seed": "9223372036854775807", "speed": "1e300"]),
            ("grid", ["x": "1e300"]), ("grid", ["x": "1e9"]),
            ("pixels", ["top": "-1e30", "bottom": "1e30"]),
            ("rain", ["size": "0.0"]), ("rain", ["size": "-5.0"]),
            ("skyline", ["rise": "1e6"]),
        ]
        for (kind, bad) in cases {
            var values = needs[kind] ?? [:]
            values.merge(bad) { $1 }
            let keys = values.sorted { $0.key < $1.key }.map { "\($0.key) = \($0.value)" }.joined(separator: "\n")
            let text = "format = 1\n[theme]\nid = \"bad\"\nname = \"Bad\"\nsummary = \"x\"\nscheme = \"dark\"\n"
                + "[sky]\nstops = [{ color = \"#000000\", at = 0.0 }]\nsurface = \"#FFFFFF0E\"\nedge = \"#FFFFFF17\"\ntrack = \"#FFFFFF1A\"\n"
                + "[hues]\naccent = \"#FF2E97\"\nhighlight = \"#00E5FF\"\nseries = [\"#FF2E97\", \"#00E5FF\", \"#FFB000\"]\n"
                + "[scene]\ncaption = \"x\"\nsky = [\"#000000\", \"#000000\"]\n[[scene.layer]]\nkind = \"\(kind)\"\n\(keys)\n"
            if case .success = Theme.load(text, id: "bad", builtIn: false) { XCTFail("\(kind) \(bad): the check let it through") }

            var drawn = try layer(kind, needs[kind] ?? [:])
            for (key, v) in bad {
                drawn.values[key] = drawn.values[key].map { if case .int = $0 { return .int(Int(v) ?? Int.max) } else { return .number(Double(v)!) } }
            }
            let started = Date()
            _ = try frame(drawn, time: 1.3)
            XCTAssertLessThan(Date().timeIntervalSince(started), 2, "\(kind) \(bad)")
        }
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

/// How long each built-in theme's scene takes to draw (channel 9175: Settings › Theme froze on the iPhone as
/// Lava lamp's Background preview came on screen). A bench, not a check: it runs with
/// TEST_RUNNER_SCENE_BENCH set (`all`, or theme ids with commas), best on the simulator in Release, and prints
/// a SCENEBENCH line for each theme and size: on screen, moving as ThemeScene draws it, how much of the time
/// the main thread was busy and its longest busy stretch; off screen, each layer's frame and the whole scene's.
/// TEST_RUNNER_SCENE_BENCH_SECONDS sets how long each runs on screen (2 s), long enough to watch its GPU from outside.
@MainActor
final class SceneSpeedTests: XCTestCase {
    private struct Size {
        let name: String
        let size: CGSize
        let scale: CGFloat
    }

    /// Settings' preview (Background's row, 120 high), Today's (TodayBackdrop: 62% of an iPhone 17 Pro's
    /// 874), and an iPad's panes (PaneBackdrop: 55% of a 13" iPad's 1032)
    private let sizes = [Size(name: "preview", size: CGSize(width: 338, height: 120), scale: 3),
                         Size(name: "today", size: CGSize(width: 402, height: 542), scale: 3),
                         Size(name: "ipad", size: CGSize(width: 1376, height: 568), scale: 2)]

    private func themes() throws -> [Theme] {
        guard let pick = ProcessInfo.processInfo.environment["SCENE_BENCH"] else { throw XCTSkip("set TEST_RUNNER_SCENE_BENCH") }
        let ids = Set(pick.split(separator: ",").map(String.init))
        return ThemeRegistry(cache: nil).builtIns.filter { $0.scene != nil && (pick == "all" || ids.contains($0.id)) }
    }

    /// The main thread's busy time, from its run loop: each stretch from waking to waiting again.
    private final class MainLoad {
        var busy = 0.0, longest = 0.0, woke = 0.0
        private var observer: CFRunLoopObserver?

        func start() {
            busy = 0; longest = 0; woke = CACurrentMediaTime()
            let activities = CFRunLoopActivity.beforeWaiting.rawValue | CFRunLoopActivity.afterWaiting.rawValue
            observer = CFRunLoopObserverCreateWithHandler(nil, activities, true, 0) { [unowned self] _, activity in
                let now = CACurrentMediaTime()
                if activity == .afterWaiting {
                    woke = now
                } else if woke > 0 {
                    busy += now - woke
                    longest = max(longest, now - woke)
                    woke = 0
                }
            }
            CFRunLoopAddObserver(CFRunLoopGetMain(), observer, .commonModes)
        }

        func stop() {
            if woke > 0 { let now = CACurrentMediaTime(); busy += now - woke; longest = max(longest, now - woke) }
            if let observer { CFRunLoopRemoveObserver(CFRunLoopGetMain(), observer, .commonModes) }
            observer = nil
        }
    }

    /// Counts the frames a TimelineView beside the scene gets, on the same schedule as ThemeScene's: the
    /// frames a second the scene could have drawn.
    private final class Ticks {
        var count = 0
    }

    /// The scene moving on screen for `seconds`: the main thread's busy share, its longest stretch, and the
    /// frames a second it kept up.
    private func onScreen(_ theme: Theme, _ size: CGSize, seconds: Double) async throws -> (busy: Double, longest: Double, fps: Double) {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        UserDefaults.standard.set(true, forKey: Backdrop.motionKey)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(origin: .zero, size: size)
        window.windowLevel = .alert + 1
        let ticks = Ticks()
        window.rootViewController = UIHostingController(rootView: ThemeScene(theme: theme)
            .frame(width: size.width, height: size.height)
            .overlay(alignment: .topLeading) {
                TimelineView(.animation(minimumInterval: 1.0 / 30)) { context in
                    let _ = ticks.count += 1
                    Color.clear.frame(width: 1, height: 1)
                }
            }
            .environment(\.colorScheme, .dark)
            .environment(\.scenePhase, .active))         // a hosting controller outside an app's scene is in the background
        window.isHidden = false
        try await Task.sleep(for: .milliseconds(300))           // on screen, and moving
        let load = MainLoad()
        load.start()
        let started = CACurrentMediaTime(), ticked = ticks.count
        try await Task.sleep(for: .seconds(seconds))
        load.stop()
        let took = CACurrentMediaTime() - started, frames = ticks.count - ticked
        window.isHidden = true
        window.rootViewController = nil
        try await Task.sleep(for: .milliseconds(200))
        return (load.busy / took, load.longest, Double(frames) / took)
    }

    /// One frame of `layers` over the scene's sky, drawn off screen as ImageRenderer draws it: the median of
    /// `frames` frames' times, in ms.
    private func offScreen(_ sky: [Color], _ layers: [SceneLayer], _ size: Size, frames: Int = 5) -> Double {
        var times: [Double] = []
        for f in 0..<frames {
            let time = 0.7 + Double(f) * 0.4
            let renderer = ImageRenderer(content: Canvas { ctx, s in
                SceneKinds.draw(sky: sky, layers: layers, in: ctx, size: s, time: time)
            }.frame(width: size.size.width, height: size.size.height))
            renderer.scale = size.scale
            let started = CACurrentMediaTime()
            _ = renderer.cgImage.flatMap { $0.dataProvider?.data }.map(CFDataGetLength)   // its pixels: it draws when they're read
            times.append((CACurrentMediaTime() - started) * 1000)
        }
        return times.sorted()[times.count / 2]
    }

    /// Each built-in's scene still (Motion off), as the screen draws it at Today's size, into
    /// TEST_RUNNER_SCENE_STILLS (a folder) as <theme>.png: to compare builds.
    func testSceneStills() async throws {
        guard let folder = ProcessInfo.processInfo.environment["SCENE_STILLS"] else { throw XCTSkip("set TEST_RUNNER_SCENE_STILLS") }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        UserDefaults.standard.set(false, forKey: Backdrop.motionKey)
        defer { UserDefaults.standard.set(true, forKey: Backdrop.motionKey) }
        try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
        let size = sizes[1].size
        for theme in ThemeRegistry(cache: nil).builtIns where theme.scene != nil {
            let window = UIWindow(windowScene: scene)
            window.frame = CGRect(origin: .zero, size: size)
            window.windowLevel = .alert + 1
            window.rootViewController = UIHostingController(rootView: ThemeScene(theme: theme)
                .frame(width: size.width, height: size.height).environment(\.scenePhase, .active))
            window.isHidden = false
            try await Task.sleep(for: .milliseconds(400))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            try XCTUnwrap(image.pngData()).write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(theme.id).png"))
            window.isHidden = true
        }
    }

    func testSceneFrameTimes() async throws {
        let themes = try themes()
        let seconds = Double(ProcessInfo.processInfo.environment["SCENE_BENCH_SECONDS"] ?? "") ?? 2
        func ms(_ v: Double) -> String { String(format: "%.1f", v) }
        print("SCENEBENCH theme size onscreen-busy% onscreen-longest-ms onscreen-fps | offscreen-ms: all, then each layer")
        for theme in themes {
            let scene = try XCTUnwrap(theme.scene)
            for size in sizes {
                var line = "SCENEBENCH \(theme.id) \(size.name)"
                if size.name != "ipad" {               // the iPhone's screen is 3x; the iPad's own size runs off screen only
                    let (busy, longest, fps) = try await onScreen(theme, size.size, seconds: seconds)
                    line += " \(Int((busy * 100).rounded()))% \(ms(longest * 1000)) \(Int(fps.rounded()))fps"
                } else {
                    line += " - - -"
                }
                line += " | all \(ms(offScreen(scene.sky, scene.layers, size)))"
                line += " none \(ms(offScreen(scene.sky, [], size)))"
                for (i, layer) in scene.layers.enumerated() {
                    let goo = layer.kind == "blobs" && layer.bool("goo") ? "+goo" : ""
                    line += " \(i):\(layer.kind)\(goo) \(ms(offScreen(scene.sky, [layer], size)))"
                }
                print(line)
            }
        }
    }
}
