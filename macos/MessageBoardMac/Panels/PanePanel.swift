import SwiftUI

// An extension's pane as a panel (docs/dev/panes.md; MB-342): opened through core into this panel's
// slot, which is the panel's id, so a layout read back keeps it open. The pane closes when it leaves the
// panels (the panel closed, something else put in it, another layout: Panels' panesLeft), not with this view.

struct PanePanel: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    let panel: Panel
    @State private var problem: String?
    /// a call panel this device didn't ask to open (CallAsk): Join opens it
    @State private var notJoined = false
    @Environment(\.panelFocused) private var panelFocused
    /// a board pane's cards are asked to take the keys as its panel gets the focus (MB-619): they ask nothing of a
    /// trace or a page, which take the keys themselves
    @State private var boardKeys = false

    private var session: PaneSession? { model.paneHub?.session(panel.id) }

    /// the link it was opened for, if it was
    private var link: URL? {
        guard case .object(let t)? = panel.content?.pane?.raw["target"] else { return nil }
        return t["url"]?.string.flatMap(URL.init(string:))
    }

    var body: some View {
        Group {
            if let session {
                PaneView(pane: session, connected: model.paneHub?.connected ?? false)
                    .environment(\.paneLeave, { [nav, id = panel.id] in withAnimation(.snappy(duration: 0.2)) { nav.panels.close(id) } })
            } else if notJoined {
                CallNotJoinedView(join: { CallAsk.refused.remove(panel.id); CallAsk.arm(); Task { await open() } },
                                  close: { withAnimation(.snappy(duration: 0.2)) { nav.panels.close(panel.id) } })
            } else if let problem {
                ContentUnavailableView {
                    Label("Couldn't open this pane", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(problem)
                } actions: {
                    if let link {                                  // a link's pane: the link itself still opens
                        Button("Open the Link") { NSWorkspace.shared.open(link) }
                    }
                }
            } else if let r = panel.content?.pane?.request(), let seen = model.paneHub?.preview(r) {
                PaneView(pane: seen)                    // as it showed last here, inputs off, while core answers
            } else {
                MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .environment(\.boardKeys, $boardKeys)
        .onChange(of: panelFocused, initial: true) { _, now in boardKeys = now }
        .task(id: panel.content?.pane) { await open() }
    }

    private func open() async {
        guard let hub = model.paneHub, let r = panel.content?.pane?.request() else {
            problem = "This app doesn't know how to open it."
            return
        }
        if let s = hub.session(panel.id), s.request == r { return }
        if CallAsk.refused.contains(panel.id) {                         // its call was refused: only Join opens it
            notJoined = true
            return
        }
        do {
            try await hub.open(r, in: panel.id)
            problem = nil
            notJoined = false
        } catch is CancellationError {
            return
        } catch {
            notJoined = error is CallNotJoined
            if notJoined { CallAsk.refused.insert(panel.id) }
            problem = LoadFailure(error).message
        }
    }
}
