import SwiftUI

// The boxes a pane's `code` and `diff` blocks are drawn in (PaneBlocksView): a file's lines numbered and
// coloured, the lines it points at picked out and a long one shown around them; a diff's files one box
// each, added and removed lines tinted, a long one folded. Shared with the Mac.

enum CodeBoxes {
    /// The language to colour a file in: what the block says it is, else its extension.
    static func language(path: String, hint: String?) -> Syntax.Language? {
        if let known = Syntax.language(hint) { return known }
        let name = path.split(separator: "/").last.map(String.init) ?? path
        guard let dot = name.lastIndex(of: "."), dot != name.startIndex else { return nil }
        let ext = String(name[name.index(after: dot)...])
        switch ext.lowercased() {
        case "pyi": return .python
        case "cjs", "mts", "cts": return .typescript
        default: return Syntax.language(ext)
        }
    }

    /// A file's text as lines (a last newline doesn't make one more).
    static func fileLines(_ text: String) -> [String] {
        var lines = text.components(separatedBy: "\n")
        if lines.last == "" { lines.removeLast() }
        return lines.map { $0.hasSuffix("\r") ? String($0.dropLast()) : $0 }
    }

    /// Which of a file's lines to draw, by number: all of a short one; in a long one, those around
    /// the lines it points at (or its start), the rest a tap away. `first` is the line `count` starts at.
    static func window(count: Int, first: Int = 1, around lines: ClosedRange<Int>?, limit: Int = 400,
                       context: Int = 150) -> ClosedRange<Int> {
        let last = first + max(count, 1) - 1
        guard count > limit else { return first...last }
        guard let lines, lines.lowerBound <= last, lines.upperBound >= first else { return first...(first + limit - 1) }
        let from = max(first, lines.lowerBound - context)
        let to = min(last, max(lines.upperBound + context, from + limit - 1))
        return from...to
    }

    #if os(macOS)
    static let font = Font.system(.callout, design: .monospaced)
    #else
    static let font = Font.system(.footnote, design: .monospaced)
    #endif
}

// MARK: - what the boxes draw

/// A file: its text, or the part of it around the lines a block points at (`start`).
struct CodeFile: Equatable {
    var path: String
    var text: String
    var language: String?
    /// the line `text` starts at, when it's only the part around the lines
    var start: Int?
}

/// One changed file of a diff.
struct CodeFileDiff: Equatable, Identifiable {
    var path: String
    var previousPath: String?
    var status: String          // added, removed, modified, renamed…
    var additions: Int
    var deletions: Int
    /// the file's unified diff; nil for a binary file or one too big to show
    var patch: String?

    var id: String { path }
}

// MARK: - a diff as lines

/// One line of a file's diff: a hunk's header, a line both sides have, one added or removed, or
/// git's note ("\ No newline at end of file"). Numbers are the line's in the old file and the new.
struct DiffLine: Hashable, Identifiable {
    enum Kind: Equatable { case hunk, context, added, removed, note }
    let id: Int
    let kind: Kind
    var old: Int? = nil
    var new: Int? = nil
    /// without its +, - or space; a hunk's header whole
    let text: String
}

enum UnifiedDiff {
    /// A file's unified diff (GitHub's `patch`) as lines with their numbers. Anything before the first
    /// hunk (diff --git, index, --- and +++) is left out.
    static func lines(_ patch: String) -> [DiffLine] {
        var out: [DiffLine] = []
        var old = 0, new = 0, inHunk = false
        for raw in CodeBoxes.fileLines(patch) {
            // nine digits at most: a header saying +9223372036854775807 overflowed counting on (iobugs)
            if raw.hasPrefix("@@"), let m = raw.firstMatch(of: /^@@ -(\d{1,9})(?:,\d+)? \+(\d{1,9})(?:,\d+)? @@/) {
                old = Int(m.1) ?? 0
                new = Int(m.2) ?? 0
                inHunk = true
                out.append(DiffLine(id: out.count, kind: .hunk, text: raw))
                continue
            }
            guard inHunk else { continue }
            switch raw.first {
            case "+":
                out.append(DiffLine(id: out.count, kind: .added, new: new, text: String(raw.dropFirst())))
                new += 1
            case "-":
                out.append(DiffLine(id: out.count, kind: .removed, old: old, text: String(raw.dropFirst())))
                old += 1
            case "\\":
                out.append(DiffLine(id: out.count, kind: .note, text: String(raw.dropFirst()).trimmingCharacters(in: .whitespaces)))
            default:                                       // " x", or "" where a blank line lost its space
                out.append(DiffLine(id: out.count, kind: .context, old: old, new: new, text: String(raw.dropFirst(raw.isEmpty ? 0 : 1))))
                old += 1
                new += 1
            }
        }
        return out
    }

