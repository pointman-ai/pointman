import PhotosUI
import SwiftUI

// MARK: - avatar

struct Avatar: View {
    let member: Member?
    var size: CGFloat = 36

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            AvatarFace(member: member, size: size)          // brand v2: the shape says person or agent, no star
            // An agent's harness logo (MB-742): its circle while it loads, nothing if it can't be had. Only a face with a
            // harness loads the catalogue.
            if let harness = HarnessBadge.harness(member) {
                HarnessBadge(harness: harness, size: Self.badgeSide(size)) { EmptyView() }
                    .offset(x: size * Self.badgeOut, y: size * Self.badgeOut)
            }
        }
        .accessibilityLabel(member.map { "\($0.name)\($0.isAgent ? ", agent" : $0.isRobot ? ", robot" : "")\(HarnessBadge.harness($0).map { ", \($0) harness" } ?? "")" } ?? "unknown")
    }

    /// the harness logo: its side on a face this size, and how far over the face's corner it goes
    static func badgeSide(_ size: CGFloat) -> CGFloat { max(9, size * 0.46) }
    static let badgeOut: CGFloat = 0.08

    /// where the harness logo is on a face drawn in `face`
    static func badge(on face: CGRect) -> CGRect {
        let side = badgeSide(face.width), out = face.width * badgeOut
        return CGRect(x: face.maxX + out - side, y: face.maxY + out - side, width: side, height: side)
    }
}

// MARK: - text

