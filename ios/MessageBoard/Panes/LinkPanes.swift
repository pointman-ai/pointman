import SwiftUI

// A link an extension claims opens its pane (docs/dev/panes.md, "Opening a pane": "a link its manifest's
// [[links]] matches"): the extensions list says which of its [[panes]] opens on a link (ExtensionOut
// .panes, `opens` has "link"), and the pane opens with `{url}` as its target. On the Mac, in a panel
// beside the channel (Navigator.handle); on the iPhone and iPad, in a sheet. Where no node runs it, the
// link opens as it did. Shared with the Mac.

enum ExtensionPanes {
    /// the pane each extension opens on a link, by extension id; kept across launches like the link rules
    nonisolated(unsafe) static var onLink: [String: String] = saved()
    private static let key = "extensionLinkPanes"

    /// A pane that opens by hand, with no target (`opens` has "menu"; shipwright, channel 5179 [5339]):
    /// listed in "What goes here?" beside the app's own kinds.
    struct MenuPane: Codable, Hashable, Identifiable {
        let ext: String
        let pane: String
        let title: String

        var id: String { ext + "/" + pane }
        /// core's own pane (no `ext`) is `{"kind": pane}`
        var spec: PaneLayout.Spec { ext.isEmpty ? PaneLayout.Spec(["kind": .string(pane)]) : .ext(ext, open: pane, target: .object([:])) }
    }

    /// core's panes that open by hand, listed before the extensions' (MB-1007: Traces, where the Trace extension's was)
    static let core = [MenuPane(ext: "", pane: "traces", title: "Traces")]

    /// menu panes the app already lists as its own: the Claude accounts are rota's, and Traces is core's now
    static let listedNatively: Set<String> = ["rota/accounts", "trace/live"]

    /// core's, then the menu panes of the extensions a node runs now, kept across launches
    nonisolated(unsafe) static var menu: [MenuPane] = core + savedMenu()
    private static let menuKey = "extensionMenuPanes"

    /// each pane's format as its manifest gives it, by `ext/pane` (a `video` pane opens with a sealed key and a
    /// signature: Panes/PaneVideo.swift), and the machines whose nodes run each extension now; kept across launches
    private static let formatsKey = "extensionPaneFormats"
    private static let runningKey = "extensionMachines"
    nonisolated(unsafe) static var formats: [String: String] = UserDefaults.standard.dictionary(forKey: formatsKey) as? [String: String] ?? [:]
    nonisolated(unsafe) static var running: [String: [String]] = UserDefaults.standard.dictionary(forKey: runningKey) as? [String: [String]] ?? [:]

    static func format(_ ext: String, _ pane: String) -> PaneFormat? { formats[ext + "/" + pane].flatMap(PaneFormat.init) }

    /// where a pane that names no machine opens when the app has to pick (a video pane's key is sealed to one):
    /// the first machine running the extension, by name
    static func machine(for ext: String) -> String? { running[ext]?.sorted().first }

    static func learn(from list: [BoardV1.Extension]) {
        var out: [String: String] = [:]
        var picks: [MenuPane] = []
        var kinds: [String: String] = [:]
        var on: [String: [String]] = [:]
        for e in list {
            let panes = e.panes ?? []
            for pane in panes { kinds[e.id + "/" + pane.id] = pane.format }
            if let pane = panes.first(where: { $0.opens?.contains("link") ?? false }) { out[e.id] = pane.id }
            let up = (e.nodes ?? []).filter { $0.state == "running" }
            guard !up.isEmpty else { continue }
            on[e.id] = Array(Set(up.compactMap(\.machine))).sorted()
            picks += panes.filter { $0.opens?.contains("menu") ?? false }.map { MenuPane(ext: e.id, pane: $0.id, title: $0.title) }
                .filter { !listedNatively.contains($0.id) }
        }
        if kinds != formats {
            formats = kinds
            UserDefaults.standard.set(kinds, forKey: formatsKey)
        }
        if on != running {
            running = on
            UserDefaults.standard.set(on, forKey: runningKey)
        }
        if out != onLink {
            onLink = out
            UserDefaults.standard.set(out, forKey: key)
        }
        if core + picks != menu {
            menu = core + picks
            UserDefaults.standard.set(try? JSONEncoder().encode(picks), forKey: menuKey)
        }
    }

    private static func saved() -> [String: String] {
        UserDefaults.standard.dictionary(forKey: key) as? [String: String] ?? [:]
    }

    private static func savedMenu() -> [MenuPane] {
        UserDefaults.standard.data(forKey: menuKey).flatMap { try? JSONDecoder().decode([MenuPane].self, from: $0) } ?? []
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
                } else if let seen = model.paneHub?.preview(request) {
                    PaneView(pane: seen)                // as it showed last here, inputs off, while core answers
                } else {
                    MarkLoader().frame(maxWidth: .infinity, maxHeight: .infinity)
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
