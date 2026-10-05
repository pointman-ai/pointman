import SwiftUI

// The apps' themes, "looks" in the code (James, thread 649 [1987], [1988]; designed in Open Design,
// [1971]-[1983], then through the board's Open Design integration):
//
//   Dawn    by day: Oura in daylight. Sand and cream under a soft sunrise (lilac, peach, gold).
//   Pulse   by night: a calm night sky, ink blue to near black, with glass on it.
//   Dusk    earned with 7 days in a row on the board: the hour after sunset, plum and rose to indigo;
//           a rose accent.
//   Aurora  earned with 30 days on the board: northern lights over a dark sky; a teal accent.
//   Loft    earned with 50 decisions answered: a lamp-lit studio, walnut and amber; a brass accent.
//   Hackerman  green code on a black screen, the Matrix's: monospaced type, the code falling behind
//              Today (James, thread 649 [2168]).
//   Catppuccin the soothing pastel palette (James, [2171]), in its four flavours: Latte is light,
//              Frappé, Macchiato and Mocha dark (Catppuccin, below).
//
// Automatic follows the system's light and dark (which can switch at sunset), with a day theme (any
// light one) and a night theme (any dark one) picked in Settings › Theme (James, 649 [2234]); or
// Settings › Theme picks one for good. Each theme sets the whole palette (Hues: accent, highlight,
// alert, warm, done; [2231], [2233]), and colours keep their meanings (Tokens.swift): alert is a red,
// warm an orange, done a green, in the theme's shade. Dawn and Pulse's accent is Ink, no colour ([2305]).
// What earns a theme is counted by core (GET /v1/me/progress); once earned, it stays. Shared with the Mac.

enum Look: String, CaseIterable, Identifiable {
    case automatic, dawn, pulse, dusk, aurora, loft, hackerman, catppuccin

    static let key = "look"
    var id: String { rawValue }

    var name: String {
        switch self {
        case .automatic: "Automatic"
        case .dawn: "Dawn"
        case .pulse: "Pulse"
        case .dusk: "Dusk"
        case .aurora: "Aurora"
        case .loft: "Loft"
        case .hackerman: "Hackerman"
        case .catppuccin: "Catppuccin"
        }
    }

    var summary: String {
        switch self {
        case .automatic: "A day theme and a night theme, with your light and dark setting"
        case .dawn: "Sand and cream under a soft sunrise"
        case .pulse: "A calm night sky"
        case .dusk: "The hour after sunset"
        case .aurora: "Northern lights over a dark sky"
        case .loft: "A lamp-lit studio at night"
        case .hackerman: "Green code on a black screen"
        case .catppuccin: "Soothing pastels, in four flavours"
        }
    }

    /// The colour scheme it asks for: nil follows the system's.
    var scheme: ColorScheme? {
        switch self {
        case .automatic, .catppuccin: nil        // Catppuccin: its flavour's (LookPick)
        case .dawn: .light
        case .pulse, .dusk, .aurora, .loft, .hackerman: .dark
        }
    }