/// Markdown (inline) with @mentions in bold.
struct MessageText: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(AppModel.self) private var model: AppModel?
    /// the post's time: its UTC times are drawn in yours (LocalTimes, MB-690)
    @Environment(\.postedAt) private var postedAt
    let text: String
    var attachments: [Attachment] = []
    /// false while it's folded (PostBody): selecting text that's cut off misbehaved on the Mac
    var selectable = true

    /// the projects' keys, for task refs: the loaded projects (so posts draw again when they load), else
    /// the ones kept from last time
    private var taskKeys: Set<String> {
        let loaded = model?.projects.projects.compactMap(\.ref) ?? []
        return loaded.isEmpty ? TaskRefs.keys : Set(loaded)
    }

    var body: some View {
        let made = TextMemo.attributed(text, .init(titles: Dictionary(attachments.map { ($0.asset.id, $0.asset.title) },
                                                                      uniquingKeysWith: { a, _ in a }),
                                                   me: model?.me?.handle,
                                                   links: model?.linkRules ?? ExtensionLinks.rules, tasks: taskKeys,
                                                   posted: postedAt, zone: TimeZone.current.identifier),
                                       channel: { model?.knownChannel($0)?.title ?? BoardLinks.channelTitle($0) })
        let attributed = made.text
        Group {
            if made.pills {                     // GitHub links drawn as pills (copy from the post's menu)
                LivePillText(attributed: attributed)
            } else if selectable {
                Text(attributed).textSelection(.enabled)
            } else {
                Text(attributed)
            }
        }
            .font(.body)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// `channel` gives the title of a channel the app has loaded, for its links (BoardLinks).
    static func attributed(_ text: String, titles: [Int: String] = [:], me: String? = nil,
                           channel: (Int) -> String? = BoardLinks.channelTitle,
                           links: [ExtensionLinks.Rule] = ExtensionLinks.rules,
                           tasks: Set<String> = TaskRefs.keys,
                           person: (String) -> Bool = MentionLinks.known, posted: Date? = nil) -> AttributedString {
        // core's references first (MB-660): the apps' own passes link what core didn't mark
        let core = PostRefs.linkify(text, PostRefs.refs(for: text))
        let board = WorkflowRefs.linkify(BoardLinks.linkify(linkify(core, titles: titles), channel: channel),
                                         run: WorkflowStates.workflow(ofRun:))     // flow_12 and its links as its pill (MB-657)
        let linked = TaskRefs.linkify(ChannelRefs.linkify(GitHubLinks.linkify(ExtensionLinks.linkify(BareLinks.linkify(board), rules: links))),
                                      keys: tasks)
        let bolded = MentionLinks.linkify(linked, known: person)     // @names bold, opening their profiles (MB-610)
        let timed = LocalTimes.linkify(bolded, posted: posted)       // its UTC times in yours, last: a link of its own (MB-690)
        let opts = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        var out = (try? AttributedString(markdown: timed, options: opts)) ?? AttributedString(text)
        InlineCode.mark(&out)
        if let me { MentionsOfYou.highlight(&out, me: me) }
        LinkColour.mark(&out)                                          // links blue, names not (MB-803)
        return out
    }

    private static let assetLink = try! NSRegularExpression(pattern: #"(?<![(<])(?:messageboard|pointman)://asset/(\d+)(\?[^\s)\]]*)?"#)

    /// Bare file links become short tappable ones: "↗ city_full.png at 1:21" (the file itself is attached below).
    static func linkify(_ text: String, titles: [Int: String]) -> String {
        var out = text
        let ns = text as NSString
        for m in assetLink.matches(in: text, range: NSRange(location: 0, length: ns.length)).reversed() {
            let url = ns.substring(with: m.range)
            guard let id = Int(ns.substring(with: m.range(at: 1))), let range = Range(m.range, in: out) else { continue }
            var name = (titles[id] ?? "file \(id)").replacingOccurrences(of: "[", with: "(").replacingOccurrences(of: "]", with: ")")
            if let t = URLComponents(string: url)?.queryItems?.first(where: { $0.name == "t" })?.value.flatMap(Double.init) {
                name += " at \(Fmt.timecode(t))"
            }
            out.replaceSubrange(range, with: "[↗ \(name)](\(url))")
        }
        return out
    }
}

/// MessageText's text, made once per text and what it's made with (iothread, channel 7376): a channel's
/// rows draw again and again as it scrolls and updates, and every draw ran each linkify pass and the
/// Markdown parser again. A link to a channel is named from what the app has loaded, so an
/// entry holds only while those lookups still give what they gave.
@MainActor
enum TextMemo {
    /// what the text is made with, besides itself and the lookups
    struct Context: Equatable {
        let titles: [Int: String]
        let me: String?
        let links: [ExtensionLinks.Rule]
        let tasks: Set<String>
        /// the post's time and the reader's zone, for its UTC times (MB-690)
        var posted: Date? = nil
        var zone: String = TimeZone.current.identifier
        /// the theme it was made in (ActiveLook's revision): its links hold that theme's blue (LinkColour), so a switch of
        /// theme makes it again, not a link left in the last one's (MB-803: Pulse's near-white by Day)
        var look: Int = ActiveLook.shared.revision
    }

    private struct Made {
        let context: Context
        let channels: [Int: String?]
        /// the @names it asked whether the app knows (a link to their profile, or bold words)
        let people: [String: Bool]
        let text: AttributedString
        /// it links to GitHub or an extension's service (PillText draws it)
        let pills: Bool
        /// core's references in it when it was made (PostRefs): it's made again when they come or change
        let refs: [PostRef]
    }

    private static var made: [String: Made] = [:]
    /// texts kept; past it, they're all let go and made again as they're drawn
    static let limit = 3000

    static func attributed(_ text: String, _ context: Context,
                           channel: (Int) -> String?) -> (text: AttributedString, pills: Bool) {
        let refs = PostRefs.refs(for: text)
        if let m = made[text], m.context == context, m.refs == refs, m.channels.allSatisfy({ channel($0.key) == $0.value }),
           m.people.allSatisfy({ MentionLinks.known($0.key) == $0.value }) {
            return (m.text, m.pills)
        }
        var channels: [Int: String?] = [:]
        var people: [String: Bool] = [:]
        let out = MessageText.attributed(text, titles: context.titles, me: context.me,
                                         channel: { id in let place = channel(id); channels.updateValue(place, forKey: id); return place },
                                         links: context.links, tasks: context.tasks,
                                         person: { h in let known = MentionLinks.known(h); people[h] = known; return known },
                                         posted: context.posted)
        let pills = PillText.has(out, links: context.links)
        if made.count >= limit { made.removeAll(keepingCapacity: true) }
        made[text] = Made(context: context, channels: channels, people: people, text: out, pills: pills, refs: refs)
        return (out, pills)
    }

    /// Made as MessageText.attributed makes it by default: a list's preview of a post.
    /// `me`: your handle, so a mention of you is red, as in the channel (MentionsOfYou)
    static func attributed(_ text: String, me: String? = nil) -> AttributedString {
        attributed(text, .init(titles: [:], me: me, links: ExtensionLinks.rules, tasks: TaskRefs.keys),
                   channel: BoardLinks.channelTitle).text
    }
}

// MARK: - one message

struct MessageRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.openURL) private var openURL
    let message: Message
    var showHeader = true
    var inChannel = false
    var highlighted = false
    /// shown whole from the start, with no "Show more" (the post you came to read); a post that
    /// only glows as it arrives still folds, or a long one opens and then jumps shut
    var expanded = false
    /// the post it answers, as a one-line quote above it (Support/Replies.swift); a tap goes there (`onQuote`)
    var quote: ReplyQuote? = nil
    var onQuote: (Int) -> Void = { _ in }
    /// opens its thread from the line under it; nil: no line (in the thread itself)
    var onThread: (() -> Void)? = nil
    /// Reply (in its thread: menu, swipe) and Quote in channel (menu; nil: not offered)
    var onReply: () -> Void = {}
    var onQuoteInChannel: (() -> Void)? = nil
    var onReact: (String) -> Void = { _ in }
    var onEdit: () -> Void = {}
    var onDelete: () -> Void = {}
    /// the task its channel is about (Channel.task's id): a reply about it leaves its chip off (PostTask.chip)
    var channelTask: String? = nil
    /// a reply shown in the channel: its thread's first post's words ("": not loaded), on the line over it that opens the thread
    var threadWords: String? = nil
    /// the root on top of its own thread: its menu offers Pin with thread (MB-624)
    var threadRoot = false
    /// a run of spawn posts drawn as one roster under this, its first (PostEntry), and a row's tap: its thread
    var roster: [Message]? = nil
    var onOpen: (Message) -> Void = { _ in }
    /// its channel is archived (MB-638): read and copy, pin, follow; no react, reply, edit or delete
    @Environment(\.channelArchived) private var archived
    /// set in a card's sheet (CardSheet): what it asks (Link to task…) shows over it
    @Environment(\.closeCardSheet) private var closeCardSheet

    static let quickReactions = ["👍", "👀", "✅", "❤️", "😂", "🔥"]

    /// The poster's avatar or name, opening their profile.
    @ViewBuilder private func profileLink<Label: View>(@ViewBuilder _ label: () -> Label) -> some View {
        if let handle = message.author?.handle {
            NavigationLink(value: Route.profile(handle)) { label() }.buttonStyle(.plain)
        } else {
            label()
        }
    }

    private var mine: Bool { message.author?.id == model.me?.id }
    @State private var chartOpen = false
    @State private var liked = 0
    /// how far the post has been swiped right (to reply), and how far counts
    @State private var swipe: CGFloat = 0
    private static let replyAt: CGFloat = 64
    /// the post's code blocks, which take sideways drags themselves
    @State private var codeFrames: [CGRect] = []

    /// the chips it shows (MB-526, MB-618, EXT-83): its tasks and its links; none on a deleted post
    private var chips: [PostChip] { PostChip.on(message, channelTask: channelTask) }

    /// Name and time; the ✦ on the face says agent, BOT beside the name robot, the machine is in the long-press menu. At
    /// the largest text sizes the time goes under the name: side by side in a narrow column (an iPad's tiles), each broke
    /// mid-word (iobugs, channel 7376)
    @ViewBuilder private var header: some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 6))
        layout {
            profileLink {                                    // the name and a robot's mark (EXT-83): its profile (MB-660)
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Text(message.author?.name ?? "Someone").font(.subheadline.weight(.semibold)).tracking(TypeStyle.headline.kern)
                    if let robot = message.author, robot.isRobot { RobotMark(member: robot) }
                }
            }
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if threadRoot, let info = message.spawn {         // "spawned @gtmcontent" on top of its thread (MB-1151)
                    (Text("spawned ").foregroundStyle(.secondary) + Text("@\(info.handle)").fontWeight(.semibold)).font(.subheadline)
                }
                Text(Fmt.time(message.date)).font(.mono(.caption)).foregroundStyle(.secondary)
                if let roster, !typeSize.isAccessibilitySize { Text(SpawnRoster.header(roster.count)).font(.subheadline).foregroundStyle(.secondary) }
                if message.editedAt != nil && !message.isDailies {
                    Text("edited").font(.caption2).foregroundStyle(.tertiary)
                }
            }
            if let roster, typeSize.isAccessibilitySize {      // its own line at the largest sizes: beside the time, it broke
                Text(SpawnRoster.header(roster.count)).font(.subheadline).foregroundStyle(.secondary)
            }
        }
    }

    var body: some View {
        let pin = inChannel && !message.deleted ? model.pins.kind(of: message) : nil     // yours, pinned (MB-624)
        HStack(alignment: .top, spacing: 10) {
            if showHeader {
                profileLink { Avatar(member: message.author) }
            } else {
                Color.clear.frame(width: 36, height: 1)
            }
            VStack(alignment: .leading, spacing: Space.xs) {
                if let pin { PinMark(kind: pin) }
                if showHeader, !chips.isEmpty {
                    // its tasks beside the name and time where they fit, else under them: squeezed, the time broke
                    // a letter to a line
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .firstTextBaseline, spacing: 6) { header; PostChips(chips: chips) }
                        VStack(alignment: .leading, spacing: Space.xs) { header; PostChips(chips: chips) }
                    }
                } else if showHeader {
                    header
                } else if !chips.isEmpty {
                    PostChips(chips: chips)                    // under the one before it, by the same person
                }
                if let threadWords, !message.deleted {
                    RepliedInThreadLine(words: threadWords) { onThread?() }
                }
                if let quote, !message.deleted {
                    ReplyQuoteLine(quote: quote) { onQuote(quote.id) }
                }
                if message.deleted {
                    Text("Message deleted").font(.subheadline.italic()).foregroundStyle(.secondary)
                } else if let roster, message.spawn != nil {     // a run of spawns: one roster (MB-1151)
                    SpawnRosterView(posts: roster, onOpen: onOpen)
                } else if threadRoot, let info = message.spawn {
                    SpawnThreadRoot(info: info)
                } else if let info = message.spawn {
                    SpawnCard(info: info, date: message.date)        // no header above it: its time at the end
                } else if message.extensionAnswer != nil {     // an extension's answer: its blocks (MB-276)
                    ExtensionPostBody(message: message)
                } else if let spec = message.chart {
                    if let caption = message.chartCaption {
                        MessageText(text: caption, attachments: message.attachments)
                    }
                    ChartCard(spec: spec)
                        .overlay(alignment: .topTrailing) {
                            Button { chartOpen = true } label: {
                                Image(systemName: "arrow.up.left.and.arrow.down.right").font(.caption.weight(.semibold))
                                    .padding(10).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain).foregroundStyle(.secondary)
                            .accessibilityLabel("Open chart")
                        }
                        .sheet(isPresented: $chartOpen) { ChartSheet(message: message) }
                } else if !message.body.isEmpty && message.question == nil && message.permission == nil {   // a question or permission card says it all
                    PostBody(message: message, expanded: expanded)
                        .typeStyle(message.isDailies ? .subheadline : .body)     // body: 17 pt on 1.55, tracked -0.01 em
                }
                if let call = message.call, !message.deleted {   // a call's card, its transcript under it (VOICE-16)
                    CallCard(message: message, call: call)
                }
                if let components = message.components, !message.deleted {   // stats, tables, charts… under its text
                    PostComponentsView(components: components, post: message.id)
                        .environment(\.postedAt, message.date)   // its tables' UTC times in yours (MB-690)
                }
                if let signIns = message.signIns, !message.deleted {     // the sign-ins its text names (MB-1056)
                    SignInCardView(message: message, rows: signIns)
                }
                if let decision = message.decision, decision.options.count >= 2, !message.deleted {
                    DecisionCard(message: message, decision: decision)
                }
                if let request = message.secretRequest, !message.deleted {
                    SecretRequestCard(message: message, request: request)
                }
                if let question = message.question, !message.deleted {
                    QuestionCard(message: message, question: question)
                }
                if let permission = message.permission, !message.deleted {
                    PermissionCard(message: message, permission: permission)
                }
                if !message.attachments.isEmpty {
                    AttachmentsView(message: message)
                }
                if !message.reactions.isEmpty {
                    ReactionsRow(reactions: message.reactions, onReact: onReact).disabled(archived)
                }
                if let thread = message.thread, let onThread, roster == nil {     // a roster's rows say their own
                    ThreadLine(thread: thread, onOpen: onThread)
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, showHeader ? Space.m : Space.xs)   // 8 between one person's posts, 16 between people
        .padding(.bottom, Space.xs)
        .pinTint(pin)
        .background(highlighted ? Tone.highlight.opacity(0.08) : Color.clear)
        .offset(x: swipe)
        .background(alignment: .leading) {             // revealed as you swipe right: reply
            if swipe > 0 {
                Image(systemName: "arrowshape.turn.up.left.circle.fill")
                    .font(.title2).foregroundStyle(swipe >= Self.replyAt ? AnyShapeStyle(Tone.new) : AnyShapeStyle(.secondary))
                    .scaleEffect(swipe >= Self.replyAt ? 1.1 : 0.85)
                    .opacity(min(1, swipe / Self.replyAt))
                    .padding(.leading, 14)
                    .accessibilityHidden(true)
            }
        }
        .contentShape(Rectangle())
        .simultaneousGesture(TapGesture(count: 2).onEnded {      // like iMessage: double-tap to 👍
            guard !message.deleted, !archived else { return }
            onReact("👍")
            liked += 1
        })
        .simultaneousGesture(swipeToReply)
        .onPreferenceChange(CodeFrame.self) { codeFrames = $0 }
        .coordinateSpace(.named(CodeFrame.space))
        .sensoryFeedback(.impact(weight: .light), trigger: liked)
        .sensoryFeedback(.selection, trigger: swipe >= Self.replyAt)
        .accessibilityAction(named: "Thumbs up") { if !archived { onReact("👍") } }
        .accessibilityAction(named: "Reply") { if !archived { onReply() } }
        .accessibilityAction(named: "Copy link") { copy(PostActions.link(message), "Copied the post's link") }
        .accessibilityAction(named: pin == nil ? "Pin" : "Unpin") {
            if inChannel && !message.deleted { model.pin(message, pin == nil ? .post : nil) }
        }
        // the lifted post is this row, clipped to it: a folded post's text never spills over the next
        // one (James, 1018 [2911])
        .contentShape(.contextMenuPreview, RoundedRectangle(cornerRadius: Radius.card, style: .continuous))
        .contextMenu { menu }
    }

    /// Long-press (iMessage's): reactions on top, then reply, copy, and your own edit and delete
    /// (last, in red). Edit opens the full editor; delete asks first.
    @ViewBuilder private var menu: some View {
        if !message.deleted { ShowInCallItem { CallShow.post(message) } }   // first while you're in a call (VOICE-16)
        if !message.deleted && !archived {             // an archived channel takes no reactions or replies (MB-638)
            ControlGroup {                              // iOS menus fit three in a row
                ForEach(Self.quickReactions.prefix(3), id: \.self) { e in Button(e) { onReact(e) } }
            }
            Menu {
                ForEach(Self.quickReactions.dropFirst(3), id: \.self) { e in Button(e) { onReact(e) } }
            } label: { Label("More reactions", systemImage: "face.smiling") }
        }
        if !archived {
            Button { onReply() } label: {
                Label(inChannel ? (message.inThread == nil ? "Reply in thread" : "Reply") : "Reply in thread",
                      systemImage: "arrowshape.turn.up.left")
            }
        }
        if let onQuoteInChannel, !message.deleted, !archived {
            Button { onQuoteInChannel() } label: { Label("Quote in channel", systemImage: "quote.opening") }
        }
        if inChannel, message.thread != nil, let on = model.following(Replies.root(of: message)) {
            Button {
                Task {
                    do { try await model.setFollowing(Replies.root(of: message), !on) }
                    catch { model.notice = LoadFailure.line("Couldn't \(on ? "unfollow" : "follow")", error) }
                }
            } label: { Label(on ? "Unfollow thread" : "Follow thread", systemImage: on ? "bell.slash" : "bell") }
        }
        if !message.deleted {
            ForEach(message.tasks, id: \.id) { task in
                if let link = task.link {
                    Button { openURL(link) } label: { Label("Open \(task.ref ?? "Task")", systemImage: "checklist") }
                }
            }
        }
        if model.canLinkTask(message), !archived {      // Link to task…, and Unlink for each task it was given (MB-536)
            Button { model.askLinkTask(message, inSheet: closeCardSheet != nil) } label: { Label("Link to task…", systemImage: "link.badge.plus") }
            ForEach(model.unlinkable(message), id: \.id) { task in
                Button { Task { await model.unlink(message, from: task) } } label: { Label("Unlink \(task.ref ?? "task")", systemImage: "link.badge.minus") }
            }
        }
        if inChannel {                                   // Pin, Unpin, Pin with thread (MB-624)
            PinMenuItems(message: message, threadRoot: threadRoot)
        }
        if inChannel, let needs = model.needsItem(post: message.id) {     // it's in your Needs you (MB-616)
            Section("Needs you") { NeedsMenuItems(target: needs) }
        }
        saveMenuItems
        Button { copy(message.body, "Copied the post") } label: { Label("Copy text", systemImage: "doc.on.doc") }
        let tables = PostSegments.tables(message.body)
        if !tables.isEmpty {                            // a table's cells and rows, tab-separated (channel 649 [10049])
            Button { copy(PostSegments.tsv(tables), tables.count == 1 ? "Copied the table" : "Copied the tables") } label: {
                Label(tables.count == 1 ? "Copy table" : "Copy tables", systemImage: "tablecells")
            }
        }
        Button { copy(PostActions.link(message), "Copied the post's link") } label: { Label("Copy link", systemImage: "link") }
        if mine && !message.deleted && !message.isDailies && !archived {
            Section {
                Button { onEdit() } label: { Label("Edit", systemImage: "pencil") }
                Button(role: .destructive) { onDelete() } label: { Label("Delete…", systemImage: "trash") }
            }
        }
        if let machine = message.machine {                  // the machine it came from, and whether it's online (MB-660)
            let look = model.look(machine: machine)
            Button { openURL(Ref.machine(machine)) } label: {
                Label("Posted from \(MachineNames.shared.name(machine))" + (look.state.map { " · \($0)" } ?? ""), systemImage: RefKind.machine.glyph)
            }
        }
    }

    /// Save for the post's files (MB-915): its one file's actions, or a menu of them for each.
    @ViewBuilder private var saveMenuItems: some View {
        let files = message.deleted ? [] : message.attachments.filter { Saveable.of($0.version, api: model.api) != nil }
        if files.count == 1, let only = Saveable.of(files[0].version, api: model.api) {
            Section { SaveItems(item: only) }
        } else if !files.isEmpty {
            Section {
                ForEach(files.indices, id: \.self) { i in
                    if let save = Saveable.of(files[i].version, api: model.api) {
                        Menu { SaveItems(item: save) } label: { Label("Save \(files[i].asset.title)", systemImage: "square.and.arrow.down") }
                    }
                }
            }
        }
    }

    /// iMessage's swipe right to reply: the post follows your finger, an arrow appears, and past
    /// the mark it replies (with a tick of haptics). Only sideways drags: scrolling is untouched, and
    /// so is a code block's sideways scroll.
    private var swipeToReply: some Gesture {
        DragGesture(minimumDistance: 24, coordinateSpace: .named(CodeFrame.space))
            .onChanged { v in
                guard inChannel, !message.deleted, !archived, v.translation.width > 0,
                      !codeFrames.contains(where: { $0.contains(v.startLocation) }),
                      abs(v.translation.width) > abs(v.translation.height) * 2 else { return }
                swipe = min(v.translation.width * 0.8, Self.replyAt + 24)
            }
            .onEnded { _ in
                if swipe >= Self.replyAt { onReply() }
                withAnimation(.snappy(duration: 0.25)) { swipe = 0 }
            }
    }

    private func copy(_ text: String, _ said: String) {
        UIPasteboard.general.string = text
        model.notice = said
    }
}

