import SwiftUI

// A PR's or an issue's conversation in the GitHub viewer (James, 649 [4500]; GitHubViewer.swift's
// Conversation tab): the description, then the comments, reviews and comments on lines, oldest first,
// as GitHub draws them. A review's comments on lines sit under it, each with the lines of the diff it's
// about, and a reply sits under the comment it answers. Bodies are GitHub's markdown, drawn as a post's
// are (PostSegments, MessageText) once GitHubMarkdown has turned what posts don't draw (headings, HTML
// comments and tags, task boxes, images) into what they do.

enum GitHubTimeline {
    typealias Comment = GitHubView.Thread.Comment
    typealias Review = GitHubView.Thread.Review
    typealias LineComment = GitHubView.Thread.LineComment

    /// A comment on a line of the diff, and the replies to it.
    struct Lines: Equatable {
        var comments: [LineComment]
        var path: String? { comments.first?.path }
        var line: Int? { comments.first?.line }
    }

    enum Entry: Equatable {
        case comment(Comment)
        /// a review, with the comments on lines made in it
        case review(Review, [Lines])
        /// comments on lines no review here was found for
        case lines(Lines)

        /// the anchors of what it shows: its own, and those of the comments on lines in it
        var anchors: [String] {
            switch self {
            case .comment(let c): [GitHubTimeline.anchor(c.url)].compactMap { $0 }
            case .review(let r, let lines): ([r.url] + lines.flatMap { $0.comments.map(\.url) }).compactMap(GitHubTimeline.anchor)
            case .lines(let l): l.comments.map(\.url).compactMap(GitHubTimeline.anchor)
            }
        }
    }

    /// The entries with the ids the view knows them by: their first anchor, or their place.
    static func keyed(_ entries: [Entry]) -> [(key: String, entry: Entry)] {
        entries.enumerated().map { (i, e) in (e.anchors.first ?? "entry-\(i)", e) }
    }

    /// The id of the entry a link's fragment (#issuecomment-1, #discussion_r3…) is in, to scroll to it.
    static func target(_ entries: [Entry], fragment: String?) -> String? {
        guard let anchor = anchor(fragment) else { return nil }
        return keyed(entries).first { $0.entry.anchors.contains(anchor) }?.key
    }

    /// The conversation after its description, oldest first. A comment on a line goes under the review
    /// it was made in: the one the view names, else its author's first review submitted since. A
    /// reply goes under the comment it answers, so a review made only of replies has nothing left to
    /// show and is left out, as on GitHub; so is a review not yet submitted.
    static func entries(_ thread: GitHubView.Thread) -> [Entry] {
        let reviews = thread.reviews.filter { $0.state != "PENDING" }
        var under: [[Lines]] = Array(repeating: [], count: reviews.count)
        var alone: [Lines] = []
        for lines in threads(thread.reviewComments) {
            guard let first = lines.comments.first else { continue }
            if let i = review(of: first, in: reviews) { under[i].append(lines) } else { alone.append(lines) }
        }
        var dated: [(at: Date?, entry: Entry)] = thread.comments.map { (date($0.createdAt), .comment($0)) }
        for (i, r) in reviews.enumerated() {
            let said = !(r.body ?? "").trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            guard said || !under[i].isEmpty || r.state != "COMMENTED" else { continue }
            dated.append((date(r.submittedAt), .review(r, under[i])))
        }
        dated += alone.map { (date($0.comments.first?.createdAt), .lines($0)) }
        return dated.enumerated().sorted { a, b in
            switch (a.element.at, b.element.at) {
            case let (x?, y?) where x != y: x < y
            case (_?, nil): true
            case (nil, _?): false
            default: a.offset < b.offset
            }
        }.map(\.element.entry)
    }

    /// Comments on lines as threads: each one that answers none starts one, and the replies follow it.
    static func threads(_ comments: [LineComment]) -> [Lines] {
        var out: [Lines] = []
        var at: [Int: Int] = [:]                        // a comment's id: its thread
        for c in comments {
            if let parent = c.inReplyTo, let i = at[parent] {
                out[i].comments.append(c)
                if let id = id(c.url) { at[id] = i }
                continue
            }
            if let id = id(c.url) { at[id] = out.count }
            out.append(Lines(comments: [c]))
        }
        return out
    }

    /// The review a comment on a line was made in, by its index.
    private static func review(of c: LineComment, in reviews: [Review]) -> Int? {
        if let named = c.review { return reviews.firstIndex { id($0.url) == named } }
        guard let made = date(c.createdAt) else { return nil }
        return reviews.indices.filter { reviews[$0].author == c.author }
            .compactMap { i in date(reviews[i].submittedAt).map { (i, $0) } }
            .filter { $0.1 >= made.addingTimeInterval(-2) }
            .min { $0.1 < $1.1 }?.0
    }

