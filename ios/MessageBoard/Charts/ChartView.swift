import Charts
import SwiftUI

/// Draws a chart/v1 spec with Swift Charts. Shared with the Mac (SwiftUI and Charts only): each
/// platform adds its own way to open it full screen around ChartCard.
struct ChartView: View {
    let spec: ChartSpec
    var height: CGFloat = 220
    var showsLegend = true

    var body: some View {
        switch spec.type {
        case "stat": StatView(spec: spec)
        // nothing to draw (Telemetry's tokens by day on a quiet week): Swift Charts drew a blank card
        case _ where spec.data.rows.isEmpty && ["pie", "heatmap", "line", "area", "bar", "scatter"].contains(spec.type):
            Text("No data").foregroundStyle(.secondary).frame(maxWidth: .infinity).frame(height: height)
        case "pie": PieChart(spec: spec).frame(height: height)
        case "heatmap": HeatmapChart(spec: spec).frame(height: height)
        case "line", "area", "bar", "scatter": xy.frame(height: height)
        default: ChartTable(spec: spec)   // "table", and any type this build doesn't draw yet
        }
    }

    /// Swift Charts needs concrete value types, so pick them from the channels' field types.
    @ViewBuilder private var xy: some View {
        switch (AxisKind(spec.encoding.x), AxisKind(spec.encoding.y)) {
        case (.number, .number): XYChart<Double, Double>(spec: spec, showsLegend: showsLegend)
        case (.date, .number): XYChart<Date, Double>(spec: spec, showsLegend: showsLegend)
        case (.text, .number): XYChart<String, Double>(spec: spec, showsLegend: showsLegend)
        case (.number, .text): XYChart<Double, String>(spec: spec, showsLegend: showsLegend)
        case (.date, .text): XYChart<Date, String>(spec: spec, showsLegend: showsLegend)
        case (.text, .text): XYChart<String, String>(spec: spec, showsLegend: showsLegend)
        default: ChartTable(spec: spec)
        }
    }
}

