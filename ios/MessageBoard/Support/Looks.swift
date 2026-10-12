import SwiftUI

// The apps' themes, "looks" in the code (James, thread 649 [1987], [1988]; designed in Open Design,
// [1971]-[1983], then through the board's Open Design integration). Each is one file since MB-380
// (thread 5827 [6198]; docs/dev/themes.md, Themes.swift): the built-ins in the repo's themes/ folder,
// which the apps bundle (Pointman's own Day and Night, brand v1; Dawn and Pulse; Dusk, Aurora and Loft that
// you unlock; Hackerman; Catppuccin's four flavours), and yours from core.
//
// Automatic follows the system's light and dark (which can switch at sunset), with a day theme (any
// light one) and a night theme (any dark one) picked in Settings › Theme (James, 649 [2234]); or
// Settings › Theme picks one for good. Each theme sets the whole palette (Hues: accent, highlight,
// alert, warm, done; [2231], [2233]), and colours keep their meanings (Tokens.swift): alert is a red,
// warm an orange, done a green, in the theme's shade. Dawn and Pulse's accent is Ink, no colour ([2305]).
// What earns a theme is counted by core (GET /v1/me/progress); once earned, it stays. Shared with the Mac.

/// What Settings › Theme has picked: Automatic, or one theme for good, by its id.
struct Look: Hashable, Identifiable, RawRepresentable {
    let rawValue: String

    init(rawValue: String) { self.rawValue = rawValue }
    init(_ id: String) { rawValue = id }

    static let key = "look"
    static let automatic = Look("automatic")
    var id: String { rawValue }

    /// What it comes to: itself, or Automatic when it names a theme there isn't (one of yours deleted on
    /// another device), which then follows the system, is ticked in Settings and says so.
    var known: Look { self == .automatic || ThemeRegistry.shared.theme(rawValue) != nil ? self : .automatic }

    /// The theme showing in a colour scheme: Automatic's day theme in light and night theme in dark, or the
    /// one picked.
    func resolved(_ scheme: ColorScheme) -> Theme {
        if self != .automatic, let theme = ThemeRegistry.shared.theme(rawValue) { return theme }
        return ActiveLook.shared.shown(scheme)
    }

    /// The colour scheme it asks the window for: its theme's, or none (Automatic, or a theme that's gone,
    /// follows the system's).
    var preferredScheme: ColorScheme? { known == .automatic ? nil : ThemeRegistry.shared.theme(rawValue)?.scheme }

    /// Settings' line for it.
    var name: String { known == .automatic ? "Automatic" : ThemeRegistry.shared.theme(rawValue)?.name ?? rawValue }

    /// The settings that kept a theme before theme files (MB-380), moved once: Catppuccin was a theme with
    /// a flavour of its own (`look` "catppuccin", `catppuccin` "latte"), "catppuccin.latte" by day or
    /// night, and one Background switch for its four flavours.
    static func migrate(_ defaults: UserDefaults) {
        let flavour = defaults.string(forKey: "catppuccin") ?? "mocha"
        if defaults.string(forKey: key) == "catppuccin" { defaults.set("catppuccin-\(flavour)", forKey: key) }
        if let v = defaults.string(forKey: LookDefaults.dayKey), v.hasPrefix("catppuccin.") {
            defaults.set(v.replacingOccurrences(of: ".", with: "-"), forKey: LookDefaults.dayKey)
        }
        if let v = defaults.string(forKey: LookDefaults.nightKey), v.hasPrefix("catppuccin.") {
            defaults.set(v.replacingOccurrences(of: ".", with: "-"), forKey: LookDefaults.nightKey)
        }
        if let on = defaults.object(forKey: "backgroundOn.catppuccin") as? Bool {
            for f in ["latte", "frappe", "macchiato", "mocha"] where defaults.object(forKey: "backgroundOn.catppuccin-\(f)") == nil {
                defaults.set(on, forKey: "backgroundOn.catppuccin-\(f)")
            }
            defaults.removeObject(forKey: "backgroundOn.catppuccin")
        }
        defaults.removeObject(forKey: "catppuccin")
        defaults.removeObject(forKey: "backgroundMigrated")
        LookDefaults.pin(defaults)
    }
}

/// Automatic's day and night themes, by id.
enum LookDefaults {
    static let dayKey = "lookDay"
    static let nightKey = "lookNight"
    /// until you pick others: Pointman's own since brand v1 (thread 7991 [8914])
    static let day = "day"
    static let night = "night"

    /// People keep the theme they have: a device set up before brand v1 that never picked Automatic's themes
    /// keeps Dawn and Pulse, the defaults then, written down once. A new one writes Day and Night, so pairing
    /// it later changes nothing. Set up: it was paired (`serverURL`, or the `deviceName` that outlives
    /// signing out).
    static func pin(_ defaults: UserDefaults) {
        let before = defaults.object(forKey: "serverURL") != nil || defaults.object(forKey: "deviceName") != nil
        if defaults.string(forKey: dayKey) == nil { defaults.set(before ? "dawn" : day, forKey: dayKey) }
        if defaults.string(forKey: nightKey) == nil { defaults.set(before ? "pulse" : night, forKey: nightKey) }
    }
}

