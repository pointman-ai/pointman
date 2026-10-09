import SwiftUI

// The apps' themes, "looks" in the code (James, thread 649 [1987], [1988]; designed in Open Design,
// [1971]-[1983], then through the board's Open Design integration). Each is one file since MB-380
// (thread 5827 [6198]; docs/dev/themes.md, Themes.swift): the built-ins in the repo's themes/ folder,
// which the apps bundle (Dawn by day, Pulse by night; Dusk, Aurora and Loft that you unlock; Hackerman;
// Catppuccin's four flavours), and yours from core.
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

    /// The theme showing in a colour scheme: Automatic's day theme in light and night theme in dark, or the
    /// one picked (Automatic's, if it's gone: one of yours deleted on another device).
    func resolved(_ scheme: ColorScheme) -> Theme {
        if self != .automatic, let theme = ThemeRegistry.shared.theme(rawValue) { return theme }
        return ActiveLook.shared.shown(scheme)
    }

    /// Settings' line for it.
    var name: String { self == .automatic ? "Automatic" : ThemeRegistry.shared.theme(rawValue)?.name ?? rawValue }

    /// The settings that kept a theme before theme files (MB-380), moved once: Catppuccin was a theme with
    /// a flavour of its own (`look` "catppuccin", `catppuccin` "latte"), "catppuccin.latte" by day or
    /// night, and one Background switch for its four flavours.
    static func migrate(_ defaults: UserDefaults) {
        let flavour = defaults.string(forKey: "catppuccin") ?? "mocha"
        if defaults.string(forKey: key) == "catppuccin" { defaults.set("catppuccin-\(flavour)", forKey: key) }
        for k in [LookDefaults.dayKey, LookDefaults.nightKey] {
            if let v = defaults.string(forKey: k), v.hasPrefix("catppuccin.") { defaults.set(v.replacingOccurrences(of: ".", with: "-"), forKey: k) }
        }
        if let on = defaults.object(forKey: "backgroundOn.catppuccin") as? Bool {
            for f in ["latte", "frappe", "macchiato", "mocha"] where defaults.object(forKey: "backgroundOn.catppuccin-\(f)") == nil {
                defaults.set(on, forKey: "backgroundOn.catppuccin-\(f)")
            }
            defaults.removeObject(forKey: "backgroundOn.catppuccin")
        }
        defaults.removeObject(forKey: "catppuccin")
        defaults.removeObject(forKey: "backgroundMigrated")
    }
}

/// Automatic's day and night themes, by id.
enum LookDefaults {
    static let dayKey = "lookDay"
    static let nightKey = "lookNight"
    /// until you pick others
    static let day = "dawn"
    static let night = "pulse"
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
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night
    @Environment(\.colorScheme) private var scheme

    /// Automatic asks for no colour scheme, so `scheme` is the system's, and picks its day or night theme by it.
    func body(content: Content) -> some View {
        let shown = look.resolved(scheme)
        content.lookPalette(shown).preferredColorScheme(look == .automatic ? nil : shown.scheme)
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
        // the built-ins always have Dawn and Pulse (the tests check)
        let dawn = themes.theme(LookDefaults.day)!
        day = dawn
        night = themes.theme(LookDefaults.night)!
        hues = dawn.hues
        syntax = dawn.syntax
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
        let look = defaults.string(forKey: Look.key).map { Look($0) } ?? .automatic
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
        for group in [registry.builtIns, registry.yours] {
            for theme in group {
                guard !theme.family.isEmpty else { out.append(.theme(theme)); continue }
                guard families.insert(theme.family).inserted else { continue }
                out.append(.family(ThemeFamily(id: theme.family, members: group.filter { $0.family == theme.family })))
            }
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

    /// A member's own name, in the picker: "Latte".
    func short(_ theme: Theme) -> String {
        prefix.isEmpty ? theme.name : theme.name.split(separator: " ").dropFirst(prefix.count).joined(separator: " ")
    }

    /// the words every member's name starts with, as long as each has more
    private var prefix: [Substring] {
        let names = members.map { $0.name.split(separator: " ") }
        guard let first = names.first else { return [] }
        var n = 0
        while names.allSatisfy({ $0.count > n + 1 && $0[n] == first[n] }) { n += 1 }
        return Array(first.prefix(n))
    }
}

/// Settings › Theme, under a family when it's picked: which of it (Catppuccin's flavour).
struct FamilyPicker: View {
    let family: ThemeFamily
    let open: (Theme) -> Bool
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        Picker("Flavour", selection: $look) {
            ForEach(family.members.filter { open($0) || Look($0.id) == look }) { Text(family.short($0)).tag(Look($0.id)) }
        }
        .accessibilityIdentifier("family-picker")
    }
}

/// Settings › Theme, under Automatic when it's picked: the theme by day (a light one) and the theme by
/// night (a dark one), of the ones you've opened.
struct DayNightPicker: View {
    let open: (Theme) -> Bool
    @AppStorage(LookDefaults.dayKey) private var day = LookDefaults.day
    @AppStorage(LookDefaults.nightKey) private var night = LookDefaults.night

