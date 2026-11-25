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
        // a link's t=1e19 (or a file's duration) past what an Int holds trapped as the post was drawn (iobugs)
        guard let seconds, seconds.isFinite, abs(seconds) < 1e9 else { return "–" }
        let s = Int(seconds.rounded(.down))
        return s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s % 3600 / 60, s % 60)
                         : String(format: "%d:%02d", s / 60, s % 60)
    }

    static func bytes(_ n: Int?) -> String {
        guard let n else { return "–" }
        return ByteCountFormatter.string(fromByteCount: Int64(n), countStyle: .file)
    }

    /// "1 hr ago", its words held together (no-break spaces): at a line's end it broke as "· 1" over "hr ago"
    static func ago(_ t: Double?) -> String {
        guard let t, t > 0 else { return "never" }
        let d = Date(timeIntervalSince1970: t)
        if Date().timeIntervalSince(d) < 45 { return "just\u{00A0}now" }
        let f = RelativeDateTimeFormatter()
        f.unitsStyle = .short
        return f.localizedString(for: d, relativeTo: Date()).replacingOccurrences(of: " ", with: "\u{00A0}")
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

/// What every link pass leaves alone: `code`, and text that's already a [link](…), whose label may hold escaped
/// brackets (a board link's "↗ channel 7991 · \[8894\]"): skipping only to the first ], the channel pass linked
/// "channel 7991" inside it again and the post showed the raw Markdown (James, channel 649 [9103]).
enum LinkSkip {
    static let pattern = #"(`+)[\s\S]*?\1|\[(?:\\.|[^\]\\\n])*\]\([^)\s]*\)"#
}

/// A web address written without its https:// ("spacesheep.dev/settings/api-keys") is a link too (James, channel
/// 1018 [9947]): a lowercase name with a dot, a top-level domain of letters, then a path. The path is what tells it
/// from a file (Format.swift), a setting (app.today) or an event (today.updated), and the lowercase from a folder
/// (Pointman.app/Contents); a folder's own endings (.xcodeproj/, .git/) never are. https:// and www. ones the
/// Markdown parser links itself; text in `code`, in a link or in another URL is left alone.
enum BareLinks {
    private static let bare = try! NSRegularExpression(
        pattern: #"(?<![\w@/.:=?&#~<-])(?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+([a-z]{2,24})/[^\s)\]>"'`]*"#)
    private static let folders: Set<String> = ["xcodeproj", "xcworkspace", "xcassets", "xctest", "framework", "bundle",
                                               "lproj", "noindex", "git", "appex", "docc", "dsym", "playground"]
    // left alone: `code`, text that's already a [link](…), and any URL with a scheme
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern + #"|[A-Za-z][A-Za-z0-9+.-]*://[^\s)\]>]*"#)

    static func linkify(_ text: String) -> String {
        guard text.contains("/"), text.contains(".") else { return text }
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        var out = text
        for m in bare.matches(in: text, range: whole).reversed()
        where !folders.contains(ns.substring(with: m.range(at: 1)))
            && !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) {
            var written = ns.substring(with: m.range)
            while let last = written.last, ".,;:!?".contains(last) { written.removeLast() }   // the sentence's, not the link's
            let at = NSRange(location: m.range.location, length: (written as NSString).length)
            guard let range = Range(at, in: out) else { continue }
            out.replaceSubrange(range, with: "[\(written)](https://\(written))")
        }
        return out
    }
}

/// Times a post writes in UTC ("11:30 UTC", "27 Oct 11:30 UTC", 2026-10-27T11:30:00Z) drawn in the reader's own time
/// zone (MB-690; James, channel 649 [24188]): each becomes a link that reads in local time, and a tap on it says it as
/// written. A bare time ("10:30") stays, since it could be anyone's clock. Only the drawing changes: the words, a
/// copy, search and agents keep what was written. Text in `code` or in a link is left alone.
enum LocalTimes {
    private static let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
    private static let pattern: NSRegularExpression = {
        let mon = months.joined(separator: "|")
        // 1–6: an ISO time at UTC; 7–8 a day before, 9–11 the time, 12–13 a day after, of one marked UTC
        return try! NSRegularExpression(pattern:
            #"(?<![\w:./-])(\d{4})-(\d{2})-(\d{2})[T ](\d{2}):(\d{2})(?::(\d{2}))?(?:\.\d+)?(?:Z|\+00:?00)(?![\w:])"#
            + #"|(?<![\w:.-])(?:(\d{1,2}) (\#(mon)) )?(\d{1,2}):(\d{2})(?::(\d{2}))? ?UTC(?: (\d{1,2}) (\#(mon))\b)?(?!\w)"#)
    }()
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern + #"|[A-Za-z][A-Za-z0-9+.-]*://[^\s)\]>]*"#)
    private static let utc: Calendar = { var c = Calendar(identifier: .gregorian); c.timeZone = .gmt; return c }()

    /// One time found: where it is, as written, the moment it names, and whether it's drawn with its seconds: only when
    /// they aren't :00 (MB-769: "11:30:00Z" reads 19:30, and "+00:00" is the zone, not seconds).
    struct Found: Equatable {
        let range: NSRange
        let written: String
        let at: Date
        var seconds = false
    }

    /// The UTC times in `text`, each resolved against `posted` (the post's time; a time with no day is on its UTC day,
    /// unless that's more than 12 hours from it, then on the day before or after).
    static func find(_ text: String, posted: Date) -> [Found] {
        guard text.contains("UTC") || text.contains("Z") || text.contains("+00") else { return [] }
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        return pattern.matches(in: text, range: whole).compactMap { m in
            guard !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) else { return nil }
            func n(_ i: Int) -> Int? { m.range(at: i).location == NSNotFound ? nil : Int(ns.substring(with: m.range(at: i))) }
            func month(_ i: Int) -> Int? {
                m.range(at: i).location == NSNotFound ? nil : months.firstIndex(of: ns.substring(with: m.range(at: i))).map { $0 + 1 }
            }
            var c = DateComponents()
            if let year = n(1) {
                (c.year, c.month, c.day, c.hour, c.minute, c.second) = (year, n(2), n(3), n(4), n(5), n(6) ?? 0)
            } else {
                (c.hour, c.minute, c.second) = (n(9), n(10), n(11) ?? 0)
                let day = n(7) ?? n(12), mon = month(8) ?? month(13)
                let p = utc.dateComponents([.year, .month, .day], from: posted)
                (c.year, c.month, c.day) = (p.year, mon ?? p.month, day ?? p.day)
                guard let hour = c.hour, hour < 24, let minute = c.minute, minute < 60, var at = utc.date(from: c) else { return nil }
                if day == nil {                                       // the nearest of its day, the day before and after
                    if at.timeIntervalSince(posted) > 12 * 3600 { at = at.addingTimeInterval(-86_400) }
                    else if posted.timeIntervalSince(at) > 12 * 3600 { at = at.addingTimeInterval(86_400) }
                } else if abs(at.timeIntervalSince(posted)) > 183 * 86_400, let y = c.year {   // "2 Jan" written in late December
                    c.year = at > posted ? y - 1 : y + 1
                    at = utc.date(from: c) ?? at
                }
                return Found(range: m.range, written: ns.substring(with: m.range), at: at, seconds: (c.second ?? 0) != 0)
            }
            guard let hour = c.hour, hour < 24, let minute = c.minute, minute < 60, let at = utc.date(from: c) else { return nil }
            return Found(range: m.range, written: ns.substring(with: m.range), at: at, seconds: (c.second ?? 0) != 0)
        }
    }

    /// How a time reads where you are: "19:30"; "Wed 07:30" on another day than the post's, here; "3 Nov 19:30" more
    /// than six days from it. Seconds when it was written with ones that aren't :00. The hour's digits and the space
    /// before AM/PM are the locale's, so they differ between iOS versions ("1:00" or "01:00").
    static func shown(_ at: Date, posted: Date, seconds: Bool = false, zone: TimeZone = .current, locale: Locale = .current) -> String {
        var here = Calendar(identifier: .gregorian)
        here.timeZone = zone
        var time = Date.FormatStyle(locale: locale, timeZone: zone).hour(.defaultDigits(amPM: .abbreviated)).minute(.twoDigits)
        if seconds { time = time.second(.twoDigits) }
        let clock = at.formatted(time)
        if here.isDate(at, inSameDayAs: posted) { return clock }
        if abs(at.timeIntervalSince(posted)) <= 6 * 86_400 {
            return at.formatted(Date.FormatStyle(locale: locale, timeZone: zone).weekday(.abbreviated)) + " " + clock
        }
        return at.formatted(Date.FormatStyle(locale: locale, timeZone: zone).day().month(.abbreviated)) + " " + clock
    }

    /// The text with each UTC time a link that reads in `zone`: [19:30](pointman://time?as=11%3A30%20UTC).
    static func linkify(_ text: String, posted: Date?, zone: TimeZone = .current, locale: Locale = .current) -> String {
        guard let posted else { return text }
        var out = text
        for f in find(text, posted: posted).reversed() {
            guard let range = Range(f.range, in: out) else { continue }
            var link = URLComponents()
            (link.scheme, link.host) = ("pointman", "time")
            link.queryItems = [URLQueryItem(name: "as", value: f.written), URLQueryItem(name: "at", value: f.at.ISO8601Format())]
            guard let url = link.url else { continue }
            out.replaceSubrange(range, with: "[\(shown(f.at, posted: posted, seconds: f.seconds, zone: zone, locale: locale))](\(url.absoluteString))")
        }
        return out
    }

    /// The text with its UTC times as they read where you are, without links: a chart's cells.
    static func plain(_ text: String, posted: Date?, zone: TimeZone = .current, locale: Locale = .current) -> String {
        guard let posted else { return text }
        var out = text
        for f in find(text, posted: posted).reversed() {
            guard let range = Range(f.range, in: out) else { continue }
            out.replaceSubrange(range, with: shown(f.at, posted: posted, seconds: f.seconds, zone: zone, locale: locale))
        }
        return out
    }

    /// A drawn time's link, tapped: what was written ("Written as 11:30 UTC"), else nil (not one).
    static func written(_ url: URL) -> String? {
        guard AppModel.schemes.contains(url.scheme ?? ""), url.host == "time",
              let as_ = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?.first(where: { $0.name == "as" })?.value
        else { return nil }
        return "Written as \(as_)"
    }
}

extension EnvironmentValues {
    /// the time of the post being drawn: its UTC times are drawn in the reader's zone (LocalTimes, MB-690)
    @Entry var postedAt: Date? = nil
}

/// Agents cite channels and posts by number: "channel 217" in a post links to the channel
/// (messageboard://channel/217), and "[2578]", the way get_thread shows a post, to that post
/// (messageboard://message/2578), which opens its channel there.
enum ChannelRefs {
    private static let ref = try! NSRegularExpression(pattern: #"(?<![\w/])[Tt]hread #?(\d+)\b"#)
    // a number alone in brackets, not a [link](…), a reference link's [a][b], an escaped \[1\] or an index like rows[2]
    private static let post = try! NSRegularExpression(pattern: #"(?<![\w\\\[\]])\[([1-9]\d*)\](?![(\[\]])"#)
    // left alone: `code` and text that's already a [link](…)
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern)

    static func linkify(_ text: String) -> String {
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        let refs = ref.matches(in: text, range: whole).map { ($0, "thread") }
            + post.matches(in: text, range: whole).map { ($0, "message") }
        var out = text
        for (m, kind) in refs.sorted(by: { $0.0.range.location > $1.0.range.location })
        where !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) {
            guard let range = Range(m.range, in: out) else { continue }
            let label = ns.substring(with: m.range).replacingOccurrences(of: "[", with: "\\[")
                .replacingOccurrences(of: "]", with: "\\]")
            out.replaceSubrange(range, with: "[\(label)](messageboard://\(kind)/\(ns.substring(with: m.range(at: 1))))")
        }
        return out
    }
}

/// A task's ref in a post (MB-123) is a link to the task (James, channel 649 [3774]), for the
/// workspace's own project keys only, so UTF-8 or SHA-256 stay as they are. Code and links are left
/// alone, and so is a ref inside a URL. The keys are kept across launches, for the posts drawn before
/// the projects load (ProjectsModel.loadProjects).
enum TaskRefs {
    nonisolated(unsafe) static var keys: Set<String> = Set(UserDefaults.standard.stringArray(forKey: "projectKeys") ?? [])

    static func learn(_ new: Set<String>) {
        guard new != keys, !new.isEmpty else { return }
        keys = new
        UserDefaults.standard.set(new.sorted(), forKey: "projectKeys")
    }

    private static let ref = try! NSRegularExpression(pattern: #"(?<![\w/\[#=?&.:-])([A-Z][A-Z0-9]{0,9})-([1-9]\d{0,5})(?![\w-])"#)
    // left alone: `code` and text that's already a [link](…)
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern)

    static func linkify(_ text: String, keys: Set<String> = TaskRefs.keys) -> String {
        guard !keys.isEmpty, text.contains("-") else { return text }
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        var out = text
        for m in ref.matches(in: text, range: whole).reversed()
        where keys.contains(ns.substring(with: m.range(at: 1)))
            && !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) {
            guard let range = Range(m.range, in: out) else { continue }
            let r = ns.substring(with: m.range)
            out.replaceSubrange(range, with: "[\(r)](pointman://item/\(r))")
        }
        return out
    }

    /// The task refs a text links, in order, each once ("Needs MB-12, then MB-14" → MB-12, MB-14).
    static func refs(in text: String, keys: Set<String> = TaskRefs.keys) -> [String] {
        var seen = Set<String>()
        return linkify(text, keys: keys).matches(of: /\]\(pointman:\/\/item\/([A-Z][A-Z0-9]*-\d+)\)/)
            .map { String($0.1) }.filter { seen.insert($0).inserted }
    }
}

