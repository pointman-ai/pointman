import SwiftUI

// Everything the apps show that stands for something on the board opens it (MB-610; James, channel 2141
// [18715]: "every reference item (in general everywhere) should be clickable to open that referenced
// object", and [18717]). `Ref` gives each kind its pointman:// link, the ones AppModel.route(for:) reads,
// and RefLink opens one as the app opens any link: through openURL, so a task, a person, a post, a
// channel or a file goes where a post's link to it goes, on every device. Shared with the Mac.
//
// MB-660 (James, channel 22216 [22626]: "every place in the ui that references an object, including in chat messages,
// should be clickable to go to that thing"): every kind a person can open has one address (channel 22629 [22754]), a
// RefChip draws one with its state (a glyph, its label, a word, a tint), and a RefTarget is one in a row's menu or in
// the selection's ⌥⌘L (refTargets, RefSelection.swift). AppModel.look(…) says what each is now, from what the app holds.

/// The board's links to its objects, as AppModel.route(for:) reads them.
enum Ref {
    /// pointman://item/MB-123: a task. It opens when it's done or gone too, and the task says so.
    static func item(_ ref: String) -> URL { link("item", ref) }

    /// pointman://member/shipwright: someone's profile, by handle ("@shipwright" works too).
    static func member(_ handle: String) -> URL {
        link("member", (handle.hasPrefix("@") ? String(handle.dropFirst()) : handle).lowercased())
    }

    /// pointman://channel/40?post=1170: a post, in its channel.
    static func post(_ id: Int, channel: Int) -> URL { link("channel", String(channel), post: id) }

    /// pointman://message/1170: a post by its number alone, as a [1170] in a post's text links it; core says where it is.
    static func message(_ id: Int) -> URL { link("message", String(id)) }

    /// pointman://channel/40?thread=1170: a post's thread, in its channel; &post=1180 at a reply there.
    static func thread(_ root: Int, channel: Int, post: Int? = nil) -> URL {
        link("channel", String(channel), query: [URLQueryItem(name: "thread", value: String(root))]
             + (post.map { [URLQueryItem(name: "post", value: String($0))] } ?? []))
    }

    /// pointman://channel/40
    static func channel(_ id: Int) -> URL { link("channel", String(id)) }

    /// pointman://asset/12: a file, at its latest version.
    static func asset(_ id: Int) -> URL { link("asset", String(id)) }

    /// pointman://project/MB: a project's board, by its key; ?milestone=milestone_3, ?sprint=sprint_2 or ?label=NAME,
    /// its board filtered to them (ProjectFilter).
    static func project(_ key: String, milestone: String? = nil, sprint: String? = nil, label: String? = nil) -> URL {
        link("project", key, query: ProjectFilter(milestone: milestone, sprint: sprint, label: label).query)
    }

    /// pointman://machine/mac-m4: a machine and its node, by the machine's name (`node/NAME` went, with no alias).
    static func machine(_ name: String) -> URL { link("machine", name) }

    /// pointman://run/run_5611: an agent's run (never run/5611).
    static func run(_ id: String) -> URL { link("run", prefixed("run", id)) }

    /// pointman://extension/youtube: an extension, by its bare id (ExtensionId; no publisher).
    static func ext(_ id: String) -> URL { link("extension", id) }

    /// pointman://pane/pane_7: an open panel on a device.
    static func pane(_ id: String) -> URL { link("pane", prefixed("pane", id)) }

    /// pointman://workflow/flow_12, a run of it with ?run=flowrun_3 (WorkflowRefs, MB-657).
    static func workflow(_ id: String, run: Int? = nil) -> URL { WorkflowRefs.url(id, run: run) }

    /// pointman://call/call_5
    static func call(_ id: String) -> URL { link("call", prefixed("call", id)) }

    /// pointman://job/job_9
    static func job(_ id: String) -> URL { link("job", prefixed("job", id)) }

    /// pointman://approval/apr_4
    static func approval(_ id: String) -> URL { link("approval", prefixed("apr", id)) }

    /// pointman://needs/workflows/canary/draft: a Needs you record, by its path (its "/"s kept).
    static func needs(_ path: String) -> URL {
        var c = URLComponents()
        c.scheme = "pointman"
        c.host = "needs"
        c.percentEncodedPath = "/" + path.split(separator: "/").map { $0.addingPercentEncoding(withAllowedCharacters: segment) ?? String($0) }
            .joined(separator: "/")
        return c.url ?? URL(string: "pointman://needs")!
    }

    /// pointman://terminal/term_42
    static func terminal(_ id: String) -> URL { link("terminal", prefixed("term", id)) }

    /// pointman://secret/github-token: a vault secret by its name (SecretName; posts' pointers have it so), never a value.
    static func secret(_ name: String) -> URL { link("secret", name) }

    /// an id as its kind writes it: a bare number gets the kind's prefix (`5611` -> `run_5611`), anything else as it is
    private static func prefixed(_ prefix: String, _ id: String) -> String {
        !id.isEmpty && id.allSatisfy(\.isNumber) ? "\(prefix)_\(id)" : id
    }