    /// How many lines a diff draws, to fold a long one until it's asked for.
    static let long = 300
}

/// A file with its line numbers, the lines its block points at picked out; a long one shows the part
/// around them, the rest a tap away.
struct CodeFileBox: View {
    let file: CodeFile
    let lines: ClosedRange<Int>?
    @State private var whole = false

    var body: some View {
        let all = CodeBoxes.fileLines(file.text)
        let first = file.start ?? 1
        let shown = whole ? first...(first + max(all.count, 1) - 1) : CodeBoxes.window(count: all.count, first: first, around: lines)
        let language = CodeBoxes.language(path: file.path, hint: file.language)
        let digits = String(first + all.count).count
        let palette = ActiveLook.shared.syntax
        CodeBox {
            HStack(spacing: Space.s) {
                Image(systemName: "doc.text").foregroundStyle(.secondary)
                Text(verbatim: file.path).font(CodeBoxes.font.weight(.semibold)).lineLimit(1).truncationMode(.head)
                Spacer(minLength: Space.s)
                if let lines {
                    Text(lines.count == 1 ? "line \(lines.lowerBound)" : "lines \(lines.lowerBound)–\(lines.upperBound)")
                        .font(.caption.weight(.medium)).foregroundStyle(Tone.highlight)
                }
            }
        } rows: {
            if shown.lowerBound > first { more("Show lines \(first)–\(shown.lowerBound - 1)") }
            ForEach(Array(shown), id: \.self) { n in
                let picked = lines?.contains(n) == true
                CodeRow(numbers: [n], digits: digits, marker: nil, text: all.indices.contains(n - first) ? all[n - first] : "",
                        language: language, palette: palette,
                        tint: picked ? Tone.highlight.opacity(Fill.chip) : nil, gutter: picked ? Tone.highlight.opacity(Fill.edge) : nil)
            }
            if shown.upperBound < first + all.count - 1 { more("Show lines \(shown.upperBound + 1)–\(first + all.count - 1)") }
        }
    }

    private func more(_ words: String) -> some View {
        Button { whole = true } label: {
            Label(words, systemImage: "arrow.up.and.down").font(.caption.weight(.medium))
                .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
        }
        .buttonStyle(.borderless)
    }
}

/// One changed file: a header that folds it (its status, path and +/− counts), then its diff.
struct CodeDiffBox: View {
    let file: CodeFileDiff
    let lines: [DiffLine]
    let folded: Bool
    let toggle: () -> Void

    var body: some View {
        let palette = ActiveLook.shared.syntax
        let language = CodeBoxes.language(path: file.path, hint: nil)
        let digits = String(lines.reduce(0) { max($0, $1.old ?? 0, $1.new ?? 0) }).count
        CodeBox {
            Button(action: toggle) {
                HStack(spacing: Space.s) {
                    Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        .rotationEffect(.degrees(folded ? 0 : 90))
                    Image(systemName: icon).foregroundStyle(tone(palette))
                    Text(verbatim: name).font(CodeBoxes.font.weight(.semibold)).lineLimit(1).truncationMode(.head)
                    Spacer(minLength: Space.s)
                    Text("+\(file.additions)").foregroundStyle(palette.added)
                    Text("\u{2212}\(file.deletions)").foregroundStyle(palette.removed)
                }
                .font(.callout.monospacedDigit())
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(name), \(file.status), \(file.additions) added, \(file.deletions) removed")
            .accessibilityHint(folded ? "Shows its changes" : "Hides its changes")
        } rows: {
            if !folded {
                if file.patch == nil {
                    Text(file.status == "renamed" && file.additions + file.deletions == 0
                         ? "Renamed, with no changes." : "No diff to show: a binary file, or too big for GitHub to send.")
                        .font(.caption).foregroundStyle(.secondary).padding(Space.s)
                } else {
                    ForEach(lines) { line in
                        DiffRow(line: line, digits: digits, language: language, palette: palette)
                    }
                }
            } else if lines.count > UnifiedDiff.long {
                Text("\(lines.count) lines: tap its name to show them")
                    .font(.caption).foregroundStyle(.secondary).padding(.horizontal, Space.s).padding(.vertical, Space.xs)
            }
        }
    }

    private var name: String {
        guard let was = file.previousPath, was != file.path else { return file.path }
        return "\(was) → \(file.path)"
    }

    private var icon: String {
        switch file.status {
        case "added": "plus.square"
        case "removed": "minus.square"
        case "renamed", "copied": "arrow.right.square"
        default: "square.and.pencil"
        }
    }

    private func tone(_ palette: SyntaxPalette) -> Color {
        switch file.status {
        case "added": palette.added
        case "removed": palette.removed
        default: .secondary
        }
    }
}

/// A file's box on the theme's surface: its header, then its rows, which scroll sideways together
/// when a line is wider than the box.
private struct CodeBox<Header: View, Rows: View>: View {
    @ViewBuilder var header: Header
    @ViewBuilder var rows: Rows
    @State private var width: CGFloat = 0

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            header
                .padding(.horizontal, Space.s).padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(LookTrack())
            ScrollView(.horizontal) {
                VStack(alignment: .leading, spacing: 0) {
                    rows
                    Color.clear.frame(width: width, height: 0)      // every row at least as wide as the box
                }
                .fixedSize(horizontal: true, vertical: false)      // and all as wide as the widest
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        }
        .background(LookSurface(), in: shape)
        .overlay(shape.strokeBorder(LookEdge()))
        .clipShape(shape)
    }
}

