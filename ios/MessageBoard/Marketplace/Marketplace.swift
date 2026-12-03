import Foundation

// The extensions marketplace (James, channel 9921 [12540]: a viewer, search and manager like VS Code's): one index of
// every Pointman extension on GitHub, on api.pointman.ai, which the apps browse and install from and pointman.ai's
// pages read too. The shapes are the spec's (docs/dev/marketplace.md, patchbay [12554]; `manifest` as mktindex sends
// it, [12569]). Public, no sign-in: plain requests to the index, never core's token. Installing goes through the
// workspace's own routes. Shared with the Mac.

enum Marketplace {
    /// Where the index is unless a setting says otherwise (`app.marketplace.url`).
    static let defaultBase = URL(string: "https://api.pointman.ai")!

    /// An extension's tier: who vouches for it. A tier this app doesn't know draws no badge and installs as
    /// community does (not yet).
    enum Tier: String, CaseIterable, Hashable {
        case official, verified, community

        /// its badge: official ones "Official" (with Pointman's mark), verified "✓ Verified", community none
        var badge: String? {
            switch self {
            case .official: "Official"
            case .verified: "✓ Verified"
            case .community: nil
            }
        }

        /// its chip in Browse
        var chip: String {
            switch self {
            case .official: "Official"
            case .verified: "Verified"
            case .community: "Community"
            }
        }
    }

    /// The kinds Browse's chips filter by, with their words: what an extension is (`kind`), then what it offers
    /// (`kinds`). The `kind` filter matches either.
    static let kinds: [(id: String, label: String)] = [
        ("pane", "Panes"), ("mcp", "MCP servers"), ("behavior", "Behaviours"), ("configuration", "Configuration"), ("harness", "Harnesses"),
        ("commands", "Commands"), ("video", "Video"), ("board", "Boards"), ("today", "Today"), ("links", "Links"),
        ("process", "Processes"), ("core", "In core"), ("profile", "Profiles"),
    ]

    enum Sort: String, CaseIterable, Hashable {
        case relevance, popular, updated, name

        var label: String {
            switch self {
            case .relevance: "Relevance"
            case .popular: "Popular"
            case .updated: "Updated"
            case .name: "Name"
            }
        }
    }

    // MARK: what the index sends

    /// One extension in a list (`GET /v1/marketplace/extensions`).
    struct Card: Decodable, Hashable, Identifiable {
        /// unique across the index: the first publisher to claim an id keeps it
        let id: String
        /// the GitHub account
        let publisher: String
        let name: String
        /// owner/repo on GitHub
        let repo: String
        let summary: String
        /// its newest release's
        let version: String
        let tierName: String
        let kind: String
        let kinds: [String]
        let publisherName: String?
        let publisherAvatar: String?
        let platforms: [String]
        /// null: the apps draw a monogram
        let icon: String?
        let stars: Int
        let updatedAt: String?
        /// the CLI's line, as the index sends it
        let install: String?

        enum CodingKeys: String, CodingKey {
            case id, publisher, name, repo, summary, version, kind, kinds, platforms, icon, stars, install
            case tierName = "tier", publisherName = "publisher_name", publisherAvatar = "publisher_avatar", updatedAt = "updated_at"
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            publisher = try c.decode(String.self, forKey: .publisher)
            name = try c.decodeIfPresent(String.self, forKey: .name) ?? id
            repo = try c.decodeIfPresent(String.self, forKey: .repo) ?? "\(publisher)/pointman-\(id)"
            summary = try c.decodeIfPresent(String.self, forKey: .summary) ?? ""
            version = try c.decodeIfPresent(String.self, forKey: .version) ?? ""
            tierName = try c.decodeIfPresent(String.self, forKey: .tierName) ?? Tier.community.rawValue
            kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
            kinds = try c.decodeIfPresent([String].self, forKey: .kinds) ?? []
            publisherName = try c.decodeIfPresent(String.self, forKey: .publisherName)
            publisherAvatar = try c.decodeIfPresent(String.self, forKey: .publisherAvatar)
            platforms = try c.decodeIfPresent([String].self, forKey: .platforms) ?? []
            icon = try c.decodeIfPresent(String.self, forKey: .icon)
            stars = try c.decodeIfPresent(Int.self, forKey: .stars) ?? 0
            updatedAt = try c.decodeIfPresent(String.self, forKey: .updatedAt)
            install = try c.decodeIfPresent(String.self, forKey: .install)
        }

