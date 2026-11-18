import AppKit
import SwiftUI

// Posts, attachments, reactions and the composer: the Mac's versions of the phone's
// ios/MessageBoard/Views/MessageViews.swift (hover actions, drag and drop, Return to send).

enum Pasteboard {
    static func copy(_ string: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(string, forType: .string)
    }
}

// MARK: - avatar

struct Avatar: View {
    let member: Member?
    var size: CGFloat = 36

    var body: some View {
        ZStack(alignment: .bottomTrailing) {
            AvatarFace(member: member, size: size)          // brand v2: the shape says person or agent, no star
            // An agent's client logo (MB-742): its circle while it loads, nothing if it can't be had. Only a face with a
            // client loads the catalogue (MB-716: a task on every row's face cost each post).
            if let client = ClientAvatarBadge.client(member) {
                ClientAvatarBadge(client: client, size: max(9, size * 0.46)) { EmptyView() }
                    .offset(x: size * 0.08, y: size * 0.08)
            }
        }
        .accessibilityLabel(member.map { "\($0.name)\($0.isAgent ? ", agent" : $0.isRobot ? ", robot" : "")\(ClientAvatarBadge.client($0).map { ", \($0) client" } ?? "")" } ?? "unknown")
    }
}

// MARK: - text

/// Markdown (inline) with @mentions in bold.
struct MessageText: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(AppModel.self) private var model: AppModel?
    /// the post's time: its UTC times are drawn in yours (LocalTimes, MB-690; MB-711: the Mac's text too)
    @Environment(\.postedAt) private var postedAt
    let text: String
    var attachments: [Attachment] = []
    /// the channel of the post it's in: links to threads elsewhere name their channel (BoardLinks)
    var channel: Int? = nil
    /// false while it's folded (PostBody): selecting text that's cut off misbehaved on the Mac
    var selectable = true

    /// the link h/l have ringed in the selected post (MB-682), when it's in these words
    @Environment(\.postItemRing) private var ring

    /// the projects' keys, for task refs: the loaded projects (so posts draw again when they load), else
    /// the ones kept from last time
    @MainActor private static func taskKeys(_ model: AppModel?) -> Set<String> {
        let loaded = model?.projects.projects.compactMap(\.ref) ?? []
        return loaded.isEmpty ? TaskRefs.keys : Set(loaded)
    }

    var body: some View {
        let made = Self.made(text, attachments: attachments, channel: channel, model: model, posted: postedAt)
        let attributed = made.text
        let ringed = ring.flatMap { r in attributed.runs[\.link].lazy.compactMap { url, _ in url }.first { PostItem.words($0) == r } }
        Group {
            if made.pills {       // GitHub links drawn as pills
                LivePillText(attributed: attributed, selectable: selectable, ring: ringed)
            } else if selectable {
                LinkText.text(attributed, ring: ringed).textSelection(.enabled)
            } else {
                LinkText.text(attributed, ring: ringed)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .modifier(LinkCursor(active: made.links))
        .modifier(ItemRingOverlay(on: ringed != nil))
    }

    /// `text` as a post draws it (MacTextMemo): its files' names, the threads the app knows, the extensions' link rules and
    /// the projects' keys from `model`. PostItems reads its links the same way (MB-682).
    @MainActor static func made(_ text: String, attachments: [Attachment], channel: Int?, model: AppModel?,
                                posted: Date? = nil) -> (text: AttributedString, pills: Bool, links: Bool) {
        MacTextMemo.attributed(text, .init(titles: Dictionary(attachments.map { ($0.asset.id, $0.asset.title) },
                                                              uniquingKeysWith: { a, _ in a }),
                                           me: model?.me?.handle, here: channel,
                                           links: model?.linkRules ?? ExtensionLinks.rules, tasks: taskKeys(model),
                                           posted: posted, zone: TimeZone.current.identifier),
                               thread: { model?.knownThread($0) })
    }

    /// `text` as a post draws it, its words only (PostItems). `posted`: as PostBody gives the row its post's time, so its
    /// UTC times are the same links, and the memo the row's entry (cairn, PR 85).
    @MainActor static func attributed(_ text: String, attachments: [Attachment], channel: Int?, model: AppModel?,
                                      posted: Date? = nil) -> AttributedString {
        made(text, attachments: attachments, channel: channel, model: model, posted: posted).text
    }

    /// `thread` gives a thread the app has loaded and `here` the post's channel, for its links (BoardLinks).
    static func attributed(_ text: String, titles: [Int: String] = [:], me: String? = nil,
                           thread: (Int) -> BoardLinks.Place? = { _ in nil }, here: Int? = nil,
                           links: [ExtensionLinks.Rule] = ExtensionLinks.rules,
                           tasks: Set<String> = TaskRefs.keys,
                           channel: (Int) -> String? = BoardLinks.channelName,
                           person: (String) -> Bool = MentionLinks.known, posted: Date? = nil) -> AttributedString {
        // core's references first (MB-660): the apps' own passes link what core didn't mark
        let core = PostRefs.linkify(text, PostRefs.refs(for: text))
        let board = WorkflowRefs.linkify(BoardLinks.linkify(linkify(core, titles: titles), thread: thread, here: here, channel: channel),
                                         run: WorkflowStates.workflow(ofRun:))     // flow_12 and its links as its pill (MB-657)
        let linked = TaskRefs.linkify(ThreadRefs.linkify(GitHubLinks.linkify(ExtensionLinks.linkify(BareLinks.linkify(board), rules: links))),
                                      keys: tasks)
        let bolded = MentionLinks.linkify(linked, known: person)        // @names bold, opening their profiles (MB-610)
        let timed = LocalTimes.linkify(bolded, posted: posted)       // its UTC times in yours, last: a link of its own (MB-690)
        let opts = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        var out = (try? AttributedString(markdown: PostBlocks.inline(timed), options: opts)) ?? AttributedString(text)
        PostBlocks.quiet(&out)                  // a heading bold and a quote behind a bar, not "## …" and "> …"
        InlineCode.mark(&out)
        if let me { MentionsOfYou.highlight(&out, me: me) }
        LinkColour.mark(&out)                                          // links blue, names not (MB-803)
        return out
    }

    private static let assetLink = try! NSRegularExpression(pattern: #"(?<![(<])(?:messageboard|pointman)://asset/(\d+)(\?[^\s)\]]*)?"#)

    /// Bare file links become short clickable ones: "↗ city_full.png at 1:21".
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

/// MessageText's text, made once per text and what it's made with (as the iPhone's TextMemo, iothread, thread 7376; MB-716): a
/// post's row draws again and again as the thread scrolls and updates, and every draw ran each linkify pass and the Markdown
/// parser again. A link to a thread or a channel is named from what the app has loaded, so an entry holds only while those
/// lookups still give what they gave.
@MainActor
enum MacTextMemo {
    /// what the text is made with, besides itself and the lookups
    struct Context: Equatable {
        let titles: [Int: String]
        let me: String?
        let here: Int?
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
        let threads: [Int: BoardLinks.Place?]
        let channels: [Int: String?]
        /// the @names it asked whether the app knows (a link to their profile, or bold words)
        let people: [String: Bool]
        let text: AttributedString
        let pills: Bool
        let links: Bool
        /// core's references in it when it was made (PostRefs): it's made again when they come or change
        let refs: [PostRef]
    }

    private static var made: [String: Made] = [:]
    /// texts kept; past it, they're all let go and made again as they're drawn
    static let limit = 3000

    static func attributed(_ text: String, _ context: Context,
                           thread: (Int) -> BoardLinks.Place?) -> (text: AttributedString, pills: Bool, links: Bool) {
        let refs = PostRefs.refs(for: text)
        if let m = made[text], m.context == context, m.refs == refs, m.threads.allSatisfy({ thread($0.key) == $0.value }),
           m.channels.allSatisfy({ BoardLinks.channelName($0.key) == $0.value }),
           m.people.allSatisfy({ MentionLinks.known($0.key) == $0.value }) {
            return (m.text, m.pills, m.links)
        }
        var threads: [Int: BoardLinks.Place?] = [:]
        var channels: [Int: String?] = [:]
        var people: [String: Bool] = [:]
        let out = MessageText.attributed(text, titles: context.titles, me: context.me,
                                         thread: { id in let place = thread(id); threads.updateValue(place, forKey: id); return place },
                                         here: context.here, links: context.links, tasks: context.tasks,
                                         channel: { id in let name = BoardLinks.channelName(id); channels.updateValue(name, forKey: id); return name },
                                         person: { h in let known = MentionLinks.known(h); people[h] = known; return known },
                                         posted: context.posted)
        let pills = PillText.has(out, links: context.links)
        let links = out.runs.contains { $0.link != nil }
        if made.count >= limit { made.removeAll(keepingCapacity: true) }
        made[text] = Made(context: context, threads: threads, channels: channels, people: people, text: out, pills: pills, links: links, refs: refs)
        return (out, pills, links)
    }
}

// MARK: - one post

struct MessageRow: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav: Navigator?
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openURL) private var openURL
    let message: Message
    var showHeader = true
    var highlighted = false
    /// picked with the keyboard (PostKeys.swift)
    var selected = false
    /// the post it answers, as a one-line quote above it (Support/Replies.swift); a tap goes there (`onQuote`)
    var quote: ReplyQuote? = nil
    var onQuote: (Int) -> Void = { _ in }
    /// opens its side thread from the line under it; nil: no line (in the side thread itself)
    var onSide: (() -> Void)? = nil
    /// Reply (in its side thread) and Quote in Thread, in its menus; nil: not offered
    var onReply: (() -> Void)? = nil
    var onQuoteInThread: (() -> Void)? = nil
    var onReact: (String) -> Void = { _ in }
    var onEdit: () -> Void = {}
    var onDelete: () -> Void = {}
    /// the task its thread is about (ForumThread.task's id): a reply about it leaves its chip off (PostTask.chip)
    var threadTask: String? = nil
    /// the root on top of its own side thread: its menu offers Pin with Side Thread (MB-624)
    var sideRoot = false
    /// the item h/l have ringed on it, as PostItem.id says it (MB-682): its face, a chip, a file or a link in its words
    var ring: String? = nil
    @State private var hovering = false
    /// its thread is archived (MB-638): read and copy, pin, follow; no react, reply, edit or delete
    @Environment(\.threadArchived) private var archived

    static let quickReactions = ["👍", "👀", "✅", "❤️", "😂", "🔥"]

    private var mine: Bool { message.author?.id == model.me?.id }
    /// it can be reacted to and replied to: not deleted, nor in an archived thread
    private var open: Bool { !message.deleted && !archived }

    /// the chips it shows (MB-526, MB-618, EXT-83): its tasks and its links; none on a deleted post
    private var chips: [PostChip] { PostChip.on(message, threadTask: threadTask) }
    /// at rest a post shows its author, time, words and blocks; chips, the time of a post in a run and the actions
    /// are made on hover, selection or focus, not hidden (MB-716: SwiftUI builds what's hidden too)
    private var engaged: Bool { hovering || selected || highlighted }

    /// Name and time; the ✦ on the face says agent, BOT beside the name robot, and the machine is in the tooltip.
    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            profileLink { Text(message.author?.name ?? "Someone").font(.headline).tracking(TypeStyle.headline.kern) }
            if let robot = message.author, robot.isRobot { RobotMark(member: robot) }    // automated (EXT-83)
            Text(Fmt.time(message.date)).font(.mono(.caption)).foregroundStyle(.secondary)
                .help(hovering ? message.date.formatted(date: .complete, time: .shortened) : "")
            if message.editedAt != nil && !message.isDailies {
                Text("edited").font(.caption2).foregroundStyle(.tertiary)
            }
        }
    }

    /// The poster's avatar or name, opening their profile beside the thread, as every link to them does (MB-610): in a
    /// window of its own too, where there's no navigator.
    @ViewBuilder private func profileLink<Label: View>(@ViewBuilder _ label: () -> Label) -> some View {
        if let handle = message.author?.handle {
            RefLink(Ref.member(handle)) { label() }
                .help(!hovering ? "" : message.machine.map { "@\(handle)'s profile · posted from \($0)" } ?? "@\(handle)'s profile")
        } else {
            label()
        }
    }

    var body: some View {
        let pin = message.deleted ? nil : model.pins.kind(of: message)       // yours, pinned (MB-624)
        let shownChips = engaged ? chips : []
        HStack(alignment: .top, spacing: 10) {
            if showHeader {
                profileLink { Avatar(member: message.author, size: 34) }
                    .itemRing(ring == "author", Circle())
            } else {
                // a ZStack, not a Group: an empty Group drops its frame, and the words then sat under the face at rest
                // and jumped 44 pt on hover, moving every row below (MB-754)
                ZStack {
                    if hovering { Text(Fmt.time(message.date)).font(.mono(.caption2)).foregroundStyle(.tertiary) }
                }
                .frame(width: 34).padding(.top, 3)
            }
            VStack(alignment: .leading, spacing: 5) {
                if let pin { PinMark(kind: pin) }
                if showHeader, !shownChips.isEmpty {
                    // its tasks beside the name and time where they fit (a narrow panel: under them)
                    ViewThatFits(in: .horizontal) {
                        HStack(alignment: .firstTextBaseline, spacing: 6) { header; PostChips(chips: shownChips) }
                        VStack(alignment: .leading, spacing: 5) { header; PostChips(chips: shownChips) }
                    }
                } else if showHeader {
                    header
                } else if !shownChips.isEmpty {
                    PostChips(chips: shownChips)                    // under the one before it, by the same person
                }
                if let quote, !message.deleted {
                    ReplyQuoteLine(quote: quote) { onQuote(quote.id) }
                }
                if message.deleted {
                    Text("Message deleted").italic().foregroundStyle(.secondary)
                } else if let info = message.spawn {
                    SpawnCard(info: info)
                } else if message.extensionAnswer != nil {     // an extension's answer: its blocks (MB-276)
                    ExtensionPostBody(message: message)
                } else if let spec = message.chart {
                    if let caption = message.chartCaption {
                        MessageText(text: caption, attachments: message.attachments, channel: message.channelId)
                    }
                    ChartCard(spec: spec, height: 260)
                        .frame(maxWidth: 640, alignment: .leading)
                        .overlay(alignment: .topTrailing) {
                            Button {
                                openWindow(id: "chart", value: ChartWindowRef(message: message.id, channel: message.channelId))
                            } label: {
                                Image(systemName: "arrow.up.left.and.arrow.down.right").font(.caption.weight(.semibold))
                                    .padding(10).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain).clickable().foregroundStyle(.secondary)
                            .help("Open the chart and its data in a window")
                        }
                } else if !message.body.isEmpty && message.question == nil {   // a question card says it all
                    PostBody(message: message, expanded: highlighted)
                        .typeStyle(message.isDailies ? .callout : .body)     // body: 14 pt on 1.55, tracked -0.01 em
                }
                if let call = message.call, !message.deleted {   // a call's card, its transcript under it (VOICE-16)
                    CallCard(message: message, call: call)
                }
                if let components = message.components, !message.deleted {   // stats, tables, charts… under its text
                    PostComponentsView(components: components, post: message.id)
                        .environment(\.postedAt, message.date)   // its tables' UTC times in yours (MB-690)
                        .frame(maxWidth: 720, alignment: .leading)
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
                // the Mac never drew these: approvals by keyboard too (A / N on the selected post)
                if let permission = message.permission, !message.deleted {
                    PermissionCard(message: message, permission: permission)
                }
                if !message.attachments.isEmpty {
                    AttachmentsView(message: message)
                }
                if !message.reactions.isEmpty {
                    ReactionsRow(reactions: message.reactions, onReact: onReact).disabled(archived)
                }
                if let side = message.side, let onSide {
                    QuietSideLine(side: side, onOpen: onSide)
                }
            }
            .environment(\.postItemRing, ring)          // its chips, files and words ring their own
        }
        .frame(maxWidth: Self.column, alignment: .leading)
        // inside what's hovered: on top of the post but outside it, the pointer reaching it "left" the
        // post, so it hid, and showed again, as you went for it (James, thread 1018 [3682])
        .overlay(alignment: .topTrailing) {
            if hovering && !message.deleted { actions.offset(y: -10) }
        }
        .frame(maxWidth: .infinity)                      // the column in the middle of the thread
        .padding(.horizontal, 16)
        .padding(.vertical, showHeader ? 10 : 3)         // 20 pt between two people's posts
        .pinTint(pin)
        .background(selected ? Tone.new.opacity(0.12) : highlighted ? Tone.highlight.opacity(0.10)
                    : hovering ? Color.primary.opacity(0.04) : .clear)
        .overlay(alignment: .leading) {
            if selected { Rectangle().fill(Tone.new).frame(width: 3).accessibilityHidden(true) }
        }
        .accessibilityAddTraits(selected ? .isSelected : [])
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .contextMenu { menu(full: true) }
    }

    /// The reading column's width: the room a line of 15 pt words reads in.
    static let column: CGFloat = 640

    /// Its menu's items, in a view of their own: SwiftUI makes them when a menu opens, not for every post.
    private func menu(full: Bool) -> PostMenuItems {
        PostMenuItems(message: message, full: full, mine: mine, archived: archived, sideRoot: sideRoot, onReply: onReply,
                      onQuoteInThread: onQuoteInThread, onReact: onReact, onEdit: onEdit, onDelete: onDelete)
    }

    /// Slack-style: quick reactions and a menu, floating over the post's corner on hover.
    private var actions: some View {
        HStack(spacing: 0) {
            if !archived {                              // an archived thread takes no reactions (MB-638)
                ForEach(Self.quickReactions.prefix(4), id: \.self) { e in
                    Button { onReact(e) } label: { Text(e).frame(width: 26, height: 24).hoverTarget() }
                        .buttonStyle(.plain).help("React \(e)")
                        .accessibilityLabel("React \(e)")
                }
                Divider().frame(height: 16).padding(.horizontal, 2)
            }
            Menu { menu(full: false) } label: { Image(systemName: "ellipsis") }
                .menuStyle(.button).menuIndicator(.hidden).buttonStyle(.plain)
                .frame(width: 26, height: 24).hoverTarget()
                .help("More: reply, quote, copy, link, edit, delete")
                .accessibilityLabel("More actions")
        }
        .padding(.horizontal, 4).padding(.vertical, 2)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 7))
        .overlay(RoundedRectangle(cornerRadius: 7).stroke(.quaternary))
        .shadow(color: .black.opacity(0.08), radius: 3, y: 1)
    }
}