    /// The part of a GitHub link (or its fragment) that names a comment, a review or a comment on a
    /// line: "issuecomment-1", "pullrequestreview-2", "discussion_r3".
    static func anchor(_ link: String?) -> String? {
        guard let link else { return nil }
        let part = link.split(separator: "#", omittingEmptySubsequences: false).last.map(String.init) ?? link
        return part.wholeMatch(of: /(?:issuecomment-|pullrequestreview-|discussion_r)\d+/) != nil ? part : nil
    }

    /// The id in an anchor: 3 for …#discussion_r3.
    static func id(_ link: String?) -> Int? {
        guard let anchor = anchor(link), let m = anchor.firstMatch(of: /\d+$/) else { return nil }
        return Int(m.0)
    }

    static func date(_ s: String?) -> Date? {
        guard let s else { return nil }
        return (try? Date(s, strategy: .iso8601)) ?? (try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(s))
    }

    /// The few lines of the diff a comment on a line is about: up to `context` lines ending at it, in
    /// its hunk. Empty when the diff doesn't have it (an outdated comment, a file too big for a diff).
    static func snippet(_ diff: [DiffLine], line: Int?, context: Int = 4) -> [DiffLine] {
        guard let line else { return [] }
        let hit = diff.lastIndex { $0.new == line && $0.kind != .removed } ?? diff.lastIndex { $0.old == line && $0.kind == .removed }
        guard let hit else { return [] }
        var from = hit
        while from > 0, hit - from < context - 1, diff[from - 1].kind != .hunk { from -= 1 }
        return Array(diff[from...hit])
    }
}

/// GitHub's markdown as a post draws it: headings bold, lists with bullets, task boxes ☐ and ☑, quotes
/// with a bar, images and HTML's tags as links or their words, comments (<!-- -->) gone. Fenced code is
/// left as it is.
enum GitHubMarkdown {
    static func prepare(_ body: String?) -> String {
        guard let body else { return "" }
        let text = body.replacingOccurrences(of: "\r\n", with: "\n").replacing(/<!--[\s\S]*?-->/, with: "")
        var out: [String] = []
        var fence: String?
        for line in text.components(separatedBy: "\n") {
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            if let open = fence {
                if trimmed.hasPrefix(open) { fence = nil }
                out.append(line)
            } else if trimmed.hasPrefix("```") || trimmed.hasPrefix("~~~") {
                fence = String(trimmed.prefix(3))
                out.append(line)
            } else {
                out.append(prose(line))
            }
        }
        var joined = out.joined(separator: "\n")
        while joined.contains("\n\n\n") { joined = joined.replacingOccurrences(of: "\n\n\n", with: "\n\n") }
        return joined.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// One line outside fenced code.
    static func prose(_ line: String) -> String {
        var s = line
        if s.wholeMatch(of: /\s*(?:(?:-\s*){3,}|(?:\*\s*){3,}|(?:_\s*){3,})/) != nil { return "" }      // a rule
        if let m = s.wholeMatch(of: /\s{0,3}#{1,6}\s+(.*?)\s*#*\s*/) { return m.1.isEmpty ? "" : "**\(m.1)**" }
        s = s.replacing(/^(\s*)[-*+]\s+\[\s\]\s+/, with: { "\($0.1)☐ " })
        s = s.replacing(/^(\s*)[-*+]\s+\[[xX]\]\s+/, with: { "\($0.1)☑ " })
        s = s.replacing(/^(\s*)[-*+]\s+/, with: { "\($0.1)• " })
        s = s.replacing(/^\s*>\s?/, with: "▎ ")
        s = s.replacing(/!\[([^\]]*)\]\(([^)\s]+)[^)]*\)/, with: { "[\($0.1.isEmpty ? "image" : $0.1)](\($0.2))" })
        s = s.replacing(/(?i)<img\b[^>]*?\bsrc="([^"]+)"[^>]*>/, with: { "[image](\($0.1))" })
        s = s.replacing(/(?i)<br\s*\/?>/, with: " ")
        s = s.replacing(/(?i)<a\b[^>]*?\bhref="([^"]+)"[^>]*>(.*?)<\/a>/, with: { m in
            let words = m.2.replacing(/<[^>]+>/, with: "").trimmingCharacters(in: .whitespaces)
            return "[\(words.isEmpty ? String(m.1) : words)](\(m.1))"
        })
        s = s.replacing(/(?i)<code>(.*?)<\/code>/, with: { "`\($0.1)`" })
        s = s.replacing(/(?i)<li\b[^>]*>\s*/, with: "• ")
        s = s.replacing(/(?i)<\/?(?:details|p|div|span|sub|sup|b|i|em|strong|kbd|picture|source|center|h[1-6]|table|thead|tbody|tfoot|tr|td|th|ul|ol|li|pre|code|a|hr|blockquote)\b[^>]*>/, with: " ")
        s = s.replacing(/&nbsp;/, with: " ").replacing(/&lt;/, with: "<").replacing(/&gt;/, with: ">").replacing(/&amp;/, with: "&")
        s = s.replacing(/(?i)<summary\b[^>]*>(.*?)<\/summary>/, with: { m in
            let words = m.1.trimmingCharacters(in: .whitespaces)
            return words.isEmpty ? "" : "**\(words)**"
        })
        s = s.replacing(/(?i)<\/?summary\b[^>]*>/, with: "")
        let indent = String(line.prefix { $0 == " " || $0 == "\t" })     // the line's own; the tags' spaces go
        let rest = s.trimmingCharacters(in: .whitespaces).replacing(/\ {2,}/, with: " ")
        return rest.isEmpty ? "" : indent + rest
    }
}

