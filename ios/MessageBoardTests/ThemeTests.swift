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
        XCTAssertEqual(Set(schema.sections.keys), ["theme", "sky", "hues", "syntax", "terminal", "glow", "scene"])
        XCTAssertTrue(schema.sections["theme"]!.required)
        XCTAssertFalse(schema.sections["scene"]!.required)
        // every kind the schema has draws, and every kind that draws is in the schema
        XCTAssertEqual(Set(schema.layers.keys), Set(SceneKinds.all.keys))
        XCTAssertTrue(Set(["sun", "stars", "ribbon", "ridge", "rain", "skyline"]).isSubset(of: Set(schema.layers.keys)))
    }

    /// A scene's reach (#youtube "ideas" 3621 [12530]): Blacklight's paint covers all of Today and the Mac's
    /// list panes; every other built-in's scene keeps to the top, as before.
    func testSceneReach() throws {
        for theme in ThemeRegistry(cache: nil).builtIns {
            guard let scene = theme.scene else { continue }
            XCTAssertEqual(scene.reach, theme.id == "blacklight" ? .full : .top, theme.id)
        }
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
        XCTAssertEqual(registry.theme(LookDefaults.day)?.scheme, .light, "Automatic's by day")
        XCTAssertEqual(registry.theme(LookDefaults.night)?.scheme, .dark, "and by night")
        XCTAssertEqual(registry.theme("dawn")?.scheme, .light, "Dawn and Pulse stay, to pick")
        XCTAssertEqual(registry.theme("pulse")?.scheme, .dark, "and by night")
        XCTAssertEqual(Array(registry.builtIns.map(\.id).prefix(12)),
                       ["night", "day", "dawn", "pulse", "dusk", "aurora", "loft", "hackerman",
                        "catppuccin-latte", "catppuccin-frappe", "catppuccin-macchiato", "catppuccin-mocha"])
    }

    /// Today's themes as they were in Looks.swift and Backdrops.swift, spot-checked (the renders compare
    /// them whole).
    func testTodaysThemesAsTheyWere() throws {
        let registry = ThemeRegistry(cache: nil)
        func theme(_ id: String) throws -> Theme { try XCTUnwrap(registry.theme(id), id) }
        let kinds = { (id: String) in try theme(id).scene?.layers.map(\.kind) ?? [] }
        XCTAssertEqual(try kinds("night"), ["pixels"], "brand v2: the lattice alone, no glow")
        XCTAssertEqual(try kinds("day"), ["pixels"])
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
        XCTAssertEqual(list.prefix(9).map(\.id), ["automatic", "family:pointman", "dawn", "pulse", "dusk", "aurora", "loft", "hackerman",
                                                   "family:catppuccin"])
        guard case .family(let pointman) = list[1] else { return XCTFail("Pointman") }
        XCTAssertEqual(pointman.name, "Pointman", "its id: Night and Day's names share no word")
        XCTAssertEqual(pointman.members.map { pointman.short($0) }, ["Night", "Day"])
        XCTAssertEqual(list[1].pick(.automatic, nil, earned: []), Look("night"), "Night first")
        guard case .family(let family) = list[8] else { return XCTFail("Catppuccin") }
        XCTAssertEqual(family.name, "Catppuccin")
        XCTAssertEqual(family.members.map { family.short($0) }, ["Latte", "Frappé", "Macchiato", "Mocha"])
        XCTAssertTrue(list[8].holds(Look("catppuccin-macchiato")))
        XCTAssertEqual(list[8].pick(Look("dawn"), nil, earned: []), Look("catppuccin-latte"), "its first")
        XCTAssertEqual(list[8].pick(Look("catppuccin-mocha"), nil, earned: []), Look("catppuccin-mocha"), "or the one picked")
        XCTAssertFalse(list[4].open(nil, earned: []), "Dusk: locked until earned")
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

    /// Brand v2 (channel 31330 [31542], MB-800): Night and Day are everyone's who hasn't picked. Brand v1's pin, exactly
    /// Dawn and Pulse under Automatic, moves to them once; any other pair, and a theme picked for good, stay.
    func testBrandV1PinMovesOnce() throws {
        func fresh(_ set: [String: Any]) throws -> (UserDefaults, () -> Void) {
            let name = "themes-\(UUID().uuidString)"
            let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
            for (k, v) in set {
                if let url = v as? URL { defaults.set(url, forKey: k) } else { defaults.set(v, forKey: k) }
            }
            return (defaults, { defaults.removePersistentDomain(forName: name) })
        }
        func automatic(_ d: UserDefaults) -> [String?] { [d.string(forKey: LookDefaults.dayKey), d.string(forKey: LookDefaults.nightKey)] }
        let pin: [String: Any] = ["serverURL": URL(string: "https://board.example")!, LookDefaults.dayKey: "dawn", LookDefaults.nightKey: "pulse"]

        let (new, done1) = try fresh([:])
        defer { done1() }
        Look.migrate(new)
        XCTAssertEqual(automatic(new), [nil, nil], "a new device writes nothing: Automatic shows Day and Night")
        new.set("dawn", forKey: LookDefaults.dayKey)
        new.set("pulse", forKey: LookDefaults.nightKey)
        Look.migrate(new)
        XCTAssertEqual(automatic(new), ["dawn", "pulse"], "the pair picked by hand later stays")

        let (pinned, done2) = try fresh(pin)
        defer { done2() }
        Look.migrate(pinned)
        XCTAssertEqual(automatic(pinned), ["day", "night"], "v1's pin moves to Day and Night")
        pinned.set("dawn", forKey: LookDefaults.dayKey)
        pinned.set("pulse", forKey: LookDefaults.nightKey)
        Look.migrate(pinned)
        XCTAssertEqual(automatic(pinned), ["dawn", "pulse"], "once: picked again, it stays")

        let (onAutomatic, done3) = try fresh(pin.merging([Look.key: "automatic"]) { $1 })
        defer { done3() }
        Look.migrate(onAutomatic)
        XCTAssertEqual(automatic(onAutomatic), ["day", "night"], "Automatic written down moves too")

        let (forGood, done4) = try fresh(pin.merging([Look.key: "hackerman"]) { $1 })
        defer { done4() }
        Look.migrate(forGood)
        XCTAssertEqual(automatic(forGood), ["dawn", "pulse"], "a theme picked for good: nothing moves")
        XCTAssertEqual(forGood.string(forKey: Look.key), "hackerman")

        let (onePicked, done5) = try fresh(pin.merging([LookDefaults.nightKey: "hackerman"]) { $1 })
        defer { done5() }
        Look.migrate(onePicked)
        XCTAssertEqual(automatic(onePicked), ["dawn", "hackerman"], "one picked by hand: the pair stays")
    }

    // MARK: the review (configurate, 5827 [6372])

    /// 1: yours kept from the last launch load in init with nothing told or written: `shared` is made by that
    /// init, and reaching it from there trapped at every launch once a theme was ever saved.
    func testKeptThemesLoadQuietly() throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "themes-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let mine = file().replacingOccurrences(of: "\"neon\"", with: "\"mine\"")
        for kept in [YourThemes(version: 2, themes: []), YourThemes(version: 5, themes: [.init(id: "mine", toml: mine)])] {
            let cache = dir.appending(path: "themes-\(kept.version).json")
            let data = try JSONEncoder().encode(kept)
            try data.write(to: cache)
            let registry = ThemeRegistry(cache: cache)
            var told = 0
            registry.changed = { told += 1 }
            XCTAssertEqual(registry.version, kept.version)
            XCTAssertEqual(registry.yours.map(\.id), kept.themes.map(\.id))
            XCTAssertEqual(try Data(contentsOf: cache), data, "nothing written back")
            registry.adopt(kept)
            XCTAssertEqual(told, 0, "the same again: nothing to tell")
            registry.adopt(YourThemes(version: kept.version + 1, themes: []))
            XCTAssertEqual(told, 1)
        }
    }

    /// 2: one of yours in a built-in's family is in its picker, after the built-ins, under its own name; a
    /// family of one is a plain row.
    func testYoursInAFamily() throws {
        let registry = ThemeRegistry(cache: nil)
        let latte = file().replacingOccurrences(of: "\"neon\"", with: "\"my-latte\"").replacingOccurrences(of: "\"Neon\"", with: "\"My Latte\"")
            .replacingOccurrences(of: "scheme = \"dark\"", with: "scheme = \"light\"\nfamily = \"catppuccin\"")
        let alone = file().replacingOccurrences(of: "\"neon\"", with: "\"alone\"").replacingOccurrences(of: "scheme = \"dark\"", with: "scheme = \"dark\"\nfamily = \"solo\"")
        registry.adopt(YourThemes(version: 1, themes: [.init(id: "my-latte", toml: latte), .init(id: "alone", toml: alone)]))
        XCTAssertEqual(registry.troubles, [])
        let list = ThemeEntry.list(registry)
        guard case .family(let family)? = list.first(where: { $0.id == "family:catppuccin" }) else { return XCTFail("Catppuccin") }
        XCTAssertEqual(family.members.map(\.id).last, "my-latte")
        XCTAssertEqual(family.name, "Catppuccin")
        XCTAssertEqual(family.members.map { family.short($0) }, ["Latte", "Frappé", "Macchiato", "Mocha", "My Latte"])
        XCTAssertTrue(list.contains { $0.id == "alone" }, "a family of one: its own row")
        XCTAssertEqual(list.filter { $0.id.hasPrefix("family:") }.map(\.id), ["family:pointman", "family:catppuccin"], "the built-ins' only")
    }

    /// 3: a look that names a theme there isn't is Automatic: no colour scheme of its own, ticked and named so.
    func testAGoneThemeIsAutomatic() {
        let gone = Look("deleted-elsewhere")
        XCTAssertEqual(gone.known, .automatic)
        XCTAssertNil(gone.preferredScheme, "it follows the system")
        XCTAssertEqual(gone.name, "Automatic")
        XCTAssertTrue(ThemeEntry.automatic.holds(gone.known))
        XCTAssertEqual(Look("pulse").preferredScheme, .dark)
        XCTAssertEqual(Look("dawn").known, Look("dawn"))
        XCTAssertNil(Look.automatic.preferredScheme)
    }

    /// Core, slowly: each answer after a moment, counted.
    actor SlowThemes: ThemesSource {
        var answers: [YourThemes?]
        private(set) var asked = 0

        init(_ answers: [YourThemes?]) { self.answers = answers }

        func myThemes() async throws -> YourThemes? {
            asked += 1
            let answer = answers[min(asked, answers.count) - 1]
            try await Task.sleep(for: .milliseconds(80))
            return answer
        }
    }

    /// 4: a burst of `themes.updated` is two asks, not one each; an answer older than what's here is left.
    func testRefreshesInOrder() async throws {
        let registry = ThemeRegistry(cache: nil)
        let source = SlowThemes([YourThemes(version: 4), YourThemes(version: 5)])
        await withTaskGroup(of: Void.self) { group in
            for _ in 0..<6 { group.addTask { await registry.refresh(source, force: true) } }
        }
        let asked = await source.asked
        XCTAssertEqual(asked, 2, "one ask, then one more for the rest of the burst")
        XCTAssertEqual(registry.version, 5)
        await registry.refresh(FakeThemes(got: .success(YourThemes(version: 3))), force: true)
        XCTAssertEqual(registry.version, 5, "an older answer is left")
        await registry.refresh(FakeThemes(got: .success(nil)), force: true)
        XCTAssertEqual(registry.version, 0, "a 404: core has none")
    }

    /// A theme's Background is on until it's turned off (James, channel 5827 [6486]): an unset switch reads on,
    /// one set off stays off.
    func testBackgroundIsOnUntilTurnedOff() {
        XCTAssertTrue(Backdrop.defaultOn)
        let key = Backdrop.key("test-background-default")
        UserDefaults.standard.removeObject(forKey: key)
        defer { UserDefaults.standard.removeObject(forKey: key) }
        XCTAssertTrue(UserDefaults.standard.object(forKey: key) as? Bool ?? Backdrop.defaultOn)
        UserDefaults.standard.set(false, forKey: key)
        XCTAssertFalse(UserDefaults.standard.object(forKey: key) as? Bool ?? Backdrop.defaultOn)
    }

    /// A theme's [glow]: Synthwave '84 glows its code and titles (James, channel 5827 [6491]); one without it, nothing.
    func testGlowComesFromTheFile() throws {
        let registry = ThemeRegistry(cache: nil)
        let synth = try XCTUnwrap(registry.theme("synthwave84"))
        let glow = try XCTUnwrap(synth.glow)
        XCTAssertTrue(glow.code && glow.titles)
        XCTAssertEqual(glow.radius, 6)
        XCTAssertEqual(glow.strength, 0.85, accuracy: 0.001)
        XCTAssertNil(try XCTUnwrap(registry.theme("pulse")).glow)
    }

    /// What glows in code (James, 5827 [6507]): keywords, functions, types and keys; not plain text, strings,
    /// numbers, comments or a diff's lines.
    func testOnlySomeTokensGlow() throws {
        let synth = try XCTUnwrap(ThemeRegistry(cache: nil).theme("synthwave84")).syntax
        let lit = synth.glowing
        for kind in [Syntax.Kind.keyword, .function, .type, .key] { XCTAssertEqual(lit.color(kind), synth.color(kind)) }
        for kind in [Syntax.Kind.plain, .string, .number, .comment, .added, .removed] { XCTAssertEqual(lit.color(kind), .clear) }
    }

    /// 5: "automatic" is Settings' own.
    func testAutomaticIsReserved() {
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "id = \"neon\"", with: "id = \"automatic\"") }, id: "automatic"),
                       ["line 4: theme.id can't be \"automatic\": the apps use that id themselves"])
    }

    /// 6: the Mac's keys through Settings › Theme: each theme you can pick (never a locked or broken one), the
    /// pickers under the picked one, then Background and Motion.
    func testTheKeysOrder() throws {
        let registry = ThemeRegistry(cache: nil)
        let entries = ThemeEntry.list(registry)
        let open = { (e: ThemeEntry) in e.open(nil, earned: []) }
        // the built-in themes change; the order's shape doesn't: Automatic and its pickers, the themes you can
        // pick in the list's order, then Background and Motion
        let automatic = ThemeKeyStop.order(entries, look: .automatic, open: open, background: true)
        XCTAssertEqual(Array(automatic.prefix(3)), [.row("automatic"), .day, .night])
        XCTAssertEqual(Array(automatic.suffix(2)), [.background, .motion])
        let rows = automatic.dropFirst(3).dropLast(2)
        XCTAssertEqual(Array(rows.prefix(5)), [.row("family:pointman"), .row("dawn"), .row("pulse"), .row("hackerman"), .row("family:catppuccin")])
        XCTAssertTrue(rows.contains(.row("flow")) && rows.contains(.row("riso")), "the newer built-ins are stops too")
        XCTAssertTrue(rows.allSatisfy { if case .row = $0 { true } else { false } })
        let catppuccin = ThemeKeyStop.order(entries, look: Look("catppuccin-mocha"), open: open, background: false)
        let picked = try XCTUnwrap(catppuccin.firstIndex(of: .row("family:catppuccin")))
        XCTAssertEqual(catppuccin[picked + 1], .family, "the flavour picker comes right after the picked family")
        XCTAssertEqual(catppuccin.last, .motion)
        XCTAssertFalse(catppuccin.contains(.row("dusk")), "locked: not a stop")
        XCTAssertEqual(ThemeKeyStop.row("automatic").step(-1, in: catppuccin), nil)
        XCTAssertEqual(ThemeKeyStop.motion.step(1, in: catppuccin), nil)
        XCTAssertEqual(ThemeKeyStop.family.step(-1, in: catppuccin), .row("family:catppuccin"))
        XCTAssertEqual(cycled("b", in: ["a", "b", "c"], by: 1), "c")
        XCTAssertEqual(cycled("c", in: ["a", "b", "c"], by: 1), "a")
        XCTAssertEqual(cycled("a", in: ["a", "b", "c"], by: -1), "c")
        XCTAssertEqual(cycled("gone", in: ["a", "b"], by: 1), "a")
    }

    /// settingsux's Appearance (649 [9171]): the Mac's grid has the list's entries, Automatic first, then the
    /// families, then the themes, 8 to a row. The arrows go across it and a row at a time, never onto a locked
    /// one, and off its top to Automatic's or a family's pickers and off its bottom to Background and Motion.
    func testTheGridAndItsKeys() throws {
        let registry = ThemeRegistry(cache: nil)
        let grid = ThemeEntry.grid(registry)
        XCTAssertEqual(Set(grid.map(\.id)), Set(ThemeEntry.list(registry).map(\.id)), "the list's entries")
        XCTAssertEqual(grid.prefix(9).map(\.id), ["automatic", "family:pointman", "family:catppuccin", "dawn", "pulse", "dusk", "aurora",
                                                  "loft", "hackerman"])
        let open = { (e: ThemeEntry) in e.open(nil, earned: []) }
        let row = { (i: Int) in ThemeKeyStop.row(grid[i].id) }

        let automatic = ThemeKeyMap.grid(grid, look: .automatic, open: open, background: true, columns: 8)
        XCTAssertEqual(Array(automatic.order.prefix(3)), [.day, .night, .row("automatic")], "Automatic's pickers above the grid")
        XCTAssertEqual(Array(automatic.order.suffix(2)), [.background, .motion])
        XCTAssertFalse(automatic.order.contains(.row("dusk")), "locked: not a stop")
        XCTAssertEqual(automatic.step(from: .row("automatic"), .right), .row("family:pointman"))
        XCTAssertEqual(automatic.step(from: .row("pulse"), .right), row(8), "past Dusk, Aurora and Loft, onto the next row")
        XCTAssertEqual(automatic.step(from: row(9), .left), row(8))
        XCTAssertEqual(automatic.step(from: row(8), .left), nil, "the first column: back to the sidebar (settingsux, 9175 [9253])")
        XCTAssertEqual(automatic.step(from: .row("automatic"), .left), nil, "the grid's start: the sidebar's")
        XCTAssertEqual(automatic.step(from: .row("family:pointman"), .down), row(9), "a row down, same column")
        XCTAssertEqual(automatic.step(from: row(9), .up), .row("family:pointman"))
        XCTAssertEqual(automatic.step(from: row(14), .up), .row("pulse"), "above it locked: the nearest open in that row")
        XCTAssertEqual(automatic.step(from: .row("dawn"), .up), .night, "off the top: the pickers")
        XCTAssertEqual(automatic.step(from: .day, .down), .night)
        XCTAssertEqual(automatic.step(from: .night, .down), .row("automatic"), "back down to the theme picked")
        let bottom = (grid.count - 1) / 8 * 8
        XCTAssertEqual(automatic.step(from: row(bottom), .down), .background, "off the bottom: Background")
        XCTAssertEqual(automatic.step(from: .background, .up), row(grid.count - 1))
        XCTAssertEqual(automatic.step(from: .background, .down), .motion)
        XCTAssertEqual(automatic.step(from: .motion, .down), nil, "then the page's next row: Vignette")
        XCTAssertEqual(automatic.step(from: row(bottom - 1), .down), row(grid.count - 1), "a short last row: its nearest")

        let mocha = ThemeKeyMap.grid(grid, look: Look("catppuccin-mocha"), open: open, background: false, columns: 8)
        XCTAssertEqual(mocha.order.first, .family, "a family's flavour above the grid")
        XCTAssertEqual(mocha.step(from: .family, .down), .row("family:catppuccin"), "down to the family picked, not the first tile")
        XCTAssertEqual(mocha.step(from: row(bottom), .down), .motion, "no scene: Motion")
        let hackerman = ThemeKeyMap.grid(grid, look: Look("hackerman"), open: open, background: true, columns: 8)
        XCTAssertEqual(hackerman.step(from: .row("dawn"), .up), nil, "nothing above: the page's row before")
        let all = ThemeKeyMap.grid(grid, look: .automatic, open: { $0.open(ThemeProgress(unlockAll: true), earned: []) },
                                   background: true, columns: 8)
        XCTAssertEqual(all.step(from: .row("pulse"), .right), .row("dusk"), "open, a stop")

        let stops: [ThemeKeyStop] = [.row("day"), .row("automatic"), .day, .night, .family, .background, .motion]
        XCTAssertEqual(Set(stops.map(\.id)).count, stops.count, "every stop its own focus, a theme called day too")
        XCTAssertEqual(ThemeKeyStop.background.id, SettingsItem.background.id, "search lands on the switches")
        XCTAssertEqual(ThemeEntry.footer(grid, open: open, families: true),
                       "Dusk, Aurora and Loft open as you use the board: days in a row, days on it, and decisions you answer. "
                       + "A family (Pointman, Catppuccin) shows its flavours once picked.")
        XCTAssertEqual(ThemeEntry.footer(grid, open: { _ in true }, families: false), nil)
        XCTAssertEqual(grid[5].line(open: false, progress: ThemeProgress(daysInARow: 5), look: .automatic, day: "day", night: "night"),
                       "5 of 7 days in a row unlocks it")
        XCTAssertEqual(grid[5].unlockShare(ThemeProgress(daysInARow: 5)) ?? 0, 5.0 / 7, accuracy: 1e-9)
    }

    /// 7: the reader takes what tomllib does that's in the format, says so for dates, and stops at 32 deep.
    func testTOMLTakesTheRest() throws {
        let t = try TOML.parse("""
        hex = 0xFF_FF
        oct = 0o17
        bin = 0b101
        up = +inf
        down = -inf
        none = nan
        long = \"\"\"
        one
        two \\
            three\"\"\"
        raw = '''C:\\no\\escapes
        here'''
        quotes = \"\"\"say ""hi""\"\"\"
        """)
        XCTAssertEqual(t["hex"], .int(0xFFFF))
        XCTAssertEqual(t["oct"], .int(15))
        XCTAssertEqual(t["bin"], .int(5))
        XCTAssertEqual(t["up"], .float(.infinity))
        XCTAssertEqual(t["down"], .float(-.infinity))
        guard case .float(let n)? = t["none"] else { return XCTFail("nan") }
        XCTAssertTrue(n.isNaN)
        XCTAssertEqual(t["long"], .string("one\ntwo three"))
        XCTAssertEqual(t["raw"], .string("C:\\no\\escapes\nhere"))
        XCTAssertEqual(t["quotes"], .string("say \"\"hi\"\""))
        XCTAssertEqual(t.line("raw"), 11)

        func problem(_ text: String) -> String? {
            do { _ = try TOML.parse(text); return nil } catch { return (error as? TOMLError)?.description }
        }
        XCTAssertEqual(problem("when = 1979-05-27"), "line 1: 1979-05-27… looks like a date or a time, which theme files don't have")
        XCTAssertEqual(problem("at = 07:32:00"), "line 1: 07… looks like a date or a time, which theme files don't have")
        XCTAssertEqual(problem("deep = " + String(repeating: "[", count: 40) + String(repeating: "]", count: 40)),
                       "line 1: lists and tables nested more than 32 deep")
        XCTAssertEqual(problem("deep = " + String(repeating: "{a = ", count: 40) + "1" + String(repeating: "}", count: 40)),
                       "line 1: lists and tables nested more than 32 deep")
        XCTAssertEqual(problem((0..<40).map { "k\($0)" }.joined(separator: ".") + " = 1"), "line 1: a key more than 32 parts deep")
        XCTAssertNil(problem("ok = " + String(repeating: "[", count: 32) + "1" + String(repeating: "]", count: 32)), "32 deep is fine")

        // a table with many keys reads them all, in order
        let many = "[t]\n" + (0..<3000).map { "k\($0) = \($0)" }.joined(separator: "\n")
        guard case .table(let big)? = try TOML.parse(many)["t"] else { return XCTFail("t") }
        XCTAssertEqual(big.order.count, 3000)
        XCTAssertEqual(big["k2999"], .int(2999))
        XCTAssertEqual(big.line("k2999"), 3001)
    }

    /// The checks: a number has to be finite, and a schema's `max` on the layers counts them.
    func testNumbersAndLayersAreBounded() throws {
        XCTAssertEqual(problems(file { $0 = $0.replacingOccurrences(of: "kind = \"stars\"", with: "kind = \"sun\"\nx = inf\ny = 0.5\nsize = 0.1\ndisc = \"#FFFFFF\"\nglow = \"#FFFFFF\"") })
                        .filter { $0.contains("x is") }, ["line 26: scene.layer[1].x is inf; it has to be a finite number"])
        let url = try XCTUnwrap(ThemeRegistry.folder?.appending(path: "schema.toml"))
        let lines = try String(contentsOf: url, encoding: .utf8).split(separator: "\n", omittingEmptySubsequences: false)
        XCTAssertEqual(lines.filter { $0.hasPrefix("keys.layer = ") }.count, 1)
        let text = lines.map { $0.hasPrefix("keys.layer = ") ? "keys.layer = { type = \"layers\", max = 1, default = [] }" : String($0) }
            .joined(separator: "\n")
        let schema = Result { try ThemeSchema(text) }.mapError { $0 as! TOMLError }
        let two = file { $0 += "\n\n[[scene.layer]]\nkind = \"stars\"\ncount = 3\n" }
        guard case .failure(let p) = Theme.load(two, id: "neon", builtIn: false, schema: schema) else { return XCTFail("two layers") }
        XCTAssertEqual(p.all.map(\.description), ["line 28: scene.layer[2] is one too many: a scene has at most 1 layers"])
        XCTAssertNoThrow(try Theme.load(file(), id: "neon", builtIn: false, schema: schema).get())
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

/// The vignette (`app.vignette`; James, channel 649 [6942]): the background fading to black toward the window's
/// edges, for VR and AR glasses. Its setting as core sends it, and how dark it is where. Compiled into the Mac's
/// tests too.
final class VignetteTests: XCTestCase {
    func testTheSettingAndItsDefault() throws {
        XCTAssertEqual(AppConfig().vignette, 0, "off until it's set")
        let json = #"{"version": 2, "values": {"app.vignette": 0.7}}"#
        XCTAssertEqual(try JSONDecoder().decode(AppConfig.self, from: Data(json.utf8)).vignette, 0.7)

        // null (core's "back to the default") and anything that isn't a number are 0; out of range is kept to 0–1
        func vignette(_ v: JSONValue) -> Double { AppConfig(values: [AppConfig.vignetteKey: v]).vignette }
        XCTAssertEqual(vignette(.null), 0)
        XCTAssertEqual(vignette(.string("0.5")), 0)
        XCTAssertEqual(vignette(.bool(true)), 0)
        XCTAssertEqual(vignette(.number(-0.3)), 0)
        XCTAssertEqual(vignette(.number(1)), 1)
        XCTAssertEqual(vignette(.number(4)), 1)
        XCTAssertEqual(vignette(.number(.nan)), 0)
        XCTAssertEqual(vignette(.number(.infinity)), 0)
    }

    func testDarkerTowardTheWindowsEdges() {
        let window = CGRect(x: 0, y: 0, width: 1400, height: 800)
        let full = Vignette(strength: 1, window: window)
        XCTAssertEqual(full.depth, 160, "a fifth of the shorter side")
        XCTAssertEqual(full.darkness(at: CGPoint(x: 700, y: 400)), 0, "the middle is as it was")
        XCTAssertEqual(full.darkness(at: CGPoint(x: 160, y: 400)), 0, "nothing past the band")
        XCTAssertEqual(full.darkness(at: CGPoint(x: 700, y: 640)), 0)
        XCTAssertEqual(full.darkness(at: CGPoint(x: 0, y: 400)), 1, accuracy: 1e-9, "black at the edges")
        XCTAssertEqual(full.darkness(at: CGPoint(x: 700, y: 800)), 1, accuracy: 1e-9)
        XCTAssertEqual(full.darkness(at: .zero), 1, "and in the corners")
        // it keeps to the window's rectangle (James, 649 [6991]): as far in from any edge, as dark, all along it
        let d = full.darkness(at: CGPoint(x: 60, y: 400))
        XCTAssertGreaterThan(d, 0.3)
        XCTAssertEqual(full.darkness(at: CGPoint(x: 700, y: 60)), d, accuracy: 1e-9)
        XCTAssertEqual(full.darkness(at: CGPoint(x: 1340, y: 300)), d, accuracy: 1e-9)
        XCTAssertEqual(full.darkness(at: CGPoint(x: 300, y: 740)), d, accuracy: 1e-9)

        // deeper all the way out, smoothly, with no step
        var last = 0.0
        for i in 0...200 {
            let d = full.darkness(at: CGPoint(x: 700 - 3.5 * Double(i), y: 400))
            XCTAssertGreaterThanOrEqual(d, last)
            XCTAssertLessThan(d - last, 0.05)
            last = d
        }

        // half: half as dark along an edge, darker where two meet; where the window sits doesn't matter
        let half = Vignette(strength: 0.5, window: window.offsetBy(dx: 200, dy: 50))
        XCTAssertEqual(half.darkness(at: CGPoint(x: 200, y: 450)), 0.5, accuracy: 1e-9)
        XCTAssertEqual(half.darkness(at: CGPoint(x: 200, y: 50)), 0.75, accuracy: 1e-9)
        XCTAssertEqual(half.darkness(at: CGPoint(x: 900, y: 450)), 0)
    }

    func testOffDrawsNothing() {
        XCTAssertFalse(Vignette.off.on)
        XCTAssertFalse(Vignette(strength: 0, window: CGRect(x: 0, y: 0, width: 800, height: 600)).on)
        XCTAssertFalse(Vignette(strength: 1, window: .zero).on, "a window not measured yet")
        XCTAssertEqual(Vignette(strength: 0, window: CGRect(x: 0, y: 0, width: 800, height: 600)).darkness(at: .zero), 0)
    }
}
