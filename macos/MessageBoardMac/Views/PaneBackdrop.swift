import SwiftUI

// The Mac's info-heavy panes on the theme (James, thread 649 [2427]; MB-76): a channel's threads,
// Inbox, Needs you, Machines and Telemetry had the system's flat background in every theme, while
// the iPhone has the theme's sky. James picked the scene ([2493], [2499]): with the theme's Background
// on, the sky with its horizon softly along the bottom; with it off, the sky alone. Flat is kept for
// the renders that compared them (testRenderPanes). PaneBackdrop itself is shared (Backdrops.swift).

extension View {
    /// A pane's list on the theme: its own background hidden, the theme's sky or scene behind it
    /// (`style` fixes one: a thread is always on the sky, MB-178).
    func paneBackdrop(_ style: PaneStyle? = nil) -> some View {
        scrollContentBackground(.hidden)
            .background { PaneBackdrop(style: style).ignoresSafeArea() }
    }
}

// The sidebar with the window not in front (James, 1018 [9115]): macOS 26 turns its glass a flat grey
// (Night's #0c1526 went #333a47) and fades the text on it to a quarter, washed out on a dark theme. The
// glass takes that from the window, past anything set on it, so what's on it is told it's in front, and
// the theme's sky covers the grey: the sky is what the glass shows in front. Only the picked row goes
// quieter, as a Mac's selection does.

extension EnvironmentValues {
    /// Whether the window is in front, kept for what `inFrontLook` tells it is.
    @Entry var windowInFront = true
}

extension View {
    /// Looks as it does in front with the window behind others (`inFront`, the window's `appearsActive`):
    /// its text, and with `backdrop` the theme's sky behind it while the window isn't in front.
    func inFrontLook(_ inFront: Bool, backdrop: Bool = true) -> some View {
        background {
            if backdrop && !inFront { PaneBackdrop(style: .sky).ignoresSafeArea() }
        }
        .environment(\.appearsActive, true)
        .environment(\.windowInFront, inFront)
    }
}

// A list's picked row on the theme (MB-193; James, 649 [2949], [2951]): AppKit drew it as an opaque
// grey slab over the sky whenever the list didn't have the keys (and in the accent when it did). The
// list keeps its selection, its keys and VoiceOver's "selected"; only the drawing is ours: a tint of
// the theme's highlight with the sky showing through, as the iPad marks the open row.

extension View {
    /// A row of a list with a selection: tagged `tag`, and picked out while it's the one `selection` holds. With `again`,
    /// a click on it while it's picked runs that; with `click`, every click on it does, in place of the list's (RowClick).
    /// `lit`: a Needs you row, in red; `asked`: an Asked of you row, in orange (MB-849).
    func themedRow<T: Hashable>(_ tag: T, selection: T?, lit: Bool = false, asked: Bool = false, again: (() -> Void)? = nil,
                                click: (() -> Void)? = nil) -> some View {
        self.tag(tag).listRowBackground(PickedRowBackground(picked: tag == selection, lit: lit, asked: asked,
                                                            clicks: click.map { RowClick(.any, $0) } ?? again.map { RowClick(.picked, $0) }))
    }
}

extension View {
    /// The sidebar's or the thread list's own mark of the keys (MB-736): the same stroke a panel has, while `part` has them.
    /// An opacity, not a view that comes and goes: no layout on a move.
    func keysEdge(_ part: WindowPart) -> some View { modifier(KeysEdge(part: part)) }
}

struct KeysEdge: ViewModifier {
    @Environment(Navigator.self) private var nav
    let part: WindowPart
    /// What each part's edge shows now (the keys-smoke reads it).
    @MainActor static var drawn: [WindowPart: Bool] = [:]

    func body(content: Content) -> some View {
        let has = nav.keysIn == part
        content
            .overlay {
                RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(.tint, lineWidth: 1.5)  // the chrome (MB-803)
                    .opacity(has ? 1 : 0)
                    .padding(2)
                    .allowsHitTesting(false)
            }
            .onChange(of: has, initial: true) { _, now in Self.drawn[part] = now }
    }
}

extension EnvironmentValues {
    /// the list these rows are in has the keys (its own focus): its picked row says so in the accent
    @Entry var listHasKeys = false
}

private struct PickedRowBackground: View {
    let picked: Bool
    /// a Needs you row: lit (NeedsYouLit) while it isn't picked
    var lit = false
    /// an Asked of you row (MB-849): its orange (AskedLit) while it isn't picked
    var asked = false
    var clicks: RowClick?
    @Environment(\.listHasKeys) private var keys
    @Environment(\.appearsActive) private var appearsActive
    @Environment(\.windowInFront) private var windowInFront

    var body: some View {
        // the accent while the list has the keys, the highlight's grey while it doesn't: with the same chip either way,
        // ⌥⌘1 and ⌥⌘2 moved the keys between the sidebar and the list with nothing to show where they'd gone. With
        // the window behind others, the grey and quieter
        let inFront = appearsActive && windowInFront
        RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            .fill(picked ? (keys && inFront ? Tone.new : Tone.highlight).opacity(inFront ? Fill.chip : Fill.chip / 2) : .clear)
            .background {
                if lit && !picked { NeedsYouLit(radius: Radius.control).padding(.vertical, 2) }
                else if asked && !picked { AskedLit(radius: Radius.control).padding(.vertical, 2) }
            }
            .padding(.horizontal, 10)            // where AppKit drew its own
            .background(SystemSelectionOff())
            .background { if let clicks { clicks } }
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

        /// On the next turn of the run loop, not now: a row's background comes while its list is putting rows in, and the
        /// style changed then left a row of search's results unmeasured at 24 pt, its words clipped, in about 1 run of 3
        /// (MB-584; keys-smoke, on screen too). Deferred, 0 of 7 alternated with the control's 2.
        func turnOff() {
            var view = superview
            while let v = view, !(v is NSTableView) { view = v.superview }
            guard let table = view as? NSTableView, table.selectionHighlightStyle != .none else { return }
            DispatchQueue.main.async { [weak table] in
                if let table, table.selectionHighlightStyle != .none { table.selectionHighlightStyle = .none }
            }
        }
    }
}
