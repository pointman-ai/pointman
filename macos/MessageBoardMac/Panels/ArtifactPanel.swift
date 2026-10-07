import SwiftUI

/// An artifact in a panel (James, thread 649 [4107]): an HTML page an agent shared, like a Spacesheep
/// write-up, live and scrolling on its own. It follows the newest version: checked every 30 s and
/// when the window comes forward, it reloads when there's a new one. ↗ opens it in the browser.
struct ArtifactPanel: View {
    @Environment(AppModel.self) private var model
    @Environment(\.controlActiveState) private var active
    let asset: Int
    @State private var version: Version?
    @State private var failure: String?

    var body: some View {
        Group {
            if let page = version?.pageUrl, let api = model.api {
                WebPage(url: api.url(page))
                    .id(version?.id)                          // a new version loads afresh
                    .overlay(alignment: .topTrailing) {
                        Button { NSWorkspace.shared.open(api.url(page)) } label: { Image(systemName: "arrow.up.right.square") }
                            .buttonStyle(.plain).hoverTarget()
                            .padding(Space.s)
                            .help("Open in the browser")
                    }
            } else if let failure {
                ContentUnavailableView("Couldn't open it", systemImage: "doc.richtext", description: Text(failure))
            } else if version != nil {
                // not a page: the file as its own pane draws it
                AssetDetailView(assetId: asset)
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(30))
            }
        }
        .onChange(of: active) { _, now in if now == .key { Task { await load() } } }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let a = try await api.asset(asset)
            if a.latest?.id != version?.id { version = a.latest }
            failure = nil
        } catch {
            if version == nil { failure = error.localizedDescription }
        }
    }
}