    /// one path segment's characters: a space or a "/" in an id is escaped, so it stays one segment
    private static let segment = CharacterSet.urlPathAllowed.subtracting(CharacterSet(charactersIn: "/"))

    private static func link(_ kind: String, _ id: String, post: Int? = nil, query: [URLQueryItem] = []) -> URL {
        var c = URLComponents()
        c.scheme = "pointman"
        c.host = kind
        c.percentEncodedPath = "/" + (id.addingPercentEncoding(withAllowedCharacters: segment) ?? id)
        let items = (post.map { [URLQueryItem(name: "post", value: String($0))] } ?? []) + query
        if !items.isEmpty { c.queryItems = items }
        return c.url ?? URL(string: "pointman://\(kind)")!
    }
}

/// A reference that opens its object: a plain button around its label, which opens the link as the app
/// opens a post's links (openURL), says it's a link to VoiceOver, and shows the pointing hand on the Mac.
struct RefLink<Label: View>: View {
    @Environment(\.openURL) private var openURL
    /// in a card's sheet on iOS (CardSheet): it goes first, so what's opened isn't behind it
    @Environment(\.closeCardSheet) private var closeCardSheet
    let url: URL
    let label: Label

    init(_ url: URL, @ViewBuilder label: () -> Label) {
        self.url = url
        self.label = label()
    }

    var body: some View {
        Button {
            closeCardSheet?()
            openURL(url)
        } label: { label }
            .buttonStyle(.plain)
            .accessibilityAddTraits(.isLink)
            .clickable()
    }
}

extension RefLink where Label == Text {
    /// A reference as text ("MB-576", "@shipwright"), tinted as a post's links are: the theme's accent.
    init(_ title: some StringProtocol, _ url: URL) {
        self.init(url) { Text(title).foregroundColor(Tone.new) }
    }
}

/// Words as a post's are drawn, on both apps: its refs, @names, posts and links each a link (MB-660), for a card's or a
/// block's words that were plain text. The iPhone and iPad keep each made once (TextMemo).
enum RefText {
    @MainActor static func attributed(_ text: String) -> AttributedString {
        #if os(iOS)
        TextMemo.attributed(text)
        #else
        MessageText.attributed(text)
        #endif
    }
}

extension View {
    /// A row's words, when the row itself opens what they're about: their links are drawn, and a tap on one is the row's (a link
    /// took it, and opened a profile or a web page). What they name is in the row's menu. A clear shape takes the words' taps in
    /// their place: with nothing there, the author's name or face beside them did.
    func linksUntapped() -> some View {
        allowsHitTesting(false).background { Color.clear.contentShape(Rectangle()) }
    }
}

/// Names in a card's line that open what they name (MB-660), as PeopleLinks does for people: each the first time it's
/// there, after the one before it; a name with no link stays words.
enum RefLinks {
    static func linked(_ text: String, _ names: [(name: String, url: URL?)]) -> AttributedString {
        var out = AttributedString(text)
        var from = out.startIndex
        for (name, url) in names where !name.isEmpty {
            guard let r = out[from...].range(of: name) else { continue }
            if let url { out[r].link = url }
            from = r.upperBound
        }
        return out
    }

    /// Words that open `url`, to join with others in one Text ("Set up " + "@agent" + " on " + "mac-m4").
    static func words(_ words: String, _ url: URL?) -> AttributedString {
        var out = AttributedString(words)
        out.link = url
        return out
    }
}

// MARK: kinds and what each is now (MB-660)

/// Each kind of thing a person can open, as its link names it (channel 22629 [22754]).
enum RefKind: String, CaseIterable, Hashable, Sendable {
    case task, member, channel, thread, post, file, project, machine, run
    case ext = "extension"
    case pane, workflow
    case workflowRun = "workflow run"
    case call, job, approval, needs, terminal, secret

    /// The kind a board link opens; nil for any other link.
    init?(_ url: URL) {
        guard AppModel.schemes.contains(url.scheme?.lowercased() ?? "") else { return nil }
        let query = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        switch url.host?.lowercased() {
        case "item": self = .task
        case "member": self = .member
        case "channel": self = query.contains { $0.name == "post" } ? .post : query.contains { $0.name == "thread" } ? .thread : .channel
        case "message": self = .post
        case "asset": self = .file
        case "project": self = .project
        case "machine": self = .machine
        case "run": self = .run
        case "extension": self = .ext
        case "pane": self = .pane
        case "workflow": self = query.contains { $0.name == "run" } ? .workflowRun : .workflow
        case "call": self = .call
        case "job": self = .job
        case "approval": self = .approval
        case "needs": self = .needs
        case "terminal": self = .terminal
        case "secret": self = .secret
        default: return nil
        }
    }

    /// Its label is data, set in Geist Mono (brand v2): a #channel, a post's number, a machine's name.
    var data: Bool {
        switch self {
        case .post, .machine: true
        default: false
        }
    }