/// A board link pasted as it is (a post's Copy Link: pointman://channel/2318?post=3075) reads as a
/// short one you can tap, "↗ Core Telemetry · [3075]", with the channel's title when the app has loaded
/// it, and its channel first when that's another one: "↗ #mb › Core Telemetry · [3075]" (MB-228, MB-236;
/// James, channel 1018 [3162], [3285]: [3075] as agents write it). Files' links have their own (MessageText.linkify).
enum BoardLinks {
    /// A channel the app has loaded, for links to it.
    struct Place: Equatable {
        let title: String
        let oldChannel: Int
    }

    private static let url = try! NSRegularExpression(
        pattern: #"(?<![\w(<\[/])(?:pointman|messageboard|dailies)://(?:thread|message|channel|member|item|project|machine|run|extension|pane|call|job|approval|needs|terminal)/[^\s)\]>"'`]+"#)
    // left alone: `code` and text that's already a [link](…)
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern)

    /// What a link reads as, or nil for one the apps don't open. `channel` gives a channel the app has
    /// loaded, `here` the channel of the post the link is in, and `channel` a channel's name.
    static func label(_ link: String, channel: (Int) -> Place? = { _ in nil }, here: Int? = nil,
                      oldChannel: (Int) -> String? = oldChannelName) -> String? {
        guard let url = URL(string: link), let route = AppModel.route(for: url) else { return nil }
        switch route {
        case .channel(let id, let focus) where url.host == "message":
            return "[\(focus ?? id)]"
        case .channel(let id, let focus):
            let place = channel(id)
            var name = place?.title ?? "thread \(id)"
            if let place, let here, place.oldChannel != here, let c = oldChannel(place.oldChannel) { name = "\(c) › \(name)" }
            return focus.map { "\(name)\u{00A0}·\u{00A0}[\($0)]" } ?? name     // the post stays with the channel's name
        case .oldChannel(let id, _):
            return oldChannel(id) ?? "channel \(id)"
        case .profile(let handle):
            return "@\(handle)"
        case .machine(let name):
            return name
        // every other kind by its id (MB-660); a secret's pointer stays SecretChips' chip
        case .item(let ref), .run(let ref), .ext(let ref), .pane(let ref), .call(let ref), .job(let ref), .approval(let ref),
             .terminal(let ref):
            return ref
        case .project(let key, _):
            return key
        case .needs(let path):
            return "Needs you · " + (path.split(separator: "/").last.map(String.init) ?? path)
        default:
            return nil
        }
    }