/// What core counts toward the themes you unlock (GET /v1/me/progress).
struct ThemeProgress: Equatable {
    var daysOnBoard = 0
    var daysInARow = 0
    var decisionsAnswered = 0
    /// every theme open, set by an owner or admin (not kept as earned, so it can be turned off)
    var unlockAll = false

    /// Themes earned are kept on the device: a streak that ends doesn't take one back.
    static let earnedKey = "themesEarned"
    static func earned(_ stored: String) -> Set<String> { Set(stored.split(separator: ",").map(String.init)) }
}

extension BoardV1 {
    /// Your days on the board, your streak (in this device's time zone) and decisions answered.
    func progress() async throws -> ThemeProgress {
        switch try await client.myProgress(query: .init(tz: TimeZone.current.secondsFromGMT() / 60)) {
        case .ok(let ok):
            let p = try ok.body.json
            return ThemeProgress(daysOnBoard: p.daysOnBoard, daysInARow: p.daysInARow, decisionsAnswered: p.decisionsAnswered,
                                 unlockAll: p.unlockAll ?? false)
        case .unprocessableContent: throw Failure(status: 422, code: "invalid_request", message: "Core couldn't count that.")
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension EnvironmentValues {
    /// The theme picked in Settings (`.lookScheme()` sets it for a window), or the one a render draws.
    @Entry var look: Look = .automatic
    /// In a pane that draws its own sky see-through (`app.panes.opacity` under 1), how much of it: the skies
    /// of what's in the pane are left out, so the pane's is the one sky there (nil: anywhere else).
    @Entry var paneSky: Double? = nil
}

/// A theme's sky and surfaces.
struct Sky {
    /// top to bottom, behind everything
    let stops: [Gradient.Stop]
    /// cards and grouped rows on the sky
    let surface: Color
    /// their edge
    let edge: Color
    /// a ring's or a bar's empty track
    let track: Color
    /// soft light at the top of the sky (Aurora's northern lights)
    var glows: [Glow] = []

    struct Glow {
        let color: Color
        let at: UnitPoint
    }

    /// The sky for a theme, in the colour scheme in use (Automatic: its day theme's in light, its
    /// night theme's in dark).
    static func of(_ scheme: ColorScheme, look: Look = .automatic) -> Sky { look.resolved(scheme).sky }

    static func hex(_ v: UInt32) -> Color {
        Color(red: Double(v >> 16 & 0xFF) / 255, green: Double(v >> 8 & 0xFF) / 255, blue: Double(v & 0xFF) / 255)
    }
}

extension EnvironmentValues {
    /// The theme's sky here: its theme and the colour scheme.
    var sky: Sky { Sky.of(colorScheme, look: look) }
}

/// The theme's surface (a card on the sky), as a fill: `.background(LookSurface(), in: shape)`.
struct LookSurface: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { environment.sky.surface }
}

/// The sky's own colour at its top or bottom: for a bar that has to hide what scrolls under it at
/// that edge of a pane on the sky (the Mac's thread title and reply box, MB-178), with no seam. Behind a
/// bar, `.skyEdgeBackground(top:)` darkens it with the window's vignette too, as the sky beside it.
struct SkyEdge: ShapeStyle {
    let top: Bool
    static let topEdge = SkyEdge(top: true)
    static let bottomEdge = SkyEdge(top: false)
    func resolve(in environment: EnvironmentValues) -> Color {
        let stops = environment.sky.stops
        return (top ? stops.first : stops.last)?.color ?? .clear
    }
}

extension View {
    /// Behind a bar at a pane's top or bottom: the sky's own colour there (SkyEdge), darkened by the window's
    /// vignette as the sky beside it is (`app.vignette`).
    func skyEdgeBackground(top: Bool) -> some View {
        background { Rectangle().fill(SkyEdge(top: top)).overlay { VignetteShade() }.ignoresSafeArea() }
    }
}

/// The edge of a card on the theme's sky.
struct LookEdge: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { environment.sky.edge }
}

/// A ring's or a bar's empty track on the theme's sky.
struct LookTrack: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { environment.sky.track }
}

/// The theme's sky, filling the screen behind a list or a page.
struct SkyBackground: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look
    @Environment(\.paneSky) private var paneSky

    var body: some View {
        if paneSky != nil {
            Color.clear.ignoresSafeArea()          // the pane's own see-through sky is behind it (PaneSky)
        } else {
            drawn
        }
    }

    private var drawn: some View {
        let sky = Sky.of(scheme, look: look)
        return LinearGradient(stops: sky.stops, startPoint: .top, endPoint: .bottom)
            .overlay {
                GeometryReader { size in
                    ForEach(Array(sky.glows.enumerated()), id: \.offset) { _, glow in
                        Ellipse().fill(RadialGradient(colors: [glow.color, glow.color.opacity(0)], center: .center,
                                                      startRadius: 0, endRadius: size.size.width * 0.5))
                            .frame(width: size.size.width * 1.1, height: size.size.width * 0.6)
                            .position(x: size.size.width * glow.at.x, y: size.size.height * glow.at.y)
                    }
                }
                // a glow reaches past the sky's edge (1.1 times its width, wherever the theme puts it), and a
                // clip doesn't stop it taking clicks: a panel's glow took them off the panel to its left (James,
                // 1018 [6697]-[6952]). A sky is only ever behind things
                .allowsHitTesting(false)
            }
            .overlay { VignetteShade() }                  // darker toward the window's edges (app.vignette)
            .ignoresSafeArea()
    }
}