    /// its glyph, as the app's own places for it have it (the tabs, the sidebar)
    var glyph: String {
        switch self {
        case .task: "checklist"
        case .member: "person.crop.circle"
        case .channel: Replies.channelSymbol
        case .thread: "text.bubble"
        case .post: "text.bubble"
        case .file: "doc"
        case .project: "rectangle.split.3x1"
        case .machine: "desktopcomputer"
        case .run: "play.circle"
        case .ext: "puzzlepiece.extension"
        case .pane: "rectangle.on.rectangle"
        case .workflow, .workflowRun: "arrow.triangle.branch"
        case .call: "phone"
        case .job: "gearshape.2"
        case .approval: "checkmark.shield"
        case .needs: "hand.point.up.left"
        case .terminal: "terminal"
        case .secret: "key"
        }
    }

    /// "Machine": what VoiceOver says before its label
    var name: String {
        switch self {
        case .ext: "Extension"
        case .workflowRun: "Workflow run"
        case .needs: "Needs you"
        default: rawValue.prefix(1).uppercased() + rawValue.dropFirst()
        }
    }
}

/// What a reference shows: its kind, its label and what it is now, in the interface's words (channel 22629 [22754]).
struct RefLook: Hashable, Sendable {
    let kind: RefKind
    var label: String
    /// online, running, update waiting…; nil while the app doesn't know (the chip shows its label alone)
    var state: String?
    /// more after the state: a workflow's draft waiting, how its last run went
    var marks: [Mark] = []

    init(_ kind: RefKind, _ label: String, state: String? = nil, marks: [Mark] = []) {
        self.kind = kind
        self.label = label
        self.state = Self.word(state)
        self.marks = marks
    }

    struct Mark: Hashable, Sendable {
        let icon: String
        /// PillText.color's tone: open, closed, pending, off
        let tone: String
        let words: String
    }

    /// A state as core or the app has it, in the interface's words: `STATE_UPDATE_WAITING` and `update_waiting` read
    /// "update waiting", `On` "on"; empty is none.
    static func word(_ state: String?) -> String? {
        guard var s = state?.trimmingCharacters(in: .whitespaces), !s.isEmpty else { return nil }
        if s.hasPrefix("STATE_") { s.removeFirst("STATE_".count) }
        s = s.lowercased().replacingOccurrences(of: "_", with: " ")
        return s == "unspecified" ? nil : s
    }

    /// Its tint, by its state (PillText.color): what's working green, what's under way amber, what went wrong red, what's
    /// off or over grey; nil while its state isn't known (the accent).
    var tone: String? {
        guard let state else { return nil }
        switch state {
        case "online", "on", "live", "done", "approved", "stored", "open", "passed": return "open"
        case "running", "waiting", "queued", "updating", "update waiting", "draft waiting", "starting", "stopping", "opening",
             "needs sign-in": return "pending"
        case "failed", "denied", "missed": return "closed"
        default: return "off"     // archived, asleep, offline, off, ended, stopped, closed, dismissed, expired, not installed…
        }
    }

    /// Whether the chip says its state in a word: not where it's what the kind is anyway (an open project or post, a
    /// stored secret), where the tint says enough.
    var says: Bool {
        guard let state else { return false }
        return !(state == "open" || (kind == .secret && state == "stored"))
    }

    /// "Machine mac-m4, online": what VoiceOver and the chip's help say.
    var words: String {
        ([kind.name + " " + label] + [state].compactMap { $0 } + marks.map(\.words)).joined(separator: ", ")
    }
}

extension RefLook {
    /// A workflow's or a run's look (MB-657's WorkflowLook): on or off, a draft waiting and its last run as marks; a
    /// run's own summary alone, the run's state.
    init(_ w: WorkflowLook, run: Bool = false) {
        let marks = (w.draft ? [WorkflowLook.draftMark] : []) + [w.run].compactMap { $0 }
        self.init(run ? .workflowRun : .workflow, w.title, state: w.runOnly ? w.lastRun : w.on ? "on" : "off",
                  marks: marks.map { Mark(icon: $0.icon, tone: $0.tone, words: $0.words) })
    }
}

// MARK: the chip

/// A reference with its state (MB-660): its kind's glyph, its label and a word for what it is now, in a capsule of its
/// state's tint (as a GitHub link's pill in a post). With a link it opens it. RefLink stays for plain inline names.
struct RefChip: View {
    @Environment(\.colorScheme) private var scheme
    let look: RefLook
    /// what a tap opens; nil where the row it's in opens it
    var url: URL?
    /// in a card's line or a list's row: the caption's size
    var small = false

    init(_ look: RefLook, url: URL? = nil, small: Bool = false) {
        self.look = look
        self.url = url
        self.small = small
    }

    var body: some View {
        if let url {
            RefLink(url) { chip }
                .help(look.words)
        } else {
            chip
        }
    }

