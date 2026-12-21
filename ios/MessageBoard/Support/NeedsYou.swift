import SwiftUI

// Needs you (Zeigarnik, Pareto): the open loops that are yours, on top of the inbox: decisions for
// you, and agents' questions that @mention you and you haven't answered. They stay until you answer
// or mark them Done. Shared with the Mac (SwiftUI only).

/// One thing waiting on you: a decision (the hand) or a question, where, who asked and what. Drawn from
/// Needs you's own items (the Inbox) and from a `cards` list's items (Today's Waiting on you, any pane's),
/// the same either way.
/// A Needs you row's background in a list: lit (NeedsYouLit), or the highlight's chip while its channel is open.
struct NeedsYouRowBackground: View {
    let open: Bool

    var body: some View {
        if open {
            Tone.highlight.opacity(Fill.chip)
        } else {
            NeedsYouLit(radius: Radius.control).padding(.horizontal, Space.s).padding(.vertical, 2)
        }
    }
}

/// Asked of you's header in the Inbox's For you (MB-849, the design page's): its name and count in orange, its order,
/// and All done (⌥E on the Mac), which clears them all with one Undo.
struct AskedHeader: View {
    let count: Int
    var allDone: (() -> Void)? = nil
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: Space.xs))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: Space.s))
        layout {
            Text("Asked of you · \(count)").font(.subheadline.weight(.semibold)).foregroundStyle(Tone.warm)
                .accessibilityLabel("Asked of you, \(count), oldest first")
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("asked-of-you")
            // on iOS the section header's own grey, as "Everything else" has (a .secondary in a header greys it twice)
            Text("oldest first").font(.caption).accessibilityHidden(true)
            if !typeSize.isAccessibilitySize { Spacer(minLength: Space.s) }
            if let allDone {
                Button(Self.allDoneTitle, action: allDone)
                    .font(.caption.weight(.semibold)).buttonStyle(.borderless).tint(Tone.warm)
                    .accessibilityHint("Clears every request and question here, with Undo")
                    .accessibilityIdentifier("asked-all-done")
            }
        }
        .textCase(nil)
        .padding(.vertical, 2)
    }

    /// sentence case on every device, as a button (the Mac's menu item keeps keys.toml's "All Done")
    static let allDoneTitle = "All done"
}

/// An Asked of you row's background in a list (MB-849): its orange tint, or the highlight's chip while its channel is open.
struct AskedRowBackground: View {
    let open: Bool

    var body: some View {
        if open {
            Tone.highlight.opacity(Fill.chip)
        } else {
            AskedLit(radius: Radius.control).padding(.horizontal, Space.s).padding(.vertical, 2)
        }
    }
}