/// A pane's own sky, `opacity` of it (`app.panes.opacity`; James, thread 5827 [6494]): what's behind the
/// pane shows through. Put the pane's content in `.environment(\.paneSky, opacity)`, so its own skies
/// step aside for this one. A panel floats on the window's vignette as it is: none of it here.
struct PaneSky: View {
    let opacity: Double

    var body: some View {
        SkyBackground().environment(\.paneSky, nil).environment(\.vignette, .off).opacity(opacity)
    }
}

extension View {
    /// A list or a scroll view on the theme's sky: its own background hidden, its rows on the sky
    /// (plain lists) or on the theme's surface (grouped ones).
    func lookSky() -> some View { modifier(LookSky()) }

    /// A row of a grouped list as a card on the sky.
    func lookRow() -> some View { modifier(LookRow()) }

    /// The theme picked in Settings, for this window: its colour scheme and its sky.
    func lookScheme() -> some View { modifier(LookScheme()) }
}

private struct LookSky: ViewModifier {
    func body(content: Content) -> some View {
        content.scrollContentBackground(.hidden).background { SkyBackground() }
    }
}

private struct LookRow: ViewModifier {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look

    func body(content: Content) -> some View {
        content.listRowBackground(Sky.of(scheme, look: look).surface)
    }
}

private struct LookScheme: ViewModifier {
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night
    @Environment(\.colorScheme) private var scheme

    /// Automatic asks for no colour scheme, so `scheme` is the system's, and picks its day or night theme by it.
    func body(content: Content) -> some View {
        let shown = look.known.resolved(scheme)
        content.lookPalette(shown).preferredColorScheme(look.preferredScheme)
    }
}

extension View {
    /// One theme's palette and sky, for what's inside: its accent as the tint (and as `Color.accentColor`,
    /// so nothing shows the app's own), its sky, and its type (Hackerman's monospaced). `.lookScheme()` uses
    /// it with the theme picked in Settings (Automatic's showing one); renders use it with each theme.
    func lookPalette(_ theme: Theme) -> some View {
        tint(theme.hues.accent).accentColor(theme.hues.accent)
            .fontDesign(theme.font)
            .environment(\.look, Look(theme.id))
    }
}

/// A theme's colours for what things mean: Tokens.swift's `Tone` reads them from the theme in use
/// (ActiveLook), so every badge, dot, card and tint follows it. Each theme tunes them to its sky and
/// they keep their meanings (ui-rules.md): alert is a red, warm an orange, done a green (Hackerman's
/// is a terminal's cyan, its green being the accent).
struct Hues {
    /// new, or at work: unread counts and dots, links, agents working, the tint
    var accent: Color
    /// what's picked out: an open row, the post you jumped to, a word you searched for
    var highlight: Color
    /// needs you, or failed
    var alert: Color = .red
    /// a decision, or a run past its estimate
    var warm: Color = .orange
    /// done, or here now
    var done: Color = .green
    /// text and icons on the accent (a count badge, a button): the board's own is Ink's opposite; dark on
    /// pastels and neon
    var ink: Color = .white
    /// and on the alert (an "@2" badge): white in every theme, as a red badge's number is everywhere
    /// (MB-194; James, 649 [2951]: the dark themes had it near black)
    var alertInk: Color = .white
    /// a chart's series, in order (valence aside: done for positive, alert for negative)
    var series: [Color]

    /// One set in light and another in dark (Automatic's day and night themes).
    static func adaptive(light: Hues, dark: Hues) -> Hues {
        let a = Color.adaptive
        return Hues(accent: a(light.accent, dark.accent), highlight: a(light.highlight, dark.highlight),
                    alert: a(light.alert, dark.alert), warm: a(light.warm, dark.warm), done: a(light.done, dark.done),
                    ink: a(light.ink, dark.ink), alertInk: a(light.alertInk, dark.alertInk),
                    series: (0..<max(light.series.count, dark.series.count)).map {
                        a(light.series[$0 % light.series.count], dark.series[$0 % dark.series.count])
                    })
    }
}

/// The theme in use, for what can't read it from the environment: Tokens.swift's `Tone` is a plain
/// `Color` in some 80 places, so it reads its colours here, and views that use it update when the theme
/// does (it's observed). Kept from the settings `.lookScheme()` reads (Settings › Theme, or `-look` at
/// launch) and the themes there are (ThemeRegistry).
@Observable final class ActiveLook {
    static let shared = ActiveLook()

