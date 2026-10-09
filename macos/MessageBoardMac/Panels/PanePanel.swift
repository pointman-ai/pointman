import SwiftUI

// An extension's pane as a panel (docs/dev/panes.md; MB-342): opened through core into this panel's
// slot, which is the panel's id, so a layout read back keeps it open. Closing the panel closes the pane.

struct PanePanel: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav
    let panel: Panel
    @State private var problem: String?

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
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: panel.content?.pane) { await open() }
        .onDisappear {                              // the panel closed (⌘W): its pane closes with it
            let id = panel.id, hub = model.paneHub
            DispatchQueue.main.async { if nav.panels.tree.panel(id) == nil { hub?.close(id) } }
        }
    }

    private func open() async {
        guard let hub = model.paneHub, let r = panel.content?.pane?.request() else {
            problem = "This app doesn't know how to open it."
            return
        }
        if let s = hub.session(panel.id), s.request == r { return }
        do {
            try await hub.open(r, in: panel.id)
            problem = nil
        } catch is CancellationError {
            return
        } catch {
            problem = LoadFailure(error).message
        }
    }
}