    var body: some View {
        let all = ThemeRegistry.shared.all
        Picker("By day", selection: $day) {
            ForEach(all.filter { $0.scheme == .light && (open($0) || $0.id == day) }) { Text($0.name).tag($0.id) }
        }
        .accessibilityIdentifier("day-picker")
        Picker("By night", selection: $night) {
            ForEach(all.filter { $0.scheme == .dark && (open($0) || $0.id == night) }) { Text($0.name).tag($0.id) }
        }
        .accessibilityIdentifier("night-picker")
    }
}

/// Settings › Theme: each theme with a swatch of its sky; the ones you unlock show what earns them
/// and how far you are, and open once you're there; yours that don't load say why.
struct LookPicker: View {
    @Environment(AppModel.self) private var model
    @AppStorage(Look.key) private var look = Look.automatic
    @AppStorage(ThemeProgress.earnedKey) private var earnedList = ""
    @State private var progress: ThemeProgress?
    @FocusState private var focused: String?

    var body: some View {
        let earned = ThemeProgress.earned(earnedList)
        let entries = ThemeEntry.list(ThemeRegistry.shared)
        let openIDs = entries.filter { $0.open(progress, earned: earned) }.map(\.id)
        ForEach(entries) { entry in
            let open = entry.open(progress, earned: earned)
            let pick = { if open, let pick = entry.pick(look, progress, earned: earned) { look = pick } }
            Button(action: pick) {
                ThemeRow(entry: entry, picked: entry.holds(look), open: open, progress: progress)
            }
            .buttonStyle(.plain)
            .disabled(!open)
            .modifier(ThemeRowKeys(id: entry.id, ids: openIDs, focused: $focused, pick: pick))
            .accessibilityAddTraits(entry.holds(look) ? .isSelected : [])
            if case .automatic = entry, look == .automatic {
                DayNightPicker { $0.open(progress, earned: earned) }
            }
            if case .family(let family) = entry, entry.holds(look) {
                FamilyPicker(family: family) { $0.open(progress, earned: earned) }
            }
        }
        .task {
            guard let api = model.api, let got = try? await BoardV1(api).progress() else { return }
            progress = got
            var earned = ThemeProgress.earned(earnedList)
            for theme in ThemeRegistry.shared.all where theme.reached(got) { earned.insert(theme.id) }
            let list = earned.sorted().joined(separator: ",")
            if list != earnedList { earnedList = list }
        }
    }
}

/// The Mac's keys for Settings › Theme's rows (James, 5179 [5994]: everything by keyboard): ↑ and ↓ move
/// between the themes you can pick, Return or Space picks one.
private struct ThemeRowKeys: ViewModifier {
    let id: String
    /// the rows that can take the keys, in order
    let ids: [String]
    var focused: FocusState<String?>.Binding
    let pick: () -> Void

    func body(content: Content) -> some View {
        #if os(macOS)
        content
            .focusable()
            .focused(focused, equals: id)
            .onKeyPress(.downArrow) { step(1) }
            .onKeyPress(.upArrow) { step(-1) }
            .onKeyPress(.return) { pick(); return .handled }
            .onKeyPress(.space) { pick(); return .handled }
        #else
        content
        #endif
    }

    private func step(_ by: Int) -> KeyPress.Result {
        guard let i = ids.firstIndex(of: id), ids.indices.contains(i + by) else { return .ignored }
        focused.wrappedValue = ids[i + by]
        return .handled
    }
}

/// The iPhone's Settings row for the theme: its name, opening the list (so Settings stays short).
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
