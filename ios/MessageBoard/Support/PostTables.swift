import SwiftUI

// Markdown tables in posts, drawn as tables: a bold header on a light strip, a line between rows,
// columns as wide as their cells. When that's wider than the post, the widest columns wrap first,
// never narrower than their longest word; if even that doesn't fit (many columns, or the largest
// text sizes), each row stacks: its first cell in bold, then "Header: value" lines. Shared with
// the Mac (SwiftUI only). Fenced code (``` or ~~~) is cut out the same way, and drawn as code
// (PostCode, in PostBody.swift).

/// A GitHub-style table: `| a | b |`, then `|---|:--:|`, then its rows.
struct MarkdownTable: Hashable {
    enum Align: Hashable { case leading, center, trailing }

    var header: [String]
    var align: [Align]
    var rows: [[String]]
}

extension MarkdownTable {
    /// Its rows (0 is the header) and columns, all of them unless said, as rows of tab-separated
    /// cells: what a spreadsheet copies, and pastes back into cells. Each cell as it reads, on one line.
    @MainActor func tsv(rows: ClosedRange<Int>? = nil, columns: ClosedRange<Int>? = nil) -> String {
        let all = [header] + self.rows
        let rows = rows ?? 0...(all.count - 1), columns = columns ?? 0...max(header.count - 1, 0)
        return rows.clamped(to: 0...(all.count - 1)).map { r in
            columns.map { c in
                c < all[r].count ? String(TableMemo.cell(all[r][c], me: nil).characters)
                    .replacingOccurrences(of: "\t", with: " ").replacingOccurrences(of: "\n", with: " ") : ""
            }.joined(separator: "\t")
        }.joined(separator: "\n")
    }
}

/// The cells a drag across a table picks, on the Mac (TablePicks; James, thread 649 [10049]: "I can't
/// highlight multiple cells and rows in tables"): every one between the two corners, as a spreadsheet
/// picks them. Where each cell is comes from the table's layout as it places them.
@Observable
final class TableCells {
    /// a cell's place: row 0 is the header
    struct Cell: Hashable {
        var row: Int
        var column: Int
    }

    struct Pick: Equatable {
        var from: Cell
        var to: Cell
        var rows: ClosedRange<Int> { min(from.row, to.row)...max(from.row, to.row) }
        var columns: ClosedRange<Int> { min(from.column, to.column)...max(from.column, to.column) }
    }

    var picked: Pick?
    /// where each cell is in the table, as its layout last placed it: not watched (it's kept during layout)
    @ObservationIgnored var frames: [Cell: CGRect] = [:]

    func isPicked(_ cell: Cell) -> Bool {
        guard let picked else { return false }
        return picked.rows.contains(cell.row) && picked.columns.contains(cell.column)
    }

    /// The cell at a point in the table, or (past its edge) the nearest.
    func cell(near point: CGPoint) -> Cell? {
        func away(_ r: CGRect) -> CGFloat {
            hypot(max(r.minX - point.x, 0, point.x - r.maxX), max(r.minY - point.y, 0, point.y - r.maxY))
        }
        return frames.min { away($0.value) < away($1.value) }?.key
    }

    /// Every cell, header to last row.
    func pickAll() {
        guard let rows = frames.keys.map(\.row).max(), let columns = frames.keys.map(\.column).max() else { return }
        picked = Pick(from: Cell(row: 0, column: 0), to: Cell(row: rows, column: columns))
    }
}

/// A fenced code block: its lines as written, and the language its fence names (```swift).
struct CodeBlock: Equatable {
    var language: String? = nil
    var lines: [String]
}

/// A post's text, cut where tables and code blocks start and end.
enum PostSegment: Equatable {
    case text(String)
    case table(MarkdownTable)
    case code(CodeBlock)
}

enum PostSegments {
    /// A post's tables: its menu's Copy Table (the phone's text copies whole; on the Mac, a table at once).
    static func tables(_ body: String) -> [MarkdownTable] {
        split(body).compactMap { if case .table(let table) = $0 { table } else { nil } }
    }

