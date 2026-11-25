import SwiftUI

// The apps' themes, "looks" in the code (James, channel 649 [1987], [1988]; designed in Open Design,
// [1971]-[1983], then through the board's Open Design integration). Each is one file since MB-380
// (channel 5827 [6198]; docs/dev/themes.md, Themes.swift): the built-ins in the repo's themes/ folder,
// which the apps bundle (Pointman's own Day and Night, brand v2; Dawn and Pulse; Dusk, Aurora and Loft that
// you unlock; Hackerman; Catppuccin's four flavours), and yours from core.
//
// Automatic follows the system's light and dark (which can switch at sunset), with a day theme (any
// light one) and a night theme (any dark one) picked in Settings › Theme (James, 649 [2234]); or
// Settings › Theme picks one for good. Each theme sets the whole palette (Hues: accent, highlight,
// alert, warm, done; [2231], [2233]), and colours keep their meanings (Tokens.swift): alert is a red,
// warm an orange, done a green, in the theme's shade. Dawn and Pulse's accent is Ink, no colour ([2305]).
// What earns a theme is counted by core (GetMyProgress); once earned, it stays. Shared with the Mac.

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
        LookDefaults.moveBrandV1Pin(defaults)
    }
}

/// Automatic's day and night themes, by id.
enum LookDefaults {
    static let dayKey = "lookDay"
    static let nightKey = "lookNight"
    /// until you pick others: Pointman's own, black and white since brand v2 (channel 31330 [31542], MB-800)
    static let day = "day"
    static let night = "night"
    /// set once the pin below has been moved, so a pair picked by hand later stays
    static let brandV2Key = "lookBrandV2"

    /// Brand v1 kept Dawn and Pulse on a device set up before it, written into Automatic's themes. Brand v2's
    /// Night and Day are everyone's who hasn't picked (channel 31330 [31542]): a device holding exactly that pair
    /// under Automatic moves to them, once. The pin and a hand pick of that pair look the same; Settings › Theme
    /// picks it again. Any other pair, and a theme picked for good, stay.
    static func moveBrandV1Pin(_ defaults: UserDefaults) {
        guard !defaults.bool(forKey: brandV2Key) else { return }
        let automatic = (defaults.string(forKey: Look.key) ?? Look.automatic.rawValue) == Look.automatic.rawValue
        if automatic, defaults.string(forKey: dayKey) == "dawn", defaults.string(forKey: nightKey) == "pulse" {
            defaults.set(day, forKey: dayKey)
            defaults.set(night, forKey: nightKey)
        }
        defaults.set(true, forKey: brandV2Key)
    }
}

