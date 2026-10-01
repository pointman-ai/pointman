import SwiftUI

/// The telemetry board: what the agents used (tokens, working time, woken runs), who wrote to whom,
/// and each machine's CPU, memory, GPU and temperature. The board keeps the layout (which panels,
/// how big, in what order: GET /api/telemetry, changed with PUT /api/telemetry/layout or the
/// telemetry_layout MCP tool) and turns each panel into a chart spec, so this is the same chart
/// cards a posted chart draws. Shared with the Mac.
struct TelemetryView: View {
    @Environment(AppModel.self) private var model
    @State private var days = 7
    @State private var panels: [TelemetryPanel] = []
    @State private var error: String?
    @State private var loading = false
    @State private var width: CGFloat = 0

    /// A grid of 4 columns, or 2 when narrow (a phone, the Mac's middle column): a small panel
    /// takes one, medium half the row, full all of it.
    private var columns: Int { width < 560 ? 2 : 4 }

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
                Grid(horizontalSpacing: 12, verticalSpacing: 12) {
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                        GridRow(alignment: .top) {
                            ForEach(row, id: \.panel) { p in
                                ChartCard(spec: p.spec, height: height(p))
                                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                                    .gridCellColumns(span(p))
                            }
                            let left = columns - row.reduce(0) { $0 + span($1) }
                            if left > 0 { Color.clear.frame(height: 0).gridCellColumns(left) }
                        }
                    }
                }
            }
            .padding()
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        }
        .navigationTitle("Telemetry")
        .overlay { if loading && panels.isEmpty { ProgressView() } }
        .refreshable { await load() }
        .task(id: days) { await load() }
    }

    private func span(_ p: TelemetryPanel) -> Int {
        switch p.size {
        case "small": 1
        case "medium": 2
        default: columns
        }
    }

    /// Panels in rows that fill the grid, in the board's order.
    private var rows: [[TelemetryPanel]] {
        var out: [[TelemetryPanel]] = [], row: [TelemetryPanel] = [], used = 0
        for p in panels {
            let s = span(p)
            if used + s > columns, !row.isEmpty {
                out.append(row)
                row = []
                used = 0
            }
            row.append(p)
            used += s
        }
        if !row.isEmpty { out.append(row) }
        return out
    }

    /// A ranking (one bar per agent or model) or a table gets room for each row.
    private func height(_ p: TelemetryPanel) -> CGFloat {
        let spec = p.spec
        if spec.type == "stat" { return 90 }
        if spec.type == "table" { return CGFloat(max(2, spec.data.rows.count)) * 28 + 40 }
        guard spec.type == "bar", spec.encoding.y?.type == "nominal" else { return 200 }
        return CGFloat(max(3, spec.data.rows.count)) * 26 + 36
    }

    private func load() async {
        guard let api = model.api else { return }
        loading = true
        defer { loading = false }
        do {
            panels = try await api.telemetry(days: days)
            error = nil
        } catch {
            // a board from before the telemetry layout: its usage charts, stat cards first
            if let charts = try? await api.usageCharts(days: days) {
                panels = charts.enumerated().map { i, spec in
                    TelemetryPanel(panel: "\(i)", size: spec.type == "stat" ? "small" : "full", spec: spec)
                }
                self.error = nil
            } else {
                self.error = "Couldn't load telemetry: \(error.localizedDescription)"
            }
        }
    }
}

/// One panel of the board: which it is, how big, and what to draw.
struct TelemetryPanel: Decodable {
    let panel: String
    let size: String           // small, medium, full
    let spec: ChartSpec
}