    private var chip: some View {
        let dark = scheme == .dark
        let tint = look.tone.map { PillText.color($0, dark: dark) } ?? Tone.new
        return HStack(spacing: small ? 3 : 4) {
            Image(systemName: look.kind.glyph).font((small ? Font.caption2 : .callout).weight(.semibold))
            Text(look.label).font((look.kind.data ? Font.mono(small ? .caption : .body) : small ? .caption : .body).weight(.medium))
                .lineLimit(1)
            if look.says, let state = look.state {
                Text(state).font((small ? Font.caption2 : .caption).weight(.semibold)).foregroundStyle(tint.opacity(0.8))
                    .lineLimit(1)
            }
            ForEach(look.marks, id: \.self) { mark in
                Image(systemName: mark.icon).font((small ? Font.caption2 : .caption).weight(.heavy))
                    .foregroundStyle(PillText.color(mark.tone, dark: dark))
            }
        }
        .foregroundStyle(tint)
        .padding(.horizontal, small ? 6 : 8).padding(.vertical, small ? 1 : 2)
        .background(Capsule().fill(tint.opacity(0.16)))
        .overlay(Capsule().stroke(tint.opacity(0.35), lineWidth: 0.75))
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(look.words)
        .accessibilityIdentifier("ref-chip-\(look.kind.rawValue)-\(look.label)")
    }
}

// MARK: a row's references (from refconvo's d8988aa3)

// A row that opens one thing as a whole (a post, a thread, a run) names others too: who wrote it, its channel,
// the tasks, people and links in its text. A face or a name drawn as its own view is a RefLink, which takes its own tap
// inside the row. Links inside a run of text can't: the row's button takes the tap. So the row's menu (a long press, a
// right click) opens each thing it names, and the Mac's ⌥⌘L lists them for the selection (refmac's).

/// One thing a row names, as its menu offers it: "Open @loupe", "Open #board-eng", "Open MB-12".
struct RefTarget: Hashable {
    let title: String
    let url: URL
    let symbol: String
    /// what it is now, when the app knows (RefLook's word): "online", "running"
    var state: String? = nil

    init(_ title: String, _ url: URL, symbol: String = "arrow.up.forward.square", state: String? = nil) {
        self.title = title
        self.url = url
        self.symbol = symbol
        self.state = state
    }

    /// A chip's: its label, its kind's glyph, its state when it says one.
    init(_ look: RefLook, _ url: URL) {
        self.init(look.label, url, symbol: look.kind.glyph, state: look.says ? look.state : nil)
    }

    /// someone's profile, by handle
    static func member(_ handle: String, name: String? = nil) -> RefTarget {
        let at = handle.hasPrefix("@") ? handle : "@" + handle
        return RefTarget(name.map { $0.isEmpty ? at : $0 } ?? at, Ref.member(handle), symbol: RefKind.member.glyph)
    }

    /// a channel, by its title; a DM by its people's names, with a message's bubble where the caller knows it's one
    static func channel(_ id: Int, title: String?, dm: Bool = false) -> RefTarget {
        RefTarget(title.map { $0.isEmpty ? "channel \(id)" : "“\($0)”" } ?? "channel \(id)", Ref.channel(id),
                  symbol: dm ? "bubble.left" : RefKind.channel.glyph)
    }
}

enum RefTargets {
    /// how many of a text's links a menu offers
    static let limit = 8

    /// Every link in a text as the app draws it (TextMemo), once each, in order: tasks, people, channels, posts,
    /// files and web pages. A link's words are its title ("MB-12", "@loupe", "↗ cut.mp4"); a web link's, its host.
    static func links(in text: AttributedString, limit: Int = limit) -> [RefTarget] {
        var out: [RefTarget] = []
        var seen = Set<URL>()
        for run in text.runs {
            guard let url = run.link, !seen.contains(url) else { continue }
            seen.insert(url)
            var words = String(text[run.range].characters).trimmingCharacters(in: .whitespacesAndNewlines)
            if words.hasPrefix("↗") { words = String(words.dropFirst()).trimmingCharacters(in: .whitespaces) }
            if words.count > 40 { words = String(words.prefix(39)) + "…" }
            let web = url.scheme == "http" || url.scheme == "https"
            if words.isEmpty || (web && words.hasPrefix("http")) { words = url.host() ?? url.absoluteString }
            out.append(RefTarget(words, url, symbol: symbol(url)))
            if out.count == limit { break }
        }
        return out
    }

    /// A post's text, as a list's preview of it draws it (RefText.attributed).
    @MainActor
    static func links(inPost body: String, limit: Int = limit) -> [RefTarget] {
        body.isEmpty ? [] : links(in: RefText.attributed(body), limit: limit)
    }

    /// the menu's glyph for a link, by what it opens
    static func symbol(_ url: URL) -> String {
        guard AppModel.schemes.contains(url.scheme ?? "") else { return "safari" }
        return RefKind(url)?.glyph ?? "arrow.up.forward.square"
    }
}

/// The menu items that open each thing a row names, after the row's own: one "Open …" each, the first `limit`, each
/// with what it is now when the app knows (AppModel.withStates).
struct RefMenuItems: View {
    @Environment(AppModel.self) private var model: AppModel?
    @Environment(\.openURL) private var openURL
    /// in a card's sheet on iOS (CardSheet): it goes first, so what's opened isn't behind it
    @Environment(\.closeCardSheet) private var closeCardSheet
    let targets: [RefTarget]