    private(set) var look = Look.automatic
    private(set) var day: Theme
    private(set) var night: Theme
    /// its colours: for Automatic, the day theme's in light and the night theme's in dark
    private(set) var hues: Hues
    /// and how it colours code, the same way (MB-208)
    private(set) var syntax: SyntaxPalette
    /// one more each time it changes, for what draws outside SwiftUI (terminals) to follow
    private(set) var revision = 0

    @ObservationIgnored private var watching: NSObjectProtocol?
    @ObservationIgnored private var ids: [String] = []

    private init() {
        // the Mac's tests run in the app's own settings: they test the move on settings of their own
        if NSClassFromString("XCTestCase") == nil { Look.migrate(.standard) }
        let themes = ThemeRegistry.shared
        // the built-ins always have Day and Night (the tests check)
        let first = themes.theme(LookDefaults.day)!
        day = first
        night = themes.theme(LookDefaults.night)!
        hues = first.hues
        syntax = first.syntax
        reload(force: true)
        watching = NotificationCenter.default.addObserver(forName: UserDefaults.didChangeNotification, object: nil,
                                                          queue: nil) { [weak self] _ in
            if Thread.isMainThread { self?.reload() } else { DispatchQueue.main.async { self?.reload() } }
        }
    }

    /// Reads the settings again (they changed, or a test set them), or the themes (yours arrived: `force`).
    func reload(force: Bool = false) {
        let defaults = UserDefaults.standard
        let themes = ThemeRegistry.shared
        let look = (defaults.string(forKey: Look.key).map { Look($0) } ?? .automatic).known
        let dayID = defaults.string(forKey: LookDefaults.dayKey) ?? LookDefaults.day
        let nightID = defaults.string(forKey: LookDefaults.nightKey) ?? LookDefaults.night
        let ids = [look.rawValue, dayID, nightID]
        guard force || ids != self.ids else { return }
        self.ids = ids
        self.look = look
        revision += 1
        day = themes.theme(dayID) ?? themes.theme(LookDefaults.day)!
        night = themes.theme(nightID) ?? themes.theme(LookDefaults.night)!
        if look != .automatic, let one = themes.theme(look.rawValue) {
            hues = one.hues
            syntax = one.syntax
        } else {
            hues = .adaptive(light: day.hues, dark: night.hues)
            syntax = .adaptive(light: day.syntax, dark: night.syntax)
        }
    }

    /// The theme showing in a colour scheme.
    func shown(_ scheme: ColorScheme) -> Theme {
        if look != .automatic, let one = ThemeRegistry.shared.theme(look.rawValue) { return one }
        return scheme == .dark ? night : day
    }

    /// Its terminals' colours in a colour scheme (nil: today's dark terminal).
    func terminal(_ scheme: ColorScheme) -> TerminalPalette? { shown(scheme).terminal }

    /// A terminal's colours as `app.panes.terminal.theme` says, in a colour scheme.
    func terminal(_ scheme: ColorScheme, theme id: String) -> TerminalPalette? {
        Self.terminal(id, in: ThemeRegistry.shared) { terminal(scheme) }
    }

    /// A terminal's colours for `app.panes.terminal.theme` (James, thread 5827 [6494]): "auto" is the theme
    /// showing's (what `auto` gives), a theme's id that theme's own (nil: today's dark terminal, if it has
    /// no [terminal]), and an id the app doesn't know is "auto".
    static func terminal(_ id: String, in themes: ThemeRegistry, auto: () -> TerminalPalette?) -> TerminalPalette? {
        guard id != AppConfig.automaticTerminal, let theme = themes.theme(id) else { return auto() }
        return theme.terminal
    }
}

/// How a terminal is drawn: its colours (nil: today's dark terminal) and how opaque its background is,
/// the sky showing through the rest (`app.panes.terminal.*`).
struct TerminalLook: Equatable {
    var palette: TerminalPalette?
    var opacity: Double = 1

    /// As your settings say, in a colour scheme (no settings yet: the theme showing's, solid).
    static func of(_ config: AppConfig?, _ scheme: ColorScheme) -> TerminalLook {
        let settings = config ?? AppConfig()
        return TerminalLook(palette: ActiveLook.shared.terminal(scheme, theme: settings.terminalTheme),
                            opacity: settings.terminalOpacity)
    }

    /// whether the sky shows through it
    var seeThrough: Bool { opacity < 1 }
}

/// A terminal's background around its text, where it's see-through: its card less the terminal's own
/// frame (`inset` in), which Ghostty fills at the same opacity; filled under it as well, the two would
/// add up to a darker one.
struct TerminalMargin<S: Shape>: Shape {
    let shape: S
    let inset: CGFloat

    func path(in rect: CGRect) -> Path {
        var path = shape.path(in: rect)
        path.addRect(rect.insetBy(dx: inset, dy: inset))
        return path
    }
}

