import SwiftUI

// An extension's page in the manager (James, channel 9921 [12540]): who publishes it and the tier that vouches for
// them, Install (every machine by default, or one), Update and Remove, a trust card of what it can do (from its
// manifest, before anything is installed), its README as the app draws markdown with its pictures, its versions'
// notes, and its licence, homepage and keywords. Shared with the Mac.

struct MarketplacePage: View {
    @Environment(AppModel.self) private var model
    let path: String
    let store: MarketplaceStore
    @Binding var target: McpScope
    /// the online machines, Install's choices
    let machines: [String]
    /// beside the list (the keys go back to it), not in its place
    var wide = false
    /// Back to Browse (none: beside it)
    var close: (() -> Void)? = nil
    /// asks before removing it
    var remove: (Marketplace.Card) -> Void = { _ in }
    var focus: FocusState<ExtensionsManager.Focus?>.Binding? = nil
    /// Esc or h with the page beside the list: the keys back to the list
    var toList: (() -> Void)? = nil

    @State private var section: Part = .top

    /// the page's parts, which j and k move between
    enum Part: String, CaseIterable { case top, trust, readme, versions, details }

    private var detail: Marketplace.Detail? { store.details[path] }
    private var card: Marketplace.Card? { store.card(path) }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: Space.l) {
                    if let close {
                        Button(action: close) { Label("Extensions", systemImage: "chevron.left") }
                            .buttonStyle(.borderless)
                            .accessibilityIdentifier("market-back")
                    }
                    if let card {
                        top(card).id(Part.top)
                    }
                    if let detail {
                        TrustCard(detail: detail).id(Part.trust)
                        if !detail.readme.isEmpty {
                            ReadmeView(markdown: detail.readme).id(Part.readme)
                        }
                        versions(detail).id(Part.versions)
                        details(detail).id(Part.details)
                    } else if let failure = store.detailFailures[path] {
                        VStack(alignment: .leading, spacing: Space.s) {
                            Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                            Button("Try Again") { Task { await store.detail(path, fresh: true) } }
                            if let id = path.split(separator: "/").last {
                                Link("Manage it in Settings", destination: URL(string: "pointman://settings/agents#agents.extension.\(id)")!).tint(Tone.new)
                            }
                        }
                    } else {
                        MarkLoader().controlSize(.small).frame(maxWidth: .infinity)
                    }
                }
                .frame(maxWidth: 720, alignment: .leading)
                .padding(Space.l)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .onChange(of: section) { _, s in withAnimation(.snappy(duration: 0.2)) { proxy.scrollTo(s, anchor: .top) } }
        }
        .task(id: "\(path) \(store.round)") { await store.detail(path) }     // again after each refresh
        .modifier(PageKeys(focus: focus, key: key))
        .accessibilityIdentifier("market-page")
    }

    // MARK: the top

    private func top(_ card: Marketplace.Card) -> some View {
        VStack(alignment: .leading, spacing: Space.m) {
            HStack(alignment: .top, spacing: Space.m) {
                ExtensionIcon(url: card.icon, monogram: card.monogram, size: 64)
                VStack(alignment: .leading, spacing: Space.xs) {
                    HStack(alignment: .firstTextBaseline, spacing: Space.s) {
                        Text(card.name).font(.title2.weight(.bold))
                            .contextMenu {                      // its own page: its link to copy (MB-660)
                                Button {
                                    ChannelMenuItems.copy(Ref.ext(card.id).absoluteString)
                                    model.notice = "Copied the extension's link"
                                } label: { Label("Copy Link", systemImage: "link") }
                            }
                        if let tier = card.tier { TierBadge(tier: tier) }
                    }
                    if let publisher = URL(string: "https://github.com/\(card.publisher)") {     // who publishes it, on GitHub
                        Link(destination: publisher) { Text(card.by).font(.callout) }.tint(Tone.new)
                    } else {
                        Text(card.by).font(.callout).foregroundStyle(.secondary)
                    }
                    Text(meta(card)).font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
            }
            if !card.summary.isEmpty {
                Text(card.summary).font(.body)
            }
            actions(card)
        }
    }

    private func meta(_ card: Marketplace.Card) -> String {
        var parts = Marketplace.versions(card, Marketplace.standing(card, in: model.extensions))
        if card.stars > 0 { parts.append("★ \(card.stars)") }
        if let d = card.updated { parts.append("Updated \(d.formatted(date: .abbreviated, time: .omitted))") }
        if let license = detail?.license { parts.append(license) }
        return parts.joined(separator: " · ")
    }

    /// Install, Update, Remove, or why not; and what's happening.
    @ViewBuilder private func actions(_ card: Marketplace.Card) -> some View {
        let standing = Marketplace.standing(card, in: model.extensions)
        let canEdit = model.canEditAgents
        VStack(alignment: .leading, spacing: Space.xs) {
            HStack(spacing: Space.s) {
                if let working = store.working[card.id] {
                    MarkLoader().controlSize(.small)
                    Text(working).font(.callout).foregroundStyle(.secondary)
                } else {
                    switch standing {
                    case .available:
                        installButton(card, enabled: canEdit)
                    case .installed:
                        Label("Installed", systemImage: "checkmark.circle.fill").foregroundStyle(Tone.done)
                            .accessibilityIdentifier("market-installed")
                    case .update(let from, let to):
                        Button("Update to \(to)") { Task { await store.update(card, model: model) } }
                            .inkButton()
                            .disabled(!canEdit)
                            .accessibilityIdentifier("market-update")
                        Text("You have \(from)").font(.caption).foregroundStyle(.secondary)
                    }
                    if standing.isInstalled, canEdit, Marketplace.removable(card, in: model.extensions) {
                        Button("Remove", role: .destructive) { remove(card) }
                            .buttonStyle(.bordered)
                            .accessibilityIdentifier("market-remove")
                    }
                }
            }
            if Marketplace.unverified(card), !standing.isInstalled {
                Label(Marketplace.unverifiedNote, systemImage: "exclamationmark.shield")
                    .font(.caption).foregroundStyle(Tone.warm)
                    .accessibilityIdentifier("market-unverified")
            }
            if !canEdit, !standing.isInstalled {
                Text("Only the workspace's owners and admins install extensions.").font(.caption).foregroundStyle(.secondary)
            }
            if let outcome = store.outcome[card.id] {
                Text(outcome.text).font(.caption).foregroundStyle(outcome.failed ? Tone.needsYou : .secondary)
                    .accessibilityIdentifier("market-outcome")
            }
            #if os(macOS)
            Text(keysLine(card, standing)).font(.caption).foregroundStyle(.tertiary)
            #endif
        }
    }

    /// Install: on every machine (James, channel 10562 [10780]), or, from its menu, only one.
    private func installButton(_ card: Marketplace.Card, enabled: Bool) -> some View {
        Menu {
            Button("On Every Machine") { install(card, .all) }
            if !machines.isEmpty { Divider() }
            ForEach(machines, id: \.self) { m in
                Button("Only on \(m)") { install(card, .some([m])) }
            }
        } label: {
            Text(target.isAll ? "Install" : "Install on \(ExtensionList.list(target.names))")
        } primaryAction: {
            install(card, target)
        }
        .menuStyle(.button)
        .inkButton()
        .fixedSize()
        .disabled(!enabled)
        .accessibilityLabel(target.isAll ? "Install \(card.name) on every machine" : "Install \(card.name) on \(ExtensionList.list(target.names))")
        .accessibilityIdentifier("market-install")
    }

    private func install(_ card: Marketplace.Card, _ on: McpScope) {
        Task { await store.install(card, on: on, model: model, machines: machines) }
    }

    #if os(macOS)
    private func keysLine(_ card: Marketplace.Card, _ standing: Marketplace.Standing) -> String {
        func k(_ id: String) -> String { Marketplace.key(id) }
        var parts: [String] = []
        switch standing {
        case .available:
            parts.append("\(k("extensions.install")) Install on \(target.isAll ? "every machine" : ExtensionList.list(target.names))")
            if !machines.isEmpty { parts.append("\(k("extensions.machine")) Pick the machines") }
        case .update: parts.append("\(k("extensions.update")) Update")
        default: break
        }
        if standing.isInstalled, Marketplace.removable(card, in: model.extensions) {
            parts.append("\(Keys.shared.label("extensions.remove")) Remove")
        }
        parts.append("\(k("extensions.next"))/\(k("extensions.previous")) Parts")
        parts.append("\(k("extensions.back")) or esc Back")
        return parts.joined(separator: " · ")
    }
    #endif

    /// The page's keys (the Mac): keys.toml's extensions.*.
    private func key(_ press: KeyPress) -> KeyPress.Result {
        #if os(macOS)
        guard let card else { return .ignored }
        let all = Part.allCases
        switch Keys.shared.pressed(in: "extensions") {
        case .act("extensions.next"):
            if let i = all.firstIndex(of: section), i + 1 < all.count { section = all[i + 1] }
            return .handled
        case .act("extensions.previous"):
            if let i = all.firstIndex(of: section), i > 0 { section = all[i - 1] }
            return .handled
        case .act("extensions.first"): section = .top; return .handled
        case .act("extensions.last"): section = .details; return .handled
        case .act("extensions.install"):
            if Marketplace.standing(card, in: model.extensions) == .available { install(card, target) }
            return .handled
        case .act("extensions.update"):
            if case .update = Marketplace.standing(card, in: model.extensions) { Task { await store.update(card, model: model) } }
            return .handled
        case .act("extensions.remove"):
            if model.canEditAgents, Marketplace.removable(card, in: model.extensions) { remove(card) }
            return .handled
        case .act("extensions.machine"):
            target = Marketplace.nextTarget(target, machines: machines)
            return .handled
        case .act("extensions.back"):
            back()
            return .handled
        case .act: return .ignored
        case .hold: return .handled
        case .pass:
            guard press.key == .escape else { return .ignored }
            back()
            return .handled
        }
        #else
        return .ignored
        #endif
    }

    private func back() {
        if let close { close() } else { toList?() }
    }

    // MARK: versions and details

    @State private var allVersions = false

    @ViewBuilder private func versions(_ d: Marketplace.Detail) -> some View {
        if !d.versions.isEmpty {
            VStack(alignment: .leading, spacing: Space.m) {
                Text("Versions").font(.headline)
                ForEach(allVersions ? d.versions : Array(d.versions.prefix(3)), id: \.tag) { v in
                    VStack(alignment: .leading, spacing: Space.xs) {
                        HStack(spacing: Space.s) {
                            if let release = URL(string: "https://github.com/\(d.card.repo)/releases/tag/\(v.tag)") {
                                Link(destination: release) { Text(v.version).font(.callout.weight(.semibold).monospacedDigit()) }.tint(Tone.new)
                            } else {
                                Text(v.version).font(.callout.weight(.semibold).monospacedDigit())
                            }
                            if let date = v.released {
                                Text(date.formatted(date: .abbreviated, time: .omitted)).font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        if !v.notes.isEmpty {
                            ReadmeView(markdown: v.notes).font(.callout)
                        }
                    }
                }
                if d.versions.count > 3 {
                    Button(allVersions ? "Fewer" : "All \(d.versions.count) Versions") { allVersions.toggle() }
                        .buttonStyle(.borderless)
                }
            }
        }
    }

    private func details(_ d: Marketplace.Detail) -> some View {
        VStack(alignment: .leading, spacing: Space.s) {
            Text("Details").font(.headline)
            if let repo = URL(string: "https://github.com/\(d.card.repo)") {
                Link(destination: repo) { Label(d.card.repo, systemImage: "chevron.left.forwardslash.chevron.right") }.tint(Tone.new)
            }
            if let home = d.homepage.flatMap(URL.init(string:)), home.scheme == "https" || home.scheme == "http" {
                Link(destination: home) { Label(home.host() ?? home.absoluteString, systemImage: "house") }.tint(Tone.new)
            }
            if let license = d.license {
                Label(license, systemImage: "doc.plaintext").foregroundStyle(.secondary)
            }
            if !d.keywords.isEmpty {
                Text(d.keywords.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
            }
            if let line = d.card.install, !line.isEmpty {
                Text(line).font(.mono(.caption)).textSelection(.enabled)
                    .padding(Space.s)
                    .background(RoundedRectangle(cornerRadius: Radius.chip).fill(Color.primary.opacity(0.05)))
            }
        }
        .font(.callout)
    }
}

/// The page takes the keys as one (the Mac), its own keys first.
private struct PageKeys: ViewModifier {
    let focus: FocusState<ExtensionsManager.Focus?>.Binding?
    let key: (KeyPress) -> KeyPress.Result

    func body(content: Content) -> some View {
        #if os(macOS)
        if let focus {
            content
                .focusable()
                .focusEffectDisabled()
                .focused(focus, equals: .page)
                .onKeyPress(phases: [.down, .repeat]) { key($0) }
        } else {
            content
        }
        #else
        content
        #endif
    }
}

// MARK: - the trust card

/// What an extension can do, from its manifest, before it's installed: who vouches for it, where it runs, what it
/// asks for (its machine's agents, posting as its machine, the network, vault secrets, permission rules for its node's
/// runs, folders, apps it drives, the GPU),
/// its commands, panes, settings and accounts, the harnesses it's for and the links it draws as pills.
struct TrustCard: View {
    let detail: Marketplace.Detail

    var body: some View {
        let m = detail.manifest
        VStack(alignment: .leading, spacing: Space.m) {
            Text("What it can do").font(.headline)
            tierLine
            line("cpu", TrustWords.runs(detail.card), TrustWords.platforms(detail.card.platforms))
            permissions(m.permissions)
            if !m.commands.isEmpty {
                line("command", "Commands", m.commands.map(\.title).joined(separator: " · "))
            }
            if !m.panes.isEmpty {
                line("rectangle.on.rectangle", "Panes", m.panes.map { "\($0.title) (\(TrustWords.format($0.format)))" }.joined(separator: " · "))
            }
            if !m.settingTitles.isEmpty {
                line("slider.horizontal.3", "Settings, per machine", m.settingTitles.joined(separator: " · "))
            }
            if !m.credentials.isEmpty {
                line("person.badge.key", "Accounts it asks for", m.credentials.map(\.title).joined(separator: " · "))
            }
            if !m.harnesses.isEmpty {
                line("terminal", "For", m.harnesses.map(TrustWords.harness).joined(separator: " · "))
            }
            if !m.links.isEmpty {
                line("link", "Link pills", m.links.map { "\($0.kind): \(TrustWords.shortMatch($0.match))" }.joined(separator: " · "))
            }
        }
        .padding(Space.m)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).fill(Color.primary.opacity(Fill.card)))
        .overlay(RoundedRectangle(cornerRadius: Radius.card, style: .continuous).strokeBorder(Color.primary.opacity(0.1)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("market-trust")
    }

    private var tierLine: some View {
        let (symbol, text, tone): (String, String, Color) = switch detail.card.tier {
        case .official?: ("checkmark.seal.fill", "Made by Pointman", Tone.working)
        case .verified?: ("checkmark.seal", "Verified publisher: we've checked who \(detail.card.by) is and reviewed their extensions", Tone.done)
        default: ("exclamationmark.shield", "Unverified publisher: nobody has checked who publishes this", Tone.warm)
        }
        return Label(text, systemImage: symbol).font(.callout.weight(.medium)).foregroundStyle(tone)
    }

    @ViewBuilder private func permissions(_ p: Marketplace.Manifest.Permissions) -> some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            Text("Permissions").font(.subheadline.weight(.semibold))
            if p.asksForNothing {
                Text("Asks for nothing past its own folder").font(.callout).foregroundStyle(.secondary)
            }
            // first: what it may do as your machine's agents and in your channels (channel 6914 [15602])
            if p.agents { bullet("person.2", "Reads this machine's agents and their sessions") }
            if p.post { bullet("text.bubble", "Posts in channels as this machine") }
            if p.read { bullet("text.magnifyingglass", "Reads the board's posts, as its own account sees them") }
            if p.network { bullet("network", "Uses the network") }
            ForEach(p.secrets, id: \.self) { s in bullet("key", TrustWords.secret(s)) }
            if !p.rules.isEmpty {
                bullet("exclamationmark.triangle", "Every run on its machine may: " + p.rules.joined(separator: ", "), strong: true)
            }
            if !p.folders.isEmpty { bullet("folder", "Reads and writes " + ExtensionList.list(p.folders)) }
            if !p.drivesApps.isEmpty { bullet("macwindow", "Controls " + ExtensionList.list(p.drivesApps)) }
            if p.gpu { bullet("cpu", "Uses the GPU") }
        }
        .accessibilityIdentifier("market-permissions")
    }

    private func bullet(_ symbol: String, _ text: String, strong: Bool = false) -> some View {
        Label {
            Text(text).font(.callout).foregroundStyle(strong ? Tone.warm : .primary)
        } icon: {
            Image(systemName: symbol).foregroundStyle(strong ? Tone.warm : .secondary)
        }
    }

    private func line(_ symbol: String, _ title: String, _ text: String) -> some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.subheadline.weight(.semibold))
                if !text.isEmpty { Text(text).font(.callout).foregroundStyle(.secondary) }
            }
        } icon: {
            Image(systemName: symbol).foregroundStyle(.secondary)
        }
    }
}