        var tier: Tier? { Tier(rawValue: tierName) }

        /// "pointman-ai/cam": its page's address, in the deep link too
        var path: String { "\(publisher)/\(id)" }

        /// who publishes it, in words: its name, else the account
        var by: String { publisherName.flatMap { $0.isEmpty ? nil : $0 } ?? publisher }

        var updated: Date? { updatedAt.flatMap(Marketplace.date) }

        /// The letters drawn where it has no icon: its name's first letters, two at most ("Camera" C, "Dark Sky" DS).
        var monogram: String { Marketplace.monogram(name, id: id) }
    }

    /// The letters drawn where an extension has no icon (a card's, or an installed one the index doesn't have): its
    /// name's first letters, two at most ("Camera" C, "Dark Sky" DS), else its id's first.
    static func monogram(_ name: String, id: String) -> String {
        let words = name.split(whereSeparator: { !$0.isLetter && !$0.isNumber })
        let letters = words.prefix(2).compactMap(\.first).map { String($0).uppercased() }
        return letters.isEmpty ? String(id.prefix(1)).uppercased() : letters.joined()
    }

    /// A publisher's cards (`GET /v1/marketplace/publishers/{publisher}`): where an installed one's card comes from.
    struct Publisher: Decodable, Hashable {
        let extensions: [Card]

