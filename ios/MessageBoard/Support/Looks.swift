import SwiftUI

// The apps' two themes, "looks" in the code (James, thread 649 [1987], [1988]; designed in Open
// Design, [1971]-[1983]):
//
//   Dawn   by day: Oura in daylight. Sand and cream under a soft sunrise (lilac, peach, gold).
//   Pulse  by night: a calm night sky, ink blue to near black, with glass on it.
//
// Automatic follows the system's light and dark (which can switch at sunset); Settings › Theme picks
// one for good. Only the sky and the surfaces change: colours keep their meanings (Tokens.swift),
// and the accent is the same violet, deeper by day. Shared with the Mac (SwiftUI only).

enum Look: String, CaseIterable, Identifiable {
    case automatic, dawn, pulse

    static let key = "look"
    var id: String { rawValue }

    var name: String {
        switch self {
        case .automatic: "Automatic"
        case .dawn: "Dawn"
        case .pulse: "Pulse"
        }
    }

    var summary: String {
        switch self {
        case .automatic: "Dawn by day, Pulse by night, with your light and dark setting"
        case .dawn: "Sand and cream under a soft sunrise"
        case .pulse: "A calm night sky"
        }
    }

    /// The colour scheme it asks for: nil follows the system's.
    var scheme: ColorScheme? {
        switch self {
        case .automatic: nil
        case .dawn: .light
        case .pulse: .dark
        }
    }
}

/// A look's sky and surfaces, for a colour scheme: Dawn's in light, Pulse's in dark.
struct Sky {
    /// top to bottom, behind everything
    let stops: [Gradient.Stop]
    /// cards and grouped rows on the sky
    let surface: Color
    /// their edge
    let edge: Color
    /// a ring's or a bar's empty track
    let track: Color

    static func of(_ scheme: ColorScheme) -> Sky { scheme == .dark ? pulse : dawn }

    static let pulse = Sky(
        stops: [.init(color: rgb(19, 34, 63), location: 0), .init(color: rgb(8, 15, 31), location: 0.45),
                .init(color: rgb(3, 4, 8), location: 1)],
        surface: .white.opacity(0.055), edge: .white.opacity(0.09), track: .white.opacity(0.1))

    static let dawn = Sky(
        stops: [.init(color: rgb(228, 221, 243), location: 0), .init(color: rgb(255, 221, 202), location: 0.16),
                .init(color: rgb(253, 236, 209), location: 0.3), .init(color: rgb(250, 245, 236), location: 0.48)],
        surface: rgb(254, 253, 249).opacity(0.85), edge: rgb(89, 61, 38).opacity(0.12), track: rgb(89, 61, 38).opacity(0.1))

    private static func rgb(_ r: Double, _ g: Double, _ b: Double) -> Color {
        Color(red: r / 255, green: g / 255, blue: b / 255)
    }
}

/// The look's surface (a card on the sky), as a fill: `.background(LookSurface(), in: shape)`.
struct LookSurface: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> Color { Sky.of(environment.colorScheme).surface }
}

/// The look's sky, filling the screen behind a list or a page.
struct SkyBackground: View {
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        LinearGradient(stops: Sky.of(scheme).stops, startPoint: .top, endPoint: .bottom)
            .ignoresSafeArea()
    }
}

extension View {
    /// A list or a scroll view on the look's sky: its own background hidden, its rows on the sky
    /// (plain lists) or on the look's surface (grouped ones).
    func lookSky() -> some View { modifier(LookSky()) }

    /// A row of a grouped list as a card on the sky.
    func lookRow() -> some View { modifier(LookRow()) }

    /// The look picked in Settings, for this window: nil follows the system.
    func lookScheme() -> some View { modifier(LookScheme()) }
}

private struct LookSky: ViewModifier {
    func body(content: Content) -> some View {
        content.scrollContentBackground(.hidden).background { SkyBackground() }
    }
}

private struct LookRow: ViewModifier {
    @Environment(\.colorScheme) private var scheme

    func body(content: Content) -> some View {
        content.listRowBackground(Sky.of(scheme).surface)
    }
}

private struct LookScheme: ViewModifier {
    @AppStorage(Look.key) private var look = Look.automatic

    func body(content: Content) -> some View {
        content.preferredColorScheme(look.scheme)
    }
}

/// Settings › Theme: the three choices, each with what it is.
struct LookPicker: View {
    @AppStorage(Look.key) private var look = Look.automatic

    var body: some View {
        Picker("Theme", selection: $look) {
            ForEach(Look.allCases) { look in
                VStack(alignment: .leading, spacing: 2) {
                    Text(look.name)
                    Text(look.summary).font(.caption).foregroundStyle(.secondary)
                }
                .tag(look)
            }
        }
        .pickerStyle(.inline)
        .labelsHidden()
    }
}
