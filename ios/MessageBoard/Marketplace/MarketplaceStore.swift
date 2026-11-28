import Foundation
import Observation

// What the extensions manager shows and does (James, channel 9921 [12540]): Browse's query and its pages of cards,
// the pages opened, and installs. Installing goes through the workspace's own routes: the repo into its catalogue
// (POST …/extensions {repo}), then onto the nodes picked (every one by default), followed until the nodes say so,
// as Settings › Extensions follows an Add. Update and Remove are core's calls too. Shared with the Mac.

extension Marketplace {
    /// The index's address: the `MarketplaceURL` setting (a stand-in's, until api.pointman.ai serves it), else
    /// api.pointman.ai.
    static var base: URL {
        guard let s = UserDefaults.standard.string(forKey: "MarketplaceURL"), let url = URL(string: s),
              url.scheme == "https" || url.scheme == "http" else { return defaultBase }
        return url
    }
}

@MainActor @Observable
final class MarketplaceStore {
    /// what the search asks for (its cursor unused: `more()` keeps its own)
    var query = Marketplace.Query()
    /// Browse: the marketplace's list without words, asked for (its chip, B on the Mac). Otherwise the manager lists
    /// only what's installed until something's searched, as VS Code's does (James, channel 9921 [21896]).
    var browsing = false
    private(set) var cards: [Marketplace.Card] = []
    /// the next page's cursor; nil: no more
    private(set) var next: String?
    private(set) var loading = false
    /// why the list couldn't load
    private(set) var failure: String?
    /// the query `cards` answers (nil: nothing asked yet)
    private(set) var answered: Marketplace.Query?
    /// pages by `publisher/id`, once loaded
    private(set) var details: [String: Marketplace.Detail] = [:]
    private(set) var detailFailures: [String: String] = [:]
    /// how many times `refresh()` asked again: a page showing reads itself again on each
    private(set) var round = 0
    /// what's happening to an extension, by id: "Adding to the workspace…"
    private(set) var working: [String: String] = [:]
    /// how its last Install, Update or Remove went, by id, while it isn't working
    private(set) var outcome: [String: Outcome] = [:]
    /// the cards of the publishers of what's installed, by id (unique across the index): the installed rows' icons
    /// and updates, matched by `card(for:)`
    private(set) var owned: [String: Marketplace.Card] = [:]

    struct Outcome: Hashable {
        let text: String
        let failed: Bool
    }

    /// An Install waiting on the unverified publisher's warning (the manager asks): a community card's, or one core
    /// answered 409 `unverified_publisher` for (the index's tier changed since Browse loaded).
    var asking: Asking?

    struct Asking: Hashable {
        let card: Marketplace.Card
        let nodes: McpScope
    }

    @ObservationIgnored private let fixed: Marketplace.Client?
    @ObservationIgnored private var searching: Task<Void, Never>?
    /// pages loaded before the last `refresh()`, each read again when it next shows
    @ObservationIgnored private var stale: Set<String> = []
    /// publishers whose cards `owned` has (or is asking for)
    @ObservationIgnored private var ownedFrom: Set<String> = []
    /// how long a follow waits between reads of the workspace's list, and how many reads
    @ObservationIgnored var followEvery: Duration = .seconds(3)
    @ObservationIgnored var followReads = 20

    /// `client`: a stand-in's (tests); else the index at `Marketplace.base` as it is at each request.
    init(client: Marketplace.Client? = nil) {
        fixed = client
    }

    var client: Marketplace.Client { fixed ?? Marketplace.Client(base: Marketplace.base) }

    // MARK: searching

    /// Whether the manager shows the marketplace's list rather than what's installed: words typed, a tier or kind
    /// picked, or Browse.
    var isSearching: Bool { browsing || !query.words.isEmpty || !query.tiers.isEmpty || query.kind != nil }

    /// The first page for `query`, after `wait` (typing: the words settle first). A newer search cancels this one.
    /// Nothing searched: no list, and none asked for.
    func search(after wait: Duration = .zero) {
        searching?.cancel()
        guard isSearching else { return forget() }
        let asked = query.first
        searching = Task {
            if wait > .zero { try? await Task.sleep(for: wait) }
            guard !Task.isCancelled else { return }
            await load(asked, more: false)
        }
    }

    /// Browse: the marketplace's list without words, in the sort picked.
    func browse() {
        browsing = true
        search()
    }

    /// The search, its filters and Browse cleared: the manager lists what's installed again (the sort stays).
    func clear() {
        query = Marketplace.Query(sort: query.sort)
        browsing = false
        search()
    }

    /// No list: what was found goes, so the next search doesn't show it first.
    private func forget() {
        cards = []
        next = nil
        answered = nil
        failure = nil
        loading = false
    }

