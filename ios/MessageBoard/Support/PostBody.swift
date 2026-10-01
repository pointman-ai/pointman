import SwiftUI

// A post's text as a thread shows it: long posts fold after about 8 lines ("Show more"), tables
// are drawn as tables (PostTables.swift), and an agent's "✅" result reads as finished, in a card
// of its own. Shared with the Mac (SwiftUI only).

enum PostShape {
    static let foldLines = 8

    #if os(macOS)
    static let charsPerLine = 90
    #else
    static let charsPerLine = 40
    #endif

    /// The lines some text takes, counting wrapped lines roughly.
    static func lines(_ text: String, charsPerLine: Int = charsPerLine) -> Int {
        text.split(separator: "\n", omittingEmptySubsequences: false)
            .reduce(0) { $0 + max(1, ($1.count + charsPerLine - 1) / charsPerLine) }
    }

    /// The lines a table takes: its header and rows, and the space around it.
    static func lines(_ table: MarkdownTable) -> Int { table.rows.count + 2 }

    /// Long enough to fold: more than a couple of lines past the fold.
    static func isLong(_ body: String, charsPerLine: Int = charsPerLine) -> Bool {
        var n = 0
        for part in PostSegments.split(body) {
            switch part {
            case .text(let text): n += lines(text, charsPerLine: charsPerLine)
            case .table(let table): n += lines(table)
            }
        }
        return n > foldLines + 2
    }

    /// One part of a post as shown: all of it, or (folded) its first `lines` lines or `rows` rows.
    struct Shown {
        let part: PostSegment
        var lines: Int? = nil
        var rows: Int? = nil
    }

    /// A post's parts as shown: all of them, or folded, those within the fold, the last cut short.
    static func shown(_ parts: [PostSegment], folded: Bool, charsPerLine: Int = charsPerLine) -> [Shown] {
        var out: [Shown] = []
        var left = folded ? foldLines : Int.max
        for part in parts where left > 0 {
            switch part {
            case .text(let text):
                let n = lines(text, charsPerLine: charsPerLine)
                out.append(Shown(part: part, lines: n > left ? left : nil))
                left -= n
            case .table(let table):
                let n = lines(table)
                out.append(Shown(part: part, rows: n > left ? max(1, left - 2) : nil))
                left -= n
            }
        }
        return out
    }

    /// An agent's result: the post starts with ✅.
    static func isResult(_ body: String) -> Bool { body.hasPrefix("✅") }
}

struct PostBody: View {
    let message: Message
    /// open from the start (the post you came to read)
    var expanded = false
    @State private var open = false

    var body: some View {
        let parts = PostSegments.split(message.body)
        let long = PostShape.isLong(message.body)
        let folded = long && !open && !expanded
        VStack(alignment: .leading, spacing: 4) {
            if parts.count == 1, case .text = parts[0] {
                MessageText(text: message.body, attachments: message.attachments)
                    .lineLimit(folded ? PostShape.foldLines : nil)
            } else {
                VStack(alignment: .leading, spacing: Space.m) {
                    ForEach(Array(PostShape.shown(parts, folded: folded).enumerated()), id: \.offset) { _, shown in
                        switch shown.part {
                        case .text(let text):
                            MessageText(text: text, attachments: message.attachments).lineLimit(shown.lines)
                        case .table(let table):
                            PostTable(table: table, rows: shown.rows)
                        }
                    }
                }
            }
            if long && !expanded {
                Button(open ? "Show less" : "Show more") { withAnimation(.snappy(duration: 0.2)) { open.toggle() } }
                    .font(.footnote.weight(.semibold)).foregroundStyle(.tint)
                    .buttonStyle(.plain).clickable()
                    #if os(iOS)
                    .frame(minHeight: 44, alignment: .leading).contentShape(Rectangle())
                    #endif
                    .accessibilityIdentifier("fold-post")
            }
        }
        .modifier(ResultCard(on: PostShape.isResult(message.body)))
    }
}

/// A "✅" result in a card: the end of a task, so it looks finished.
private struct ResultCard: ViewModifier {
    let on: Bool

    func body(content: Content) -> some View {
        if on {
            content
                .padding(.horizontal, 12).padding(.vertical, 10)
                .frame(maxWidth: .infinity, alignment: .leading)
                .statusCard(Tone.done)
        } else {
            content
        }
    }
}
