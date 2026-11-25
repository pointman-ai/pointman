import SwiftUI

// The board's search (GET /v1/workspaces/{ws}/search, channel 868): results are channels, best first, each opening
// at its best matching post, with the words that matched in bold (Mail's search), tasks that match above them (a ref
// typed whole, AGC-16, is that task, first: channel 9495). Filters live in
// the query, written the way the board reads them (from:@x in:#y has:file is:decision
// after:/before:YYYY-MM-DD), and show as chips (Slack's search filters): tapping a chip writes its
// filter into the query and × takes it out, so typing one and tapping one are the same thing.
// Shared with the Mac (⌘K and ⌘F).

/// One filter in the query: from, in, has, is, before or after, and its value (no @ or #).
struct SearchFilter: Hashable {
    let key: String
    let value: String

    /// As it's written in the query.
    var token: String {
        let v = value.contains(" ") ? "\"\(value)\"" : value
        switch key {
        case "from": return "from:@\(v)"
        case "in": return "in:#\(v)"
        default: return "\(key):\(v)"
        }
    }

    static let file = SearchFilter(key: "has", value: "file")
    static let decision = SearchFilter(key: "is", value: "decision")

    var isFile: Bool { key == "has" && ["file", "files", "attachment"].contains(value.lowercased()) }
    var isDecision: Bool { key == "is" && value.lowercased() == "decision" }

    /// after: this many days ago (the board takes dates as YYYY-MM-DD).
    static func since(daysAgo: Int, now: Date = Date()) -> SearchFilter {
        let day = Calendar.current.date(byAdding: .day, value: -daysAgo, to: now) ?? now
        return SearchFilter(key: "after", value: BoardSearch.day.string(from: day))
    }
}

/// A channel that matched: where it is, its best matching post (nil when only its title matched
/// and that post wasn't sent), and how many of its posts matched.
struct SearchHit: Identifiable, Hashable {
    let channel: Int
    let title: String
    let oldChannelId: Int
    let post: Message?
    let matches: Int

    var id: Int { channel }
    /// Where opening it lands: the matching post, unless that's the channel's first.
    var focus: Int? {
        guard let post, post.channelId != nil else { return nil }
        return post.id
    }

    /// The jump to its post, in its thread when it's in one (MB-610): beside its channel, at the post, rather than
    /// the main stream reached back through for a post that isn't there.
    var jump: PostJump? { focus.map { PostJump(channel: channel, post: $0, root: post?.inThread) } }
}