    /// Its colours (Catppuccin's are its flavour's). Automatic's are its day theme's and night theme's.
    var hues: Hues {
        let c = Sky.hex
        switch self {
        case .automatic, .dawn, .pulse:
            return .board
        // Dusk, Aurora and Loft each take a hue from their sky (James, 649 [2311]): Dusk's rose, Aurora's
        // teal, Loft's brass lamp; their violets as designed pick things out
        case .dusk:
            return Hues(accent: c(0xFF94C9), highlight: c(0xB7A1FF), alert: c(0xFF4F4F), warm: c(0xFFA06E),
                        done: c(0x7FD8A4), ink: c(0x0B0A1C),
                        series: [c(0xFF94C9), c(0xB7A1FF), c(0xFFA06E), c(0x7FB6FF), c(0xF4D58A), c(0x7FD8A4)])
        case .aurora:
            return Hues(accent: c(0x38C8E0), highlight: c(0xA69CFF), alert: c(0xFF6B6B), warm: c(0xFFB46B),
                        done: c(0x6EE07A), ink: c(0x030608),
                        series: [c(0x38C8E0), c(0x6EE07A), c(0xA69CFF), c(0xFF9FC5), c(0xF4D58A), c(0x4FE0A8)])
        case .loft:
            return Hues(accent: c(0xE3B86A), highlight: c(0xC3AAFF), alert: c(0xFF4F4F), warm: c(0xFF7A45),
                        done: c(0x9CD48A), ink: c(0x140E0A),
                        series: [c(0xE3B86A), c(0xC3AAFF), c(0xE07A5F), c(0x8FC1A9), c(0x7FA6D9), c(0xF3EADB)])
        case .hackerman:                          // a terminal's: phosphor green, amber, red, and cyan for done
            return Hues(accent: c(0x00FF41), highlight: c(0x00FF41), alert: c(0xFF3B3B), warm: c(0xFFB000),
                        done: c(0x2EE6D6), ink: .black,
                        series: [c(0x00FF41), c(0x00B32C), c(0x9DFFB5), c(0x2EE6D6), c(0xFFB000), c(0x007A1F)])
        case .catppuccin:
            return Catppuccin.mocha.hues
        }
    }

    /// What earns a theme you unlock: a count core keeps, how many, and the words for it.
    var goal: (count: KeyPath<ThemeProgress, Int>, of: Int, words: String)? {
        switch self {
        case .dusk: (\.daysInARow, 7, "days in a row")
        case .aurora: (\.daysOnBoard, 30, "days on the board")
        case .loft: (\.decisionsAnswered, 50, "decisions answered")
        default: nil
        }
    }

    /// Whether you can pick it: the free ones always, the others once earned (and from then on), or
    /// all of them when an owner has unlocked them for you (`unlock_all`, for testing).
    func open(_ progress: ThemeProgress?, earned: Set<String>) -> Bool {
        guard goal != nil else { return true }
        return earned.contains(rawValue) || reached(progress) || progress?.unlockAll == true
    }

