import SwiftUI

// Slack's keyboard for posts: from the reply box ⇧Tab (or → in the thread list, or ⌥⌘↑) selects
// the last post; ↑↓ or K/J move; then R reacts (1–6 picks), E edits, ⌫ deletes, O replies,
// ⇧Y copies its link and Y its text. Esc goes back to typing, ⌥⌘← (past the leftmost panel) to the list.
// The posts only take the keys when you move there, never while you're typing.
// James's way through them (MB-682, thread 5179 [23634]): Esc in the reply box goes up to the posts with none picked, k or
// ↑ then the newest; ↩ opens a post's side thread to read (or starts one, its box ready), ⇧↩ quotes it; h/l ring its
// items one at a time (its author's face, its chips and files, then what its words name), ↩ opening the ringed one as
// a click does and Esc going back to the post. The ring is the posts' own keys, not focus: chips take no Tab stops.

enum PostKeys {
    /// The post above (-1) or below (+1) the selected one, in the thread's order; with nothing
    /// selected yet, the newest.
    static func step(_ ids: [Int], from selected: Int?, by: Int) -> Int? {
        guard !ids.isEmpty else { return nil }
        guard let selected, let i = ids.firstIndex(of: selected) else { return ids.last }
        return ids[min(max(i + by, 0), ids.count - 1)]
    }

    /// The last post key a thread's posts took (its thread and action), for keys-smoke's checks of which panel has the
    /// keys (MB-619): off unless they turn it on.
    @MainActor static var noting = false
    @MainActor static var last: (thread: Int, action: String)?

    @MainActor static func took(_ action: String, in thread: Int) {
        if noting { last = (thread, action) }
    }

    /// What a post action does with no post picked (Esc from the reply box left none): the moves and the keys that leave
    /// pick or go as ever; the rest pick the newest first, rather than act on a post that isn't marked.
    static func picksFirst(_ action: String) -> Bool {
        !["post.next", "post.previous", "post.first", "post.last", "post.to_reply", "post.to_list", "post.search",
          "post.shortcuts"].contains(action)
    }
}

/// One thing in a post that h/l can ring and ↩ opens (MB-682): its author's face, a chip (a task, a page it links), a file,
/// or a link in its words (a mention, a ref, a pill, a link).
struct PostItem: Equatable, Identifiable {
    enum Kind: Equatable { case author, chip, file, words }
    /// what the ring's view knows it by: "author", the chip's id ("task task_12", "link https://…"), "file 700", "words <url>"
    let id: String
    let kind: Kind
    /// what ↩ opens, as its click does: a link, or a file's route
    var url: URL? = nil
    var route: Route? = nil
    /// what VoiceOver says of it
    let label: String

    /// the ring's id for a link in a post's words
    static func words(_ url: URL) -> String { "words " + url.absoluteString }
}

enum PostItems {
    /// A post's items, in the order h/l ring them: its author's face (`face`: where its row draws one, not under the one
    /// before it by the same person), its chips (its tasks, then the pages it links), its files as drawn, then the links in
    /// its words in the order written. Each thing once: a ref a chip has, or @ its author, isn't ringed again in its words.
    /// None on a deleted post.
    @MainActor static func of(_ m: Message, threadTask: String?, face: Bool = true, model: AppModel?) -> [PostItem] {
        of(m, threadTask: threadTask, face: face, words: words(of: m, model: model))
    }

    static func of(_ m: Message, threadTask: String?, face: Bool = true, words: [AttributedString]) -> [PostItem] {
        guard !m.deleted else { return [] }
        var out: [PostItem] = []
        if face, let author = m.author, !author.handle.isEmpty {
            out.append(PostItem(id: "author", kind: .author, url: Ref.member(author.handle), label: "\(author.name)'s profile"))
        }
        for chip in PostChip.on(m, threadTask: threadTask) {
            switch chip {
            case .task(let task):
                out.append(PostItem(id: chip.id, kind: .chip, url: Ref.item(task.ref ?? task.id), label: TaskChip.words(task)))
            case .link(let link):
                guard let url = URL(string: link) else { continue }
                let said = PostLinkChip.label(link)
                out.append(PostItem(id: chip.id, kind: .chip, url: url, label: "\(said.ext?.name ?? "Link"): \(said.title)"))
            }
        }
        let files = Array(m.attachments.prefix(8))                      // as AttachmentsView draws them; the eighth "+n" opens all
        for (i, a) in files.enumerated() {
            let more = m.attachments.count > 1 && i == files.count - 1 && m.attachmentCount > files.count
            out.append(PostItem(id: "file \(a.asset.id)", kind: .file, route: more ? .message(m.id) : a.route(in: m),
                                label: more ? "\(m.attachmentCount - files.count + 1) more files" : "File: \(a.asset.title)"))
        }
        var seen = Set(out.compactMap { $0.url?.absoluteString })
        for text in words {
            for (url, range) in text.runs[\.link] {
                guard let url, seen.insert(url.absoluteString).inserted else { continue }
                let written = String(text[range].characters).trimmingCharacters(in: .whitespacesAndNewlines)
                out.append(PostItem(id: PostItem.words(url), kind: .words, url: url, label: written.isEmpty ? url.absoluteString : written))
            }
        }
        return out
    }