/// A post's menu: right-click (`full`: with Show in Call and Needs You) and the ⋯ on its corner.
struct PostMenuItems: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    let message: Message
    let full: Bool
    let mine: Bool
    let archived: Bool
    let sideRoot: Bool
    let onReply: (() -> Void)?
    let onQuoteInThread: (() -> Void)?
    let onReact: (String) -> Void
    let onEdit: () -> Void
    let onDelete: () -> Void

    private var open: Bool { !message.deleted && !archived }

    var body: some View {
        if full, !message.deleted { ShowInCallItem { CallShow.post(message) } }   // first while you're in a call (VOICE-16)
        if !archived { Menu("React") { ForEach(MessageRow.quickReactions, id: \.self) { e in Button(e) { onReact(e) } } } }
        replyItems
        openTask
        linkTask
        openRefs
        PinMenuItems(message: message, sideRoot: sideRoot)          // Pin, Unpin, Pin with Side Thread (MB-624)
        if full, let needs = model.needsItem(post: message.id) {    // it's in your Needs you (MB-616)
            Section("Needs You") { NeedsMenuItems(target: needs) }
        }
        showInFinder
        Button("Copy Text") { Pasteboard.copy(message.body); model.notice = "Copied the post" }
        copyTables
        Button("Copy Link") {
            Pasteboard.copy(PostActions.link(message))
            model.notice = "Copied the post's link"
        }
        if let spec = message.chart {
            Button("Copy Data as CSV") { Pasteboard.copy(spec.csv) }
        }
        if mine && open && !message.isDailies {
            Divider()
            Button("Edit…") { onEdit() }
            Button("Delete", role: .destructive) { onDelete() }
        }
    }

    /// Reply in its side thread, Quote in Thread, and following its side thread (their keys: post.reply, post.quote and
    /// post.follow in keys.toml).
    @ViewBuilder private var replyItems: some View {
        if !message.deleted {
            if let onReply, !archived {
                Button(message.sideOf == nil ? "Reply in Side Thread" : "Reply") { onReply() }
            }
            if let onQuoteInThread, !archived {
                Button("Quote in Thread") { onQuoteInThread() }
            }
            if message.side != nil, let on = model.following(Replies.root(of: message)) {
                Button(on ? "Unfollow Side Thread" : "Follow Side Thread") {
                    Task {
                        do { try await model.setFollowing(Replies.root(of: message), !on) }
                        catch { model.notice = LoadFailure.line("Couldn't \(on ? "unfollow" : "follow")", error) }
                    }
                }
            }
        }
    }

    /// Its tasks' cards (MB-526, MB-618), as its chips open them (post.task in keys.toml: T on the selected post, its first).
    @ViewBuilder private var openTask: some View {
        if !message.deleted {
            ForEach(message.tasks, id: \.id) { task in
                if let link = task.link { Button("Open \(task.ref ?? "Its Task")") { openURL(link) } }
            }
        }
    }

    /// Link to Task… (MB-536; post.link_task: ⇧T on the selected post), and Unlink for each task it was given: not one its
    /// words name, which core won't take off (edit the post instead).
    @ViewBuilder private var linkTask: some View {
        if model.canLinkTask(message), !archived {
            Button("Link to Task…") { model.askLinkTask(message) }
            ForEach(model.unlinkable(message), id: \.id) { task in
                Button("Unlink \(task.ref ?? "Task")") { Task { await model.unlink(message, from: task) } }
            }
        }
    }

    /// Who wrote it and the machine it came from, each opened as a link to it opens (MB-660; post.author: P on the
    /// selected post). The rest it names are ⌥⌘L's (RefTargets.post).
    @ViewBuilder private var openRefs: some View {
        if !message.deleted {
            if let handle = message.author?.handle, !handle.isEmpty { Button("Open @\(handle)") { openURL(Ref.member(handle)) } }
            if let machine = message.machine, !machine.isEmpty { Button("Open \(MachineNames.shared.name(machine))") { openURL(Ref.machine(machine)) } }
        }
    }

    /// Its file in Finder, when one of its files is on this Mac too (LocalFiles; post.show_in_finder: ⇧F on the selected post).
    @ViewBuilder private var showInFinder: some View {
        if let file = LocalFiles.shared.first(of: message), !message.deleted {
            Button("Show in Finder") { Task { await LocalFiles.shared.show(file, api: model.api) } }
        }
    }

    /// A post's tables at once, as rows of tab-separated cells (a drag picks some of one: TablePicks).
    @ViewBuilder private var copyTables: some View {
        let tables = PostSegments.tables(message.body)
        if !tables.isEmpty {
            Button(tables.count == 1 ? "Copy Table" : "Copy Tables") {
                Pasteboard.copy(PostSegments.tsv(tables))
                model.notice = tables.count == 1 ? "Copied the table" : "Copied the tables"
            }
        }
    }
}