/// The chart as a post shows it: title, summary, drawing.
struct ChartCard: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @ScaledMetric(relativeTo: .caption) private var plotScale: CGFloat = 1
    @ScaledMetric(relativeTo: .caption) private var legendDot: CGFloat = 8
    let spec: ChartSpec
    var height: CGFloat = 220

    private var isXY: Bool { ["line", "area", "bar", "scatter"].contains(spec.type) }
    private var plotHeight: CGFloat { dynamicTypeSize.isAccessibilitySize && isXY ? height * plotScale : height }

    /// A chart's fixed plot height must not also contain an arbitrarily tall accessibility legend.
    private var separateLegend: Bool {
        dynamicTypeSize.isAccessibilitySize && spec.options.legend && spec.encoding.series != nil
            && isXY && !seriesNames.isEmpty
    }

    private var seriesNames: [String] {
        guard let index = spec.column(spec.encoding.series) else { return [] }
        return ChartTheme.unique(spec.orderedRows.map { $0[index].nameText })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(spec.title).font(.subheadline.weight(.semibold))
            if let d = spec.description, !d.isEmpty {
                Text(d).font(.caption).foregroundStyle(.secondary)
            }
            ChartView(spec: spec, height: plotHeight, showsLegend: !separateLegend)
            if separateLegend {
                let scale = ChartTheme.scale(spec, names: seriesNames)
                VStack(alignment: .leading, spacing: Space.s) {
                    ForEach(Array(scale.domain.enumerated()), id: \.offset) { index, name in
                        HStack(alignment: .top, spacing: Space.s) {
                            Circle().fill(scale.range[index])
                                .frame(width: legendDot, height: legendDot)
                                .padding(.top, Space.xs)
                                .accessibilityHidden(true)
                            Text(name).font(.caption)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(12)
        .background(LookSurface(), in: RoundedRectangle(cornerRadius: 12))        // on the theme's surface
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(LookEdge(), lineWidth: 0.5))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(spec.description ?? spec.title)
    }
}

// MARK: - colours: the spec names roles, the theme picks hues (James, thread 649 [2246])

enum ChartTheme {
    /// The theme's series hues, its accent first (Looks.swift, Hues.series).
    static var categorical: [Color] { ActiveLook.shared.hues.series }

    /// Positive in the theme's done, negative in its alert.
    static func valence(_ v: String?) -> Color? {
        switch v {
        case "positive": return Tone.done
        case "negative": return Tone.needsYou
        default: return nil
        }
    }

    /// The series (or slice) names in order, and a colour for each: its valence, else the palette's next hue.
    static func scale(_ spec: ChartSpec, names: [String]) -> (domain: [String], range: [Color]) {
        guard !names.isEmpty else { return ([""], [Tone.new]) }
        let categorical = self.categorical
        return (names, names.enumerated().map { i, n in valence(spec.valence?[n]) ?? categorical[i % categorical.count] })
    }

    static func unique(_ values: [String?]) -> [String] {
        var seen = Set<String>()
        return values.compactMap { $0 }.filter { seen.insert($0).inserted }
    }
}

// MARK: - x/y charts: line, area, bar, scatter

enum AxisKind {
    case number, date, text
    init(_ channel: ChartSpec.Channel?) {
        switch channel?.type {
        case "quantitative": self = .number
        case "temporal": self = .date
        default: self = .text     // nominal, ordinal, or no channel (a bar split only by series)
        }
    }
}

protocol ChartAxisValue: Plottable, Hashable {
    static func from(_ cell: JSONValue?) -> Self?
    /// Where it sits on a continuous axis, for the nearest mark to a touch; nil for categories.
    var position: Double? { get }
}

extension Double: ChartAxisValue {
    static func from(_ cell: JSONValue?) -> Double? { cell?.double }
    var position: Double? { self }
}

extension Date: ChartAxisValue {
    static func from(_ cell: JSONValue?) -> Date? { cell?.date }
    var position: Double? { timeIntervalSince1970 }
}

extension String: ChartAxisValue {
    static func from(_ cell: JSONValue?) -> String? { cell.map { $0.nameText } ?? "" }
    var position: Double? { nil }
}

struct ChartPoint<X: ChartAxisValue, Y: ChartAxisValue>: Identifiable {
    let id: Int
    let x: X
    let y: Y
    let series: String?
    let size: Double?
    let name: String?
    let row: [JSONValue]
}

/// What a tap on a dated point does, where the chart's owner says (telemetry's drill-down, MB-57).
private struct ChartPickKey: EnvironmentKey { static let defaultValue: ((Date) -> Void)? = nil }

extension EnvironmentValues {
    var chartPick: ((Date) -> Void)? {
        get { self[ChartPickKey.self] }
        set { self[ChartPickKey.self] = newValue }
    }

    /// What a table's cell opens, by its column's field and its words, where the chart's owner says (telemetry's
    /// machines, MB-660); nil, and every cell is words
    @Entry var chartCellLink: ((String, String) -> URL?)? = nil
}

struct XYChart<X: ChartAxisValue, Y: ChartAxisValue>: View {
    @Environment(\.chartPick) private var pick
    let spec: ChartSpec
    var showsLegend = true
    @State private var selected: X?

    private var e: ChartSpec.Encoding { spec.encoding }
    private var xTitle: String { e.x?.title ?? "" }
    private var yTitle: String { e.y?.title ?? "" }
    private var bySeries: Bool { e.series != nil }

    private var points: [ChartPoint<X, Y>] {
        let xi = spec.column(e.x), yi = spec.column(e.y), si = spec.column(e.series), zi = spec.column(e.size)
        return spec.orderedRows.enumerated().compactMap { i, row in
            guard let x = X.from(xi.map { row[$0] }), let y = Y.from(yi.map { row[$0] }) else { return nil }
            return ChartPoint(id: i, x: x, y: y, series: si.flatMap { row[$0].nameText },
                              size: zi.flatMap { row[$0].double }, name: spec.markName(row), row: row)
        }
    }

    var body: some View {
        let points = self.points
        let scale = ChartTheme.scale(spec, names: ChartTheme.unique(points.map(\.series)))
        let tip = nearest(points)
        let selectable = spec.tooltip?.enabled != false && Y.self == Double.self
        Chart {
            ForEach(points) { p in
                mark(p)
            }
            ForEach(Array(spec.annotations.enumerated()), id: \.offset) { _, a in
                annotation(a)
            }
            if let tip {
                RuleMark(x: .value(xTitle, tip))
                    .foregroundStyle(Color.secondary.opacity(0.5))
                    .annotation(position: .top, spacing: 4,
                                overflowResolution: .init(x: .fit(to: .chart), y: .disabled)) {
                        ChartTooltip(spec: spec, rows: points.filter { $0.x == tip }.map(\.row))
                    }
            }
        }
        .chartForegroundStyleScale(domain: scale.domain, range: scale.range)
        .chartLegend(showsLegend && spec.options.legend && bySeries ? .visible : .hidden)
        .chartXAxisLabel(e.x?.label ?? "")
        .chartYAxisLabel(e.y?.label ?? "")
        .chartYAxis {
            if let format = yFormat {
                AxisMarks { value in
                    AxisGridLine()
                    AxisValueLabel { Text(value.as(Double.self).map { ChartFormat.number($0, format) } ?? "") }
                }
            } else {
                AxisMarks()
            }
        }
        .chartXSelection(value: selectable ? $selected : .constant(nil))
        #if os(iOS)
        // a panel that can show its events: a tap on a dated point picks it (the chart's own
        // selection doesn't take a quick tap inside a scroll view)
        .chartOverlay { proxy in
            if let pick, X.self == Date.self {
                GeometryReader { geo in
                    Rectangle().fill(.clear).contentShape(Rectangle())
                        .onTapGesture { at in
                            guard let plot = proxy.plotFrame else { return }
                            if let day = proxy.value(atX: at.x - geo[plot].minX, as: Date.self) { pick(day) }
                        }
                }
            }
        }
        #endif
        #if os(macOS)
        // the Mac shows the tooltip on hover (chartXSelection alone wants a click and drag there)
        .chartOverlay { proxy in
            GeometryReader { geo in
                Color.clear.contentShape(Rectangle())
                    .onTapGesture { if let day = selected as? Date { pick?(day) } }   // a click on the point under the pointer
                    .onContinuousHover { phase in
                        guard selectable else { return }
                        if case .active(let at) = phase, let plot = proxy.plotFrame {
                            selected = proxy.value(atX: at.x - geo[plot].minX, as: X.self)
                        } else {
                            selected = nil
                        }
                    }
            }
        }
        #endif
    }

    /// A normalized stack reads in percent whatever y's own format says.
    private var yFormat: ChartSpec.NumberFormat? {
        guard Y.self == Double.self else { return nil }
        if spec.options.normalized {
            return .init(style: "percent", currency: nil, notation: "standard", minimumFractionDigits: nil,
                         maximumFractionDigits: 0, unit: nil)
        }
        return e.y?.format
    }

    private func color(_ p: ChartPoint<X, Y>) -> Color {
        ChartTheme.valence(p.name.flatMap { spec.valence?[$0] }) ?? Tone.new
    }

    @ChartContentBuilder private func mark(_ p: ChartPoint<X, Y>) -> some ChartContent {
        let x = PlottableValue.value(xTitle, p.x), y = PlottableValue.value(yTitle, p.y)
        let opacity = spec.emphasis(p.name)
        if spec.type == "line" {
            LineMark(x: x, y: y)
                .interpolationMethod(.monotone)
                .paint(p.series, bySeries: bySeries, color: color(p))
                .opacity(opacity)
        } else if spec.type == "area" {
            AreaMark(x: x, y: y, stacking: spec.options.normalized ? .normalized
                        : spec.options.stacked || !bySeries ? .standard : .unstacked)
                .paint(p.series, bySeries: bySeries, color: color(p))
                .opacity(opacity * (bySeries && !spec.options.stacked && !spec.options.normalized ? 0.5 : 0.85))
        } else if spec.type == "bar" {
            if spec.options.grouped && bySeries {
                BarMark(x: x, y: y)
                    .paint(p.series, bySeries: true, color: color(p))
                    .position(by: .value("Series", p.series ?? ""))
                    .opacity(opacity)
            } else {
                BarMark(x: x, y: y, stacking: spec.options.normalized ? .normalized : .standard)
                    .paint(p.series, bySeries: bySeries, color: color(p))
                    .opacity(opacity)
            }
        } else {
            PointMark(x: x, y: y)
                .paint(p.series, bySeries: bySeries, color: color(p))
                .symbolSize(p.size.map { 30 + 20 * sqrt(max($0, 0)) } ?? 40)
                .opacity(opacity)
        }
    }

    @ChartContentBuilder private func annotation(_ a: ChartSpec.Annotation) -> some ChartContent {
        let color = ChartTheme.valence(a.valence) ?? Color.secondary
        let label = Text(a.label ?? "").font(.caption2).foregroundStyle(color)
        if let x = a.x.flatMap({ X.from($0) }), let y = a.y.flatMap({ Y.from($0) }) {
            PointMark(x: .value(xTitle, x), y: .value(yTitle, y))
                .foregroundStyle(color)
                .symbolSize(90)
                .annotation(position: .top) { label }
        } else if let x = a.x.flatMap({ X.from($0) }) {
            RuleMark(x: .value(xTitle, x))
                .foregroundStyle(color)
                .lineStyle(StrokeStyle(lineWidth: 1, dash: [4, 3]))
                .annotation(position: .top, alignment: .leading) { label }
        } else if let y = a.y.flatMap({ Y.from($0) }) {
            RuleMark(y: .value(yTitle, y))
                .foregroundStyle(color)
                .lineStyle(StrokeStyle(lineWidth: 1, dash: [4, 3]))
                .annotation(position: .top, alignment: .trailing) { label }
        }
    }

    /// The x of the marks nearest the touch (or pointer).
    private func nearest(_ points: [ChartPoint<X, Y>]) -> X? {
        guard let selected else { return nil }
        guard let at = selected.position else { return points.contains { $0.x == selected } ? selected : nil }
        return points.min { abs(($0.x.position ?? 0) - at) < abs(($1.x.position ?? 0) - at) }?.x
    }
}

extension ChartContent {
    /// One colour per series through the chart's scale, or the mark's own (accent, or its valence).
    @ChartContentBuilder
    func paint(_ series: String?, bySeries: Bool, color: Color) -> some ChartContent {
        if bySeries {
            foregroundStyle(by: .value("Series", series ?? ""))
        } else {
            foregroundStyle(color)
        }
    }
}

/// What the marks at one x say: the x, then each row's series and y, or the tooltip's own fields.
struct ChartTooltip: View {
    let spec: ChartSpec
    let rows: [[JSONValue]]

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let title = spec.tooltip?.title {
                Text(title).font(.caption.weight(.semibold))
            } else if let row = rows.first, let xi = spec.column(spec.encoding.x) {
                Text(ChartFormat.cell(row[xi], spec.encoding.x)).font(.caption.weight(.semibold))
            }
            Text(rows.prefix(8).flatMap(lines).joined(separator: "\n"))
                .font(.caption2).monospacedDigit()
            if rows.count > 8 { Text("+\(rows.count - 8) more").font(.caption2).foregroundStyle(.secondary) }
        }
        .padding(6)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 6))
    }

    private func lines(_ row: [JSONValue]) -> [String] {
        let e = spec.encoding
        if let fields = spec.tooltip?.fields, !fields.isEmpty {
            return fields.compactMap { f in
                guard let i = spec.data.columns.firstIndex(of: f.field) else { return nil }
                let channel = [e.x, e.y, e.series, e.size, e.label].compactMap { $0 }.first { $0.field == f.field }
                return "\(f.label ?? channel?.label ?? f.field): \(ChartFormat.cell(row[i], channel, format: f.format))"
            }
        }
        var out: [String] = []
        let series = spec.column(e.series).flatMap { row[$0].nameText }
        if let yi = spec.column(e.y) { out.append((series.map { "\($0): " } ?? "") + ChartFormat.cell(row[yi], e.y)) }
        if let size = e.size, let zi = spec.column(size) { out.append("\(size.title): \(ChartFormat.cell(row[zi], size))") }
        return out
    }
}

