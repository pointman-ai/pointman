import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// GitHub links in the apps' own viewer (James, 649 [4424], [4500]): a PR, an issue, a commit, or a file
// at a commit (#L10-L20) opens in a `.github` panel beside its thread on the Mac instead of in the
// browser. Files: the PR's state, each file's diff with its lines coloured and its header folding, and
// for a file link the file itself, scrolled to the lines it points at, with its PR's change to it below.
// Conversation, beside it on a PR and alone on an issue: the description, comments, reviews and their
// comments on lines (GitHubConversation.swift). What it shows comes through one function
// (GitHubViewer.fetch: a node's `github` extension, by a job); a link no machine shows opens on GitHub,
// as before. The views are shared, so the iPad can show them as a pane later (MB-301); for now only
// the Mac opens them, and on the iPhone and iPad links open on GitHub.

enum GitHubViewer {
    /// A machine of the workspace runs the `github` extension, which answers the viewer's job. Until one
    /// does (MB-299), GitHub links open on GitHub at once, as before, not in a panel that would only wait
    /// for no one and close again. Set from the extensions list (AppModel.refreshExtensionLinks).
    nonisolated(unsafe) static var offered = false

    /// Whether the extensions list has `github` on some node. Core's GitHub App and the extension are one
    /// entry, which says it runs in core (patchbay, 649 [4686]); the App alone had no nodes.
    static func offered(in list: [BoardV1.Extension]) -> Bool {
        list.contains { $0.id == "github" && !($0.nodes ?? []).isEmpty }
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

    /// What the viewer shows for a link (649 [4444]: one function, whatever it comes from; the shape
    /// stays). Nil when no machine shows it: open it on GitHub.
    @MainActor
    static func fetch(_ url: URL, model: AppModel) async throws -> GitHubView? {
        guard let api = model.api else { throw APIError.notPaired }
        let v1 = BoardV1(api)
        guard let ws = try await model.workspaceID(v1) else { return nil }
        return try await v1.gitHubView(url.absoluteString, in: ws)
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

    /// The viewer's tabs, GitHub's way: a PR's Conversation (its description, comments and reviews;
    /// James, 649 [4500]) and Files; an issue's conversation alone, a commit's or a file's files alone.
    enum Tab: String, Hashable {
        case conversation = "Conversation"
        case files = "Files"
    }

    static func tabs(_ view: GitHubView) -> [Tab] {
        (view.thread == nil ? [] : [.conversation]) + (view.kind == "issue" ? [] : [.files])
    }

    /// The tab a link opens on, as on GitHub: a PR's own link its conversation, its /files (or a commit
    /// in it) the files.
    static func firstTab(_ url: URL, _ view: GitHubView) -> Tab {
        let tabs = tabs(view)
        let p = url.path.split(separator: "/")
        let files = view.kind == "commit" || view.kind == "file" || (p.count >= 5 && ["files", "changes", "commits"].contains(p[4]))
        let tab: Tab = files ? .files : .conversation
        return tabs.contains(tab) ? tab : tabs.first ?? .files
    }

    /// The number beside a tab's name: the comments, or the files changed.
    static func count(_ tab: Tab, _ view: GitHubView) -> Int? {
        switch tab {
        case .conversation: view.thread.map { $0.comments.count + $0.reviewComments.count }
        case .files: view.files.count
        }
    }

    /// The panel's scrolled content, where a file link's lines are measured to scroll to them.
    static let content = "github-viewer-content"

    #if os(macOS)
    static let font = Font.system(.callout, design: .monospaced)
    #else
    static let font = Font.system(.footnote, design: .monospaced)
    #endif
}

// MARK: - a diff as lines

/// One line of a file's diff: a hunk's header, a line both sides have, one added or removed, or
/// git's note ("\ No newline at end of file"). Numbers are the line's in the old file and the new.
struct DiffLine: Equatable, Identifiable {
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
            if raw.hasPrefix("@@"), let m = raw.firstMatch(of: /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/) {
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

// MARK: - loading

/// One viewer's link and what it shows: asked for when it's drawn, again on Try Again, and anew when
/// another link comes to the same panel. Each file's diff is split into lines once per answer.
@MainActor
@Observable
final class GitHubViewLoad: Identifiable {
    enum State: Equatable {
        case loading
        case shown(GitHubView)
        /// no machine shows it: the viewer goes, and it opens on GitHub
        case unseen
        case failed(String)
    }

    private(set) var url: URL
    private(set) var state: State = .loading
    /// bumped by another link or Try Again: the view asks again
    private(set) var ask = 0
    /// each file's diff as lines, by its path
    @ObservationIgnored private(set) var diffs: [String: [DiffLine]] = [:]
    @ObservationIgnored private let fixture: GitHubView?

    init(url: URL) {
        self.url = url
        fixture = nil
    }

    /// Showing a view it already has (renders, tests).
    init(url: URL, showing view: GitHubView) {
        self.url = url
        fixture = view
        show(view)
    }

    /// Another link in the same viewer.
    func open(_ url: URL) {
        guard url != self.url || state != .loading else { return }
        self.url = url
        state = .loading
        ask += 1
    }

    func reload() {
        state = .loading
        ask += 1
    }

    func load(_ model: AppModel?) async {
        if let fixture { show(fixture); return }
        guard let model else { return }
        let asked = url
        do {
            let view = try await GitHubViewer.fetch(asked, model: model)
            guard asked == url, !Task.isCancelled else { return }
            if let view { show(view) } else { state = .unseen }
        } catch is CancellationError {
        } catch {
            guard asked == url, !Task.isCancelled else { return }
            state = .failed(error.localizedDescription)
        }
    }

    private func show(_ view: GitHubView) {
        diffs = Dictionary(view.files.map { ($0.path, $0.patch.map(GitHubDiff.lines) ?? []) }, uniquingKeysWith: { a, _ in a })
        state = .shown(view)
    }
}

// MARK: - the viewer

/// A GitHub link's view: its title and PR state, its tabs, then (Files) a file link's file around its
/// lines and each changed file's diff. Monospaced on the theme's surfaces; a wide line scrolls sideways
/// inside its file's box, so a narrow panel (or a phone) still reads. `unseen` opens it on GitHub and closes the viewer.
struct GitHubViewerView: View {
    @Environment(AppModel.self) private var model: AppModel?
    let load: GitHubViewLoad
    var unseen: (URL) -> Void = { _ in }
    /// files folded by a tap on their header, and long ones opened
    @State private var folded: Set<String> = []
    @State private var opened: Set<String> = []
    /// the tab picked; nil for the one its link opens on
    @State private var tab: GitHubViewer.Tab?
    /// where it's scrolled: a file link's lines are scrolled to by their height (GitHubFileBox)
    @State private var position = ScrollPosition(edge: .top)
    /// the top of the lines a file link points at, in the content, once laid out
    @State private var lineTop: CGFloat?
    /// how far the content scrolls: the lines are scrolled to once it reaches them
    @State private var room: CGFloat = 0
    /// the link whose lines it scrolled to (once each, so it's left where you scroll it)
    @State private var scrolledTo: URL?

    var body: some View {
        Group {
            switch load.state {
            case .loading:
                ProgressView("Asking GitHub…").frame(maxWidth: .infinity, maxHeight: .infinity)
            case .unseen:
                ContentUnavailableView("Opening on GitHub", systemImage: "safari",
                                       description: Text("None of the board's machines can show this one."))
            case .failed(let why):
                ContentUnavailableView {
                    Label("Can't show it here", systemImage: "exclamationmark.triangle")
                } description: {
                    Text(why)
                } actions: {
                    Button("Try Again") { load.reload() }
                    Button("Open on GitHub") { GitHubViewer.openOutside(load.url) }
                }
            case .shown(let view):
                content(view)
            }
        }
        .task(id: load.ask) { await load.load(model) }
        .onChange(of: load.state == .unseen) { _, gone in if gone { unseen(load.url) } }
        .onChange(of: load.url) {
            tab = nil
            lineTop = nil
            position.scrollTo(edge: .top)
        }
    }

    private func content(_ view: GitHubView) -> some View {
        let link = GitHubViewer.link(load.url)
        let lines = GitHubViewer.span(view.lines) ?? link?.lines
        let shown = tab ?? GitHubViewer.firstTab(load.url, view)
        let picked = Binding { shown } set: { tab = $0 }
        return ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: Space.m) {
                    GitHubViewHead(view: view)
                    GitHubTabs(tabs: GitHubViewer.tabs(view), count: { GitHubViewer.count($0, view) }, picked: picked)
                    if shown == .conversation, let thread = view.thread {
                        GitHubConversation(thread: thread, isPull: view.kind != "issue", diffs: load.diffs)
                    } else {
                        files(view, lines: lines) { y in
                            lineTop = y
                            revealLines()
                        }
                    }
                }
                .padding(Space.m)
                .coordinateSpace(.named(GitHubViewer.content))
                .textSelection(.enabled)
            }
            .scrollPosition($position)
            .onScrollGeometryChange(for: CGFloat.self) { $0.contentSize.height - $0.containerSize.height } action: { _, now in
                room = now
                revealLines()
            }
            .task(id: view.url) {
                if shown == .conversation, let thread = view.thread,
                   let id = GitHubTimeline.target(GitHubTimeline.entries(thread), fragment: load.url.fragment) {
                    try? await Task.sleep(for: .milliseconds(80))
                    proxy.scrollTo(id, anchor: UnitPoint(x: 0, y: 0.1))
                    return
                }
            }
        }
    }

    /// A file link's lines, scrolled to near the top once they're laid out and the content reaches
    /// them (it grows over a few passes; scrolling sooner stops short).
    private func revealLines() {
        guard let lineTop, scrolledTo != load.url, room >= lineTop - 80 else { return }
        scrolledTo = load.url
        position.scrollTo(y: max(0, lineTop - 80))
    }

    /// The Files tab: a file link's file, then each changed file's diff. `measured` has the top of
    /// the lines a file link points at, in the panel's content.
    @ViewBuilder private func files(_ view: GitHubView, lines: ClosedRange<Int>?, measured: @escaping (CGFloat) -> Void) -> some View {
        if let file = view.file {
            GitHubFileBox(file: file, lines: lines, measured: measured)
            if !view.files.isEmpty {
                Text(view.pull.map { "Changed in #\($0.number)" } ?? "Changed in this commit")
                    .font(.headline).padding(.top, Space.s)
            }
        }
        ForEach(view.files) { f in
            GitHubDiffBox(file: f, lines: load.diffs[f.path] ?? [], folded: isFolded(f)) {
                withAnimation(.snappy(duration: 0.2)) { toggle(f) }
            }
        }
        if view.file == nil && view.files.isEmpty {
            Text("No changes to show.").foregroundStyle(.secondary)
        }
    }

    /// A long diff starts folded; a tap on any header folds or opens it.
    private func isFolded(_ f: GitHubView.FileDiff) -> Bool {
        let long = (load.diffs[f.path]?.count ?? 0) > GitHubDiff.long
        return folded.contains(f.path) || (long && !opened.contains(f.path))
    }

    private func toggle(_ f: GitHubView.FileDiff) {
        if isFolded(f) {
            folded.remove(f.path)
            opened.insert(f.path)
        } else {
            folded.insert(f.path)
            opened.remove(f.path)
        }
    }
}

/// The viewer's tabs as GitHub draws them: each name with its count, the one showing underlined.
private struct GitHubTabs: View {
    let tabs: [GitHubViewer.Tab]
    let count: (GitHubViewer.Tab) -> Int?
    @Binding var picked: GitHubViewer.Tab

