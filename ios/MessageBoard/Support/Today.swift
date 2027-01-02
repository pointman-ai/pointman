import SwiftUI

// Today (James, channel 649 [1987], [2039]; Pulse and Dawn, [1971]-[1983]): the first thing the apps
// show, a glance at how the board is doing. Three rings like Oura's (what needs you, agents at work,
// machines online), each opening what it counts; then what's waiting on you, answered here, your todos,
// and what got done today (✅ results, a line each). Replies and chatter stay in Inbox. A tab on the
// iPhone, the top of the sidebar on the iPad and the Mac. Shared with the Mac.
//
// Made of sections you choose and order (James, channel 7945; docs/dev/today.md): core sends its own as
// blocks, drawn here in Today's look by the blocks every pane uses (Today/TodayBlocks.swift), and an
// extension's as one of its panes. The page is kept on this device (Today/TodayStore.swift), so it draws
// at once and offline, and what you do on it shows at once and goes to core in order.

/// Where a ring takes you: the list it counts. `asked`: the Inbox's For you at Asked of you (MB-849).
enum TodayPlace {
    case needsYou, asked, machines
}

/// Today's words: what counts as a result, a post's first line as a headline, and the like.
enum TodayText {
    /// A result leads its first line with ✅, after any @mentions or bold: "✅ Fixed…", "@james ✅ the
    /// Mac's node…" and "**✅ Fixed:**" all count (only the first did before, MB-27).
    static func isResult(_ body: String) -> Bool {
        let first = body.split(separator: "\n", omittingEmptySubsequences: true).first.map(String.init) ?? ""
        let lead = first.replacingOccurrences(of: #"^(\s|\*|_|@[A-Za-z0-9_-]+[,:]?)*"#, with: "", options: .regularExpression)
        return lead.hasPrefix("✅")
    }

    /// A post's first line as a line of its own: no ✅, no @mentions or markdown.
    static func headline(_ body: String) -> String {
        let first = PostLinks.shorten(body.split(separator: "\n").first.map(String.init) ?? body)
        let plain = first.replacingOccurrences(of: #"\*\*|__|`|^#+\s*|✅\s*"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: #"@[A-Za-z0-9_-]+[\s,:]*"#, with: "", options: .regularExpression)
        var words = plain.trimmingCharacters(in: .whitespacesAndNewlines)
        while let c = words.first, ",:;.-–".contains(c) { words = String(words.dropFirst()).trimmingCharacters(in: .whitespaces) }
        if words.isEmpty { words = first }
        return words.count > 80 ? String(words.prefix(79)) + "…" : words
    }

    static func count(_ n: Int, _ noun: String) -> String { "\(n) \(noun)\(n == 1 ? "" : "s")" }

    /// The Needs you ring's line from its cards' badges ("Decision", "Stuck", "Offline"): "decision, stuck run",
    /// "2 decisions, 1 stuck run", or "nothing", as core words it (MB-849: requests and questions are Asked's ring).
    static func needsDetail(_ kinds: [String]) -> String {
        let decisions = kinds.filter { $0 == "Decision" }.count
        let counts = [(decisions, "decision"), (kinds.count - decisions, "stuck run")].filter { $0.0 > 0 }
        if counts.isEmpty { return "nothing" }
        if counts.count > 1 && counts.allSatisfy({ $0.0 == 1 }) { return counts.map(\.1).joined(separator: ", ") }
        return counts.map { count($0.0, $0.1) }.joined(separator: ", ")
    }

    /// Someone by handle, as the board knows them.
    @MainActor static func member(_ handle: String?, in model: AppModel?) -> Member? {
        guard let handle else { return nil }
        return model?.members.first { $0.handle == handle } ?? Directory.shared.member(handle)
    }

    /// Core's ISO 8601 times, with or without fractions of a second (Python's six digits too).
    static func date(_ s: String?) -> Date? {
        guard let s else { return nil }
        if let d = (try? Date(s, strategy: .iso8601)) ?? (try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(s)) { return d }
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: s) { return d }
        // more digits than the formatters take: down to milliseconds
        let cut = s.replacingOccurrences(of: #"(\.\d{3})\d+"#, with: "$1", options: .regularExpression)
        return cut == s ? nil : f.date(from: cut)
    }

    /// A swipe's picture by its id.
    static func symbol(_ action: String) -> String {
        switch action {
        case "done": "checkmark"
        case "snooze": "clock"
        case "delete": "trash"
        case "dismiss", "hide": "xmark"
        case "unpin": "pin.slash"
        default: "hand.tap"
        }
    }

    /// What a ring's link does, for VoiceOver.
    static func hint(_ url: URL) -> String {
        switch url.host {
        case "inbox": "Opens Inbox"
        case "asked": "Opens what's asked of you, in Inbox"
        case "working": "Shows who's working"
        case "machines": "Opens Machines"
        default: "Opens it"
        }
    }
}

/// One of Today's rings: a big number, a ring filled by how much, a name and a line. Sized from the
/// width it gets, up to its own (MB-192: three at a fixed 92 pt touched in the Mac's middle pane), its
/// line drawn inside that width so the gap between rings never closes. A `ring` block, anywhere.
struct TodayRing: View {
    let value: String
    var of: String? = nil
    let fill: Double
    let tone: Color
    let title: String
    let detail: String
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(spacing: Space.xs) {
            RingSquare(most: ringSize) {
                ZStack {
                    DotRing(fill: fill, tone: tone)           // 24 dots (brand v1, channel 7991 [8906])
                    (Text(value) + Text(of.map { "/\($0)" } ?? "").font(.title3).foregroundStyle(.secondary))
                        .font(.largeTitle.weight(.regular).monospacedDigit())
                        .minimumScaleFactor(0.5).lineLimit(1).padding(Space.m + Self.line / 2)
                }
            }
            // the name on one line, a little smaller where a ring's cell is narrow (the Mac's middle column beside the
            // sidebar): wrapped, "Agents / at work" sat a line lower than its neighbours. Its line keeps its words, on two
            // lines if it must. Only the width shrinks them: offered just their own height in a stack, the names and
            // lines shrank too (a long Today at the largest text, drawn at its size, came out 19.5 pt short)
            VStack(spacing: 2) {
                Text(title).font(.subheadline.weight(.semibold)).multilineTextAlignment(.center)
                    .lineLimit(typeSize.isAccessibilitySize ? nil : 1).minimumScaleFactor(0.75)
                if !detail.isEmpty {
                    Text(detail).font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        .minimumScaleFactor(0.85)
                }
            }
            .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(title): \(value)\(of.map { " of \($0)" } ?? "")\(detail.isEmpty ? "" : ", \(detail)")")
    }

    /// the ring's own width, around the number: its dots and the head's glow
    static let line: CGFloat = 7
    /// across the ring's outer edge at most: 99 pt, as the stroked ring was on the iPhone
    private var ringSize: CGFloat { (typeSize.isAccessibilitySize ? 120 : 92) + Self.line }
}

/// A ring's square: as wide as its cell allows, up to `most`, and as tall as it is wide whatever height
/// it's offered. (With `.aspectRatio(1, contentMode: .fit)` the ring shrank when offered less height, so
/// the stack treated the row as one to squeeze, and the card under it lost its second line.)
private struct RingSquare: Layout {
    let most: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let side = min(proposal.width ?? most, most)
        return CGSize(width: side, height: side)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for view in subviews {
            view.place(at: CGPoint(x: bounds.midX, y: bounds.midY), anchor: .center,
                       proposal: ProposedViewSize(width: bounds.width, height: bounds.height))
        }
    }
}

struct TodayView: View {
    @Environment(AppModel.self) private var model
    /// the app's own way to open a link (a web page as app.links.open says), for what isn't Today's
    @Environment(\.openURL) private var openElsewhere
    /// opens a channel or a post where this Today lives (a tab's stack, a column, the Mac's window)
    let open: (Route) -> Void
    /// shows the list a ring counts (Inbox, Machines) where this Today lives
    let go: (TodayPlace) -> Void
    @State private var showWorking = false
    @State private var working: [AgentRun] = []
    /// an extension's section opened whole
    @State private var opened: TodaySection?
    /// your todos' history (Today/TodoHistory.swift); what Today shows is your config's (app.today.sections; James, [8110])
    @State private var history = false
    /// moves to put the typing in the todos' add field (New Todo), once they're drawn
    @State private var addTodo = 0
    @State private var addPending = false