    /// The words a post's row draws, each part as MessageText links it: its text's parts (not its tables, code or
    /// secrets), or a chart's caption; none for a card that says it all (a spawn, an extension's answer, a question).
    @MainActor static func words(of m: Message, model: AppModel?) -> [AttributedString] {
        guard !m.deleted, m.spawn == nil, m.extensionAnswer == nil else { return [] }
        // the body's parts with the post's time, as PostBody draws them (its UTC times are links); a chart's caption, drawn
        // outside PostBody, without
        func linked(_ text: String, posted: Date? = nil) -> AttributedString {
            MessageText.attributed(text, attachments: m.attachments, channel: m.channelId, model: model, posted: posted)
        }
        if m.chart != nil { return m.chartCaption.map { [linked($0)] } ?? [] }
        guard !m.body.isEmpty, m.question == nil else { return [] }
        var out: [AttributedString] = []
        for case .text(let text) in PostSegments.split(m.body) where !SecretPointers.has(text) { out.append(linked(text, posted: m.date)) }
        return out
    }

    /// The item after (+1) or before (-1) the ringed one, round from the last to the first and back; from none, the
    /// first (l) or the last (h).
    static func step(_ items: [PostItem], from ringed: String?, by: Int) -> PostItem? {
        guard !items.isEmpty else { return nil }
        guard let ringed, let i = items.firstIndex(where: { $0.id == ringed }) else { return by > 0 ? items.first : items.last }
        return items[(i + by % items.count + items.count) % items.count]
    }

    /// VoiceOver's words for the ringed one: "Task PFE-12, In progress: Ship the relay, 2 of 5".
    static func said(_ item: PostItem, in items: [PostItem]) -> String {
        "\(item.label), \((items.firstIndex(of: item) ?? 0) + 1) of \(items.count)"
    }
}

/// What VoiceOver hears of the ring (MB-682): the posts' keys are a hidden element of their own, so the ringed item is
/// said rather than focused.
enum PostRing {
    /// what it has said, for keys-smoke's checks: off unless they turn PostKeys.noting on
    @MainActor static var said: [String] = []

    @MainActor static func say(_ words: String) {
        if PostKeys.noting { said.append(words) }
        AccessibilityNotification.Announcement(words).post()
    }
}

/// A ring around the link of a text h/l have picked (MB-682): where the runs marked ItemRing landed, from the text's own
/// layout. Only on the one text that has the ringed link, as reading the layout lays the text out again (LinkCursor).
struct ItemRingOverlay: ViewModifier {
    /// the text has the ringed link
    let on: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        if on {
            content.overlayPreferenceValue(Text.LayoutKey.self) { layouts in
                GeometryReader { geo in
                    ForEach(Array(Self.rects(layouts, in: geo).enumerated()), id: \.offset) { _, r in
                        RoundedRectangle(cornerRadius: 4, style: .continuous).stroke(Tone.new, lineWidth: 2)
                            .frame(width: r.width + 4, height: r.height + 2).position(x: r.midX, y: r.midY)
                    }
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
        } else {
            content
        }
    }

    /// the ringed runs' bounds, one rect a line
    static func rects(_ layouts: [Text.LayoutKey.AnchoredLayout], in geo: GeometryProxy) -> [CGRect] {
        var out: [CGRect] = []
        for anchored in layouts {
            let origin = geo[anchored.origin]
            for line in anchored.layout {
                let rings = line.filter { $0[ItemRing.self] != nil }.map(\.typographicBounds.rect).filter { $0.width > 0.5 }
                if let first = rings.first {
                    out.append(rings.dropFirst().reduce(first) { $0.union($1) }.offsetBy(dx: origin.x, dy: origin.y))
                }
            }
        }
        return out
    }
}

/// Under the selected post while R waits for a number: which number is which reaction.
struct ReactKeysHint: View {
    var body: some View {
        HStack(spacing: Space.s) {
            ForEach(Array(MessageRow.quickReactions.enumerated()), id: \.offset) { i, e in
                Text("\(i + 1) \(e)").monospacedDigit()
            }
            Text("esc").foregroundStyle(.secondary)
        }
        .font(.callout)
        .padding(.horizontal, Space.m).padding(.vertical, Space.xs)
        .background(.regularMaterial, in: Capsule())
        .overlay(Capsule().stroke(.quaternary))
        .shadow(color: .black.opacity(0.1), radius: 3, y: 1)
        .accessibilityLabel("Press 1 to 6 to react, Escape to cancel")
    }
}