    /// Everything again, as the index has it now (the manager showing again, or the app back in front: a release out
    /// since it last asked, James, channel 9921 [14478]): the list for the search in force (if any), as many cards as
    /// it showed, and the pages loaded, each read again when it shows (`round`), and installed ones' cards at the next
    /// `loadOwned`. What's shown stays until the answers come, and stays if the index doesn't answer.
    func refresh() {
        searching?.cancel()
        if isSearching {
            let asked = query.first
            let shown = answered == asked && failure == nil ? cards.count : 0
            searching = Task { await load(asked, more: false, keeping: shown) }
        }
        ownedFrom = []
        guard !details.isEmpty else { return }
        stale = Set(details.keys)
        round += 1
    }

    /// The next page, if there is one and none is loading.
    func more() async {
        guard let next, !loading, let answered else { return }
        var q = answered
        q.cursor = next
        await load(q, more: true)
    }

    /// `keeping`: a refresh's, the cards the list showed, read again up to that many (the list doesn't shrink under
    /// you) and kept if the index doesn't answer.
    private func load(_ q: Marketplace.Query, more: Bool, keeping shown: Int = 0) async {
        loading = true
        defer { loading = false }
        do {
            var page = try await client.page(q)
            var items = page.items
            while items.count < shown, let after = page.next {
                var again = q
                again.cursor = after
                page = try await client.page(again)
                items += page.items.filter { c in !items.contains { $0.path == c.path } }
            }
            guard !Task.isCancelled, isSearching, q.first == query.first || more else { return }
            cards = more ? cards + items.filter { c in !cards.contains { $0.path == c.path } } : items
            next = page.next
            answered = q.first
            failure = nil
        } catch is CancellationError {
        } catch let e as URLError where e.code == .cancelled {
        } catch {
            guard !Task.isCancelled, shown == 0 else { return }
            if !more { cards = []; next = nil }
            answered = q.first
            failure = Self.words(error)
        }
    }

    // MARK: what's installed

    /// The cards of what's installed: each one's publisher's (`GET …/publishers/{publisher}`, one ask each), those not
    /// asked since the last `refresh()`. One the index doesn't answer for is asked again next time.
    func loadOwned(_ list: [BoardV1.Extension]?) async {
        let publishers = Set((list ?? []).filter(Marketplace.isInstalled).compactMap(Marketplace.publisher(of:)))
            .subtracting(ownedFrom)
        guard !publishers.isEmpty else { return }
        ownedFrom.formUnion(publishers)
        for publisher in publishers.sorted() {
            do {
                for card in try await client.publisher(publisher).extensions { owned[card.id] = card }
            } catch {
                ownedFrom.remove(publisher)
                HarnessBadgeLog.once("publisher \(publisher)'s cards from \(client.routes.publisher(publisher).absoluteString): \(Self.words(error)) (\(String(describing: error)))")   // error-words: only to the log (HarnessBadgeLog, category harness-badge), never shown
            }
        }
    }

    /// An installed one's card, by id: the index's for the same extension (`Marketplace.record`: never an MCP server
    /// made here that shares a card's id).
    func card(for e: BoardV1.Extension) -> Marketplace.Card? {
        let found = owned[e.id] ?? cards.first { $0.id == e.id } ?? details.values.first { $0.card.id == e.id }?.card
        return found.flatMap { Marketplace.record($0, in: [e]) != nil ? $0 : nil }
    }

    // MARK: pages

    /// An extension's page, from the index (again, with `fresh`, or loaded before the last `refresh()`).
    func detail(_ path: String, fresh: Bool = false) async {
        guard fresh || details[path] == nil || stale.contains(path) else { return }
        let parts = path.split(separator: "/").map(String.init)
        guard parts.count == 2 else { return }
        do {
            details[path] = try await client.detail(parts[0], parts[1])
            detailFailures[path] = nil
            stale.remove(path)
        } catch is CancellationError {
        } catch let e as URLError where e.code == .cancelled {
        } catch {
            detailFailures[path] = Self.words(error)
        }
    }

    /// A card for `path`: the list's, else its page's, else an installed one's.
    func card(_ path: String) -> Marketplace.Card? {
        cards.first { $0.path == path } ?? details[path]?.card ?? owned.values.first { $0.path == path }
    }

    // MARK: in the workspace

    /// Install: the repo into the workspace's catalogue, then on `nodes`, followed until they run it. A community one
    /// asks first (`asking`: the manager shows the warning) unless `allowUnverified`, its warning confirmed; so does one
    /// core answers 409 `unverified_publisher` for.
    func install(_ card: Marketplace.Card, on nodes: McpScope, model: AppModel, machines: [String],
                 allowUnverified: Bool = false) async {
        let ask = Asking(card: card, nodes: nodes)
        if Marketplace.unverified(card), !allowUnverified {
            asking = ask
            return
        }
        await act(card, model: model, first: "Adding \(card.name) to the workspace…", asks: allowUnverified ? nil : ask) { v1, ws in
            try await v1.addToCatalogue(card.repo, allowUnverified: allowUnverified, in: ws)
            self.working[card.id] = "Installing on \(ExtensionRow.machines(nodes))…"
            try await v1.install(card.id, on: nodes, in: ws)
        } done: { e in
            ExtensionList.done(.add(nodes), e, machines: machines)
        } said: { "Installed on \(ExtensionRow.machines(nodes))" }
    }