/// What core counts toward the themes you unlock (GetMyProgress).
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
        switch try await client.getMyProgress(query: .init(utcOffsetMinutes: Int32(TimeZone.current.secondsFromGMT() / 60))) {
        case .ok(let ok):
            let p = try ok.body.json.myProgress
            return ThemeProgress(daysOnBoard: Int(p?.daysOnBoard ?? 0), daysInARow: Int(p?.daysInARow ?? 0),
                                 decisionsAnswered: Int(p?.decisionsAnswered ?? 0), unlockAll: p?.unlockAll ?? false)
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
/// that edge of a pane on the sky (the Mac's channel title and reply box, MB-178), with no seam. Behind a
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

/// A pane's own sky, `opacity` of it (`app.panes.opacity`; James, channel 5827 [6494]): what's behind the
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
    /// One theme's palette and sky, for what's inside: its chrome as the tint (and as `Color.accentColor`, so nothing
    /// shows the app's own), which is its accent unless it says (MB-803: Night and Day's is their highlight), its sky, and its type (Hackerman's monospaced). `.lookScheme()` uses
    /// it with the theme picked in Settings (Automatic's showing one); renders use it with each theme.
    func lookPalette(_ theme: Theme) -> some View {
        tint(theme.hues.chrome ?? theme.hues.accent).accentColor(theme.hues.chrome ?? theme.hues.accent)   // MB-803
            #if os(iOS)
            .toggleStyle(ChromeSwitch(chrome: theme.hues.chrome))     // a white switch keeps a knob you can see
            #else
            .toggleStyle(AccentToggle(accent: theme.hues.accent))     // the system's, which keys reach, in the accent
            #endif
            .font(.body).fontDesign(theme.font)     // Geist (Type.swift) for text that names no style
            .onChange(of: theme.font, initial: true) { _, font in TypeLook.shared.use(font) }   // every style in its type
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
    /// a post you pinned (MB-624): its tint and its pin; a theme that doesn't say, its warm
    var pinned: Color = .orange
    /// text and icons on the accent (a count badge, a button): the board's own is Ink's opposite; dark on
    /// pastels and neon
    var ink: Color = .white
    /// and on the alert (an "@2" badge): white in every theme, as a red badge's number is everywhere
    /// (MB-194; James, 649 [2951]: the dark themes had it near black)
    var alertInk: Color = .white
    /// the app-wide tint: toolbar icons, the selected tab, switches that are on, plain buttons (MB-803). Night and Day's
    /// is their highlight (brand v2: chrome carries no colour); a theme that doesn't say keeps its accent there
    var chrome: Color? = nil
    /// a chart's series, in order (valence aside: done for positive, alert for negative)
    var series: [Color]

    /// One set in light and another in dark (Automatic's day and night themes).
    static func adaptive(light: Hues, dark: Hues) -> Hues {
        let a = Color.adaptive
        return Hues(accent: a(light.accent, dark.accent), highlight: a(light.highlight, dark.highlight),
                    alert: a(light.alert, dark.alert), warm: a(light.warm, dark.warm), done: a(light.done, dark.done),
                    pinned: a(light.pinned, dark.pinned), ink: a(light.ink, dark.ink), alertInk: a(light.alertInk, dark.alertInk),
                    // nil when neither says, so a nil chrome still means the theme has none of its own
                    chrome: light.chrome == nil && dark.chrome == nil ? nil
                        : a(light.chrome ?? light.accent, dark.chrome ?? dark.accent),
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

    /// A terminal's colours for `app.panes.terminal.theme` (James, channel 5827 [6494]): "auto" is the theme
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

    /// The grid's order (settingsux's Appearance, channel 649 [9171]): Automatic, each family, then the themes,
    /// each as the list has them, then yours that don't load.
    static func grid(_ registry: ThemeRegistry) -> [ThemeEntry] {
        list(registry).enumerated().sorted { ($0.element.rank, $0.offset) < ($1.element.rank, $1.offset) }.map(\.element)
    }

    private var rank: Int {
        switch self {
        case .automatic: 0
        case .family: 1
        case .theme: 2
        case .trouble: 3
        }
    }

    /// Its name: a theme's, a family's, or the id of one of yours that doesn't load.
    var title: String {
        switch self {
        case .automatic: "Automatic"
        case .theme(let t): t.name
        case .family(let f): f.name
        case .trouble(let t): t.id
        }
    }

    /// The theme whose unlock shows: itself, or a family's first that has one.
    var locked: Theme? {
        switch self {
        case .theme(let t): t
        case .family(let f): f.members.first { $0.unlock != nil }
        default: nil
        }
    }

    /// How far you are toward opening it, 0 to 1 (nil: nothing opens it).
    func unlockShare(_ progress: ThemeProgress?) -> Double? {
        guard let unlock = locked?.unlock else { return nil }
        return min(1, Double(progress?[keyPath: unlock.count] ?? 0) / Double(unlock.of))
    }

    /// What it is, or for one you unlock, how far you are: "5 of 7 days in a row unlocks it"; for one of yours
    /// that doesn't load, what's wrong. Automatic's names its day and night themes.
    func line(open: Bool, progress: ThemeProgress?, look: Look, day: String, night: String) -> String {
        let themes = ThemeRegistry.shared
        switch self {
        case .automatic:
            return "\(themes.theme(day)?.name ?? day) by day, \(themes.theme(night)?.name ?? night) by night"
        case .trouble(let t):
            return t.problems.description
        case .family(let f) where open:
            return (f.members.first { $0.id == look.rawValue } ?? f.members[0]).summary
        default:
            guard !open, let theme = locked, let unlock = theme.unlock else {
                if case .theme(let t) = self { return t.summary }
                return ""
            }
            let have = progress.map { "\(min($0[keyPath: unlock.count], unlock.of)) of \(unlock.of)" } ?? "\(unlock.of)"
            return "\(have) \(unlock.words) unlocks it"
        }
    }

    /// The words under the themes: the ones still locked and what opens them, and with `families`, that a
    /// family shows its flavours once picked (the grid's, where a family is one tile). Nil: nothing to say.
    static func footer(_ entries: [ThemeEntry], open: (ThemeEntry) -> Bool, families: Bool) -> String? {
        let locked = entries.filter { !open($0) && $0.locked?.unlock != nil }.map(\.title)
        let named: [String] = families ? entries.compactMap { entry -> String? in
            if case .family(let f) = entry { return f.name }
            return nil
        } : []
        var words: [String] = []
        if let last = locked.last {
            let names = locked.count == 1 ? last : locked.dropLast().joined(separator: ", ") + " and " + last
            words.append("\(names) \(locked.count == 1 ? "opens" : "open") as you use the board: days in a row, days on it, and decisions you answer.")
        }
        if !named.isEmpty { words.append("A family (\(named.joined(separator: ", "))) shows its flavours once picked.") }
        return words.isEmpty ? nil : words.joined(separator: " ")
    }

    /// The device Automatic follows the light and dark of, in its line.
    static var device: String {
        #if os(macOS)
        "the Mac"
        #else
        UIDevice.current.userInterfaceIdiom == .pad ? "the iPad" : "the iPhone"
        #endif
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

/// A stop of Settings › Theme's keys: a theme (a tile of the grid, a row of the list), a picker, or a switch.
enum ThemeKeyStop: Hashable {
    case row(String)
    case day, night, family, background, motion

    /// Its focus among its page's rows (SettingStops). Background and Motion are their Settings items, which
    /// search lands on.
    var id: String {
        switch self {
        case .row(let entry): "\(SettingsItem.theme.id):\(entry)"
        case .day: "\(SettingsItem.theme.id).by-day"
        case .night: "\(SettingsItem.theme.id).by-night"
        case .family: "\(SettingsItem.theme.id).flavour"
        case .background: SettingsItem.background.id
        case .motion: SettingsItem.motion.id
        }
    }

    /// The list's order for ↑ and ↓: each theme you can pick (a locked or broken one is never a stop), the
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

/// How the arrows go through Settings › Theme (settingsux's Appearance, channel 649 [9171], [9253]). In the grid,
/// → goes to the next tile, on to the next row; ← to the one before in its row, and from its first back to the
/// sidebar; ↑ and ↓ a row up or down, to the tile nearest above or below that you can pick, and off the grid's
/// top or bottom to the pickers above it or the switches below it. Elsewhere ↑ and ↓ go along `order`. A
/// locked or broken theme is never a stop.
struct ThemeKeyMap: Equatable {
    enum Arrow { case up, down, left, right }

    /// every stop, in reading order
    let order: [ThemeKeyStop]
    /// the grid's tiles in reading order, `columns` to a row, nil for one you can't pick (none: the list)
    var tiles: [ThemeKeyStop?] = []
    var columns = 1
    /// the theme picked: ↓ from the pickers above the grid lands on it
    var picked: ThemeKeyStop? = nil

    /// The grid's: Automatic's day and night pickers or a family's flavour above it, its tiles, then Background
    /// (when the theme has a scene) and Motion.
    static func grid(_ entries: [ThemeEntry], look: Look, open: (ThemeEntry) -> Bool, background: Bool,
                     columns: Int) -> ThemeKeyMap {
        let held = entries.first { $0.holds(look) }
        var above: [ThemeKeyStop] = []
        if case .automatic = held { above = [.day, .night] }
        if case .family = held { above = [.family] }
        let tiles = entries.map { open($0) ? ThemeKeyStop.row($0.id) : nil }
        let below: [ThemeKeyStop] = background ? [.background, .motion] : [.motion]
        return ThemeKeyMap(order: above + tiles.compactMap { $0 } + below, tiles: tiles, columns: max(1, columns),
                           picked: held.flatMap { open($0) ? .row($0.id) : nil })
    }

    /// Where `arrow` goes from `stop`; nil past the first stop or the last, where the page's rows go on.
    func step(from stop: ThemeKeyStop, _ arrow: Arrow) -> ThemeKeyStop? {
        if let at = tiles.firstIndex(of: stop) {
            switch arrow {
            case .right:                                   // on along the rows
                var i = at + 1
                while tiles.indices.contains(i), tiles[i] == nil { i += 1 }
                return tiles.indices.contains(i) ? tiles[i] : nil
            case .left:                                    // back along its row; from its first, the sidebar's
                var i = at - 1
                while i >= at - at % columns, tiles[i] == nil { i -= 1 }
                return i >= at - at % columns ? tiles[i] : nil
            case .up, .down:
                let by = arrow == .down ? 1 : -1, column = at % columns
                var row = at / columns + by
                while row >= 0, row * columns < tiles.count {
                    let near = (row * columns..<min(tiles.count, (row + 1) * columns)).filter { tiles[$0] != nil }
                        .min { abs($0 % columns - column) < abs($1 % columns - column) }
                    if let near { return tiles[near] }
                    row += by
                }
                let edge = (by > 0 ? tiles.last { $0 != nil } : tiles.first { $0 != nil }) ?? nil
                return edge?.step(by, in: order)
            }
        }
        guard arrow == .up || arrow == .down else { return nil }
        let next = stop.step(arrow == .down ? 1 : -1, in: order)
        if arrow == .down, let next, tiles.contains(next), let picked, tiles.contains(picked) { return picked }
        return next
    }
}

/// Settings › Theme's keys and how the arrows go. On a Settings page, the page's stops: the page takes the keys
/// as one and asks the stop they're on first (SwiftUI's focus doesn't land on a row of the Mac's grouped form;
/// settingsux, 9175 [9259]). Off a page, a focus of its own, a stop each.
struct ThemeKeys {
    let page: SettingStops?
    let focus: FocusState<String?>.Binding
    let map: ThemeKeyMap

    /// puts the keys on the stop `id`
    @MainActor func go(_ id: String) {
        if let page { page.current.wrappedValue = id } else { focus.wrappedValue = id }
    }

    /// Where an arrow goes from `stop`: the map's next stop, else past its ends the page's row before its first
    /// stop or after its last (Vignette, under Motion); ← from a tile with none before it in its row, the sidebar.
    /// Ignored: a picker's ← and → (its `change`), and a switch's.
    @MainActor func press(_ arrow: ThemeKeyMap.Arrow, from stop: ThemeKeyStop) -> KeyPress.Result {
        let tile = map.tiles.contains(stop)
        if let next = map.step(from: stop, arrow) {
            go(next.id)
            return .handled
        }
        switch arrow {
        case .up, .down:
            let down = arrow == .down
            if let page, let edge = down ? map.order.last : map.order.first,
               let next = page.order.next(after: edge.id, by: down ? 1 : -1) {
                go(next)
            }
            return .handled                                // the page's ends: stay
        case .left where tile:
            page?.back()
            return .handled
        case .right where tile:
            return .handled
        default:
            return .ignored
        }
    }
}

extension View {
    /// A stop of Settings › Theme's keys on the Mac (James, 5179 [5994]: everything by keyboard): the arrows
    /// move as `ThemeKeyMap` says, and past its ends to the page's next row; Return and Space `activate` it
    /// (pick a theme, flip a switch, the next choice of a picker); ← and → `change` a picker's choice. The stop
    /// the keys are on is drawn in the keys' highlight, as a page's rows are. Nothing on iOS.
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
        if !keys.map.order.contains(stop) {
            content                                        // locked or broken: never a stop
        } else if keys.page != nil {
            content.settingStop(stop.id, activate: activate, change: change, key: { press in
                guard press.modifiers.subtracting([.shift, .numericPad, .function]).isEmpty else { return .ignored }
                switch press.key {
                case .downArrow: return keys.press(.down, from: stop)
                case .upArrow: return keys.press(.up, from: stop)
                case .leftArrow: return keys.press(.left, from: stop)
                case .rightArrow: return keys.press(.right, from: stop)
                default: return .ignored
                }
            })
        } else {
            let on = keys.focus.wrappedValue == stop.id
            content
                .background {
                    RoundedRectangle(cornerRadius: Radius.control)
                        .fill(on ? Tone.working.opacity(Fill.chip) : .clear)
                        .padding(.horizontal, -Space.s).padding(.vertical, -Space.xs)
                }
                .contentShape(Rectangle())
                .focusable()
                .focused(keys.focus, equals: stop.id)
                .focusEffectDisabled()
                .onKeyPress(.downArrow) { keys.press(.down, from: stop) }
                .onKeyPress(.upArrow) { keys.press(.up, from: stop) }
                .onKeyPress(.leftArrow) { side(-1) ?? keys.press(.left, from: stop) }
                .onKeyPress(.rightArrow) { side(1) ?? keys.press(.right, from: stop) }
                .onKeyPress(keys: [.return, .space]) { _ in
                    activate()
                    return .handled
                }
        }
        #else
        content
        #endif
    }

    /// ← and → on a picker: its next choice
    private func side(_ by: Int) -> KeyPress.Result? {
        guard let change else { return nil }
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

/// Settings › Theme, while a family is picked: which of it (Catppuccin's flavour, Pointman's Night or Day),
/// under the family's name, or beside the grid as "Flavour".
struct FamilyPicker: View {
    let family: ThemeFamily
    let open: (Theme) -> Bool
    let keys: ThemeKeys
    /// beside the grid: a short name and the menu, not a row of the form
    var inline = false
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        let choices = family.members.filter { open($0) || Look($0.id) == look }.map { Look($0.id) }
        ThemeMenu(title: inline ? "Flavour" : family.name, inline: inline) {
            Picker(family.name, selection: $look) {
                ForEach(family.members.filter { choices.contains(Look($0.id)) }) { Text(family.short($0)).tag(Look($0.id)) }
            }
        }
        .accessibilityIdentifier("family-picker")
        .themeStop(.family, keys, activate: { turn(choices, 1) }, change: { turn(choices, $0) })
    }

    private func turn(_ choices: [Look], _ by: Int) {
        if let next = cycled(look, in: choices, by: by) { look = next }
    }
}

/// Settings › Theme, while Automatic is picked: the theme by day (a light one) and the theme by night (a dark
/// one), of the ones you've opened.
struct DayNightPicker: View {
    let open: (Theme) -> Bool
    let keys: ThemeKeys
    /// beside the grid: each a short name and its menu, not rows of the form
    var inline = false
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night

    var body: some View {
        let all = ThemeRegistry.shared.all
        let days = all.filter { $0.scheme == .light && (open($0) || $0.id == day) }.map(\.id)
        let nights = all.filter { $0.scheme == .dark && (open($0) || $0.id == night) }.map(\.id)
        ThemeMenu(title: "By day", inline: inline) {
            Picker("By day", selection: $day) {
                ForEach(all.filter { days.contains($0.id) }) { Text($0.name).tag($0.id) }
            }
        }
        .accessibilityIdentifier("day-picker")
        .themeStop(.day, keys, activate: { day = cycled(day, in: days, by: 1) ?? day },
                   change: { day = cycled(day, in: days, by: $0) ?? day })
        ThemeMenu(title: "By night", inline: inline) {
            Picker("By night", selection: $night) {
                ForEach(all.filter { nights.contains($0.id) }) { Text($0.name).tag($0.id) }
            }
        }
        .accessibilityIdentifier("night-picker")
        .themeStop(.night, keys, activate: { night = cycled(night, in: nights, by: 1) ?? night },
                   change: { night = cycled(night, in: nights, by: $0) ?? night })
    }
}

/// A theme's picker: a row of the form, or beside the grid, its name small and its menu at its own width (a
/// form's picker takes the row's whole width, which pushed the grid past the page's edges).
private struct ThemeMenu<P: View>: View {
    let title: String
    let inline: Bool
    @ViewBuilder let picker: () -> P

    var body: some View {
        if inline {
            HStack(spacing: Space.s) {
                Text(title).foregroundStyle(.secondary)
                picker().labelsHidden().fixedSize()
            }
        } else {
            picker()
        }
    }
}

/// Settings › Appearance's two sections (settingsux's proposal, channel 649 [9171]–[9173]). Theme: the themes,
/// each a still swatch of its sky (the ones you unlock show how far you are, and open once you're there;
/// yours that don't load say why), as a grid on the Mac or a strip on the iPhone and iPad. Scene: Background,
/// Motion and Vignette. On the Mac it's all one run of keys with the page's other rows.
struct ThemeSettings: View {
    enum Style {
        /// every theme a tile, 8 to a row, Automatic's or a family's pickers above them: the Mac's
        case grid
        /// a row of swatches, Automatic and the theme in use first, then all of them as a list a tap away: the
        /// iPhone's and iPad's
        case strip
    }

    #if os(macOS)
    var style: Style = .grid
    #else
    var style: Style = .strip
    #endif
    @Environment(AppModel.self) private var model
    @Environment(\.colorScheme) private var scheme
    /// the page's stops, when it's on one (its keys start in its sidebar); else a focus of its own
    @Environment(\.settingStops) private var page
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(ThemeProgress.earnedKey) private var earnedList = ""
    @State private var progress: ThemeProgress?
    @FocusState private var focus: String?

    var body: some View {
        let earned = ThemeProgress.earned(earnedList)
        let registry = ThemeRegistry.shared
        let entries = ThemeEntry.grid(registry)
        let picked = look.known
        let open = { (entry: ThemeEntry) in entry.open(self.progress, earned: earned) }
        let background = picked.resolved(scheme).scene != nil
        let map = switch style {
        case .grid: ThemeKeyMap.grid(entries, look: picked, open: open, background: background, columns: ThemeGrid.columns)
        case .strip: ThemeKeyMap(order: ThemeKeyStop.order(ThemeEntry.list(registry), look: picked, open: open, background: background))
        }
        let keys = ThemeKeys(page: page, focus: $focus, map: map)
        Section {
            switch style {
            case .grid: ThemeGrid(entries: entries, progress: progress, earned: earned, keys: keys)
            case .strip: ThemeStrip(entries: entries, progress: progress, earned: earned, keys: keys)
            }
        } header: {
            HStack {
                Text("Theme")
                Spacer()
                #if os(macOS)
                if style == .grid { Text("\(entries.count) to pick from · ←→↑↓ move · Return picks").textCase(nil) }
                #endif
            }
        } footer: {
            if style == .grid, let words = ThemeEntry.footer(entries, open: open, families: true) { Text(words) }
        }
        .task { await loadProgress() }
        .onAppear {
            #if os(macOS)
            // on its own the keys start on the theme in use; on a page, the page says where they start
            if page == nil, let current = entries.first(where: { $0.holds(picked) }) { focus = ThemeKeyStop.row(current.id).id }
            #endif
        }
        Section {
            BackdropPicker(keys: keys)
            VignetteRow()
        } header: {
            Text("Scene")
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

/// The Mac's themes: the one picked, with Automatic's day and night pickers or a family's flavour, then every
/// theme a tile, `columns` to a row (a plain grid of rows: a lazy grid in a list froze the iPhone's channels,
/// channel 7376).
struct ThemeGrid: View {
    static let columns = 8
    let entries: [ThemeEntry]
    let progress: ThemeProgress?
    let earned: Set<String>
    let keys: ThemeKeys
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        let picked = look.known
        let held = entries.first { $0.holds(picked) } ?? .automatic
        VStack(alignment: .leading, spacing: Space.m) {
            HStack(alignment: .center, spacing: Space.l) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(held.title).font(.headline)
                    Text(heldLine(held)).font(.callout).foregroundStyle(.secondary).lineLimit(2)
                }
                Spacer(minLength: Space.m)
                if case .automatic = held {
                    DayNightPicker(open: { $0.open(progress, earned: earned) }, keys: keys, inline: true)
                } else if case .family(let family) = held {
                    FamilyPicker(family: family, open: { $0.open(progress, earned: earned) }, keys: keys, inline: true)
                }
            }
            VStack(alignment: .leading, spacing: Space.m) {
                ForEach(Array(stride(from: 0, to: entries.count, by: Self.columns)), id: \.self) { first in
                    HStack(alignment: .top, spacing: Space.s + 2) {
                        ForEach(first..<first + Self.columns, id: \.self) { i in
                            if entries.indices.contains(i) {
                                ThemePick(entry: entries[i], progress: progress, earned: earned, keys: keys, aspect: 1.6, centred: false)
                            } else {
                                Color.clear.frame(maxWidth: .infinity, maxHeight: 0)
                            }
                        }
                    }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("theme-grid")
        }
        .padding(.vertical, Space.xs)
    }

    /// what the one picked is: Automatic's says it follows the device, as its pickers name its themes
    private func heldLine(_ held: ThemeEntry) -> String {
        if case .automatic = held { return "Follows \(ThemeEntry.device): light by day, dark by night" }
        return held.line(open: true, progress: progress, look: look, day: "", night: "")
    }
}

/// The iPhone's and iPad's themes: a row of swatches (Automatic and the theme in use when it opened first, so
/// a tap doesn't move them under your finger), every theme as a list a tap away, and Automatic's day and
/// night or a family's flavour.
struct ThemeStrip: View {
    let entries: [ThemeEntry]
    let progress: ThemeProgress?
    let earned: Set<String>
    let keys: ThemeKeys
    @AppStorage(Look.key) private var look = Look.automatic
    @State private var first: String?

    var body: some View {
        let picked = look.known
        let lead = first ?? entries.first { $0.holds(picked) }?.id
        let shown = entries.filter { if case .automatic = $0 { true } else { $0.id == lead } }
            + entries.filter { entry in entry.id != lead && entry.id != ThemeEntry.automatic.id }
        let themes = ThemeRegistry.shared.all
        let toEarn = themes.filter { !$0.open(progress, earned: earned) }.count
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(alignment: .top, spacing: Space.m) {
                ForEach(shown) { entry in
                    ThemePick(entry: entry, progress: progress, earned: earned, keys: keys, aspect: 64.0 / 92, centred: true)
                        .frame(width: 64)
                }
            }
            .padding(.horizontal, Space.l)
            .padding(.vertical, Space.m)
        }
        .listRowInsets(EdgeInsets())
        .accessibilityIdentifier("theme-strip")
        .onAppear { if first == nil { first = lead } }
        NavigationLink {
            ThemeList(progress: progress, earned: earned, keys: keys)
        } label: {
            LabeledContent("All \(themes.count) themes", value: toEarn > 0 ? "\(toEarn) to earn" : "")
        }
        .accessibilityIdentifier("all-themes")
        Group {
            if picked == .automatic {
                DayNightPicker(open: { $0.open(progress, earned: earned) }, keys: keys)
            } else if case .family(let family) = entries.first(where: { $0.holds(picked) }) {
                FamilyPicker(family: family, open: { $0.open(progress, earned: earned) }, keys: keys)
            }
        }
        #if os(iOS)
        .pickerStyle(.navigationLink)
        #endif
    }
}

/// Every theme as a list, each row a still swatch, its name and its line (the iPhone's and iPad's "All N
/// themes"; Settings › Theme's list before the grid).
struct ThemeList: View {
    let progress: ThemeProgress?
    let earned: Set<String>
    let keys: ThemeKeys

    var body: some View {
        let entries = ThemeEntry.list(ThemeRegistry.shared)
        Form {
            Section {
                LookPicker(entries: entries, progress: progress, earned: earned, keys: keys)
            } footer: {
                if let words = ThemeEntry.footer(entries, open: { $0.open(progress, earned: earned) }, families: false) { Text(words) }
            }
        }
        .navigationTitle("Themes")
        .accessibilityIdentifier("theme-list")
    }
}

/// The list's rows: each theme (a family as one, with its picker under it while it's picked), and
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

/// The iPhone's Settings row for the theme: its name, opening the themes (so Settings stays short).
struct ThemeLink: View {
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        NavigationLink {
            Form { ThemeSettings() }
                .navigationTitle("Theme")
        } label: {
            LabeledContent("Theme", value: look.name)
        }
    }
}

/// A theme as a tile you pick (the grid's and the strip's): its swatch, still, ringed in the accent while it's
/// the one picked (with a tick in the grid), or dimmed with the ring of how far you are and a lock while it's
/// locked; its name under it.
struct ThemePick: View {
    let entry: ThemeEntry
    let progress: ThemeProgress?
    let earned: Set<String>
    let keys: ThemeKeys
    /// the swatch's width over its height: the grid's are wide, the strip's tall
    let aspect: CGFloat
    /// names centred under the swatch (the strip), else from its left (the grid)
    let centred: Bool
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night

    var body: some View {
        let picked = look.known, open = entry.open(progress, earned: earned), held = entry.holds(picked)
        let pick = { if open, let next = entry.pick(picked, progress, earned: earned) { look = next } }
        let shape = RoundedRectangle(cornerRadius: Radius.control)
        Button(action: pick) {
            VStack(alignment: centred ? .center : .leading, spacing: Space.xs + 1) {
                ThemeSwatch(entry: entry, lead: open)
                    .aspectRatio(aspect, contentMode: .fit)
                    .overlay {
                        if !open, let share = entry.unlockShare(progress) {
                            ZStack {
                                shape.fill(.black.opacity(0.4))
                                DotRing(fill: share, tone: Tone.new).frame(width: 26, height: 26)
                                Image(systemName: "lock.fill").font(.system(size: 9)).foregroundStyle(.secondary)
                            }
                        } else if case .trouble = entry {
                            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Tone.warm)
                        }
                    }
                    .overlay(alignment: .topTrailing) {
                        if held && !centred {             // the strip's are small: the ring says it
                            // a selection's mark is the chrome, not a link's blue (MB-803; loupe, channel 31543 [32515])
                            Image(systemName: "checkmark").font(.system(size: 9, weight: .bold)).foregroundStyle(Tone.onChrome)
                                .frame(width: 16, height: 16).background(.tint, in: Circle()).padding(Space.xs)
                        }
                    }
                    .overlay {
                        if held { RoundedRectangle(cornerRadius: Radius.control + 2).strokeBorder(.tint, lineWidth: 2).padding(-2) }
                    }
                HStack(spacing: 0) {
                    Text(entry.title).fontWeight(held ? .semibold : .regular)
                    if case .family(let family) = entry, !centred { Text(" · \(family.members.count)").foregroundStyle(.tertiary) }
                }
                .font(centred ? .caption : .callout)
                .foregroundStyle(open ? .primary : .tertiary)
                .lineLimit(1)
                .minimumScaleFactor(centred ? 0.8 : 1)
                .truncationMode(.tail)
            }
            .frame(maxWidth: .infinity, alignment: centred ? .center : .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!open)
        .themeStop(.row(entry.id), keys, activate: pick)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(entry.title)
        .accessibilityValue(entry.line(open: open, progress: progress, look: look, day: day, night: night))
        .accessibilityAddTraits(held ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("theme-\(entry.id)")
    }
}

/// One row of the list: its swatch, name and line, then a tick, or the ring of what earns it.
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
            ThemeSwatch(entry: entry, lead: open).frame(width: 40, height: 40)
            VStack(alignment: .leading, spacing: 2) {
                Text(entry.title).font(.body.weight(picked ? .semibold : .regular))
                Text(entry.line(open: open, progress: progress, look: look, day: day, night: night))
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: Space.s)
            if picked {
                Image(systemName: "checkmark").font(.body.weight(.semibold)).foregroundStyle(.tint)   // the chrome (MB-803)
            } else if case .trouble = entry {
                Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Tone.warm).accessibilityHidden(true)
            } else if !open, let share = entry.unlockShare(progress) {
                ZStack {
                    DotRing(fill: share, tone: Tone.new)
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
}

/// A theme's swatch, still: its sky top to bottom, the brand's lattice of dots, and its lead dot in its accent.
/// Never its scene: scenes move, and Settings drew one live under Background, which froze the iPhone's list
/// (James, channel 7777 [7779]). Automatic: its day theme's sky and its night theme's, split corner to corner,
/// with the brand's lead dot by day and by night; a family: the one of it picked, else its first.
struct ThemeSwatch: View {
    let entry: ThemeEntry
    /// its lead dot (a locked one shows the ring of how far you are instead)
    var lead = true
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control)
        let themes = ThemeRegistry.shared, lead = lead
        Group {
            switch entry {
            case .automatic:
                let d = themes.theme(day), n = themes.theme(night)
                Canvas { ctx, size in
                    if let d { Self.sky(d, in: ctx, size) }
                    var dark = ctx
                    var half = Path()
                    half.move(to: CGPoint(x: size.width, y: 0))
                    half.addLine(to: CGPoint(x: size.width, y: size.height))
                    half.addLine(to: CGPoint(x: 0, y: size.height))
                    half.closeSubpath()
                    dark.clip(to: half)
                    if let n { Self.sky(n, in: dark, size) }
                    Self.dot(Brand.mark(.light), at: CGPoint(x: size.width * 0.26, y: size.height * 0.3), in: ctx, glow: false)
                    Self.dot(Brand.mark(.dark), at: CGPoint(x: size.width * 0.7, y: size.height * 0.66), in: ctx, glow: false)
                }
            case .theme(let theme):
                Canvas { ctx, size in Self.draw(theme, lead: lead, in: ctx, size) }
            case .family(let family):
                let shown = family.members.first { $0.id == look.rawValue } ?? family.members[0]
                Canvas { ctx, size in Self.draw(shown, lead: lead, in: ctx, size) }
            case .trouble:
                Color.secondary.opacity(0.15)
            }
        }
        .clipShape(shape)
        .overlay(shape.strokeBorder(.secondary.opacity(0.3), lineWidth: 0.5))
        .accessibilityHidden(true)
    }

    static func draw(_ theme: Theme, lead: Bool, in ctx: GraphicsContext, _ size: CGSize) {
        sky(theme, in: ctx, size)
        if lead { dot(theme.hues.accent, at: CGPoint(x: size.width * 0.72, y: size.height * 0.26), in: ctx, glow: true) }
    }

    /// the theme's sky, and the lattice over it: a faint dot every 9 points, the follower's colour
    static func sky(_ theme: Theme, in ctx: GraphicsContext, _ size: CGSize) {
        ctx.fill(Path(CGRect(origin: .zero, size: size)),
                 with: .linearGradient(Gradient(stops: theme.sky.stops), startPoint: .zero, endPoint: CGPoint(x: 0, y: size.height)))
        let step = 9.0, r = 0.75
        var dots = Path()
        var y = step / 2
        while y < size.height {
            var x = step / 2
            while x < size.width {
                dots.addEllipse(in: CGRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r))
                x += step
            }
            y += step
        }
        ctx.fill(dots, with: .color(Brand.mark(theme.scheme).opacity(theme.scheme == .dark ? 0.12 : 0.09)))
    }

    /// the lead dot: 5 points, with a soft glow by night
    static func dot(_ color: Color, at c: CGPoint, in ctx: GraphicsContext, glow: Bool) {
        if glow {
            ctx.fill(Path(ellipseIn: CGRect(x: c.x - 8, y: c.y - 8, width: 16, height: 16)),
                     with: .radialGradient(Gradient(colors: [color.opacity(0.55), color.opacity(0)]), center: c, startRadius: 0, endRadius: 8))
        }
        ctx.fill(Path(ellipseIn: CGRect(x: c.x - 2.5, y: c.y - 2.5, width: 5, height: 5)), with: .color(color))
    }
}

/// Text that glows like neon in its own colours: a theme's `[glow]` (Synthwave '84's, James, channel 5827 [6491]).
struct Glow: Equatable {
    /// code glows, each token in its own colour
    var code = false
    /// channel titles glow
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
/// code block's is a second pass of Syntax, which every block paid on every draw (iothread, channel 7376).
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
    /// channel 5827 [6507]).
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