    init(_ targets: [RefTarget]) {
        var seen = Set<URL>()
        self.targets = targets.filter { seen.insert($0.url).inserted }
    }

    var body: some View {
        ForEach(model?.withStates(targets) ?? targets, id: \.url) { target in
            Button {
                closeCardSheet?()
                openURL(target.url)
            } label: { Label("Open \(target.title)" + (target.state.map { " · \($0)" } ?? ""), systemImage: target.symbol) }
        }
    }
}

// MARK: what each is now, from what the app holds

extension AppModel {
    /// A machine: online while a node of it is, else offline; its name alone before Machines has loaded.
    /// A machine, by its id (or a hostname kept from before): its name now, online or offline; gone when core no
    /// longer knows it, a hostname since renamed (TYPES-20).
    func look(machine key: String) -> RefLook {
        let id = MachineNames.shared.key(stored: key)
        let mine = (nodes ?? []).filter { $0.machine == id || $0.node == key }
        let state: String? = nodes == nil ? nil
            : !mine.isEmpty ? (mine.contains(where: \.online) ? "online" : "offline")
            : MachineNames.shared.known(id) ? nil : "gone"
        return RefLook(.machine, MachineNames.shared.name(id), state: state)
    }

    /// A terminal this app opened: live, or ended; one it didn't open, its id alone (only the app that opened one knows).
    func look(terminal id: String) -> RefLook {
        guard let session = terminals.last(where: { $0.terminalID == id }) else { return RefLook(.terminal, id) }
        return RefLook(.terminal, session.target.title, state: session.ended || !session.phase.isOpen ? "ended" : "live")
    }

    /// A call: live with who's in it, or ended, as the calls this app watched say; its id alone otherwise.
    func look(call id: String) -> RefLook {
        if let live = calls.mine?.id == id ? calls.mine : calls.liveByChannel.values.first(where: { $0.id == id }), live.live {
            let n = live.peopleIn.count + live.agentsIn.count
            return RefLook(.call, n > 0 ? "Call · \(n) in" : "Call", state: "live")
        }
        if calls.ended[id] != nil { return RefLook(.call, "Call", state: "ended") }
        return RefLook(.call, id)
    }

    /// A workflow (by its id or name), or a run of it: as every Linked and the Workflows list say (MB-657).
    func look(workflow ref: String, run: Int? = nil) -> RefLook {
        guard let w = WorkflowStates.shared.look(for: Ref.workflow(ref, run: run)) else {
            return RefLook(run == nil ? .workflow : .workflowRun, run.map { "\(ref) · run \($0)" } ?? ref)
        }
        return RefLook(w, run: run != nil)
    }

    /// An extension, by its id: on or off in your workspace, or not installed once the workspace's list has loaded.
    func look(extension id: String) -> RefLook {
        guard let extensions else { return RefLook(.ext, id) }
        guard let e = extensions.first(where: { $0.id == id }) else { return RefLook(.ext, id, state: "not installed") }
        let off = ["off", "disabled", "stopped"].contains(e.state?.lowercased() ?? "")
        return RefLook(.ext, e.name.isEmpty ? id : e.name, state: off ? "off" : "on")
    }

    /// A task: its state's word as its project has it (done, or what column it's in).
    func look(task ref: String) -> RefLook {
        guard let item = projects.item(ref) else { return RefLook(.task, ref) }
        return RefLook(.task, item.ref ?? ref, state: ProjectsModel.closed(item.category) ? "done" : "open")
    }

    /// Whatever a board link names, by its kind: what the app knows of it now; `label` as written otherwise.
    func look(_ url: URL, label: String) -> RefLook? {
        guard let kind = RefKind(url), let route = AppModel.route(for: url) else { return nil }
        switch route {
        case .machine(let name): return look(machine: name)
        case .terminal(let id): return look(terminal: id)
        case .call(let id): return look(call: id)
        case .workflow(let ref, let run): return look(workflow: ref, run: run)
        case .ext(let id): return look(extension: id)
        case .item(let ref): return look(task: ref)
        default: return RefLook(kind, label)
        }
    }

    /// A row's targets with what each is now.
    func withStates(_ targets: [RefTarget]) -> [RefTarget] {
        targets.map { t in
            guard t.state == nil, let look = look(t.url, label: t.title), look.says else { return t }
            return RefTarget(t.title, t.url, symbol: t.symbol, state: look.state)
        }
    }
}

// MARK: where a link to each opens