/// A chart full screen: bigger, with every row of its data. Reads the live post, so it redraws as
/// update_block adds data.
struct ChartSheet: View {
    @Environment(\.dismiss) private var dismiss
    let message: Message

    var body: some View {
        NavigationStack {
            ScrollView {
                if let spec = message.chart {
                    VStack(alignment: .leading, spacing: 16) {
                        ChartCard(spec: spec, height: 360)
                        if spec.type != "table" { ChartTable(spec: spec, limit: 500) }
                    }
                    .padding()
                }
            }
            .navigationTitle(message.chart?.title ?? "Chart")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }
}

struct ReactionsRow: View {
    let reactions: [Reaction]
    var onReact: (String) -> Void

    var body: some View {
        FlowRow(spacing: 6) {
            ForEach(reactions, id: \.emoji) { r in
                Button { onReact(r.emoji) } label: {
                    HStack(spacing: 4) {
                        Text(r.emoji)
                        Text("\(r.count)").font(.caption.monospacedDigit().weight(.semibold))
                    }
                    .padding(.horizontal, 10).padding(.vertical, 6)
                    .background(r.mine ? Color.accentColor.opacity(0.18) : Color.secondary.opacity(0.12), in: Capsule())
                    .overlay(Capsule().stroke(r.mine ? Color.accentColor.opacity(0.6) : .clear, lineWidth: 1))
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(r.emoji) \(r.count): \(r.handles.joined(separator: ", "))")
                .help(r.handles.map { "@" + $0 }.joined(separator: ", "))
                .contextMenu { RefMenuItems(r.handles.map { RefTarget.member($0) }) }   // who reacted (MB-660)
            }
        }
    }
}

/// Wraps children onto new lines.
struct FlowRow: Layout {
    var spacing: CGFloat = 6

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? .infinity
        var x: CGFloat = 0, y: CGFloat = 0, rowH: CGFloat = 0, maxX: CGFloat = 0
        for v in subviews {
            let s = v.sizeThatFits(.unspecified)
            if x > 0 && x + s.width > width { x = 0; y += rowH + spacing; rowH = 0 }
            x += s.width + spacing
            maxX = max(maxX, x - spacing)
            rowH = max(rowH, s.height)
        }
        return CGSize(width: min(maxX, width), height: y + rowH)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, rowH: CGFloat = 0
        for v in subviews {
            let s = v.sizeThatFits(.unspecified)
            if x > bounds.minX && x + s.width > bounds.maxX { x = bounds.minX; y += rowH + spacing; rowH = 0 }
            v.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(s))
            x += s.width + spacing
            rowH = max(rowH, s.height)
        }
    }
}

