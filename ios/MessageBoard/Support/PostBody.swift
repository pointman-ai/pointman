import SwiftUI

// A post's text as a thread shows it: long posts fold after about 8 lines ("Show more"), and an
// agent's "✅" result reads as finished, in a card of its own. Shared with the Mac (SwiftUI only).

enum PostShape {
    static let foldLines = 8

    #if os(macOS)
    static let charsPerLine = 90
    #else
    static let charsPerLine = 40
    #endif

    /// Long enough to fold: more than a couple of lines past the fold, counting wrapped lines roughly.
    static func isLong(_ body: String, charsPerLine: Int = charsPerLine) -> Bool {
        let lines = body.split(separator: "\n", omittingEmptySubsequences: false)
            .reduce(0) { $0 + max(1, ($1.count + charsPerLine - 1) / charsPerLine) }
        return lines > foldLines + 2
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
        let long = PostShape.isLong(message.body)
        let folded = long && !open && !expanded
        VStack(alignment: .leading, spacing: 4) {
            MessageText(text: message.body, attachments: message.attachments)
                .lineLimit(folded ? PostShape.foldLines : nil)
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
                .background(Color.green.opacity(0.07), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(Color.green.opacity(0.3)))
        } else {
            content
        }
    }
}