extension View {
    /// A terminal's background in its card: solid as it's always been, or see-through around its text.
    func terminalBackground<S: Shape>(_ color: Color, _ look: TerminalLook, in shape: S, inset: CGFloat) -> some View {
        background {
            if look.seeThrough {
                TerminalMargin(shape: shape, inset: inset).fill(color.opacity(look.opacity), style: FillStyle(eoFill: true))
            } else {
                shape.fill(color)
            }
        }
    }
}

extension Color {
    /// One colour in light, another in dark.
    static func adaptive(light: Color, dark: Color) -> Color {
        #if os(macOS)
        Color(nsColor: NSColor(name: nil) { $0.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? NSColor(dark) : NSColor(light) })
        #else
        Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? UIColor(dark) : UIColor(light) })
        #endif
    }
}

/// A row of Settings › Theme.
enum ThemeEntry: Identifiable {
    case automatic
    case theme(Theme)
    /// themes of one family (Catppuccin's four flavours): one row, with a picker under it while it's picked
    case family(ThemeFamily)
    /// one of yours that doesn't load, with what's wrong
    case trouble(ThemeTrouble)

    var id: String {
        switch self {
        case .automatic: "automatic"
        case .theme(let t): t.id
        case .family(let f): "family:\(f.id)"
        case .trouble(let t): "trouble:\(t.id)"
        }
    }

    /// Automatic, the built-ins, then yours (each by order and name, a family where its first one is),
    /// then yours that don't load.
    static func list(_ registry: ThemeRegistry) -> [ThemeEntry] {
        var out: [ThemeEntry] = [.automatic]
        var families: Set<String> = []
        let all = registry.all
        for theme in all {
            let members = theme.family.isEmpty ? [theme] : all.filter { $0.family == theme.family }
            guard members.count > 1 else { out.append(.theme(theme)); continue }
            // a family of yours, or one of yours in a built-in family (`themes new --from catppuccin-latte`), is
            // one row where its first one is, the built-ins first in its picker
            guard families.insert(theme.family).inserted else { continue }
            out.append(.family(ThemeFamily(id: theme.family, members: members)))
        }
        return out + registry.troubles.map { .trouble($0) }
    }

    /// Whether it's the one picked.
    func holds(_ look: Look) -> Bool {
        switch self {
        case .automatic: look == .automatic
        case .theme(let t): look.rawValue == t.id
        case .family(let f): f.members.contains { $0.id == look.rawValue }
        case .trouble: false
        }
    }

    /// Whether you can pick it (a family: any of it).
    func open(_ progress: ThemeProgress?, earned: Set<String>) -> Bool {
        switch self {
        case .automatic: true
        case .theme(let t): t.open(progress, earned: earned)
        case .family(let f): f.members.contains { $0.open(progress, earned: earned) }
        case .trouble: false
        }
    }

    /// What picking it sets: a family's one already picked, else its first you can pick.
    func pick(_ look: Look, _ progress: ThemeProgress?, earned: Set<String>) -> Look? {
        switch self {
        case .automatic: return .automatic
        case .theme(let t): return Look(t.id)
        case .family(let f):
            if holds(look) { return look }
            return f.members.first { $0.open(progress, earned: earned) }.map { Look($0.id) }
        case .trouble: return nil
        }
    }
}

/// Themes with the same `family`, shown as one.
struct ThemeFamily: Equatable {
    let id: String
    let members: [Theme]

    /// The words their names start with ("Catppuccin" for "Catppuccin Latte", "Catppuccin Mocha"…), else the
    /// family's id.
    var name: String { prefix.isEmpty ? id.prefix(1).uppercased() + id.dropFirst() : prefix.joined(separator: " ") }

    /// A member's own name, in the picker: "Latte" (one of yours named otherwise keeps its whole name).
    func short(_ theme: Theme) -> String {
        let words = theme.name.split(separator: " ")
        guard !prefix.isEmpty, words.count > prefix.count, Array(words.prefix(prefix.count)) == prefix else { return theme.name }
        return words.dropFirst(prefix.count).joined(separator: " ")
    }

    /// the words the built-ins' names start with (yours' if it has none), as long as each has more
    private var prefix: [Substring] {
        let named = members.contains(where: \.builtIn) ? members.filter(\.builtIn) : members
        let names = named.map { $0.name.split(separator: " ") }
        guard let first = names.first else { return [] }
        var n = 0
        while names.allSatisfy({ $0.count > n + 1 && $0[n] == first[n] }) { n += 1 }
        return Array(first.prefix(n))
    }
}

/// A stop of Settings › Theme's keys: a theme's row, a picker under one, or a switch.
enum ThemeKeyStop: Hashable {
    case row(String)
    case day, night, family, background, motion

    /// The order ↑ and ↓ go through: each theme you can pick (a locked or broken one is never a stop), the
    /// pickers under the one picked (Automatic's day and night, a family's flavour), then Background (when
    /// the theme has a scene) and Motion.
    static func order(_ entries: [ThemeEntry], look: Look, open: (ThemeEntry) -> Bool, background: Bool) -> [ThemeKeyStop] {
        var out: [ThemeKeyStop] = []
        for entry in entries where open(entry) {
            out.append(.row(entry.id))
            if case .automatic = entry, look == .automatic { out += [.day, .night] }
            if case .family = entry, entry.holds(look) { out.append(.family) }
        }
        if background { out.append(.background) }
        out.append(.motion)
        return out
    }