    var body: some View {
        HStack(spacing: Space.l) {
            ForEach(tabs, id: \.self) { tab in
                let on = tab == picked
                Button { picked = tab } label: {
                    HStack(spacing: Space.xs) {
                        Text(tab.rawValue).font(.callout.weight(on ? .semibold : .regular))
                        if let n = count(tab) {
                            Text("\(n)").font(.caption.weight(.semibold).monospacedDigit())
                                .padding(.horizontal, 6).padding(.vertical, 1)
                                .background(Color.primary.opacity(0.08), in: Capsule())
                        }
                    }
                    .padding(.vertical, Space.xs)
                    .overlay(alignment: .bottom) {
                        if on { Rectangle().fill(Tone.working).frame(height: 2).offset(y: Space.xs) }
                    }
                }
                .buttonStyle(.plain)
                .foregroundStyle(on ? .primary : .secondary)
                .accessibilityAddTraits(on ? .isSelected : [])
            }
            Spacer(minLength: 0)
        }
        .padding(.bottom, Space.xs)
        .overlay(alignment: .bottom) { Divider() }
    }
}

/// The title, then the PR's state, the repo and what changed in all: "+120 −30 · 4 files".
private struct GitHubViewHead: View {
    @Environment(\.colorScheme) private var scheme
    let view: GitHubView

