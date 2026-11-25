import SwiftUI
#if os(iOS)
import UIKit
#else
import AppKit
#endif

// GitHub through the board's GitHub App (patchbay, channel 1832 [1914]; docs/dev/extensions.md, "The
// GitHub App"): Settings › Extensions › GitHub connects GitHub accounts to the workspace (Connect
// installs the App in the browser) and picks which channel follows which repo; GitHub link pills in
// posts show what a PR or issue is now (open, draft, merged, closed) and its CI. Shared with the Mac,
// where the screen opens in a sheet.

enum GitHub {
    /// A link core can say the state of (its `LINK`): a PR, issue or commit. `owner` picks the
    /// installation that's asked, `key` is the link whatever its suffix (/files, #comment…).
    static func linkKey(_ url: String) -> (owner: String, key: String)? {
        guard let m = url.wholeMatch(of: /https:\/\/github\.com\/([A-Za-z0-9-]{1,39})\/([A-Za-z0-9._-]{1,100})\/(pull|issues|commit)\/([0-9]{1,9}|[0-9a-f]{7,40})(?:[\/#?].*)?/)
        else { return nil }
        return (String(m.1).lowercased(), "\(m.1)/\(m.2)/\(m.3)/\(m.4)".lowercased())
    }

    /// A pill's colour and icon from what its link is now, GitHub's way: open green, draft grey,
    /// merged purple, closed red; an issue done purple, not planned grey. Nil: as the link reads.
    static func look(_ live: BoardV1.GitHubLink?) -> (tone: String, icon: String, words: String)? {
        guard let live, let state = live.state else { return nil }
        if live.kind == "pull" {
            switch state {
            case "open": return ("open", "arrow.triangle.pull", "open")
            case "draft": return ("draft", "arrow.triangle.pull", "draft")
            case "merged": return ("merged", "arrow.triangle.merge", "merged")
            case "closed": return ("closed", "arrow.triangle.pull", "closed")
            default: return nil
            }
        }
        switch state {
        case "open": return ("open", "smallcircle.filled.circle", "open")
        case "closed": return ("merged", "checkmark.circle", "closed")
        case "not_planned": return ("draft", "slash.circle", "closed as not planned")
        default: return nil
        }
    }

    /// CI as a mark after the label: passing ✓ green, failing ✗ red, running a dot.
    static func checks(_ live: BoardV1.GitHubLink?) -> (icon: String, tone: String, words: String)? {
        switch live?.checks {
        case "passing": return ("checkmark", "open", "CI passing")
        case "failing": return ("xmark", "closed", "CI failing")
        case "pending": return ("circle.fill", "pending", "CI running")
        default: return nil
        }
    }

    /// What a pill shows, in order, as the GitHub integration's toml says (core's `show`): `state`
    /// (its icon), `number`, `sha` (a commit's), `repo`, `title`, `checks` (CI's icon) and `lines`
    /// (+added −removed). Parts it doesn't know are skipped; nil (a core that doesn't say) draws
    /// today's pill.
    static let parts: Set = ["state", "number", "sha", "repo", "title", "checks", "lines"]
    static func show(_ live: BoardV1.GitHubLink?) -> [String]? {
        guard let shown = live?.show?.filter(parts.contains), !shown.isEmpty else { return nil }
        return shown
    }

    /// Lines added and removed, as GitHub shows them on a PR: "+120 −30".
    static func lines(_ live: BoardV1.GitHubLink?) -> (added: String, removed: String, words: String)? {
        guard let a = live?.additions, let d = live?.deletions else { return nil }
        return ("+\(a)", "\u{2212}\(d)", "\(a) line\(a == 1 ? "" : "s") added, \(d) removed")
    }

    /// Whether a state can still change, so it's worth asking again soon. A commit never changes,
    /// only its checks: one whose checks have passed or failed was asked about every minute while on
    /// screen, ~10 calls a minute in a channel of commit links (sprint, channel 6216). One with none yet may
    /// be just pushed, its CI not started, so it's asked as before.
    static func settled(_ live: BoardV1.GitHubLink) -> Bool {
        if live.kind == "commit" { return ["passing", "failing"].contains(live.checks ?? "") }
        return ["merged", "closed", "not_planned"].contains(live.state ?? "") && live.checks != "pending"
    }

    /// Followed repos first, then the rest, each by name.
    static func ordered(_ repos: [BoardV1.GitHubRepo]) -> [BoardV1.GitHubRepo] {
        repos.sorted { ($0.followedIn.isEmpty ? 1 : 0, $0.repo.lowercased()) < ($1.followedIn.isEmpty ? 1 : 0, $1.repo.lowercased()) }
    }

    /// "#board-eng and #general", or "Not followed".
    static func oldChannels(_ ids: [String], names: [String: String]) -> String {
        let named = ids.map { "#" + (names[$0] ?? $0) }
        switch named.count {
        case 0: return "Not followed"
        case 1: return named[0]
        default: return named.dropLast().joined(separator: ", ") + " and " + named.last!
        }
    }

    /// "pointman-ai, all repos", "jamescalam, 3 repos": how much of an account the App covers.
    static func covers(_ i: BoardV1.GitHubInstallation) -> String {
        i.repos == "all" ? "All repos" : "Repos picked on GitHub"
    }

    /// For its row in Settings › Extensions: "Connected to pointman-ai · 2 repos followed".
    static func place(_ i: BoardV1.Extension) -> String? {
        guard i.id == "github", let github = i.github else { return nil }
        let accounts = github.accounts
        let followed = Set(github.follows).count
        guard !accounts.isEmpty || followed > 0 else { return nil }
        var out = accounts.isEmpty ? "Connected" : "Connected to " + accounts.joined(separator: ", ")
        if followed > 0 { out += " · \(followed) repo\(followed == 1 ? "" : "s") followed" }
        return out
    }

    /// `place` with each account opening its page on GitHub (MB-660).
    static func placeParts(_ i: BoardV1.Extension) -> [RefWords.Part]? {
        guard let words = place(i), let github = i.github else { return nil }
        guard !github.accounts.isEmpty else { return [.words(words)] }
        var out: [RefWords.Part] = [.words("Connected to ")]
        for (n, a) in github.accounts.enumerated() {
            if n > 0 { out.append(.words(", ")) }
            out.append(account(a).map { .ref(a, $0) } ?? .words(a))
        }
        let followed = Set(github.follows).count
        if followed > 0 { out.append(.words(" · \(followed) repo\(followed == 1 ? "" : "s") followed")) }
        return out
    }

    /// A note's words with the @handle it names (the owner the App's link went to) as a link.
    static func noteParts(_ note: String) -> [RefWords.Part] {
        guard let at = note.range(of: #"@[a-z0-9][a-z0-9_-]*"#, options: .regularExpression) else { return [.words(note)] }
        let handle = String(note[at])
        return [.words(String(note[..<at.lowerBound])), .ref(handle, Ref.member(handle)), .words(String(note[at.upperBound...]))]
            .filter { if case .words(let w) = $0 { !w.isEmpty } else { true } }
    }

    /// A repo row's menu: the repo on GitHub, then each channel following it ("ch_3").
    static func repoTargets(_ repo: String, followedIn: [String], names: [String: String]) -> [RefTarget] {
        let page = account(repo).map { [RefTarget("\(repo) on GitHub", $0, symbol: "safari")] } ?? []
        return page + followedIn.compactMap { ch in
            guard let id = Int(ch.replacingOccurrences(of: "ch_", with: "")) else { return nil }
            return .oldChannel(id, name: "#" + (names[ch] ?? "channel \(id)"))
        }
    }

    /// An account's or a repo's page on GitHub: https://github.com/pointman-ai
    static func account(_ path: String) -> URL? {
        let p = path.trimmingCharacters(in: .whitespaces)
        guard !p.isEmpty, !p.contains(" ") else { return nil }
        return URL(string: "https://github.com/" + p)
    }
}

/// What GitHub links are now, for their pills (core's GetGithubLink): asked as the workspace's own
/// installation, so only for accounts it's installed on (anything else can't answer), at most once a
/// minute a link while it's on screen (ten for one that's settled), and kept on this device between
/// launches (github-links.json in the board's cache folder): after a launch every pill on screen was
/// plain until asked again, 13 asks in the sprint channel's first seconds (channel 6216).
///
/// Each link has a box of its own, so news of one link re-draws only the posts showing it. In one
/// shared dictionary, every answer re-laid out every pill post on screen, once per link asked: a
/// channel full of commit links did that dozens of times as it opened, and the Mac froze (channel 1018).
@MainActor
@Observable
final class GitHubLinkStates {
    @MainActor @Observable
    final class Box {
        var link: BoardV1.GitHubLink?
    }

    @ObservationIgnored private var boxes: [String: Box] = [:]
    @ObservationIgnored private var asked: [String: Date] = [:]
    /// where they're kept between launches, read on the first refresh
    @ObservationIgnored private var file: URL?
    @ObservationIgnored private var read = false
    @ObservationIgnored private var saving: Task<Void, Never>?
    /// links kept, the most recently asked
    static let most = 300

    struct Kept: Codable {
        var link: BoardV1.GitHubLink
        var asked: Date
        /// answers in a row with no checks (a commit's): `quiet`
        var quiet: Int?
    }
    /// a commit's answers in a row with no checks: after `quietAfter` it's taken as one without CI
    @ObservationIgnored private var quiet: [String: Int] = [:]
    static let quietAfter = 3

    /// Whether a link can wait ten minutes before it's asked again: settled (GitHub.settled), or a
    /// commit still without checks after three answers, about three minutes. The repos' commits mostly
    /// have none the GitHub App sees (9 Oct), so asking each every minute for checks that never come was
    /// ~10 calls a minute in a channel of them; one just pushed whose CI starts within that is still seen.
    func canWait(_ key: String) -> Bool {
        guard let live = boxes[key]?.link else { return false }
        if GitHub.settled(live) { return true }
        return live.kind == "commit" && live.checks == nil && (quiet[key] ?? 0) >= Self.quietAfter
    }
    @ObservationIgnored private var accounts: Task<Set<String>, Never>?
    @ObservationIgnored private var accountsAt = Date.distantPast

    func state(_ url: URL) -> BoardV1.GitHubLink? {
        GitHub.linkKey(url.absoluteString).flatMap { box($0.key).link }
    }

    /// What core said a link is now; only a change re-draws its posts.
    func record(_ live: BoardV1.GitHubLink, key: String) {
        let b = box(key)
        if b.link != live { b.link = live }
        quiet[key] = live.kind == "commit" && live.checks == nil ? (quiet[key] ?? 0) + 1 : 0
        saveSoon()
    }

    /// What this device kept from before, once per board: the pills show it at once, and a settled link
    /// isn't asked again until its ten minutes are up. Another board (signed in again) has its own file.
    func readKept(from file: URL?) {
        guard !read || file != self.file else { return }
        read = true
        self.file = file
        guard let file, let data = try? Data(contentsOf: file),
              let kept = try? JSONDecoder().decode([String: Kept].self, from: data) else { return }
        for (key, k) in kept where boxes[key]?.link == nil {
            box(key).link = k.link
            asked[key] = k.asked
            quiet[key] = k.quiet
        }
    }

    /// Written a moment after the last answer, off the main thread.
    private func saveSoon() {
        guard let file, saving == nil else { return }
        saving = Task { [weak self] in
            try? await Task.sleep(for: .seconds(3))
            guard let self else { return }
            self.saving = nil
            var kept: [String: Kept] = [:]
            for (key, b) in self.boxes {
                if let link = b.link { kept[key] = Kept(link: link, asked: self.asked[key] ?? Date(), quiet: self.quiet[key]) }
            }
            if kept.count > Self.most {
                for (old, _) in kept.sorted(by: { $0.value.asked > $1.value.asked }).dropFirst(Self.most) { kept[old] = nil }
            }
            await Task.detached(priority: .utility) {
                guard let data = try? JSONEncoder().encode(kept) else { return }
                try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
                try? data.write(to: file, options: [.atomic])
            }.value
        }
    }

    private func box(_ key: String) -> Box {
        if let b = boxes[key] { return b }
        let b = Box()
        boxes[key] = b
        return b
    }

    /// After connecting or disconnecting an account: which ones answer is asked again.
    func forgetAccounts() { accounts = nil }

    func refresh(_ urls: [URL], model: AppModel) async {
        let wanted = urls.compactMap { u in GitHub.linkKey(u.absoluteString).map { (u.absoluteString, $0) } }
        guard !wanted.isEmpty, let api = model.api else { return }
        readKept(from: model.disk?.folder.appending(path: "github-links.json"))
        let v1 = BoardV1(api)
        guard let ws = try? await model.workspaceID(v1) else { return }
        if accounts == nil || Date().timeIntervalSince(accountsAt) > 600 {
            accountsAt = Date()
            accounts = Task {
                guard let found = try? await v1.gitHubInstallations(in: ws) else { return [] }   // none, or a core without it
                return Set(found.filter { !$0.suspended }.map { $0.account.lowercased() })
            }
        }
        guard let installed = await accounts?.value, !installed.isEmpty else { return }
        for (url, link) in wanted where installed.contains(link.owner) {
            let wait: TimeInterval = canWait(link.key) ? 600 : 60
            if let at = asked[link.key], Date().timeIntervalSince(at) < wait { continue }
            asked[link.key] = Date()
            if let live = try? await v1.gitHubLink(url, in: ws) { record(live, key: link.key) }
        }
    }
}

/// A post's text with its GitHub links as pills, each showing what it is now once core says, and
/// asked again every minute while it's on screen; its workflows' links too (MB-657). `selectable` on the Mac, as a post's text is (the phone
/// copies a text whole, a pill's icon and no-break spaces with it: its post's menu has Copy Text).
struct LivePillText: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(AppModel.self) private var model: AppModel?
    let attributed: AttributedString
    var selectable = false
    /// its link h/l have ringed (the Mac's PostItems, MB-682)
    var ring: URL? = nil

    var body: some View {
        let dark = scheme == .dark
        let states = model?.gitHubLinks, flows = WorkflowStates.shared
        let text = PillText.text(attributed, dark: dark, live: { states?.state($0) }, flows: { flows.look(for: $0) },
                                 refs: { url, written in model?.refLook(url, written: written) }, ring: ring)
        Group {
            if selectable {
                text.textSelection(.enabled)
                    .backgroundPreferenceValue(Text.LayoutKey.self) { PillText.Backdrop(layouts: $0, dark: dark) }
            } else {
                text.textRenderer(PillText.Renderer(dark: dark))
            }
        }
        .task(id: attributed) {         // workflows' pills: what they are now, asked again while they show (MB-657)
            guard let model, !WorkflowRefs.links(in: attributed).isEmpty else { return }
            while !Task.isCancelled {
                await model.untilBack()
                await WorkflowStates.shared.refresh(model.api)
                try? await Task.sleep(for: .seconds(10))     // refresh asks the list at most each minute, or 10 s while one runs
            }
        }
        .task(id: attributed) {
            guard let model else { return }
            let urls = attributed.runs[\.link].compactMap { url, _ in url }
            guard urls.contains(where: { GitHub.linkKey($0.absoluteString) != nil }) else { return }
            while !Task.isCancelled {
                await model.untilBack()
                await model.gitHubLinks.refresh(urls, model: model)
                try? await Task.sleep(for: .seconds(60))
            }
        }
    }
}

// MARK: - Settings › Extensions › GitHub

struct GitHubSettingsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    @State private var app: BoardV1.GitHubApp?
    @State private var installations: [BoardV1.GitHubInstallation]?
    @State private var repos: [BoardV1.GitHubRepo]?
    @State private var follows: [BoardV1.GitHubFollow] = []
    @State private var failure: String?
    @State private var reposFailure: String?
    @State private var working: String?
    @State private var note: String?
    @State private var disconnecting: BoardV1.GitHubInstallation?
    @State private var query = ""
    @State private var missing = false

    var body: some View {
        Form {
            accounts
            if !(installations ?? []).isEmpty || !follows.isEmpty { reposSection }
        }
        .navigationTitle("GitHub")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        .refreshable { await load() }
        #else
        .formStyle(.grouped)
        #endif
        .task { await load() }
        // back from GitHub in the browser: see what was connected
        .onReceive(NotificationCenter.default.publisher(for: AppActivity.becameActive)) { _ in
            Task { await load() }
        }
        .confirmationDialog("Disconnect \(disconnecting?.account ?? "")?", isPresented: Binding(
            get: { disconnecting != nil }, set: { if !$0 { disconnecting = nil } }), titleVisibility: .visible) {
            if let i = disconnecting {
                Button("Disconnect", role: .destructive) { Task { await disconnect(i) } }
            }
        } message: {
            Text("Its repos stop posting here, and channels can't follow them. The App stays installed on GitHub until you uninstall it there.")
        }
    }

    private var guest: Bool { model.workspaceRole == "guest" }

    // MARK: accounts

    @ViewBuilder private var accounts: some View {
        Section {
            if missing {
                Text("This board's core doesn't have the GitHub App yet.").foregroundStyle(.secondary)
            } else if let failure {
                Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                Button("Try Again") { Task { await load() } }
            } else if let installations {
                ForEach(installations, id: \.id) { i in installationRow(i) }
                if app == nil && installations.isEmpty {
                    makeApp
                } else if !guest {
                    connect
                }
            } else {
                HStack(spacing: Space.s) { MarkLoader().controlSize(.small); Text("Loading…").foregroundStyle(.secondary) }
            }
            if let working {
                Text(working).font(.caption).foregroundStyle(.secondary)
            }
            if let note {
                RefWords(GitHub.noteParts(note)).font(.caption).foregroundStyle(.secondary)   // "Sent @owner…": they open (MB-660)
            }
        } header: {
            Text("Accounts")
        } footer: {
            if app != nil || !(installations ?? []).isEmpty {
                Text("Connect opens GitHub: pick an account or organisation and its repos, then sign in, so core knows it's yours.")
            }
        }
    }

    private func installationRow(_ i: BoardV1.GitHubInstallation) -> some View {
        HStack(spacing: Space.m) {
            Image(systemName: i.accountKind == "organization" ? "building.2" : "person.crop.circle")
                .foregroundStyle(.secondary).frame(width: 24)
            VStack(alignment: .leading, spacing: 2) {
                if let page = GitHub.account(i.account) {
                    RefLink(i.account, page)                            // the account on GitHub (MB-660)
                } else {
                    Text(i.account)
                }
                if i.suspended {
                    Text("Suspended on GitHub: nothing posts").font(.caption.weight(.medium)).foregroundStyle(Tone.needsYou)
                } else {
                    Text(GitHub.covers(i)).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: Space.s)
            #if os(macOS)
            if model.canEditAgents {
                Button("Disconnect…") { disconnecting = i }.buttonStyle(.borderless)
            }
            #endif
        }
        .accessibilityElement(children: .combine)
        #if os(iOS)
        .swipeActions {
            if model.canEditAgents {
                Button("Disconnect", role: .destructive) { disconnecting = i }
            }
        }
        #endif
        .contextMenu {
            RefMenuItems(GitHub.account(i.account).map { [RefTarget("\(i.account) on GitHub", $0, symbol: "safari")] } ?? [])
            if model.canEditAgents {
                Button("Disconnect \(i.account)", role: .destructive) { disconnecting = i }
            }
        }
    }

    /// Before the App exists: the owner makes it once (core DMs them a one-time link); anyone else
    /// asking sends the owner that link.
    @ViewBuilder private var makeApp: some View {
        VStack(alignment: .leading, spacing: Space.xs) {
            Text("Not set up yet")
            Text("The board's GitHub App is made once, on GitHub. Then any repo or whole account connects in one tap.")
                .font(.caption).foregroundStyle(.secondary)
        }
        if !guest {
            Button(model.canEditAgents ? "Make the GitHub App" : "Ask the Owner to Make It") { Task { await offer() } }
                .disabled(working != nil)
        }
    }

    @ViewBuilder private var connect: some View {
        Button {
            Task { await open(signIn: false) }
        } label: {
            Label((installations ?? []).isEmpty ? "Connect GitHub" : "Connect Another Account", systemImage: "plus")
        }
        .disabled(working != nil)
        Button("Installed on GitHub already? Sign in to connect it") { Task { await open(signIn: true) } }
            .font(.callout)
            .disabled(working != nil)
    }

    // MARK: repos

    private var reposSection: some View {
        Section {
            if let reposFailure {
                Label(reposFailure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                Button("Try Again") { Task { await loadRepos() } }
            } else if let shown = shownRepos {
                if (repos ?? []).count > 8 {
                    TextField("Find a repo", text: $query)
                        .textFieldStyle(.roundedBorder)
                        #if os(iOS)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                        #endif
                }
                ForEach(shown, id: \.repo) { r in repoRow(r) }
                if shown.isEmpty {
                    Text(query.isEmpty ? "No repos yet: pick some on GitHub." : "None match.").foregroundStyle(.secondary)
                }
            } else {
                HStack(spacing: Space.s) { MarkLoader().controlSize(.small); Text("Asking GitHub…").foregroundStyle(.secondary) }
            }
        } header: {
            Text("Repos")
        } footer: {
            Text("A repo's PRs, reviews, CI, issues and releases post in the channels following it, a thread per PR.")
        }
    }

    /// The installations' repos, with repos followed some other way (a plain webhook) too, so they
    /// can be stopped here.
    private var shownRepos: [BoardV1.GitHubRepo]? {
        guard let repos else { return nil }
        let have = Set(repos.map { $0.repo.lowercased() })
        var extra: [String: [String]] = [:]
        for f in follows where !have.contains(f.repo.lowercased()) { extra[f.repo, default: []].append(f.oldChannel) }
        let all = repos + extra.map { BoardV1.GitHubRepo(account: String($0.key.split(separator: "/").first ?? ""),
                                                         followedIn: $0.value, isPrivate: false, repo: $0.key) }
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        return GitHub.ordered(q.isEmpty ? all : all.filter { $0.repo.lowercased().contains(q) })
    }

    private var oldChannelNames: [String: String] {
        Dictionary(model.oldChannels.map { ("ch_\($0.id)", $0.name ?? $0.title) }, uniquingKeysWith: { a, _ in a })
    }

    private func repoRow(_ r: BoardV1.GitHubRepo) -> some View {
        NavigationLink {
            oldGitHubRepoChannels(repo: r.repo, followedIn: r.followedIn, canChange: !guest) { oldChannel, on in
                try await setFollow(r.repo, oldChannel, on)
            }
        } label: {
            HStack(spacing: Space.m) {
                Image(systemName: r.isPrivate ? "lock" : "book.closed").foregroundStyle(.secondary).frame(width: 24)
                    .accessibilityLabel(r.isPrivate ? "Private" : "Public")
                VStack(alignment: .leading, spacing: 2) {
                    Text(r.repo.split(separator: "/").last.map(String.init) ?? r.repo)
                    Text(r.account + " · " + GitHub.oldChannels(r.followedIn, names: oldChannelNames))
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            .accessibilityElement(children: .combine)
        }
        // the row opens which channels follow it; its menu opens the repo on GitHub and each of those channels (MB-660)
        .contextMenu { RefMenuItems(GitHub.repoTargets(r.repo, followedIn: r.followedIn, names: oldChannelNames)) }
    }

    // MARK: loading and changes

    private func load() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            async let status = v1.gitHubStatus()
            async let found = v1.gitHubInstallations(in: ws)
            async let followed = v1.gitHubFollows(in: ws)
            let (s, i, f) = try await (status, found, followed)
            app = s.app
            if installations.map({ $0.map(\.id) }) != i.map(\.id) { model.gitHubLinks.forgetAccounts() }
            installations = i
            follows = f
            failure = nil
            if !i.isEmpty || !f.isEmpty { await loadRepos() }
        } catch let e as BoardV1.Failure where e.status == 404 {
            missing = true
        } catch {
            failure = LoadFailure.line("Can't load GitHub", error)
        }
    }

    private func loadRepos() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            repos = (installations ?? []).isEmpty ? [] : try await v1.gitHubRepos(in: ws)
            reposFailure = nil
        } catch {
            reposFailure = LoadFailure.line("Can't ask GitHub for the repos", error)
        }
    }

    private func offer() async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        working = "Asking core…"
        defer { working = nil }
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            let to = try await v1.offerGitHubApp(in: ws)
            note = to == "@\(model.me?.handle ?? "")"
                ? "Sent you a one-time link in a DM: open it and tap Create on GitHub."
                : "Sent \(to) a one-time link to make it."
        } catch {
            note = LoadFailure.line("Didn't go through", error)
        }
    }