    /// The stop `by` away in `order` (nil past either end).
    func step(_ by: Int, in order: [ThemeKeyStop]) -> ThemeKeyStop? {
        guard let i = order.firstIndex(of: self), order.indices.contains(i + by) else { return nil }
        return order[i + by]
    }
}

/// Where the keys are in Settings › Theme, and the order they move in.
struct ThemeKeys {
    var focus: FocusState<ThemeKeyStop?>.Binding
    let order: [ThemeKeyStop]
}

extension View {
    /// A stop of Settings › Theme's keys on the Mac (James, 5179 [5994]: everything by keyboard): ↑ and ↓
    /// move to the next stop, Return and Space `activate` it (pick a theme, flip a switch, the next choice of
    /// a picker), ← and → `change` a picker's choice. Nothing on iOS.
    func themeStop(_ stop: ThemeKeyStop, _ keys: ThemeKeys, activate: @escaping () -> Void,
                   change: ((Int) -> Void)? = nil) -> some View {
        modifier(ThemeStopKeys(stop: stop, keys: keys, activate: activate, change: change))
    }
}

private struct ThemeStopKeys: ViewModifier {
    let stop: ThemeKeyStop
    let keys: ThemeKeys
    let activate: () -> Void
    let change: ((Int) -> Void)?

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .focusable(keys.order.contains(stop))
            .focused(keys.focus, equals: stop)
            .onKeyPress(.downArrow) { move(1) }
            .onKeyPress(.upArrow) { move(-1) }
            .onKeyPress(.return) { activate(); return .handled }
            .onKeyPress(.space) { activate(); return .handled }
            .onKeyPress(.leftArrow) { turn(-1) }
            .onKeyPress(.rightArrow) { turn(1) }
        #else
        content
        #endif
    }

    private func move(_ by: Int) -> KeyPress.Result {
        guard let next = stop.step(by, in: keys.order) else { return .ignored }
        keys.focus.wrappedValue = next
        return .handled
    }

    private func turn(_ by: Int) -> KeyPress.Result {
        guard let change else { return .ignored }
        change(by)
        return .handled
    }
}

/// The choice `by` along from `current` in `choices`, round at the ends.
func cycled<T: Equatable>(_ current: T, in choices: [T], by: Int) -> T? {
    guard !choices.isEmpty else { return nil }
    let i = choices.firstIndex(of: current) ?? (by > 0 ? -1 : 0)
    return choices[((i + by) % choices.count + choices.count) % choices.count]
}

/// Settings › Theme, under a family when it's picked: which of it (Catppuccin's flavour, Pointman's Night or
/// Day), under the family's name.
struct FamilyPicker: View {
    let family: ThemeFamily
    let open: (Theme) -> Bool
    let keys: ThemeKeys
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        let choices = family.members.filter { open($0) || Look($0.id) == look }.map { Look($0.id) }
        Picker(family.name, selection: $look) {
            ForEach(family.members.filter { choices.contains(Look($0.id)) }) { Text(family.short($0)).tag(Look($0.id)) }
        }
        .accessibilityIdentifier("family-picker")
        .themeStop(.family, keys, activate: { turn(choices, 1) }, change: { turn(choices, $0) })
    }

    private func turn(_ choices: [Look], _ by: Int) {
        if let next = cycled(look, in: choices, by: by) { look = next }
    }
}

/// Settings › Theme, under Automatic when it's picked: the theme by day (a light one) and the theme by
/// night (a dark one), of the ones you've opened.
struct DayNightPicker: View {
    let open: (Theme) -> Bool
    let keys: ThemeKeys
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night

    var body: some View {
        let all = ThemeRegistry.shared.all
        let days = all.filter { $0.scheme == .light && (open($0) || $0.id == day) }.map(\.id)
        let nights = all.filter { $0.scheme == .dark && (open($0) || $0.id == night) }.map(\.id)
        Picker("By day", selection: $day) {
            ForEach(all.filter { days.contains($0.id) }) { Text($0.name).tag($0.id) }
        }
        .accessibilityIdentifier("day-picker")
        .themeStop(.day, keys, activate: { day = cycled(day, in: days, by: 1) ?? day },
                   change: { day = cycled(day, in: days, by: $0) ?? day })
        Picker("By night", selection: $night) {
            ForEach(all.filter { nights.contains($0.id) }) { Text($0.name).tag($0.id) }
        }
        .accessibilityIdentifier("night-picker")
        .themeStop(.night, keys, activate: { night = cycled(night, in: nights, by: 1) ?? night },
                   change: { night = cycled(night, in: nights, by: $0) ?? night })
    }
}