    /// Tables as rows of tab-separated cells, a blank line between them.
    @MainActor static func tsv(_ tables: [MarkdownTable]) -> String { tables.map { $0.tsv() }.joined(separator: "\n\n") }

    /// The post as text, tables and code, in order. A post with neither is one `.text`, unchanged.
    static func split(_ body: String) -> [PostSegment] {
        guard body.contains("|") || body.contains("```") || body.contains("~~~") else { return [.text(body)] }
        let lines = body.components(separatedBy: "\n")
        var out: [PostSegment] = []
        var text: [String] = []
        var found = false
        var i = 0

        func flush() {
            let t = text.joined(separator: "\n").trimmingCharacters(in: .newlines)
            if !t.trimmingCharacters(in: .whitespaces).isEmpty { out.append(.text(t)) }
            text = []
        }

        while i < lines.count {
            if let open = fence(lines[i]) {
                // to its closing fence, or (never closed) to the end, as CommonMark does
                var code: [String] = []
                var j = i + 1
                while j < lines.count, !closes(lines[j], open) {
                    code.append(dedent(lines[j], by: open.indent))
                    j += 1
                }
                while let last = code.last, last.trimmingCharacters(in: .whitespaces).isEmpty { code.removeLast() }
                flush()
                if !code.isEmpty { out.append(.code(CodeBlock(language: open.language, lines: code))) }
                found = true
                i = j + 1
                continue
            }
            let line = lines[i].trimmingCharacters(in: .whitespaces)
            if line.contains("|"), i + 1 < lines.count, let align = delimiters(lines[i + 1]),
               cells(line).count == align.count {
                flush()
                let header = cells(line)
                var rows: [[String]] = []
                var j = i + 2
                while j < lines.count {
                    let row = lines[j].trimmingCharacters(in: .whitespaces)
                    if row.isEmpty || !row.contains("|") { break }
                    var c = Array(cells(row).prefix(header.count))
                    while c.count < header.count { c.append("") }
                    rows.append(c)
                    j += 1
                }
                out.append(.table(MarkdownTable(header: header, align: align, rows: rows)))
                found = true
                i = j
                continue
            }
            text.append(lines[i])
            i += 1
        }
        flush()
        return found ? out : [.text(body)]
    }

    /// A code fence that opens a block: three or more ` or ~, then maybe a language.
    struct Fence {
        let marker: Character
        let length: Int
        let indent: Int
        let language: String?
    }

    /// The fence a line opens, if it's one. "```x```" on one line is inline code, not a fence.
    static func fence(_ line: String) -> Fence? {
        let indent = line.prefix { $0 == " " }.count
        let rest = line.dropFirst(indent)
        guard let marker = rest.first, marker == "`" || marker == "~" else { return nil }
        let length = rest.prefix { $0 == marker }.count
        let info = rest.dropFirst(length).trimmingCharacters(in: .whitespaces)
        guard length >= 3, !(marker == "`" && info.contains("`")) else { return nil }
        return Fence(marker: marker, length: length, indent: indent,
                     language: info.split(separator: " ").first.map(String.init))
    }

    /// Whether a line closes the block `open` started: the same mark, at least as long, alone.
    static func closes(_ line: String, _ open: Fence) -> Bool {
        let t = line.trimmingCharacters(in: .whitespaces)
        return t.count >= open.length && t.allSatisfy { $0 == open.marker }
    }

    /// A code line without the indent its fence had (a fence inside a list item).
    private static func dedent(_ line: String, by indent: Int) -> String {
        String(line.dropFirst(min(indent, line.prefix { $0 == " " }.count)))
    }

