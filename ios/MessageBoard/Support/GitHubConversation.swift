import SwiftUI

// A PR's or an issue's conversation as the `github` extension's view pane draws it (PaneBlocksView's
// `timeline` block; the app's own viewer is gone: James, 5179 [5635]): cards as GitHub draws a comment,
// and bodies of GitHub's markdown drawn as a post's are (PostSegments, MessageText) once GitHubMarkdown
// has turned what posts don't draw (headings, HTML comments and tags, task boxes, images) into what they do.

enum GitHubTimeline {
    /// GitHub's times, ISO 8601 with or without fractions of a second.
    static func date(_ s: String?) -> Date? {
        guard let s else { return nil }
        return (try? Date(s, strategy: .iso8601)) ?? (try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(s))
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

/// A body of GitHub markdown, as a post's text, tables and code are drawn.
struct GitHubMarkdownBody: View {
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
struct GitHubCard<Header: View, Content: View>: View {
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