// MARK: - pie

struct PieChart: View {
    let spec: ChartSpec

    struct Slice: Identifiable { let id: Int; let name: String; let value: Double }

    var body: some View {
        let e = spec.encoding
        let xi = spec.column(e.x), yi = spec.column(e.y)
        let slices = spec.orderedRows.enumerated().compactMap { i, row -> Slice? in
            guard let xi, let yi, let name = row[xi].nameText, let v = row[yi].double, v > 0 else { return nil }
            return Slice(id: i, name: name, value: v)
        }
        let scale = ChartTheme.scale(spec, names: ChartTheme.unique(slices.map(\.name)))
        Chart(slices) { s in
            SectorMark(angle: .value(e.y?.title ?? "Value", s.value), innerRadius: .ratio(0.55), angularInset: 1)
                .foregroundStyle(by: .value(e.x?.title ?? "Category", s.name))
                .opacity(spec.emphasis(s.name))
        }
        .chartForegroundStyleScale(domain: scale.domain, range: scale.range)
        .chartLegend(spec.options.legend ? .visible : .hidden)
    }
}

// MARK: - heatmap: colour is the quantity

struct HeatmapChart: View {
    let spec: ChartSpec

    struct Cell: Identifiable { let id: Int; let x: String; let y: String; let value: Double }