    /// A row's cells: between the pipes, trimmed; `\|` is a pipe inside a cell.
    static func cells(_ line: String) -> [String] {
        var s = Substring(line.trimmingCharacters(in: .whitespaces))
        if s.hasPrefix("|") { s = s.dropFirst() }
        if s.hasSuffix("|") && !s.hasSuffix("\\|") { s = s.dropLast() }
        var out: [String] = []
        var cell = ""
        var escaped = false
        for ch in s {
            if ch == "|" && !escaped {
                out.append(cell)
                cell = ""
            } else if ch == "|" {
                cell.removeLast()
                cell.append(ch)
            } else {
                cell.append(ch)
            }
            escaped = ch == "\\"
        }
        out.append(cell)
        return out.map { $0.trimmingCharacters(in: .whitespaces) }
    }

    /// The line under a table's header (`|---|:--:|--:|`): each column's alignment, or nil if it isn't one.
    static func delimiters(_ line: String) -> [MarkdownTable.Align]? {
        let line = line.trimmingCharacters(in: .whitespaces)
        guard line.contains("|"), line.contains("-") else { return nil }
        var out: [MarkdownTable.Align] = []
        for cell in cells(line) {
            let dashes = cell.trimmingCharacters(in: CharacterSet(charactersIn: ":"))
            guard !dashes.isEmpty, dashes.allSatisfy({ $0 == "-" }) else { return nil }
            let left = cell.hasPrefix(":"), right = cell.hasSuffix(":")
            out.append(left && right ? .center : right ? .trailing : .leading)
        }
        return out
    }
}

/// A table in a post. `rows` shows only the first few (a folded post). With `tap`, a row is a button
/// that gives its index (a pane's `table` block with `tap`, PaneBlocksView); without, each cell's text
/// can be selected and copied, as the post's other text (James, thread 1018 [9167]). Too wide to fit,
/// a row each, or with `scrolls` (a post's components) the table scrolled sideways.
struct PostTable: View {
    @Environment(AppModel.self) private var model: AppModel?
    /// the post it's in: its cells' UTC times read in yours (LocalTimes, MB-690)
    @Environment(\.postedAt) private var postedAt
    @Environment(\.dynamicTypeSize) private var typeSize
    let table: MarkdownTable
    var rows: Int? = nil
    var tap: ((Int) -> Void)? = nil
    var scrolls = false
    /// what a drag across its cells picked (the Mac's TablePicks)
    @State private var cells = TableCells()