extension AppModel {
    /// A link to something without a page of its own: where it lives, once core says (a run's channel at the post that
    /// started it, a job's or a pane's machine, a call's card), or the vault for a secret, with `go` opening that route. True
    /// when it's taken here; the platforms open the rest (their panels and tiles).
    func follow(_ route: Route, go: @escaping (Route) -> Void) -> Bool {
        switch route {
        case .approval(let id):
            approvalAsked = ApprovalAsked(id: id)
        case .call(let id):
            if let mine = calls.mine, mine.id == id, mine.live { calls.open(); return true }
            if let known = calls.liveByChannel.values.first(where: { $0.id == id }) ?? calls.ended[id] {
                go(.channel(known.channel, focus: known.post))
                return true
            }
            place(of: "call", id, go: go) { v1, ws in
                guard case .ok(let ok) = try await v1.client.getCall(path: .init(workspace_id: ws, call_id: id)),
                      let call = try ok.body.json.call, let channel = call.channel?.number else { return nil }
                return .channel(channel, focus: call.post?.number)
            }
        case .run(let id):
            place(of: "run", id, go: go) { v1, ws in
                guard case .ok(let ok) = try await v1.client.getRun(path: .init(workspace_id: ws, run_id: id)),
                      let run = try ok.body.json.run, let channel = run.channel?.number else { return nil }
                return .channel(channel, focus: run.trigger?.number)
            }
        case .job(let id):
            place(of: "job", id, go: go) { v1, ws in
                guard case .ok(let ok) = try await v1.client.getJob(path: .init(workspace_id: ws, job_id: id)),
                      let machine = MachineNames.shared.key(try ok.body.json.job?.machine) else { return nil }
                return .machine(machine)
            }
        case .pane(let id):
            place(of: "pane", id, go: go) { [weak self] v1, ws in
                guard case .ok(let ok) = try await v1.client.getPane(path: .init(workspace_id: ws, pane_id: id)),
                      let pane = try ok.body.json.pane else { return nil }
                if pane.closedAt != nil { await MainActor.run { self?.notice = "That pane is closed" } }
                return MachineNames.shared.key(pane.machine).map { .machine($0) }
            }
        case .secret:                                         // by its name: the vault, where secrets are
            SettingsNav.shared.open(.security, item: SettingsItem.vault.id)
        default:
            return false
        }
        return true
    }

    /// The extensions manager's page for an extension's id (`publisher/id`): its publisher from the workspace's list, else
    /// ours.
    func extensionPage(_ id: String) -> String {
        extensions?.first { $0.id == id }.flatMap(Marketplace.path(of:)) ?? "pointman-ai/\(id.lowercased())"
    }

    /// A project link's filter for its board, nil for the whole board (the board takes it: ProjectFilter.asked).
    func ask(filter: ProjectFilter?, project key: String) {
        ProjectFilter.asked[key] = filter
    }

    /// Asks core where something is, then goes there; says so in one line when it isn't there or isn't yours to see.
    private func place(of kind: String, _ id: String, go: @escaping (Route) -> Void,
                       ask: @escaping (BoardV1, String) async throws -> Route?) {
        guard let api else { return }
        Task {
            do {
                let v1 = BoardV1(api)
                let ws = try await v1.workspace().id
                if let route = try await ask(v1, ws) {
                    go(route)
                } else {
                    notice = "That \(kind) isn't there, or isn't yours to see"
                }
            } catch {
                notice = LoadFailure.line("Couldn't open that \(kind)", error)
            }
        }
    }
}

/// A project link's filter (pointman://project/MB?milestone=milestone_3): the board shows only those cards.
struct ProjectFilter: Hashable, Sendable {
    var milestone: String? = nil
    var sprint: String? = nil
    var label: String? = nil

    /// none of the three: the whole board
    var isEmpty: Bool { milestone == nil && sprint == nil && label == nil }

    var query: [URLQueryItem] {
        [("milestone", milestone), ("sprint", sprint), ("label", label)].compactMap { name, value in
            value.flatMap { $0.isEmpty ? nil : URLQueryItem(name: name, value: $0) }
        }
    }

    /// A link's, nil when it has none.
    init?(_ items: [URLQueryItem]) {
        func value(_ name: String) -> String? { items.first { $0.name == name }?.value.flatMap { $0.isEmpty ? nil : $0 } }
        self.init(milestone: value("milestone"), sprint: value("sprint"), label: value("label"))
        if isEmpty { return nil }
    }

    /// the filter each project's link asked for, by key, until its board takes it (nil: the whole board)
    @MainActor static var asked: [String: ProjectFilter] {
        get { ProjectFilterAsks.shared.byKey }
        set { ProjectFilterAsks.shared.byKey = newValue }
    }

    init(milestone: String? = nil, sprint: String? = nil, label: String? = nil) {
        self.milestone = milestone
        self.sprint = sprint
        self.label = label
    }
}

/// The filters project links asked for, by key: observed, so a board on screen takes a new one (ProjectFilter.asked).
@MainActor @Observable final class ProjectFilterAsks {
    static let shared = ProjectFilterAsks()
    var byKey: [String: ProjectFilter] = [:]
}

// MARK: core's references in a post's text (MB-660 part A)

/// One reference core found in a post's text (its activity's refs, MB-659): where it is, what it names and what it is.
struct PostRef: Hashable, Sendable {
    /// UTF-16 offsets in the text, as core counts them (NSRange's)
    let start: Int
    let end: Int
    let written: String
    let url: URL
    let look: RefLook
}

