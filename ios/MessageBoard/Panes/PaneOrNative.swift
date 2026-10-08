import SwiftUI

// The first panes (P5, MB-343; docs/dev/panes.md, "Moving what's there onto panes"): the GitHub viewer
// becomes the `github` extension's `view` pane, and the Claude accounts rota's `accounts` pane, drawn
// alike on every app. Until a node runs those, the app's own views stay: this asks core for the pane
// and shows it where one opens, else the native view, asking again each minute until a node runs it.
// Shared with the Mac.

struct PaneOrNative<Native: View>: View {
    @Environment(AppModel.self) private var model
    /// the panel's id: the pane's slot
    let slot: UUID
    let request: PaneRequest
    /// the panel is gone from the tiles (not just off screen): its pane closes with it
    var isGone: () -> Bool = { false }
    @ViewBuilder let native: () -> Native
    /// core said no node runs it: the app's own view, asked again each minute
    @State private var failed = false
    /// its node closed it before it opened (it can't show this): the app's own view, for good
    @State private var refused = false

    private var hub: PaneHub? { model.paneHub }
    private var pane: PaneSession? { hub?.session(slot).flatMap { $0.request == request ? $0 : nil } }

    /// The pane once it has something to show: live, or its last content while its node is away
    /// (greyed, "as of"), which reads better than switching views (James, 5179 [5500]).
    private var showsPane: Bool {
        guard !refused, let pane else { return false }
        return !pane.unopened || pane.content != nil
    }

    var body: some View {
        Group {
            if showsPane, let pane {
                PaneView(pane: pane, connected: hub?.connected ?? false)
            } else if refused || failed || hub == nil || pane?.unopened == true {
                native()
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: request) {
            // until a node runs it, asked again each minute; the hub keeps an opened one going itself
            while !Task.isCancelled {
                await open()
                if refused || (pane.map { !$0.unopened } ?? false) { return }
                try? await Task.sleep(for: .seconds(60))
            }
        }
        .onChange(of: pane?.phase) { _, phase in
            // a pane the node closed before it opened (it couldn't show that link): the native view
            if case .closed? = phase, pane?.format == nil, !(pane?.reopens ?? false) {
                refused = true
                hub?.close(slot)
            }
        }
        .onDisappear {                              // the panel closed: its pane closes with it (shipwright, [5451])
            let hub = hub, slot = slot, gone = isGone
            DispatchQueue.main.async { if gone() { hub?.close(slot) } }
        }
    }

    private func open() async {
        guard let hub else { return }
        if pane != nil {
            failed = false
            return
        }
        guard !hub.isUnavailable(request.ext) else {
            failed = true
            return
        }
        do {
            try await hub.open(request, in: slot)
            failed = false
        } catch is CancellationError {
            return
        } catch {
            hub.markUnavailable(request.ext)                                  // no node runs it here (yet)
            failed = true
        }
    }
}

extension PaneRequest {
    /// The `github` extension's view of a GitHub link (pointman-github's README, "The view pane").
    static func gitHub(_ url: URL) -> PaneRequest {
        PaneRequest(ext: "github", open: "view", target: .object(["url": .string(url.absoluteString)]))
    }

    /// rota's Claude accounts on a machine: `rota/accounts@mac-m4`, or the first that runs it.
    static func accounts(source: String?) -> PaneRequest {
        let machine = source?.split(separator: "@", maxSplits: 1).dropFirst().first.map(String.init)
        return PaneRequest(ext: "rota", open: "accounts", target: .object([:]), machine: machine)
    }
}