enum BoardSearch {
    private static let filterPattern = try! NSRegularExpression(
        pattern: #"(?<!\S)(from|in|has|is|before|after):("[^"]*"|\S+)"#, options: .caseInsensitive)
    private static let stopwords: Set<String> = Set("""
        a an and are as at be been but by can could did do does for from had has have how i if in into is it its \
        me my no not of on or our so than that the their them then there these they this to was we were what \
        when where which who why will with would you your
        """.split(separator: " ").map(String.init))

    static let day: DateFormatter = {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd"
        return f
    }()

    // MARK: filters

    /// The filters in a query, in the order they're written; a key written twice keeps its last
    /// value, as the board does.
    static func filters(_ query: String) -> [SearchFilter] {
        var out: [SearchFilter] = []
        let ns = query as NSString
        for m in filterPattern.matches(in: query, range: NSRange(location: 0, length: ns.length)) {
            let key = ns.substring(with: m.range(at: 1)).lowercased()
            var value = ns.substring(with: m.range(at: 2))
            value = value.trimmingCharacters(in: CharacterSet(charactersIn: "\""))
            while let c = value.first, c == "@" || c == "#" { value.removeFirst() }
            guard !value.isEmpty else { continue }
            out.removeAll { $0.key == key }
            out.append(SearchFilter(key: key, value: value))
        }
        return out
    }

    /// The query without its filters.
    static func text(_ query: String) -> String {
        let ns = query as NSString
        return filterPattern.stringByReplacingMatches(in: query, range: NSRange(location: 0, length: ns.length),
                                                      withTemplate: " ")
            .split(separator: " ", omittingEmptySubsequences: true).joined(separator: " ")
    }

    /// The query with `filter` on: any other value for its key comes out, and it goes on the end,
    /// followed by a space for typing on.
    static func setting(_ filter: SearchFilter, in query: String) -> String {
        let rest = removing(filter.key, from: query)
        return (rest.isEmpty ? "" : rest + " ") + filter.token + " "
    }

    /// The query with the filter for `key` taken out, followed by a space for typing on (unless
    /// that leaves nothing).
    static func clearing(_ key: String, in query: String) -> String {
        let rest = removing(key, from: query)
        return rest.isEmpty ? "" : rest + " "
    }

    /// The query without the filter for `key`.
    static func removing(_ key: String, from query: String) -> String {
        let ns = query as NSString
        var out = query
        for m in filterPattern.matches(in: query, range: NSRange(location: 0, length: ns.length)).reversed()
        where ns.substring(with: m.range(at: 1)).lowercased() == key {
            out = (out as NSString).replacingCharacters(in: m.range, with: "")
        }
        return out.split(separator: " ", omittingEmptySubsequences: true).joined(separator: " ")
    }

    /// What a chip that's on says: "Since 25 Sep", "Files", "In #board-eng".
    static func label(_ f: SearchFilter, members: [Member]) -> String {
        if f.isFile { return "Files" }
        if f.isDecision { return "Decisions" }
        switch (f.key, f.value.lowercased()) {
        case ("from", _):
            return "From " + (members.first { $0.handle.lowercased() == f.value.lowercased() }?.name ?? "@\(f.value)")
        case ("in", _): return "In #\(f.value)"
        case ("after", _), ("before", _):
            guard let d = day.date(from: f.value) else { return f.token }
            let shown = d.formatted(.dateTime.day().month(.abbreviated))
            return (f.key == "after" ? "Since " : "Before ") + shown
        default: return f.token
        }
    }

    // MARK: results

    /// The channels that matched, best first, each with its best post. An older server sends only
    /// posts: they're grouped by channel, in their order.
    static func hits(_ results: SearchResults) -> [SearchHit] {
        let posts = Dictionary(results.messages.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        if let channels = results.channels {
            return channels.map { t in
                SearchHit(channel: t.id, title: t.title ?? "Thread \(t.id)", oldChannelId: t.oldChannelId,
                          post: t.postIds.lazy.compactMap { posts[$0] }.first, matches: t.postIds.count)
            }
        }
        var order: [Int] = []
        var groups: [Int: [Message]] = [:]
        for m in results.messages {
            let t = m.channelId ?? m.id
            if groups[t] == nil { order.append(t) }
            groups[t, default: []].append(m)
        }
        return order.compactMap { t in
            guard let found = groups[t], let best = found.first else { return nil }
            let title = found.first { $0.id == t }?.title
            return SearchHit(channel: t, title: title ?? "Thread \(t)", oldChannelId: best.oldChannelId, post: best,
                             matches: found.count)
        }
    }

    // MARK: highlighting

    /// The words to show in bold: the query's text, without filters or small words.
    static func words(_ query: String) -> [String] {
        text(query).lowercased()
            .split { !$0.isLetter && !$0.isNumber }
            .map(String.init)
            .filter { $0.count >= 2 && !stopwords.contains($0) }
    }

    /// A word without its ending, so "deploys" finds "deployed" (the board matches word forms).
    static func stem(_ word: String) -> String {
        let w = word.lowercased()
        if w.hasSuffix("ies"), w.count > 4 { return String(w.dropLast(3)) + "y" }
        for suffix in ["ing", "ed", "es", "s"] where w.hasSuffix(suffix) && w.count - suffix.count >= 3 {
            return String(w.dropLast(suffix.count))
        }
        return w
    }

    /// Whether a word in a post is one of the words searched for: it starts with one (typing as
    /// you go), or it's another form of one.
    static func matches(_ word: String, _ words: [String]) -> Bool {
        let w = word.lowercased()
        return words.contains { t in w.hasPrefix(t) || w.hasPrefix(stem(t)) || stem(w) == stem(t) }
    }

    /// A post as one line of plain text: no markdown marks, links as their words.
    static func flatten(_ body: String) -> String {
        var s = PostLinks.shorten(body)
        let rules: [(String, String)] = [
            (#"(?m)^\s*```[\w+#.-]*\s*$"#, ""),                       // a code block's fences, and its language
            (#"\[([^\]\n]*)\]\([^)\s]*\)"#, "$1"),                      // [words](link) -> words
            (#"(?m)^\s*\|?\s*:?-{2,}[-:| ]*$"#, ""),                    // a table's --- row
            (#"(?m)^\s{0,3}(#{1,6}|>|[-*+]|\d+\.)\s+"#, ""),           // headings, quotes, list marks
            (#"\*\*|__|~~|`"#, ""),
            (#"\|"#, " "),
            (#"\s+"#, " "),
        ]
        for (pattern, template) in rules {
            s = s.replacingOccurrences(of: pattern, with: template, options: .regularExpression)
        }
        return s.trimmingCharacters(in: .whitespaces)
    }

    /// The part of a post around the first word that matched (from the start if that's near it),
    /// with every match in bold and, given a colour, in it.
    static func snippet(_ body: String, words: [String], length: Int = 220,
                        matchColor: Color? = .primary) -> AttributedString {
        let plain = flatten(body)
        var ranges: [Range<String.Index>] = []
        var i = plain.startIndex
        while i < plain.endIndex {
            guard plain[i].isLetter || plain[i].isNumber else { i = plain.index(after: i); continue }
            var j = i
            while j < plain.endIndex, plain[j].isLetter || plain[j].isNumber { j = plain.index(after: j) }
            ranges.append(i..<j)
            i = j
        }
        let hits = words.isEmpty ? [] : ranges.filter { matches(String(plain[$0]), words) }
        var start = plain.startIndex
        if let first = hits.first, plain.distance(from: plain.startIndex, to: first.lowerBound) > 60 {
            // a few words before it, so it reads in context
            let back = plain.index(first.lowerBound, offsetBy: -40)
            start = ranges.first { $0.lowerBound >= back }?.lowerBound ?? first.lowerBound
        }
        let end = plain.index(start, offsetBy: length, limitedBy: plain.endIndex) ?? plain.endIndex
        var out = AttributedString(start > plain.startIndex ? "…" : "")
        var at = start
        for r in hits where r.lowerBound >= start && r.upperBound <= end {
            out += AttributedString(plain[at..<r.lowerBound])
            var match = AttributedString(plain[r])
            match.inlinePresentationIntent = .stronglyEmphasized
            if let matchColor { match.foregroundColor = matchColor }
            out += match
            at = r.upperBound
        }
        out += AttributedString(plain[at..<end])
        if end < plain.endIndex { out += AttributedString("…") }
        return out
    }
}

// MARK: - chips

/// The filters under the search field: From, In, Files, Decisions and a date. One that's on is
/// tinted, with an × to take it off; the rest write their filter into the query when tapped.
struct SearchChips: View {
    @Binding var query: String
    let members: [Member]
    let oldChannels: [oldChannel]
    var me: Member? = nil
    /// space before the first chip, lined up with what's above
    var inset: CGFloat = Space.l

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            row.padding(.horizontal, inset)
        }
        .scrollClipDisabled()
        .fadesAtTrailingEdge()          // Files and Decisions were cut off at the column's edge, with nothing to say more
    }

    /// The chips themselves (a render draws these: it skips what's in a ScrollView).
    var row: some View {
        let on = BoardSearch.filters(query)
        return HStack(spacing: Space.s) {
                if let f = on.first(where: { $0.key == "from" }) { active(f, icon: "person") }
                else { menu("From", icon: "person") { people } }
                if let f = on.first(where: { $0.key == "in" }) { active(f, icon: "number") }
                else { menu("In", icon: "number") { places } }
                toggle(.file, isOn: on.contains(where: \.isFile), title: "Files", icon: "paperclip")
                toggle(.decision, isOn: on.contains(where: \.isDecision), title: "Decisions", icon: "hand.point.up.left")
                if let f = on.first(where: { $0.key == "after" }) { active(f, icon: "calendar") }
                else {
                    menu("Date", icon: "calendar") {
                        Button("Today") { set(.since(daysAgo: 0)) }
                        Button("Past week") { set(.since(daysAgo: 7)) }
                        Button("Past month") { set(.since(daysAgo: 30)) }
                    }
                }
                ForEach(on.filter { !Self.slotted($0) }, id: \.token) { active($0, icon: "line.3.horizontal.decrease") }
        }
    }

    /// Filters with a chip of their own (the rest show as typed, after them).
    private static func slotted(_ f: SearchFilter) -> Bool {
        ["from", "in", "after"].contains(f.key) || f.isFile || f.isDecision
    }

    private func set(_ f: SearchFilter) { query = BoardSearch.setting(f, in: query) }

    /// You first, then the four people seen most recently; everyone else under More, and robots under their own (EXT-83).
    @ViewBuilder private var people: some View {
        let others = members.filter { !$0.isSession && !$0.isRobot && $0.id != me?.id }
        let recent = others.sorted { ($0.lastSeen ?? 0) > ($1.lastSeen ?? 0) }.prefix(4)
        if let me { Button("Me") { set(SearchFilter(key: "from", value: me.handle)) } }
        ForEach(Array(recent)) { m in Button(m.name) { set(SearchFilter(key: "from", value: m.handle)) } }
        let rest = others.filter { m in !recent.contains { $0.id == m.id } }.sorted { $0.name < $1.name }
        if !rest.isEmpty {
            Menu("More") {
                ForEach(rest) { m in Button(m.name) { set(SearchFilter(key: "from", value: m.handle)) } }
            }
        }
        let robots = members.filter(\.isRobot).sorted { $0.name < $1.name }
        if !robots.isEmpty {
            Menu("Robots") {
                ForEach(robots) { m in Button(m.name) { set(SearchFilter(key: "from", value: m.handle)) } }
            }
        }
    }

    /// The five busiest channels; the rest under More.
    @ViewBuilder private var places: some View {
        let all = oldChannels.filter { !$0.isDM && $0.name != nil }.sorted { $0.activity > $1.activity }
        ForEach(Array(all.prefix(5))) { c in Button("#\(c.name ?? "")") { set(SearchFilter(key: "in", value: c.name ?? "")) } }
        if all.count > 5 {
            Menu("More") {
                ForEach(Array(all.dropFirst(5)).sorted { ($0.name ?? "") < ($1.name ?? "") }) { c in
                    Button("#\(c.name ?? "")") { set(SearchFilter(key: "in", value: c.name ?? "")) }
                }
            }
        }
    }

    private func toggle(_ f: SearchFilter, isOn: Bool, title: String, icon: String) -> some View {
        Button {
            query = isOn ? BoardSearch.clearing(f.key, in: query) : BoardSearch.setting(f, in: query)
        } label: {
            ChipLabel(title: title, icon: icon, on: isOn)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .accessibilityIdentifier("search-chip-\(f.key)")
        .chipTarget()
    }

    private func active(_ f: SearchFilter, icon: String) -> some View {
        Button {
            query = BoardSearch.clearing(f.key, in: query)
        } label: {
            ChipLabel(title: BoardSearch.label(f, members: members), icon: icon, on: true)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(BoardSearch.label(f, members: members))
        .accessibilityHint("Removes this filter")
        .accessibilityAddTraits(.isSelected)
        .accessibilityIdentifier("search-chip-\(f.key)")
        .chipTarget()
    }

    private func menu<Items: View>(_ title: String, icon: String, @ViewBuilder items: () -> Items) -> some View {
        Menu { items() } label: { ChipLabel(title: title, icon: icon, on: false, opens: true) }
            .menuStyle(.button).buttonStyle(.plain)
            .menuIndicator(.hidden)
            .fixedSize()
            .accessibilityLabel(title)
            .accessibilityIdentifier("search-chip-\(title.lowercased())")
            .chipTarget()
    }
}

/// A filter chip: an icon and a word; on, it's tinted and ends in ×; one that opens a list ends in ⌄.
struct ChipLabel: View {
    let title: String
    let icon: String
    let on: Bool
    var opens = false

    var body: some View {
        HStack(spacing: Space.xs) {
            Image(systemName: icon).imageScale(.small)
            Text(title).lineLimit(1)
            if on { Image(systemName: "xmark").imageScale(.small).fontWeight(.semibold) }
            else if opens { Image(systemName: "chevron.down").imageScale(.small) }
        }
        #if os(macOS)
        .font(.callout)
        .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
        #else
        .font(.subheadline)
        .padding(.horizontal, Space.m).padding(.vertical, 6)
        #endif
        .foregroundStyle(on ? Tone.new : .primary)
        .background(on ? Tone.new.opacity(Fill.chip) : Color.secondary.opacity(Fill.chip),
                    in: RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
        .fixedSize()
    }
}

private extension View {
    /// 44 pt tall to tap on the iPhone; a hover and the hand on the Mac (ui-rules.md, rule 2).
    func chipTarget() -> some View {
        #if os(macOS)
        hoverTarget()
        #else
        frame(minHeight: 44).contentShape(Rectangle())
        #endif
    }
}

// MARK: - a result

/// A channel that matched: the face and words of its best post, the title, where and when, and how
/// many of its posts matched. Laid out like a thread in a channel (Mail's scale on the iPhone).
struct SearchHitRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let hit: SearchHit
    let words: [String]
    let oldChannel: String
    var me: Member? = nil

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            if let author = hit.post?.author {        // who wrote it: their profile, a tap of its own (MB-660)
                RefLink(Ref.member(author.handle)) { Avatar(member: author, size: Self.face) }
                    #if os(macOS)
                    .help("Open \(author.name)'s profile")
                    #endif
            } else {
                Avatar(member: hit.post?.author, size: Self.face)
            }
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline) {
                    Text(BoardSearch.snippet(hit.title, words: words, length: 200))
                        .font(Self.titleFont)
                        .lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
                    Spacer(minLength: 6)
                    if !typeSize.isAccessibilitySize, let post = hit.post {
                        Text(Fmt.ago(post.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                    }
                }
                if typeSize.isAccessibilitySize, let post = hit.post {
                    Text(Fmt.ago(post.createdAt)).font(.mono(.caption)).foregroundStyle(.secondary)
                }
                if let post = hit.post {
                    (Text(who(post) + ": ") + Text(BoardSearch.snippet(post.body, words: words)))
                        .font(Self.lineFont).foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? 5 : 2)
                }
                let meta = typeSize.isAccessibilitySize      // the largest sizes: one under another
                    ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout(spacing: Space.s))
                meta {
                    RefLink(RefTarget.oldChannel(hit.oldChannelId, name: oldChannel).url) { Text(oldChannel).lineLimit(1) }   // its channel
                        #if os(macOS)
                        .help("Open \(oldChannel)")
                        #endif
                    Text("#\(hit.channel)").font(.mono(.caption)).fixedSize()
                    if hit.matches > 1 { Text("\(hit.matches) posts match").fixedSize() }
                }
                .font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, Space.xs)
        .accessibilityElement(children: .combine)
    }

    /// What it names, for its row's menu and the selection's references (MB-660): who wrote the post, its channel, its
    /// channel, and the links in the post.
    @MainActor
    static func refs(_ hit: SearchHit, oldChannel: String) -> [RefTarget] {
        var out: [RefTarget] = []
        if let a = hit.post?.author { out.append(.member(a.handle, name: a.name)) }
        out.append(.oldChannel(hit.oldChannelId, name: oldChannel))
        out.append(.channel(hit.channel, title: hit.title))
        return out + (hit.post.map { RefTargets.links(inPost: $0.body) } ?? [])
    }

    private func who(_ post: Message) -> String {
        if let me, post.author?.id == me.id { return "You" }
        return post.author?.name ?? "Someone"
    }

    #if os(macOS)
    private static let face: CGFloat = 24
    private static var titleFont: Font { .callout.weight(.semibold) }
    private static var lineFont: Font { .callout }
    #else
    private static let face: CGFloat = 34
    private static var titleFont: Font { .body.weight(.semibold) }
    private static var lineFont: Font { .subheadline }
    #endif
}

/// A task that matched (core's `items`; a ref typed whole, AGC-16, is that task, first): its chip as a post shows it, and
/// under it its title with the words that matched in bold (beside chips of different widths, the titles started each at
/// its own place). It opens the task's card, as a tapped ref does.
struct SearchTaskRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let task: PostTask
    let words: [String]

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            // the row's width from a spacer, as a channel row's first line has it: with a flexible frame instead, the Mac's
            // list now and then measured the row 24 pt tall (keys-smoke's clicks, 21 Oct)
            HStack(spacing: 0) {
                TaskChipLabel(task: task).fixedSize()
                Spacer(minLength: 0)
            }
            Text(BoardSearch.snippet(task.title, words: words, length: 200))
                .font(Self.titleFont)
                .lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
        }
        .padding(.vertical, Space.xs)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(TaskChip.words(task))
        .accessibilityHint("Opens the task")
        .accessibilityIdentifier("search-task")
    }

    #if os(macOS)
    private static var titleFont: Font { .callout.weight(.semibold) }
    #else
    private static var titleFont: Font { .body.weight(.semibold) }
    #endif
}