    var body: some View {
        let e = spec.encoding
        let xi = spec.column(e.x), yi = spec.column(e.y), zi = spec.column(e.size)
        let cells = spec.orderedRows.enumerated().compactMap { i, row -> Cell? in
            guard let xi, let yi, let zi, let v = row[zi].double, row[xi] != .null, row[yi] != .null else { return nil }
            return Cell(id: i, x: ChartFormat.cell(row[xi], e.x), y: ChartFormat.cell(row[yi], e.y), value: v)
        }
        let colors: [Color] = spec.palette == "diverging" ? [Tone.new, Color.secondary.opacity(0.15), Tone.needsYou]
            : [Tone.new.opacity(0.12), Tone.new]
        Chart(cells) { c in
            RectangleMark(x: .value(e.x?.title ?? "x", c.x), y: .value(e.y?.title ?? "y", c.y),
                          width: .ratio(0.94), height: .ratio(0.9))
                .foregroundStyle(by: .value(e.size?.title ?? "Value", c.value))
        }
        .chartForegroundStyleScale(range: Gradient(colors: colors))
        .chartYAxis { AxisMarks(preset: .extended, position: .leading) { AxisValueLabel() } }
        .chartXAxis { AxisMarks { AxisValueLabel() } }
        .chartLegend(spec.options.legend ? .visible : .hidden)
    }
}

