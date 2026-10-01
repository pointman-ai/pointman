import SwiftUI

// Slack's keyboard for posts: from the reply box ⇧Tab (or → in the thread list, or ⌥⌘↑) selects
// the last post; ↑↓ or K/J move; then R reacts (1–6 picks), E edits, ⌫ deletes, Return replies,
// L copies its link and C its text. Esc goes back to typing, ← to the list. The posts only take the
// keys when you move there, never while you're typing.

enum PostKeys {
    /// The post above (-1) or below (+1) the selected one, in the thread's order; with nothing
    /// selected yet, the newest.
    static func step(_ ids: [Int], from selected: Int?, by: Int) -> Int? {
        guard !ids.isEmpty else { return nil }
        guard let selected, let i = ids.firstIndex(of: selected) else { return ids.last }
        return ids[min(max(i + by, 0), ids.count - 1)]
    }

    /// A post's own link: its thread, opened at it.
    static func link(_ m: Message) -> String {
        "messageboard://thread/\(m.threadId ?? m.id)?post=\(m.id)"
    }

    /// Replying to someone else's post starts with their @handle (once).
    static func reply(to m: Message, me: Int?, draft: String) -> String {
        guard let handle = m.author?.handle, m.author?.id != me, !draft.contains("@\(handle)") else { return draft }
        return draft.isEmpty ? "@\(handle) " : "@\(handle) \(draft)"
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
