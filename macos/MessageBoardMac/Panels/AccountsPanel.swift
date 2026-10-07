import SwiftUI

/// The Claude accounts in a panel: rota's panel from the telemetry board (`rota/accounts@<machine>`,
/// MB-276), its chart as core draws it, fetched again every minute and when the window comes forward.
/// Any extension's board panel can show here: `source` names it, nil takes rota's first.
struct AccountsPanel: View {
    @Environment(AppModel.self) private var model
    @Environment(\.controlActiveState) private var active
    let source: String?
    @State private var panel: TelemetryPanel?
    @State private var failure: String?
    @State private var loaded = false

    var body: some View {
        ScrollView {
            if let panel {
                ChartCard(spec: panel.spec, height: 260).padding(Space.m)
            } else if loaded {
                ContentUnavailableView("No accounts to show", systemImage: "gauge.with.dots.needle.50percent",
                                       description: Text(failure ?? "rota's panel shows here once a machine runs rota."))
                    .padding(.top, 60)
            }
        }
        .overlay { if !loaded { ProgressView() } }
        .task {
            while !Task.isCancelled {
                await load()
                try? await Task.sleep(for: .seconds(60))
            }
        }
        .onChange(of: active) { _, now in if now == .key { Task { await load() } } }
    }

    private func load() async {
        guard let api = model.api else { return }
        do {
            let board = try await api.telemetry(days: 7)
            panel = board.panels.first { Self.matches($0.panel, source) }
            if panel == nil, let option = board.available.first(where: { Self.matches($0.panel, source) }) {
                // not on the board yet: there's nothing drawn for it until it's added there
                failure = "\(option.title) isn't on the telemetry board yet: add it there (Add Panel) to draw it here."
            }
        } catch {
            failure = "Couldn't load it: \(error.localizedDescription)"
        }
        loaded = true
    }

    private static func matches(_ id: String, _ source: String?) -> Bool {
        if let source { return id == source }
        return id.hasPrefix("rota/accounts")
    }
}
