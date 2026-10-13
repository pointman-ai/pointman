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

extension EnvironmentValues {
    /// the list these rows are in has the keys (its own focus): its picked row says so in the accent
    @Entry var listHasKeys = false
}

private struct PickedRowBackground: View {
    let picked: Bool
    @Environment(\.listHasKeys) private var keys

    var body: some View {
        // the accent while the list has the keys, the highlight's grey while it doesn't: with the same chip either way,
        // ⌥⌘1 and ⌥⌘2 moved the keys between the sidebar and the list with nothing to show where they'd gone
        RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
            .fill(picked ? (keys ? Tone.new : Tone.highlight).opacity(Fill.chip) : .clear)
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