    /// Whether you've earned it: its count reached its goal.
    func reached(_ progress: ThemeProgress?) -> Bool {
        guard let goal, let progress else { return false }
        return progress[keyPath: goal.count] >= goal.of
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
    /// The theme picked in Settings (`.lookScheme()` sets it for a window).
    @Entry var look: Look = .automatic
    /// Catppuccin's flavour, when that's the theme.
    @Entry var flavour: Catppuccin = .mocha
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
    static func of(_ scheme: ColorScheme, look: Look = .automatic, flavour: Catppuccin = .mocha) -> Sky {
        switch look {
        case .automatic: ActiveLook.shared.shown(scheme).sky
        case .dawn: dawn
        case .pulse: pulse
        case .dusk: dusk
        case .aurora: aurora
        case .loft: loft
        case .hackerman: hackerman
        case .catppuccin: flavour.sky
        }
    }

    // Hackerman: a CRT's black with a breath of green, and green glass on it
    static let hackerman = Sky(
        stops: [.init(color: hex(0x021A0B), location: 0), .init(color: hex(0x010C05), location: 0.3),
                .init(color: hex(0x000000), location: 1)],
        surface: hex(0x00FF41).opacity(0.05), edge: hex(0x00FF41).opacity(0.2), track: hex(0x00FF41).opacity(0.12),
        glows: [.init(color: hex(0x00FF41).opacity(0.08), at: UnitPoint(x: 0.5, y: 0))])

    static let pulse = Sky(
        stops: [.init(color: rgb(19, 34, 63), location: 0), .init(color: rgb(8, 15, 31), location: 0.45),
                .init(color: rgb(3, 4, 8), location: 1)],
        surface: .white.opacity(0.055), edge: .white.opacity(0.09), track: .white.opacity(0.1))

    static let dawn = Sky(
        stops: [.init(color: rgb(228, 221, 243), location: 0), .init(color: rgb(255, 221, 202), location: 0.16),
                .init(color: rgb(253, 236, 209), location: 0.3), .init(color: rgb(250, 245, 236), location: 0.48)],
        surface: rgb(254, 253, 249).opacity(0.85), edge: rgb(89, 61, 38).opacity(0.12), track: rgb(89, 61, 38).opacity(0.1))

    // Dusk, Aurora and Loft as designed in Open Design (thread 649 [2031], the "three themes you unlock" card)
    static let dusk = Sky(
        stops: [.init(color: hex(0x6B3A5B), location: 0), .init(color: hex(0x47284F), location: 0.22),
                .init(color: hex(0x211A45), location: 0.5), .init(color: hex(0x0B0A1C), location: 1)],
        surface: hex(0xFFE3EE).opacity(0.07), edge: hex(0xFFD3E4).opacity(0.12), track: .white.opacity(0.1))

    static let aurora = Sky(
        stops: [.init(color: hex(0x0C3433), location: 0), .init(color: hex(0x08232A), location: 0.2),
                .init(color: hex(0x05121A), location: 0.42), .init(color: hex(0x030608), location: 1)],
        surface: hex(0xE3FFF6).opacity(0.055), edge: hex(0xD2FFF1).opacity(0.1), track: .white.opacity(0.1),
        glows: [.init(color: hex(0x4FE0A8).opacity(0.16), at: UnitPoint(x: 0.15, y: 0.02)),
                .init(color: hex(0x3CC8D0).opacity(0.12), at: UnitPoint(x: 0.9, y: 0.08))])

    // Loft's design puts every card on paper (#F3EADB) with dark ink; until cards can switch their
    // text to ink, they're warm glass of that paper on the walnut sky
    static let loft = Sky(
        stops: [.init(color: hex(0x6A4220), location: 0), .init(color: hex(0x432A1A), location: 0.22),
                .init(color: hex(0x2A1B12), location: 0.5), .init(color: hex(0x140E0A), location: 1)],
        surface: hex(0xF3EADB).opacity(0.09), edge: hex(0xFFE9CC).opacity(0.14), track: hex(0xFFE9CC).opacity(0.12))

    private static func rgb(_ r: Double, _ g: Double, _ b: Double) -> Color {
        Color(red: r / 255, green: g / 255, blue: b / 255)
    }

    static func hex(_ v: UInt32) -> Color { rgb(Double(v >> 16 & 0xFF), Double(v >> 8 & 0xFF), Double(v & 0xFF)) }
}

extension EnvironmentValues {
    /// The theme's sky here: its theme, its flavour (Catppuccin's) and the colour scheme.
    var sky: Sky { Sky.of(colorScheme, look: look, flavour: flavour) }
}

/// The theme's surface (a card on the sky), as a fill: `.background(LookSurface(), in: shape)`.
struct LookSurface: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { environment.sky.surface }
}

