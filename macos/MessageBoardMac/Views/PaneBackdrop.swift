import SwiftUI

// The Mac's info-heavy panes on the theme (James, thread 649 [2427]; MB-76): a channel's threads,
// Inbox, Needs you, Machines and Telemetry had the system's flat background in every theme, while
// the iPhone has the theme's sky. Three ways, for James to pick from renders before one is the
// default: flat (as before), the theme's sky, or the sky with the theme's scene blurred and dimmed
// behind it (only while the theme's Background is on). Settings key "paneBackdrop".

enum PaneStyle: String, CaseIterable {
    case flat, sky, scene
    static let key = "paneBackdrop"
}

/// What sits behind a pane's list.
struct PaneBackdrop: View {
    let style: PaneStyle
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look

    var body: some View {
        switch style {
        case .flat:
            Color.clear
        case .sky:
            SkyBackground()
        case .scene:
            ZStack {
                SkyBackground()
                BackdropScene(theme: look.resolved(scheme))
                    .blur(radius: 26, opaque: true)
                    .opacity(scheme == .dark ? 0.55 : 0.45)
                // a veil, so rows read as well as on the plain sky
                (scheme == .dark ? Color.black.opacity(0.22) : Color.white.opacity(0.35))
            }
            .accessibilityHidden(true)
        }
    }
}

extension View {
    /// A pane's list on the theme (PaneStyle): its own background hidden unless it's flat.
    func paneBackdrop(_ style: PaneStyle) -> some View {
        scrollContentBackground(style == .flat ? .automatic : .hidden)
            .background { PaneBackdrop(style: style).ignoresSafeArea() }
    }
}
