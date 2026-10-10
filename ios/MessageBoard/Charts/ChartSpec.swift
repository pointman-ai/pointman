import Foundation

/// A chart post's spec (chart/v1), as the server stores it in `meta["chart"]` with every field filled
/// in (src/messageboard/server/charts.py). It says what the chart means; ChartView decides how it looks.
/// Shared with the Mac: Foundation only.
struct ChartSpec: Codable, Hashable {
    let type: String
    let title: String
    let description: String?
    let data: Rows
    let encoding: Encoding
    let tooltip: Tooltip?
    let palette: String
    let options: Options
    let focus: Focus?
    let valence: [String: String]?
    let annotations: [Annotation]

    struct Rows: Codable, Hashable {
        let columns: [String]
        let rows: [[JSONValue]]

        /// Every row has a value per column, as core checks a posted chart's (RAGGED_ROWS): a pane's or an
        /// extension's chart isn't checked on the way, and drawing a short row read past its end (iobugs).
        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            columns = try c.decode([String].self, forKey: .columns)
            rows = try c.decode([[JSONValue]].self, forKey: .rows)
            if let i = rows.firstIndex(where: { $0.count != columns.count }) {
                throw DecodingError.dataCorruptedError(forKey: .rows, in: c,
                    debugDescription: "row \(i) has \(rows[i].count) values but data.columns declares \(columns.count)")
            }
        }
    }

    struct Channel: Codable, Hashable {
        let field: String
        let type: String            // temporal, quantitative, nominal, ordinal
        let label: String?
        let format: NumberFormat?
        let timeUnit: String?
        enum CodingKeys: String, CodingKey { case field, type, label, format, timeUnit = "time_unit" }

        var title: String { label ?? field }
        var isQuantitative: Bool { type == "quantitative" }
        var isTemporal: Bool { type == "temporal" }
    }

    struct Encoding: Codable, Hashable {
        let x: Channel?
        let y: Channel?
        let series: Channel?
        let size: Channel?
        let label: Channel?
    }

    struct NumberFormat: Codable, Hashable {
        let style: String           // decimal, currency, percent
        let currency: String?
        let notation: String        // standard, compact, scientific
        let minimumFractionDigits: Int?
        let maximumFractionDigits: Int?
        let unit: String?
        enum CodingKeys: String, CodingKey {
            case style, currency, notation, unit
            case minimumFractionDigits = "minimum_fraction_digits", maximumFractionDigits = "maximum_fraction_digits"
        }
    }

    struct Tooltip: Codable, Hashable {
        let enabled: Bool
        let mode: String?           // point, shared
        let fields: [TooltipField]?
        let title: String?
    }

    struct TooltipField: Codable, Hashable {
        let field: String
        let label: String?
        let format: NumberFormat?
    }

    struct Options: Codable, Hashable {
        let stacked: Bool
        let normalized: Bool
        let grouped: Bool
        let legend: Bool
        let sortedBy: String?
        let sortDirection: String
        enum CodingKeys: String, CodingKey {
            case stacked, normalized, grouped, legend, sortedBy = "sorted_by", sortDirection = "sort_direction"
        }
    }

    struct Annotation: Codable, Hashable {
        let label: String?
        let x: JSONValue?
        let y: JSONValue?
        let series: String?
        let valence: String?
    }

    /// One mark or several.
    enum Focus: Codable, Hashable {
        case names([String])
        init(from decoder: Decoder) throws {
            let c = try decoder.singleValueContainer()
            if let one = try? c.decode(String.self) { self = .names([one]) } else { self = .names(try c.decode([String].self)) }
        }
        func encode(to encoder: Encoder) throws {
            var c = encoder.singleValueContainer()
            if case .names(let names) = self { try c.encode(names) }
        }
        var names: [String] { if case .names(let n) = self { return n }; return [] }
    }

    // MARK: reading rows

    func column(_ channel: Channel?) -> Int? {
        channel.flatMap { data.columns.firstIndex(of: $0.field) }
    }

    /// Rows in the order the marks are drawn: as given, or by options.sorted_by.
    var orderedRows: [[JSONValue]] {
        guard let key = options.sortedBy, let i = data.columns.firstIndex(of: key) else { return data.rows }
        let asc = data.rows.sorted { ChartSpec.less($0[i], $1[i]) }
        return options.sortDirection == "desc" ? asc.reversed() : asc
    }

    private static func less(_ a: JSONValue, _ b: JSONValue) -> Bool {
        switch (a, b) {
        case (.number(let l), .number(let r)): return l < r
        case (.null, _): return false
        case (_, .null): return true
        default: return a.display < b.display
        }
    }

    /// The name focus and valence use for a row's mark: its series value, else its x value.
    func markName(_ row: [JSONValue]) -> String? {
        guard let i = column(encoding.series ?? encoding.x) else { return nil }
        return row[i].nameText
    }

    var focused: Set<String> { Set(focus?.names ?? []) }

    /// How much a mark stands out: everything is itself until something is in focus.
    func emphasis(_ name: String?) -> Double {
        focused.isEmpty || name.map(focused.contains) == true ? 1 : 0.3
    }
}

