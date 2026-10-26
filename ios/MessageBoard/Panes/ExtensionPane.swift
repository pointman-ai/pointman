import SwiftUI

// The first panes (P5, MB-343; docs/dev/panes.md, "Moving what's there onto panes"): the Claude accounts
// are rota's `accounts` pane, drawn alike on every app. That pane only (James, 5179 [5635]: no fallbacks):
// this asks core for the pane and shows it, and where no node runs the extension, one line says so, asked
// again each minute until one does.
// Shared with the Mac.

struct ExtensionPane: View {
    @Environment(AppModel.self) private var model
    /// the panel's id: the pane's slot
    let slot: UUID
    let request: PaneRequest
    /// the panel is gone from the tiles (not just off screen): its pane closes with it
    var isGone: () -> Bool = { false }
    /// core said no node runs it: asked again each minute
    @State private var failed = false
    /// its node closed it before it opened: it can't show this
    @State private var refused = false

    private var hub: PaneHub? { model.paneHub }
    private var pane: PaneSession? { hub?.session(slot).flatMap { $0.request == request ? $0 : nil } }

    /// The pane once it has something to show: live, or its last content while its node is away
    /// (greyed, "as of"; James, 5179 [5500]).
    private var showsPane: Bool {
        guard !refused, let pane else { return false }
        return !pane.unopened || pane.content != nil
    }

    var body: some View {
        Group {
            if let words = hub?.refused {
                Self.line(words)                        // core turned this app's stream down: it needs an update
            } else if showsPane, let pane {
                PaneView(pane: pane, connected: hub?.connected ?? false)
            } else if refused {           // the extension named opens its page (MB-660)
                Self.line(NamedLinks.linked("The \(request.ext) extension can't show this.", [(request.ext, Ref.ext(request.ext))]))
            } else if failed || hub == nil || pane?.unopened == true {
                Self.line(NamedLinks.linked("No node runs the \(request.ext) extension.", [(request.ext, Ref.ext(request.ext))]))
            } else if let seen = hub?.preview(request) {
                PaneView(pane: seen)                    // as it showed last here, inputs off, while core answers
            } else {
                MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: request) {
            // until a node runs it, asked again each minute; the hub keeps an opened one going itself
            while !Task.isCancelled {
                await model.untilBack()
                await open()
                if refused || hub?.refused != nil || (pane.map { !$0.unopened } ?? false) { return }
                try? await Task.sleep(for: .seconds(60))
            }
        }
        .onChange(of: pane?.phase) { _, phase in
            // a pane the node closed before it opened (it couldn't show that link)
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

    /// The one plain line in place of a pane.
    static func line(_ words: String) -> some View { line(AttributedString(words)) }

    static func line(_ words: AttributedString) -> some View {
        Text(words)
            .font(.callout).foregroundStyle(.secondary)
            .multilineTextAlignment(.center)
            .padding(Space.xl)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityIdentifier("extension-pane-line")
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
        } catch is StreamRefused {
            return                                                          // the hub's words show instead
        } catch {
            hub.markUnavailable(request.ext)                                  // no node runs it here (yet)
            failed = true
        }
    }
}

extension PaneRequest {
    /// rota's Claude accounts on a machine: `rota/accounts@mac-m4`, or the first that runs it.
    static func accounts(source: String?) -> PaneRequest {
        let machine = source?.split(separator: "@", maxSplits: 1).dropFirst().first.map(String.init)
        return PaneRequest(ext: "rota", open: "accounts", target: .object([:]), machine: machine)
    }
}