/// A side thread under its post as page A draws it (MB-716): "3 replies ›" and nothing else; what's new in bold. The
/// replies' people and last time are in the tooltip and VoiceOver, as SideThreadLine has them.
struct QuietSideLine: View {
    let side: SideInfo
    var onOpen: () -> Void = {}

    var body: some View {
        Button(action: onOpen) {
            HStack(spacing: 4) {
                Text(side.count == 1 ? "1 reply" : "\(side.count) replies").fontWeight(.semibold).foregroundStyle(Tone.new)
                if side.unread > 0 { Text("· \(side.unread) new").fontWeight(.semibold) }
                Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(.tertiary)
            }
            .font(.footnote)
            .padding(.vertical, 2)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain).clickable()
        .help("Open the side thread: \(Replies.peopleText(side.people)) replied")
        .contextMenu { RefMenuItems(side.people.map { RefTarget.member($0) }) }   // who replied (MB-660)
        .accessibilityLabel(Replies.sideLine(side) + ", from " + Replies.peopleText(side.people))
        .accessibilityHint("Opens the side thread")
        .accessibilityIdentifier("side-line")
    }
}

struct ReactionsRow: View {
    @Environment(\.openURL) private var openURL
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
                    .padding(.horizontal, 8).padding(.vertical, 2)
                    .background(r.mine ? Color.accentColor.opacity(0.18) : Color.secondary.opacity(0.12), in: Capsule())
                    .overlay(Capsule().stroke(r.mine ? Color.accentColor.opacity(0.6) : .clear, lineWidth: 1))
                }
                .buttonStyle(.plain).clickable()
                .help(r.handles.map { "@\($0)" }.joined(separator: ", "))
                .contextMenu {                               // who reacted, each opening their profile (MB-660)
                    ForEach(r.handles, id: \.self) { h in Button("Open @\(h)") { openURL(Ref.member(h)) } }
                }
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

/// Click opens the file in the thread's column (← → to page through the thread's files);
/// the context menu opens it in a window of its own.
struct AttachmentLink<Label: View>: View {
    let attachment: Attachment
    let message: Message
    @ViewBuilder var label: Label

    var body: some View {
        RouteLink(route: attachment.route(in: message)) { label }
            .buttonStyle(.plain).clickable()
            .modifier(AttachmentMenu(attachment: attachment, message: message))
            .help(attachment.asset.title)
    }
}

/// A file's right-click menu: open it (here, or in a window of its own) and copy its link.
struct AttachmentMenu: ViewModifier {
    @Environment(\.openWindow) private var openWindow
    @Environment(AppModel.self) private var model: AppModel?
    @Environment(Navigator.self) private var nav: Navigator?
    let attachment: Attachment
    let message: Message
    /// "Open File" too, for a card whose click plays it instead (a video)
    var withOpen = false

    func body(content: Content) -> some View {
        content.contextMenu {
            if withOpen { Button("Open File") { nav?.open(attachment.route(in: message)) } }
            Button("Open in New Window") {
                openWindow(id: "file", value: FileWindow(asset: attachment.asset.id, version: attachment.version?.id,
                                                         thread: message.threadId ?? message.id))
            }
            ShowInCallItem { CallShow.file(attachment.asset.id) }             // while you're in a call (VOICE-16)
            Button("Open as Panel") {                // beside the thread (Tiles): a page live, as an artifact
                let page = attachment.asset.kind == "page"
                NotificationCenter.default.post(name: .openPanel, object: PanelContent(
                    kind: page ? .artifact : .file, asset: attachment.asset.id, version: page ? nil : attachment.version?.id,
                    title: attachment.asset.title))
            }
            Button("Copy Link") {
                Pasteboard.copy(AppModel.link(asset: attachment.asset.id, version: attachment.version?.id))
            }
            if LocalFiles.shared.here[attachment.asset.id] != nil {         // on this Mac too, in its watched folder
                Button("Show in Finder") { Task { await LocalFiles.shared.show(attachment.asset.id, api: model?.api) } }
            }
        }
    }
}

struct AttachmentsView: View {
    @Environment(AppModel.self) private var model: AppModel?
    /// the file h/l have ringed on the selected post (MB-682): "file <its asset>"
    @Environment(\.postItemRing) private var ring
    let message: Message

    var body: some View {
        files
            .task(id: message.attachments.map(\.asset.id)) {              // which are on this Mac too: Show in Finder's
                guard let api = model?.api else { return }
                for a in message.attachments { await LocalFiles.shared.look(a.asset.id, api: api) }
            }
    }