/// Settings › Theme: the themes, each with a swatch of its sky (the ones you unlock show what earns them
/// and how far you are, and open once you're there; yours that don't load say why), then Background and
/// Motion. On the Mac it's all one run for the keys, starting on the theme in use.
struct ThemeSettings: View {
    /// the Mac's section title
    var title: String? = nil
    /// the iPhone's line under the themes about the ones you unlock
    var unlockFooter = false
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(ThemeProgress.earnedKey) private var earnedList = ""
    @State private var progress: ThemeProgress?
    @FocusState private var focus: ThemeKeyStop?
    /// on a Settings page, whose keys start in its sidebar: the themes don't take them as they show
    @Environment(\.settingStops) private var stops

    var body: some View {
        let earned = ThemeProgress.earned(earnedList)
        let entries = ThemeEntry.list(ThemeRegistry.shared)
        let picked = look.known
        let open = { (entry: ThemeEntry) in entry.open(self.progress, earned: earned) }
        let keys = ThemeKeys(focus: $focus, order: ThemeKeyStop.order(entries, look: picked, open: open,
                                                                     background: picked.resolved(scheme).scene != nil))
        Section {
            LookPicker(entries: entries, progress: progress, earned: earned, keys: keys)
        } header: {
            if let title { Text(title) }
        } footer: {
            if unlockFooter { Text("Dusk, Aurora and Loft open as you use the board: days in a row, days on it, and decisions you answer.") }
        }
        .task { await loadProgress() }
        .onAppear {
            #if os(macOS)
            if stops == nil, let current = entries.first(where: { $0.holds(picked) }) { focus = .row(current.id) }   // the keys start on the theme in use
            #endif
        }
        Section {
            BackdropPicker(keys: keys)
        } footer: {
            Text("Each theme has a scene of its own, behind Today's rings.")
        }
    }

    private func loadProgress() async {
        guard let api = model.api, let got = try? await BoardV1(api).progress() else { return }
        progress = got
        var earned = ThemeProgress.earned(earnedList)
        for theme in ThemeRegistry.shared.all where theme.reached(got) { earned.insert(theme.id) }
        let list = earned.sorted().joined(separator: ",")
        if list != earnedList { earnedList = list }
    }
}

/// Settings › Theme's rows: each theme (a family as one, with its picker under it while it's picked), and
/// Automatic's day and night pickers under it.
struct LookPicker: View {
    let entries: [ThemeEntry]
    let progress: ThemeProgress?
    let earned: Set<String>
    let keys: ThemeKeys
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        let picked = look.known
        ForEach(entries) { entry in
            let open = entry.open(progress, earned: earned)
            let pick = { if open, let next = entry.pick(picked, progress, earned: earned) { look = next } }
            Button(action: pick) {
                ThemeRow(entry: entry, picked: entry.holds(picked), open: open, progress: progress)
            }
            .buttonStyle(.plain)
            .disabled(!open)
            .themeStop(.row(entry.id), keys, activate: pick)
            .accessibilityAddTraits(entry.holds(picked) ? .isSelected : [])
            if case .automatic = entry, picked == .automatic {
                DayNightPicker(open: { $0.open(progress, earned: earned) }, keys: keys)
            }
            if case .family(let family) = entry, entry.holds(picked) {
                FamilyPicker(family: family, open: { $0.open(progress, earned: earned) }, keys: keys)
            }
        }
    }
}

/// The iPhone's Settings row for the theme: its name, opening the list (so Settings stays short).
struct ThemeLink: View {
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        NavigationLink {
            Form { ThemeSettings(unlockFooter: true) }
                .navigationTitle("Theme")
        } label: {
            LabeledContent("Theme", value: look.name)
        }
    }
}