    private var store: TodayStore { model.todayStore }
    private var order: [String] { (model.config ?? AppConfig()).todaySections }

    var body: some View {
        ScrollViewReader { proxy in ScrollView {
            // offline, its zeros would read as a quiet day (channel 1018); in the page, not over it,
            // which would hide the big title
            if let error = model.boardError {
                StaleBanner(failure: error) { await model.refreshBoard(); await store.load(model) }
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .padding(.horizontal, Space.l).padding(.top, Space.s)
            }
            // one of your devices waiting to be let in, with Let in right here (N3)
            DeviceWaitingCards()
                .padding(.horizontal, Space.l).padding(.top, Space.s)
                .frame(maxWidth: 640, alignment: .leading)
                .frame(maxWidth: .infinity)
            // a command on one of your machines asking to act as you, with Approve right here
            ApprovalCards()
                .padding(.horizontal, Space.l).padding(.top, Space.s)
                .frame(maxWidth: 640, alignment: .leading)
                .frame(maxWidth: .infinity)
            TodayContent(page: store.shown ?? .waiting, order: order, loaded: store.loaded, refusal: store.refusal,
                         send: { section, input in store.send(section, input, model) },
                         openPane: { opened = $0 })
                .environment(\.checklistAdd, addTodo)
        }
        // New Todo: the add field into view, which its focus alone didn't do (below the fold, what you typed was out of
        // sight; macaudit, channel 9175)
        .onChange(of: addTodo) { _, _ in withAnimation(.snappy(duration: 0.2)) { proxy.scrollTo(TodayContent.anchor("todos"), anchor: .bottom) } }
        }
        .background { TodayBackdrop() }             // a background image, if the theme has one (Backdrops.swift)
        .lookSky()
        .navigationTitle("Today")
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button { history = true } label: { Image(systemName: "clock.arrow.circlepath") }
                    .accessibilityLabel("Todo History")
                    .accessibilityIdentifier("today-history")
            }
            if !model.columns { ToolbarItem(placement: .topBarTrailing) { SettingsButton() } }   // the iPad's sidebar has it
        }
        // Today's own places; a channel, post or task opens where this Today lives; the rest as the app opens links
        .environment(\.openURL, OpenURLAction { url in
            follow(url)
            return .handled
        })
        .modifier(ReadsToday())
        .onChange(of: order) { _, now in store.follow(order: now, model) }
        // the Mac's Today menu and its keys (MacActions): New Todo, Edit Today, Todo History
        .onChange(of: store.asked, initial: true) { _, ask in
            guard let ask else { return }
            store.asked = nil
            switch ask {
            case .addTodo:
                addPending = true
                focusAdd()
            case .history: history = true
            }
        }
        .onChange(of: todosDrawn) { _, _ in focusAdd() }
        .sheet(isPresented: $history) { TodoHistoryView() }
        .sheet(isPresented: $showWorking) {
            WorkingNowSheet(runs: working) { route in
                showWorking = false
                open(route)
            }
        }
        .sheet(item: $opened) { section in TodayPaneSheet(section: section) }
    }

    private var todosDrawn: Bool { order.contains("todos") && store.shown?.sections.contains { $0.id == "todos" } == true }

    /// New Todo, once the todos are on the page (Today may have just come to the front, its page still on its way).
    private func focusAdd() {
        guard addPending, todosDrawn else { return }
        addPending = false
        Task {
            try? await Task.sleep(for: .milliseconds(50))         // the checklist is drawn by then, and takes it
            addTodo += 1
        }
    }

    /// A link from Today: Inbox, who's working and Machines are Today's to show; a channel, post or task
    /// opens where Today lives; anything else as the app opens links. Only a post asks core something:
    /// which channel it's in.
    private func follow(_ url: URL) {
        guard AppModel.schemes.contains(url.scheme ?? "") else { return openElsewhere(url) }
        switch url.host {
        case "inbox": go(.needsYou)
        case "asked": go(.asked)                    // Asked of you, at the Inbox's top (MB-849)
        case "machines": go(.machines)
        case "working": showWorkingNow()
        default:
            guard let route = AppModel.route(for: url) else { return openElsewhere(url) }
            if case .post(let id) = route {                                 // a post: its channel, never its number
                Task { if let jump = await model.place(of: id) { open(.channel(jump.channel, focus: jump.post)) } }
            } else if case .thread(let channel, let root, let focus) = route {  // a thread's: its channel, its thread on it
                model.show(PostJump(channel: channel, post: focus ?? root, root: root), in: .today)
            } else {
                open(route)
            }
        }
    }

    /// Who's working now: one run per agent, newest first, from the runs the events brought, then core's.
    private func showWorkingNow() {
        working = WorkingNowSheet.oneEach(model.liveRunsAll.filter(\.isActive))
        showWorking = true
        Task { if let runs = try? await model.api?.activeRuns() { working = WorkingNowSheet.oneEach(runs) } }
    }
}