// MARK: - attachments

struct AttachmentsView: View {
    @Environment(AppModel.self) private var model
    let message: Message

    var body: some View {
        let atts = message.attachments
        if atts.count == 1, let only = atts.first {
            VStack(alignment: .leading, spacing: Space.s) {
                AttachmentCard(attachment: only, post: message)   // no id of its own: it would hide its buttons
                if let link = only.version?.link { WorkLink(url: link.url, label: link.label) }
            }
        } else {
            let shown = Array(atts.prefix(6))
            let extra = message.attachmentCount - shown.count
            // A Grid, not a LazyVGrid: six tiles at most, and a lazy grid inside the channel's lazy stack left
            // the stack placing its rows again and again, at 100% CPU for good, once earlier posts had come in
            // above and you scrolled back down (iothread, channel 7376). Each row has three columns, filled
            // out with empty cells, so two pictures take two thirds as before.
            Grid(horizontalSpacing: 3, verticalSpacing: 3) {
                ForEach(Array(stride(from: 0, to: shown.count, by: 3)), id: \.self) { start in
                    GridRow {
                        ForEach(start..<start + 3, id: \.self) { i in
                            if i >= shown.count {
                                Color.clear.gridCellUnsizedAxes(.vertical)
                            } else if i == shown.count - 1 && extra > 0 {
                                NavigationLink(value: Route.message(message.id)) {
                                    AttachmentTile(attachment: shown[i])
                                        .overlay { Color.black.opacity(0.55) }
                                        .overlay { Text("+\(extra + 1)").font(.title3.bold()).foregroundStyle(.white) }
                                }
                            } else {
                                NavigationLink(value: shown[i].route(in: message)) { AttachmentTile(attachment: shown[i]) }
                                    .accessibilityIdentifier("attachment-\(shown[i].asset.id)")
                                    .accessibilityActions {             // Save to Photos, Files, Share File… (MB-915)
                                        if let save = Saveable.of(shown[i].version, api: model.api) { SaveItems(item: save) }
                                    }
                            }
                        }
                    }
                }
            }
            .buttonStyle(.plain)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .frame(maxWidth: 360)
        }
    }
}