/// Core's references drawn in post text in place of the apps' own patterns (loupe, channel 22629 [22754]): each becomes a
/// link to what it names before the apps' passes run, which then link only what core didn't mark (an older core, a kind
/// it doesn't find yet). People, threads, posts, channels, files and web links stay the apps' passes', which name them
/// better (a channel's title, @names bold); workflows stay MB-657's (WorkflowRefs).
enum PostRefs {
    /// A post's references in its first text block (its body), from its activity's refs and what's linked.
    static func of(_ refs: [Components.Schemas.TextRef]?, block: String?, linked: Linked) -> [PostRef] {
        (refs ?? []).filter { block == nil || $0.block?.id == nil || $0.block?.id == block }.compactMap { ref($0, linked: linked) }
    }

    /// One of core's references as a link with its look; nil for the kinds the apps' passes draw, for what you can't see,
    /// and for one core couldn't resolve.
    static func ref(_ r: Components.Schemas.TextRef, linked: Linked) -> PostRef? {
        guard let start = r.start.map(Int.init), let end = r.end.map(Int.init), end > start, let written = r.written,
              let o = r.object else { return nil }
        let said = BoardV1.word(r.state, "STATE_")
        guard said != "no_access" else { return nil }                 // only the words as written
        let state = said == "missing" ? "missing" : said == "done" ? "done" : said == "open" ? "open" : nil
        func made(_ url: URL, _ kind: RefKind, _ label: String, _ now: String?) -> PostRef {
            PostRef(start: start, end: end, written: written, url: url, look: RefLook(kind, label, state: now))
        }
        if let id = o.task?.id {
            let ref = linked.task(o.task)?.ref ?? id
            return made(Ref.item(ref), .task, ref, state)
        }
        if let id = o.epic?.id {
            let ref = linked.epic(o.epic)?.ref ?? id
            return made(Ref.item(ref), .task, ref, state)
        }
        if let id = o.initiative?.id { return made(Ref.item(id), .task, r.label ?? written, state) }
        let l = linked.refs
        func first<T>(_ list: [T]?, _ id: (T) -> String?, _ value: String) -> T? { list?.first { id($0) == value } }
        if o.project != nil, let key = linked.project(o.project)?.key {
            let archived = first(l?.projects, { $0.id }, o.project?.id ?? "")?.archived == true
            return made(Ref.project(key), .project, key, archived ? "archived" : state)
        }
        if let id = MachineNames.shared.key(o.machine) {        // kept by its id, shown by its name (TYPES-20)
            let m = first(l?.machines, { $0.id }, id)
            return made(Ref.machine(id), .machine, MachineNames.shared.name(id), m?.online.map { $0 ? "online" : "offline" })
        }
        if let id = o.run?.id {
            let run = first(l?.runs, { $0.id }, id)
            return made(Ref.run(id), .run, r.label ?? written, States.run(run?.state))
        }
        // the kinds MB-659 adds, each by its proto id and with its resource's own state
        if let id = o._extension?.id {
            let e = first(l?.extensions, { $0.id }, id)
            return made(Ref.ext(id), .ext, e?.name ?? r.label ?? written, States.ext(e))
        }
        if let id = o.pane?.id {
            let p = first(l?.panes, { $0.id }, id)
            return made(Ref.pane(id), .pane, p?.title ?? r.label ?? written, BoardV1.word(p?.state, "STATE_"))
        }
        if let id = o.call?.id {
            let c = first(l?.calls, { $0.id }, id)
            let live = c?.state == "STATE_LIVE", n = c?.members?.count ?? 0
            return made(Ref.call(id), .call, live && n > 0 ? "Call · \(n) in" : r.label ?? written, BoardV1.word(c?.state, "STATE_"))
        }
        if let id = o.job?.id {
            let j = first(l?.jobs, { $0.id }, id)
            return made(Ref.job(id), .job, j?.kind ?? r.label ?? written, States.job(j?.state))
        }
        if let id = o.approval?.id {
            let a = first(l?.approvals, { $0.id }, id)
            return made(Ref.approval(id), .approval, a?.summary ?? r.label ?? written, States.approval(a?.state))
        }
        if let path = o.needRecord?.id {
            let n = first(l?.needRecords, { $0.id }, path)
            return made(Ref.needs(path), .needs, n?.title ?? r.label ?? written, States.needs(n))
        }
        if let id = o.terminal?.id {
            let t = first(l?.terminals, { $0.id }, id)
            return made(Ref.terminal(id), .terminal, r.label ?? written, t?.live.map { $0 ? "live" : "ended" })
        }
        if let s = o.secret, let key = s.id ?? s.name {      // a name only, never a value; kept by its id (TYPES-20)
            let sec = first(l?.secrets, { $0.id }, key) ?? first(l?.secrets, { $0.name }, key)
            let name = s.name ?? sec?.name ?? key                  // its link is its name (MB-660 A): the vault finds it so
            return made(Ref.secret(name), .secret, name, States.secret(sec))
        }
        return nil
    }

    /// Core's states in the interface's words (channel 22629 [22754]).
    enum States {
        static func run(_ s: String?) -> String? {
            BoardV1.word(s, "STATE_").map { $0 == "cancelling" ? "stopping" : $0 == "cancelled" ? "stopped" : $0 }
        }