/// Today's page kept read while a view of it is on screen: at once from this device, then from core; again on a pull,
/// once back online and when a new day starts.
private struct ReadsToday: ViewModifier {
    @Environment(AppModel.self) private var model
    /// the day shown (its midnight): a new day reads it whole
    @State private var day = Calendar.current.startOfDay(for: .now).timeIntervalSince1970

    private var store: TodayStore { model.todayStore }

    func body(content: Content) -> some View {
        content
            .refreshable { await store.load(model) }
            .onAppear {
                store.showKept(model)
                store.appeared(model)
            }
            .onDisappear { store.disappeared() }
            .task { await store.load(model) }
            .task(id: day) {
                let next = Calendar.current.date(byAdding: .day, value: 1, to: Date(timeIntervalSince1970: day)) ?? .now
                try? await Task.sleep(for: .seconds(max(1, next.timeIntervalSinceNow + 1)))
                guard !Task.isCancelled else { return }
                day = Calendar.current.startOfDay(for: .now).timeIntervalSince1970
                await store.load(model)
            }
            .onChange(of: model.gaps) { _, _ in Task { await store.load(model) } }
    }
}

/// Your todos alone in a pane (MB-1252; James: "another pane that shows solely my TODOs"): Today's own, from the same
/// page (TodayStore), so what's done in one shows in the other.
struct TodosPane: View {
    @Environment(AppModel.self) private var model

