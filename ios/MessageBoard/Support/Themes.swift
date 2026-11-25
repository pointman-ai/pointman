import SwiftUI

// Themes as files (MB-380; James, channel 5827 [6198], [6239]; docs/dev/themes.md): each theme is one
// TOML file, checked against themes/schema.toml. The apps bundle the repo's themes/ folder (the
// built-ins) and load yours from core (ListThemes, again on `themes.updated`). A theme sets the
// whole look: its sky, its hues, how it colours code and terminals, and its scene. Shared with the Mac.

// MARK: the schema

/// themes/schema.toml, read: every key a theme file takes, its type, whether it's required and its default.
struct ThemeSchema {
    struct Key {
        let type: String
        let required: Bool
        let fallback: TOMLValue?
        let values: [TOMLValue]?
        /// values it can't take (an id's "automatic")
        let reserved: [String]
        let min: Double?
        let max: Double?
    }

    struct Section {
        let required: Bool
        let keys: [String: Key]
    }

    /// the file's own keys (`format`)
    let file: [String: Key]
    /// [theme], [sky], [hues], [syntax], [terminal], [scene]
    let sections: [String: Section]
    /// each scene layer kind's keys
    let layers: [String: Section]

    /// The one the app comes with.
    static let bundled: Result<ThemeSchema, TOMLError> = {
        guard let url = ThemeRegistry.folder?.appending(path: "schema.toml"), let text = try? String(contentsOf: url, encoding: .utf8) else {
            return .failure(TOMLError(line: 0, message: "the app has no themes/schema.toml"))
        }
        return Result { try ThemeSchema(text) }.mapError { $0 as? TOMLError ?? TOMLError(line: 0, message: "\($0)") }
    }()

    init(_ text: String) throws {
        let t = try TOML.parse(text)
        func keys(_ table: TOMLTable) throws -> [String: Key] {
            var out: [String: Key] = [:]
            for (name, value) in table.values {
                guard case .table(let k) = value, case .string(let type)? = k["type"] else {
                    throw TOMLError(line: table.line(name), message: "\(name) has no type")
                }
                var required = false
                if case .bool(let r)? = k["required"] { required = r }
                func number(_ v: TOMLValue?) -> Double? {
                    switch v {
                    case .int(let n): Double(n)
                    case .float(let n): n
                    default: nil
                    }
                }
                var values: [TOMLValue]?
                if case .array(let list)? = k["values"] { values = list }
                var reserved: [String] = []
                if case .array(let list)? = k["reserved"] { reserved = list.compactMap { if case .string(let s) = $0 { s } else { nil } } }
                out[name] = Key(type: type, required: required, fallback: k["default"], values: values, reserved: reserved,
                                min: number(k["min"]), max: number(k["max"]))
            }
            return out
        }
        func section(_ table: TOMLTable) throws -> Section {
            var required = false
            if case .bool(let r)? = table["required"] { required = r }
            var inner = TOMLTable()
            if case .table(let k)? = table["keys"] { inner = k }
            return Section(required: required, keys: try keys(inner))
        }
        guard case .table(let file)? = t["file"] else { throw TOMLError(line: 0, message: "the schema has no [file]") }
        self.file = try keys(file)
        var sections: [String: Section] = [:]
        var layers: [String: Section] = [:]
        for (name, value) in t.values {
            guard case .table(let table) = value, name != "file" else { continue }
            if name == "layer" {
                for (kind, v) in table.values { if case .table(let k) = v { layers[kind] = try section(k) } }
            } else {
                sections[name] = try section(table)
            }
        }
        self.sections = sections
        self.layers = layers
    }

    // MARK: checking a file

    /// A theme file's values, checked: each section's keys with their defaults filled in, sections left out
    /// absent. `format` is under "".
    typealias Checked = [String: [String: ThemeValue]]