// MARK: - the views

/// The Conversation tab: the description, then the timeline. Its parts sit straight in the viewer's
/// lazy stack, so a long conversation draws as it scrolls.
struct GitHubConversation: View {
    let thread: GitHubView.Thread
    let isPull: Bool
    /// the PR's diffs by path, for the lines a comment on a line is about
    var diffs: [String: [DiffLine]] = [:]

    var body: some View {
        let entries = GitHubTimeline.entries(thread)
        Group {
            GitHubCommentCard(author: thread.author, verb: isPull ? "opened this PR" : "opened this issue",
                              at: thread.createdAt, url: thread.url, markdown: thread.body, empty: "No description provided.")
            ForEach(GitHubTimeline.keyed(entries), id: \.key) { item in       // keyed, so a link to one scrolls there
                switch item.entry {
                case .comment(let c):
                    GitHubCommentCard(author: c.author, verb: "commented", at: c.createdAt, url: c.url, markdown: c.body)
                case .review(let r, let lines):
                    GitHubReviewItem(review: r, lines: lines, diffs: diffs)
                case .lines(let lines):
                    GitHubLinesCard(lines: lines, diff: lines.path.flatMap { diffs[$0] } ?? [])
                }
            }
            if entries.isEmpty {
                Text("No comments yet.").font(.callout).foregroundStyle(.secondary)
            }
        }
    }
}

/// Who wrote it, what they did and when ("3 days ago", the date on hover, a click opens it on GitHub).
private struct GitHubByline: View {
    let author: String?
    let verb: String
    let at: String?
    let url: String?

    var body: some View {
        HStack(spacing: Space.s) {
            GitHubAvatar(login: author)
            (Text(author ?? "ghost").fontWeight(.semibold) + Text(" \(verb)").foregroundStyle(.secondary))
                .lineLimit(1)
            if let when = GitHubTimeline.date(at) {
                Button {
                    if let url, let u = URL(string: url) { GitHubViewer.openOutside(u) }
                } label: {
                    Text(Fmt.ago(when.timeIntervalSince1970)).foregroundStyle(.secondary)
                }
                .buttonStyle(.plain)
                .help("\(when.formatted(date: .abbreviated, time: .shortened)): open on GitHub")
                .disabled(url == nil)
            }
            Spacer(minLength: 0)
        }
        .font(.callout)
    }
}

/// A login's GitHub picture, or its first letter while that loads (or where there's none: a bot).
private struct GitHubAvatar: View {
    let login: String?
    var size: CGFloat = 20

    var body: some View {
        let initial = Text(String((login ?? "?").prefix(1)).uppercased())
            .font(.system(size: size * 0.5, weight: .semibold)).foregroundStyle(.secondary)
            .frame(width: size, height: size)
            .background(Color.primary.opacity(0.1), in: Circle())
        if let login, login.wholeMatch(of: /[A-Za-z0-9-]{1,39}/) != nil,
           let url = URL(string: "https://github.com/\(login).png?size=\(Int(size * 2))") {
            AsyncImage(url: url) { image in
                image.resizable().scaledToFill().frame(width: size, height: size).clipShape(Circle())
            } placeholder: {
                initial
            }
            .accessibilityHidden(true)
        } else {
            initial.accessibilityHidden(true)
        }
    }
}

