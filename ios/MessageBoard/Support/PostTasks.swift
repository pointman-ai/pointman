import SwiftUI

// A post is about every task it names (MB-618; James, channel 1018 [19146]: agents name tasks in their words more often
// than they pass task_id): core's `items` lists them once each, its task_id's first, then each its text names in the
// order written. A post shows a chip for each on one line, as many as fit up to four, then "+N" with the rest in a
// popover; each opens its task as any reference does (RefLink). A post from an older core, without `items`, shows its one `item` as before.
// The pages outside Pointman it links (EXT-83; James, channel 6914 [21132]: a Spacesheep comment links its page) are
// chips in the same row, after its tasks: each says what the link's pill would (a Spacesheep page's title), else its
// host and path, and opens where a post's links open. Shared with the Mac.

extension Message {
    /// the tasks it's about: core's `items`, or from a core before MB-618 its one `item`
    var tasks: [PostTask] { items ?? task.map { [$0] } ?? [] }
}

extension PostTask {
    /// The chips a post shows (MB-526, MB-618): its tasks, less on a reply the task its channel is about, which only its
    /// first post says. None on a deleted post.
    static func chips(on m: Message, channelTask: String?) -> [PostTask] {
        guard !m.deleted else { return [] }
        return m.tasks.filter { !(m.channelId != nil && $0.id == channelTask) }
    }

    var isDone: Bool { category == "done" }
}

/// One chip in a post's row: a task it's about, or a page outside Pointman it links (EXT-83).
enum PostChip: Hashable, Identifiable {
    case task(PostTask)
    case link(String)

    var id: String {
        switch self {
        case .task(let t): "task " + t.id
        case .link(let url): "link " + url
        }
    }

    /// A post's chips (MB-526, MB-618, EXT-83): its tasks (PostTask.chips), then its links. None on a deleted post.
    static func on(_ m: Message, channelTask: String?) -> [PostChip] {
        guard !m.deleted else { return [] }
        return PostTask.chips(on: m, channelTask: channelTask).map(PostChip.task) + (m.links ?? []).map(PostChip.link)
    }

    /// the chip's words in full, for "+N"'s help
    var fullWords: String {
        switch self {
        case .task(let t): PostTaskChip.fullWords(t)
        case .link(let url): PostLinkChip.fullWords(url)
        }
    }
}

/// A post's chips, on one line: as many as it holds, at most `most`, then "+N", which lists the rest with their
/// words (loupe, channel 2141 [19196]: two rows of chips outweighed the post on a phone).
struct PostChips: View {
    let chips: [PostChip]
    @State private var more = false
    /// the item h/l have ringed on the Mac's selected post (PostItems, MB-682): a chip's id; one behind "+N" rings "+N"
    @Environment(\.postItemRing) private var ring

    static let most = 4

    /// the chips drawn when `fit` of them fit on the line (at most `most`, and always one), and those behind "+N"
    static func split<Chip>(_ chips: [Chip], fitting fit: Int = most) -> (shown: [Chip], more: [Chip]) {
        let k = max(1, min(fit, most))
        return chips.count <= k ? (chips, []) : (Array(chips.prefix(k)), Array(chips.dropFirst(k)))
    }

    var body: some View {
        ViewThatFits(in: .horizontal) {                 // the most the line holds: four, three, two, else one and "+N"
            row(4)
            row(3)
            row(2)
            row(1)
        }
    }

    private func row(_ fit: Int) -> some View {
        let parts = Self.split(chips, fitting: fit)
        let shape = RoundedRectangle(cornerRadius: Radius.chip)
        return HStack(spacing: 4) {
            ForEach(parts.shown) { c in chip(c).itemRing(ring == c.id, shape) }
            if !parts.more.isEmpty { moreButton(parts.more).itemRing(parts.more.contains { $0.id == ring }, shape) }
        }
        .fixedSize()
    }

    @ViewBuilder private func chip(_ chip: PostChip, words: Bool = false) -> some View {
        switch chip {
        case .task(let task): PostTaskChip(task: task, words: words)
        case .link(let url): PostLinkChip(url: url)
        }
    }

    private func moreButton(_ rest: [PostChip]) -> some View {
        Button { more = true } label: {
            Text("+\(rest.count)").font(.caption.weight(.semibold)).monospacedDigit().foregroundStyle(.secondary)
                .padding(.horizontal, 7).padding(.vertical, 3)
                .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
                .contentShape(RoundedRectangle(cornerRadius: Radius.chip))
        }
        .buttonStyle(.plain)
        .clickable()
        .help(rest.map(\.fullWords).joined(separator: "\n"))
        .accessibilityLabel("\(rest.count) more")
        .accessibilityIdentifier("task-chips-more")
        .popover(isPresented: $more) {
            VStack(alignment: .leading, spacing: Space.s) {
                ForEach(rest) { c in
                    chip(c, words: true)
                    switch c {
                    // the title or address opens it too, as its chip does (MB-660)
                    case .task(let task):
                        RefLink(Ref.item(task.ref ?? task.id)) {
                            Text(task.title).font(.caption).foregroundStyle(.secondary).lineLimit(2).multilineTextAlignment(.leading)
                        }
                    case .link(let url):
                        if let to = URL(string: url) {
                            RefLink(to) { Text(url).font(.caption).foregroundStyle(.secondary).lineLimit(2).truncationMode(.middle) }
                        } else {
                            Text(url).font(.caption).foregroundStyle(.secondary).lineLimit(2).truncationMode(.middle)
                        }
                    }
                }
            }
            .padding(Space.m)
            .frame(minWidth: 220, alignment: .leading)
            .presentationCompactAdaptation(.popover)
        }
    }
}

