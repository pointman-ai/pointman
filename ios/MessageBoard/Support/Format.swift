import SwiftUI

enum Kind {
    static func icon(_ kind: String) -> String {
        switch kind {
        case "video": return "film"
        case "image": return "photo"
        case "audio": return "waveform"
        case "page": return "doc.richtext"
        case "model": return "cube.transparent"
        case "document": return "doc.text"
        case "timeline": return "timeline.selection"
        default: return "doc"
        }
    }

    static func label(_ kind: String) -> String {
        switch kind {
        case "page": return "Review page"
        case "model": return "3D"
        case "timeline": return "Resolve cut"
        default: return kind.capitalized
        }
    }

    static func color(_ kind: String) -> Color {
        switch kind {
        case "video": return .blue
        case "image": return .orange
        case "audio": return .pink
        case "page": return .teal
        case "model": return .purple
        case "timeline": return .indigo
        default: return .gray
        }
    }

    static let filters = ["video", "image", "timeline", "model", "audio", "page", "document"]
}

enum Fmt {
    static func timecode(_ seconds: Double?) -> String {
        guard let seconds, seconds.isFinite else { return "–" }
        let s = Int(seconds.rounded(.down))
        return s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s % 3600 / 60, s % 60)
                         : String(format: "%d:%02d", s / 60, s % 60)
    }

    static func bytes(_ n: Int?) -> String {
        guard let n else { return "–" }
        return ByteCountFormatter.string(fromByteCount: Int64(n), countStyle: .file)
    }

    static func ago(_ t: Double?) -> String {
        guard let t, t > 0 else { return "never" }
        let d = Date(timeIntervalSince1970: t)
        if Date().timeIntervalSince(d) < 45 { return "just now" }
        let f = RelativeDateTimeFormatter()
        f.unitsStyle = .short
        return f.localizedString(for: d, relativeTo: Date())
    }

    static func day(_ d: Date) -> String {
        let cal = Calendar.current
        if cal.isDateInToday(d) { return "Today" }
        if cal.isDateInYesterday(d) { return "Yesterday" }
        return d.formatted(.dateTime.weekday(.wide).day().month(.wide))
    }

    static func time(_ d: Date) -> String { d.formatted(date: .omitted, time: .shortened) }

    /// meta keys arrive camel-cased; show them as words
    static func label(forKey key: String) -> String {
        var out = ""
        for ch in key {
            if ch.isUppercase { out += " " + ch.lowercased() } else { out.append(ch) }
        }
        return out.prefix(1).uppercased() + out.dropFirst()
    }
}

/// Agents cite threads by number: "thread 217" in a post links to it (messageboard://thread/217).
enum ThreadRefs {
    private static let ref = try! NSRegularExpression(pattern: #"(?<![\w/])[Tt]hread #?(\d+)\b"#)
    // left alone: `code` and text that's already a [link](…)
    private static let skip = try! NSRegularExpression(pattern: #"(`+)[\s\S]*?\1|\[[^\]\n]*\]\([^)\s]*\)"#)

    static func linkify(_ text: String) -> String {
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        var out = text
        for m in ref.matches(in: text, range: whole).reversed()
        where !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) {
            guard let range = Range(m.range, in: out) else { continue }
            out.replaceSubrange(range, with: "[\(ns.substring(with: m.range))](messageboard://thread/\(ns.substring(with: m.range(at: 1))))")
        }
        return out
    }
}

/// GitHub links read as pills: a bare https://github.com/… URL in a post becomes a short link
/// ("PR #42 · message-board", "charts.py:10–20 · message-board") that the apps draw as a capsule
/// (PillText). Agents are asked to paste full links rather than bare numbers.
enum GitHubLinks {
    struct Link: Equatable {
        let kind: String        // pr, issue, commit, file, folder, branch, release, run, repo
        let label: String
        var icon: String {
            switch kind {
            case "pr": "arrow.triangle.pull"
            case "issue": "exclamationmark.circle"
            case "commit": "circle.circle"
            case "file": "doc.text"
            case "folder": "folder"
            case "branch": "arrow.triangle.branch"
            case "release": "tag"
            case "run": "play.circle"
            default: "shippingbox"
            }
        }
    }