    /// "#general", or a DM's title, once the app has its channels.
    static func oldChannelName(_ id: Int) -> String? {
        Directory.shared.oldChannel(id).map { $0.isDM ? $0.title : "#\($0.name ?? $0.title)" }
    }

    static func linkify(_ text: String, channel: (Int) -> Place? = { _ in nil }, here: Int? = nil,
                        oldChannel: (Int) -> String? = oldChannelName) -> String {
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        var out = text
        for m in url.matches(in: text, range: whole).reversed()
        where !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) {
            var s = ns.substring(with: m.range)
            while let last = s.last, ".,;:!?".contains(last) { s.removeLast() }     // the sentence's, not the link's
            guard let label = label(s, channel: channel, here: here, oldChannel: oldChannel),
                  let range = Range(NSRange(location: m.range.location, length: (s as NSString).length), in: out)
            else { continue }
            let escaped = label.replacingOccurrences(of: #"([\\\[\]*_`])"#, with: #"\\$1"#, options: .regularExpression)
            out.replaceSubrange(range, with: "[↗ \(escaped)](\(s))")
        }
        return out
    }
}

/// GitHub links read as pills: a bare https://github.com/… URL in a post becomes a short link
/// ("PR #42 · message-board", "charts.py:10–20 · message-board") that the apps draw as a chip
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
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern)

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

    /// The same, as plain text: channel previews show the label instead of the URL.
    static func shorten(_ text: String) -> String {
        replace(text) { link, _ in link.label }
    }

    private static func replace(_ text: String, with make: (Link, String) -> String) -> String {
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
            out.replaceSubrange(range, with: make(link, s))
        }
        return out
    }

    /// Bare GitHub URLs become [short label](url) (code and existing links are left alone).
    static func linkify(_ text: String) -> String {
        replace(text) { link, url in "[\(link.label)](\(url))" }
    }
}