extension EnvironmentValues {
    /// the item h/l have ringed on the Mac's selected post, as its PostItem.id says it (MB-682): the post's face, chips,
    /// files and words each ring their own
    @Entry var postItemRing: String? = nil
}

extension View {
    /// The ring round an item h/l have picked on the Mac (MB-682): the theme's accent, just outside it.
    func itemRing(_ on: Bool, _ shape: some Shape) -> some View {
        overlay {
            if on { shape.stroke(Tone.new, lineWidth: 2).padding(-3).allowsHitTesting(false).accessibilityHidden(true) }
        }
    }
}

/// A page a post links, as its chip (EXT-83): the extension's icon and the words its pill would say when an extension
/// knows the link (ExtensionLinks: a Spacesheep page's title), else a link's icon and its host and path; opening it as
/// a post's links open (RefLink).
struct PostLinkChip: View {
    @Environment(\.colorScheme) private var scheme
    let url: String

    /// what the chip says, and the extension that knows the link, if one does
    static func label(_ url: String, rules: [ExtensionLinks.Rule] = ExtensionLinks.rules) -> (title: String, ext: ExtensionLinks.Link?) {
        if let ext = ExtensionLinks.parse(url, rules: rules) { return (ext.label, ext) }
        return (place(url), nil)
    }

    /// "example.com/docs/setup": its host and path, without a trailing slash, at most 40 characters
    static func place(_ url: String) -> String {
        guard let u = URLComponents(string: url), let host = u.host, !host.isEmpty else { return url }
        var path = u.percentEncodedPath.removingPercentEncoding ?? u.path
        while path.hasSuffix("/") { path.removeLast() }
        let words = host + path
        return words.count > 40 ? String(words.prefix(39)) + "…" : words
    }

    /// "Spacesheep · https://spacesheep.dev/@james/plan", for its help and "+N"
    static func fullWords(_ url: String) -> String {
        label(url).ext.map { "\($0.name) · \(url)" } ?? url
    }

    var body: some View {
        let said = Self.label(url), title = said.title, ext = said.ext
        if let link = URL(string: url) {
            RefLink(link) {
                HStack(spacing: 4) {
                    Image(systemName: ext.flatMap { ExtensionList.icon(id: $0.ext) } ?? "link")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(ext == nil ? Color.secondary : PillText.color("extension", dark: scheme == .dark))
                    Text(title).fontWeight(.semibold).foregroundStyle(Tone.new)
                }
                .lineLimit(1)
                .font(.caption.weight(.medium))
                .padding(.horizontal, 7).padding(.vertical, 3)
                .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
                .contentShape(RoundedRectangle(cornerRadius: Radius.chip))
            }
            .fixedSize()
            .help(Self.fullWords(url) + ": open it")
            .accessibilityLabel("\(ext?.name ?? "Link"): \(title)")
            .accessibilityHint("Opens the page")
            .accessibilityIdentifier("link-chip")
        }
    }
}

/// One task's chip on a post: its state's icon and its ref (`◑ MB-611`), the state in words only in its help and the
/// popover (`words`); opening its card as any reference does, and dimmed once it's done.
struct PostTaskChip: View {
    let task: PostTask
    var words = false

    /// "MB-611 · In review · Every reference carries its object"
    static func fullWords(_ task: PostTask) -> String { "\(task.ref ?? "Task") · \(task.state) · \(task.title)" }

    var body: some View {
        RefLink(Ref.item(task.ref ?? task.id)) {
            Group {
                if words {
                    TaskChipLabel(task: task)
                } else {
                    HStack(spacing: 4) {
                        if let column = ProjectColumn(rawValue: task.category) { ColumnDot(column: column, size: 9) }
                        Text(task.ref ?? "Task").fontWeight(.semibold).monospacedDigit().foregroundStyle(Tone.new)
                    }
                    .lineLimit(1)
                    .font(.caption.weight(.medium))
                    .padding(.horizontal, 7).padding(.vertical, 3)
                    .background(Color.secondary.opacity(Fill.chip), in: RoundedRectangle(cornerRadius: Radius.chip))
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: Radius.chip))
        }
        .opacity(task.isDone ? 0.55 : 1)
        .fixedSize()
        .help(Self.fullWords(task) + (words ? "" : ": open its card"))
        .accessibilityLabel(TaskChip.words(task))
        .accessibilityHint("Opens the task")
        .accessibilityIdentifier("task-chip")
    }
}