    /// Update: the index's newest release into the catalogue (core may not have had its release event), then onto
    /// every machine it's on, at the newest. A community one isn't asked about again, nor sent with allow_unverified: core
    /// takes other versions of a repo already in the catalogue (mktcore, channel 9921 [12672]).
    func update(_ card: Marketplace.Card, model: AppModel) async {
        guard let e = Marketplace.record(card, in: model.extensions) else { return }
        let on = ExtensionList.installedOn(e)
        guard !on.isEmpty else { return }
        await act(card, model: model, first: "Getting \(card.name) \(card.version)…") { v1, ws in
            try await v1.addToCatalogue(card.repo, in: ws)
            self.working[card.id] = "Updating on \(ExtensionList.list(on))…"
            try await v1.install(card.id, on: .some(on), want: "", in: ws)
        } done: { e in
            !Marketplace.older(Marketplace.lowest(e) ?? "", than: card.version)
        } said: { "Updated to \(card.version)" }
    }

    /// Remove: off every machine it's on (it stays in the workspace's catalogue, as Settings › Extensions' Remove).
    func remove(_ card: Marketplace.Card, model: AppModel, machines: [String]) async {
        await act(card, model: model, first: "Removing \(card.name) from every machine…") { v1, ws in
            try await v1.remove(card.id, from: .all, in: ws)
        } done: { e in
            ExtensionList.done(.remove(.all), e, machines: machines)
        } said: { "Removed from every machine" }
    }

    /// `asks`: what to ask about if core answers 409 `unverified_publisher` (none: that's a failure like any other).
    private func act(_ card: Marketplace.Card, model: AppModel, first: String, asks: Asking? = nil,
                     _ call: @escaping (BoardV1, String) async throws -> Void,
                     done: @escaping (BoardV1.Extension) -> Bool, said: () -> String) async {
        guard working[card.id] == nil, let api = model.api else { return }
        working[card.id] = first
        outcome[card.id] = nil
        defer { working[card.id] = nil }
        do {
            let v1 = BoardV1(api)
            guard let ws = try await model.workspaceID(v1) else { return }
            try await call(v1, ws)
        } catch let f as BoardV1.Failure where f.code == "unverified_publisher" && asks != nil {
            asking = asks
            return
        } catch {
            outcome[card.id] = Outcome(text: "Didn't go through: \(LoadFailure(error).message)", failed: true)
            return
        }
        working[card.id] = "Waiting for the machines…"
        for _ in 0..<followReads {
            try? await Task.sleep(for: followEvery)
            await model.refreshExtensions()
            if let now = model.extensions?.first(where: { $0.id == card.id }), done(now) {
                outcome[card.id] = Outcome(text: said(), failed: false)
                return
            }
            if let now = model.extensions?.first(where: { $0.id == card.id }), let trouble = ExtensionList.problem(now) {
                outcome[card.id] = Outcome(text: trouble, failed: true)
                return
            }
        }
        outcome[card.id] = Outcome(text: "The machines haven't said yet: it's in Settings › Extensions when they do", failed: false)
    }

    // MARK: words

    static func words(_ error: Error) -> String {
        if let f = error as? Marketplace.Failure { return f.message }
        if let u = error as? URLError {
            switch u.code {
            case .cannotFindHost, .cannotConnectToHost, .dnsLookupFailed: return "The marketplace isn't reachable."
            case .timedOut: return "The marketplace took too long to answer."
            default: break
            }
        }
        if error is DecodingError { return "The marketplace sent something this app can't read." }
        return LoadFailure(error).message
    }
}

extension Marketplace {
    /// The oldest version on a machine that has it (nil: no node says), else the catalogue's.
    static func lowest(_ e: BoardV1.Extension) -> String? {
        let versions = (e.nodes ?? []).compactMap(\.version).filter { !$0.isEmpty }
        return versions.min(by: older) ?? (e.version.isEmpty ? nil : e.version)
    }
}

/// The pages links asked for (pointman://extensions/{publisher}/{id}), for a manager already open: the same page
/// asked again opens again, though its panel's `listing` didn't change.
@MainActor @Observable
final class MarketplaceLinks {
    static let shared = MarketplaceLinks()
    private(set) var asked: String?
    /// links so far
    private(set) var count = 0

    func ask(_ path: String) {
        asked = path
        count += 1
    }
}
