import SwiftUI

// Needs you (Zeigarnik, Pareto): the open loops that are yours, on top of the inbox: decisions for
// you, and agents' questions that @mention you and you haven't answered. They stay until you answer
// or mark them Done. Shared with the Mac (SwiftUI only).

/// One thing waiting on you: a decision (the warm hand) or a question, where, who asked and what. Drawn from
/// Needs you's own items (the Inbox) and from a `cards` list's items (Today's Waiting on you, any pane's),
/// the same either way.
struct NeedsYouRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    /// who asked: their face, and their name before what they said
    let face: Member?
    let icon: String
    let tint: Color
    /// "Decision", "Request" or "Question"
    let label: String
    /// where it is: "#board-eng" or "DM"
    let context: String?
    let at: Double?
    let title: String
    /// what they said (markdown)
    let text: String
    /// the decision's options, on a line
    let note: String?

    init(face: Member?, icon: String, tint: Color, label: String, context: String?, at: Double?, title: String, text: String,
         note: String?) {
        self.face = face
        self.icon = icon
        self.tint = tint
        self.label = label
        self.context = context
        self.at = at
        self.title = title
        self.text = text
        self.note = note
    }

    init(item: NeedsYouItem) {
        let m = item.message
        self.init(face: m.author, icon: item.isDecision ? "hand.point.up.left.fill" : item.isRequest ? "hand.raised.fill" : "questionmark.bubble.fill",
                  tint: item.isDecision ? Tone.warm : Tone.needsYou, label: item.label,
                  context: item.channel.kind == "dm" ? "DM" : item.channel.name.map { "#\($0)" }, at: m.createdAt,
                  title: item.thread.title ?? "Thread \(item.thread.id)", text: m.body,
                  note: m.decision.map { d in d.options.enumerated().map { "\($0.offset + 1). \($0.element)" }.joined(separator: "   ") })
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            Avatar(member: face, size: avatarSize)
            VStack(alignment: .leading, spacing: Space.xs) {
                if typeSize.isAccessibilitySize {     // the largest sizes: what and where, then when
                    (Text(Image(systemName: icon)).foregroundStyle(tint)
                     + Text(" " + label).fontWeight(.semibold)
                     + Text(" " + where_))
                        .font(.caption).foregroundStyle(.secondary)
                    if let at { Text(Fmt.ago(at)).font(.caption).foregroundStyle(.secondary) }
                } else {
                    HStack(spacing: 5) {
                        Image(systemName: icon).font(.caption2).foregroundStyle(tint)
                        Text(label).font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary).lineLimit(1).fixedSize()      // the channel gives way, not "Re-quest"
                        Text(where_).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        Spacer(minLength: 4)
                        // whole, on one line: in a narrow card (Today beside a hidden sidebar) it broke into "55 min" over
                        // "ago" while the channel kept its room
                        if let at { Text(Fmt.ago(at)).font(.caption).foregroundStyle(.secondary).lineLimit(1).fixedSize() }
                    }
                }
                Text(title).fontWeight(.semibold)
                    .lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
                (Text(face?.name ?? "Someone").fontWeight(.medium)
                 + Text("  ") + Text(MessageText.attributed(PostLinks.shorten(text))).foregroundStyle(.secondary))
                    .font(.subheadline).lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
                if let note {
                    Text(note)
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }

    #if os(macOS)
    private let avatarSize: CGFloat = 28
    #else
    private let avatarSize: CGFloat = 34               // the Inbox's rows, so the columns line up
    #endif

    private var where_: String { context.map { "· \($0)" } ?? "" }
}