    var body: some View {
        let palette = ActiveLook.shared.syntax
        VStack(alignment: .leading, spacing: Space.s) {
            Text(view.title).font(.title3.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
            HStack(spacing: Space.s) {
                let (kind, it) = view.issue.map { ("issue", $0) } ?? ("pull", view.pull)
                if let it, let look = GitHub.look(BoardV1.GitHubLink(checks: nil, kind: kind, number: it.number,
                                                                      repo: view.repo, state: it.state, title: it.title)) {
                    let tone = PillText.color(look.tone, dark: scheme == .dark)
                    Label(look.words.capitalized, systemImage: look.icon)
                        .font(.caption.weight(.semibold)).foregroundStyle(tone)
                        .padding(.horizontal, Space.s).padding(.vertical, 3)
                        .background(tone.opacity(Fill.chip), in: Capsule())
                        .accessibilityLabel("\(kind == "issue" ? "Issue" : "PR") \(look.words)")
                }
                Text(where_).font(.callout).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 0)
            }
            if !view.files.isEmpty {
                let added = view.files.reduce(0) { $0 + $1.additions }, removed = view.files.reduce(0) { $0 + $1.deletions }
                HStack(spacing: Space.s) {
                    Text("+\(added)").foregroundStyle(palette.added)
                    Text("\u{2212}\(removed)").foregroundStyle(palette.removed)
                    Text("· \(view.files.count) file\(view.files.count == 1 ? "" : "s")").foregroundStyle(.secondary)
                }
                .font(.callout.monospacedDigit())
                .accessibilityElement(children: .combine)
                .accessibilityLabel("\(added) lines added, \(removed) removed, in \(view.files.count) files")
            }
        }
    }

    /// "pointman-ai/pointman #42", "… @ 69d21dd"
    private var where_: String {
        var parts = [view.repo]
        if let it = view.pull ?? view.issue { parts.append("#\(it.number)") }
        if let ref = view.ref, view.kind != "pull" { parts.append("@ " + (GitHubViewer.isSHA(ref) ? String(ref.prefix(7)) : ref)) }
        return parts.joined(separator: " ")
    }
}

/// A file at a commit with its line numbers, the lines its link points at picked out; a long one
/// shows the part around them, the rest a tap away. `measured` has the first of those lines' top in
/// the panel's content, so the panel can scroll there: their row is inside the box's sideways
/// ScrollView, where ScrollViewReader doesn't reach.
private struct GitHubFileBox: View {
    let file: GitHubView.File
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
private struct GitHubDiffBox: View {
    let file: GitHubView.FileDiff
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