    private var store: TodayStore { model.todayStore }

    var body: some View {
        ScrollView {
            if let error = model.boardError {
                StaleBanner(failure: error) { await model.refreshBoard(); await store.load(model) }
                    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                    .padding(.horizontal, Space.l).padding(.top, Space.s)
            }
            TodosContent(page: store.shown, loaded: store.loaded, offline: model.boardError != nil, refusal: store.refusal,
                         send: { store.send("todos", $0, model) })
        }
        .background { TodayBackdrop() }
        .lookSky()
        .modifier(ReadsToday())
    }
}

/// The Todos pane without its scrolling (so renders can draw it).
struct TodosContent: View {
    let page: TodayPage?
    let loaded: Bool
    var offline = false
    var refusal: TodayRefusal? = nil
    var send: (PaneInput) -> Void = { _ in }

    /// What it says under the list, or in its place; nil with todos to show.
    static func words(_ blocks: [PaneBlock]?, loaded: Bool, offline: Bool) -> String? {
        guard let blocks else { return loaded ? "Todos are turned off in Today. Turn them on in Settings › General › Today's sections." : offline ? nil : "Reading your todos…" }
        return TodayContent.isEmpty(blocks) ? "Nothing to do. Add a todo and it shows in Today too." : nil
    }

    var body: some View {
        let todos = page.flatMap { TodayContent.decoded($0, order: ["todos"]).first }
        VStack(alignment: .leading, spacing: Space.l) {
            ForEach(todos?.blocks ?? []) { PaneBlockView(block: $0) }
                .environment(\.paneSend, send)
                .environment(\.paneRefused, refusal.flatMap { $0.section == "todos" ? PaneRefusal(block: $0.block, reason: $0.reason, n: $0.n) : nil })
            if let words = Self.words(todos?.blocks, loaded: loaded, offline: offline) {
                Text(words).font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
        .frame(maxWidth: 640, alignment: .leading)
        .frame(maxWidth: .infinity)
        .accessibilityIdentifier("todos-pane")
    }
}

extension TodayPage {
    /// Today before anything's known (no page kept, core not answered): the rings at nought, as it's always
    /// looked while loading.
    static var waiting: TodayPage {
        let ring = { (id: String, tone: String, title: String, detail: String, link: String) -> JSONValue in
            .object(["id": .string(id), "type": .string("ring"), "value": .number(0), "fill": .number(0), "tone": .string(tone),
                     "title": .string(title), "detail": .string(detail), "link": .string(link)])
        }
        let rings = JSONValue.array([.object(["id": .string("rings"), "type": .string("stack"), "axis": .string("h"), "children": .array([
            ring("ring.needs_you", "bad", "Needs you", "nothing", "messageboard://inbox"),
            ring("ring.asked", "warn", "Asked", "nothing", "messageboard://asked"),
            ring("ring.working", "info", "Agents", "none right now", "messageboard://working"),
            ring("ring.nodes", "good", "Nodes", "none yet", "messageboard://machines")])])])
        return TodayPage(day: TodayDay.name(.now), version: 0, sections: [TodaySection(id: "rings", title: nil, blocks: rings)])
    }
}

/// Today's page, without its scrolling (so renders can draw it): the date, then each section in your
/// order, in Today's column.
struct TodayContent: View {
    /// the sections as decoded, in your order, each drawn only when it has something to show
    private let sections: [(section: TodaySection, blocks: [PaneBlock], problems: [String])]
    private let loaded: Bool
    private let quiet: Bool
    var refusal: TodayRefusal? = nil
    /// what's done on one of core's sections, by its id
    var send: (String, PaneInput) -> Void = { _, _ in }
    /// an extension's section's Open
    var openPane: (TodaySection) -> Void = { _ in }

    init(page: TodayPage, order: [String], loaded: Bool, refusal: TodayRefusal? = nil,
         send: @escaping (String, PaneInput) -> Void = { _, _ in }, openPane: @escaping (TodaySection) -> Void = { _ in }) {
        let decoded = Self.decoded(page, order: order)
        sections = decoded.filter(Self.drawn)
        self.loaded = loaded
        // "Nothing's waiting on you." when every one of core's sections (bar the rings) has nothing in it
        quiet = decoded.filter { $0.section.isCore && $0.section.id != "rings" }.allSatisfy { TodayContent.isEmpty($0.blocks) }
        self.refusal = refusal
        self.send = send
        self.openPane = openPane
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Space.xl) {
            Text(Date.now.formatted(.dateTime.weekday(.wide).day().month(.wide)).uppercased())
                .typeStyle(.label).foregroundStyle(.secondary)
            ForEach(sections, id: \.section.id) { s in
                if s.section.isCore {
                    TodaySectionView(section: s.section, blocks: s.blocks, problems: s.problems)
                        .id(Self.anchor(s.section.id))
                        .environment(\.paneSend, { send(s.section.id, $0) })
                        .environment(\.paneRefused, refusal.flatMap { r in
                            r.section == s.section.id ? PaneRefusal(block: r.block, reason: r.reason, n: r.n) : nil
                        })
                } else if let pane = s.section.pane {
                    TodayPaneSection(section: s.section, pane: pane) { openPane(s.section) }
                }
            }
            if loaded && quiet {
                Text("Nothing's waiting on you.").font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, Space.l).padding(.vertical, Space.m)
        .frame(maxWidth: 640, alignment: .leading)
        .frame(maxWidth: .infinity)
    }

    /// A core section's place on the page, to scroll to.
    static func anchor(_ section: String) -> String { "today-section-\(section)" }

    /// The page's sections in your order, their blocks decoded (one core no longer has isn't there).
    static func decoded(_ page: TodayPage, order: [String]) -> [(section: TodaySection, blocks: [PaneBlock], problems: [String])] {
        order.compactMap { id in page.sections.first { $0.id == id } }.map { s in
            let d: (blocks: [PaneBlock], problems: [String]) = s.blocks.map(PaneBlocks.decode) ?? ([], [])
            return (section: s, blocks: d.blocks, problems: d.problems)
        }
    }

    /// Drawn: an extension's always (its pane says what it has); core's when it has something, or a field
    /// to add one (the todos, before you've any).
    static func drawn(_ s: (section: TodaySection, blocks: [PaneBlock], problems: [String])) -> Bool {
        !s.section.isCore || !isEmpty(s.blocks) || s.blocks.contains { $0.isChecklist }
    }

    /// Nothing to show: no blocks, `empty` ones only, or lists and checklists with no rows.
    static func isEmpty(_ blocks: [PaneBlock]) -> Bool {
        blocks.allSatisfy { b in
            switch b.kind {
            case .empty: true
            case .list(let items, _, _, _, _, _): items.isEmpty
            case .checklist(let c): c.items.isEmpty
            default: false
            }
        }
    }
}

private extension PaneBlock {
    var isChecklist: Bool { if case .checklist = kind { true } else { false } }
}

/// One of core's sections: its title as Today's headline (with the count beside it for a list that shows
/// the first few, as Done today has), then its blocks.
struct TodaySectionView: View {
    let section: TodaySection
    let blocks: [PaneBlock]
    var problems: [String] = []

    var body: some View {
        let list = blocks.count == 1 ? blocks.first.flatMap { b -> (count: Int, limit: Int?, style: PaneBlock.ListStyle)? in
            if case .list(let items, _, _, let limit, let style, _) = b.kind { return (items.count, limit, style) }
            return nil
        } : nil
        // Waiting on you's cards sit Space.m apart, Done today's lines Space.s, each below its headline the same
        VStack(alignment: .leading, spacing: list?.style == .lines ? Space.s : Space.m) {
            if let title = section.title {
                if let list, list.limit != nil {
                    HStack {
                        Text(title).typeStyle(.label)     // NEEDS YOU, AGENTS, MACHINES
                        Spacer()
                        Text("\(list.count)").font(.subheadline.monospacedDigit()).foregroundStyle(.secondary)
                    }
                } else {
                    Text(title).typeStyle(.label)
                }
            }
            ForEach(blocks) { PaneBlockView(block: $0) }
            if !problems.isEmpty { PaneProblems(problems: problems) }
        }
        .accessibilityIdentifier("today-\(section.id)")
    }
}

/// An extension's section: its title, then its pane short (at most a screen of it), and Open for all of it.
struct TodayPaneSection: View {
    @Environment(AppModel.self) private var model
    let section: TodaySection
    let pane: TodayPane
    let open: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Space.m) {
            HStack {
                RefLink(RefTarget.ext(pane.ext).url) { Text(section.title ?? pane.ext).font(.headline) }   // its extension (MB-660)
                Spacer()
                Button("Open", action: open)
                    .font(.subheadline.weight(.semibold)).foregroundStyle(Tone.new)
                    .accessibilityIdentifier("today-open-\(section.id)")
            }
            ExtensionPane(slot: model.todayStore.slot(section.id), request: pane.request, isGone: { false })
                .environment(\.paneScrolls, false)
                .frame(maxHeight: Self.most, alignment: .top)
                .clipped()
        }
        .accessibilityIdentifier("today-\(section.id)")
    }