/// The trust card's words.
enum TrustWords {
    static func runs(_ card: Marketplace.Card) -> String {
        switch card.kind {
        case "process": "Runs on your machines' nodes"
        case "behavior", "behaviour": "Guidance for agents: no program runs"
        case "configuration": "Settings for your apps: no program runs"
        case "mcp": "An MCP server for agents"
        case "harness": "A harness agents run on"
        case "core": "Runs in core, so it works with every machine off"
        case "profile": "An agent profile"
        default: "An extension"
        }
    }

    /// "macOS (Apple silicon, Intel) · Linux (x86-64, Arm)"; none: any machine.
    static func platforms(_ list: [String]) -> String {
        guard !list.isEmpty else { return "Any machine" }
        var out: [String] = []
        for (os, name) in [("macos", "macOS"), ("linux", "Linux"), ("windows", "Windows")] {
            let arches = list.filter { $0.hasPrefix(os + "-") }.map { p -> String in
                switch p.dropFirst(os.count + 1) {
                case "arm64": os == "macos" ? "Apple silicon" : "Arm"
                case "x86_64": os == "macos" ? "Intel" : "x86-64"
                default: String(p.dropFirst(os.count + 1))
                }
            }
            if !arches.isEmpty { out.append("\(name) (\(arches.joined(separator: ", ")))") }
        }
        return out.isEmpty ? list.joined(separator: ", ") : out.joined(separator: " · ")
    }