/// The sky's own colour at its top or bottom: for a bar that has to hide what scrolls under it at
/// that edge of a pane on the sky (the Mac's thread title and reply box, MB-178), with no seam.
struct SkyEdge: ShapeStyle {
    let top: Bool
    static let topEdge = SkyEdge(top: true)
    static let bottomEdge = SkyEdge(top: false)
    func resolve(in environment: EnvironmentValues) -> Color {
        let stops = environment.sky.stops
        return (top ? stops.first : stops.last)?.color ?? .clear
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
    @Environment(\.flavour) private var flavour

    var body: some View {
        let sky = Sky.of(scheme, look: look, flavour: flavour)
        LinearGradient(stops: sky.stops, startPoint: .top, endPoint: .bottom)
            .overlay {
                GeometryReader { size in
                    ForEach(Array(sky.glows.enumerated()), id: \.offset) { _, glow in
                        Ellipse().fill(RadialGradient(colors: [glow.color, glow.color.opacity(0)], center: .center,
                                                      startRadius: 0, endRadius: size.size.width * 0.5))
                            .frame(width: size.size.width * 1.1, height: size.size.width * 0.6)
                            .position(x: size.size.width * glow.at.x, y: size.size.height * glow.at.y)
                    }
                }
            }
            .ignoresSafeArea()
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
    @Environment(\.flavour) private var flavour

    func body(content: Content) -> some View {
        content.listRowBackground(Sky.of(scheme, look: look, flavour: flavour).surface)
    }
}

private struct LookScheme: ViewModifier {
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(Catppuccin.key) private var flavour = Catppuccin.mocha
    @AppStorage(LookPick.dayKey) private var day = LookPick.day
    @AppStorage(LookPick.nightKey) private var night = LookPick.night
    @Environment(\.colorScheme) private var scheme

    /// Automatic asks for no colour scheme, so `scheme` is the system's, and picks its day or night theme by it.
    func body(content: Content) -> some View {
        let shown = look == .automatic ? (scheme == .dark ? night : day) : LookPick(look, flavour)
        content.lookPalette(shown).preferredColorScheme(look == .automatic ? nil : shown.scheme)
    }
}

extension View {
    /// One theme's palette and sky, for what's inside: its accent as the tint (and as `Color.accentColor`,
    /// so nothing shows the app's own), its look and flavour for the sky, and Hackerman's type.
    /// `.lookScheme()` uses it with the theme picked in Settings; renders use it with each theme.
    func lookPalette(_ pick: LookPick) -> some View {
        let hues = pick.hues
        return tint(hues.accent).accentColor(hues.accent)
            .fontDesign(pick.look == .hackerman ? .monospaced : nil)   // a terminal's type, everywhere
            .environment(\.look, pick.look).environment(\.flavour, pick.flavour)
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

    /// The board's own, for Dawn and Pulse: Ink, no colour (James, 649 [2305], from the options in [2303]),
    /// so only red, orange and green stand out; and the system's colours.
    static let board = Hues(accent: inkAccent, highlight: inkAccent, ink: .adaptive(light: .white, dark: Sky.hex(0x1C1C1E)),
                            series: [inkAccent, .teal, .orange, .pink, .blue, .yellow, .mint, .brown])
    /// Ink: near black by day, near white by night (Assets' AccentColor too, for what the system draws).
    static let inkAccent = Color.adaptive(light: Sky.hex(0x1C1C1E), dark: Sky.hex(0xF2F2F7))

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

/// A theme as it's drawn: a look that isn't Automatic, and the flavour when it's Catppuccin.
/// Automatic switches between two of them: a light one by day and a dark one by night.
struct LookPick: Hashable, Identifiable, RawRepresentable {
    let look: Look
    let flavour: Catppuccin

    init(_ look: Look, _ flavour: Catppuccin = .mocha) {
        self.look = look == .automatic ? .pulse : look
        self.flavour = flavour
    }

    /// "dawn", or "catppuccin.latte"
    var rawValue: String { look == .catppuccin ? "catppuccin.\(flavour.rawValue)" : look.rawValue }
    var id: String { rawValue }

    init?(rawValue: String) {
        let parts = rawValue.split(separator: ".").map(String.init)
        guard let first = parts.first, let look = Look(rawValue: first), look != .automatic else { return nil }
        if look == .catppuccin {
            guard parts.count == 2, let flavour = Catppuccin(rawValue: parts[1]) else { return nil }
            self.init(look, flavour)
        } else {
            self.init(look)
        }
    }

    var name: String { look == .catppuccin ? "Catppuccin \(flavour.name)" : look.name }
    var scheme: ColorScheme { look == .catppuccin ? flavour.scheme : look.scheme ?? .dark }
    var sky: Sky { Sky.of(scheme, look: look, flavour: flavour) }
    var hues: Hues { look == .catppuccin ? flavour.hues : look.hues }
    /// How it colours code (MB-208): Dawn and Pulse take GitHub's, Catppuccin its own; the others are
    /// drawn from their own hues.
    var syntax: SyntaxPalette {
        let c = Sky.hex
        switch look {
        case .automatic, .dawn: return .githubLight
        case .pulse: return .githubDark
        case .catppuccin: return .catppuccin(flavour)
        case .dusk:
            return SyntaxPalette(plain: c(0xEDE7F6), keyword: c(0xFF94C9), string: c(0x7FD8A4), number: c(0xFFA06E),
                                 comment: c(0x9189B0), type: c(0xF4D58A), function: c(0xB7A1FF), key: c(0x7FB6FF),
                                 added: c(0x7FD8A4), removed: c(0xFF6F8E))
        case .aurora:
            return SyntaxPalette(plain: c(0xE4EEF2), keyword: c(0x38C8E0), string: c(0x6EE07A), number: c(0xFFB46B),
                                 comment: c(0x7F909E), type: c(0xF4D58A), function: c(0xA69CFF), key: c(0xFF9FC5),
                                 added: c(0x6EE07A), removed: c(0xFF6B6B))
        case .loft:
            return SyntaxPalette(plain: c(0xF3EADB), keyword: c(0xE3B86A), string: c(0x9CD48A), number: c(0xFF9A6B),
                                 comment: c(0x958676), type: c(0xC3AAFF), function: c(0x8FC1A9), key: c(0x7FA6D9),
                                 added: c(0x9CD48A), removed: c(0xFF6F5E))
        case .hackerman:                          // all terminal: greens, with amber strings and cyan numbers
            return SyntaxPalette(plain: c(0x00FF41), keyword: c(0x9DFFB5), string: c(0xFFB000), number: c(0x2EE6D6),
                                 comment: c(0x00A82B), type: c(0x7DFF9C), function: c(0xC8FFD4), key: c(0x2EE6D6),
                                 added: c(0x00FF41), removed: c(0xFF3B3B))
        }
    }

    static let dayKey = "lookDay"
    static let nightKey = "lookNight"
    /// Automatic's until you pick others.
    static let day = LookPick(.dawn)
    static let night = LookPick(.pulse)

    /// What Automatic can show by day: the light themes.
    static let days = [LookPick(.dawn), LookPick(.catppuccin, .latte)]
    /// And by night: the dark ones.
    static let nights = [LookPick(.pulse), LookPick(.dusk), LookPick(.aurora), LookPick(.loft), LookPick(.hackerman),
                         LookPick(.catppuccin, .frappe), LookPick(.catppuccin, .macchiato), LookPick(.catppuccin, .mocha)]
}

/// The theme in use, for what can't read it from the environment: Tokens.swift's `Tone` is a plain
/// `Color` in some 80 places, so it reads its colours here, and views that use it update when the theme
/// does (it's observed). Kept from the settings `.lookScheme()` reads (Settings › Theme, or `-look` at launch).
@Observable final class ActiveLook {
    static let shared = ActiveLook()

    private(set) var look = Look.automatic
    private(set) var flavour = Catppuccin.mocha
    private(set) var day = LookPick.day
    private(set) var night = LookPick.night
    /// its colours: for Automatic, the day theme's in light and the night theme's in dark
    private(set) var hues = Hues.board
    /// and how it colours code, the same way (MB-208)
    private(set) var syntax = SyntaxPalette.adaptive(light: .githubLight, dark: .githubDark)

    @ObservationIgnored private var watching: NSObjectProtocol?
    @ObservationIgnored private var loaded = false

    private init() {
        reload()
        watching = NotificationCenter.default.addObserver(forName: UserDefaults.didChangeNotification, object: nil,
                                                          queue: nil) { [weak self] _ in
            if Thread.isMainThread { self?.reload() } else { DispatchQueue.main.async { self?.reload() } }
        }
    }

    /// Reads the settings again (they changed, or a test set them).
    func reload() {
        let defaults = UserDefaults.standard
        let look = defaults.string(forKey: Look.key).flatMap(Look.init) ?? .automatic
        let flavour = defaults.string(forKey: Catppuccin.key).flatMap(Catppuccin.init) ?? .mocha
        let day = defaults.string(forKey: LookPick.dayKey).flatMap(LookPick.init) ?? .day
        let night = defaults.string(forKey: LookPick.nightKey).flatMap(LookPick.init) ?? .night
        guard look != self.look || flavour != self.flavour || day != self.day || night != self.night || !loaded else { return }
        loaded = true
        self.look = look
        self.flavour = flavour
        self.day = day
        self.night = night
        hues = look == .automatic ? .adaptive(light: day.hues, dark: night.hues) : LookPick(look, flavour).hues
        syntax = look == .automatic ? .adaptive(light: day.syntax, dark: night.syntax) : LookPick(look, flavour).syntax
    }

    /// The theme showing in a colour scheme.
    func shown(_ scheme: ColorScheme) -> LookPick {
        look == .automatic ? (scheme == .dark ? night : day) : LookPick(look, flavour)
    }
}

/// Catppuccin's flavours (catppuccin.com/palette): Latte is light; Frappé, Macchiato and Mocha get
/// darker in that order. A family in Settings › Theme; Automatic can take Latte by day and any of the
/// others by night.
enum Catppuccin: String, CaseIterable, Identifiable {
    case latte, frappe, macchiato, mocha

    static let key = "catppuccin"
    var id: String { rawValue }

    var name: String {
        switch self {
        case .latte: "Latte"
        case .frappe: "Frappé"
        case .macchiato: "Macchiato"
        case .mocha: "Mocha"
        }
    }

    var scheme: ColorScheme { self == .latte ? .light : .dark }

    /// The flavour's colours, by Catppuccin's names.
    struct Palette {
        let crust, mantle, base, surface0, surface1, text, mauve, lavender, pink, peach, rosewater: Color
        let red, green, yellow, teal, blue, sky: Color
        /// overlay 2: comments in code
        var overlay: Color = .gray
    }

    var palette: Palette {
        let c = Sky.hex
        switch self {
        case .latte:
            return Palette(crust: c(0xDCE0E8), mantle: c(0xE6E9EF), base: c(0xEFF1F5), surface0: c(0xCCD0DA), surface1: c(0xBCC0CC),
                           text: c(0x4C4F69), mauve: c(0x8839EF), lavender: c(0x7287FD), pink: c(0xEA76CB), peach: c(0xFE640B),
                           rosewater: c(0xDC8A78), red: c(0xD20F39), green: c(0x40A02B), yellow: c(0xDF8E1D), teal: c(0x179299),
                           blue: c(0x1E66F5), sky: c(0x04A5E5), overlay: c(0x7C7F93))
        case .frappe:
            return Palette(crust: c(0x232634), mantle: c(0x292C3C), base: c(0x303446), surface0: c(0x414559), surface1: c(0x51576D),
                           text: c(0xC6D0F5), mauve: c(0xCA9EE6), lavender: c(0xBABBF1), pink: c(0xF4B8E4), peach: c(0xEF9F76),
                           rosewater: c(0xF2D5CF), red: c(0xE78284), green: c(0xA6D189), yellow: c(0xE5C890), teal: c(0x81C8BE),
                           blue: c(0x8CAAEE), sky: c(0x99D1DB), overlay: c(0x949CBB))
        case .macchiato:
            return Palette(crust: c(0x181926), mantle: c(0x1E2030), base: c(0x24273A), surface0: c(0x363A4F), surface1: c(0x494D64),
                           text: c(0xCAD3F5), mauve: c(0xC6A0F6), lavender: c(0xB7BDF8), pink: c(0xF5BDE6), peach: c(0xF5A97F),
                           rosewater: c(0xF4DBD6), red: c(0xED8796), green: c(0xA6DA95), yellow: c(0xEED49F), teal: c(0x8BD5CA),
                           blue: c(0x8AADF4), sky: c(0x91D7E3), overlay: c(0x939AB7))
        case .mocha:
            return Palette(crust: c(0x11111B), mantle: c(0x181825), base: c(0x1E1E2E), surface0: c(0x313244), surface1: c(0x45475A),
                           text: c(0xCDD6F4), mauve: c(0xCBA6F7), lavender: c(0xB4BEFE), pink: c(0xF5C2E7), peach: c(0xFAB387),
                           rosewater: c(0xF5E0DC), red: c(0xF38BA8), green: c(0xA6E3A1), yellow: c(0xF9E2AF), teal: c(0x94E2D5),
                           blue: c(0x89B4FA), sky: c(0x89DCEB), overlay: c(0x9399B2))
        }
    }

    /// Flat, as Catppuccin is: the crust at the very top easing into the base; cards on the mantle
    /// (Latte) or surface0.
    var sky: Sky {
        let p = palette
        let light = self == .latte
        return Sky(stops: [.init(color: p.crust, location: 0), .init(color: p.base, location: 0.25), .init(color: p.base, location: 1)],
                   surface: light ? p.mantle : p.surface0, edge: light ? p.surface0 : p.surface1, track: light ? p.surface0 : p.surface1)
    }

    /// Its mauve, the accent.
    var accent: Color { palette.mauve }

    /// Catppuccin's own roles: mauve accent, lavender highlight, red, peach and green; text on them in base
    /// (white on the red, as in every theme).
    var hues: Hues {
        let p = palette
        return Hues(accent: p.mauve, highlight: p.lavender, alert: p.red, warm: p.peach, done: p.green, ink: p.base,
                    series: [p.mauve, p.blue, p.teal, p.peach, p.pink, p.yellow, p.green, p.sky])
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

/// Settings › Theme, under Catppuccin when it's picked: which flavour.
struct FlavourPicker: View {
    @AppStorage(Catppuccin.key) private var flavour = Catppuccin.mocha

    var body: some View {
        Picker("Flavour", selection: $flavour) {
            ForEach(Catppuccin.allCases) { Text($0.name).tag($0) }
        }
        .accessibilityIdentifier("flavour-picker")
    }
}

/// Settings › Theme, under Automatic when it's picked: the theme by day and the theme by night (the
/// ones you've opened).
struct DayNightPicker: View {
    let open: (Look) -> Bool
    @AppStorage(LookPick.dayKey) private var day = LookPick.day
    @AppStorage(LookPick.nightKey) private var night = LookPick.night

    var body: some View {
        Picker("By day", selection: $day) {
            ForEach(LookPick.days.filter { open($0.look) || $0 == day }) { Text($0.name).tag($0) }
        }
        .accessibilityIdentifier("day-picker")
        Picker("By night", selection: $night) {
            ForEach(LookPick.nights.filter { open($0.look) || $0 == night }) { Text($0.name).tag($0) }
        }
        .accessibilityIdentifier("night-picker")
    }
}

/// Settings › Theme: each theme with a swatch of its sky; the ones you unlock show what earns them
/// and how far you are, and open once you're there.
struct LookPicker: View {
    @Environment(AppModel.self) private var model
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(ThemeProgress.earnedKey) private var earnedList = ""
    @State private var progress: ThemeProgress?

    var body: some View {
        ForEach(Look.allCases) { theme in
            let open = theme.open(progress, earned: ThemeProgress.earned(earnedList))
            Button { if open { look = theme } } label: { ThemeRow(theme: theme, picked: look == theme, open: open, progress: progress) }
                .buttonStyle(.plain)
                .disabled(!open)
                .accessibilityAddTraits(look == theme ? .isSelected : [])
            if theme == .automatic && look == .automatic {
                DayNightPicker { $0.open(progress, earned: ThemeProgress.earned(earnedList)) }
            }
            if theme == .catppuccin && look == .catppuccin { FlavourPicker() }
        }
        .task {
            guard let api = model.api, let got = try? await BoardV1(api).progress() else { return }
            progress = got
            var earned = ThemeProgress.earned(earnedList)
            for theme in Look.allCases where theme.reached(got) { earned.insert(theme.rawValue) }
            let list = earned.sorted().joined(separator: ",")
            if list != earnedList { earnedList = list }
        }
    }
}

/// The iPhone's Settings row for the theme: its name, opening the five (so Settings stays short).
struct ThemeLink: View {
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        NavigationLink {
            Form {
                Section {
                    LookPicker()
                } footer: {
                    Text("Dusk, Aurora and Loft open as you use the board: days in a row, days on it, and decisions you answer.")
                }
                Section {
                    BackdropPicker()
                } footer: {
                    Text("Each theme has a scene of its own, behind Today's rings.")
                }
            }
            .navigationTitle("Theme")
        } label: {
            LabeledContent("Theme", value: look.name)
        }
    }
}

/// One theme in Settings: its swatch, name and line, then a tick, or the ring of what earns it.
struct ThemeRow: View {
    let theme: Look
    let picked: Bool
    let open: Bool
    let progress: ThemeProgress?
    @AppStorage(LookPick.dayKey) private var day = LookPick.day
    @AppStorage(LookPick.nightKey) private var night = LookPick.night

    var body: some View {
        HStack(spacing: Space.m) {
            swatch
            VStack(alignment: .leading, spacing: 2) {
                Text(theme.name).font(.body.weight(picked ? .semibold : .regular))
                Text(line).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: Space.s)
            if picked {
                Image(systemName: "checkmark").font(.body.weight(.semibold)).foregroundStyle(Tone.new)
            } else if !open, let goal = theme.goal {
                let have = progress?[keyPath: goal.count] ?? 0
                ZStack {
                    Circle().stroke(.secondary.opacity(0.25), lineWidth: 3)
                    Circle().trim(from: 0, to: min(1, Double(have) / Double(goal.of)))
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

    /// What it is, or for one you unlock, how far you are: "5 of 7 days in a row".
    private var line: String {
        if theme == .automatic { return "\(day.name) by day, \(night.name) by night" }
        guard !open, let goal = theme.goal else { return theme.summary }
        let have = progress.map { "\(min($0[keyPath: goal.count], goal.of)) of \(goal.of)" } ?? "\(goal.of)"
        return "\(have) \(goal.words) unlocks it"
    }

    /// A rounded swatch of the theme's sky (Automatic: its day and night themes side by side).
    @ViewBuilder private var swatch: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control)
        Group {
            if theme == .automatic {
                HStack(spacing: 0) {
                    LinearGradient(stops: day.sky.stops, startPoint: .top, endPoint: .bottom)
                    LinearGradient(stops: night.sky.stops, startPoint: .top, endPoint: .bottom)
                }
            } else if theme == .catppuccin {           // its four flavours
                HStack(spacing: 0) {
                    ForEach([Catppuccin.latte, .frappe, .macchiato, .mocha]) { f in
                        f.palette.base.overlay(alignment: .bottom) { f.palette.mauve.frame(height: 6) }
                    }
                }
            } else {
                LinearGradient(stops: Sky.of(.dark, look: theme).stops, startPoint: .top, endPoint: .bottom)
                    .overlay(alignment: .bottom) { theme.hues.accent.frame(height: 6) }   // its accent, as Catppuccin's
            }
        }
        .frame(width: 40, height: 40)
        .clipShape(shape)
        .overlay(shape.stroke(.secondary.opacity(0.3), lineWidth: 0.5))
    }
}