    var body: some View {
        // not clipped to its corners (the header's strip rounds its own): a clipShape around selectable
        // text loops SwiftUI's layout with AppKit's selection field, which froze the Mac (PanelsView)
        Group {
            if tap == nil { fitting.textSelection(.enabled) } else { fitting }
        }
        .overlay(RoundedRectangle(cornerRadius: Radius.control, style: .continuous).strokeBorder(.separator))
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var fitting: some View {
        ViewThatFits(in: .horizontal) {
            grid
            if scrolls { sideways } else { stacked }
        }
    }

    /// Too wide to fit: the table at its own widths, scrolled sideways inside the post.
    private var sideways: some View {
        ScrollView(.horizontal) { Widest { grid } }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            #if os(iOS)
            .background { CodeFrame.reader }                 // a sideways drag here scrolls it, not swipes the post
            #endif
    }

    private var shown: [[String]] { rows.map { Array(table.rows.prefix($0)) } ?? table.rows }

    private var grid: some View {
        let shown = shown
        let me = model?.me?.handle
        let sized = TableMemo.floors(table, typeSize) { floors(TableCell.measuring(typeSize)) }
        let edge = table.header.count - 1
        return TableLayout(columns: table.header.count, floors: sized.floors,
                           cap: min(TableCell.wrapAt * sized.em, TableCell.widest), cells: tap == nil ? cells : nil) {
            ForEach(Array(table.header.enumerated()), id: \.offset) { c, cell in
                TableCell(text: TableMemo.cell(LocalTimes.plain(cell, posted: postedAt), me: me), column: nil, align: align(c),
                          header: true, last: shown.isEmpty, corners: (c == 0, c == edge),
                          picked: cells.isPicked(.init(row: 0, column: c)))
            }
            ForEach(Array(shown.enumerated()), id: \.offset) { r, row in
                ForEach(Array(row.enumerated()), id: \.offset) { c, cell in
                    tappable(r) {
                        TableCell(text: TableMemo.cell(LocalTimes.plain(cell, posted: postedAt), me: me), column: table.header[c], align: align(c),
                                  header: false, last: r == shown.count - 1, corners: (c == 0, c == edge),
                                  picked: cells.isPicked(.init(row: r + 1, column: c)))
                    }
                }
            }
        }
        #if os(macOS)
        .background {                                 // where a drag across it picks cells, and what ⌘C copies
            if tap == nil { TablePicks.Probe(cells: cells, table: MarkdownTable(header: table.header, align: table.align, rows: shown)) }
        }
        #endif
    }

    /// Too wide to fit: a block per row, its first cell as the title, then the rest by their headers.
    private var stacked: some View {
        let shown = shown
        let me = model?.me?.handle
        return VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(shown.enumerated()), id: \.offset) { r, row in
                tappable(r) {
                    VStack(alignment: .leading, spacing: Space.xs) {
                        if let first = row.first, !first.isEmpty {
                            Text(TableMemo.cell(LocalTimes.plain(first, posted: postedAt), me: me)).font(TableCell.font.weight(.semibold))
                        }
                        ForEach(Array(row.enumerated().dropFirst()), id: \.offset) { c, cell in
                            if !cell.isEmpty {
                                (Text(table.header[c].isEmpty ? "" : table.header[c] + ": ").foregroundStyle(.secondary)
                                 + Text(TableMemo.cell(LocalTimes.plain(cell, posted: postedAt), me: me)))
                                    .font(TableCell.font)
                            }
                        }
                    }
                    .padding(.horizontal, Space.s).padding(.vertical, Space.s)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .overlay(alignment: .bottom) { if r < shown.count - 1 { Divider() } }
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }

    /// A row's cell (or a stacked row) as a button when rows can be tapped.
    @ViewBuilder
    private func tappable(_ row: Int, @ViewBuilder _ cell: () -> some View) -> some View {
        if let tap {
            Button { tap(row) } label: { cell().contentShape(Rectangle()) }
                .buttonStyle(.plain).clickable()
        } else {
            cell()
        }
    }

    /// Each column's narrowest: its longest word (in the header's weight, so a little over), padded; and
    /// the font's size, for the widest a cell grows.
    private func floors(_ font: TableCell.PlatformFont) -> (floors: [CGFloat], em: CGFloat) {
        var out = Array(repeating: CGFloat(0), count: table.header.count)
        for row in [table.header] + table.rows {
            for (c, cell) in row.enumerated() where c < out.count {
                let plain = String(TableMemo.cell(cell, me: nil).characters)
                for word in plain.split(whereSeparator: \.isWhitespace) {
                    let w = (String(word) as NSString).size(withAttributes: [.font: font]).width
                    out[c] = max(out[c], (w + 2 * Space.s + 1).rounded(.up))
                }
            }
        }
        return (out, font.pointSize)
    }

    private func align(_ column: Int) -> MarkdownTable.Align {
        column < table.align.count ? table.align[column] : .leading
    }
}

/// A table's column floors and its cells' text, made once (iothread, thread 7376): every draw of a post
/// with a table read each cell's Markdown three times (both layouts ViewThatFits builds, and the floors)
/// and measured every word in the table with CoreText. Cells with a link in them are made each time: a
/// link to a channel or thread is named from what the app has loaded.
@MainActor
enum TableMemo {
    private struct Sized: Hashable {
        let table: MarkdownTable
        let size: DynamicTypeSize
    }

    private struct Cell: Hashable {
        let text: String
        let me: String?
    }

    private static var floors: [Sized: (floors: [CGFloat], em: CGFloat)] = [:]
    private static var cells: [Cell: (links: [ExtensionLinks.Rule], tasks: Set<String>, text: AttributedString)] = [:]
    /// kept; past it, they're all let go and made again as they're drawn
    static let limit = 3000

    static func floors(_ table: MarkdownTable, _ size: DynamicTypeSize,
                       _ make: () -> (floors: [CGFloat], em: CGFloat)) -> (floors: [CGFloat], em: CGFloat) {
        let key = Sized(table: table, size: size)
        if let hit = floors[key] { return hit }
        let made = make()
        if floors.count >= limit { floors.removeAll(keepingCapacity: true) }
        floors[key] = made
        return made
    }

    static func cell(_ text: String, me: String?) -> AttributedString {
        guard !text.contains("://") else { return MessageText.attributed(text, me: me) }
        let key = Cell(text: text, me: me), links = ExtensionLinks.rules, tasks = TaskRefs.keys
        if let hit = cells[key], hit.links == links, hit.tasks == tasks { return hit.text }
        let made = MessageText.attributed(text, me: me)
        if cells.count >= limit { cells.removeAll(keepingCapacity: true) }
        cells[key] = (links, tasks, made)
        return made
    }
}

private struct TableCell: View {
    /// how wide a cell grows before it wraps: in ems, and at most (the largest text sizes)
    #if os(macOS)
    static let wrapAt: CGFloat = 24, widest: CGFloat = 480
    #else
    static let wrapAt: CGFloat = 15, widest: CGFloat = 260
    #endif

    #if os(macOS)
    typealias PlatformFont = NSFont
    /// The cells' font in the header's weight, for measuring words.
    static func measuring(_ size: DynamicTypeSize) -> NSFont {
        .systemFont(ofSize: NSFont.preferredFont(forTextStyle: .body).pointSize, weight: .semibold)
    }
    #else
    typealias PlatformFont = UIFont
    static func measuring(_ size: DynamicTypeSize) -> UIFont {
        let traits = UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(size))
        return .systemFont(ofSize: UIFont.preferredFont(forTextStyle: .subheadline, compatibleWith: traits).pointSize,
                           weight: .semibold)
    }
    #endif

    let text: AttributedString
    /// the column's header, said before the cell by VoiceOver
    let column: String?
    let align: MarkdownTable.Align
    let header: Bool
    let last: Bool
    /// a cell at the table's leading or trailing edge: its fill rounds the table's corner there, if it's
    /// in the top row (the header's strip) or the bottom one
    var corners: (leading: Bool, trailing: Bool) = (false, false)
    /// picked by a drag across the table (TableCells)
    var picked = false

    #if os(macOS)
    static let pickedFill = Color(nsColor: .selectedTextBackgroundColor)
    #else
    static let pickedFill = Color.accentColor.opacity(0.25)
    #endif

    #if os(macOS)
    static let font = Font.body
    private let vertical = Space.xs                         // a Finder list row
    #else
    static let font = Font.subheadline
    private let vertical = Space.s
    #endif

    var body: some View {
        let plain = String(text.characters)
        Text(text)
            .font(header ? Self.font.weight(.semibold) : Self.font)
            .monospacedDigit()
            .multilineTextAlignment(align == .trailing ? .trailing : align == .center ? .center : .leading)
            .padding(.horizontal, Space.s).padding(.vertical, vertical)
            .frame(maxWidth: .infinity, maxHeight: .infinity,
                   alignment: align == .trailing ? .topTrailing : align == .center ? .top : .topLeading)
            .background {
                if header || picked {
                    let r = Radius.control
                    let shape = UnevenRoundedRectangle(topLeadingRadius: header && corners.leading ? r : 0,
                                                       bottomLeadingRadius: last && corners.leading ? r : 0,
                                                       bottomTrailingRadius: last && corners.trailing ? r : 0,
                                                       topTrailingRadius: header && corners.trailing ? r : 0, style: .continuous)
                    shape.fill(picked ? Self.pickedFill : Color.primary.opacity(Fill.card))
                }
            }
            .overlay(alignment: .bottom) { if !last { Divider() } }
            .accessibilityLabel(header || (column ?? "").isEmpty ? plain : "\(column ?? ""): \(plain)")
            .accessibilityAddTraits(header ? .isHeader : [])
            .accessibilityHidden(plain.isEmpty)
    }
}

/// Its one view at the width it asks for with all the room it wants: a table's columns at their own widths, in a
/// sideways scroll (which offers none).
private struct Widest: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews.first?.sizeThatFits(ProposedViewSize(width: .infinity, height: proposal.height)) ?? .zero
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(width: bounds.width, height: bounds.height))
    }
}