    /// A pane in Today shows at most this much; Open shows the rest.
    static let most: CGFloat = 420
}

/// An extension's section opened whole: its pane, scrolling, with Done.
struct TodayPaneSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let section: TodaySection

    var body: some View {
        NavigationStack {
            Group {
                if let pane = section.pane {
                    ExtensionPane(slot: model.todayStore.slot(section.id), request: pane.request, isGone: { false })
                }
            }
            .navigationTitle(section.title ?? section.pane?.ext ?? "")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if let ext = section.pane?.ext {           // the extension it's from, beside its title (MB-660)
                    ToolbarItem(placement: .navigation) {
                        RefLink(RefTarget.ext(ext).url) { Image(systemName: "puzzlepiece.extension") }
                            .accessibilityLabel("Open the \(ext) extension")
                    }
                }
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
            .environment(\.closeCardSheet) { dismiss() }      // what it opens isn't behind it
        }
    }
}

/// A card swiped left for what it offers first (Done's green tick), as the Needs you list's rows are (James,
/// 649 [6608]): Today's cards sit in a scroll view, not a list, so it's drawn here. Sideways drags only,
/// beside the page's scrolling; its colour and picture show behind as it goes. Past `goes`, it slides off
/// and it's done; short of it, it springs back.
struct SwipeToDone: ViewModifier {
    var on = true
    var tint: Color = Tone.done
    var symbol = "checkmark"
    let done: () -> Void
    @State private var dx: CGFloat = 0
    @State private var sideways: Bool?
    @State private var width: CGFloat = 1