    /// A theme file, checked: its values, or every problem in it, by line.
    func check(_ text: String) -> Result<Checked, ThemeProblems> {
        let t: TOMLTable
        do { t = try TOML.parse(text) } catch let e as TOMLError { return .failure(ThemeProblems([e])) } catch {
            return .failure(ThemeProblems([TOMLError(line: 0, message: LoadFailure(error).message)]))
        }
        var problems: [TOMLError] = []
        var out: Checked = ["": [:]]
        for key in t.order {
            let line = t.line(key), value = t.values[key]!
            if let spec = file[key] {
                if let v = check(value, spec, key, line, &problems) { out[""]![key] = v }
            } else if let section = sections[key] {
                guard case .table(let table) = value else {
                    problems.append(TOMLError(line: line, message: "\(key) should be a table: [\(key)]"))
                    continue
                }
                out[key] = check(table, section, path: key, owner: "[\(key)]", &problems)
            } else {
                problems.append(TOMLError(line: line, message: "\(key) isn't a key or section a theme has"))
            }
        }
        for (name, spec) in file where spec.required && t[name] == nil {
            problems.append(TOMLError(line: 1, message: "\(name) is missing"))
        }
        for (name, section) in sections where section.required && t[name] == nil {
            problems.append(TOMLError(line: 1, message: "[\(name)] is missing"))
        }
        return problems.isEmpty ? .success(out) : .failure(ThemeProblems(problems))
    }

    /// A section's or a layer's keys: each known and of its type, the required ones there, defaults filled in.
    private func check(_ table: TOMLTable, _ section: Section, path: String, owner: String, skip: Set<String> = [],
                       _ problems: inout [TOMLError]) -> [String: ThemeValue] {
        var out: [String: ThemeValue] = [:]
        for key in table.order where !skip.contains(key) {
            let line = table.line(key)
            guard let spec = section.keys[key] else {
                problems.append(TOMLError(line: line, message: "\(path).\(key) isn't a key \(owner) has"))
                continue
            }
            if let v = check(table.values[key]!, spec, "\(path).\(key)", line, &problems) { out[key] = v }
        }
        for (key, spec) in section.keys where table[key] == nil {
            if spec.required {
                problems.append(TOMLError(line: table.line, message: "\(path).\(key) is missing"))
            } else if let d = spec.fallback {
                var none: [TOMLError] = []
                if let v = check(d, spec, "\(path).\(key)", table.line, &none) { out[key] = v }
            }
        }
        return out
    }