/// Cells in rows. Each column is as wide as its widest cell (up to `cap`, past which a cell wraps).
/// Fitting a narrower post, the widest columns give way first, down to their `floors` (the longest
/// word); the ideal width it reports is that narrowest, so ViewThatFits only stacks a table that
/// can't fit.
private struct TableLayout: Layout {
    let columns: Int
    let floors: [CGFloat]
    let cap: CGFloat
    /// told where each cell went, in the table's own space (a drag picks cells by it)
    var cells: TableCells? = nil

    func makeCache(subviews: Subviews) -> [CGFloat] {
        var natural = Array(repeating: CGFloat(0), count: max(columns, 1))
        for (i, cell) in subviews.enumerated() where columns > 0 {
            let w = min(cap, cell.sizeThatFits(.unspecified).width.rounded(.up))
            natural[i % columns] = max(natural[i % columns], w)
        }
        return natural
    }

    func updateCache(_ cache: inout [CGFloat], subviews: Subviews) {
        cache = makeCache(subviews: subviews)
    }

    private func widths(_ width: CGFloat?, natural: [CGFloat]) -> [CGFloat] {
        func capped(_ c: CGFloat) -> [CGFloat] {
            natural.indices.map { min(natural[$0], max(c, $0 < floors.count ? floors[$0] : 0)) }
        }
        let narrowest = capped(0)
        guard let width else { return narrowest }
        if natural.reduce(0, +) <= width { return natural }
        if narrowest.reduce(0, +) >= width { return narrowest }
        var lo: CGFloat = 0, hi = natural.max() ?? 0
        for _ in 0..<20 {
            let mid = (lo + hi) / 2
            if capped(mid).reduce(0, +) <= width { lo = mid } else { hi = mid }
        }
        return capped(lo.rounded(.down))
    }