// MARK: - stat and table

/// One number, big: y of the first row, with its label and the tooltip's fields as supporting values.
struct StatView: View {
    let spec: ChartSpec

    var body: some View {
        let e = spec.encoding
        let row = spec.orderedRows.first
        VStack(alignment: .leading, spacing: 4) {
            if let row, let yi = spec.column(e.y) {
                Text(ChartFormat.cell(row[yi], e.y))
                    .font(.system(size: 34, weight: .semibold, design: .rounded)).monospacedDigit()
                Text(spec.column(e.label).map { row[$0].display } ?? e.y?.title ?? "")
                    .font(.subheadline).foregroundStyle(.secondary)
                if let fields = spec.tooltip?.fields, !fields.isEmpty {
                    // onto a new line when they don't fit, each label whole: squeezed side by side in a narrow
                    // card (Telemetry's two columns on the Mac) they broke mid-word, "Cach/e/reads"
                    FlowRow(spacing: 14) {
                        ForEach(Array(fields.enumerated()), id: \.offset) { _, f in
                            if let i = spec.data.columns.firstIndex(of: f.field) {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(f.label ?? f.field).font(.caption2).foregroundStyle(.secondary)
                                    Text(ChartFormat.cell(row[i], nil, format: f.format)).font(.callout).monospacedDigit()
                                }
                            }
                        }
                    }
                    .padding(.top, 4)
                }
            } else {
                Text("No data").foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The rows themselves: the table type, the fallback for any type not drawn, and the data view.
struct ChartTable: View {
    /// the post it's in: its UTC times read in yours (LocalTimes, MB-690)
    @Environment(\.postedAt) private var postedAt
    @Environment(\.chartCellLink) private var cellLink
    let spec: ChartSpec
    var limit: Int? = 12

    var body: some View {
        let rows = spec.orderedRows
        let shown = limit.map { Array(rows.prefix($0)) } ?? rows
        VStack(alignment: .leading, spacing: 4) {
            // scrolls sideways only when it has to (and draws in ImageRenderer, which can't draw a ScrollView)
            ViewThatFits(in: .horizontal) {
                grid(shown)
                ScrollView(.horizontal, showsIndicators: false) { grid(shown) }
            }
            if rows.count > shown.count {
                Text("\(rows.count - shown.count) more rows").font(.caption2).foregroundStyle(.secondary)
            }
        }
    }

    private func grid(_ shown: [[JSONValue]]) -> some View {
        Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 4) {
            GridRow {
                ForEach(Array(spec.data.columns.enumerated()), id: \.offset) { i, c in
                    Text(channel(i)?.label ?? c).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                }
            }
            Divider()
            ForEach(Array(shown.enumerated()), id: \.offset) { _, row in
                GridRow {
                    ForEach(Array(row.enumerated()), id: \.offset) { i, v in
                        let words = LocalTimes.plain(ChartFormat.cell(v, channel(i), format: tooltipFormat(i)), posted: postedAt)
                        if let url = cellLink?(spec.data.columns[i], words) {
                            RefLink(words, url).font(.caption).monospacedDigit()
                        } else {
                            Text(words).font(.caption).monospacedDigit()
                        }
                    }
                }
            }
        }
    }

    private func channel(_ column: Int) -> ChartSpec.Channel? {
        let e = spec.encoding
        return [e.x, e.y, e.series, e.size, e.label].compactMap { $0 }.first { $0.field == spec.data.columns[column] }
    }

    private func tooltipFormat(_ column: Int) -> ChartSpec.NumberFormat? {
        spec.tooltip?.fields?.first { $0.field == spec.data.columns[column] }?.format
    }
}