    @ViewBuilder private var files: some View {
        let atts = message.attachments
        if atts.count == 1, let only = atts.first {
            VStack(alignment: .leading, spacing: Space.s) {
                Group {
                    if only.shows == "video" || only.fileCard != nil {   // plays in the card, or opens (InlineVideo.swift)
                        AttachmentCard(attachment: only, playing: message)
                            .modifier(AttachmentMenu(attachment: only, message: message, withOpen: true))
                    } else {
                        AttachmentLink(attachment: only, message: message) { AttachmentCard(attachment: only) }
                    }
                }
                .itemRing(ring == "file \(only.asset.id)", RoundedRectangle(cornerRadius: 10, style: .continuous))
                if let link = only.version?.link { WorkLink(url: link.url, label: link.label) }
            }
        } else {
            let shown = Array(atts.prefix(8))
            let rows = stride(from: 0, to: shown.count, by: Self.columns).map { Array($0..<min($0 + Self.columns, shown.count)) }
            // a plain Grid, not a LazyVGrid: a lazy grid inside the thread's lazy stack, with its bottom anchor, set
            // the stack placing rows for ever once earlier posts had loaded above (iothread, thread 7376: 100% CPU)
            Grid(alignment: .leading, horizontalSpacing: 4, verticalSpacing: 4) {
                ForEach(rows, id: \.first) { row in
                    GridRow {
                        ForEach(row, id: \.self) { i in tile(i, of: shown) }
                        // the row as wide as a full one, as the lazy grid's fixed columns were
                        ForEach(row.count..<Self.columns, id: \.self) { _ in Color.clear.frame(width: Self.side, height: 1) }
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
    }

    private static let columns = 4
    private static let side: CGFloat = 118

    /// One picture, the last a "+n" for those not shown when there are more than eight; ringed inside its edge (the grid's
    /// corners clip what's outside), while h/l have it.
    private func tile(_ i: Int, of shown: [Attachment]) -> some View {
        tileContent(i, of: shown).overlay {
            if ring == "file \(shown[i].asset.id)" {
                Rectangle().strokeBorder(Tone.new, lineWidth: 3).allowsHitTesting(false).accessibilityHidden(true)
            }
        }
    }

    @ViewBuilder private func tileContent(_ i: Int, of shown: [Attachment]) -> some View {
        let att = shown[i]
        let extra = message.attachmentCount - shown.count
        if i == shown.count - 1 && extra > 0 {
            RouteLink(route: .message(message.id)) {
                AttachmentTile(attachment: att)
                    .overlay { Color.black.opacity(0.55) }
                    .overlay { Text("+\(extra + 1)").font(.title3.bold()).foregroundStyle(.white) }
                    .frame(width: Self.side, height: Self.side)
            }
            .buttonStyle(.plain).clickable()
        } else {
            AttachmentLink(attachment: att, message: message) {
                AttachmentTile(attachment: att).frame(width: Self.side, height: Self.side)
            }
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
                Waveform(file: attachment.version?.file("waveform"), maxPixel: 320).padding(4).background(Color(white: 0.1))
            } else {
                FileStill(version: attachment.version, maxPixel: 320)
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
    let attachment: Attachment
    /// its post, for a card with buttons of its own (a video that plays in it, a file's Open: InlineVideo.swift):
    /// its title bar opens the file then; the whole card does otherwise
    var playing: Message? = nil

    var body: some View {
        let a = attachment.asset, v = attachment.version
        let inline = playing != nil && attachment.shows == "video"
        VStack(alignment: .leading, spacing: 0) {
            if let file = attachment.fileCard {
                FileCard(file: file)
            } else {
                media(inline: inline)
            }
            if let playing {
                RouteLink(route: attachment.route(in: playing)) { titleBar(a, v) }.buttonStyle(.plain).clickable()
            } else {
                titleBar(a, v)
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).stroke(.quaternary))
        .frame(maxWidth: inline ? InlineVideo.width(attachment, widest: 420) : nil, alignment: .leading)
        .frame(maxWidth: 420, alignment: .leading)
    }

    /// The picture, or the video playing in its place, with its kind and length.
    private func media(inline: Bool) -> some View {
        let a = attachment.asset, v = attachment.version, shows = attachment.shows
        let aspect = inline ? InlineVideo.aspect(attachment) : min(max((v?.thumb?.aspect ?? v?.original?.aspect ?? 16 / 9), 0.75), 2.2)
        let started = playing.map { InlineVideo.shared.current == .init(message: $0.id, asset: a.id) } ?? false
        return Group {
            if inline, let playing {
                InlineVideoArea(attachment: attachment, message: playing) { FileStill(version: v, maxPixel: 900) }
                    .clickable()
            } else {
                picture(shows, v)
            }
        }
        .fillBox(shows == "audio" ? 3 : aspect)
        .overlay(alignment: .topLeading) { if !started { KindBadge(kind: shows).padding(8) } }
        .overlay(alignment: .topTrailing) {
            if inline, let playing {
                ExpandFileButton(route: attachment.route(in: playing)).clickable().help("Open the file").padding(6)
            }
        }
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
                Text(a.title).font(.callout.weight(.semibold)).lineLimit(1)
                Text(a.path).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer()
            if let v, v.number > 1 { Text("v\(v.number)").font(.caption.weight(.semibold)).foregroundStyle(.secondary) }
            Image(systemName: "chevron.right").font(.caption).foregroundStyle(.tertiary)
        }
        .padding(.horizontal, 10).padding(.vertical, 8)
        .background(.quaternary.opacity(0.5))
        .contentShape(Rectangle())
    }
}

// MARK: - composer

/// Return sends, ⌥Return or ⇧Return for a new line. Files come from the paperclip, a drop
/// anywhere on the thread, or ⌘V.
/// The pointer becomes a hand over a post's links and pills, as over a button: SwiftUI's Text keeps
/// its I-beam there. The link runs are marked (LinkRun, PillText.Pill), and where they landed comes
/// from the text's own layout (Text.LayoutKey), so the text stays selectable. Only a text with
/// links reads its layout: that query lays the text out again on every update, and both hang
/// reports of the Mac's freezes were full of it (thread 1018).
private struct LinkCursor: ViewModifier {
    /// the text has links or pills
    var active = true
    /// where its links are, kept in a box SwiftUI doesn't watch: they're found during layout, and a
    /// state written then redraws the text that's being laid out (the Mac froze in this, 8 Oct 14:35)
    @State private var links = LinkRects()
    @State private var overLink = false

    private final class LinkRects { var all: [CGRect] = [] }

    @ViewBuilder
    func body(content: Content) -> some View {
        if active { cursor(content) } else { content }
    }

    private func cursor(_ content: Content) -> some View {
        content
            .overlayPreferenceValue(Text.LayoutKey.self) { layouts in
                GeometryReader { geo in
                    let rects = Self.linkRects(layouts, in: geo)
                    Color.clear
                        .onAppear { links.all = rects }
                        .onChange(of: rects) { _, now in links.all = now }
                }
                .allowsHitTesting(false)
            }
            .onContinuousHover { phase in
                switch phase {
                case .active(let p):
                    let over = links.all.contains { $0.insetBy(dx: -1, dy: -1).contains(p) }
                    if over != overLink { overLink = over }                 // only a change redraws
                case .ended: if overLink { overLink = false }
                }
            }
            .pointerStyle(overLink ? .link : nil)
    }

    static func linkRects(_ layouts: [Text.LayoutKey.AnchoredLayout], in geo: GeometryProxy) -> [CGRect] {
        var rects: [CGRect] = []
        for anchored in layouts {
            let origin = geo[anchored.origin]
            for line in anchored.layout {
                for run in line where run[LinkRun.self] != nil || run[PillText.Pill.self] != nil {
                    rects.append(run.typographicBounds.rect.offsetBy(dx: origin.x, dy: origin.y))
                }
            }
        }
        return rects
    }
}

struct Composer: View {
    @Environment(AppModel.self) private var model
    @Environment(Navigator.self) private var nav: Navigator?
    /// in the focused panel (always, with one): only that reply box takes the keys
    @Environment(\.panelFocused) private var panelFocused
    @Binding var text: String
    @Binding var pending: [PendingUpload]
    var placeholder: String
    var sending: Bool
    var mentions = MentionContext()
    /// a side thread's box: the post it hangs off, so its form is its own, not its thread's (EXT-68)
    var side: Int? = nil
    /// ↑ in an empty box: edit your last post here (Slack)
    var onEditLast: (() -> Void)? = nil
    /// Esc, once the @ list is closed: the posts above take the keys, the draft kept (MB-682, James, thread 5179 [23634]);
    /// nil, the list beside does (a box with no posts above it)
    var onEscape: (() -> Void)? = nil
    /// Send while files are still uploading: the caller's outbox waits for them (Outbox.swift)
    var sendsWhileUploading = false
    var onSend: () -> Void
    @State private var importing = false
    /// /secrets add NAME, or an extension's `/github add`: the form that stores it instead of a post (Support/Secrets.swift).
    /// The Navigator keeps it by box, so it and its sign-in outlive this box (EXT-64); here only without one.
    @State private var ownSecret: SecretDraft?
    /// /token create …: run privately, its answer in a sheet (PrivateCommands, MB-224)
    @State private var privateRun: PrivateRun?
    @State private var picker = MentionPicker()
    /// vim keys, while `app.compose.vim` is on (James, thread 649 [6925])
    @State private var vim = VimKeys()
    /// the window the box is in, whose field editor ⇧↩ and ⌥↩ break the line in
    @State private var home = WindowHome()
    @FocusState private var focused: Bool

    private var box: Navigator.ReplyBox? { mentions.thread.map { Navigator.ReplyBox(thread: $0, root: side) } }
    private var secret: Binding<SecretDraft?> {
        guard let nav, let box else { return $ownSecret }
        return nav.secretForm(box)
    }
    private var vimOn: Bool { model.config?.composeVim ?? false }
    private var uploading: Bool { pending.contains { $0.result == nil && $0.error == nil } }
    private var failed: Int { pending.filter { $0.error != nil }.count }
    /// A thread's reply goes while its files upload (the outbox sends it once they're in: MB-242).
    private var canSend: Bool {
        !sending && (sendsWhileUploading || !uploading) && failed == 0
            && (!text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                || pending.contains { $0.result != nil || sendsWhileUploading })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            CommandSuggestions(text: $text)
            MentionSuggestions(picker: picker, text: $text, context: mentions)
            if !pending.isEmpty {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(pending) { p in PendingChip(upload: p) { p.cancel(); pending.removeAll { $0.id == p.id } } }
                    }
                }
                if failed > 0 { FailedUploads(count: failed, pending: $pending) }
            }
            HStack(alignment: .bottom, spacing: 8) {
                Button { importing = true } label: {
                    Image(systemName: "paperclip").font(.system(size: 15, weight: .medium)).frame(width: 26, height: 26)
                        .hoverTarget()
                }
                .buttonStyle(.plain).foregroundStyle(.secondary)
                .help(Keys.shared.hint("Attach files", "thread.attach") + ", or drop them on the thread")
                .accessibilityLabel("Attach files")
                // its placeholder drawn on one line, cut short: a vertical field wraps its own, so a long thread
                // title made the empty box two lines tall
                TextField("", text: $text, axis: .vertical)
                    .textFieldStyle(.plain)
                    .lineLimit(1...10)
                    .overlay(alignment: .topLeading) {
                        if text.isEmpty {
                            Text(placeholder).foregroundStyle(Color(nsColor: .placeholderTextColor)).lineLimit(1)
                                .allowsHitTesting(false).accessibilityHidden(true)
                        }
                    }
                    .accessibilityLabel(placeholder)
                    .focused($focused)
                    .background(WindowProbe { home.window = $0 })
                    .onSubmit(submit)
                    .mentionKeys(picker, text: $text) {
                        picker.suggestions(for: text, members: model.members, me: model.me?.id)
                    }
                    .onKeyPress(.return, phases: .down) { press in
                        guard press.modifiers.contains(.shift) || press.modifiers.contains(.option),
                              let editor = home.window?.firstResponder as? NSTextView, editor.isFieldEditor
                        else { return .ignored }
                        // the line breaks where the caret is: appended to the text, it only worked on the last
                        // line (James, thread 1018 [9077])
                        editor.insertNewlineIgnoringFieldEditor(nil)
                        return .handled
                    }
                    .onKeyPress(.upArrow) {            // after the @ list, which takes ↑ while it shows
                        guard text.isEmpty, let onEditLast else { return .ignored }
                        onEditLast()
                        return .handled
                    }
                    .onKeyPress(keys: [.tab, KeyEquivalent("\u{19}")], phases: .down) { press in   // ⇧Tab: to the posts
                        // Tab: a / command's first suggestion for the word being typed (CommandSuggestions)
                        if press.key == .tab, press.modifiers.isEmpty, let taken = CommandInput.takingFirst(
                            text, commands: model.commandMenu ?? [], profiles: ExtensionList.profiles(model.extensions)) {
                            text = taken
                            return .handled
                        }
                        guard press.key == KeyEquivalent("\u{19}") || press.modifiers.contains(.shift), let nav
                        else { return .ignored }
                        nav.postsFocus = true
                        return .handled
                    }
                    .onKeyPress(.escape) {             // the draft stays; the keys go to the posts above, none picked
                        // SwiftUI asks the outer handler first, so the @ list's own Esc never came: it closes first
                        // (vimreply, thread 649 [7078])
                        if picker.cancel(text: &text, shown: picker.suggestions(for: text, members: model.members, me: model.me?.id)) {
                            return .handled
                        }
                        if let onEscape { onEscape(); return .handled }   // its posts, none picked (MB-682)
                        guard let nav else { return .ignored }
                        focused = false
                        nav.listFocus = true
                        return .handled
                    }
                    // last, so SwiftUI asks it first; the @ list's Esc comes first, while the list shows
                    .vimKeys(vimOn, vim, escape: {
                        picker.cancel(text: &text, shown: picker.suggestions(for: text, members: model.members, me: model.me?.id))
                    }, send: submit)
                    .modifier(PasteAttachments(active: focused, pending: $pending))
                    .padding(.vertical, 5)
                if vimOn, focused { VimModeLabel(vim: vim) }
                Button(action: { if !takeSecret(), !takePrivate() { onSend() } }) {
                    if sending || (uploading && !sendsWhileUploading) { MarkLoader().controlSize(.small).frame(width: 26, height: 26) } else {
                        Image(systemName: "arrow.up.circle.fill").font(.system(size: 22))
                            .foregroundStyle(canSend ? Tone.highlight : Color.secondary.opacity(0.5))   // the primary action (brand v2)
                    }
                }
                .buttonStyle(.plain)
                .hoverTarget()
                .disabled(!canSend)
                .help(failed > 0 ? "Retry or remove the file that didn't upload first" : "Send (Return)")
                .accessibilityLabel("Send")
            }
            .padding(.horizontal, 8).padding(.vertical, 4)
            .background(LookSurface(), in: RoundedRectangle(cornerRadius: Radius.panel, style: .continuous))   // on the theme, not grey (MB-193)
            .overlay(RoundedRectangle(cornerRadius: Radius.panel, style: .continuous)
                .stroke(focused ? Tone.highlight.opacity(0.5) : Color.secondary.opacity(0.25)))
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .skyEdgeBackground(top: false)                    // the foot of the thread's sky (MB-178)
        .fileImporter(isPresented: $importing, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            guard let api = model.api, let urls = try? result.get() else { return }
            for url in urls { Uploader.start(url, api: api, into: $pending) }
        }
        // Not just because the thread opened: that took the keys from the thread list, so ↑↓
        // stopped after one thread. Return in the list, or clicking a row, puts you here.
        .onAppear { takeFocus() }
        .onChange(of: nav?.replyAsks) { _, _ in takeFocus() }
        .onChange(of: focused) { _, now in if now { vim.reset() } }      // back in the box: typing
        .onChange(of: vimOn) { _, _ in vim.reset() }
        .onReceive(NotificationCenter.default.publisher(for: .threadCommand)) { note in   // ⌘U
            if note.object as? ThreadCommand == .attach, nav?.thread == mentions.thread { importing = true }
        }
        .secretCommands($text, draft: secret, thread: mentions.thread, kept: box.flatMap { nav?.secretForms[$0] }) { line in
            let typing = text                             // what you've started since: back once the pointer's sent
            text = line
            onSend()
            text = typing
        }
        .sheet(item: $privateRun) { PrivateCommandSheet(run: $0) }
    }

    /// Return: a command that opens a sheet, else the reply.
    private func submit() {
        if !takeSecret(), !takePrivate(), canSend { onSend() }
    }

    /// /member, /token, /machine, /pair (MB-224): run privately, the answer in a sheet, never posted.
    private func takePrivate() -> Bool {
        guard let name = PrivateCommands.name(text, commands: model.boardCommands) else { return false }
        privateRun = PrivateRun(text: text.trimmingCharacters(in: .whitespacesAndNewlines), name: name, thread: mentions.thread)
        text = ""
        return true
    }

    /// /secrets add NAME [value], or an extension's `/rota add`: opens the vault's sheet instead of posting it.
    private func takeSecret() -> Bool {
        guard let taken = SecretDraft.taken(from: text, model: model, thread: mentions.thread) else { return false }
        text = ""
        secret.wrappedValue = taken
        return true
    }

    private func takeFocus() {
        guard let nav, nav.replyFocus, panelFocused else { return }
        nav.replyFocus = false
        focused = true
    }
}

/// A right-click (or Control-click) on a post's text opens the post's menu, as on its edges (James,
/// thread 1018 [3160]): the text is selectable, so AppKit gave it its own text menu there (Look Up,
/// Font, Speech…). Read-only text inside a view with a `.contextMenu` now gets that menu, with Copy
/// on top while part of the text is selected. Text you type into keeps its own menu.
///
/// What's copied from it (⌘C, Edit › Copy, or that Copy) is the text as it reads (James, thread 1018
/// [9167]): a pill's icon is an image in the text, and its words are held together with no-break spaces
/// and hyphens (PillText), which pasted as a box and as look-alikes a terminal doesn't take.
enum PostTextMenus {
    static func install() {
        NSEvent.addLocalMonitorForEvents(matching: [.rightMouseDown, .leftMouseDown]) { event in
            guard event.type == .rightMouseDown || event.modifierFlags.contains(.control) else { return event }
            return MainActor.assumeIsolated {
                // zoomed, a copy at the moved place isn't on the post it was pressed on (MB-737)
                guard !ZoomedClicks.isMoved(event), let (menu, view) = menu(for: event) else { return event }
                NSMenu.popUpContextMenu(menu, with: event, for: view)
                return nil
            }
        }
        copyAsRead()
        TablePicks.install()
    }

    /// NSTextView's Copy, then, for read-only text whose selection doesn't read as it's written, the words
    /// as they read in its place.
    private static func copyAsRead() {
        let sel = #selector(NSText.copy(_:))
        guard let method = class_getInstanceMethod(NSTextView.self, sel) else { return }
        typealias Copy = @convention(c) (NSTextView, Selector, Any?) -> Void
        let original = unsafeBitCast(method_getImplementation(method), to: Copy.self)
        let copy: @convention(block) (NSTextView, Any?) -> Void = { editor, sender in
            original(editor, sel, sender)
            MainActor.assumeIsolated {
                guard readOnlyText(editor) != nil, editor.selectedRange().length > 0 else { return }
                let selected = (editor.string as NSString).substring(with: editor.selectedRange())
                let read = PostTextMenus.plain(selected)
                if read != selected { Pasteboard.copy(read) }
            }
        }
        method_setImplementation(method, imp_implementationWithBlock(copy))
    }

    /// Text as it reads: no pills' icons (attachments) or word joiners, no-break hyphens plain ones, and
    /// no-break spaces plain, those padding a pill one space or none (none before a full stop or comma).
    static func plain(_ text: String) -> String {
        var out = "", space = false
        for c in text {
            switch c {
            case "\u{FFFC}", "\u{2060}": continue
            case "\u{00A0}", "\u{202F}": space = true
            default:
                if space, !c.isWhitespace, !".,;:!?)]}".contains(c), let last = out.last, !last.isWhitespace { out.append(" ") }
                space = false
                out.append(c == "\u{2011}" ? "-" : c)
            }
        }
        return out
    }

    /// The menu around the read-only text under a click, and the view whose menu it is; nil when
    /// the click isn't on such text, or nothing around it has a menu.
    @MainActor static func menu(for event: NSEvent) -> (NSMenu, NSView)? {
        guard let frame = event.window?.contentView?.superview, let hit = frame.hitTest(event.locationInWindow),
              let text = readOnlyText(hit) else { return nil }
        var view = text.superview
        while let v = view {
            if let menu = v.menu(for: event), !menu.items.isEmpty {
                if let selected = selection(in: text, window: event.window) {
                    menu.insertItem(.separator(), at: 0)
                    menu.insertItem(CopySelection(selected), at: 0)
                }
                return (menu, v)
            }
            view = v.superview
        }
        return nil
    }

    /// The selectable, read-only text a view is part of (SwiftUI's `.textSelection` text is an
    /// NSTextField, and while it's selected the window's field editor stands in for it).
    @MainActor static func readOnlyText(_ hit: NSView) -> NSView? {
        var view: NSView? = hit
        while let v = view {
            if let field = v as? NSTextField { return field.isSelectable && !field.isEditable ? field : nil }
            if let text = v as? NSTextView {
                if text.isFieldEditor, let field = text.delegate as? NSTextField {
                    return field.isEditable ? nil : field
                }
                return text.isEditable ? nil : text
            }
            view = v.superview
        }
        return nil
    }

    /// What's selected in that text, if anything.
    @MainActor private static func selection(in text: NSView, window: NSWindow?) -> String? {
        let editor = (text as? NSTextView)
            ?? (window?.firstResponder as? NSTextView).flatMap { $0.isFieldEditor && $0.delegate === text ? $0 : nil }
        guard let editor, editor.selectedRange().length > 0 else { return nil }
        return (editor.string as NSString).substring(with: editor.selectedRange())
    }

    private final class CopySelection: NSMenuItem {
        private let text: String

        init(_ text: String) {
            self.text = text
            super.init(title: "Copy", action: #selector(copySelection), keyEquivalent: "")
            target = self
        }

        required init(coder: NSCoder) { fatalError("not used") }

        @objc private func copySelection() { Pasteboard.copy(PostTextMenus.plain(text)) }
    }
}

/// A drag across a table in a post picks its cells (James, thread 649 [10049]: "I can't highlight multiple
/// cells and rows in tables"): every cell between the one it started in and the one under the pointer, as a
/// spreadsheet picks them, in the selection's colour (TableCells). Within one cell the drag selects its text,
/// as before. ⌘C (Edit › Copy) then copies them as rows of tab-separated cells, ⌘A picks the whole table,
/// and a click anywhere else lets go. A drag that selects text runs AppKit's own loop, which takes the mouse's
/// events before the app's monitors see them, so they're watched where every event leaves the queue.
enum TablePicks {
    /// the drag under way: the table it started in, and the cell
    @MainActor private static var drag: (picker: Picker, from: TableCells.Cell)?
    /// the selected text's look in the cell the drag started in, while it picks cells instead
    @MainActor private static var hidden: (editor: NSTextView, look: [NSAttributedString.Key: Any])?

    static func install() {
        let sel = #selector(NSApplication.nextEvent(matching:until:inMode:dequeue:))
        guard let method = class_getInstanceMethod(NSApplication.self, sel) else { return }
        typealias Next = @convention(c) (NSApplication, Selector, UInt64, NSDate?, NSString, Bool) -> NSEvent?
        let original = unsafeBitCast(method_getImplementation(method), to: Next.self)
        let next: @convention(block) (NSApplication, UInt64, NSDate?, NSString, Bool) -> NSEvent? = { app, mask, until, mode, dequeue in
            let event = original(app, sel, mask, until, mode, dequeue)
            guard dequeue, let event, Thread.isMainThread else { return event }
            switch event.type {
            case .leftMouseDown, .leftMouseDragged, .leftMouseUp: MainActor.assumeIsolated { saw(event) }
            default: break
            }
            return event
        }
        method_setImplementation(method, imp_implementationWithBlock(next))
    }

    @MainActor static func saw(_ event: NSEvent) {
        switch event.type {
        case .leftMouseDown:
            show()
            let under = Picker.all.first { $0.window === event.window && $0.inside(event.locationInWindow) }
            if let window = event.window, window.firstResponder is Picker { window.makeFirstResponder(nil) }   // a click lets go
            for picker in Picker.all where picker.cells.picked != nil { picker.cells.picked = nil }
            if let under, let from = under.cell(at: event.locationInWindow) { drag = (under, from) } else { drag = nil }
        case .leftMouseDragged:
            guard let picker = drag?.picker, let from = drag?.from, let at = picker.cell(at: event.locationInWindow) else { return }
            let pick = at == from ? nil : TableCells.Pick(from: from, to: at)        // back in its first cell: its text
            if pick != picker.cells.picked { picker.cells.picked = pick }
            if pick == nil { show() } else { hide(in: picker.window) }
        case .leftMouseUp:
            guard let picker = drag?.picker else { return }
            drag = nil
            show()
            if picker.cells.picked != nil {                           // after AppKit's loop: ⌘C comes here
                DispatchQueue.main.async { picker.window?.makeFirstResponder(picker) }
            }
        default: break
        }
    }

    /// The text the drag started selecting doesn't show its selection while cells are picked.
    @MainActor private static func hide(in window: NSWindow?) {
        guard hidden == nil, let editor = window?.firstResponder as? NSTextView, PostTextMenus.readOnlyText(editor) != nil
        else { return }
        hidden = (editor, editor.selectedTextAttributes)
        editor.selectedTextAttributes = [:]
    }

    @MainActor private static func show() {
        guard let hidden else { return }
        Self.hidden = nil
        hidden.editor.selectedTextAttributes = hidden.look
    }

    /// Behind a post's table: where it is in the window, and what's picked in it.
    struct Probe: NSViewRepresentable {
        let cells: TableCells
        /// the table as shown (a folded post's first rows)
        let table: MarkdownTable

        func makeNSView(context: Context) -> Picker { Picker(cells: cells, table: table) }

        func updateNSView(_ view: Picker, context: Context) {
            view.cells = cells
            view.table = table
        }
    }

    /// Takes the keys once cells are picked: Copy (⌘C) and Select All (⌘A), and Esc lets go. Never the mouse.
    final class Picker: NSView, NSMenuItemValidation {
        var cells: TableCells
        var table: MarkdownTable
        /// every table on screen
        @MainActor static var all: [Picker] { onScreen.allObjects }
        @MainActor private static let onScreen = NSHashTable<Picker>.weakObjects()

        init(cells: TableCells, table: MarkdownTable) {
            self.cells = cells
            self.table = table
            super.init(frame: .zero)
        }

        required init?(coder: NSCoder) { fatalError("not used") }

        override var isFlipped: Bool { true }                       // as SwiftUI places the cells
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override var acceptsFirstResponder: Bool { cells.picked != nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if window == nil { Self.onScreen.remove(self) } else { Self.onScreen.add(self) }
        }

        /// A point in the window is on this table, where it shows.
        func inside(_ point: NSPoint) -> Bool { visibleRect.contains(convert(point, from: nil)) }

        /// The cell at a point in the window, or (past the table's edge) the nearest.
        func cell(at point: NSPoint) -> TableCells.Cell? { cells.cell(near: convert(point, from: nil)) }

        @objc func copy(_ sender: Any?) {
            guard let picked = cells.picked else { return }
            Pasteboard.copy(table.tsv(rows: picked.rows, columns: picked.columns))
        }

        override func selectAll(_ sender: Any?) { cells.pickAll() }

        override func cancelOperation(_ sender: Any?) { window?.makeFirstResponder(nil) }

        override func resignFirstResponder() -> Bool {
            cells.picked = nil
            return super.resignFirstResponder()
        }

        func validateMenuItem(_ item: NSMenuItem) -> Bool {
            item.action == #selector(copy(_:)) ? cells.picked != nil : item.action == #selector(selectAll(_:))
        }
    }
}

/// A text field that wraps (a vertical TextField: the reply box, a note) lays its text out at the
/// width it had when you started typing in it. If it got narrower after that, the text ran on past
/// its right edge while the box grew empty lines: a pasted link showed as "htt" (thread 1018).
/// While one is being edited, its editor's text keeps to the field's width.
///
/// Past its last line (the reply box stops growing at 10) the text scrolls (James, thread 1018
/// [3679]): its editor sits in a bare clip view, with no scroll view to take the trackpad, so the
/// trackpad scrolls it here, and the cursor's line is kept in sight as it moves.
///
/// A long text's size is kept while it's typed in (Measures): SwiftUI asked AppKit for the reply box's size about
/// 39 times for one paste, and each time AppKit set the whole text in lines, so a long paste held the app up for
/// seconds.
enum WrappingFields {
    static func install() {
        let center = NotificationCenter.default
        center.addObserver(forName: NSControl.textDidBeginEditingNotification, object: nil, queue: .main) { note in
            MainActor.assumeIsolated { track(note, true) }
        }
        center.addObserver(forName: NSControl.textDidEndEditingNotification, object: nil, queue: .main) { note in
            MainActor.assumeIsolated { track(note, false) }
        }
        center.addObserver(forName: NSTextView.didChangeSelectionNotification, object: nil, queue: .main) { note in
            // after the layout this change brings (the box growing a line), so the box is its new size
            MainActor.assumeIsolated {
                guard let editor = note.object as? NSTextView, editing(editor) != nil else { return }
                DispatchQueue.main.async { follow(editor) }
            }
        }
        NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { event in
            MainActor.assumeIsolated { scroll(event) ? nil : event }
        }
        Measures.install()
    }

    /// The size of a long text in a field you type in (thread 1018 [4410]): SwiftUI asks a field its size at its
    /// width, at no width and at AppKit's 40,000 in each layout pass, and a paste or a key brings a dozen passes or
    /// more. AppKit sets all of the text in lines for each ask, so 18,000 characters pasted held the main thread
    /// for seconds, and so did each key after. The size at a width is kept until the text, the font or the field
    /// change; short texts, and text you only read, are measured as they always were.
    enum Measures {
        /// texts this long or longer (UTF-16 units) are kept
        static let from = 2_000
        /// how many times a long text was set in lines to measure it, for keys-smoke (main thread only, as below)
        nonisolated(unsafe) static private(set) var made = 0

        private struct Ask: Hashable {
            let cell: ObjectIdentifier
            let text: Int
            let length: Int
            let font: String
            let size: Double
            let width: Double
            let height: Double
        }

        // read and written on the main thread only (the measure checks)
        nonisolated(unsafe) private static var kept: [Ask: NSSize] = [:]
        nonisolated(unsafe) private static var installed = false

        static func install() {
            guard !installed else { return }
            installed = true
            let sel = #selector(NSTextFieldCell.cellSize(forBounds:))
            guard let method = class_getInstanceMethod(NSTextFieldCell.self, sel) else { return }
            typealias Sizer = @convention(c) (NSTextFieldCell, Selector, NSRect) -> NSSize
            let original = unsafeBitCast(method_getImplementation(method), to: Sizer.self)
            let keeping: @convention(block) (NSTextFieldCell, NSRect) -> NSSize = { cell, bounds in
                let text = cell.stringValue
                let length = (text as NSString).length
                guard length >= from, cell.isEditable, Thread.isMainThread else { return original(cell, sel, bounds) }
                let ask = Ask(cell: ObjectIdentifier(cell), text: text.hashValue, length: length,
                              font: cell.font?.fontName ?? "", size: Double(cell.font?.pointSize ?? 0),
                              width: Double(bounds.width), height: Double(bounds.height))
                if let size = kept[ask] { return size }
                let size = original(cell, sel, bounds)
                made += 1
                if kept.count >= 64 { kept.removeAll(keepingCapacity: true) }
                kept[ask] = size
                return size
            }
            method_setImplementation(method, imp_implementationWithBlock(keeping))
        }
    }

    /// The wrapping field a field editor is editing, and the clip view it scrolls in.
    @MainActor static func editing(_ editor: NSTextView) -> (field: NSTextField, clip: NSClipView)? {
        guard editor.isFieldEditor, let clip = editor.superview as? NSClipView,
              let field = editor.delegate as? NSTextField, field.cell?.wraps == true, clip.isDescendant(of: field)
        else { return nil }
        return (field, clip)
    }

    /// What of the editor's text shows: the field's own bounds, in the clip view.
    @MainActor private static func viewport(_ field: NSTextField, _ clip: NSClipView) -> NSRect {
        clip.convert(field.bounds, from: field).intersection(clip.bounds)
    }

    /// Scrolls the field's text so the cursor's line shows: AppKit's own scroll, then within the field
    /// itself, should its clip view have been left bigger than the field as it grew.
    @MainActor static func follow(_ editor: NSTextView) {
        guard case let (field, clip)? = editing(editor) else { return }
        let range = editor.selectedRange(), at = range.location + range.length
        editor.scrollRangeToVisible(NSRange(location: at, length: 0))
        let shown = viewport(field, clip)
        guard let caret = caret(editor, in: clip), shown.height > 0 else { return }
        var dy: CGFloat = 0
        if caret.minY < shown.minY { dy = caret.minY - shown.minY } else if caret.maxY > shown.maxY { dy = caret.maxY - shown.maxY }
        if dy != 0 { move(clip, by: dy) }
    }

    /// The cursor's line, in the clip view.
    @MainActor static func caret(_ editor: NSTextView, in clip: NSClipView) -> NSRect? {
        guard let window = editor.window else { return nil }
        // TextKit 2 lays out only what's near the view: the rest first, or the cursor measures on line 1
        if let layout = editor.textLayoutManager, let all = layout.textContentManager?.documentRange,
           (editor.textStorage?.length ?? 0) < 20_000 {                   // a reply, not a pasted book
            layout.ensureLayout(for: all)
        }
        let range = editor.selectedRange(), at = range.location + range.length
        var r = editor.firstRect(forCharacterRange: NSRange(location: at, length: 0), actualRange: nil)
        if r == .zero, at > 0 {            // after the last character AppKit gives nothing: measure that one
            r = editor.firstRect(forCharacterRange: NSRange(location: at - 1, length: 1), actualRange: nil)
            if (editor.string as NSString).character(at: at - 1) == 10 { r.origin.y -= r.height }   // a new line below
            r.size.width = 0
        }
        return r == .zero ? nil : clip.convert(window.convertFromScreen(r), from: nil)
    }

    /// The trackpad over a wrapping field you're typing in whose text runs past it: scrolls the text.
    @MainActor static func scroll(_ event: NSEvent) -> Bool {
        guard let window = event.window else { return false }
        let dy = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY : event.scrollingDeltaY * 16
        return scroll(by: dy, at: event.locationInWindow, in: window)
    }

    /// `dy` as the trackpad gives it: positive moves the text down, to show what's above.
    @MainActor static func scroll(by dy: CGFloat, at point: NSPoint, in window: NSWindow) -> Bool {
        guard let hit = window.contentView?.superview?.hitTest(point) else { return false }
        var view: NSView? = hit
        while let v = view, !(v is NSTextField) { view = v.superview }
        guard let field = view as? NSTextField, let editor = field.currentEditor() as? NSTextView,
              case let (_, clip)? = editing(editor), editor.frame.height > viewport(field, clip).height + 1 else { return false }
        if dy != 0 { move(clip, by: clip.isFlipped ? -dy : dy) }
        return true
    }

    /// Scrolls the clip view, no further than the text goes.
    @MainActor private static func move(_ clip: NSClipView, by dy: CGFloat) {
        guard let editor = clip.subviews.first(where: { $0 is NSTextView }) else { return }
        // AppKit's own limits: 2 pt above the text, 4 below its end
        let top = editor.frame.minY - 2, bottom = max(top, editor.frame.maxY - clip.bounds.height + 4)
        clip.scroll(to: NSPoint(x: clip.bounds.minX, y: min(max(clip.bounds.minY + dy, top), bottom)))
    }

    /// The field editor is shared by the window's fields, so it goes back as it was afterwards.
    @MainActor private static func track(_ note: Notification, _ on: Bool) {
        guard let field = note.object as? NSTextField, let cell = field.cell, cell.wraps, !cell.isScrollable,
              let editor = note.userInfo?["NSFieldEditor"] as? NSTextView, let container = editor.textContainer
        else { return }
        container.widthTracksTextView = on
        if on { container.size.width = editor.bounds.width }      // already too wide: back to the field's
    }
}

/// Where an @ is being typed: who to suggest first (who's posted in this thread or this board).
struct MentionContext: Hashable {
    var thread: Int? = nil
    var channel: Int? = nil
    var asset: Int? = nil
}

/// The @ picker behind a composer: who to suggest (from the board, with whether each would
/// answer now), which one is highlighted, and the keys that move through them. ↑/↓ highlight a
/// name and show it in the text; Tab or Return takes it; Esc puts back what was typed.
@MainActor @Observable
final class MentionPicker {
    var candidates: [MentionCandidate]?
    var loadedAt = Date.distantPast
    private(set) var index = 0
    /// while ↑/↓ are showing names in the text: the text as it was typed
    private(set) var typed: String?
    private var previewed: String?
    /// Esc hides the list until what's after the @ changes
    private var dismissed: String?

    static func query(in text: String) -> String? {
        guard let last = text.split(separator: " ", omittingEmptySubsequences: false).last?
                .split(separator: "\n", omittingEmptySubsequences: false).last,
              last.hasPrefix("@") else { return nil }
        return String(last.dropFirst()).lowercased()
    }

    /// Who's in this thread, then this board, then the agents that would answer now; sessions
    /// working elsewhere, and people who aren't here, once what's typed matches them. Robots last,
    /// under their own heading: a mention wakes none of them (EXT-83).
    func suggestions(for text: String, members: [Member], me: Int?) -> [MentionCandidate] {
        guard let q = Self.query(in: typed ?? text), q != dismissed else { return [] }
        let all = candidates ?? members.filter { $0.id != me }.map(MentionCandidate.init)
        func matches(_ c: MentionCandidate) -> Bool {
            q.isEmpty || c.handle.hasPrefix(q) || c.name.lowercased().hasPrefix(q) || c.handle.contains("-" + q)
        }
        if q.isEmpty {
            return MentionCandidate.apart(all.filter { $0.isHere || ($0.active && $0.session == nil) })
        }
        let hits = all.filter(matches)
        return MentionCandidate.apart(hits.filter { $0.isHere || $0.active } + hits.filter { !($0.isHere || $0.active) })
    }

    func highlighted(in shown: [MentionCandidate]) -> MentionCandidate? {
        shown.isEmpty ? nil : shown[min(index, shown.count - 1)]
    }

    /// ↑/↓: the next or previous name, shown in the text. False when there's no list.
    func move(_ step: Int, text: inout String, shown: [MentionCandidate]) -> Bool {
        guard !shown.isEmpty else { return false }
        if typed == nil { typed = text }
        index = (min(index, shown.count - 1) + step + shown.count) % shown.count
        text = Self.replacingMention(in: typed ?? text, with: shown[index].handle, finished: false)
        previewed = text
        return true
    }

    /// Tab or Return: take the highlighted name (and a space). False when there's no list.
    func pick(text: inout String, shown: [MentionCandidate]) -> Bool {
        guard let c = highlighted(in: shown) else { return false }
        pick(c, text: &text)
        return true
    }

    func pick(_ c: MentionCandidate, text: inout String) {
        text = Self.replacingMention(in: typed ?? text, with: c.handle, finished: true)
        reset()
    }

    /// Esc: put back what was typed, or hide the list. False when there's nothing to undo.
    func cancel(text: inout String, shown: [MentionCandidate]) -> Bool {
        if let typed {
            text = typed
            dismissed = Self.query(in: typed)
            reset()
            return true
        }
        guard !shown.isEmpty else { return false }
        dismissed = Self.query(in: text)
        return true
    }

    /// The text changed: typing (rather than a name shown by ↑/↓) starts the list over.
    func textChanged(_ text: String) {
        guard text != previewed else { return }
        reset()
        if Self.query(in: text) != dismissed { dismissed = nil }
    }

    private func reset() {
        typed = nil
        previewed = nil
        index = 0
    }

    static func replacingMention(in text: String, with handle: String, finished: Bool) -> String {
        guard let at = text.lastIndex(of: "@") else { return text }
        return String(text[..<at]) + "@\(handle)" + (finished ? " " : "")
    }

    func load(_ api: API?, _ context: MentionContext) async {
        if let thread = context.thread, let kept = api?.keptMentions(thread: thread) {     // they came with the thread
            candidates = kept
            loadedAt = Date()
            return
        }
        guard let api, let got = try? await api.mentionCandidates(thread: context.thread, channel: context.channel,
                                                                  asset: context.asset) else { return }
        candidates = got
        loadedAt = Date()
    }
}

extension View {
    /// ↑/↓, Tab, Return and Esc drive the @ picker while its list shows; otherwise they do what
    /// they always do (Return sends, Tab moves on).
    func mentionKeys(_ picker: MentionPicker, text: Binding<String>, shown: @escaping () -> [MentionCandidate]) -> some View {
        self
            .onKeyPress(.downArrow) { picker.move(1, text: &text.wrappedValue, shown: shown()) ? .handled : .ignored }
            .onKeyPress(.upArrow) { picker.move(-1, text: &text.wrappedValue, shown: shown()) ? .handled : .ignored }
            .onKeyPress(.tab) { picker.pick(text: &text.wrappedValue, shown: shown()) ? .handled : .ignored }
            .onKeyPress(.escape) { picker.cancel(text: &text.wrappedValue, shown: shown()) ? .handled : .ignored }
            .onKeyPress(.return, phases: .down) { press in
                guard press.modifiers.isDisjoint(with: [.shift, .option, .command]) else { return .ignored }
                return picker.pick(text: &text.wrappedValue, shown: shown()) ? .handled : .ignored
            }
            .onChange(of: text.wrappedValue) { _, new in picker.textChanged(new) }
    }
}

/// The @ list above a composer: avatar, handle, whether it would answer now (working, online,
/// wakes when mentioned, away) and why it's suggested. The highlighted row is what Tab or Return
/// takes; a click takes that one.
struct MentionSuggestions: View {
    @Environment(AppModel.self) private var model
    @Bindable var picker: MentionPicker
    @Binding var text: String
    var context = MentionContext()

    var body: some View {
        let shown = picker.suggestions(for: text, members: model.members, me: model.me?.id)
        let current = picker.highlighted(in: shown)?.id
        VStack(spacing: 0) {
            Color.clear.frame(height: 0)      // always there, so loading runs before the first "@"
            if !shown.isEmpty {
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(spacing: 0) {
                            ForEach(shown) { c in
                                if c.isRobot, c.id == shown.first(where: \.isRobot)?.id {
                                    Text("Robots").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                        .padding(.horizontal, 8).padding(.top, 4).padding(.bottom, 1)
                                        .accessibilityAddTraits(.isHeader)
                                }
                                row(c, highlighted: c.id == current).id(c.id)
                            }
                        }
                        .padding(4)
                    }
                    .frame(maxHeight: min(CGFloat(shown.count) * 40 + 8 + (shown.contains(where: \.isRobot) ? 22 : 0), 6 * 40 + 8))
                    .onChange(of: current) { _, id in if let id { proxy.scrollTo(id) } }
                }
                .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .overlay(RoundedRectangle(cornerRadius: 10, style: .continuous).stroke(.quaternary))
                .overlay(alignment: .bottomTrailing) {
                    Text("↑↓ to choose · Tab or Return to pick · Esc").font(.caption2).foregroundStyle(.tertiary)
                        .padding(.horizontal, 8).padding(.bottom, 3)
                }
            }
        }
        // who to suggest is asked once you start writing here, not on every thread you click through (MB-311)
        .task(id: context) {
            picker.candidates = nil
            picker.loadedAt = .distantPast
        }
        .task(id: text.isEmpty) {
            if text.isEmpty || Date().timeIntervalSince(picker.loadedAt) < 30 { return }
            await picker.load(model.api, context)
        }
        .task(id: MentionPicker.query(in: text) != nil) {     // again on "@" if it's gone stale
            if MentionPicker.query(in: text) == nil || Date().timeIntervalSince(picker.loadedAt) < 30 { return }
            await picker.load(model.api, context)
        }
    }

    private func row(_ c: MentionCandidate, highlighted: Bool) -> some View {
        Button { picker.pick(c, text: &text) } label: {
            HStack(spacing: 8) {
                Avatar(member: c.member, size: 22)
                Text("@\(c.handle)").font(.callout.weight(.semibold))
                if c.isRobot { RobotMark(member: c.member) }
                MentionStatus(candidate: c)
                Text(detail(c)).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 8).padding(.vertical, 5)
            .frame(minHeight: 32)
            .background(highlighted ? Tone.highlight.opacity(0.18) : .clear, in: RoundedRectangle(cornerRadius: 6))
            .contentShape(Rectangle())
            .opacity(c.active || highlighted ? 1 : 0.55)
        }
        .buttonStyle(.plain).clickable()
        .help(c.description ?? c.name)
    }

    private func detail(_ c: MentionCandidate) -> String {
        if let t = c.lastInThread { return "posted here \(Fmt.ago(t))" }
        if let t = c.lastInChannel {
            let board = model.channels.first { $0.id == context.channel }?.title ?? "this board"
            return "posted in \(board) \(Fmt.ago(t))"
        }
        if let s = c.session { return s.open ? "session in \(s.folder)" : "session in \(s.folder), resumes" }
        return c.description ?? c.name
    }
}

/// Whether someone would answer a mention now.
struct MentionStatus: View {
    let candidate: MentionCandidate

    var body: some View {
        switch candidate.status {
        case "working": badge("working", Tone.working)
        case "live": badge("online", Tone.done)
        case "wakes": Label("wakes when mentioned", systemImage: "bolt.fill").labelStyle(.titleAndIcon)
            .font(.caption2).foregroundStyle(.tint)
        default:
            if candidate.kind == "agent" { badge("away", .gray) }
        }
    }

    private func badge(_ text: String, _ color: Color) -> some View {
        HStack(spacing: 3) {
            Circle().fill(color).frame(width: 6, height: 6)
            Text(text).font(.caption2).foregroundStyle(.secondary)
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
                    Image(nsImage: img).resizable().scaledToFill()
                } else {
                    Rectangle().fill(.quaternary).overlay(Image(systemName: Kind.icon(upload.kind)).foregroundStyle(.secondary))
                }
            }
            .frame(width: 52, height: 52)
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .overlay {
                if upload.error != nil {
                    RoundedRectangle(cornerRadius: 8).fill(.red.opacity(0.5))
                        .overlay(Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.white))
                } else if upload.result == nil {
                    RoundedRectangle(cornerRadius: 8).fill(.black.opacity(0.4))
                        .overlay {
                            if upload.progress > 0 {              // the ring, and how far as a number
                                VStack(spacing: 2) {
                                    ProgressView(value: upload.progress).progressViewStyle(.circular).controlSize(.small).tint(.white)
                                    Text("\(Int(upload.progress * 100))%").font(.caption2.weight(.bold).monospacedDigit())
                                        .foregroundStyle(.white)
                                }
                                .accessibilityElement(children: .ignore)
                                .accessibilityLabel("\(upload.name), \(Int(upload.progress * 100)) percent uploaded")
                            } else {
                                MarkLoader(scheme: .dark).controlSize(.small)   // preparing: nothing sent yet
                            }
                        }
                }
            }
            .help(upload.error ?? upload.name)
            Button(action: onRemove) {
                Image(systemName: "xmark.circle.fill").symbolRenderingMode(.palette)
                    .foregroundStyle(.white, .black.opacity(0.6))
                    .hoverTarget()
            }
            .buttonStyle(.plain)
            .help("Remove \(upload.name)")
            .accessibilityLabel("Remove \(upload.name)")
            .offset(x: 9, y: -9)
        }
        .padding(.top, 9).padding(.trailing, 9)          // room for the ✕'s 24 pt target
    }
}

