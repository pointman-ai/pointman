import SwiftUI

// Needs you (Zeigarnik, Pareto): the open loops that are yours, on top of the inbox: decisions for
// you, and agents' questions that @mention you and you haven't answered. They stay until you answer
// or mark them Done. Shared with the Mac (SwiftUI only).

/// One thing waiting on you: a decision (the warm hand) or a question, where, who asked and what.
struct NeedsYouRow: View {
    @Environment(AppModel.self) private var model
    let item: NeedsYouItem

    var body: some View {
        let m = item.message
        HStack(alignment: .top, spacing: 10) {
            Avatar(member: m.author, size: 28)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    Image(systemName: item.isDecision ? "hand.point.up.left.fill" : "questionmark.bubble.fill")
                        .font(.caption2)
                        .foregroundStyle(item.isDecision ? DecisionCard.warm : Color.accentColor)
                    Text(item.isDecision ? "Decision" : "Question").font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Text(where_).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    Spacer(minLength: 4)
                    Text(Fmt.ago(m.createdAt)).font(.caption).foregroundStyle(.secondary)
                }
                Text(item.thread.title ?? "Thread \(item.thread.id)").fontWeight(.semibold).lineLimit(1)
                (Text(m.author?.name ?? "Someone").fontWeight(.medium)
                 + Text("  ") + Text(MessageText.attributed(GitHubLinks.shorten(m.body))).foregroundStyle(.secondary))
                    .font(.callout).lineLimit(2)
                if let d = m.decision {
                    Text(d.options.enumerated().map { "\($0.offset + 1). \($0.element)" }.joined(separator: "   "))
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }

    private var where_: String {
        if item.channel.kind == "dm" { return "· DM" }
        return item.channel.name.map { "· #\($0)" } ?? ""
    }
}