    /// Opens a one-time GitHub link in the browser: install the App, or sign in to connect one.
    private func open(signIn: Bool) async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        working = "Opening GitHub…"
        defer { working = nil }
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            let links = try await v1.gitHubInstallLinks(in: ws)
            guard let url = URL(string: signIn ? links.connectURL : links.url) else { return }
            note = "Finish on GitHub, then come back here."
            openURL(url)
        } catch {
            note = LoadFailure.line("Couldn't connect", error)
        }
    }

    private func disconnect(_ i: BoardV1.GitHubInstallation) async {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        working = "Disconnecting \(i.account)…"
        defer { working = nil }
        do {
            guard let ws = try await model.workspaceID(v1) else { return }
            try await v1.disconnectGitHub(i.id, in: ws)
            note = nil
            await load()
        } catch {
            note = LoadFailure.line("Didn't go through", error)
        }
    }

    /// A channel starts or stops following a repo; the list then shows it.
    private func setFollow(_ repo: String, _ oldChannel: String, _ on: Bool) async throws {
        guard let api = model.api else { return }
        let v1 = BoardV1(api)
        guard let ws = try await model.workspaceID(v1) else { return }
        if on {
            follows.append(try await v1.follow(repo, in: oldChannel, ws: ws))
        } else {
            for f in follows where f.repo.lowercased() == repo.lowercased() && f.oldChannel == oldChannel {
                try await v1.unfollow(f.id, in: ws)
            }
            follows.removeAll { $0.repo.lowercased() == repo.lowercased() && $0.oldChannel == oldChannel }
        }
        repos = repos?.map { r in
            guard r.repo.lowercased() == repo.lowercased() else { return r }
            var r = r
            r.followedIn = on ? Array(Set(r.followedIn + [oldChannel])).sorted() : r.followedIn.filter { $0 != oldChannel }
            return r
        }
    }
}