/// Links to an extension's own service drawn as pills, as GitHub's are (James, channel 649 [3299]:
/// Spacesheep pages). An extension says what its links look like in its manifest's [[links]]:
/// `match` with {parts} (https://spacesheep.dev/@{owner}/{space}) and what its pill shows. Core lists
/// them with the extension (`detail.links`), and the apps draw those of extensions some node runs.
/// Core looks up only GitHub's (GitHubLinks), so a pill says what the link itself does: `title` is
/// its last part, `number` #{number}, `sha` the first seven of {sha}, `repo` {repo}.
enum ExtensionLinks {
    struct Rule: Codable, Hashable, Sendable {
        let ext: String
        let name: String
        let kind: String
        let match: String
        let show: [String]
    }

    struct Link: Equatable {
        let ext: String
        let name: String
        let label: String
    }

    /// The rules now, kept across launches so the pills are there from the start (AppModel.refreshExtensionLinks).
    nonisolated(unsafe) static var rules: [Rule] = saved()
    private static let key = "extensionLinkRules"

    static func learn(_ new: [Rule]) {
        rules = new
        UserDefaults.standard.set(try? JSONEncoder().encode(new), forKey: key)
    }

    private static func saved() -> [Rule] {
        UserDefaults.standard.data(forKey: key).flatMap { try? JSONDecoder().decode([Rule].self, from: $0) } ?? []
    }

    /// The rules of the extensions some node runs, from the extensions list. GitHub's pills are its own.
    static func rules(from list: [BoardV1.Extension]) -> [Rule] {
        let running = list.filter { i in i.id != "github" && (i.nodes ?? []).contains { $0.state == "running" } }
        return running.flatMap { i -> [Rule] in
            (i.links ?? []).map { Rule(ext: i.id, name: i.name, kind: $0.kind, match: $0.match, show: $0.show) }
        }
    }

    /// What a link to an extension's service says on its pill, or nil when it isn't one.
    static func parse(_ url: String, rules: [Rule] = ExtensionLinks.rules) -> Link? {
        for rule in rules {
            guard let compiled = pattern(rule.match), let last = compiled.names.last,
                  let m = compiled.re.firstMatch(in: url, range: NSRange(location: 0, length: (url as NSString).length))
            else { continue }
            let names = compiled.names
            var values: [String: String] = [:]
            for (i, name) in names.enumerated() {
                let v = (url as NSString).substring(with: m.range(at: i + 1))
                values[name] = v.removingPercentEncoding ?? v
            }
            var parts: [String] = []
            for part in rule.show {
                switch part {
                case "title": parts.append(values[last] ?? "")
                case "number": if let v = values["number"] { parts.append("#\(v)") }
                case "sha": if let v = values["sha"] { parts.append(String(v.prefix(7))) }
                case "repo": if let v = values["repo"] { parts.append(v) }
                default: break          // state, checks, lines: only from core's lookup
                }
            }
            if parts.isEmpty { parts = [values[last] ?? ""] }
            var label = parts.joined(separator: " · ")
            if label.count > 40 { label = String(label.prefix(39)) + "…" }
            return Link(ext: rule.ext, name: rule.name, label: label)
        }
        return nil
    }

    /// A rule's `match` as a pattern: each {part} one piece of the path, and a trailing slash, query or
    /// fragment allowed. Its parts' names in order.
    static func pattern(_ match: String) -> (re: NSRegularExpression, names: [String])? {
        var regex = "^", names: [String] = []
        var rest = Substring(match)
        while let open = rest.firstIndex(of: "{"), let close = rest[open...].firstIndex(of: "}") {
            regex += NSRegularExpression.escapedPattern(for: String(rest[..<open])) + "([^/?#]+)"
            names.append(String(rest[rest.index(after: open)..<close]))
            rest = rest[rest.index(after: close)...]
        }
        regex += NSRegularExpression.escapedPattern(for: String(rest)) + "/?(?:[?#].*)?$"
        return (try? NSRegularExpression(pattern: regex)).map { ($0, names) }
    }