/// One row in Settings › Theme: its swatch, name and line, then a tick, or the ring of what earns it.
struct ThemeRow: View {
    let entry: ThemeEntry
    let picked: Bool
    let open: Bool
    let progress: ThemeProgress?
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        HStack(spacing: Space.m) {
            swatch
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.body.weight(picked ? .semibold : .regular))
                Text(line).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: Space.s)
            if picked {
                Image(systemName: "checkmark").font(.body.weight(.semibold)).foregroundStyle(Tone.new)
            } else if case .trouble = entry {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Tone.warm).accessibilityHidden(true)
            } else if !open, let unlock = locked?.unlock {
                let have = progress?[keyPath: unlock.count] ?? 0
                ZStack {
                    Circle().stroke(.secondary.opacity(0.25), lineWidth: 3)
                    Circle().trim(from: 0, to: min(1, Double(have) / Double(unlock.of)))
                        .stroke(Tone.new, style: StrokeStyle(lineWidth: 3, lineCap: .round)).rotationEffect(.degrees(-90))
                    Image(systemName: "lock.fill").font(.system(size: 10)).foregroundStyle(.secondary)
                }
                .frame(width: 28, height: 28)
                .accessibilityHidden(true)
            }
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .opacity(open ? 1 : 0.75)
    }

    private var title: String {
        switch entry {
        case .automatic: "Automatic"
        case .theme(let t): t.name
        case .family(let f): f.name
        case .trouble(let t): t.id
        }
    }

    /// the theme whose unlock shows (a family's first that has one)
    private var locked: Theme? {
        switch entry {
        case .theme(let t): t
        case .family(let f): f.members.first { $0.unlock != nil }
        default: nil
        }
    }

    /// What it is, or for one you unlock, how far you are: "5 of 7 days in a row"; for one of yours that
    /// doesn't load, what's wrong.
    private var line: String {
        let themes = ThemeRegistry.shared
        switch entry {
        case .automatic:
            return "\(themes.theme(day)?.name ?? day) by day, \(themes.theme(night)?.name ?? night) by night"
        case .trouble(let t):
            return t.problems.description
        case .family(let f) where open:
            return (f.members.first { $0.id == look.rawValue } ?? f.members[0]).summary
        default:
            guard !open, let theme = locked, let unlock = theme.unlock else {
                if case .theme(let t) = entry { return t.summary }
                return ""
            }
            let have = progress.map { "\(min($0[keyPath: unlock.count], unlock.of)) of \(unlock.of)" } ?? "\(unlock.of)"
            return "\(have) \(unlock.words) unlocks it"
        }
    }

    /// A rounded swatch of the theme's sky with its accent along the bottom (Automatic: its day and night
    /// themes side by side; a family: each of it).
    @ViewBuilder private var swatch: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control)
        let themes = ThemeRegistry.shared
        Group {
            switch entry {
            case .automatic:
                HStack(spacing: 0) {
                    if let d = themes.theme(day) { LinearGradient(stops: d.sky.stops, startPoint: .top, endPoint: .bottom) }
                    if let n = themes.theme(night) { LinearGradient(stops: n.sky.stops, startPoint: .top, endPoint: .bottom) }
                }
            case .theme(let t):
                LinearGradient(stops: t.sky.stops, startPoint: .top, endPoint: .bottom)
                    .overlay(alignment: .bottom) { t.hues.accent.frame(height: 6) }
            case .family(let f):
                HStack(spacing: 0) {
                    ForEach(f.members) { t in
                        (t.sky.stops.last?.color ?? .clear).overlay(alignment: .bottom) { t.hues.accent.frame(height: 6) }
                    }
                }
            case .trouble:
                Color.secondary.opacity(0.15)
            }
        }
        .frame(width: 40, height: 40)
        .clipShape(shape)
        .overlay(shape.stroke(.secondary.opacity(0.3), lineWidth: 0.5))
    }
}

/// Text that glows like neon in its own colours: a theme's `[glow]` (Synthwave '84's, James, thread 5827 [6491]).
struct Glow: Equatable {
    /// code glows, each token in its own colour
    var code = false
    /// thread titles glow
    var titles = false
    /// how far, in points
    var radius = 4.0
    /// how bright, 0 to 1
    var strength = 0.7
}

/// What glows, when the theme showing says so.
enum GlowPart { case code, titles }

/// The text drawn twice more behind itself, blurred: a near halo and a wide one, in the text's own colours.
/// With a `halo`, that's what glows instead: code passes its text with only the tokens that glow coloured
/// (keywords, functions, types, keys), as Synthwave '84 did. Only when the theme showing glows that part, and
/// `when` holds (a list's titles glow only while unread); never hit or read. The halo is made only then: a
/// code block's is a second pass of Syntax, which every block paid on every draw (iothread, thread 7376).
private struct NeonGlow<Halo: View>: ViewModifier {
    let part: GlowPart
    let when: Bool
    let halo: (() -> Halo)?
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        let glow = ActiveLook.shared.shown(scheme).glow
        if when, let glow, glow.strength > 0, part == .code ? glow.code : glow.titles {
            let made = halo?()
            content
                .background { lit(radius: glow.radius, opacity: glow.strength, made, content) }
                .background { lit(radius: glow.radius * 0.35, opacity: min(1, glow.strength * 1.2), made, content) }
        } else {
            content
        }
    }

    @ViewBuilder private func lit(radius: Double, opacity: Double, _ halo: Halo?, _ content: Content) -> some View {
        Group {
            if let halo { halo } else { content }
        }
        .blur(radius: radius).opacity(opacity).allowsHitTesting(false).accessibilityHidden(true)
    }
}

extension View {
    /// This text glows like neon when the theme showing glows `part` (its `[glow]`) and `when` holds.
    func neonGlow(_ part: GlowPart, when: Bool = true) -> some View {
        modifier(NeonGlow<EmptyView>(part: part, when: when, halo: nil))
    }

    /// This glows like neon, as `halo` (laid out as it is) when the theme showing glows `part`.
    func neonGlow<Halo: View>(_ part: GlowPart, @ViewBuilder halo: @escaping () -> Halo) -> some View {
        modifier(NeonGlow(part: part, when: true, halo: halo))
    }
}

extension SyntaxPalette {
    /// The colours of the tokens that glow, the rest clear: keywords, functions, types and keys, as
    /// Synthwave '84's glow; plain text, strings, numbers, comments and a diff's lines stay unlit (James,
    /// thread 5827 [6507]).
    var glowing: SyntaxPalette {
        var p = self
        p.plain = .clear
        p.string = .clear
        p.number = .clear
        p.comment = .clear
        p.added = .clear
        p.removed = .clear
        return p
    }
}
