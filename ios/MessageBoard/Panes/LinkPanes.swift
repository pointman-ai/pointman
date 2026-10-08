import SwiftUI

// A link an extension claims opens its pane (docs/dev/panes.md, "Opening a pane": "a link its manifest's
// [[links]] matches"): the extensions list says which of its [[panes]] opens on a link (ExtensionOut
// .panes, `opens` has "link"), and the pane opens with `{url}` as its target. On the Mac, in a panel
// beside the thread (Navigator.handle); on the iPhone and iPad, in a sheet. Where no node runs it, the
// link opens as it did. GitHub keeps its own panel, which already prefers its pane (PaneOrNative).
// Shared with the Mac.

enum ExtensionPanes {
    /// the pane each extension opens on a link, by extension id; kept across launches like the link rules
    nonisolated(unsafe) static var onLink: [String: String] = saved()
    private static let key = "extensionLinkPanes"

    static func learn(from list: [BoardV1.Extension]) {
        var out: [String: String] = [:]
        for e in list where e.id != "github" {
            if let pane = (e.panes ?? []).first(where: { $0.opens?.contains("link") ?? false }) { out[e.id] = pane.id }
        }
        guard out != onLink else { return }
        onLink = out
        UserDefaults.standard.set(out, forKey: key)
    }

    private static func saved() -> [String: String] {
        UserDefaults.standard.dictionary(forKey: key) as? [String: String] ?? [:]
    }

    /// The pane a link opens: an extension whose [[links]] match it, and that has a pane for links.
    static func request(for url: URL, rules: [ExtensionLinks.Rule] = ExtensionLinks.rules,
                        panes: [String: String] = onLink) -> PaneRequest? {
        guard let link = ExtensionLinks.parse(url.absoluteString, rules: rules), let pane = panes[link.ext] else { return nil }
        return PaneRequest(ext: link.ext, open: pane, target: .object(["url": .string(url.absoluteString)]))
    }
}

/// The phones' and iPad's sheet for a link's pane: opened through the hub, closed with the sheet. If it
/// won't open (no node runs it now), the link opens as it would have.
struct LinkPaneSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL
    let request: PaneRequest
    let url: URL
    @State private var slot = UUID()

    private var pane: PaneSession? { model.paneHub?.session(slot) }

    var body: some View {
        NavigationStack {
            Group {
                if let pane {
                    PaneView(pane: pane, connected: model.paneHub?.connected ?? false)
                } else {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .navigationTitle(pane?.title ?? request.ext.capitalized)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                ToolbarItem(placement: .primaryAction) {
                    Button { dismiss(); openURL(url) } label: { Image(systemName: "safari") }
                        .accessibilityLabel("Open the link")
                }
            }
        }
        .task {
            guard let hub = model.paneHub else { return }
            do { try await hub.open(request, in: slot) } catch is CancellationError {} catch {
                dismiss()
                openURL(url)                                        // no node runs it: the link as before
            }
        }
        .onDisappear { model.paneHub?.close(slot) }
    }
}

/// A link's pane, as `.sheet(item:)` wants it.
struct LinkPane: Identifiable {
    let id = UUID()
    let request: PaneRequest
    let url: URL
}