    private static let url = try! NSRegularExpression(pattern: #"(?<![(<\[])https://[^\s)\]>"'`]+"#)
    // left alone: `code` and text that's already a [link](…)
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern)

    private static func replace(_ text: String, rules: [Rule], with make: (Link, String) -> String) -> String {
        guard !rules.isEmpty, text.contains("https://") else { return text }
        let ns = text as NSString
        let whole = NSRange(location: 0, length: ns.length)
        let skipped = skip.matches(in: text, range: whole).map(\.range)
        var out = text
        for m in url.matches(in: text, range: whole).reversed()
        where !skipped.contains(where: { NSIntersectionRange($0, m.range).length > 0 }) {
            var s = ns.substring(with: m.range)
            while let last = s.last, ".,;:!?".contains(last) { s.removeLast() }     // the sentence's, not the URL's
            guard let link = parse(s, rules: rules),
                  let range = Range(NSRange(location: m.range.location, length: (s as NSString).length), in: out)
            else { continue }
            out.replaceSubrange(range, with: make(link, s))
        }
        return out
    }

    /// Bare links to an extension's service become [its label](url) (code and existing links are left alone).
    static func linkify(_ text: String, rules: [Rule] = ExtensionLinks.rules) -> String {
        replace(text, rules: rules) { link, url in
            let escaped = link.label.replacingOccurrences(of: #"([\\\[\]*_`])"#, with: #"\\$1"#, options: .regularExpression)
            return "[\(escaped)](\(url))"
        }
    }

    /// The same, as plain text, for one-line previews.
    static func shorten(_ text: String, rules: [Rule] = ExtensionLinks.rules) -> String {
        replace(text, rules: rules) { link, _ in link.label }
    }
}

/// A post's links as their short labels, for one-line previews: GitHub's, extensions', workflows' and secrets' ("🔒 NAME").
enum PostLinks {
    static func shorten(_ text: String) -> String {
        SecretPointers.shorten(WorkflowRefs.shorten(ExtensionLinks.shorten(GitHubLinks.shorten(text))))
    }
}

/// A post's text with its GitHub links drawn as pills: a rounded capsule tinted by what the link
/// points at (PR, issue, commit, file…), the icon inside and the label in the same colour.
/// The capsules go behind each link's runs, line by line, so a pill wraps with the sentence and stays
/// tappable. Selectable text ignores custom renderers (the system draws it), so on the Mac they're
/// drawn behind the text from where its runs landed (Backdrop), and the text selects as any post's
/// does (James, channel 1018 [9167]); elsewhere, and in a folded post, the Renderer draws them.
/// A link's runs in a post's text, marked so the Mac can find them in the laid-out text and show
/// the pointing hand over them (SwiftUI's Text keeps the I-beam there).
struct LinkRun: TextAttribute {}

/// The link h/l have ringed in a selected post's text (the Mac's PostItems, MB-682), marked so its ring can be drawn round it.
struct ItemRing: TextAttribute {}

enum LinkText {
    /// The text with every link run marked as a LinkRun; `ring`'s runs as an ItemRing too.
    static func text(_ attributed: AttributedString, ring: URL? = nil) -> Text {
        var out = Text("")
        for (url, range) in attributed.runs[\.link] {
            let piece = Text(AttributedString(attributed[range]))
            guard let url else { out = out + piece; continue }
            out = out + (url == ring ? piece.customAttribute(LinkRun()).customAttribute(ItemRing()) : piece.customAttribute(LinkRun()))
        }
        return out
    }
}

extension View {
    /// The pointing hand over something clickable on the Mac, while it's enabled; nothing on the phone.
    func clickable() -> some View { modifier(Clickable()) }
}

private struct Clickable: ViewModifier {
    @Environment(\.isEnabled) private var enabled

    func body(content: Content) -> some View {
        #if os(macOS)
        content.pointerStyle(enabled ? .link : nil)
        #else
        content
        #endif
    }
}

/// @mentions of you stand out from the rest (those are only bold): tinted, as in Slack, in Needs you's red (brand v2: a
/// mention of you asks for you; Fill.mention). A run of text has no edge, so it's the tint and the colour alone.
enum MentionsOfYou {
    static func highlight(_ text: inout AttributedString, me: String) {
        var from = text.startIndex
        while from < text.endIndex, let r = text[from...].range(of: "@" + me, options: .caseInsensitive) {
            let next = r.upperBound < text.endIndex ? text.characters[r.upperBound] : " "
            if !(next.isLetter || next.isNumber || next == "_" || next == "-") {   // not @james in @jamesbot
                text[r].backgroundColor = Tone.needsYou.opacity(Fill.mention)
                text[r].foregroundColor = Tone.needsYou
            }
            from = r.upperBound
        }
    }
}

/// A link in a post is blue, `Tone.new`, whatever the tint (MB-803: the tint is chrome's, black or white in Night and
/// Day). A person's @name is the exception: a name isn't a colour, so it keeps the text's.
enum LinkColour {
    static func mark(_ text: inout AttributedString) {
        for run in text.runs where run.link != nil && run.swiftUI.foregroundColor == nil {
            guard let link = run.link, !(link.host() == "member" && (link.scheme == "pointman" || link.scheme == "messageboard")) else { continue }
            text[run.range].foregroundColor = Tone.new
        }
    }
}

/// `code` in a post reads as code (James, channel 649 [9749]): SwiftUI only gives it a monospaced font, and in a
/// post's text a command barely stood apart from the words around it. A soft fill behind it, as GitHub and Slack
/// draw it, in the text's own colour so it suits every theme, light and dark, a step smaller as theirs is.
enum InlineCode {
    static func mark(_ text: inout AttributedString) {
        for run in text.runs where run.inlinePresentationIntent?.contains(.code) == true {
            text[run.range].backgroundColor = Color.primary.opacity(0.12)
            text[run.range].font = .mono(.callout).weight(.regular)   // a step down: monospaced letters read bigger than the words
        }
    }
}

enum PillText {
    struct Pill: TextAttribute { let id: Int; let kind: String }