    /// One value against its key's type.
    private func check(_ value: TOMLValue, _ spec: Key, _ path: String, _ line: Int, _ problems: inout [TOMLError]) -> ThemeValue? {
        func fail(_ message: String) -> ThemeValue? {
            problems.append(TOMLError(line: line, message: "\(path) \(message)"))
            return nil
        }
        /// within its key's min and max, else a problem
        func inRange(_ n: Double) -> Bool {
            if let min = spec.min, n < min { _ = fail("is \(Self.shown(n)); it can't be under \(Self.shown(min))"); return false }
            if let max = spec.max, n > max { _ = fail("is \(Self.shown(n)); it can't be over \(Self.shown(max))"); return false }
            return true
        }
        func color(_ v: TOMLValue, optional: Bool = false) -> ThemeValue? {
            guard case .string(let s) = v else { return fail("should be a colour in quotes, like \"#1A0533\", not \(v.typeName)") }
            if s.isEmpty && optional { return ThemeValue.none }
            guard let c = ThemeColor(s) else {
                return fail("\"\(s)\" isn't a colour: \"#RRGGBB\", \"#RRGGBBAA\" or \"system.<name>\" (\(ThemeColor.systemNames.joined(separator: ", ")))")
            }
            return .color(c)
        }
        func colors(_ v: TOMLValue) -> [ThemeColor]? {
            guard case .array(let list) = v else { _ = fail("should be a list of colours, not \(v.typeName)"); return nil }
            var out: [ThemeColor] = []
            for item in list {
                guard case .color(let c)? = color(item) else { return nil }
                out.append(c)
            }
            if let min = spec.min, Double(out.count) < min { _ = fail("has \(out.count) colours; it takes at least \(Self.shown(min))"); return nil }
            if let max = spec.max, Double(out.count) > max { _ = fail("has \(out.count) colours; it takes at most \(Self.shown(max))"); return nil }
            return out
        }
        /// a list of inline tables with these number keys, all 0 to 1, and a colour
        func points(_ v: TOMLValue, _ names: [String]) -> [(ThemeColor, [Double])]? {
            let shape = "{ color = \"#…\", " + names.map { "\($0) = …" }.joined(separator: ", ") + " }"
            guard case .array(let list) = v else { _ = fail("should be a list of \(shape), not \(v.typeName)"); return nil }
            var out: [(ThemeColor, [Double])] = []
            for item in list {
                guard case .table(let t) = item, let c = t["color"], Set(t.values.keys) == Set(names + ["color"]) else {
                    _ = fail("should be a list of \(shape)")
                    return nil
                }
                guard case .color(let colour)? = color(c) else { return nil }
                var numbers: [Double] = []
                for name in names {
                    switch t[name] {
                    case .int(let n)?: numbers.append(Double(n))
                    case .float(let n)?: numbers.append(n)
                    default: _ = fail("has a \(name) that isn't a number"); return nil
                    }
                    guard (0...1).contains(numbers.last!) else { _ = fail("has a \(name) of \(Self.shown(numbers.last!)); it's 0 to 1"); return nil }
                }
                out.append((colour, numbers))
            }
            return out
        }

        switch spec.type {
        case "int":
            guard case .int(let n) = value else { return fail("should be a whole number, not \(value.typeName)") }
            if let values = spec.values, !values.contains(value) {
                return fail("is \(n); it can be \(values.map(Self.shown).joined(separator: " or "))")
            }
            return inRange(Double(n)) ? .int(n) : nil
        case "number":
            let n: Double
            switch value {
            case .int(let i): n = Double(i)
            case .float(let f): n = f
            default: return fail("should be a number, not \(value.typeName)")
            }
            guard n.isFinite else { return fail("is \(n); it has to be a finite number") }
            return inRange(n) ? .number(n) : nil
        case "bool":
            guard case .bool(let b) = value else { return fail("should be true or false, not \(value.typeName)") }
            return .bool(b)
        case "string", "id", "enum", "unlock":
            guard case .string(let s) = value else { return fail("should be a string in quotes, not \(value.typeName)") }
            if spec.type == "string", let max = spec.max, Double(s.count) > max {
                return fail("is \(s.count) characters; it can be at most \(Self.shown(max))")
            }
            if spec.type == "id", !Self.isID(s) {
                return fail("\"\(s)\" isn't an id: 2 to 32 lowercase letters, digits and dashes, starting with a letter")
            }
            if spec.reserved.contains(s) {
                return fail("can't be \"\(s)\": the apps use that id themselves")
            }
            if spec.type == "enum", let values = spec.values, !values.contains(value) {
                return fail("is \"\(s)\"; it can be \(values.map(Self.shown).joined(separator: " or "))")
            }
            if spec.type == "unlock", !s.isEmpty, ThemeUnlock(s) == nil {
                return fail("\"\(s)\" isn't an unlock: \"days_in_a_row:N\", \"days_on_board:N\" or \"decisions_answered:N\"")
            }
            return .string(s)
        case "color":
            if case .string("")? = spec.fallback { return color(value, optional: true) }
            return color(value)
        case "colors":
            return colors(value).map { .colors($0) }
        case "color_or_colors":
            if case .array = value { return colors(value).map { .colors($0) } }
            return color(value)
        case "stops":
            guard let list = points(value, ["at"]) else { return nil }
            guard list.count >= 1 else { return fail("needs at least one stop") }
            return .stops(list.map { ThemeStop(color: $0.0, at: $0.1[0]) })
        case "glows":
            return points(value, ["x", "y"]).map { list in .glows(list.map { ThemeGlow(color: $0.0, x: $0.1[0], y: $0.1[1]) }) }
        case "layers":
            guard case .array(let list) = value else { return fail("should be [[\(path)]] tables, not \(value.typeName)") }
            if let max = spec.max, Double(list.count) > max {           // named at the first one too many
                let extra: Int
                if case .table(let t) = list[Int(max)] { extra = t.line } else { extra = line }
                problems.append(TOMLError(line: extra, message: "\(path)[\(Int(max) + 1)] is one too many: a scene has at most \(Self.shown(max)) layers"))
                return nil
            }
            if let min = spec.min, Double(list.count) < min {
                return fail("has \(list.count) layers; it takes at least \(Self.shown(min))")
            }
            var out: [SceneLayer] = []
            for (n, item) in list.enumerated() {
                guard case .table(let t) = item else { return fail("should be [[\(path)]] tables") }
                let here = "\(path)[\(n + 1)]"
                guard case .string(let kind)? = t["kind"] else {
                    problems.append(TOMLError(line: t.line, message: "\(here) has no kind: one of \(layers.keys.sorted().joined(separator: ", "))"))
                    continue
                }
                guard let section = layers[kind] else {
                    problems.append(TOMLError(line: t.line("kind"), message: "\(here): \"\(kind)\" isn't a kind of layer: one of \(layers.keys.sorted().joined(separator: ", "))"))
                    continue
                }
                out.append(SceneLayer(kind: kind, values: check(t, section, path: here, owner: "a \(kind) layer", skip: ["kind"], &problems),
                                      line: t.line))
            }
            return .layers(out)
        default:
            return fail("has a type the app doesn't know (\(spec.type))")
        }
    }

