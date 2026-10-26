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

/// One record waiting on you (MB-417; docs/dev/needs-you.md), beside Needs you's posts and drawn as they are: its
/// state, with blocked's kind in words ("waiting for permission"), what it is and what it says, how far along, where
/// (the machine, the app) and its one button. Where a post has its asker's face, a record has its state's mark, or the
/// agent's face when it's an agent's. Shared with the Mac.
struct NeedsRecordRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(AppModel.self) private var model: AppModel?
    let record: NeedRecord
    /// its button pressed: the link it opens (nil: the button isn't drawn)
    var open: ((URL) -> Void)? = nil

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            mark
            VStack(alignment: .leading, spacing: Space.xs) {
                VStack(alignment: .leading, spacing: Space.xs) {
                    header
                    Text(record.name).fontWeight(.semibold)
                        .lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
                    if let msg = record.msg, !msg.isEmpty {
                        Text(msg).font(.subheadline).foregroundStyle(.secondary)
                            .lineLimit(typeSize.isAccessibilitySize ? 6 : 3)
                    }
                    if let progress = record.progress {
                        HStack(spacing: Space.s) {
                            ProgressView(value: Double(min(max(progress, 0), 100)), total: 100).tint(Tone.working)
                            Text("\(progress)%").font(.caption.monospacedDigit()).foregroundStyle(.secondary).fixedSize()
                        }
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel("\(progress) percent")
                    }
                }
                .accessibilityElement(children: .combine)
                .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }     // under the text, as a post's is
                if !place.isEmpty || button != nil {
                    // where it is, and its button whole beside it; under it when they don't fit side by side
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .center, spacing: Space.s) {
                            placeLabel
                            Spacer(minLength: Space.s)
                            buttonView
                        }
                        VStack(alignment: .leading, spacing: Space.s) {
                            placeLabel
                            buttonView
                        }
                    }
                }
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder private var placeLabel: some View {
        if let workflow = WorkflowRefs.workflow(of: record) {      // a workflow's card: its chip, which opens it (MB-657)
            WorkflowChip(look: WorkflowStates.shared.look(workflow), written: workflow, url: WorkflowRefs.url(workflow))
                .task { await WorkflowStates.shared.refresh(model?.api) }
        } else if !place.isEmpty {
            Label(place, systemImage: record.machine == nil ? "person.crop.circle" : "desktopcomputer")
                .labelStyle(.titleAndIcon)
                .font(.caption).foregroundStyle(.secondary).lineLimit(1)
        }
    }

    /// the one button: a terminal's link opens that terminal, a page opens as links do; an agent's call's Join joins it
    /// too, beside its card (VOICE-25)
    @ViewBuilder private var buttonView: some View {
        if let button {
            Button {
                open?(button.url)
                if let call = record.call, let model { CallToggle.join(call, model: model) }
            } label: {
                Label(button.label, systemImage: record.call != nil ? "phone.fill" : record.opensTerminal ? "apple.terminal" : "arrow.up.right.square")
                    .labelStyle(.titleAndIcon).lineLimit(1)
            }
            .buttonStyle(.bordered).controlSize(.small).fixedSize().clickable()
            .accessibilityIdentifier("needs-record-open")
        }
    }

    /// the state's mark in a circle the size of a post's face, or the agent's face
    @ViewBuilder private var mark: some View {
        if let handle = record.agent, let member = Directory.shared.member(handle) {
            RefLink(Ref.member(handle)) {           // the agent it's about: its profile (MB-610)
                Avatar(member: member, size: avatarSize)
                    .overlay(alignment: .bottomTrailing) {
                        Image(systemName: symbol).font(.system(size: avatarSize * 0.32, weight: .bold)).foregroundStyle(tint)
                            .background(Circle().fill(.background).padding(-2))
                            .offset(x: 3, y: 3)
                    }
            }
            .accessibilityLabel("@\(handle)'s profile")
        } else {
            Circle().fill(tint.opacity(Fill.chip))
                .frame(width: avatarSize, height: avatarSize)
                .overlay { Image(systemName: symbol).font(.system(size: avatarSize * 0.45, weight: .semibold)).foregroundStyle(tint) }
                .accessibilityHidden(true)
        }
    }

    /// "Blocked · waiting for permission", and when
    private var header: some View {
        HStack(spacing: 5) {
            Image(systemName: symbol).font(.caption2).foregroundStyle(tint)
            (Text(record.stateLabel).fontWeight(.semibold) + Text(record.kindWords.map { " · \($0)" } ?? ""))
                .font(.caption).foregroundStyle(.secondary).lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
            Spacer(minLength: 4)
            Text(Fmt.ago(record.updatedAt)).font(.caption).foregroundStyle(.secondary).lineLimit(1).fixedSize()
        }
    }

    /// where it is and who said it: "@scene · mac-m4 · claude-code"
    private var place: String {
        [record.agent.map { "@\($0)" }, record.machine, record.app].compactMap { $0 }.joined(separator: " · ")
    }

    private var button: (label: String, url: URL)? { open == nil ? nil : record.button }

    private var symbol: String { Self.symbol(record) }
    private var tint: Color { Self.tint(record) }

    static func symbol(_ r: NeedRecord) -> String {
        if r.call != nil { return "phone.fill" }                 // an agent's call waiting for you (VOICE-29)
        switch r.state {
        case "done": return "checkmark.circle.fill"
        case "error": return "exclamationmark.triangle.fill"
        default:
            switch r.kind {
            case "permission": return "lock.shield.fill"
            case "question": return "questionmark.bubble.fill"
            case "auth": return "key.fill"
            case "setup": return "wrench.and.screwdriver.fill"
            case "decision": return "hand.point.up.left.fill"
            default: return "pause.circle.fill"
            }
        }
    }

    /// done is green; blocked and failed are what needs you (red), a decision the warm hand, as a post's is; an
    /// agent's call is calm green, as its card's Join (loupe, 21420 [22238]): it waits for you, nothing's wrong
    static func tint(_ r: NeedRecord) -> Color {
        if r.call != nil { return Tone.done }
        switch r.state {
        case "done": return Tone.done
        case "blocked" where r.kind == "decision": return Tone.warm
        default: return Tone.needsYou
        }
    }

    #if os(macOS)
    private let avatarSize: CGFloat = 28
    #else
    private let avatarSize: CGFloat = 34               // a post's face, so the columns line up
    #endif
}
