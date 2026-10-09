import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Themes as files (MB-380, docs/dev/themes.md): the TOML reader, the checks themes/schema.toml drives,
/// the built-ins the apps come with, yours from core (a fake source), and the settings moved from before.
/// Nothing here reads or writes the app's own settings or files. Compiled into the Mac's tests too.
final class ThemeTests: XCTestCase {
    // MARK: TOML

    func testTOMLReadsWhatThemesUse() throws {
        let t = try TOML.parse("""
        # a comment
        format = 1
        name = "Outrun \\"neon\\" \\u00E9"   # after a value
        literal = 'C:\\no\\escapes'

        [sky]
        stops = [
          { color = "#13223F", at = 0.0 },   # one
          { color = "#030408", at = 1 },
        ]
        keys.id = { type = "id", required = true }
        on = true
        big = 1_000
        tiny = -2.5e-1

        [[scene.layer]]
        kind = "sun"

        [[scene.layer]]
        kind = "stars"
        count = 130
        """)
        XCTAssertEqual(t["format"], .int(1))
        XCTAssertEqual(t["name"], .string("Outrun \"neon\" é"))
        XCTAssertEqual(t["literal"], .string("C:\\no\\escapes"))
        guard case .table(let sky)? = t["sky"], case .array(let stops)? = sky["stops"], case .table(let keys)? = sky["keys"],
              case .table(let id)? = keys["id"] else { return XCTFail("sky") }
        XCTAssertEqual(stops.count, 2)
        guard case .table(let last) = stops[1] else { return XCTFail("a stop") }
        XCTAssertEqual(last["at"], .int(1))
        XCTAssertEqual(id["required"], .bool(true))
        XCTAssertEqual(sky["big"], .int(1000))
        XCTAssertEqual(sky["tiny"], .float(-0.25))
        XCTAssertEqual(sky.line("on"), 12)
        guard case .table(let scene)? = t["scene"], case .array(let layers)? = scene["layer"], case .table(let stars) = layers[1] else {
            return XCTFail("layers")
        }
        XCTAssertEqual(layers.count, 2)
        XCTAssertEqual(stars["count"], .int(130))
        XCTAssertEqual(stars.line, 19)
        XCTAssertEqual(stars.line("count"), 21)
    }

    func testTOMLProblemsNameTheLine() {
        func problem(_ text: String) -> TOMLError? {
            do { _ = try TOML.parse(text); return nil } catch { return error as? TOMLError }
        }
        XCTAssertEqual(problem("a = 1\nb = \"open\nc = 2")?.line, 2)
        XCTAssertEqual(problem("a = 1\na = 2")?.line, 2)
        XCTAssertEqual(problem("a = 1\n\nb 2")?.line, 3)
        XCTAssertEqual(problem("a = nope")?.line, 1)
        XCTAssertEqual(problem("[t]\nx = 1\n[t]\ny = 2")?.line, 3)
        XCTAssertEqual(problem("x = [1, 2\ny = 3")?.line, 2)
        XCTAssertEqual(problem("x = 1 2")?.line, 1)
        XCTAssertEqual(problem("a = 1\nb = 2\nc = 1.")?.message, "1. isn't a number")
    }

    // MARK: the schema and the built-ins

    func testSchemaHasEveryKind() throws {
        let schema = try ThemeSchema.bundled.get()
        XCTAssertEqual(Set(schema.sections.keys), ["theme", "sky", "hues", "syntax", "terminal", "scene"])
        XCTAssertTrue(schema.sections["theme"]!.required)
        XCTAssertFalse(schema.sections["scene"]!.required)
        // every kind the schema has draws, and every kind that draws is in the schema
        XCTAssertEqual(Set(schema.layers.keys), Set(SceneKinds.all.keys))
        XCTAssertTrue(Set(["sun", "stars", "ribbon", "ridge", "rain", "skyline"]).isSubset(of: Set(schema.layers.keys)))
    }

