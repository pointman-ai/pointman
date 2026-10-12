import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// GitHub links in the apps (James, 649 [4424], [4500]): a PR, an issue, a commit, or a file at a commit
// (#L10-L20) opens in a `.github` panel beside its thread on the Mac, which is the `github` extension's
// view pane (ExtensionPane; no viewer of the app's own: James, 5179 [5635]). Here: which links those are,
// and the boxes the pane's `code` and `diff` blocks are drawn in (PaneBlocksView), each file's lines
// coloured, a long one folded, and a file link's lines picked out.

enum GitHubViewer {
    /// A machine of the workspace runs the `github` extension, whose pane shows the link. Until one does
    /// (MB-299), GitHub links open on GitHub at once, not in a panel that would only say no node runs
    /// it. Set from the extensions list (AppModel.refreshExtensionLinks).
    nonisolated(unsafe) static var offered = false

    /// Whether the extensions list has `github` on some node, with a pane that opens on links (`opens` has
    /// "link"), as any extension's link pane is chosen (ExtensionPanes). Core's GitHub App and the extension
    /// are one entry, which says it runs in core (patchbay, 649 [4686]); the App alone had no nodes. Since
    /// github 0.5.0 its pane opens only when asked for (James, Github thread 8446: GitHub's pages in the web
    /// panel, not the blocks), so its links open as pages, as other web links do.
    static func offered(in list: [BoardV1.Extension]) -> Bool {
        list.contains { e in
            e.id == "github" && !(e.nodes ?? []).isEmpty && (e.panes ?? []).contains { $0.opens?.contains("link") ?? false }
        }
    }

    /// A link the viewer opens.
    struct Link: Equatable {
        enum Kind: String { case pull, commit, file, issue }
        let kind: Kind
        /// owner/name
        let repo: String
        /// a PR's number (a commit in a PR has one too)
        var number: Int? = nil
        /// a commit's, or the commit a file is at
        var sha: String? = nil
        /// a file's path in the repo
        var path: String? = nil
        /// the lines a file link points at
        var lines: ClosedRange<Int>? = nil
    }

    /// The link the viewer opens for a URL, or nil to open it as before: PRs (and their tabs), issues,
    /// commits (a PR's too) and files at a commit. Files on a branch, folders and the rest stay GitHub's.
    static func link(_ url: URL) -> Link? {
        guard url.scheme == "https", let host = url.host?.lowercased(), host == "github.com" || host == "www.github.com"
        else { return nil }
        let p = url.path.split(separator: "/").map(String.init)
        guard p.count >= 4, p[0].wholeMatch(of: /[A-Za-z0-9-]{1,39}/) != nil, p[1].wholeMatch(of: /[A-Za-z0-9._-]{1,100}/) != nil
        else { return nil }
        let repo = "\(p[0])/\(p[1])"
        switch p[2] {
        case "pull":
            guard let number = Int(p[3]) else { return nil }
            if p.count >= 6, p[4] == "commits", isSHA(p[5]) { return Link(kind: .commit, repo: repo, number: number, sha: p[5]) }
            return Link(kind: .pull, repo: repo, number: number)
        case "issues":
            guard let number = Int(p[3]) else { return nil }
            return Link(kind: .issue, repo: repo, number: number)
        case "commit":
            guard isSHA(p[3]) else { return nil }
            return Link(kind: .commit, repo: repo, sha: p[3])
        case "blob":
            guard p.count >= 5, isSHA(p[3]) else { return nil }
            return Link(kind: .file, repo: repo, sha: p[3], path: p[4...].joined(separator: "/"), lines: lines(url.fragment))
        default:
            return nil
        }
    }

    /// A commit's id, short or whole (a branch's name isn't one: its file may have moved on).
    static func isSHA(_ s: String) -> Bool { s.wholeMatch(of: /[0-9a-fA-F]{7,40}/) != nil }

    /// "L10-L20" (or L10, or GitHub's L10C3-L20C8) as 10...20.
    static func lines(_ fragment: String?) -> ClosedRange<Int>? {
        guard let fragment, let m = fragment.wholeMatch(of: /L(\d+)(?:C\d+)?(?:-L(\d+)(?:C\d+)?)?/),
              let from = Int(m.1), from > 0 else { return nil }
        let to = m.2.flatMap { Int($0) } ?? from
        return min(from, to)...max(from, to)
    }

    /// `lines` as the view gives them ([from, to], or [from]).
    static func span(_ lines: [Int]?) -> ClosedRange<Int>? {
        guard let from = lines?.first, from > 0 else { return nil }
        let to = lines.flatMap { $0.count > 1 ? $0[1] : nil } ?? from
        return min(from, max(to, 1))...max(from, to)
    }

    /// What a link is before it's loaded, for its panel's strip: "PR #42 · pointman".
    static func label(_ url: URL) -> String {
        GitHubLinks.parse(url.absoluteString)?.label ?? "GitHub"
    }