struct NeedsYouRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    /// who you are: a mention of you in what they said is red, as in the channel (MentionsOfYou)
    @Environment(AppModel.self) private var model: AppModel?
    /// who asked: their face, and their name before what they said
    let face: Member?
    let icon: String
    let tint: Color
    /// "Decision", "Request" or "Question"
    let label: String
    /// where it is, when the title doesn't say: "DM"
    let context: String?
    let at: Double?
    let title: String
    /// what they said (markdown)
    let text: String
    /// the decision's options, on a line
    let note: String?

    init(face: Member?, icon: String, tint: Color, label: String, context: String?, at: Double?,
         title: String, text: String, note: String?) {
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

    /// `asked`: one of Asked of you's (MB-849), in Tone.warm; else Needs you's.
    init(item: NeedsYouItem, asked: Bool = false) {
        let m = item.message
        self.init(face: m.author, icon: item.symbol,
                  // a decision here waits on you: Needs you's red (brand v2); a request or question, Asked of you's orange
                  tint: asked ? Tone.warm : Tone.needsYou, label: item.label,
                  context: item.channel.isDM ? "DM" : nil,
                  at: m.createdAt,
                  title: item.channel.title ?? "Channel \(item.channel.id)", text: m.body,
                  note: m.decision.map { d in d.options.enumerated().map { "\($0.offset + 1). \($0.element)" }.joined(separator: "   ") })
    }

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            faceLink
            VStack(alignment: .leading, spacing: Space.xs) {
                if typeSize.isAccessibilitySize {     // the largest sizes: what and where, then when
                    (Text(Image(systemName: icon)).foregroundStyle(tint)
                     + Text(" " + label).fontWeight(.semibold)
                     + Text(" " + where_))
                        .font(.caption).foregroundStyle(.secondary)
                    if let at { Text(Fmt.ago(at)).font(.mono(.caption)).foregroundStyle(.secondary) }
                } else {
                    HStack(spacing: 5) {
                        Image(systemName: icon).font(.caption2).foregroundStyle(tint)
                        Text(label).font(.caption.weight(.semibold))
                            .foregroundStyle(.secondary).lineLimit(1).fixedSize()      // the channel gives way, not "Re-quest"
                        whereLink
                        Spacer(minLength: 4)
                        // whole, on one line: in a narrow card (Today beside a hidden sidebar) it broke into "55 min" over
                        // "ago" while the channel kept its room
                        if let at { Text(Fmt.ago(at)).font(.mono(.caption)).foregroundStyle(.secondary).lineLimit(1).fixedSize() }
                    }
                }
                Text(title).fontWeight(.semibold)
                    .lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
                (Text(face?.name ?? "Someone").fontWeight(.medium)
                 + Text("  ") + Text(MessageText.attributed(PostLinks.shorten(text), me: model?.me?.handle)).foregroundStyle(.secondary))
                    .font(.subheadline).lineLimit(typeSize.isAccessibilitySize ? 4 : 2).linksUntapped()
                if let note {
                    Text(note)
                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())                       // the words take no taps of their own, nor the gap by the time (MB-990)
        .accessibilityElement(children: .combine)
    }

    private let avatarSize: CGFloat = 34               // the Inbox's rows, so the columns line up

    private var where_: String { context.map { "· \($0)" } ?? "" }

    /// who asked: their profile, a tap of its own inside the row's (MB-660)
    @ViewBuilder private var faceLink: some View {
        if let face {
            RefLink(Ref.member(face.handle)) { Avatar(member: face, size: avatarSize) }
                .accessibilityLabel("\(face.name)'s profile")
        } else {
            Avatar(member: face, size: avatarSize)
        }
    }

    /// where it is, when it's a DM
    @ViewBuilder private var whereLink: some View {
        if context != nil { Text(where_).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
    }

    /// What it names, for its row's menu (RefMenuItems) and the selection's references: who asked, the channel, the
    /// channel, then the links in what they said.
    @MainActor
    static func refs(_ item: NeedsYouItem) -> [RefTarget] {
        let m = item.message
        var out: [RefTarget] = []
        if let a = m.author { out.append(.member(a.handle, name: a.name)) }
        out.append(.channel(item.channel.id, title: item.channel.title, dm: item.channel.isDM))
        return out + RefTargets.links(inPost: m.body)
    }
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
                targetLink {
                    VStack(alignment: .leading, spacing: Space.xs) {
                        header
                        Text(record.name).fontWeight(.semibold)      // the largest sizes: all of it (MB-1159)
                            .lineLimit(typeSize.isAccessibilitySize ? nil : 1)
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
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)   // the whole width, 44 pt at least
                    .contentShape(Rectangle())
                    .accessibilityElement(children: .combine)
                }
                .modifier(NeedsVoiceActions(target: .record(record)))   // Mark complete, Dismiss on what VoiceOver reads
                .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }     // under the text, as a post's is
                if typeSize.isAccessibilitySize, !place.isEmpty || button != nil || offersDone {
                    // the largest sizes: one under the other, the button wrapping in the row's width (MB-1159)
                    VStack(alignment: .leading, spacing: Space.s) {
                        placeLabel
                        buttonView
                    }
                } else if !place.isEmpty || button != nil || offersDone {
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

    /// where it is, each part opening its own: the agent's profile, the machine, and the app it's from in words (MB-660)
    @ViewBuilder private var placeLabel: some View {
        if let workflow = WorkflowRefs.workflow(of: record) {      // a workflow's card: its chip, which opens it (MB-657)
            WorkflowChip(look: WorkflowStates.shared.look(workflow), written: workflow, url: WorkflowRefs.url(workflow))
                .task { await WorkflowStates.shared.refresh(model?.api) }
        } else if !place.isEmpty {
            // at the largest sizes one under another: in a line, the machine's chip pushed the row off the screen's edge
            let layout = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4))
                : AnyLayout(HStackLayout(spacing: 4))
            layout {
                if !typeSize.isAccessibilitySize {
                    Image(systemName: record.machine == nil ? "person.crop.circle" : "desktopcomputer")
                }
                if let agent = record.agent {
                    RefLink(Ref.member(agent)) { Text("@\(agent)") }
                }
                if let machine = record.machine {
                    if record.agent != nil, !typeSize.isAccessibilitySize { Text("·") }
                    if let model, typeSize.isAccessibilitySize {     // the chip doesn't wrap: its words, which do
                        let look = model.look(machine: machine)
                        RefLink(Ref.machine(machine)) { Text([look.label, look.state].compactMap { $0 }.joined(separator: " · ")) }
                    } else if let model {               // the machine with its state, opening it (MB-660)
                        RefChip(model.look(machine: machine), url: Ref.machine(machine), small: true)
                    } else {
                        RefLink(Ref.machine(machine)) { Text(MachineNames.shared.name(machine)) }
                    }
                }
                if let app = record.app {
                    if record.agent != nil || record.machine != nil, !typeSize.isAccessibilitySize { Text("·") }
                    Text(app)
                }
            }
            .font(.caption).foregroundStyle(.secondary).lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
        }
    }

    /// What it is and says opens what it's about (MB-1159; record.target): the post or channel its button links, the
    /// button's own link, its workflow, an agent's session where it waits for you, the agent, the machine. The lists leave
    /// out a record with none (AppModel.showRecords).
    @ViewBuilder private func targetLink(@ViewBuilder _ content: () -> some View) -> some View {
        switch target {
        case .link(let url)?:
            RefLink(url) { content() }
                .accessibilityHint(RecordTarget.link(url).hint)
                .accessibilityIdentifier("needs-record-row")
        case .session(let handle)?:
            Button { Task { await model?.openSession(handle) } } label: { content() }
                .buttonStyle(.plain)
                .accessibilityHint(RecordTarget.session(handle).hint)
                .accessibilityIdentifier("needs-record-row")
        case nil:
            content()
        }
    }

    /// where a tap on it goes: an agent's session only for those who can open one (the workspace's owners)
    private var target: RecordTarget? { record.target(sessions: model?.canOpenTerminals ?? false) }

    /// What it names, for its row's menu and the selection's references: its channel, the agent, the machine.
    static func refs(_ record: NeedRecord) -> [RefTarget] {
        var out: [RefTarget] = []
        if let channel = record.channel { out.append(.channel(channel, title: nil)) }
        if let agent = record.agent { out.append(.member(agent)) }
        if let machine = record.machine { out.append(.machine(machine)) }
        return out
    }

    /// the one button: a terminal's link opens that terminal, a page opens as links do; an agent's call's Join joins it
    /// too, beside its card (VOICE-25)
    @ViewBuilder private var buttonView: some View {
        if offersDone, let model {
            doneView(model)          // nothing to open: Done is what there is to do, in sight (MB-1159)
        } else if let button {
            Button {
                open?(button.url)
                if let call = record.call, let model { CallToggle.join(call, model: model) }
            } label: {
                Label(button.label, systemImage: record.call != nil ? "phone.fill" : record.opensTerminal ? "apple.terminal" : "arrow.up.right.square")
                    .labelStyle(.titleAndIcon).lineLimit(typeSize.isAccessibilitySize ? 3 : 1)
            }
            .buttonStyle(.bordered).controlSize(.small).font(.smallControl)
            // whole on a line, or at the largest sizes wrapping in the row's width: never under the system's strip
            .fixedSize(horizontal: !typeSize.isAccessibilitySize, vertical: true)
            .accessibilityIdentifier("needs-record-open")
        }
    }

    /// nothing to open, and it can be marked complete: its row has Done
    private var offersDone: Bool { target == nil && model?.canAct(on: .record(record)) == true }

    /// Done, on a row with nothing to open (core's words only, as core/relays/bytes): marks it complete, with Undo, as
    /// the swipe's Complete does
    private func doneView(_ model: AppModel) -> some View {
        Button { withAnimation(.snappy) { model.needs(.complete, .record(record)) } } label: {
            Label("Done", systemImage: "checkmark").labelStyle(.titleAndIcon)
                .frame(minHeight: 36)      // 44 pt with the bordered button's own inset (NeedsRecordsUITests measures it)
        }
        .buttonStyle(.bordered).controlSize(.small).font(.smallControl).fixedSize()
        .accessibilityHint("Marks it complete")
        .accessibilityIdentifier("needs-record-done")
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

    /// "Blocked · waiting for permission", and when; at the largest sizes when goes under it, as a post's row has it
    @ViewBuilder private var header: some View {
        if typeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: Space.xs) {
                (Text(Image(systemName: symbol)).foregroundStyle(tint)
                 + Text(" " + record.stateLabel).fontWeight(.semibold) + Text(record.kindWords.map { " · \($0)" } ?? ""))
                    .font(.caption).foregroundStyle(.secondary).lineLimit(3)
                    .fixedSize(horizontal: false, vertical: true)      // its lines, never cut short (MB-1159)
                Text(Fmt.ago(record.updatedAt)).font(.mono(.caption)).foregroundStyle(.secondary)
            }
        } else {
            wideHeader
        }
    }

    private var wideHeader: some View {
        HStack(spacing: 5) {
            Image(systemName: symbol).font(.caption2).foregroundStyle(tint)
            (Text(record.stateLabel).fontWeight(.semibold) + Text(record.kindWords.map { " · \($0)" } ?? ""))
                .font(.caption).foregroundStyle(.secondary).lineLimit(typeSize.isAccessibilitySize ? 2 : 1)
            Spacer(minLength: 4)
            Text(Fmt.ago(record.updatedAt)).font(.mono(.caption)).foregroundStyle(.secondary).lineLimit(1).fixedSize()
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

    /// done is green; blocked and failed are what needs you (red), a decision waiting on you too, as a post's is (brand
    /// v2); an agent's call is calm green, as its card's Join (loupe, 21420 [22238]): it waits for you, nothing's wrong
    static func tint(_ r: NeedRecord) -> Color {
        if r.call != nil { return Tone.done }
        return r.state == "done" ? Tone.done : Tone.needsYou
    }

    private let avatarSize: CGFloat = 34               // a post's face, so the columns line up
}