    /// Swiped far enough (`moved` and where it was headed, `flung`, both left as negative): two fifths of the
    /// card, or a flick headed past four fifths.
    static func goes(moved: CGFloat, flung: CGFloat, width: CGFloat) -> Bool {
        -moved > width * 0.4 || (-flung > width * 0.8 && -moved > 24)
    }

    func body(content: Content) -> some View {
        content
            .offset(x: dx)
            .background(alignment: .trailing) {
                if dx < 0 {
                    RoundedRectangle(cornerRadius: Radius.card).fill(tint)
                        .overlay(alignment: .trailing) {
                            Image(systemName: symbol).font(.title3.weight(.semibold)).foregroundStyle(.white)
                                .padding(.trailing, Space.l)
                        }
                        .accessibilityHidden(true)
                }
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = max(1, $0) }
            // UIKit's pan, sideways only: a SwiftUI DragGesture here, even a simultaneous one, kept the page from
            // scrolling under a finger on the card (James, 649 [15613])
            .gesture(SidewaysPan(on: on) { e in
                switch e.state {
                case .began, .changed: dx = min(0, e.across)
                case .ended: letGo(moved: e.across, flung: e.across + SidewaysDrag.glide(e.velocity))
                default: withAnimation(.snappy(duration: 0.25)) { dx = 0 }
                }
            })
    }