/// One line of a diff, coloured by what happened to it.
private struct DiffRow: View {
    let line: DiffLine
    let digits: Int
    let language: Syntax.Language?
    let palette: SyntaxPalette

    var body: some View {
        switch line.kind {
        case .hunk:
            CodeRow(numbers: [nil, nil], digits: digits, marker: nil, text: line.text, language: nil, palette: palette,
                    tint: Color.primary.opacity(0.05), dimmed: true)
        case .note:
            CodeRow(numbers: [nil, nil], digits: digits, marker: nil, text: line.text, language: nil, palette: palette,
                    tint: nil, dimmed: true)
        case .added:
            CodeRow(numbers: [nil, line.new], digits: digits, marker: "+", text: line.text, language: language,
                    palette: palette, tint: palette.added.opacity(0.13), gutter: palette.added.opacity(0.22),
                    markerColor: palette.added)
        case .removed:
            CodeRow(numbers: [line.old, nil], digits: digits, marker: "\u{2212}", text: line.text, language: language,
                    palette: palette, tint: palette.removed.opacity(0.13), gutter: palette.removed.opacity(0.22),
                    markerColor: palette.removed)
        case .context:
            CodeRow(numbers: [line.old, line.new], digits: digits, marker: " ", text: line.text, language: language,
                    palette: palette, tint: nil)
        }
    }
}

/// One line of code: its numbers (old and new for a diff, one for a file), +/−, and the code in the
/// theme's syntax colours.
private struct CodeRow: View {
    let numbers: [Int?]
    let digits: Int
    let marker: String?
    let text: String
    let language: Syntax.Language?
    let palette: SyntaxPalette
    let tint: Color?
    var gutter: Color? = nil
    var markerColor: Color? = nil
    var dimmed = false

    var body: some View {
        HStack(spacing: 0) {
            HStack(spacing: Space.s) {
                ForEach(Array(numbers.enumerated()), id: \.offset) { _, n in
                    Text(verbatim: String(repeating: "8", count: max(digits, 1))).hidden()
                        .overlay(alignment: .trailing) {
                            if let n { Text(verbatim: "\(n)").foregroundStyle(.secondary) }
                        }
                }
            }
            .padding(.horizontal, Space.s)
            .frame(maxHeight: .infinity)
            .background(gutter ?? .clear)
            if let marker {
                Text(verbatim: marker).foregroundStyle(markerColor ?? .secondary).frame(width: 14)
            }
            code.padding(.trailing, Space.m).padding(.leading, marker == nil ? Space.xs : 0)
        }
        .font(CodeBoxes.font)
        .lineLimit(1)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tint ?? .clear)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var code: some View {
        let line = text.isEmpty ? " " : text.replacingOccurrences(of: "\t", with: "    ")
        if dimmed {
            Text(verbatim: line).foregroundStyle(.secondary)
        } else if let language {
            Text(Self.coloured(line, language, palette))
        } else {
            Text(verbatim: line).foregroundStyle(palette.plain)
        }
    }

    static func coloured(_ line: String, _ language: Syntax.Language, _ palette: SyntaxPalette) -> AttributedString {
        var out = AttributedString()
        for (text, kind) in Syntax.tokens(line, language) {
            var run = AttributedString(text)
            run.foregroundColor = palette.color(kind)
            out += run
        }
        return out
    }
}