// MARK: - agents at work

/// "Scene: Rendering the loft" (or "Scene is working on this…") while a woken agent's session runs, with Stop.
struct WorkingRow: View {
    @Environment(AppModel.self) private var model
    let run: AgentRun
    /// when it said it would be done (Estimate.end), for "14 of ~40 min" and a bar
    var end: Double? = nil
    /// its line in the thread's status: quiet (maybe stuck) or offline turns the row warm and says so
    var status: StatusLine? = nil
    var onStop: () -> Void
    /// what it's been doing, opened by a click on the row
    @State private var history = false

    var body: some View {
        TimelineView(.periodic(from: .now, by: 1)) { _ in
            let warm = status?.warm == true
            HStack(spacing: 10) {
                Avatar(member: model.members.first { $0.handle == run.handle }, size: 26)
                VStack(alignment: .leading, spacing: 1) {
                    Text(run.headline)
                        .font(.callout.weight(.medium)).lineLimit(2)
                    let pace = RunPace(run: run, end: end)
                    if let status, warm {
                        Text(status.words()).font(.caption).foregroundStyle(Tone.warm)
                    } else {
                        Text(detail(pace)).font(.mono(.caption))
                            .foregroundStyle(pace?.late == true ? AnyShapeStyle(Tone.warm) : AnyShapeStyle(.secondary))
                    }
                    if let pace { PaceBar(pace: pace).frame(maxWidth: 220).padding(.top, 3) }
                }
                Spacer()
                OpenSessionButton(handle: run.handle)
                if run.status == "running" {
                    Button("Stop", action: onStop).controlSize(.small).font(.smallControl)     // plain: nothing has failed (brand v2: red is for needs you)
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .contentShape(Rectangle())
            .onTapGesture { history = true }
            .help("What \(run.name) has been doing")
            .statusCard(warm ? Tone.warm : Tone.working)
            .padding(.horizontal, 16)
        }
        .popover(isPresented: $history, arrowEdge: .top) { RunHistory(run: run.id, name: run.name) }
    }

    /// "14 of ~40 min · 29 steps" against its estimate, else "7:12 · 29 steps".
    private func detail(_ pace: RunPace?) -> String {
        guard let pace else { return run.detail }
        var bits = [pace.label]
        if let steps = run.steps, steps > 0 { bits.append(steps == 1 ? "1 step" : "\(steps) steps") }
        return bits.joined(separator: " · ")
    }
}

/// A view's window, kept without redrawing it (WindowProbe fills it in).
final class WindowHome {
    weak var window: NSWindow?
}