struct AttachmentTile: View {
    let attachment: Attachment

    var body: some View {
        let shows = attachment.shows
        ZStack {
            if let file = attachment.fileCard {
                FileCard(file: file, name: attachment.asset.title, tile: true)
            } else if shows == "audio" {
                Waveform(file: attachment.version?.file("waveform"), maxPixel: 400).padding(4).background(Color(white: 0.1))
            } else {
                FileStill(version: attachment.version, maxPixel: 400)
            }
        }
        .fillBox(1)
        .overlay(alignment: .bottomLeading) {
            if shows != "image" && attachment.fileCard == nil {
                Image(systemName: Kind.icon(shows)).font(.caption2.weight(.bold))
                    .foregroundStyle(.white).padding(4)
                    .background(.black.opacity(0.5), in: RoundedRectangle(cornerRadius: 4)).padding(4)
            }
        }
    }
}

struct AttachmentCard: View {
    @Environment(AppModel.self) private var model
    let attachment: Attachment
    /// its post. The card has buttons of its own (a video that plays in it, a file's Open: InlineVideo.swift, and
    /// Save: FileSaver.swift), so its picture and its title bar open the file, never the whole card
    let post: Message

    var body: some View {
        let a = attachment.asset, v = attachment.version
        let inline = attachment.shows == "video"
        VStack(alignment: .leading, spacing: 0) {
            if let file = attachment.fileCard {
                FileCard(file: file)
            } else if inline {
                media(inline: true)
            } else {
                NavigationLink(value: attachment.route(in: post)) { media(inline: false) }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("attachment-\(a.id)")
            }
            HStack(spacing: 0) {
                NavigationLink(value: attachment.route(in: post)) { titleBar(a, v) }.buttonStyle(.plain)
                if let save = Saveable.of(v, api: model.api) {      // beside the link, not in it (MB-915)
                    SaveMenu(item: save).padding(.trailing, 4)
                }
            }
            .background(.quaternary.opacity(0.5))
        }
        .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(.quaternary))
        .frame(maxWidth: inline ? InlineVideo.width(attachment, widest: 360) : nil, alignment: .leading)
        .frame(maxWidth: 360, alignment: .leading)
    }

    /// The picture, or the video playing in its place, with its kind and length.
    private func media(inline: Bool) -> some View {
        let a = attachment.asset, v = attachment.version, shows = attachment.shows
        let aspect = inline ? InlineVideo.aspect(attachment) : min(max((v?.thumb?.aspect ?? v?.original?.aspect ?? 16 / 9), 0.75), 2.2)
        let started = inline && InlineVideo.shared.current == .init(message: post.id, asset: a.id)
        return Group {
            if inline {
                InlineVideoArea(attachment: attachment, message: post) { FileStill(version: v, maxPixel: 900) }
            } else {
                picture(shows, v)
            }
        }
        .fillBox(shows == "audio" ? 3 : aspect)
        .overlay(alignment: .topLeading) { if !started { KindBadge(kind: shows).padding(8) } }
        .overlay(alignment: .topTrailing) { if inline { ExpandFileButton(route: attachment.route(in: post)) } }
        .overlay(alignment: .bottomTrailing) {
            if let d = v?.duration, shows != "image", !started {
                Text(Fmt.timecode(d)).font(.mono(.caption2).weight(.semibold))
                    .padding(.horizontal, 6).padding(.vertical, 3)
                    .background(.black.opacity(0.6), in: Capsule()).foregroundStyle(.white).padding(8)
            }
        }
    }

    /// The still (or the waveform), with a play mark for what plays on the file page.
    @ViewBuilder private func picture(_ shows: String, _ v: Version?) -> some View {
        ZStack {
            if shows == "audio" {
                Waveform(file: v?.file("waveform"), maxPixel: 900, symbol: false)
                    .padding(.horizontal, 10).frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Color(white: 0.1))
            } else {
                FileStill(version: v, maxPixel: 900)
            }
        }
        .overlay {
            if ["video", "timeline", "audio"].contains(shows) {
                Image(systemName: "play.fill").font(.title2).foregroundStyle(.white)
                    .padding(14).background(.black.opacity(0.45), in: Circle())
            }
        }
    }

    private func titleBar(_ a: Asset, _ v: Version?) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 1) {
                Text(a.title).font(.subheadline.weight(.semibold)).lineLimit(1)
                Text(a.path).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            if let v, v.number > 1 { Text("v\(v.number)").font(.caption.weight(.semibold)).foregroundStyle(.secondary) }
            Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary)
        }
        .padding(10)
        .contentShape(Rectangle())
    }
}

// MARK: - composer

@MainActor
@Observable
final class PendingUpload: Identifiable {
    let id = UUID()
    let name: String
    let kind: String
    var preview: UIImage?
    var progress: Double = 0
    var result: CreatedAttachment?
    var error: String?
    /// starts the upload again from the same file (set by the Uploader)
    @ObservationIgnored var restart: (() -> Void)?
    /// the upload under way (set by the Uploader), so `cancel` can stop it
    @ObservationIgnored var task: Task<Void, Never>?
    init(name: String, kind: String) { self.name = name; self.kind = kind }

    func retry() {
        guard error != nil, let restart else { return }
        error = nil
        progress = 0
        restart()
    }

    /// Its chip was removed, or its unsent post deleted: the export and upload stop, and their copies go. Before,
    /// a 5 GB video went on exporting and uploading after its chip was gone (MB-889).
    func cancel() {
        task?.cancel()
        task = nil
        restart = nil
    }
}

struct Composer: View {
    @Environment(AppModel.self) private var model
    @Binding var text: String
    @Binding var pending: [PendingUpload]
    var placeholder: String
    var mentions = MentionContext()
    var sending: Bool
    /// bump it to put the cursor here (Reply on a post)
    var focusTrigger = 0
    /// you've put the cursor in the box (the channel closes the agents' rows above it)
    var onFocus: () -> Void = {}
    /// whether the cursor's in the box, for a caller that shows more while you write (a thread's Also post in the channel)
    var typing: Binding<Bool>? = nil
    /// Send while files are still uploading: the caller's outbox waits for them (Outbox.swift)
    var sendsWhileUploading = false
    var onSend: () -> Void
    @State private var picks: [PhotosPickerItem] = []
    @State private var clipboardImage = false
    @FocusState private var focused: Bool
    @State private var box = UUID()                     // this box, in HideKeyboardKey.Boxes
    /// a pane that's gone behind another stays drawn, hidden (PaneDeck): it lets go of the keyboard, so typing never
    /// lands in a box nobody sees
    @Environment(\.underCards) private var underCards
    /// /secrets add NAME: the sheet that stores it instead of a post (Support/Secrets.swift)
    @State private var secret: SecretDraft?
    /// /token create …: run privately, its answer in a sheet (PrivateCommands, MB-224)
    @State private var privateRun: PrivateRun?
    @State private var machinePick: MachinePick?      // an extension's command on several machines: which (EXT-197)
    /// a form's command waiting on a slow core: the send button is the spinner until the form opens (MB-1190)
    @State private var opening = false