    /// ^[a-z][a-z0-9-]{1,31}$
    static func isID(_ s: String) -> Bool {
        let u = Array(s.utf8)
        guard (2...32).contains(u.count), (97...122).contains(u[0]) else { return false }
        return u.allSatisfy { (97...122).contains($0) || (48...57).contains($0) || $0 == 45 }
    }

    private static func shown(_ n: Double) -> String { n == n.rounded() && abs(n) < 1e9 ? String(Int(n)) : String(n) }

    private static func shown(_ v: TOMLValue) -> String {
        switch v {
        case .string(let s): "\"\(s)\""
        case .int(let n): String(n)
        case .float(let n): shown(n)
        case .bool(let b): String(b)
        default: "…"
        }
    }
}

/// Every problem in a theme file, by line.
struct ThemeProblems: Error, Equatable, CustomStringConvertible {
    let all: [TOMLError]

    init(_ all: [TOMLError]) { self.all = all.sorted { ($0.line, $0.message) < ($1.line, $1.message) } }

    /// The first, and how many more.
    var description: String {
        guard let first = all.first else { return "" }
        return all.count == 1 ? first.description : "\(first.description) (and \(all.count - 1) more)"
    }
}

// MARK: a theme

/// What earns a theme you unlock: a count core keeps, how many, and the words for it.
struct ThemeUnlock: Equatable {
    let count: KeyPath<ThemeProgress, Int>
    let of: Int
    let words: String

    /// "days_in_a_row:7", "days_on_board:30" or "decisions_answered:50".
    init?(_ text: String) {
        let parts = text.split(separator: ":")
        guard parts.count == 2, let n = Int(parts[1]), n > 0 else { return nil }
        switch parts[0] {
        case "days_in_a_row": (count, words) = (\.daysInARow, "days in a row")
        case "days_on_board": (count, words) = (\.daysOnBoard, "days on the board")
        case "decisions_answered": (count, words) = (\.decisionsAnswered, "decisions answered")
        default: return nil
        }
        of = n
    }
}

/// A terminal's colours in a theme.
struct TerminalPalette: Equatable {
    var background: ThemeColor
    var foreground: ThemeColor
    var cursor: ThemeColor
    var selection: ThemeColor
    /// the 16 ANSI colours, 0 to 15; nil: Ghostty's own
    var palette: [ThemeColor]?
}

/// One theme, from its file.
struct Theme: Identifiable, Equatable {
    let id: String
    let name: String
    let summary: String
    let scheme: ColorScheme
    /// themes with the same family show as one row with a picker ("" for none)
    let family: String
    /// what earns it (nil: it's free)
    let unlock: ThemeUnlock?
    let order: Int
    /// the type everything's set in (nil: the system's)
    let font: Font.Design?
    let sky: Sky
    let hues: Hues
    let syntax: SyntaxPalette
    /// nil: today's dark terminal
    let terminal: TerminalPalette?
    let scene: ScenePalette?
    /// text that glows like neon (nil: none does)
    var glow: Glow? = nil
    /// one the app comes with (else one of yours)
    let builtIn: Bool
    /// its file
    let source: String

    static func == (a: Theme, b: Theme) -> Bool { a.id == b.id && a.builtIn == b.builtIn && a.source == b.source }