    private func heights(_ widths: [CGFloat], _ subviews: Subviews) -> [CGFloat] {
        // a pane's table block can have no columns (only its list is checked): no rows, rather than -1 of them
        guard columns > 0 else { return [] }
        var rows = Array(repeating: CGFloat(0), count: (subviews.count + columns - 1) / columns)
        for (i, cell) in subviews.enumerated() {
            let h = cell.sizeThatFits(ProposedViewSize(width: widths[i % columns], height: nil)).height
            rows[i / columns] = max(rows[i / columns], h.rounded(.up))
        }
        return rows
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout [CGFloat]) -> CGSize {
        let w = widths(proposal.width, natural: cache)
        return CGSize(width: w.reduce(0, +), height: heights(w, subviews).reduce(0, +))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout [CGFloat]) {
        let w = widths(proposal.width, natural: cache)
        var y = bounds.minY
        var placed: [TableCells.Cell: CGRect] = [:]
        for (r, h) in heights(w, subviews).enumerated() {
            var x = bounds.minX
            for c in 0..<columns where r * columns + c < subviews.count {
                subviews[r * columns + c].place(at: CGPoint(x: x, y: y), anchor: .topLeading,
                                                proposal: ProposedViewSize(width: w[c], height: h))
                placed[.init(row: r, column: c)] = CGRect(x: x - bounds.minX, y: y - bounds.minY, width: w[c], height: h)
                x += w[c]
            }
            y += h
        }
        cells?.frames = placed
    }
}