    private var uploading: Bool { pending.contains { $0.result == nil && $0.error == nil } }
    private var failed: Int { pending.filter { $0.error != nil }.count }
    /// A channel's reply goes while its files upload (the outbox sends it once they're in: MB-242).
    /// "/rota add work sk-ant-…": a key typed after a form verb stays in the box, never posted (MB-1190)
    private var keyInLine: String? {
        text.hasPrefix("/") ? ExtensionForms.keyInLine(text, forms: model.extensionForms, commands: model.boardCommands,
                                                       nodes: model.nodes ?? []) : nil
    }
    private var canSend: Bool {
        keyInLine == nil && !sending && (sendsWhileUploading || !uploading) && failed == 0
            && (!text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                || pending.contains { $0.result != nil || sendsWhileUploading })
    }

    var body: some View {
        VStack(spacing: 6) {
            CommandSuggestions(text: $text).padding(.horizontal, 12)
            MentionSuggestions(text: $text, context: mentions).padding(.horizontal, 12)
            if !pending.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(pending) { p in PendingChip(upload: p) { p.cancel(); pending.removeAll { $0.id == p.id } } }
                    }
                    .padding(.horizontal, 12)
                }
                if failed > 0 { FailedUploads(count: failed, pending: $pending).padding(.horizontal, 12) }
            }
            if focused && clipboardImage {
                // a text field only pastes text: an image on the clipboard gets its own Paste (no prompt)
                PasteButton(supportedContentTypes: [.image]) { providers in paste(providers) }
                    .labelStyle(.titleAndIcon)
                    .buttonBorderShape(.capsule)
                    .controlSize(.small).font(.smallControl)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
            }
            HStack(alignment: .bottom, spacing: 4) {
                PhotosPicker(selection: $picks, maxSelectionCount: 6, matching: .any(of: [.images, .videos])) {
                    Image(systemName: "plus.circle.fill").font(.system(size: 28)).symbolRenderingMode(.hierarchical)
                        .frame(width: 44, height: 44).contentShape(Rectangle())
                }
                .accessibilityLabel("Attach photos or videos")
                if focused && model.columns && UIDevice.current.userInterfaceIdiom == .phone { HideKeyboardKey.key }
                TextField(placeholder, text: $text, axis: .vertical)
                    .lineLimit(1...6)
                    .focused($focused)
                    .padding(.horizontal, 12).padding(.vertical, 8)
                    .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: Radius.panel, style: .continuous))
                    .padding(.bottom, 4)
                    .accessibilityIdentifier("composer")
                Button {
                    if let taken = SecretDraft.taken(from: text, model: model, channel: mentions.channel) {
                        let typed = text
                        text = ""                         // never posted: a form's command leaves its card (MB-1190)
                        CommandCard.open(taken, typed: typed, thread: mentions.thread, model: model, text: $text, draft: $secret,
                                         opening: $opening)
                        return
                    }
                    if let name = PrivateCommands.name(text, commands: model.boardCommands) {
                        privateRun = PrivateRun(text: text.trimmingCharacters(in: .whitespacesAndNewlines), name: name,
                                                channel: mentions.channel)
                        text = ""                         // never posted
                        return
                    }
                    if let pick = model.machinePick(text) {
                        machinePick = pick                // sent from the picker, with its machine
                        return
                    }
                    let sent = text
                    onSend()
                    if text.isEmpty && focused { KeyboardLeftovers.clear(sent: sent) { text.isEmpty } }
                } label: {
                    Group {
                        if sending || opening || (uploading && !sendsWhileUploading) { MarkLoader() } else {
                            Image(systemName: "arrow.up.circle.fill").font(.system(size: 28))
                        }
                    }
                    .frame(width: 44, height: 44).contentShape(Rectangle())
                }
                .disabled(!canSend)
                .tint(Tone.highlight)                    // the primary action: white by night, black by day (brand v2)
                .accessibilityIdentifier("send")
                .accessibilityLabel(opening ? "Opening the form" : "Send")
            }
            .padding(.horizontal, 8)
            if let keyInLine {
                Label(keyInLine, systemImage: "key")
                    .font(.footnote).foregroundStyle(Tone.warm)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 16)
                    .accessibilityIdentifier("composer-key-in-line")
            }
        }
        .padding(.top, 8).padding(.bottom, 4)
        .background(.bar)
        .secretCommands($text, draft: $secret) { line in
            let typing = text                             // what you've started since: back once the pointer's sent
            text = line
            onSend()
            text = typing
        }
        .sheet(item: $privateRun) { PrivateCommandSheet(run: $0) }
        .sheet(item: $machinePick) { pick in
            MachinePickSheet(pick: pick) { line in
                text = line
                onSend()
            }
        }
        .onChange(of: picks) { _, items in
            guard !items.isEmpty, let api = model.api else { return }
            picks = []
            for item in items { Uploader.start(item, api: api, into: $pending) }
        }
        .onChange(of: text) { was, now in
            guard let api = model.api, let split = LongText.split(from: was, to: now) else { return }
            text = split.words
            Uploader.start(text: split.file, api: api, into: $pending)
        }
        .onChange(of: focused) { _, now in
            clipboardImage = UIPasteboard.general.hasImages
            if now { onFocus() }
            typing?.wrappedValue = now
            if now { HideKeyboardKey.Boxes.shared.typing.insert(box) } else { HideKeyboardKey.Boxes.shared.typing.remove(box) }
        }
        .onDisappear { HideKeyboardKey.Boxes.shared.typing.remove(box) }
        .onChange(of: focusTrigger) { _, _ in focused = true }
        .onChange(of: underCards) { _, under in if under { focused = false } }
        .onReceive(NotificationCenter.default.publisher(for: UIPasteboard.changedNotification)) { _ in
            clipboardImage = UIPasteboard.general.hasImages
        }
        .onReceive(NotificationCenter.default.publisher(for: UIApplication.didBecomeActiveNotification)) { _ in
            clipboardImage = UIPasteboard.general.hasImages
        }
    }

    private func paste(_ providers: [NSItemProvider]) {
        guard let api = model.api else { return }
        clipboardImage = false
        for provider in providers {
            _ = provider.loadDataRepresentation(for: .image) { data, _ in
                guard let data else { return }
                Task { @MainActor in Uploader.start(imageData: data, api: api, into: $pending) }
            }
        }
    }

}

/// After a send, the reply box's text field must show what the box holds: nothing. The keyboard can
/// put text back into the field without SwiftUI hearing of it (a word it was still predicting,
/// dictation), and on James's iPad a sent reply stayed in the box with Send greyed out (channel
/// 1018 [2073]). So the focused field is checked, as UIKit has it, as the keyboard settles, and
/// emptied if it still shows text. The field and the keyboard stay as they are.
enum KeyboardLeftovers {
    static func clear(sent: String, while empty: @escaping @MainActor () -> Bool) {
        Task { @MainActor in
            #if DEBUG
            // -ComposerLeftovers YES: put back the sent text, as the keyboard did (MessageBoardUITests)
            if UserDefaults.standard.bool(forKey: "ComposerLeftovers"), let field = focusedField() {
                field.setText(String(sent.split(separator: "\n", omittingEmptySubsequences: false).dropLast().joined(separator: "\n")))
            }
            #endif
            for wait in [0, 150, 600] {
                try? await Task.sleep(for: .milliseconds(wait))
                guard empty(), let field = focusedField(), field.hasText else { continue }
                field.setText("")
                Perf.mark("composer: emptied what the keyboard left after a send")
            }
        }
    }