    /// Let go `moved` across, headed for `flung`: past `goes` it slides off and it's done, else it springs back.
    private func letGo(moved: CGFloat, flung: CGFloat) {
        if Self.goes(moved: moved, flung: flung, width: width) {
            withAnimation(.easeOut(duration: 0.18)) { dx = -width - 40 }
            Task {
                try? await Task.sleep(for: .milliseconds(180))
                done()
                dx = 0
            }
        } else {
            withAnimation(.snappy(duration: 0.25)) { dx = 0 }
        }
    }
}

/// SwipeToDone's drag, on both: which way it goes and how far a fling carries it.
enum SidewaysDrag {
    /// Decided once a drag is 10 points long (nil before): sideways when it's half again as far across as up or down.
    static func sideways(dx: CGFloat, dy: CGFloat) -> Bool? {
        guard hypot(dx, dy) >= 10 else { return nil }
        return abs(dx) > abs(dy) * 1.5
    }

    /// How much further a fling at `velocity` (points a second) carries past where it's let go, slowing as a scroll
    /// view does (UIKit's normal rate, 0.998 a millisecond): what SwiftUI's predicted end adds.
    static func glide(_ velocity: CGFloat) -> CGFloat {
        let rate: CGFloat = 0.998
        return velocity / 1000 * rate / (1 - rate)
    }
}

/// UIKit's pan on a card in a scroll view, sideways only: it fails as soon as a drag heads up or down, so the
/// page's own pan has every vertical drag, wherever it starts; a sideways one runs beside the page's, as the
/// SwiftUI drag did.
struct SidewaysPan: UIGestureRecognizerRepresentable {
    struct Event {
        var state: UIGestureRecognizer.State
        /// across since the touch came down, and how fast (points a second), leftwards negative
        var across: CGFloat
        var velocity: CGFloat
    }

    let on: Bool
    let changed: (Event) -> Void

    /// The recognizer decides for itself, not through a delegate: SwiftUI keeps the delegate for its own.
    final class Recognizer: UIPanGestureRecognizer {
        var on = true
        private(set) var start: CGPoint?

        override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
            guard on else {
                state = .failed                              // at once, so nothing waits on it
                return
            }
            if start == nil { start = touches.first?.location(in: view) }
            super.touchesBegan(touches, with: event)
        }

        override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
            if state == .possible, let start, let at = touches.first?.location(in: view) {
                switch SidewaysDrag.sideways(dx: at.x - start.x, dy: at.y - start.y) {
                case nil: return                             // too short to tell: not begun yet
                case false?:
                    state = .failed                          // up or down: the page's
                    return
                case true?: break
                }
            }
            super.touchesMoved(touches, with: event)
        }

        override func reset() {
            super.reset()
            start = nil
        }

        /// A sideways drag goes on beside the page's own pan, as the SwiftUI drag did: neither stops the other.
        override func canPrevent(_ other: UIGestureRecognizer) -> Bool {
            other.view is UIScrollView ? false : super.canPrevent(other)
        }

        override func canBePrevented(by other: UIGestureRecognizer) -> Bool {
            other.view is UIScrollView ? false : super.canBePrevented(by: other)
        }
    }

    func makeUIGestureRecognizer(context: Context) -> Recognizer {
        let recognizer = Recognizer()
        recognizer.maximumNumberOfTouches = 1
        recognizer.on = on
        return recognizer
    }

    func updateUIGestureRecognizer(_ recognizer: Recognizer, context: Context) {
        recognizer.on = on
    }

    func handleUIGestureRecognizerAction(_ recognizer: Recognizer, context: Context) {
        let at = recognizer.location(in: recognizer.view)
        changed(Event(state: recognizer.state, across: recognizer.start.map { at.x - $0.x } ?? 0,
                      velocity: recognizer.velocity(in: recognizer.view).x))
    }
}

/// One result done today, on one line: the agent's face, what it did, and when. A `lines` list's item.
struct TodayDoneRow: View {
    let face: Member?
    let title: String
    let at: Date?