/// A body of GitHub markdown, as a post's text, tables and code are drawn.
private struct GitHubMarkdownBody: View {
    let text: String

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            ForEach(Array(PostSegments.split(text).enumerated()), id: \.offset) { _, part in
                switch part {
                case .text(let t): MessageText(text: t)
                case .table(let table): PostTable(table: table, rows: nil)
                case .code(let code): PostCode(code: code, lines: nil)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// A card on the theme's surface, its header on the track's fill, as GitHub draws a comment.
private struct GitHubCard<Header: View, Content: View>: View {
    @ViewBuilder var header: Header
    @ViewBuilder var content: Content

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            header
                .padding(.horizontal, Space.s).padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(LookTrack())
            content
        }
        .background(LookSurface(), in: shape)
        .overlay(shape.strokeBorder(LookEdge()))
        .clipShape(shape)
    }
}

/// The description or a comment: its byline, then its body.
private struct GitHubCommentCard: View {
    let author: String?
    let verb: String
    let at: String?
    let url: String?
    let markdown: String?
    var empty: String? = nil

    var body: some View {
        let text = GitHubMarkdown.prepare(markdown)
        GitHubCard {
            GitHubByline(author: author, verb: verb, at: at, url: url)
        } content: {
            Group {
                if text.isEmpty {
                    Text(empty ?? "No words.").italic().foregroundStyle(.secondary)
                } else {
                    GitHubMarkdownBody(text: text)
                }
            }
            .padding(Space.m)
        }
    }
}

/// A review: who, what they decided and when, its words if it has any, then its comments on lines.
private struct GitHubReviewItem: View {
    @Environment(\.colorScheme) private var scheme
    let review: GitHubView.Thread.Review
    let lines: [GitHubTimeline.Lines]
    let diffs: [String: [DiffLine]]

    var body: some View {
        let look = Self.look(review.state)
        let tone = look.tone.map { PillText.color($0, dark: scheme == .dark) } ?? .secondary
        let text = GitHubMarkdown.prepare(review.body)
        let byline = HStack(spacing: Space.s) {
            Image(systemName: look.icon).foregroundStyle(tone)
            GitHubByline(author: review.author, verb: look.words, at: review.submittedAt, url: review.url)
        }
        VStack(alignment: .leading, spacing: Space.s) {
            if text.isEmpty {
                byline.padding(.horizontal, Space.s)
            } else {
                GitHubCard { byline } content: { GitHubMarkdownBody(text: text).padding(Space.m) }
            }
            ForEach(Array(lines.enumerated()), id: \.offset) { _, l in
                GitHubLinesCard(lines: l, diff: l.path.flatMap { diffs[$0] } ?? [])
            }
            .padding(.leading, Space.l)
        }
    }

    /// The icon, the tone (PillText's) and the words for a review's state.
    static func look(_ state: String?) -> (icon: String, tone: String?, words: String) {
        switch state {
        case "APPROVED": ("checkmark.circle.fill", "open", "approved these changes")
        case "CHANGES_REQUESTED": ("plusminus.circle.fill", "closed", "requested changes")
        case "DISMISSED": ("xmark.circle", nil, "reviewed (dismissed)")
        default: ("eye.circle", nil, "reviewed")
        }
    }
}

/// Comments on a line: the file and line, the lines of the diff they're about, then each comment.
private struct GitHubLinesCard: View {
    let lines: GitHubTimeline.Lines
    let diff: [DiffLine]

    var body: some View {
        let snippet = GitHubTimeline.snippet(diff, line: lines.line)
        let palette = ActiveLook.shared.syntax
        let language = lines.path.flatMap { GitHubViewer.language(path: $0, hint: nil) }
        let digits = String(snippet.reduce(0) { max($0, $1.old ?? 0, $1.new ?? 0) }).count
        GitHubCard {
            HStack(spacing: Space.s) {
                Image(systemName: "text.bubble").foregroundStyle(.secondary)
                Text(verbatim: lines.path ?? "a file").font(GitHubViewer.font.weight(.semibold))
                    .lineLimit(1).truncationMode(.head)
                Spacer(minLength: Space.s)
                if let line = lines.line {
                    Text("line \(line)").font(.caption.weight(.medium)).foregroundStyle(.secondary)
                }
            }
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                if !snippet.isEmpty {
                    ScrollView(.horizontal) {
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(snippet) { GitHubDiffRow(line: $0, digits: digits, language: language, palette: palette) }
                        }
                        .fixedSize(horizontal: true, vertical: false)
                    }
                    .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
                    Divider()
                }
                ForEach(Array(lines.comments.enumerated()), id: \.offset) { i, c in
                    if i > 0 { Divider().padding(.leading, Space.m) }
                    VStack(alignment: .leading, spacing: Space.s) {
                        GitHubByline(author: c.author, verb: i == 0 ? "commented" : "replied", at: c.createdAt, url: c.url)
                        let text = GitHubMarkdown.prepare(c.body)
                        if !text.isEmpty { GitHubMarkdownBody(text: text) }
                    }
                    .padding(Space.m)
                }
            }
        }
    }
}