        enum CodingKeys: String, CodingKey { case extensions }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            extensions = try c.decodeIfPresent([Card].self, forKey: .extensions) ?? []
        }
    }

    /// A page of cards, 30 at a time, and the cursor to the next (none: the last page).
    struct Page: Decodable, Hashable {
        let items: [Card]
        let next: String?
    }

    /// An extension's page (`GET /v1/marketplace/extensions/{publisher}/{id}`): the card and the rest.
    struct Detail: Decodable, Hashable {
        let card: Card
        /// the tag's README as markdown, its links and images absolute
        let readme: String
        let manifest: Manifest
        /// newest first
        let versions: [Version]
        let license: String?
        let homepage: String?
        let keywords: [String]

        enum CodingKeys: String, CodingKey { case readme, manifest, versions, license, homepage, keywords }

        init(from decoder: Decoder) throws {
            card = try Card(from: decoder)
            let c = try decoder.container(keyedBy: CodingKeys.self)
            readme = try c.decodeIfPresent(String.self, forKey: .readme) ?? ""
            manifest = try c.decodeIfPresent(Manifest.self, forKey: .manifest) ?? Manifest()
            versions = try c.decodeIfPresent([Version].self, forKey: .versions) ?? []
            license = try c.decodeIfPresent(String.self, forKey: .license).flatMap { $0.isEmpty ? nil : $0 }
            homepage = try c.decodeIfPresent(String.self, forKey: .homepage).flatMap { $0.isEmpty ? nil : $0 }
            keywords = try c.decodeIfPresent([String].self, forKey: .keywords) ?? []
        }
    }

    struct Version: Decodable, Hashable {
        let version: String
        let tag: String
        let releasedAt: String?
        /// the release's text, as markdown
        let notes: String

        enum CodingKeys: String, CodingKey { case version, tag, notes, releasedAt = "released_at" }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            version = try c.decode(String.self, forKey: .version)
            tag = try c.decodeIfPresent(String.self, forKey: .tag) ?? "v\(version)"
            releasedAt = try c.decodeIfPresent(String.self, forKey: .releasedAt)
            notes = try c.decodeIfPresent(String.self, forKey: .notes) ?? ""
        }

        var released: Date? { releasedAt.flatMap(Marketplace.date) }
    }

    /// The parts of its extension.toml people choose by: what the trust card shows before Install.
    struct Manifest: Decodable, Hashable {
        var commands: [Command] = []
        var panes: [Pane] = []
        /// its settings, a JSON Schema (type object)
        var settings: JSONValue = .object([:])
        /// its accounts, by title (never their values)
        var credentials: [Credential] = []
        var permissions = Permissions()
        /// the harnesses its guidance or sessions are for (claude, codex, gemini)
        var harnesses: [String] = []
        var links: [Link] = []

        struct Command: Decodable, Hashable { let kind: String; let title: String }
        struct Pane: Decodable, Hashable { let id: String; let title: String; let format: String }
        struct Credential: Decodable, Hashable { let title: String }
        struct Link: Decodable, Hashable { let kind: String; let match: String }

        struct Permissions: Decodable, Hashable {
            var network = false
            /// vault secrets it may use, as the manifest says: `cam.*` every name under cam., `cam.key` one
            var secrets: [String] = []
            /// Claude Code permission rules every run on its node gets
            var rules: [String] = []
            var folders: [String] = []
            var drivesApps: [String] = []
            var gpu = false
            /// it may read its node's agents and their sessions (channel 6914 [15602])
            var agents = false
            /// it may post text in a channel as its machine
            var post = false
            /// it reads the board's posts, as its robot member sees them (EXT-151)
            var read = false

            enum CodingKeys: String, CodingKey { case network, secrets, rules, folders, gpu, agents, post, read, drivesApps = "drives_apps" }

            init() {}

            init(from decoder: Decoder) throws {
                let c = try decoder.container(keyedBy: CodingKeys.self)
                network = try c.decodeIfPresent(Bool.self, forKey: .network) ?? false
                secrets = try c.decodeIfPresent([String].self, forKey: .secrets) ?? []
                rules = try c.decodeIfPresent([String].self, forKey: .rules) ?? []
                folders = try c.decodeIfPresent([String].self, forKey: .folders) ?? []
                drivesApps = try c.decodeIfPresent([String].self, forKey: .drivesApps) ?? []
                gpu = try c.decodeIfPresent(Bool.self, forKey: .gpu) ?? false
                agents = try c.decodeIfPresent(Bool.self, forKey: .agents) ?? false
                post = try c.decodeIfPresent(Bool.self, forKey: .post) ?? false
                read = try c.decodeIfPresent(Bool.self, forKey: .read) ?? false
            }

            /// Whether it asks for anything past its own folder.
            var asksForNothing: Bool {
                !network && !gpu && !agents && !post && !read && secrets.isEmpty && rules.isEmpty && folders.isEmpty && drivesApps.isEmpty
            }
        }

        enum CodingKeys: String, CodingKey { case commands, panes, settings, credentials, permissions, harnesses, links }

        init() {}

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            commands = try c.decodeIfPresent([Command].self, forKey: .commands) ?? []
            panes = try c.decodeIfPresent([Pane].self, forKey: .panes) ?? []
            settings = try c.decodeIfPresent(JSONValue.self, forKey: .settings) ?? .object([:])
            credentials = try c.decodeIfPresent([Credential].self, forKey: .credentials) ?? []
            permissions = try c.decodeIfPresent(Permissions.self, forKey: .permissions) ?? Permissions()
            harnesses = try c.decodeIfPresent([String].self, forKey: .harnesses) ?? []
            links = try c.decodeIfPresent([Link].self, forKey: .links) ?? []
        }

        /// Its settings' names, by key (a JSON object keeps no order): each property's title, else its key.
        var settingTitles: [String] {
            guard let props = settings.object?["properties"]?.object else { return [] }
            return props.keys.sorted().map { key in props[key]?.object?["title"]?.string ?? Self.words(key) }
        }

        /// A setting's key as words, where it has no title: "check_minutes" → "Check minutes".
        static func words(_ key: String) -> String {
            let spaced = key.replacingOccurrences(of: "_", with: " ").replacingOccurrences(of: "-", with: " ")
            return spaced.prefix(1).uppercased() + spaced.dropFirst()
        }
    }

    // MARK: asking

    /// What Browse asks for: words, tiers (none: every one), a kind, a sort (none: the index's default,
    /// relevance with words and updated without) and the cursor of the page before.
    struct Query: Hashable {
        var q = ""
        var tiers: Set<Tier> = []
        var kind: String? = nil
        var sort: Sort? = nil
        var cursor: String? = nil

        /// The sort the index uses for this query.
        var sorting: Sort { sort ?? (words.isEmpty ? .updated : .relevance) }

        var words: String { q.trimmingCharacters(in: .whitespacesAndNewlines) }

        /// The query's parameters, in the spec's order, the empty ones left out.
        var items: [URLQueryItem] {
            var items: [URLQueryItem] = []
            if !words.isEmpty { items.append(URLQueryItem(name: "q", value: words)) }
            if !tiers.isEmpty {
                let joined = Tier.allCases.filter(tiers.contains).map(\.rawValue).joined(separator: ",")
                items.append(URLQueryItem(name: "tier", value: joined))
            }
            if let kind, !kind.isEmpty { items.append(URLQueryItem(name: "kind", value: kind)) }
            if let sort { items.append(URLQueryItem(name: "sort", value: sort.rawValue)) }
            if let cursor, !cursor.isEmpty { items.append(URLQueryItem(name: "cursor", value: cursor)) }
            return items
        }

        /// The same query from its first page.
        var first: Query {
            var q = self
            q.cursor = nil
            return q
        }
    }

    /// The index's routes from its base (api.pointman.ai, or the setting's).
    struct Routes: Hashable {
        let base: URL

        func list(_ query: Query) -> URL {
            var c = URLComponents(url: base.appendingPathComponent("v1/marketplace/extensions"), resolvingAgainstBaseURL: false)!
            let items = query.items
            c.queryItems = items.isEmpty ? nil : items
            // a `+` in the words is a space to most servers' form decoding: send it as %2B
            c.percentEncodedQuery = c.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
            return c.url!
        }

        func detail(_ publisher: String, _ id: String) -> URL {
            base.appendingPathComponent("v1/marketplace/extensions").appendingPathComponent(publisher).appendingPathComponent(id)
        }

        func publisher(_ publisher: String) -> URL {
            base.appendingPathComponent("v1/marketplace/publishers").appendingPathComponent(publisher)
        }
    }

    /// Something the index couldn't give: its status and words.
    struct Failure: Error, Equatable {
        let status: Int
        let message: String
    }

    /// Asks the index. `fetch` is URLSession's in the apps, a stand-in's in tests.
    struct Client {
        let routes: Routes
        var fetch: @Sendable (URLRequest) async throws -> (Data, URLResponse) = { try await URLSession.shared.data(for: $0) }

        init(base: URL, fetch: (@Sendable (URLRequest) async throws -> (Data, URLResponse))? = nil) {
            routes = Routes(base: base)
            if let fetch { self.fetch = fetch }
        }

        func page(_ query: Query) async throws -> Page {
            try await get(routes.list(query))
        }

        func detail(_ publisher: String, _ id: String) async throws -> Detail {
            try await get(routes.detail(publisher, id))
        }

        func publisher(_ publisher: String) async throws -> Publisher {
            try await get(routes.publisher(publisher))
        }

        private func get<T: Decodable>(_ url: URL) async throws -> T {
            var request = URLRequest(url: url, timeoutInterval: 20)
            request.setValue("application/json", forHTTPHeaderField: "Accept")
            let (data, response) = try await fetch(request)
            let status = (response as? HTTPURLResponse)?.statusCode ?? 200
            guard (200..<300).contains(status) else {
                let said = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])
                    .flatMap { ($0["message"] ?? $0["detail"]) as? String }
                throw Failure(status: status, message: said ?? (status == 404 ? "Not in the marketplace." : "The marketplace answered \(status)."))
            }
            return try JSONDecoder().decode(T.self, from: data)
        }
    }

    // MARK: links

    /// A link the manager opens: `pointman://extensions` (Browse) or `pointman://extensions/{publisher}/{id}`, that
    /// extension's page (the website's Open in Pointman). Nil for any other link, and for a page's address that isn't one.
    struct Link: Equatable {
        /// `publisher/id`; nil: Browse
        let page: String?

        init?(_ url: URL) {
            guard AppModel.schemes.contains(url.scheme?.lowercased() ?? ""), url.host?.lowercased() == "extensions" else { return nil }
            let parts = url.path.split(separator: "/").map(String.init)
            if parts.isEmpty {
                page = nil
                return
            }
            let path = parts.count == 2 ? "\(parts[0])/\(parts[1].lowercased())" : ""
            guard Marketplace.validPath(path) else { return nil }
            page = path
        }
    }

    static func link(_ publisher: String, _ id: String) -> URL {
        URL(string: "pointman://extensions/\(publisher)/\(id)")!
    }

    // MARK: in this workspace

    /// Where a card stands in the workspace: not on it, on it, or on it at an older version than the index's.
    enum Standing: Hashable {
        case available
        case installed(String)
        case update(from: String, to: String)

        var isInstalled: Bool { self != .available }
    }

    /// The workspace's own record of a card's extension, by id (unique across the index), if it has one: a packaged one
    /// (or a harness, for a harness's card), never an MCP server made here that happens to share the name (`linear`).
    static func record(_ card: Card, in list: [BoardV1.Extension]?) -> BoardV1.Extension? {
        (list ?? []).first { e in
            guard e.id == card.id else { return false }
            switch e.kind ?? "extension" {
            case "extension", "behaviour", "configuration", "profile": return true
            case "harness": return card.kind == "harness"
            default: return false
            }
        }
    }

    /// Installed means on a node, or in core; Update, when a machine it's on has an older version than the index's
    /// newest (the oldest machine's decides), or the catalogue's is older where no node says.
    static func standing(_ card: Card, in list: [BoardV1.Extension]?) -> Standing {
        guard let e = record(card, in: list) else { return .available }
        let on = ExtensionList.installedOn(e)
        guard !on.isEmpty || ExtensionList.runsInCore(e) || e.state == "ready" else { return .available }
        let have = lowest(e) ?? e.version
        return older(have, than: card.version) ? .update(from: have, to: card.version) : .installed(have)
    }

    /// A page's versions, as its header says them: the index's newest, or what's installed ("0.4.1 installed") and the
    /// newer release beside it ("0.4.2 available"); never a newest older than what the machines run.
    static func versions(_ card: Card, _ standing: Standing) -> [String] {
        switch standing {
        case .available: [card.version].filter { !$0.isEmpty }
        case .installed(let have): have.isEmpty ? [] : ["\(have) installed"]
        case .update(let from, let to): ["\(from) installed", "\(to) available"]
        }
    }

    /// Whether version `a` comes before `b`, part by part as numbers ("0.9.0" before "0.10.0"); a prerelease
    /// ("1.0.0-rc1") before its release. Something that isn't a version comes before nothing.
    static func older(_ a: String, than b: String) -> Bool {
        func parts(_ v: String) -> (nums: [Int], pre: String)? {
            let s = v.hasPrefix("v") ? String(v.dropFirst()) : v
            let split = s.split(separator: "-", maxSplits: 1)
            guard let core = split.first else { return nil }
            let nums = core.split(separator: ".").map { Int($0) }
            guard !nums.isEmpty, nums.allSatisfy({ $0 != nil }) else { return nil }
            return (nums.compactMap { $0 }, split.count > 1 ? String(split[1]) : "")
        }
        guard let x = parts(a), let y = parts(b) else { return false }
        for i in 0..<max(x.nums.count, y.nums.count) {
            let p = i < x.nums.count ? x.nums[i] : 0, q = i < y.nums.count ? y.nums[i] : 0
            if p != q { return p < q }
        }
        if x.pre.isEmpty != y.pre.isEmpty { return !x.pre.isEmpty }
        return x.pre < y.pre
    }

    /// Whether Install asks first: a community one (or a tier this app doesn't know), its publisher not verified by
    /// Pointman. An owner or admin confirms the warning, which sends `allow_unverified` (James, channel 9921 [12616];
    /// docs/dev/marketplace.md, "Installing from it").
    static func unverified(_ card: Card) -> Bool { card.tier != .official && card.tier != .verified }

    /// on its page, under Install
    static let unverifiedNote = "Unverified publisher: Pointman hasn't checked it"

    /// The warning confirmed before it installs. It names the GitHub account, never the name its publisher gave
    /// themselves (anyone can call themselves Pointman).
    static func warning(_ card: Card) -> String {
        "\(card.publisher) on GitHub isn't a publisher Pointman has verified, and nobody here has checked \(card.name). "
            + "Installed, it runs on the machines you picked with what its card lists. Install it only if you trust \(card.publisher)."
    }

    // MARK: dates

    private static let iso: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f
    }()
    private static let isoFraction: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    static func date(_ s: String) -> Date? { iso.date(from: s) ?? isoFraction.date(from: s) }
}