    func testEveryBuiltInLoads() throws {
        let folder = try XCTUnwrap(ThemeRegistry.folder)
        let files = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "toml" && $0.lastPathComponent != "schema.toml" }
        XCTAssertGreaterThanOrEqual(files.count, 10)
        for file in files {
            let id = file.deletingPathExtension().lastPathComponent
            switch Theme.load(try String(contentsOf: file, encoding: .utf8), id: id, builtIn: true) {
            case .success(let theme): XCTAssertEqual(theme.id, id)
            case .failure(let problems): XCTFail("\(id).toml: \(problems.all.map(\.description).joined(separator: "; "))")
            }
        }
        let registry = ThemeRegistry(cache: nil)
        XCTAssertEqual(registry.builtIns.count, files.count, "each loads")
        XCTAssertEqual(registry.theme("dawn")?.scheme, .light, "Automatic's by day")
        XCTAssertEqual(registry.theme("pulse")?.scheme, .dark, "and by night")
        XCTAssertEqual(Array(registry.builtIns.map(\.id).prefix(10)),
                       ["dawn", "pulse", "dusk", "aurora", "loft", "hackerman",
                        "catppuccin-latte", "catppuccin-frappe", "catppuccin-macchiato", "catppuccin-mocha"])
    }

    /// Today's themes as they were in Looks.swift and Backdrops.swift, spot-checked (the renders compare
    /// them whole).
    func testTodaysThemesAsTheyWere() throws {
        let registry = ThemeRegistry(cache: nil)
        func theme(_ id: String) throws -> Theme { try XCTUnwrap(registry.theme(id), id) }
        let kinds = { (id: String) in try theme(id).scene?.layers.map(\.kind) ?? [] }
        XCTAssertEqual(try kinds("dawn"), ["sun", "ridge", "ridge", "ridge"])
        XCTAssertEqual(try kinds("pulse"), ["sun", "stars", "ridge", "ridge", "ridge"])
        XCTAssertEqual(try kinds("aurora"), ["stars", "ribbon", "ribbon", "ribbon", "ridge", "ridge", "ridge"])
        XCTAssertEqual(try kinds("loft"), ["sun", "stars", "skyline"])
        XCTAssertEqual(try kinds("hackerman"), ["rain"])
        XCTAssertEqual(try kinds("catppuccin-latte"), ["sun", "ridge", "ridge", "ridge"])
        XCTAssertEqual(try kinds("catppuccin-mocha"), ["sun", "stars", "ridge", "ridge", "ridge"])

        let stars = try XCTUnwrap(try theme("pulse").scene?.layers[1])
        XCTAssertEqual(stars.values, ["count": .int(130), "color": .color(ThemeColor("#FFFFFF")!), "seed": .int(7), "twinkle": .bool(false)],
                       "defaults filled in")
        let ribbon = try XCTUnwrap(try theme("aurora").scene?.layers[1])
        XCTAssertEqual(ribbon.values["color"], .color(ThemeColor("#4FE0A8D9")!), "#4FE0A8 at 0.85")
        XCTAssertEqual(ribbon.number("depth"), 0.36)
        XCTAssertEqual(try theme("hackerman").font, .monospaced)
        XCTAssertNil(try theme("pulse").font)
        XCTAssertEqual(try theme("dusk").unlock?.of, 7)
        XCTAssertEqual(try theme("aurora").unlock?.count, \ThemeProgress.daysOnBoard as KeyPath<ThemeProgress, Int>)
        XCTAssertNil(try theme("hackerman").unlock)
        XCTAssertEqual(try theme("dawn").syntax, .githubLight, "left out: GitHub's by scheme")
        XCTAssertEqual(try theme("pulse").syntax, .githubDark)
        XCTAssertEqual(try theme("catppuccin-mocha").syntax.keyword.resolve(in: EnvironmentValues()),
                       Sky.hex(0xCBA6F7).resolve(in: EnvironmentValues()), "its mauve")
        XCTAssertEqual(try theme("catppuccin-mocha").family, "catppuccin")
        XCTAssertNil(try theme("loft").terminal, "today's dark terminal")
    }

    // MARK: a file's problems

    /// A theme with everything it needs, to break one piece at a time.
    private func file(_ change: (inout String) -> Void = { _ in }) -> String {
        var text = """
        format = 1

        [theme]
        id = "neon"
        name = "Neon"
        summary = "A test"
        scheme = "dark"

        [sky]
        stops = [{ color = "#000000", at = 0 }, { color = "#111111", at = 1 }]
        surface = "#FFFFFF0E"
        edge = "#FFFFFF17"
        track = "#FFFFFF1A"

        [hues]
        accent = "#FF2E97"
        highlight = "#00E5FF"
        series = ["#FF2E97", "#00E5FF", "system.teal"]

        [scene]
        caption = "Stars"
        sky = ["#000000", "#111111"]

        [[scene.layer]]
        kind = "stars"
        count = 40
        """
        change(&text)
        return text
    }

    private func problems(_ text: String, id: String? = "neon") -> [String] {
        switch Theme.load(text, id: id, builtIn: false) {
        case .success: return []
        case .failure(let p): return p.all.map(\.description)
        }
    }

    func testAGoodFileLoads() throws {
        let theme = try Theme.load(file(), id: "neon", builtIn: false).get()
        XCTAssertEqual(theme.name, "Neon")
        XCTAssertEqual(theme.order, 100, "the default")
        XCTAssertEqual(theme.hues.series.count, 3)
        XCTAssertEqual(theme.hues.alert, .red, "system.red, the default")
        XCTAssertEqual(theme.scene?.layers.first?.int("seed"), 7)
        XCTAssertFalse(theme.builtIn)
    }

    func testATerminalOfItsOwn() throws {
        let colours = (0..<16).map { String(format: "\"#%02X%02X%02X\"", $0 * 16, $0 * 8, 255 - $0 * 16) }
        let terminal = { (palette: [String]) in
            self.file { $0 = $0.replacingOccurrences(of: "[scene]", with: """
            [terminal]
            background = "#0E1015"
            foreground = "#E8E9EC"
            cursor = "#FF2E97"
            selection = "#FF2E9740"
            palette = [\(palette.joined(separator: ", "))]

            [scene]
            """) }
        }
        let theme = try Theme.load(terminal(colours), id: "neon", builtIn: false).get()
        XCTAssertEqual(theme.terminal?.selection, ThemeColor("#FF2E9740"))
        XCTAssertEqual(theme.terminal?.palette?.count, 16)
        XCTAssertEqual(theme.terminal?.palette?[1], ThemeColor("#1008EF"))
        XCTAssertEqual(problems(terminal(Array(colours.prefix(15)))), ["line 25: terminal.palette has 15 colours; it takes at least 16"])
        XCTAssertEqual(TerminalPalette.terminalApp.count, 16, "Terminal.app's, put back after a theme's")
    }

    func testEveryProblemNamesItsKeyAndLine() {
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "accent =", with: "acent =") }),
                       ["line 15: hues.accent is missing", "line 16: hues.acent isn't a key [hues] has"])
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "\"#FFFFFF17\"", with: "\"white\"") }),
                       ["line 12: sky.edge \"white\" isn't a colour: \"#RRGGBB\", \"#RRGGBBAA\" or \"system.<name>\" (red, orange, yellow, green, mint, teal, cyan, blue, indigo, purple, pink, brown, gray)"])
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "name = \"Neon\"\n", with: "") }), ["line 3: theme.name is missing"])
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "count = 40", with: "count = \"many\"") }),
                       ["line 26: scene.layer[1].count should be a whole number, not a string"])
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "kind = \"stars\"", with: "kind = \"comets\"") }),
                       ["line 25: scene.layer[1]: \"comets\" isn't a kind of layer: one of \(ThemeSchemaKinds.list)"])
        XCTAssertEqual(problems(file { $0 += "\n[[scene.layer]]\nkind = \"ridge\"\nbase = 0.5\n" }).first,
                       "line 27: scene.layer[2].bottom is missing")
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: ", \"system.teal\"]", with: "]") }),
                       ["line 18: hues.series has 2 colours; it takes at least 3"])
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "scheme = \"dark\"", with: "scheme = \"dim\"") }),
                       ["line 7: theme.scheme is \"dim\"; it can be \"light\" or \"dark\""])
        XCTAssertEqual(problems(file { $0 += "\n[extra]\nx = 1\n" }), ["line 27: extra isn't a key or section a theme has"])
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "format = 1", with: "format = 2") }),
                       ["line 1: format is 2; it can be 1"])
        XCTAssertEqual(problems(file(), id: "other"), ["line 1: theme.id is \"neon\", but the file is other.toml: they have to match"])
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "[hues]", with: "[hues") }).first?.hasPrefix("line 15:"), true)
        XCTAssertEqual(problems(file { $0 += "\nunlock = \"days_in_a_row:7\"" }), ["line 27: scene.layer[1].unlock isn't a key a stars layer has"],
                       "an unlock goes under [theme], not after the last table")
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "scheme = \"dark\"", with: "scheme = \"dark\"\nunlock = \"weeks:2\"") }),
                       ["line 8: theme.unlock \"weeks:2\" isn't an unlock: \"days_in_a_row:N\", \"days_on_board:N\" or \"decisions_answered:N\""])
    }

    func testColours() {
        XCTAssertEqual(ThemeColor("#FF2E97")?.spec, .rgba(0xFF, 0x2E, 0x97, 0xFF))
        XCTAssertEqual(ThemeColor("#FF2E9740")?.spec, .rgba(0xFF, 0x2E, 0x97, 0x40))
        XCTAssertEqual(ThemeColor("system.teal")?.spec, .system("teal"))
        XCTAssertEqual(ThemeColor("system.teal")?.color, .teal)
        for bad in ["#FFF", "FF2E97", "#GG2E97", "red", "system.magenta", "#FF2E9740FF"] { XCTAssertNil(ThemeColor(bad), bad) }
        XCTAssertEqual(ThemeColor("#ff2e9740")?.text, "#FF2E9740")
        XCTAssertEqual(ThemeColor("#FF2E97FF")?.text, "#FF2E97")
    }

    // MARK: yours, from core

    struct FakeThemes: ThemesSource {
        var got: Result<YourThemes?, Error>
        func myThemes() async throws -> YourThemes? { try got.get() }
    }

    func testYoursFromCore() async throws {
        let registry = ThemeRegistry(cache: nil)
        let good = file().replacingOccurrences(of: "\"neon\"", with: "\"mine\"").replacingOccurrences(of: "\"Neon\"", with: "\"Mine\"")
        let broken = file().replacingOccurrences(of: "\"neon\"", with: "\"broken\"").replacingOccurrences(of: "count = 40", with: "count = -1")
        let taken = file().replacingOccurrences(of: "\"neon\"", with: "\"pulse\"")
        let yours = YourThemes(version: 3, themes: [.init(id: "mine", toml: good), .init(id: "broken", toml: broken),
                                                    .init(id: "pulse", toml: taken)])
        await registry.refresh(FakeThemes(got: .success(yours)), force: true)
        XCTAssertEqual(registry.yours.map(\.id), ["mine"])
        XCTAssertEqual(registry.version, 3)
        XCTAssertEqual(registry.troubles.map(\.id), ["broken", "pulse"])
        XCTAssertEqual(registry.troubles[0].problems.description, "line 26: scene.layer[1].count is -1; it can't be under 0")
        XCTAssertTrue(registry.troubles[1].problems.description.contains("a built-in theme's id"))
        XCTAssertEqual(registry.theme("mine")?.name, "Mine")
        XCTAssertEqual(registry.theme("pulse")?.builtIn, true, "a built-in stays itself")
        XCTAssertEqual(registry.all.last?.id, "mine", "yours after the built-ins")
        XCTAssertEqual(ThemeEntry.list(registry).last?.id, "trouble:pulse", "and yours that don't load, last")

        await registry.refresh(FakeThemes(got: .failure(URLError(.notConnectedToInternet))), force: true)
        XCTAssertEqual(registry.yours.map(\.id), ["mine"], "offline: kept")
        await registry.refresh(FakeThemes(got: .success(nil)), force: true)
        XCTAssertEqual(registry.yours, [], "a 404: core has no themes routes yet, so none")
        XCTAssertEqual(registry.troubles, [])
        await registry.refresh(FakeThemes(got: .success(yours)))
        XCTAssertEqual(registry.yours, [], "not asked again within 10 minutes, unless forced")
    }

    // MARK: Settings › Theme

    func testAFamilyIsOneRow() throws {
        let registry = ThemeRegistry(cache: nil)
        let list = ThemeEntry.list(registry)
        XCTAssertEqual(list.prefix(8).map(\.id), ["automatic", "dawn", "pulse", "dusk", "aurora", "loft", "hackerman", "family:catppuccin"])
        guard case .family(let family) = list[7] else { return XCTFail("Catppuccin") }
        XCTAssertEqual(family.name, "Catppuccin")
        XCTAssertEqual(family.members.map { family.short($0) }, ["Latte", "Frappé", "Macchiato", "Mocha"])
        XCTAssertTrue(list[7].holds(Look("catppuccin-macchiato")))
        XCTAssertEqual(list[7].pick(Look("dawn"), nil, earned: []), Look("catppuccin-latte"), "its first")
        XCTAssertEqual(list[7].pick(Look("catppuccin-mocha"), nil, earned: []), Look("catppuccin-mocha"), "or the one picked")
        XCTAssertFalse(list[3].open(nil, earned: []), "Dusk: locked until earned")
    }

    // MARK: the settings from before

    func testOldSettingsMoveOnce() throws {
        let name = "themes-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        defaults.set("catppuccin", forKey: Look.key)
        defaults.set("latte", forKey: "catppuccin")
        defaults.set("catppuccin.frappe", forKey: LookDefaults.nightKey)
        defaults.set("dawn", forKey: LookDefaults.dayKey)
        defaults.set(true, forKey: "backgroundOn.catppuccin")
        defaults.set(true, forKey: "backgroundOn.aurora")
        defaults.set(true, forKey: "backgroundMigrated")
        Look.migrate(defaults)
        XCTAssertEqual(defaults.string(forKey: Look.key), "catppuccin-latte")
        XCTAssertEqual(defaults.string(forKey: LookDefaults.nightKey), "catppuccin-frappe")
        XCTAssertEqual(defaults.string(forKey: LookDefaults.dayKey), "dawn")
        for f in ["latte", "frappe", "macchiato", "mocha"] { XCTAssertTrue(defaults.bool(forKey: "backgroundOn.catppuccin-\(f)"), f) }
        XCTAssertTrue(defaults.bool(forKey: "backgroundOn.aurora"))
        for gone in ["catppuccin", "backgroundOn.catppuccin", "backgroundMigrated"] { XCTAssertNil(defaults.object(forKey: gone), gone) }
        defaults.set(false, forKey: "backgroundOn.catppuccin-mocha")
        Look.migrate(defaults)                                       // again: nothing left to move
        XCTAssertEqual(defaults.string(forKey: Look.key), "catppuccin-latte")
        XCTAssertFalse(defaults.bool(forKey: "backgroundOn.catppuccin-mocha"))
    }

    func testOnlyMovingScenesMove() {
        XCTAssertTrue(Backdrop.moves(true, reduceMotion: false, lowPower: false))
        XCTAssertFalse(Backdrop.moves(false, reduceMotion: false, lowPower: false), "Motion off")
        XCTAssertFalse(Backdrop.moves(true, reduceMotion: true, lowPower: false), "Reduce Motion")
        XCTAssertFalse(Backdrop.moves(true, reduceMotion: false, lowPower: true), "Low Power Mode")
    }
}

/// The schema's kinds as a problem lists them (MB-381 adds some).
private enum ThemeSchemaKinds {
    static var list: String { (try? ThemeSchema.bundled.get().layers.keys.sorted().joined(separator: ", ")) ?? "" }
}