    /// The text field with the keyboard, in this app's key window.
    @MainActor private static func focusedField() -> (UIView & UITextInput)? {
        let window = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows).first { $0.isKeyWindow }
        func search(_ view: UIView) -> (UIView & UITextInput)? {
            if view.isFirstResponder, let field = view as? (UIView & UITextInput) { return field }
            for sub in view.subviews { if let found = search(sub) { return found } }
            return nil
        }
        return window.flatMap(search)
    }
}

private extension UITextInput where Self: UIView {
    /// Text set as UIKit's own, with nothing left for the keyboard or Undo to bring back.
    func setText(_ value: String) {
        unmarkText()
        if let view = self as? UITextView { view.text = value } else if let field = self as? UITextField { field.text = value }
        undoManager?.removeAllActions()
    }
}

/// Where a composer is, so "@" can suggest who's been active there.
struct MentionContext: Hashable {
    var channel: Int? = nil
    var asset: Int? = nil
    /// the thread the box replies in, by its first post: where a command's card goes (MB-1190)
    var thread: Int? = nil
}

/// While the word being typed starts with @: who's in this channel, then the
/// agents that would answer now. Sessions working elsewhere, and people who aren't here, only show
/// up once what you type matches them (dimmed if they wouldn't answer now). Robots come last, under
/// their own heading: a mention wakes none of them (EXT-83).
struct MentionSuggestions: View {
    @Environment(AppModel.self) private var model
    @Binding var text: String
    var context = MentionContext()
    /// a picker of members rather than a reply's @ (the secret form's who else may use it, VEL-231): a tap gives the
    /// member, robots and those `picked` already left out
    var onPick: ((MentionCandidate) -> Void)? = nil
    var picked: Set<Int> = []
    @State private var candidates: [MentionCandidate]?
    /// a row's height, grown with the text, and the rows' as drawn: the list is as tall as they are, up to five rows
    /// (a fixed 49 pt a row clipped it to a row and a half at the largest sizes)
    @ScaledMetric(relativeTo: .subheadline) private var rowHeight: CGFloat = 49
    @State private var rowsHeight: CGFloat?
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var loadedAt = Date.distantPast

    private var query: String? {
        guard let last = text.split(separator: " ", omittingEmptySubsequences: false).last?
                .split(separator: "\n", omittingEmptySubsequences: false).last,
              last.hasPrefix("@") else { return nil }
        return String(last.dropFirst()).lowercased()
    }

    private var suggestions: [MentionCandidate] {
        guard let q = query else { return [] }
        let all = (candidates ?? kept ?? model.members.filter { $0.id != model.me?.id }.map(MentionCandidate.init))
            .filter { onPick == nil || !($0.isRobot || picked.contains($0.id)) }
        func matches(_ c: MentionCandidate) -> Bool {
            q.isEmpty || c.handle.hasPrefix(q) || c.name.lowercased().hasPrefix(q) || c.handle.contains("-" + q)
        }
        if q.isEmpty {                      // just "@": not every session open on the Mac
            return MentionCandidate.apart(all.filter { $0.isHere || ($0.active && $0.session == nil) })
        }
        let hits = all.filter(matches)
        return MentionCandidate.apart(hits.filter { $0.isHere || $0.active } + hits.filter { !($0.isHere || $0.active) })
    }

    var body: some View {
        let shown = suggestions
        VStack(spacing: 0) {
            Color.clear.frame(height: 0)      // always there, so the loading below runs before "@"
            if !shown.isEmpty {
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(shown) { c in
                            if c.isRobot, c.id == shown.first(where: \.isRobot)?.id { robotsHeading }
                            row(c)
                            if c.id != shown.last?.id { Divider().padding(.leading, 46) }
                        }
                    }
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { rowsHeight = $0 }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(height: min(rowsHeight ?? CGFloat(shown.count) * rowHeight, 5 * rowHeight))
                .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                .accessibilityIdentifier("mention-suggestions")
            }
        }
        .task(id: context) {                 // when the composer appears (or moves to another board)
            candidates = nil
            if context.channel == nil { await load() }      // a channel's come with it (kept)
        }
        .task(id: query != nil) {            // and again on "@" if it's gone stale
            if query == nil || kept != nil || Date().timeIntervalSince(loadedAt) < 30 { return }
            await load()
        }
    }

    private func row(_ c: MentionCandidate) -> some View {
        // the largest sizes: the face over the words, so the handle has the row's width, its marks under it, words wrapped
        let big = typeSize.isAccessibilitySize
        return Button { if let onPick { onPick(c) } else { insert(c) } } label: {
            (big ? AnyLayout(VStackLayout(alignment: .leading, spacing: 4)) : AnyLayout(HStackLayout(spacing: 10))) {
                Avatar(member: c.member, size: 28)
                VStack(alignment: .leading, spacing: 1) {
                    (big ? AnyLayout(VStackLayout(alignment: .leading, spacing: 1)) : AnyLayout(HStackLayout(spacing: 5))) {
                        Text("@\(c.typed)").font(.subheadline.weight(.semibold)).fixedSize(horizontal: false, vertical: big)
                        if c.isRobot { RobotMark(member: c.member) }
                        statusBadge(c)
                    }
                    Text(detail(c)).font(.caption).foregroundStyle(.secondary).lineLimit(big ? nil : 1).fixedSize(horizontal: false, vertical: big)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10).padding(.vertical, 6)
            .frame(minHeight: 48)
            .contentShape(Rectangle())
            .opacity(c.active ? 1 : 0.5)
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("mention-\(c.handle)")
    }

    /// over the robots, apart from the people and agents above them
    private var robotsHeading: some View {
        Text("Robots").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 10).padding(.top, 6).padding(.bottom, 2)
            .accessibilityAddTraits(.isHeader)
    }

    @ViewBuilder
    private func statusBadge(_ c: MentionCandidate) -> some View {
        switch c.status {
        case "working":
            Label("working", systemImage: "circle.fill").labelStyle(StatusLabel(color: Tone.working))
        case "live":
            Label("online", systemImage: "circle.fill").labelStyle(StatusLabel(color: Tone.done))
        case "wakes":
            Image(systemName: "bolt.fill").font(.caption2).foregroundStyle(.tint)
                .accessibilityLabel("starts working when mentioned")
        default:
            EmptyView()
        }
    }

    private func detail(_ c: MentionCandidate) -> String {
        if let t = c.lastInChannel { return "Posted in this channel \(Fmt.ago(t))" }
        if let s = c.session {
            return s.open ? "Session in \(s.folder), open now" : "Session in \(s.folder), resumes when mentioned"
        }
        if c.status == "wakes" { return "Starts working when mentioned" }
        if let t = c.lastActive { return "Active \(Fmt.ago(t))" }
        return c.description ?? c.name
    }

    /// A channel's, as its own answer brought them (include=available), while they're fresh.
    private var kept: [MentionCandidate]? { context.channel.flatMap { model.api?.keptMentions(channel: $0) } }

    private func load() async {
        guard let api = model.api,
              let got = try? await api.mentionCandidates(channel: context.channel,
                                                         asset: context.asset) else { return }
        candidates = got
        loadedAt = Date()
    }

    private func insert(_ c: MentionCandidate) {
        guard let at = text.lastIndex(of: "@") else { return }
        text = String(text[..<at]) + "@\(c.typed) "
    }
}