    /// A theme file, checked: the theme, or every problem in it. `id`, if given, is the name the file
    /// goes by, which its own id has to match.
    static func load(_ text: String, id: String? = nil, builtIn: Bool, schema: Result<ThemeSchema, TOMLError> = ThemeSchema.bundled)
        -> Result<Theme, ThemeProblems> {
        let checked: ThemeSchema.Checked
        switch schema {
        case .failure(let e): return .failure(ThemeProblems([e]))
        case .success(let s):
            switch s.check(text) {
            case .failure(let p): return .failure(p)
            case .success(let c): checked = c
            }
        }
        let theme = checked["theme"] ?? [:], sky = checked["sky"] ?? [:], hues = checked["hues"] ?? [:]
        func string(_ section: [String: ThemeValue], _ key: String) -> String {
            if case .string(let s)? = section[key] { return s }
            return ""
        }
        func color(_ section: [String: ThemeValue], _ key: String) -> Color {
            if case .color(let c)? = section[key] { return c.color }
            return .clear
        }
        func themeColor(_ section: [String: ThemeValue], _ key: String) -> ThemeColor {
            if case .color(let c)? = section[key] { return c }
            return ThemeColor(r: 0, g: 0, b: 0, a: 0)
        }
        func colors(_ section: [String: ThemeValue], _ key: String) -> [Color] {
            if case .colors(let list)? = section[key] { return list.map(\.color) }
            return []
        }
        let themeID = string(theme, "id")
        if let id, id != themeID {
            return .failure(ThemeProblems([TOMLError(line: 1, message: "theme.id is \"\(themeID)\", but the file is \(id).toml: they have to match")]))
        }
        let scheme: ColorScheme = string(theme, "scheme") == "light" ? .light : .dark
        var order = 100
        if case .int(let n)? = theme["order"] { order = n }
        let font: Font.Design? = switch string(theme, "font") {
        case "monospaced": .monospaced
        case "rounded": .rounded
        case "serif": .serif
        default: nil
        }

        var stops: [Gradient.Stop] = []
        if case .stops(let list)? = sky["stops"] { stops = list.map { .init(color: $0.color.color, location: $0.at) } }
        var glows: [Sky.Glow] = []
        if case .glows(let list)? = sky["glows"] { glows = list.map { .init(color: $0.color.color, at: UnitPoint(x: $0.x, y: $0.y)) } }

        var syntax = scheme == .light ? SyntaxPalette.githubLight : .githubDark
        if let s = checked["syntax"] {
            syntax = SyntaxPalette(plain: color(s, "plain"), keyword: color(s, "keyword"), string: color(s, "string"),
                                   number: color(s, "number"), comment: color(s, "comment"), type: color(s, "type"),
                                   function: color(s, "function"), key: color(s, "key"), added: color(s, "added"),
                                   removed: color(s, "removed"))
        }
        var terminal: TerminalPalette?
        if let t = checked["terminal"] {
            var palette: [ThemeColor]?
            if case .colors(let list)? = t["palette"] { palette = list }
            terminal = TerminalPalette(background: themeColor(t, "background"), foreground: themeColor(t, "foreground"),
                                       cursor: themeColor(t, "cursor"), selection: themeColor(t, "selection"), palette: palette)
        }
        var scene: ScenePalette?
        if let s = checked["scene"] {
            var layers: [SceneLayer] = []
            if case .layers(let list)? = s["layer"] { layers = list }
            var motion = false
            if case .bool(let b)? = s["motion"] { motion = b }
            scene = ScenePalette(caption: string(s, "caption"), sky: colors(s, "sky"), motion: motion,
                                 reach: ScenePalette.Reach(rawValue: string(s, "reach")) ?? .top, layers: layers)
        }
        var glow: Glow?
        if let g = checked["glow"] {
            func on(_ key: String) -> Bool { if case .bool(let b)? = g[key] { return b }; return false }
            func number(_ key: String, _ fallback: Double) -> Double {
                switch g[key] {
                case .number(let n)?: n
                case .int(let n)?: Double(n)
                default: fallback
                }
            }
            glow = Glow(code: on("code"), titles: on("titles"), radius: number("radius", 4), strength: number("strength", 0.7))
        }
        return .success(Theme(
            id: themeID, name: string(theme, "name"), summary: string(theme, "summary"), scheme: scheme,
            family: string(theme, "family"), unlock: ThemeUnlock(string(theme, "unlock")), order: order, font: font,
            sky: Sky(stops: stops, surface: color(sky, "surface"), edge: color(sky, "edge"), track: color(sky, "track"), glows: glows),
            hues: Hues(accent: color(hues, "accent"), highlight: color(hues, "highlight"), alert: color(hues, "alert"),
                       warm: color(hues, "warm"), done: color(hues, "done"),
                       pinned: color(hues, hues["pinned"] == nil ? "warm" : "pinned"), ink: color(hues, "ink"),
                       alertInk: color(hues, "alert_ink"), chrome: hues["chrome"] == nil ? nil : color(hues, "chrome"),
                       series: colors(hues, "series")),
            syntax: syntax, terminal: terminal, scene: scene, glow: glow, builtIn: builtIn, source: text))
    }