    /// The system hues in dark mode; deeper steps of them in light mode, so a label reads on its tint.
    static func color(_ kind: String, dark: Bool = true) -> Color {
        func rgb(_ r: Double, _ g: Double, _ b: Double) -> Color { Color(red: r / 255, green: g / 255, blue: b / 255) }
        switch kind {
        case "pr": return dark ? .purple : rgb(137, 60, 180)
        case "issue": return dark ? .green : rgb(26, 127, 55)
        case "commit": return dark ? .orange : rgb(188, 76, 0)
        case "file", "folder", "ref": return dark ? .blue : rgb(9, 105, 218)     // ref: a reference whose state isn't known yet
        case "branch", "release", "run": return dark ? .teal : rgb(14, 118, 130)
        // what a link is now (GitHub.look): open green, merged purple, closed red, draft grey
        case "open": return dark ? .green : rgb(26, 127, 55)
        case "merged": return dark ? .purple : rgb(137, 60, 180)
        case "closed": return dark ? .red : rgb(207, 34, 46)
        case "pending": return dark ? .yellow : rgb(154, 103, 0)
        case "extension": return dark ? .indigo : rgb(88, 86, 214)
        // a workflow's link before the app knows its state (MB-657): its own colour, not Off's grey
        case "workflow": return dark ? .teal : rgb(14, 118, 130)
        default: return dark ? .gray : rgb(87, 96, 106)          // and a workflow that's off
        }
    }

    /// Whether the text links to GitHub, an extension's service or a workflow (then it's drawn with pills).
    static func has(_ attributed: AttributedString, links: [ExtensionLinks.Rule] = ExtensionLinks.rules) -> Bool {
        attributed.runs[\.link].contains { url, _ in
            guard let url else { return false }
            let s = url.absoluteString
            return GitHubLinks.parse(s) != nil || ExtensionLinks.parse(s, rules: links) != nil || WorkflowRefs.link(url) != nil
                || PostRefs.pill(url)
        }
    }

    /// A pill wraps as one piece: no breaks at its spaces or hyphens.
    private static func unbroken(_ s: String) -> String {
        s.replacingOccurrences(of: " ", with: "\u{00A0}").replacingOccurrences(of: "-", with: "\u{2011}")
            .replacingOccurrences(of: "–", with: "\u{2060}–\u{2060}")
    }

    /// `live` gives what a link is now when core has said (GitHubLinkStates): its colour and icon
    /// then follow its state, and its CI shows as a mark after the label. When core also says what
    /// to show (the GitHub integration's toml), the pill is those parts in that order.
    /// `flows` gives what a workflow is now (WorkflowStates), for its pill (MB-657). `ring`'s pill or link is marked as an
    /// ItemRing, for the ring h/l put round it (MB-682).
    static func text(_ attributed: AttributedString, dark: Bool = true,
                     live: (URL) -> BoardV1.GitHubLink? = { _ in nil },
                     links: [ExtensionLinks.Rule] = ExtensionLinks.rules,
                     flows: (URL) -> WorkflowLook? = { _ in nil },
                     refs: (URL, String) -> RefLook? = { _, _ in nil },
                     ring: URL? = nil) -> Text {
        var out = Text("")
        var id = 0
        for (url, range) in attributed.runs[\.link] {
            var part: Text?                                      // this link's pieces, one ring round them all
            func add(_ piece: Text) { part = part.map { $0 + piece } ?? piece }
            defer { if let part { out = out + (url != nil && url == ring ? part.customAttribute(ItemRing()) : part) } }
            let piece = AttributedString(attributed[range])
            if let url, PostRefs.pill(url), let kind = RefKind(url) {     // a machine, a run…: with its state (MB-660)
                id += 1
                let written = String(piece.characters)
                add(refPill(written, look: refs(url, written) ?? RefLook(kind, written), url: url, id: id, dark: dark))
                continue
            }
            if let url, let link = WorkflowRefs.link(url) {
                id += 1
                add(workflowPill(String(piece.characters), link, look: flows(url), url: url, id: id, dark: dark))
                continue
            }
            guard let url, let link = GitHubLinks.parse(url.absoluteString) else {
                if let url, let ext = ExtensionLinks.parse(url.absoluteString, rules: links) {
                    id += 1
                    add(extensionPill(String(piece.characters), ext, url: url, pill: Pill(id: id, kind: "extension"), dark: dark))
                } else {
                    add(url == nil ? Text(piece) : Text(piece).customAttribute(LinkRun()))
                }
                continue
            }
            id += 1
            let now = live(url)
            let look = GitHub.look(now)
            let pill = Pill(id: id, kind: look?.tone ?? link.kind)
            let tint = color(look?.tone ?? link.kind, dark: dark)
            if let now, let show = GitHub.show(now) {
                add(parts(show, of: now, link: link, written: String(piece.characters), url: url, pill: pill, tint: tint, dark: dark))
                continue
            }
            var label = AttributedString(unbroken(String(piece.characters)))
            label.link = url
            label.foregroundColor = tint
            label.font = .body.weight(.medium)
            var icon = Text("\u{00A0}\(Image(systemName: look?.icon ?? link.icon))\u{202F}")
            if let look { icon = icon.accessibilityLabel(look.words + ":") }
            add(icon.font(.callout.weight(.semibold)).foregroundStyle(tint).customAttribute(pill)
                + Text(label).customAttribute(pill))
            if let ci = GitHub.checks(now) {
                add(Text("\u{202F}\(Image(systemName: ci.icon))").accessibilityLabel(", " + ci.words)
                    .font(.caption2.weight(.heavy)).foregroundStyle(color(ci.tone, dark: dark)).customAttribute(pill))
            }
            add(Text("\u{00A0}").customAttribute(pill))
        }
        return out
    }