/// The channels a repo posts in: tap one to follow or stop.
struct oldGitHubRepoChannels: View {
    @Environment(AppModel.self) private var model
    let repo: String
    @State var followedIn: [String]
    var canChange = true
    let change: (_ oldChannel: String, _ on: Bool) async throws -> Void
    @State private var working: String?
    @State private var failure: String?

    var body: some View {
        Form {
            Section {
                ForEach(model.oldChannels.filter { $0.kind == "channel" }) { c in
                    let id = "ch_\(c.id)"
                    let on = followedIn.contains(id)
                    Button {
                        Task { await toggle(id, !on) }
                    } label: {
                        HStack {
                            Text("#" + (c.name ?? c.title)).foregroundStyle(.primary)
                            Spacer()
                            if working == id {
                                MarkLoader().controlSize(.small)
                            } else if on {
                                Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!canChange || working != nil)
                    .accessibilityAddTraits(on ? .isSelected : [])
                    .contextMenu { RefMenuItems([.oldChannel(c.id, name: "#" + (c.name ?? c.title))]) }   // a tap follows; this opens it (MB-660)
                }
                if let failure {
                    Label(failure, systemImage: "exclamationmark.triangle").foregroundStyle(Tone.needsYou)
                }
            } header: {
                Text("Channels following it")
            } footer: {
                Text("Its PRs, reviews, CI, issues and releases post in each, a thread per PR. Nothing from GitHub can @mention an agent.")
            }
        }
        .navigationTitle(repo.split(separator: "/").last.map(String.init) ?? repo)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #else
        .formStyle(.grouped)
        #endif
    }

    private func toggle(_ oldChannel: String, _ on: Bool) async {
        working = oldChannel
        defer { working = nil }
        do {
            try await change(oldChannel, on)
            followedIn = on ? followedIn + [oldChannel] : followedIn.filter { $0 != oldChannel }
            failure = nil
        } catch {
            failure = LoadFailure.line("Didn't go through", error)
        }
    }
}