    /// `cam.*`: every name under it; `cam.key`: that one.
    static func secret(_ s: String) -> String {
        s.hasSuffix(".*") ? "Every vault secret whose name starts \(s.dropLast())" : "The vault secret \(s)"
    }

    static func harness(_ id: String) -> String {
        switch id {
        case "claude": "Claude Code"
        case "codex": "Codex CLI"
        case "gemini": "Gemini CLI"
        default: id
        }
    }

    static func format(_ f: String) -> String {
        switch f {
        case "blocks": "blocks"
        case "board": "a board"
        case "page": "a page"
        case "video": "video"
        default: f
        }
    }

    /// A link's pattern without its scheme: "github.com/{owner}/{repo}/pull/{n}".
    static func shortMatch(_ m: String) -> String {
        m.replacingOccurrences(of: "https://", with: "")
    }
}

// MARK: - the README

/// Markdown as the app draws a post (its text, tables and fenced code: PostSegments), with headings, lists and
/// rules laid out, and pictures loaded from their links. HTML in it is left out but for its pictures.
struct ReadmeView: View {
    let markdown: String

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            ForEach(Array(ReadmeBlocks.split(markdown).enumerated()), id: \.offset) { _, block in
                switch block {
                case .heading(let level, let text):
                    Text(text).font(level == 1 ? .title2.weight(.bold) : level == 2 ? .title3.weight(.semibold) : .headline)
                        .padding(.top, level <= 2 ? Space.s : Space.xs)
                        .accessibilityAddTraits(.isHeader)
                case .image(let alt, let url):
                    ReadmeImage(alt: alt, url: url)
                case .rule:
                    Divider()
                case .text(let text):
                    ForEach(Array(PostSegments.split(text).enumerated()), id: \.offset) { _, part in
                        switch part {
                        case .text(let t): MessageText(text: t)
                        case .table(let table): PostTable(table: table, rows: nil)
                        case .code(let code): PostCode(code: code, lines: nil)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityIdentifier("market-readme")
    }
}

/// A README's picture, from its link, as wide as it fits.
struct ReadmeImage: View {
    let alt: String
    let url: URL

    var body: some View {
        AsyncImage(url: url) { phase in
            if let image = phase.image {
                image.resizable().aspectRatio(contentMode: .fit)
                    .frame(maxWidth: .infinity, maxHeight: 420, alignment: .leading)
                    .clipShape(RoundedRectangle(cornerRadius: Radius.control, style: .continuous))
            } else if phase.error != nil {
                Label(alt.isEmpty ? "A picture that didn't load" : alt, systemImage: "photo").font(.caption).foregroundStyle(.secondary)
            } else {
                RoundedRectangle(cornerRadius: Radius.control, style: .continuous).fill(Color.primary.opacity(0.05))
                    .frame(height: 120)
                    .overlay(MarkLoader().controlSize(.small))
            }
        }
        .accessibilityLabel(alt.isEmpty ? "Picture" : alt)
    }
}

/// A README in the parts ReadmeView draws: headings, pictures, rules and runs of text (which keep their fenced code
/// and tables for PostSegments). List items become "•" lines; inline pictures their words.
enum ReadmeBlocks {
    enum Block: Equatable {
        case heading(Int, String)
        case image(String, URL)
        case rule
        case text(String)
    }

    static func split(_ markdown: String) -> [Block] {
        var out: [Block] = []
        var run: [String] = []
        var fenced = false
        func flush() {
            let text = run.joined(separator: "\n").trimmingCharacters(in: .newlines)
            if !text.trimmingCharacters(in: .whitespaces).isEmpty { out.append(.text(text)) }
            run = []
        }
        for raw in markdown.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n") {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.hasPrefix("```") || line.hasPrefix("~~~") {
                fenced.toggle()
                run.append(raw)
                continue
            }
            if fenced { run.append(raw); continue }
            if let h = heading(line) {
                flush()
                out.append(.heading(h.0, h.1))
            } else if let pictures = pictures(line), !pictures.isEmpty {
                flush()
                out += pictures.map { .image($0.0, $0.1) }
            } else if line == "---" || line == "***" || line == "___" {
                flush()
                out.append(.rule)
            } else if isHTMLOnly(line) {
                continue
            } else {
                run.append(listItem(inlinePictures(raw)))
            }
        }
        flush()
        return out
    }

    /// "## Install" → (2, "Install")
    static func heading(_ line: String) -> (Int, String)? {
        let hashes = line.prefix { $0 == "#" }.count
        guard (1...6).contains(hashes), line.dropFirst(hashes).first == " " else { return nil }
        let text = line.dropFirst(hashes + 1).trimmingCharacters(in: .whitespaces)
            .trimmingCharacters(in: CharacterSet(charactersIn: "#")).trimmingCharacters(in: .whitespaces)
        return text.isEmpty ? nil : (hashes, text)
    }

    private static let markdownPicture = try! NSRegularExpression(pattern: #"!\[([^\]]*)\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)"#)
    private static let linkedPicture = try! NSRegularExpression(pattern: #"\[\s*(!\[[^\]]*\]\([^)]*\))\s*\]\([^)]*\)"#)
    private static let htmlPicture = try! NSRegularExpression(pattern: #"<img\s[^>]*src\s*=\s*["']([^"']+)["'][^>]*>"#, options: .caseInsensitive)
    private static let htmlAlt = try! NSRegularExpression(pattern: #"alt\s*=\s*["']([^"']*)["']"#, options: .caseInsensitive)
    private static let htmlTag = try! NSRegularExpression(pattern: #"^(?:\s*</?[A-Za-z][^>]*>\s*)+$"#)

    /// A line of nothing but pictures (badges, a screenshot, an `<img>`, linked or not): each picture; nil otherwise.
    static func pictures(_ line: String) -> [(String, URL)]? {
        guard !line.isEmpty else { return nil }
        let ns = line as NSString
        let all = NSRange(location: 0, length: ns.length)
        var found: [(String, URL)] = []
        var rest = linkedPicture.stringByReplacingMatches(in: line, range: all, withTemplate: "$1")
        let restNS = rest as NSString
        for m in markdownPicture.matches(in: rest, range: NSRange(location: 0, length: restNS.length)) {
            if let url = web(restNS.substring(with: m.range(at: 2))) { found.append((restNS.substring(with: m.range(at: 1)), url)) }
        }
        rest = markdownPicture.stringByReplacingMatches(in: rest, range: NSRange(location: 0, length: restNS.length), withTemplate: "")
        for m in htmlPicture.matches(in: line, range: all) {
            let tag = ns.substring(with: m.range)
            let alt = htmlAlt.firstMatch(in: tag, range: NSRange(location: 0, length: (tag as NSString).length))
                .map { (tag as NSString).substring(with: $0.range(at: 1)) } ?? ""
            if let url = web(ns.substring(with: m.range(at: 1))) { found.append((alt, url)) }
        }
        rest = htmlPicture.stringByReplacingMatches(in: rest, range: NSRange(location: 0, length: (rest as NSString).length), withTemplate: "")
        let left = rest.replacingOccurrences(of: #"</?[A-Za-z][^>]*>"#, with: "", options: .regularExpression)
            .trimmingCharacters(in: .whitespaces)
        return left.isEmpty && !found.isEmpty ? found : nil
    }

    /// A line that's only HTML tags (`<p align="center">`, `</div>`, `<br>`): left out.
    static func isHTMLOnly(_ line: String) -> Bool {
        !line.isEmpty && htmlTag.firstMatch(in: line, range: NSRange(location: 0, length: (line as NSString).length)) != nil
    }

    /// A picture inside a line of text: its words.
    static func inlinePictures(_ line: String) -> String {
        markdownPicture.stringByReplacingMatches(in: line, range: NSRange(location: 0, length: (line as NSString).length), withTemplate: "$1")
    }

    /// "- item", "* item", "+ item" → "•  item", indented as typed.
    static func listItem(_ line: String) -> String {
        let indent = line.prefix { $0 == " " || $0 == "\t" }
        let body = line.dropFirst(indent.count)
        for mark in ["- ", "* ", "+ "] where body.hasPrefix(mark) {
            if body.hasPrefix("- [ ] ") { return indent + "☐  " + body.dropFirst(6) }
            if body.hasPrefix("- [x] ") || body.hasPrefix("- [X] ") { return indent + "☑  " + body.dropFirst(6) }
            return indent + "•  " + body.dropFirst(2)
        }
        return line
    }

    /// Only http and https pictures load.
    private static func web(_ s: String) -> URL? {
        guard let url = URL(string: s), url.scheme == "https" || url.scheme == "http" else { return nil }
        return url
    }
}
