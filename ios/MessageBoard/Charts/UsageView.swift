import SwiftUI

/// The usage dashboard: what the board's agents used (tokens, working time, woken runs) and who
/// wrote to whom. The board turns its numbers into chart specs (GET /api/usage), so this is the
/// same chart cards a posted chart draws. Shared with the Mac.
struct UsageView: View {
    @Environment(AppModel.self) private var model
    @State private var days = 7
    @State private var charts: [ChartSpec] = []
    @State private var error: String?
    @State private var loading = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Picker("Period", selection: $days) {
                    Text("Today").tag(1)
                    Text("7 days").tag(7)
                    Text("30 days").tag(30)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                if let error {
                    Text(error).font(.callout).foregroundStyle(.secondary)
                }
                let stats = charts.filter { $0.type == "stat" }
                if !stats.isEmpty {
                    LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12)], spacing: 12) {
                        ForEach(Array(stats.enumerated()), id: \.offset) { _, spec in
                            ChartCard(spec: spec).frame(maxHeight: .infinity, alignment: .top)
                        }
                    }
                }
                ForEach(Array(charts.filter { $0.type != "stat" }.enumerated()), id: \.offset) { _, spec in
                    ChartCard(spec: spec, height: height(spec))
                }
            }
            .padding()
        }
        .navigationTitle("Usage")
        .overlay { if loading && charts.isEmpty { ProgressView() } }
        .refreshable { await load() }
        .task(id: days) { await load() }
    }

    /// A ranking (one bar per agent or model) gets room for each bar.
    private func height(_ spec: ChartSpec) -> CGFloat {
        guard spec.type == "bar", spec.encoding.y?.type == "nominal" else { return 200 }
        return CGFloat(max(3, spec.data.rows.count)) * 26 + 36
    }

    private func load() async {
        guard let api = model.api else { return }
        loading = true
        defer { loading = false }
        do {
            charts = try await api.usageCharts(days: days)
            error = nil
        } catch {
            self.error = "Couldn't load usage: \(error.localizedDescription)"
        }
    }
}