    private static let url = try! NSRegularExpression(pattern: #"(?<![(<\[])https?://github\.com/[^\s)\]>"']+"#)
    // left alone: `code` and text that's already a [link](…)
    private static let skip = try! NSRegularExpression(pattern: #"(`+)[\s\S]*?\1|\[[^\]\n]*\]\([^)\s]*\)"#)

    /// What a GitHub URL points at, or nil for anything else (profiles, settings, gists…).
    static func parse(_ s: String) -> Link? {
        guard let u = URL(string: s), u.host == "github.com" || u.host == "www.github.com" else { return nil }
        let p = u.path.split(separator: "/").map(String.init)
        guard p.count >= 2 else { return nil }
        let repo = p[1]
        let rest = Array(p.dropFirst(2))
        func n(_ i: Int) -> String? { rest.count > i ? rest[i] : nil }
        switch n(0) {
        case nil:
            return Link(kind: "repo", label: repo)
        case "pull":
            guard let num = n(1), Int(num) != nil else { return nil }
            if n(2) == "commits", let sha = n(3) { return Link(kind: "commit", label: "commit \(sha.prefix(7)) · \(repo)") }
            return Link(kind: "pr", label: "PR #\(num) · \(repo)")
        case "issues":
            guard let num = n(1), Int(num) != nil else { return Link(kind: "issue", label: "issues · \(repo)") }
            return Link(kind: "issue", label: "issue #\(num) · \(repo)")
        case "commit":
            guard let sha = n(1) else { return nil }
            return Link(kind: "commit", label: "commit \(sha.prefix(7)) · \(repo)")
        case "blob":
            guard rest.count >= 3 else { return nil }
            var name = rest.last!
            if let lines = u.fragment, let m = lines.wholeMatch(of: /L(\d+)(?:-L(\d+))?/) {
                name += ":\(m.1)" + (m.2.map { "–\($0)" } ?? "")
            }
            return Link(kind: "file", label: "\(name) · \(repo)")
        case "tree":
            guard let ref = n(1) else { return nil }
            return rest.count > 2 ? Link(kind: "folder", label: "\(rest.last!)/ · \(repo)")
                                  : Link(kind: "branch", label: "\(ref) · \(repo)")
        case "releases":
            return Link(kind: "release", label: (n(1) == "tag" ? n(2).map { "\($0) · " } ?? "" : "releases · ") + repo)
        case "actions":
            return Link(kind: "run", label: (n(1) == "runs" ? n(2).map { "run \($0) · " } ?? "" : "actions · ") + repo)
        case "compare":
            return Link(kind: "branch", label: "\(n(1) ?? "compare") · \(repo)")
        default:
            return Link(kind: "repo", label: repo)
        }
    }

    /// Bare GitHub URLs become [short label](url) (code and existing links are left alone).
    static func linkify(_ text: String) -> String {
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        var out = text
        for m in url.matches(in: text, range: whole).reversed()
        where !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) {
            var s = ns.substring(with: m.range)
            while let last = s.last, ".,;:!?".contains(last) { s.removeLast() }     // the sentence's, not the URL's
            guard let link = parse(s),
                  let range = Range(NSRange(location: m.range.location, length: (s as NSString).length), in: out)
            else { continue }
            out.replaceSubrange(range, with: "[\(link.label)](\(s))")
        }
        return out
    }
}

/// A post's text with its GitHub links drawn as capsules, each with an icon for what it points at.
/// TextRenderer (iOS 18 / macOS 15) draws a capsule behind the runs of each link, line by line, so
/// a pill wraps with the sentence and stays a tappable link.
enum PillText {
    struct Pill: TextAttribute { let id: Int }

    static func text(_ attributed: AttributedString) -> Text {
        var out = Text("")
        var id = 0
        for (url, range) in attributed.runs[\.link] {
            let piece = Text(AttributedString(attributed[range]))
            guard let url, let link = GitHubLinks.parse(url.absoluteString) else {
                out = out + piece
                continue
            }
            id += 1
            let pill = Pill(id: id)
            out = out + Text("\u{2009}\(Image(systemName: link.icon))\u{2009}").font(.caption).customAttribute(pill)
                + piece.customAttribute(pill) + Text("\u{2009}").customAttribute(pill)
        }
        return out
    }

    struct Renderer: TextRenderer {
        func draw(layout: Text.Layout, in ctx: inout GraphicsContext) {
            for line in layout {
                var boxes: [Int: CGRect] = [:]
                for run in line {
                    guard let pill = run[Pill.self] else { continue }
                    let r = run.typographicBounds.rect
                    boxes[pill.id] = boxes[pill.id].map { $0.union(r) } ?? r
                }
                for box in boxes.values {
                    ctx.fill(Capsule().path(in: box.insetBy(dx: -1, dy: -1)), with: .color(Color.accentColor.opacity(0.14)))
                }
                for run in line { ctx.draw(run) }
            }
        }
    }
}

struct KindBadge: View {
    let kind: String
    var body: some View {
        Label(Kind.label(kind), systemImage: Kind.icon(kind))
            .font(.caption2.weight(.semibold))
            .padding(.horizontal, 7).padding(.vertical, 3)
            .background(.ultraThinMaterial, in: Capsule())
            .foregroundStyle(.primary)
    }
}

struct StatusDot: View {
    let online: Bool
    var body: some View {
        Circle().fill(online ? Color.green : Color.secondary.opacity(0.6)).frame(width: 8, height: 8)
    }
}

extension View {
    /// Fill a box of the given aspect ratio, cropping whatever overflows, without
    /// letting a fill-mode image widen its container.
    func fillBox(_ aspect: CGFloat) -> some View {
        // clipped for taps too: a wide picture filling a square mustn't catch its neighbour's taps
        Color.clear.aspectRatio(aspect, contentMode: .fit).overlay { self }.clipped().contentShape(Rectangle())
    }
}
