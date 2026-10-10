import SwiftUI

// The Mac's info-heavy panes on the theme (James, thread 649 [2427]; MB-76): a channel's threads,
// Inbox, Needs you, Machines and Telemetry had the system's flat background in every theme, while
// the iPhone has the theme's sky. James picked the scene ([2493], [2499]): with the theme's Background
// on, the sky with its horizon softly along the bottom; with it off, the sky alone. Flat is kept for
// the renders that compared them (testRenderPanes).

enum PaneStyle: String, CaseIterable {
    case flat, sky, scene
}

/// What sits behind a pane's list: the scene while the theme's Background is on, else its sky.
struct PaneBackdrop: View {
    /// a given look (the renders); nil follows the theme's Background switch
    var style: PaneStyle? = nil
    @Environment(\.colorScheme) private var scheme
    @Environment(\.look) private var look

    var body: some View {
        if let style {
            drawn(style)
        } else {
            let theme = look.resolved(scheme)
            FollowsBackground(theme: theme) { on in drawn(on && theme.scene != nil ? .scene : .sky) }.id(theme.id)
        }
    }

    @ViewBuilder private func drawn(_ style: PaneStyle) -> some View {
        switch style {
        case .flat:
            Color.clear
        case .sky:
            SkyBackground()
        case .scene:
            // the sky, with the scene's horizon (its ridges, sun or lights) along the bottom of the
            // pane, softly blurred and fading up into the sky, so the rows above stay on the plain sky
            GeometryReader { geo in
                ZStack(alignment: .bottom) {
                    SkyBackground()
                    BackdropScene(theme: look.resolved(scheme))
                        .frame(width: geo.size.width, height: max(geo.size.height * 0.55, 260))
                        .blur(radius: 6)
                        .opacity(0.6)                      // under rows of text: there, not loud
                        .mask(LinearGradient(stops: [.init(color: .clear, location: 0), .init(color: .black.opacity(0.7), location: 0.45),
                                                     .init(color: .black, location: 1)], startPoint: .top, endPoint: .bottom))
                }
                .frame(width: geo.size.width, height: geo.size.height)
                .clipped()
            }
            .accessibilityHidden(true)
        }
    }
}

/// The theme's Background switch (Settings › Theme), read for one theme.
private struct FollowsBackground<Content: View>: View {
    @AppStorage private var on: Bool
    let content: (Bool) -> Content

    init(theme: Theme, @ViewBuilder content: @escaping (Bool) -> Content) {
        _on = AppStorage(wrappedValue: Backdrop.defaultOn, Backdrop.key(theme.id))
        self.content = content
    }

    var body: some View { content(on) }
}

extension View {
    /// A pane's list on the theme: its own background hidden, the theme's sky or scene behind it
    /// (`style` fixes one: a thread is always on the sky, MB-178).
    func paneBackdrop(_ style: PaneStyle? = nil) -> some View {
        scrollContentBackground(.hidden)
            .background { PaneBackdrop(style: style).ignoresSafeArea() }
    }
}

// A list's picked row on the theme (MB-193; James, 649 [2949], [2951]): AppKit drew it as an opaque
// grey slab over the sky whenever the list didn't have the keys (and in the accent when it did). The
// list keeps its selection, its keys and VoiceOver's "selected"; only the drawing is ours: a tint of
// the theme's highlight with the sky showing through, as the iPad marks the open row.

extension View {
    /// A row of a list with a selection: tagged `tag`, and picked out while it's the one `selection` holds.
    func themedRow<T: Hashable>(_ tag: T, selection: T?) -> some View {
        self.tag(tag).listRowBackground(PickedRowBackground(picked: tag == selection))
    }
}

private struct PickedRowBackground: View {
    let picked: Bool

    var body: some View {
        RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            .fill(picked ? Tone.highlight.opacity(Fill.chip) : .clear)
            .padding(.horizontal, 10)            // where AppKit drew its own
            .background(SystemSelectionOff())
    }
}

/// Turns off the selection AppKit draws for the list this is in; SwiftUI's List is an NSTableView.
private struct SystemSelectionOff: NSViewRepresentable {
    func makeNSView(context: Context) -> Probe { Probe() }
    func updateNSView(_ probe: Probe, context: Context) { probe.turnOff() }

    final class Probe: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            turnOff()
        }

        override func hitTest(_ point: NSPoint) -> NSView? { nil }   // clicks go to the row

        func turnOff() {
            var view = superview
            while let v = view, !(v is NSTableView) { view = v.superview }
            guard let table = view as? NSTableView, table.selectionHighlightStyle != .none else { return }
            table.selectionHighlightStyle = .none
        }
    }
}