extension JSONValue {
    /// A cell as a mark name: numbers the way the server writes them in focus ("2024", "1.5").
    var nameText: String? {
        switch self {
        case .null: return nil
        case .number(let n): return n == n.rounded() && abs(n) < 1e15 ? String(Int(n)) : String(n)
        default: return display
        }
    }

    /// A temporal cell: an ISO 8601 date or date-time, or an epoch number (seconds, or milliseconds
    /// when it's that large).
    var date: Date? {
        switch self {
        case .number(let n): return Date(timeIntervalSince1970: abs(n) > 1e11 ? n / 1000 : n)
        case .string(let s): return ChartDates.parse(s)
        default: return nil
        }
    }
}

enum ChartDates {
    private static let full: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter(); f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]; return f
    }()
    private static let plain = ISO8601DateFormatter()
    private static let day: DateFormatter = {
        let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX"); f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = "yyyy-MM-dd"; return f
    }()
    private static let local: DateFormatter = {
        let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX"); f.timeZone = TimeZone(identifier: "UTC")
        f.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"; return f
    }()

    static func parse(_ s: String) -> Date? {
        full.date(from: s) ?? plain.date(from: s) ?? local.date(from: s) ?? day.date(from: String(s.prefix(10)))
    }
}

// MARK: - numbers, the way the spec says they mean

enum ChartFormat {
    static func number(_ value: Double, _ format: ChartSpec.NumberFormat?) -> String {
        guard let f = format else { return compactDefault(value) }
        let minDigits = f.minimumFractionDigits ?? 0
        let maxDigits = max(minDigits, f.maximumFractionDigits ?? (f.style == "percent" ? 1 : 2))
        let precision = NumberFormatStyleConfiguration.Precision.fractionLength(minDigits...maxDigits)
        let text: String
        switch f.style {
        case "currency":
            let style = FloatingPointFormatStyle<Double>.Currency(code: f.currency ?? "USD").precision(precision)
            text = f.notation == "compact" ? value.formatted(style.notation(.compactName))
                : f.notation == "scientific" ? value.formatted(style.notation(.scientific)) : value.formatted(style)
        case "percent":
            let style = FloatingPointFormatStyle<Double>.Percent().precision(precision)
            text = f.notation == "compact" ? value.formatted(style.notation(.compactName)) : value.formatted(style)
        default:
            let style = FloatingPointFormatStyle<Double>().precision(precision)
            text = f.notation == "compact" ? value.formatted(style.notation(.compactName))
                : f.notation == "scientific" ? value.formatted(style.notation(.scientific)) : value.formatted(style)
        }
        return f.unit.map { "\(text) \($0)" } ?? text
    }

    private static func compactDefault(_ value: Double) -> String {
        abs(value) >= 10_000 ? value.formatted(.number.notation(.compactName).precision(.significantDigits(1...3)))
            : value.formatted(.number.precision(.significantDigits(1...4)))
    }

    static func date(_ date: Date, unit: String?) -> String {
        switch unit {
        case "year": return date.formatted(.dateTime.year())
        case "quarter": return date.formatted(.dateTime.year().quarter())
        case "month": return date.formatted(.dateTime.year().month(.wide))
        case "week", "day": return date.formatted(.dateTime.year().month(.abbreviated).day())
        case "hour", "minute": return date.formatted(.dateTime.month(.abbreviated).day().hour().minute())
        case "second": return date.formatted(.dateTime.hour().minute().second())
        default: return date.formatted(date: .abbreviated, time: .shortened)
        }
    }

    /// A cell as the reader sees it, in its channel's format.
    static func cell(_ value: JSONValue, _ channel: ChartSpec.Channel?, format: ChartSpec.NumberFormat? = nil) -> String {
        if value == .null { return "–" }
        if channel?.isTemporal == true, let d = value.date { return date(d, unit: channel?.timeUnit) }
        if let n = value.double { return number(n, format ?? channel?.format) }
        return value.display
    }
}

// MARK: - a chart post

extension Message {
    /// The chart this post carries (kind "chart"), decoded once per change of its data.
    @MainActor var chart: ChartSpec? {
        guard kind == "chart", !deleted, let raw = meta["chart"] else { return nil }
        if let hit = ChartCache.specs[id], hit.raw == raw { return hit.spec }
        guard let data = try? JSONEncoder().encode(raw),
              let spec = try? JSONDecoder().decode(ChartSpec.self, from: data) else { return nil }
        ChartCache.specs[id] = (raw, spec)
        return spec
    }

    /// The caption to show above a chart: nothing when it's only the chart's title.
    @MainActor var chartCaption: String? {
        guard let spec = chart else { return nil }
        let text = body.trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty || text == spec.title ? nil : text
    }
}

@MainActor enum ChartCache {
    static var specs: [Int: (raw: JSONValue, spec: ChartSpec)] = [:]
}
