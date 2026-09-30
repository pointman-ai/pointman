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