    /// A link to an extension's service (ExtensionLinks): its icon, then the words, in one tint.
    private static func extensionPill(_ words: String, _ ext: ExtensionLinks.Link, url: URL, pill: Pill, dark: Bool) -> Text {
        let tint = color(pill.kind, dark: dark)
        var label = AttributedString(unbroken(words))
        label.link = url
        label.foregroundColor = tint
        label.font = .body.weight(.medium)
        return Text("\u{00A0}\(Image(systemName: ExtensionList.icon(id: ext.ext) ?? "link"))\u{202F}")
                .accessibilityLabel(ext.name + ":").font(.callout.weight(.semibold)).foregroundStyle(tint).customAttribute(pill)
            + Text(label).customAttribute(pill) + Text("\u{00A0}").customAttribute(pill)
    }

    /// A link to a workflow (MB-657), as GitHub's are: the workflow glyph, then its title (or the words its author gave it),
    /// "on" or "off", then a draft's pencil and its last run's mark (✓, ✗, running, waiting), in its tint: On green,
    /// Off grey, the link's own colour until the app knows. A run's link shows that run's mark.
    static func workflowPill(_ written: String, _ link: WorkflowRefs.Link, look: WorkflowLook?, url: URL, id: Int, dark: Bool) -> Text {
        let pill = Pill(id: id, kind: look?.tone ?? "workflow")
        let tint = color(pill.kind, dark: dark)
        // the id or address as written reads as its title; words the author chose stay theirs
        let own = !(written == link.workflow || written.hasPrefix(link.workflow + " · run") || written.hasPrefix("flow")
                    || written.contains("://"))
        var words = own ? written : (look?.title ?? written)
        if !own, let run = link.run, look != nil { words += " · run \(run)" }
        var label = AttributedString(unbroken(words))
        label.link = url
        label.foregroundColor = tint
        label.font = .body.weight(.medium)
        var out = Text("\u{00A0}\(Image(systemName: "arrow.triangle.branch"))\u{202F}").accessibilityLabel("Workflow:")
            .font(.callout.weight(.semibold)).foregroundStyle(tint).customAttribute(pill)
            + Text(label).customAttribute(pill)
        func mark(_ m: WorkflowLook.Mark) -> Text {
            Text("\u{202F}\(Image(systemName: m.icon))").accessibilityLabel(", " + m.words)
                .font(.caption2.weight(.heavy)).foregroundStyle(color(m.tone, dark: dark)).customAttribute(pill)
        }
        if let look {
            if let word = look.stateWord {          // On or Off in a word, as every reference's chip says its state
                var said = AttributedString("\u{00A0}" + word)
                said.link = url
                said.foregroundColor = tint.opacity(0.8)
                said.font = .caption.weight(.semibold)
                out = out + Text(said).accessibilityLabel(", " + word).customAttribute(pill)
            }
            if look.draft { out = out + mark(WorkflowLook.draftMark) }
            if let run = look.run { out = out + mark(run) }
        }
        return out + Text("\u{00A0}").customAttribute(pill)
    }

    /// A reference with its state (MB-660), as RefChip draws one: its kind's glyph, the words as written (an address as its
    /// label), then its state in a word where it says one, in its state's tint (the link's own blue until the app knows).
    static func refPill(_ written: String, look: RefLook, url: URL, id: Int, dark: Bool) -> Text {
        let pill = Pill(id: id, kind: look.tone ?? "ref")
        let tint = color(pill.kind, dark: dark)
        var words = written.hasPrefix("↗ ") ? String(written.dropFirst(2)) : written
        if words.contains("://") { words = look.label }
        var label = AttributedString(unbroken(words))
        label.link = url
        label.foregroundColor = tint
        label.font = .body.weight(.medium)
        var out = Text("\u{00A0}\(Image(systemName: look.kind.glyph))\u{202F}").accessibilityLabel(look.kind.name + ":")
            .font(.callout.weight(.semibold)).foregroundStyle(tint).customAttribute(pill)
            + Text(label).customAttribute(pill)
        if look.says, let state = look.state {
            var said = AttributedString(unbroken("\u{00A0}" + state))
            said.link = url
            said.foregroundColor = tint.opacity(0.8)
            said.font = .caption.weight(.semibold)
            out = out + Text(said).accessibilityLabel(", " + state).customAttribute(pill)
        }
        return out + Text("\u{00A0}").customAttribute(pill)
    }

    private enum Part { case icon(String, Color, Font, String?), words(String), lines(String, String, String) }