    /// Whether you can pick it: a free one always, one you unlock once earned (and from then on), or
    /// all of them when an owner has unlocked them for you (`unlock_all`, for testing).
    func open(_ progress: ThemeProgress?, earned: Set<String>) -> Bool {
        guard unlock != nil else { return true }
        return earned.contains(id) || reached(progress) || progress?.unlockAll == true
    }

    /// Whether you've earned it: its count reached its goal.
    func reached(_ progress: ThemeProgress?) -> Bool {
        guard let unlock, let progress else { return false }
        return progress[keyPath: unlock.count] >= unlock.of
    }
}

/// A theme's scene: its own sky, top to bottom, and its layers, back to front (SceneLayers.swift).
struct ScenePalette: Equatable {
    /// Settings › Theme › Background's line
    var caption: String
    var sky: [Color]
    /// a layer moves (it only does with Motion on)
    var motion = false
    /// how much of Today and the Mac's list panes it covers
    var reach = Reach.top
    var layers: [SceneLayer]

    enum Reach: String {
        /// the top of Today (62%) and the bottom of a list pane, fading into the sky
        case top
        /// all of them, no fade (Blacklight's paint, below the cards as on the page James picked it from)
        case full
    }
}

// MARK: the registry

/// One of your themes that doesn't load: its id and what's wrong, for Settings › Theme to list.
struct ThemeTrouble: Identifiable, Equatable {
    let id: String
    let problems: ThemeProblems
}

/// Your themes, as core keeps them (ListThemes), and as kept on this device between launches.
struct YourThemes: Codable, Equatable {
    var version = 0
    var themes: [Entry] = []

    struct Entry: Codable, Equatable {
        let id: String
        let toml: String
        var updatedAt: String?

        enum CodingKeys: String, CodingKey {
            case id, toml
            case updatedAt = "updated_at"
        }
    }
}

/// Where your themes come from: core (API), or a fake in tests.
protocol ThemesSource {
    /// Yours, or nil when core has no themes routes yet (a 404).
    func myThemes() async throws -> YourThemes?
}

extension API: ThemesSource {}

/// Every theme there is: the built-ins the app comes with, and yours from core, kept between launches.
/// Views that read it update when yours change (it's observed).
@Observable final class ThemeRegistry {
    /// yours kept in the app's files, but not by tests (the Mac's run in the app's own). Yours changing
    /// redraws what reads ActiveLook; the hook is set once `shared` exists, as init must never reach it.
    static let shared: ThemeRegistry = {
        let registry = ThemeRegistry(cache: NSClassFromString("XCTestCase") == nil
                                     ? URL.applicationSupportDirectory.appending(path: "\(PairedBoard.folder("MessageBoard"))/themes.json") : nil)
        registry.changed = { ActiveLook.shared.reload(force: true) }
        return registry
    }()

    /// The themes/ folder the app comes with.
    static let folder: URL? = Bundle.main.url(forResource: "themes", withExtension: nil)

    /// The app's own, by order and name.
    private(set) var builtIns: [Theme] = []
    /// Yours that load, by order and name.
    private(set) var yours: [Theme] = []
    /// Yours that don't, with what's wrong.
    private(set) var troubles: [ThemeTrouble] = []
    /// core's version of yours (0: none yet)
    private(set) var version = 0

    /// every theme by id (observed: a view that drew one of yours redraws when it changes)
    private var byID: [String: Theme] = [:]
    @ObservationIgnored private let cache: URL?
    /// called after yours change (not while loading the kept ones in init)
    @ObservationIgnored var changed: (() -> Void)?
    /// when core was last asked, whether it's being asked now, and whether to ask once more after
    @MainActor @ObservationIgnored private var askedAt: Date?
    @MainActor @ObservationIgnored private var asking = false
    @MainActor @ObservationIgnored private var askAgain = false

