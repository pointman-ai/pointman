import SwiftUI

// The apps' themes, "looks" in the code (James, thread 649 [1987], [1988]; designed in Open Design,
// [1971]-[1983], then through the board's Open Design integration):
//
//   Dawn    by day: Oura in daylight. Sand and cream under a soft sunrise (lilac, peach, gold).
//   Pulse   by night: a calm night sky, ink blue to near black, with glass on it.
//   Dusk    earned with 7 days in a row on the board: the hour after sunset, plum and rose to indigo.
//   Aurora  earned with 30 days on the board: northern lights over a dark sky.
//   Loft    earned with 50 decisions answered: a lamp-lit studio, walnut and amber.
//
// Automatic follows the system's light and dark (which can switch at sunset); Settings › Theme picks
// one for good. Only the sky and the surfaces change: colours keep their meanings (Tokens.swift).
// What earns a theme is counted by core (GET /v1/me/progress); once earned, it stays. Shared with the Mac.

enum Look: String, CaseIterable, Identifiable {
    case automatic, dawn, pulse, dusk, aurora, loft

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
        }
    }

    var summary: String {
        switch self {
        case .automatic: "Dawn by day, Pulse by night, with your light and dark setting"
        case .dawn: "Sand and cream under a soft sunrise"
        case .pulse: "A calm night sky"
        case .dusk: "The hour after sunset"
        case .aurora: "Northern lights over a dark sky"
        case .loft: "A lamp-lit studio at night"
        }
    }

    /// The colour scheme it asks for: nil follows the system's.
    var scheme: ColorScheme? {
        switch self {
        case .automatic: nil
        case .dawn: .light
        case .pulse, .dusk, .aurora, .loft: .dark
        }
    }

    /// Its violet's shade, where it isn't the app's own (as designed: warmer by dusk, cooler by the aurora).
    var accent: Color? {
        switch self {
        case .dusk: Sky.hex(0xB7A1FF)
        case .aurora: Sky.hex(0xA69CFF)
        case .loft: Sky.hex(0xC3AAFF)
        default: nil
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

    /// The sky for a theme, in the colour scheme in use (Automatic: Dawn in light, Pulse in dark).
    static func of(_ scheme: ColorScheme, look: Look = .automatic) -> Sky {
        switch look {
        case .automatic: scheme == .dark ? pulse : dawn
        case .dawn: dawn
        case .pulse: pulse
        case .dusk: dusk
        case .aurora: aurora
        case .loft: loft
        }
    }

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

/// The theme's surface (a card on the sky), as a fill: `.background(LookSurface(), in: shape)`.
struct LookSurface: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { Sky.of(environment.colorScheme, look: environment.look).surface }
}

/// The theme's sky, filling the screen behind a list or a page.
struct SkyBackground: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look

    var body: some View {
        let sky = Sky.of(scheme, look: look)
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

    func body(content: Content) -> some View {
        content.listRowBackground(Sky.of(scheme, look: look).surface)
    }
}

private struct LookScheme: ViewModifier {
    @AppStorage(Look.key) private var look = Look.automatic

    @ViewBuilder func body(content: Content) -> some View {
        if let accent = look.accent {
            content.tint(accent).preferredColorScheme(look.scheme).environment(\.look, look)
        } else {
            content.preferredColorScheme(look.scheme).environment(\.look, look)
        }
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
                    Text("Each theme has a scene of its own, behind Today's rings, like Oura's.")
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
        guard !open, let goal = theme.goal else { return theme.summary }
        let have = progress.map { "\(min($0[keyPath: goal.count], goal.of)) of \(goal.of)" } ?? "\(goal.of)"
        return "\(have) \(goal.words) unlocks it"
    }

    /// A rounded swatch of the theme's sky (Automatic: Dawn and Pulse side by side).
    @ViewBuilder private var swatch: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control)
        Group {
            if theme == .automatic {
                HStack(spacing: 0) {
                    LinearGradient(stops: Sky.dawn.stops, startPoint: .top, endPoint: .bottom)
                    LinearGradient(stops: Sky.pulse.stops, startPoint: .top, endPoint: .bottom)
                }
            } else {
                LinearGradient(stops: Sky.of(.dark, look: theme).stops, startPoint: .top, endPoint: .bottom)
            }
        }
        .frame(width: 40, height: 40)
        .clipShape(shape)
        .overlay(shape.stroke(.secondary.opacity(0.3), lineWidth: 0.5))
    }
}