private struct StatusLabel: LabelStyle {
    let color: Color
    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 3) {
            configuration.icon.font(.system(size: 6)).foregroundStyle(color)
            configuration.title.font(.caption2).foregroundStyle(.secondary)
        }
    }
}

struct PendingChip: View {
    let upload: PendingUpload
    var onRemove: () -> Void

    var body: some View {
        ZStack(alignment: .topTrailing) {
            Group {
                if let img = upload.preview {
                    Image(uiImage: img).resizable().scaledToFill()
                } else {
                    Rectangle().fill(.quaternary).overlay(Image(systemName: Kind.icon(upload.kind)).foregroundStyle(.secondary))
                }
            }
            .frame(width: 56, height: 56)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .overlay {
                if upload.error != nil {
                    RoundedRectangle(cornerRadius: 10).fill(.red.opacity(0.5))
                        .overlay(Image(systemName: "arrow.clockwise").font(.headline).foregroundStyle(.white))
                        .onTapGesture { upload.retry() }
                        .accessibilityAddTraits(.isButton)
                        .accessibilityLabel("\(upload.name) didn't upload. Retry")
                } else if upload.result == nil {
                    RoundedRectangle(cornerRadius: 10).fill(.black.opacity(0.4))
                        .overlay {
                            if upload.progress > 0 {              // the ring, and how far as a number
                                VStack(spacing: 2) {
                                    ProgressView(value: upload.progress).progressViewStyle(.circular).tint(.white)
                                    Text("\(Int(upload.progress * 100))%").font(.caption2.weight(.bold).monospacedDigit())
                                        .foregroundStyle(.white)
                                }
                                .accessibilityElement(children: .ignore)
                                .accessibilityLabel("\(upload.name), \(Int(upload.progress * 100)) percent uploaded")
                            } else {
                                MarkLoader(scheme: .dark)   // preparing: nothing sent yet
                            }
                        }
                }
            }
            Button(action: onRemove) {
                Image(systemName: "xmark.circle.fill").font(.title3).symbolRenderingMode(.palette)
                    .foregroundStyle(.white, .black.opacity(0.6))
                    .padding(8).contentShape(Circle())       // a 40 pt target around a small ✕
            }
            .accessibilityLabel("Remove \(upload.name)")
            .offset(x: 16, y: -16)
        }
        .padding(.top, 12).padding(.trailing, 8)
    }
}


// MARK: - agents at work

/// "Scene: Rendering the loft" (or "Scene is working on this…") while a woken agent's session runs, with Stop.
struct WorkingRow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.openURL) private var openURL
    let run: AgentRun
    /// when it said it would be done (Estimate.end), for "14 of ~40 min" and a bar
    var end: Double? = nil
    /// its line in the channel's status: quiet (maybe stuck) or offline turns the row warm and says so
    var status: StatusLine? = nil
    var onStop: () -> Void
    /// what it's been doing, opened by a tap on the row
    @State private var history = false

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            let layout = typeSize.isAccessibilitySize
                ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(spacing: 10))
            let warm = status?.warm == true
            layout {
                HStack(alignment: .top, spacing: 10) {
                    RefLink(Ref.member(run.handle)) {                    // the agent (MB-660)
                        Avatar(member: model.members.first { $0.handle == run.handle }, size: 28)
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        Text(run.headline)
                            .font(.subheadline.weight(.medium))
                        let pace = RunPace(run: run, end: end)
                        if let status, warm {
                            Text(status.cited()).font(.caption).foregroundStyle(Tone.warm)
                                .lineLimit(typeSize.isAccessibilitySize ? nil : 2)
                        } else {
                            Text(detail(pace)).font(.mono(.caption))
                                .foregroundStyle(pace?.late == true ? AnyShapeStyle(Tone.warm) : AnyShapeStyle(.secondary))
                                .lineLimit(typeSize.isAccessibilitySize ? nil : 2)
                        }
                        if let pace { PaceBar(pace: pace).frame(maxWidth: 180).padding(.top, 3) }
                    }
                }
                if !typeSize.isAccessibilitySize { Spacer() }
                OpenSessionButton(handle: run.handle)
                if run.status == "running" {
                    Button("Stop", action: onStop)          // plain: nothing has failed (brand v2: red is for needs you)
                        .buttonStyle(.bordered).tint(.secondary).controlSize(.small).font(.smallControl)
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .contentShape(Rectangle())
            .onTapGesture { history = true }
            .statusCard(warm ? Tone.warm : Tone.working)
            .contextMenu { RefMenuItems(Self.refs(run)) }       // the agent and its run (MB-660)
            .padding(.horizontal, 12)
        }
        .accessibilityElement(children: .combine)
        .accessibilityAction(named: "Stop") { if run.status == "running" { onStop() } }
        .accessibilityAction(named: "What it's been doing") { history = true }
        .accessibilityAction(named: "Open @\(run.handle)") { openURL(Ref.member(run.handle)) }
        .accessibilityAction(named: "Open session") {
            if model.canOpenTerminals { Task { await model.openSession(run.handle) } }
        }
        .popover(isPresented: $history) { RunHistory(run: run.id, name: run.name) }
    }

    /// What the row names (MB-660): the agent, and its run.
    static func refs(_ run: AgentRun) -> [RefTarget] {
        var mine = RefTarget.run(run.id)
        mine.state = RefLook.word(run.status)                   // running, cancelling, done
        return [.member(run.handle, name: run.name), mine]
    }

    /// "14 of ~40 min · 29 steps" against its estimate, else "7:12 · 29 steps".
    private func detail(_ pace: RunPace?) -> String {
        guard let pace else { return run.detail }
        var bits = [pace.label]
        if let steps = run.steps, steps > 0 { bits.append(steps == 1 ? "1 step" : "\(steps) steps") }
        return bits.joined(separator: " · ")
    }
}

/// Editing a post: the whole of it, every line, not a one-line box.
struct EditPostSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Binding var text: String
    /// the post as it is, and where an unsaved edit is kept (Support/Drafts.swift): the edit comes
    /// back if you leave and open it again; Save or Cancel ends it
    var original = ""
    var place: String? = nil
    var onSave: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        NavigationStack {
            TextEditor(text: $text)
                .focused($focused)
                .padding(.horizontal, Space.m)
                .navigationTitle("Edit post")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { forget(); dismiss() } }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Save") { onSave(); forget(); dismiss() }
                            .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    }
                }
                .onAppear { focused = true }
                .onChange(of: text) { _, now in if let place { Drafts.save(now == original ? "" : now, place) } }
        }
        .presentationDetents([.medium, .large])
    }

    private func forget() { if let place { Drafts.save("", place) } }
}
