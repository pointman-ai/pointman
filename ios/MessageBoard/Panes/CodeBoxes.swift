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
    /// In a post, which a thread scrolls past, a file over this many lines starts folded to its header, as GitHub's
    /// review pages fold one (MB-685; James, 649 [23985]).
    static let longInPost = 20

    /// Whether a file of `count` lines starts folded: past `long` in a pane, past `longInPost` in a post.
    static func folds(_ count: Int, inPost: Bool) -> Bool { count > (inPost ? longInPost : long) }
}

extension PaneBlock.Code {
    /// Drawn in a file's box (CodeFileBox), numbered, rather than as a post's fenced code.
    var isFile: Bool { path != nil || lines != nil || start != nil }
}

/// The posts whose folded files z opened (post.unfold, MB-685): each shows its files open until z again, and a
/// tap on one header still folds or opens that one.
@MainActor @Observable
final class PostFolds {
    static let shared = PostFolds()
    private(set) var open: Set<Int> = []

    func toggle(_ post: Int) {
        if open.contains(post) { open.remove(post) } else { open.insert(post) }
    }

    func isOpen(_ post: Int?) -> Bool { post.map(open.contains) ?? false }

    /// Whether any of a post's blocks starts folded: a diff's file or a code file over `UnifiedDiff.longInPost`.
    static func folds(_ blocks: [PaneBlock]) -> Bool {
        blocks.contains { block in
            switch block.kind {
            case .diff(let files, _): files.contains { UnifiedDiff.folds($0.lines.count, inPost: true) }
            case .code(let code): code.isFile && UnifiedDiff.folds(CodeBoxes.fileLines(code.text).count, inPost: true)
            case .stack(let children, _, _): folds(children)
            default: false
            }
        }
    }
}

/// The Mac's key on a selected post (keys.toml's post.unfold, z): its folded files open, or fold again. True: it
/// was the key.
enum FoldKeys {
    @MainActor static func press(_ id: String, _ m: Message, model: AppModel) -> Bool {
        press(id, post: m.id, blocks: m.components?.blocks ?? [], model: model)
    }

    @MainActor static func press(_ id: String, post: Int, blocks: [PaneBlock], model: AppModel) -> Bool {
        guard id == "post.unfold" else { return false }
        if PostFolds.folds(blocks) { PostFolds.shared.toggle(post) } else { model.notice = "That post has no folded files" }
        return true
    }
}

/// A file with its line numbers, the lines its block points at picked out; a long one shows the part
/// around them, the rest a tap away.
struct CodeFileBox: View {
    @Environment(\.paneInPost) private var inPost
    @Environment(\.panePost) private var post
    let file: CodeFile
    let lines: ClosedRange<Int>?
    @State private var whole = false
    /// its header tapped: open when it started folded, folded when it started open
    @State private var flipped = false

    var body: some View {
        let all = CodeBoxes.fileLines(file.text)
        let first = file.start ?? 1
        let shown = whole ? first...(first + max(all.count, 1) - 1) : CodeBoxes.window(count: all.count, first: first, around: lines)
        let language = CodeBoxes.language(path: file.path, hint: file.language)
        let digits = String(first + all.count).count
        let palette = ActiveLook.shared.syntax
        let opened = PostFolds.shared.isOpen(post)
        // in a post, a long file folds to its header (MB-685); a pane draws it as before
        let folds = inPost && UnifiedDiff.folds(all.count, inPost: true)
        let folded = (folds && !opened) != flipped
        CodeBox {
            if folds {
                Button { withAnimation(.snappy(duration: 0.2)) { flipped.toggle() } } label: { header(lines, folded: folded, count: all.count) }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(file.path), \(all.count) lines")
                    .accessibilityHint(folded ? "Shows its lines" : "Hides its lines")
            } else {
                header(lines, folded: nil, count: all.count)
            }
        } rows: {
            if !folded {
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
        .onChange(of: opened) { flipped = false }               // z opens or folds every file of its post at once
    }

    /// Its path, and the lines it points at; with `folded` (a post's long file), a chevron and, folded, how long it is.
    private func header(_ lines: ClosedRange<Int>?, folded: Bool?, count: Int) -> some View {
        HStack(spacing: Space.s) {
            if let folded {
                Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    .rotationEffect(.degrees(folded ? 0 : 90))
            }
            Image(systemName: "doc.text").foregroundStyle(.secondary)
            Text(verbatim: file.path).font(CodeBoxes.font.weight(.semibold)).lineLimit(1).truncationMode(.head)
            Spacer(minLength: Space.s)
            if let lines {
                Text(lines.count == 1 ? "line \(lines.lowerBound)" : "lines \(lines.lowerBound)–\(lines.upperBound)")
                    .font(.caption.weight(.medium)).foregroundStyle(Tone.highlight)
            }
            if folded == true {
                Text("\(count) lines").font(.callout.monospacedDigit()).foregroundStyle(.secondary)
            }
        }
        .contentShape(Rectangle())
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
    @Environment(\.paneInPost) private var inPost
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
            } else if lines.count > UnifiedDiff.long, !inPost {     // a post's folded files all say it the same way: their header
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