    /// On GitHub itself, in the browser, past the app's own link handling.
    @MainActor
    static func openOutside(_ url: URL) {
        #if os(macOS)
        NSWorkspace.shared.open(url)
        #else
        UIApplication.shared.open(url)
        #endif
    }

    /// The language to colour a file in: what the view says it is, else its extension.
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

    /// The panel's scrolled content, where a file link's lines are measured to scroll to them.
    static let content = "github-viewer-content"

    #if os(macOS)
    static let font = Font.system(.callout, design: .monospaced)
    #else
    static let font = Font.system(.footnote, design: .monospaced)
    #endif
}

// MARK: - what the boxes draw

/// A file at a commit: its text, or the part of it around the lines a link points at (`start`).
struct GitHubFile: Equatable {
    var path: String
    var text: String
    var language: String?
    /// only the start of a long file came
    var truncated = false
    /// the line `text` starts at, when it's only the part around the lines
    var start: Int?
}

/// One changed file of a PR or a commit.
struct GitHubFileDiff: Equatable, Identifiable {
    var path: String
    var previousPath: String?
    var status: String          // added, removed, modified, renamed…
    var additions: Int
    var deletions: Int
    /// GitHub's unified diff for the file; nil for a binary file or one too big to show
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

enum GitHubDiff {
    /// GitHub's unified diff for a file, as lines with their numbers. Anything before the first
    /// hunk (diff --git, index, --- and +++) is left out.
    static func lines(_ patch: String) -> [DiffLine] {
        var out: [DiffLine] = []
        var old = 0, new = 0, inHunk = false
        for raw in GitHubViewer.fileLines(patch) {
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

/// A file at a commit with its line numbers, the lines its link points at picked out; a long one
/// shows the part around them, the rest a tap away. `measured` has the first of those lines' top in
/// the panel's content, so the panel can scroll there: their row is inside the box's sideways
/// ScrollView, where ScrollViewReader doesn't reach.
struct GitHubFileBox: View {
    let file: GitHubFile
    let lines: ClosedRange<Int>?
    let measured: (CGFloat) -> Void
    @State private var whole = false

    var body: some View {
        let all = GitHubViewer.fileLines(file.text)
        let first = file.start ?? 1
        let shown = whole ? first...(first + max(all.count, 1) - 1) : GitHubViewer.window(count: all.count, first: first, around: lines)
        let language = GitHubViewer.language(path: file.path, hint: file.language)
        let digits = String(first + all.count).count
        let palette = ActiveLook.shared.syntax
        GitHubBox {
            HStack(spacing: Space.s) {
                Image(systemName: "doc.text").foregroundStyle(.secondary)
                Text(verbatim: file.path).font(GitHubViewer.font.weight(.semibold)).lineLimit(1).truncationMode(.head)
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
                let row = CodeRow(numbers: [n], digits: digits, marker: nil, text: all.indices.contains(n - first) ? all[n - first] : "",
                                  language: language, palette: palette,
                                  tint: picked ? Tone.highlight.opacity(Fill.chip) : nil, gutter: picked ? Tone.highlight.opacity(Fill.edge) : nil)
                if n == lines?.lowerBound {
                    row.onGeometryChange(for: CGFloat.self) { $0.frame(in: .named(GitHubViewer.content)).minY } action: { measured($0) }
                } else {
                    row
                }
            }
            if shown.upperBound < first + all.count - 1 { more("Show lines \(shown.upperBound + 1)–\(first + all.count - 1)") }
            if file.truncated {
                Text("Only the start of this file came: open it on GitHub for the rest.")
                    .font(.caption).foregroundStyle(.secondary).padding(Space.s)
            }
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
struct GitHubDiffBox: View {
    let file: GitHubFileDiff
    let lines: [DiffLine]
    let folded: Bool
    let toggle: () -> Void

    var body: some View {
        let palette = ActiveLook.shared.syntax
        let language = GitHubViewer.language(path: file.path, hint: nil)
        let digits = String(lines.reduce(0) { max($0, $1.old ?? 0, $1.new ?? 0) }).count
        GitHubBox {
            Button(action: toggle) {
                HStack(spacing: Space.s) {
                    Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                        .rotationEffect(.degrees(folded ? 0 : 90))
                    Image(systemName: icon).foregroundStyle(tone(palette))
                    Text(verbatim: name).font(GitHubViewer.font.weight(.semibold)).lineLimit(1).truncationMode(.head)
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
                        GitHubDiffRow(line: line, digits: digits, language: language, palette: palette)
                    }
                }
            } else if lines.count > GitHubDiff.long {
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
private struct GitHubBox<Header: View, Rows: View>: View {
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

/// One line of a diff, coloured by what happened to it: in a file's diff, and above a comment on it
/// (GitHubConversation.swift).
struct GitHubDiffRow: View {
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
        .font(GitHubViewer.font)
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