    var body: some View {
        HStack(spacing: Space.m) {
            if let face {                       // the agent's profile, a tap of its own inside the line's (MB-660)
                RefLink(Ref.member(face.handle)) { Avatar(member: face, size: 28) }
            } else {
                Avatar(member: face, size: 28)
            }
            Text(title).font(.subheadline).lineLimit(1)
            Spacer(minLength: Space.s)
            if let at {
                Text(at.formatted(date: .omitted, time: .shortened))
                    .font(.mono(.caption)).foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// A task closed today, on one line: a green tick, its ref and title, who owned it, and when. A `lines`
/// list's item with an icon.
struct TodayClosedRow: View {
    @Environment(\.openURL) private var openURL
    let icon: String
    let tone: Color
    let title: String
    /// who owned it, by handle
    let owner: String?
    let at: Date?

    var body: some View {
        HStack(spacing: Space.m) {
            Image(systemName: icon).font(.system(size: 22)).foregroundStyle(tone)
                .frame(width: 28, height: 28)
            Text(title).font(.subheadline).lineLimit(1)
            Spacer(minLength: Space.s)
            if let owner {                                  // opens their profile (MB-610)
                RefLink(Ref.member(owner)) { HandleAvatar(handle: owner, size: 20) }
            }
            if let at {
                Text(at.formatted(date: .omitted, time: .shortened))
                    .font(.mono(.caption)).foregroundStyle(.secondary)
            }
        }
        .padding(.vertical, Space.xs)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Closed \(title)")
        .accessibilityActions {
            if let owner { Button("Open \(owner)'s profile") { openURL(Ref.member(owner)) } }
        }
    }
}

/// Who's working now (the Agents at work ring): each agent with what it's doing and for how long,
/// opening the channel it's working in, at the post that started it; one working in no channel, its profile (MB-610).
struct WorkingNowSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let runs: [AgentRun]
    let open: (Route) -> Void

    /// What a row opens: the channel the run is in, at the post that started it, else the agent's profile.
    static func route(_ run: AgentRun) -> Route {
        run.channelId.map { .channel($0, focus: run.triggerMessageId) } ?? .profile(run.handle.lowercased())
    }

    /// What a row names, for its menu and the selection's references (MB-660): the agent, its run, its channel.
    static func refs(_ run: AgentRun) -> [RefTarget] {
        [.member(run.handle, name: run.name), .run(run.id)] + (run.channelId.map { [.channel($0, title: nil)] } ?? [])
    }

    /// One run per agent at work, newest first.
    static func oneEach(_ runs: [AgentRun]) -> [AgentRun] {
        var seen = Set<String>()
        return runs.sorted { $0.startedAt > $1.startedAt }.filter { seen.insert($0.handle).inserted }
    }

    var body: some View {
        NavigationStack {
            List {
                if runs.isEmpty {
                    Text("No one's working right now.").foregroundStyle(.secondary)
                }
                ForEach(runs) { run in
                    Button {
                        open(Self.route(run))
                    } label: {
                        HStack(spacing: Space.m) {
                            // the agent, its face and name each opening its profile (MB-660); the row, its channel
                            RefLink(Ref.member(run.handle)) { Avatar(member: model.members.first { $0.handle == run.handle }, size: 34) }
                            VStack(alignment: .leading, spacing: 2) {
                                RefLink(Ref.member(run.handle)) { Text(run.name).font(.body.weight(.semibold)).lineLimit(1) }
                                Text(run.headline).font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
                            }
                            Spacer(minLength: Space.s)
                            RefLink(RefTarget.run(run.id).url) {      // how long and how far: the run itself
                                Text(run.detail).font(.mono(.caption)).foregroundStyle(.secondary)
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .contextMenu { RefMenuItems(Self.refs(run)) }
                }
            }
            .environment(\.closeCardSheet) { dismiss() }      // what a link opens isn't behind the sheet
            .navigationTitle("Agents at work")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }
}

extension AppModel {
    /// A ring's list: Needs you or Machines, as a tile on the iPad (James, channel 5179 [12954]); on the iPhone its tab, or
    /// its page on Home or You (showList; MB-972). In the iPad's narrow window its tab as the sidebar has it (the Inbox, with
    /// Needs you on its top, when only that's one of yours), or its sheet. Asked: the Inbox, at Asked of you (MB-849).
    func go(to place: TodayPlace) {
        if place == .asked { showAsked = true }
        let tab: Tab = switch place {
        case .machines: .mac
        case .asked: .inbox
        case .needsYou: .needsYou
        }
        if columns {
            openTile?(tab)
            return
        }
        guard UIDevice.current.userInterfaceIdiom == .pad else { return showList(tab) }
        let layout = sidebarLayout
        showList(tab == .needsYou && !layout.shows(.needsYou) && layout.shows(.inbox) ? .inbox : tab)
    }
}