    /// `cache`: where yours are kept between launches (nil: nowhere, as in tests).
    init(cache: URL?, folder: URL? = ThemeRegistry.folder) {
        self.cache = cache
        var themes: [Theme] = []
        let files = (folder.flatMap { try? FileManager.default.contentsOfDirectory(at: $0, includingPropertiesForKeys: nil) } ?? [])
            .filter { $0.pathExtension == "toml" && $0.lastPathComponent != "schema.toml" }
        for file in files {
            let id = file.deletingPathExtension().lastPathComponent
            guard let text = try? String(contentsOf: file, encoding: .utf8) else { continue }
            // the tests check every built-in loads; one that doesn't is left out rather than shown broken
            if case .success(let theme) = Theme.load(text, id: id, builtIn: true) { themes.append(theme) }
        }
        builtIns = Self.sorted(themes)
        // yours as kept at the last launch: taken as they are, nothing written or told (`shared` may be
        // what's being made: reaching it from here traps)
        if let cache, let data = try? Data(contentsOf: cache), let kept = try? JSONDecoder().decode(YourThemes.self, from: data) {
            take(kept)
        }
        reindex()
    }

    /// Every theme you can pick from: the built-ins, then yours.
    var all: [Theme] { builtIns + yours }

    func theme(_ id: String) -> Theme? { byID[id] }

    /// What a launch says yours are at (GET …/launch's `themes`): asked for only if that moved, and then
    /// not again for 10 minutes either way.
    @MainActor func told(version v: Int, by source: ThemesSource) async {
        if v == version {
            askedAt = Date()
            return
        }
        await refresh(source, force: true)
    }

    /// Yours from core, at most every 10 minutes unless `force`d (`themes.updated`, a gap in events). One
    /// ask at a time: a forced one while another's out asks once more after it (a burst of `themes.updated`
    /// is two asks), and an answer older than what's here is left (404 aside: core has none).
    @MainActor func refresh(_ source: ThemesSource, force: Bool = false) async {
        if asking {
            if force { askAgain = true }
            return
        }
        if !force, let asked = askedAt, Date().timeIntervalSince(asked) < 600 { return }
        asking = true
        defer { asking = false }
        repeat {
            askAgain = false
            askedAt = Date()
            let got: YourThemes?
            do { got = try await source.myThemes() } catch { continue }
            if let got, got.version < version { continue }        // overtaken by a newer one
            adopt(got ?? YourThemes())                             // a 404: none (core without the routes yet)
        } while askAgain
    }

    /// Yours as core has them now: each checked (a built-in's id can't be taken), kept for the next launch.
    func adopt(_ got: YourThemes) {
        guard take(got) else { return }
        reindex()
        if let cache, let data = try? JSONEncoder().encode(got) {
            try? FileManager.default.createDirectory(at: cache.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? data.write(to: cache, options: .atomic)
        }
        changed?()
    }

    /// Yours checked and in place; false if they're what's here already.
    @discardableResult private func take(_ got: YourThemes) -> Bool {
        let builtInIDs = Set(builtIns.map(\.id))
        var themes: [Theme] = [], troubles: [ThemeTrouble] = []
        for entry in got.themes {
            if builtInIDs.contains(entry.id) {
                troubles.append(ThemeTrouble(id: entry.id, problems: ThemeProblems([TOMLError(line: 1, message: "\(entry.id) is a built-in theme's id: copy it with `pointman themes new <id> --from \(entry.id)`")])))
                continue
            }
            switch Theme.load(entry.toml, id: entry.id, builtIn: false) {
            case .success(let theme): themes.append(theme)
            case .failure(let problems): troubles.append(ThemeTrouble(id: entry.id, problems: problems))
            }
        }
        let sorted = Self.sorted(themes)
        let troubled = troubles.sorted { $0.id < $1.id }
        guard sorted != yours || troubled != self.troubles || got.version != version else { return false }
        yours = sorted
        self.troubles = troubled
        version = got.version
        return true
    }

    private func reindex() {
        byID = Dictionary(all.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
    }

    private static func sorted(_ themes: [Theme]) -> [Theme] {
        themes.sorted { ($0.order, $0.name.lowercased(), $0.id) < ($1.order, $1.name.lowercased(), $1.id) }
    }
}

extension AppModel {
    /// Your themes from core: with the status (at most every 10 minutes), and at once on `themes.updated`
    /// or after a gap in events.
    @MainActor func refreshThemes(force: Bool = false) async {
        guard let api else { return }
        await ThemeRegistry.shared.refresh(api, force: force)
    }
}