    /// A pill as the GitHub integration's toml says (`show`), each part in its order, GitHub's way:
    /// the state's icon, "#42 · message-board", CI's mark, "+120 −30". A link the author named keeps
    /// their words in place of its number (or a commit's sha), repo and title. Words carry the link,
    /// so a pill always has some to tap.
    private static func parts(_ show: [String], of now: BoardV1.GitHubLink, link: GitHubLinks.Link, written: String,
                              url: URL, pill: Pill, tint: Color, dark: Bool) -> Text {
        let own = written != link.label
        var parts: [Part] = []
        for name in show {
            switch name {
            case "state":
                let look = GitHub.look(now)
                parts.append(.icon(look?.icon ?? link.icon, tint, .callout.weight(.semibold), look.map { $0.words + ":" }))
            case "number", "sha", "repo", "title":
                if own {
                    if !parts.contains(where: { if case .words = $0 { true } else { false } }) { parts.append(.words(written)) }
                } else if name == "repo" {
                    parts.append(.words(String(now.repo.split(separator: "/").last ?? "")))
                } else if name == "title" {
                    if let title = now.title, !title.isEmpty {
                        parts.append(.words(title.count > 48 ? String(title.prefix(47)) + "…" : title))
                    }
                } else if name == "number", let n = now.number {
                    parts.append(.words("#\(n)"))
                } else if now.kind == "commit", let sha = now.sha ?? GitHub.linkKey(url.absoluteString)?.key.split(separator: "/").last.map(String.init) {
                    parts.append(.words(String(sha.prefix(7))))
                }
            case "checks":
                if let ci = GitHub.checks(now) {
                    parts.append(.icon(ci.icon, color(ci.tone, dark: dark), .caption2.weight(.heavy), ", " + ci.words))
                }
            case "lines":
                if let l = GitHub.lines(now) { parts.append(.lines(l.added, l.removed, l.words)) }
            default: break
            }
        }
        if !parts.contains(where: { if case .icon = $0 { false } else { true } }) {
            parts.append(.words(own ? written : link.label))
        }
        func linked(_ s: String, _ color: Color, _ font: Font) -> Text {
            var a = AttributedString(unbroken(s))
            a.link = url
            a.foregroundColor = color
            a.font = font
            return Text(a)
        }
        let words = Font.body.weight(.medium)
        var out = Text("\u{00A0}").customAttribute(pill)
        var last: Part?
        for part in parts {
            switch (last, part) {
            case (nil, _): break
            case (.words, .words): out = out + linked(" · ", tint, words).customAttribute(pill)
            case (.icon, _), (_, .icon): out = out + Text("\u{202F}").customAttribute(pill)
            default: out = out + Text("\u{00A0}").customAttribute(pill)
            }
            switch part {
            case let .icon(name, color, font, said):
                var icon = Text("\(Image(systemName: name))")
                if let said { icon = icon.accessibilityLabel(said) }
                out = out + icon.font(font).foregroundStyle(color).customAttribute(pill)
            case let .words(s):
                out = out + linked(s, tint, words).customAttribute(pill)
            case let .lines(added, removed, said):
                let digits = Font.callout.weight(.semibold).monospacedDigit()
                out = out + (linked(added, color("open", dark: dark), digits) + Text("\u{00A0}")
                             + linked(removed, color("closed", dark: dark), digits)).accessibilityLabel(said).customAttribute(pill)
            }
            last = part
        }
        return out + Text("\u{00A0}").customAttribute(pill)
    }

    /// Each pill's box on a line, from its runs, and what it points at.
    static func boxes(_ line: Text.Layout.Line) -> [(box: CGRect, kind: String)] {
        var boxes: [Int: (box: CGRect, kind: String)] = [:]
        for run in line {
            guard let pill = run[Pill.self] else { continue }
            let r = run.typographicBounds.rect
            boxes[pill.id] = (boxes[pill.id].map { $0.box.union(r) } ?? r, pill.kind)
        }
        return Array(boxes.values)
    }

    static func capsule(_ box: CGRect, _ kind: String, dark: Bool, in ctx: inout GraphicsContext) {
        let shape = Capsule().path(in: box.insetBy(dx: 0, dy: -1))
        ctx.fill(shape, with: .color(color(kind, dark: dark).opacity(0.16)))
        ctx.stroke(shape, with: .color(color(kind, dark: dark).opacity(0.35)), lineWidth: 0.75)
    }

    struct Renderer: TextRenderer {
        var dark = true

        func draw(layout: Text.Layout, in ctx: inout GraphicsContext) {
            for line in layout {
                for pill in PillText.boxes(line) { PillText.capsule(pill.box, pill.kind, dark: dark, in: &ctx) }
                for run in line { ctx.draw(run) }
            }
        }
    }

    /// The capsules behind a selectable text, where its pills' runs landed (`.backgroundPreferenceValue`
    /// of Text.LayoutKey); the text draws itself on top.
    struct Backdrop: View {
        let layouts: [Text.LayoutKey.AnchoredLayout]
        var dark = true

        var body: some View {
            GeometryReader { geo in
                let pills = layouts.flatMap { anchored in
                    let origin = geo[anchored.origin]
                    return anchored.layout.flatMap(PillText.boxes).map { ($0.box.offsetBy(dx: origin.x, dy: origin.y), $0.kind) }
                }
                Canvas { ctx, _ in
                    for (box, kind) in pills { PillText.capsule(box, kind, dark: dark, in: &ctx) }
                }
            }
            .allowsHitTesting(false)
            .accessibilityHidden(true)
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
        Circle().fill(online ? Tone.done : Color.secondary.opacity(0.6)).frame(width: 8, height: 8)   // the theme's green, as Machines' dots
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