        static func job(_ s: String?) -> String? {
            BoardV1.word(s, "STATE_").map { $0 == "cancelled" ? "stopped" : $0 }
        }

        static func approval(_ s: String?) -> String? {
            BoardV1.word(s, "STATE_").map { $0 == "pending" ? "waiting" : $0 }
        }

        /// on (ready) or not installed (available) in your workspace, an update waiting, a sign-in it needs
        static func ext(_ e: Components.Schemas.ExtensionSummary?) -> String? {
            guard let e else { return nil }
            if let update = e.update, !update.isEmpty { return "update waiting" }
            let words = ["ready": "on", "available": "not installed", "needs_sign_in": "needs sign-in"]
            return BoardV1.word(e.state, "STATE_").map { words[$0] ?? $0 }
        }

        /// done, dismissed by you, else open (idle, working, blocked or in error: still yours to look at)
        static func needs(_ n: Components.Schemas.NeedRecordSummary?) -> String? {
            guard let n else { return nil }
            if n.dismissed == true { return "dismissed" }
            return BoardV1.word(n.state, "STATE_") == "done" ? "done" : "open"
        }

        /// stored (shared with you), not shared with you, or expired
        static func secret(_ s: Components.Schemas.SecretSummary?) -> String? {
            guard let s else { return nil }
            if s.expired == true { return "expired" }
            if s.shared == false { return "not shared with you" }
            return "stored"
        }
    }

    /// The texts core marked, by text: MessageText draws a post's body from them wherever it shows. Kept off the main
    /// actor (the posts' decoding notes them), as TaskRefs keeps its keys.
    nonisolated(unsafe) private static var byText: [String: [PostRef]] = [:]
    private static let lock = NSLock()
    /// texts kept; past it they're let go, and drawn with the apps' passes alone until read again
    static let limit = 3000

    static func note(_ refs: [PostRef], for text: String) {
        guard !text.isEmpty else { return }
        lock.lock()
        defer { lock.unlock() }
        if byText.count >= limit { byText.removeAll(keepingCapacity: true) }
        byText[text] = refs.isEmpty ? nil : refs
    }

    static func refs(for text: String) -> [PostRef] {
        lock.lock()
        defer { lock.unlock() }
        return byText[text] ?? []
    }

    /// What core last said a link's object is, from any post's refs (a task done, missing).
    static func look(_ url: URL) -> RefLook? {
        lock.lock()
        defer { lock.unlock() }
        return looks[url.absoluteString]
    }
    nonisolated(unsafe) private static var looks: [String: RefLook] = [:]

    static func noteLooks(_ refs: [PostRef]) {
        lock.lock()
        defer { lock.unlock() }
        if looks.count >= limit { looks.removeAll(keepingCapacity: true) }
        for r in refs where r.look.state != nil { looks[r.url.absoluteString] = r.look }
    }

    // left alone: `code`, text that's already a [link](…), and any URL with a scheme
    private static let skip = try! NSRegularExpression(pattern: LinkSkip.pattern + #"|[A-Za-z][A-Za-z0-9+.-]*://[^\s)\]>]*"#)

    /// The text with each of core's references a Markdown link to what it names, outside code, links already written and
    /// web addresses; one that no longer matches its words (an edit core hasn't seen) is left to the apps' passes.
    static func linkify(_ text: String, _ refs: [PostRef]) -> String {
        guard !refs.isEmpty else { return text }
        let ns = text as NSString
        let skipped = skip.matches(in: text, range: NSRange(location: 0, length: ns.length)).map(\.range)
        var out = text
        var before = ns.length                     // the start of the last one linked: each goes before it
        for r in refs.sorted(by: { $0.start > $1.start }) {
            let range = NSRange(location: r.start, length: r.end - r.start)
            guard r.start >= 0, r.end <= before, ns.substring(with: range) == r.written,
                  !skipped.contains(where: { NSIntersectionRange($0, range).length > 0 }),
                  let swift = Range(range, in: out) else { continue }
            let words = r.written.replacingOccurrences(of: "[", with: "(").replacingOccurrences(of: "]", with: ")")
            out.replaceSubrange(swift, with: "[\(words)](\(r.url.absoluteString))")
            before = r.start
        }
        return out
    }

    /// The kinds drawn as a pill with their state in post text, as GitHub's links are: those a person checks the state of.
    static let pills: Set<RefKind> = [.machine, .run, .project, .ext, .pane, .call, .job, .approval, .needs, .terminal, .secret]

    /// Whether a link is drawn as a reference's pill (PillText).
    static func pill(_ url: URL) -> Bool { RefKind(url).map(pills.contains) ?? false }
}

extension AppModel {
    /// A reference in post text, as its pill draws it: what the app knows of it now, else what core last said.
    func refLook(_ url: URL, written: String) -> RefLook? {
        let known = look(url, label: written)
        guard known?.state == nil, let said = PostRefs.look(url) else { return known }
        return said
    }
}
