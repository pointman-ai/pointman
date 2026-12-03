import SwiftUI
import Observation
import os

// The extensions manager, as VS Code's (James, channel 9921 [12540]): what the workspace has installed, each with its
// icon, version, machines and any update; typing searches the marketplace, whose results take the list's place, each
// Installed, Update or Install, and clearing the search brings the installed list back (channel 9921 [21896]: never both
// lists at once). Browse shows the marketplace without words, only when asked. Each one's page says what it can do
// before you install it. A panel kind on the Mac and in Settings › Agents & Extensions; on the iPad and iPhone from
// Settings and the + menu's panes. Opened by `pointman://extensions/{publisher}/{id}` (the website's Open in Pointman)
// on that extension's page.
//
// On the Mac it's the keyboard's (James, 5179 [5994]): typing searches as soon as it opens, ↑/↓ move from the field
// too, Return opens, Esc clears the search back to the installed list; out of the field, keys.toml's extensions.* (j/k,
// l, h, I to install, U to update, ⌫ to remove, B to browse, T, C and S for tier, kind and sort, / back to the field)
// and any other letter is typed into the search. Wide, the page shows beside the list, of the row the keys are on.
// Shared with the Mac.

struct ExtensionsManager: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    /// the page it opens on, `publisher/id` (a link's), else Browse
    var start: String? = nil
    /// it takes the keys when this turns true (its panel got the focus), and when it shows with it true
    var focusWhen = true
    /// set true to put the keys in its search, the list showing (the Mac's ⇧⌘X): it sets it back to false
    var askSearch: Binding<Bool>? = nil
    /// Esc with nothing left to clear or close (a sheet's Done)
    var back: (() -> Void)? = nil
    /// a stand-in index's store (tests and renders)
    var store: MarketplaceStore? = nil
    /// the page it's on changed (nil: Browse), for its panel to keep: opened again, it's on that page
    var opened: ((String?) -> Void)? = nil

    @State private var own = MarketplaceStore()
    /// the page open, `publisher/id`
    @State private var open: String?
    /// the row the keys are on: `installed:<id>` or `market:<publisher/id>`
    @State private var highlighted: String?
    /// where Install puts it: every machine, or one (M on the Mac)
    @State private var target: McpScope = .all
    @State private var removing: Marketplace.Card?
    @FocusState private var focus: Focus?

    enum Focus: Hashable { case field, list, page }

    private var shop: MarketplaceStore { store ?? own }

    /// wide enough for the list and a page side by side
    static let sideBySide: CGFloat = 760
    static let listWidth: CGFloat = 360

    var body: some View {
        GeometryReader { geo in
            let wide = geo.size.width >= Self.sideBySide
            Group {
                if wide {
                    HStack(spacing: 0) {
                        browse.frame(width: Self.listWidth)
                        Rectangle().fill(.separator).frame(width: 1)
                        if let path = open ?? highlightedPath {
                            page(path, wide: true)
                        } else {
                            empty
                        }
                    }
                } else if let open {
                    page(open, wide: false)
                } else {
                    browse
                }
            }
            .frame(width: geo.size.width, height: geo.size.height, alignment: .topLeading)
            // a community extension's Install, or one core said is unverified: its warning first (James, channel 9921
            // [12616]); Install Anyway sends allow_unverified. An alert, as the sidebar's Delete: on the Mac a
            // confirmationDialog's buttons take no Return. Here, not beside Remove's: one alert to a view
            .alert(shop.asking.map { "Install \($0.card.name) from an unverified publisher?" } ?? "", isPresented: Binding(
                get: { shop.asking != nil }, set: { if !$0 { shop.asking = nil } }), presenting: shop.asking) { ask in
                Button("Install Anyway") {
                    Task { await shop.install(ask.card, on: ask.nodes, model: model, machines: machines, allowUnverified: true) }
                }
                .keyboardShortcut(.defaultAction)                      // Return; Esc cancels
                Button("Cancel", role: .cancel) {}
            } message: { ask in
                Text(Marketplace.warning(ask.card))
            }
        }
        // as they are now, each time it shows and when the app comes back to the front with it open: a release out
        // since it last asked (James, channel 9921 [14478]: resolve 0.3.0 here, 0.4.1 in core and on the machine)
        .task { await reload() }
        .onReceive(NotificationCenter.default.publisher(for: AppActivity.becameActive)) { _ in Task { await reload() } }
        // one installed since (here or elsewhere): its publisher's cards, for its icon
        .task(id: installedIDs) { await shop.loadOwned(model.extensions) }
        #if DEBUG
        .onChange(of: probeSeen, initial: true) { _, now in if ExtensionsProbe.on { ExtensionsProbe.seen = now } }
        #endif
        .task(id: start) {
            guard let start, Marketplace.validPath(start) else { return }
            guard open != start else { return }             // its own page, kept by its panel
            highlighted = "market:\(start)"
            show(start)
        }
        .onChange(of: open) { _, now in opened?(now) }
        .onChange(of: MarketplaceLinks.shared.count) { _, _ in
            guard let path = MarketplaceLinks.shared.asked, Marketplace.validPath(path) else { return }
            highlighted = "market:\(path)"
            show(path)
        }
        #if os(macOS)
        // the keys, as it opens or its panel gets the focus (on the iPad and iPhone the keyboard stays down until you tap)
        .onAppear { if focusWhen { focus = open == nil ? .field : .page } }
        .onChange(of: focusWhen) { _, now in if now { focus = open == nil ? .field : .page } }
        #endif
        .onChange(of: askSearch?.wrappedValue == true, initial: true) { _, now in
            guard now else { return }
            askSearch?.wrappedValue = false
            open = nil                                      // wide, the highlighted row's page still shows beside
            focus = .field
        }
        .alert(removing.map { "Remove \($0.name) from every machine?" } ?? "", isPresented: Binding(
            get: { removing != nil }, set: { if !$0 { removing = nil } }), presenting: removing) { card in
            Button("Remove", role: .destructive) { Task { await shop.remove(card, model: model, machines: machines) } }
                .keyboardShortcut(.defaultAction)                      // Return, as the sidebar's Delete
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Each node stops it and turns it off there. Agents on those machines lose what it adds; it can be installed again.")
        }
        .accessibilityIdentifier("extensions-manager")
    }

    // MARK: Browse

    private var browse: some View {
        VStack(spacing: 0) {
            MarketplaceFilters(store: shop, focus: $focus, move: move, openHighlighted: openHighlighted, leave: leaveField,
                               clear: clearSearch)
                .padding(.horizontal, Space.m).padding(.top, Space.m).padding(.bottom, Space.s)
            Divider()
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        rowsList
                    }
                    .padding(.bottom, Space.m)
                }
                .onChange(of: highlighted) { _, id in
                    if let id { withAnimation(.snappy(duration: 0.15)) { proxy.scrollTo(id, anchor: nil) } }
                }
            }
            #if os(macOS)
            .focusable()
            .focusEffectDisabled()
            .focused($focus, equals: .list)
            .onKeyPress(phases: [.down, .repeat]) { press in listKey(press) }
            #endif
            #if os(macOS)
            hints
            #endif
        }
    }

    /// What's installed, or, searching, the marketplace's results: never both (James, channel 9921 [21896]).
    @ViewBuilder private var rowsList: some View {
        if shop.isSearching {
            results
        } else {
            installedList
        }
    }

    @ViewBuilder private var installedList: some View {
        let installed = installedShown
        HStack(alignment: .firstTextBaseline) {
            header(installed.isEmpty ? "Installed" : "Installed · \(installed.count)")
            Spacer(minLength: Space.s)
            Button { startBrowsing() } label: {
                Label("Browse", systemImage: "square.grid.2x2").font(.caption.weight(.medium))
            }
            .buttonStyle(.borderless)
            .padding(.horizontal, Space.m).padding(.top, Space.m).padding(.bottom, Space.xs)
            .accessibilityLabel("Browse the marketplace")
            .accessibilityIdentifier("market-browse-all")
        }
        ForEach(installed, id: \.id) { e in
            InstalledExtensionRow(ext: e, card: shop.card(for: e), standing: installedStanding(e),
                                  working: shop.working[e.id] != nil, on: highlighted == "installed:\(e.id)")
                .id("installed:\(e.id)")
                .contentShape(Rectangle())
                .onTapGesture { highlighted = "installed:\(e.id)"; openInstalled(e) }
            Divider().padding(.leading, Space.m + MarketplaceCardRow.iconSize + Space.m)
        }
        Group {
            if installed.isEmpty, let failure = model.extensionsFailure, model.extensions == nil {
                Label("Can't load what's installed: \(failure.message)", systemImage: "exclamationmark.triangle")
                    .foregroundStyle(Tone.needsYou)
            } else if installed.isEmpty, model.extensions == nil {
                MarkLoader().controlSize(.small).frame(maxWidth: .infinity)
            } else if installed.isEmpty {
                Text("Nothing installed yet. Search the marketplace, or Browse it.").foregroundStyle(.secondary)
            }
        }
        .font(.callout)
        .padding(Space.m)
    }

    @ViewBuilder private var results: some View {
        header(shop.query.words.isEmpty ? "Marketplace" : "Results")
        ForEach(shop.cards) { card in
            MarketplaceCardRow(card: card, standing: Marketplace.standing(card, in: model.extensions),
                               working: shop.working[card.id] != nil, on: highlighted == "market:\(card.path)",
                               install: model.canEditAgents ? { install(card) } : nil)
                .id("market:\(card.path)")
                .contentShape(Rectangle())
                .onTapGesture { highlighted = "market:\(card.path)"; show(card.path) }
                .onAppear { if card.path == shop.cards.last?.path { Task { await shop.more() } } }
            Divider().padding(.leading, Space.m + MarketplaceCardRow.iconSize + Space.m)
        }
        listFooter
    }

    @ViewBuilder private var listFooter: some View {
        Group {
            if let failure = shop.failure {
                VStack(alignment: .leading, spacing: Space.s) {
                    Label("Can't load the marketplace: \(failure)", systemImage: "exclamationmark.triangle")
                        .foregroundStyle(Tone.needsYou)
                    Button("Try Again") { shop.search() }
                        .accessibilityIdentifier("market-retry")
                }
            } else if shop.loading {
                MarkLoader().controlSize(.small).frame(maxWidth: .infinity)
            } else if shop.answered != nil, shop.cards.isEmpty {
                Text(shop.query.words.isEmpty ? "Nothing here with those filters." : "Nothing matches “\(shop.query.words)”.")
                    .foregroundStyle(.secondary)
            } else if shop.next != nil {
                Button("More") { Task { await shop.more() } }.buttonStyle(.borderless)
            }
        }
        .font(.callout)
        .padding(Space.m)
    }

    private func header(_ title: String) -> some View {
        Text(title.uppercased())
            .typeStyle(.label).foregroundStyle(.secondary)
            .padding(.horizontal, Space.m).padding(.top, Space.m).padding(.bottom, Space.xs)
            .accessibilityAddTraits(.isHeader)
    }

    private var empty: some View {
        VStack(spacing: Space.s) {
            Image(systemName: "puzzlepiece.extension").font(.largeTitle).foregroundStyle(.tertiary)
            Text("Pick an extension to see what it does").foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func page(_ path: String, wide: Bool) -> some View {
        MarketplacePage(path: path, store: shop, target: $target, machines: machines, wide: wide,
                        close: wide ? nil : { closePage() }, remove: { removing = $0 }, focus: $focus,
                        toList: { closePage() })
            .id(path)
    }

    // MARK: what's shown

    /// The workspace's installed extensions, needing you first.
    private var installedShown: [BoardV1.Extension] {
        ExtensionList.ordered(model.extensions ?? []).filter(Marketplace.isInstalled)
    }

    /// what's installed, as its cards are asked for again when it changes
    private var installedIDs: [String] { installedShown.map(\.id) }

    /// Where an installed one stands against the marketplace's card for it, if the index has one.
    private func installedStanding(_ e: BoardV1.Extension) -> Marketplace.Standing? {
        shop.card(for: e).map { Marketplace.standing($0, in: model.extensions) }
    }

    /// An installed one's page: its card's, else its repo's owner's and its id (none for an MCP server made here).
    private func installedPath(_ e: BoardV1.Extension) -> String? {
        shop.card(for: e)?.path ?? Marketplace.path(of: e)
    }

    /// The rows the keys move through, in order: what's installed, or the search's results.
    private var rowIDs: [String] {
        shop.isSearching ? shop.cards.map { "market:\($0.path)" } : installedShown.map { "installed:\($0.id)" }
    }

    /// The page of the highlighted row (wide: shown beside the list), if it's one of the rows showing.
    private var highlightedPath: String? {
        let ids = rowIDs
        guard let id = highlighted.flatMap({ ids.contains($0) ? $0 : nil }) ?? ids.first else { return nil }
        if id.hasPrefix("market:") { return String(id.dropFirst(7)) }
        if id.hasPrefix("installed:"), let e = model.extensions?.first(where: { "installed:\($0.id)" == id }) {
            return installedPath(e)
        }
        return nil
    }

    #if DEBUG
    private var probeSeen: ExtensionsProbe.Seen {
        ExtensionsProbe.Seen(searching: shop.isSearching, browsing: shop.browsing, rows: rowIDs, highlighted: highlighted,
                             icons: Dictionary(installedShown.map { ($0.id, shop.card(for: $0)?.icon ?? "") }) { a, _ in a })
    }
    #endif

    /// The online machines, an Install's choices.
    private var machines: [String] { Marketplace.machines(model) }

    // MARK: doing

    /// The marketplace's list (searching) and the page showing, the workspace's extensions, and their cards, read again.
    private func reload() async {
        shop.refresh()
        await model.refreshExtensions()
        await shop.loadOwned(model.extensions)
    }

    /// Browse: the marketplace without words, its first row highlighted.
    private func startBrowsing() {
        shop.browse()
        highlighted = nil
    }

    /// The search cleared: the installed list again, from its top.
    private func clearSearch() {
        shop.clear()
        highlighted = nil
    }

    /// Its page, which takes the keys once it's drawn.
    private func show(_ path: String) {
        open = path
        Task { @MainActor in focus = .page }
    }

    private func closePage() {
        open = nil
        Task { @MainActor in focus = .list }
    }

    /// An installed one opens its marketplace page; one the index can't have (an MCP server you made) opens
    /// Settings › Agents & Extensions at its row.
    private func openInstalled(_ e: BoardV1.Extension) {
        if let path = installedPath(e) {
            show(path)
        } else if let url = URL(string: "pointman://settings/agents#agents.extension.\(e.id)") {
            openURL(url)
        }
    }

    /// Install from its row, as its page's Install: where the machines picked say, a community one asking first.
    private func install(_ card: Marketplace.Card) {
        highlighted = "market:\(card.path)"
        Task { await shop.install(card, on: target, model: model, machines: machines) }
    }

    private func openHighlighted() {
        let ids = rowIDs
        guard let id = highlighted.flatMap({ ids.contains($0) ? $0 : nil }) ?? ids.first else { return }
        highlighted = id
        if id.hasPrefix("market:") {
            show(String(id.dropFirst(7)))
        } else if let e = model.extensions?.first(where: { "installed:\($0.id)" == id }) {
            openInstalled(e)
        }
    }

    /// ↑/↓ (from the field or the list): the next row, staying at the ends. Wide, the page beside follows it.
    private func move(_ by: Int) {
        let ids = rowIDs
        guard !ids.isEmpty else { return }
        if open != nil { open = nil }
        guard let at = highlighted.flatMap(ids.firstIndex(of:)) else {
            highlighted = by > 0 ? ids.first : ids.last
            return
        }
        highlighted = ids[max(0, min(ids.count - 1, at + by))]
        if at + by >= ids.count - 1 { Task { await shop.more() } }
    }

    /// Esc in the field with nothing searched, or Tab: the keys go to the list.
    private func leaveField() {
        if highlighted.map({ !rowIDs.contains($0) }) ?? true { highlighted = rowIDs.first }
        focus = .list
    }

    /// The highlighted row's card (an installed one's, when Browse has it).
    private var highlightedCard: Marketplace.Card? {
        guard let path = highlightedPath else { return nil }
        return shop.card(path)
    }

    #if os(macOS)
    /// The list's keys: keys.toml's extensions.*, then any other letter into the search.
    private func listKey(_ press: KeyPress) -> KeyPress.Result {
        switch Keys.shared.pressed(in: "extensions") {
        case .act("extensions.next"): move(1); return .handled
        case .act("extensions.previous"): move(-1); return .handled
        case .act("extensions.first"): highlighted = rowIDs.first; return .handled
        case .act("extensions.last"): highlighted = rowIDs.last; return .handled
        case .act("extensions.open"): openHighlighted(); return .handled
        case .act("extensions.search"): focus = .field; return .handled
        case .act("extensions.browse"): startBrowsing(); return .handled
        // a filter or a sort asks for the marketplace (from the installed list: Browse, filtered or sorted)
        case .act("extensions.tier"): shop.query.tiers = MarketplaceFilters.nextTier(shop.query.tiers); shop.search(); return .handled
        case .act("extensions.kind"): shop.query.kind = MarketplaceFilters.nextKind(shop.query.kind); shop.search(); return .handled
        case .act("extensions.sort"):
            shop.query.sort = MarketplaceFilters.nextSort(shop.query)
            if shop.isSearching { shop.search() } else { startBrowsing() }
            return .handled
        case .act("extensions.machine"): target = Marketplace.nextTarget(target, machines: machines); return .handled
        case .act("extensions.install"):
            if let card = highlightedCard { Task { await shop.install(card, on: target, model: model, machines: machines) } }
            return .handled
        case .act("extensions.update"):
            if let card = highlightedCard { Task { await shop.update(card, model: model) } }
            return .handled
        case .act("extensions.remove"):
            if let card = highlightedCard, Marketplace.removable(card, in: model.extensions) { removing = card }
            return .handled
        case .act("extensions.back"):
            if open != nil { closePage() } else { focus = .field }
            return .handled
        case .act: return .ignored
        case .hold: return .handled
        case .pass:
            if press.key == .escape, press.phase == .down {
                if open != nil { closePage(); return .handled }
                if shop.isSearching { clearSearch(); return .handled }
                guard let back else { return .ignored }
                back()
                return .handled
            }
            // type to search: a letter or a digit no key above takes goes into the field
            let typed = press.characters
            guard press.modifiers.subtracting([.shift]).isEmpty, typed.count == 1,
                  typed.unicodeScalars.allSatisfy({ CharacterSet.alphanumerics.contains($0) }) else { return .ignored }
            shop.query.q += typed
            focus = .field
            shop.search(after: .milliseconds(250))
            return .handled
        }
    }

    /// The keys, at the foot of the list: searching, the marketplace's; else the installed list's.
    private var hints: some View {
        func k(_ id: String) -> String { Marketplace.key(id) }
        var line = "\(k("extensions.next"))/\(k("extensions.previous")) Move · \(Keys.shared.label("extensions.open")) Open · "
        if shop.isSearching {
            line.append("\(k("extensions.install")) Install on \(target.isAll ? "every machine" : ExtensionList.list(target.names))")
            line.append(" (\(k("extensions.machine")) picks) · \(k("extensions.tier")) Tier · \(k("extensions.kind")) Kind · \(k("extensions.sort")) Sort")
            line.append(" · \(k("extensions.search")) Search · ⎋ Installed")
        } else {
            line.append("\(k("extensions.update")) Update · \(k("extensions.browse")) Browse · \(k("extensions.search")) or type to Search")
        }
        return Text(line)
            .font(.caption).foregroundStyle(.secondary).lineLimit(2)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, Space.m).padding(.vertical, Space.s)
            .background(.bar)
            .accessibilityIdentifier("market-hints")
    }
    #endif
}

// MARK: - the filters

/// The search field and, searching, the tier and kind chips and the sort: they apply to the search, so the installed
/// list has none.
struct MarketplaceFilters: View {
    @Bindable var store: MarketplaceStore
    var focus: FocusState<ExtensionsManager.Focus?>.Binding
    let move: (Int) -> Void
    let openHighlighted: () -> Void
    let leave: () -> Void
    /// the search, its filters and Browse cleared: the installed list again
    let clear: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            field
            if store.isSearching { filters }
        }
    }

    private var filters: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: Space.xs) {
                    ForEach(Marketplace.Tier.allCases, id: \.self) { tier in
                        chip(tier.chip, on: store.query.tiers.contains(tier), id: "market-tier-\(tier.rawValue)") {
                            if store.query.tiers.contains(tier) { store.query.tiers.remove(tier) } else { store.query.tiers.insert(tier) }
                            store.search()
                        }
                    }
                    Rectangle().fill(.separator).frame(width: 1, height: 16).padding(.horizontal, Space.xs)
                    ForEach(Marketplace.kinds, id: \.id) { kind in
                        chip(kind.label, on: store.query.kind == kind.id, id: "market-kind-\(kind.id)") {
                            store.query.kind = store.query.kind == kind.id ? nil : kind.id
                            store.search()
                        }
                    }
                }
            }
            HStack {
                sort
                Spacer(minLength: 0)
            }
        }
    }

    private var field: some View {
        HStack(spacing: Space.s) {
            Image(systemName: "magnifyingglass").foregroundStyle(.tertiary)
            TextField("Search the marketplace", text: $store.query.q)
                .textFieldStyle(.plain)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                .submitLabel(.search)
                #endif
                .focused(focus, equals: .field)
                .onChange(of: store.query.q) { _, now in
                    // emptied with nothing else asked: the installed list at once; else the words settle first
                    store.search(after: now.trimmingCharacters(in: .whitespaces).isEmpty ? .zero : .milliseconds(250))
                }
                .onSubmit { openHighlighted() }
                .onKeyPress(.downArrow) { move(1); return .handled }
                .onKeyPress(.upArrow) { move(-1); return .handled }
                // Esc: the search cleared, back to the installed list; with nothing searched, the keys to the list
                .onKeyPress(.escape) {
                    if store.isSearching { clear(); return .handled }
                    leave()
                    return .handled
                }
                .onKeyPress(.tab) { leave(); return .handled }
                .accessibilityIdentifier("market-search")
            if store.isSearching {
                Button { clear() } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.tertiary) }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Clear the search")
                    .accessibilityIdentifier("market-clear")
            }
        }
        .padding(.horizontal, Space.s)
        #if os(macOS)
        .frame(height: 30)
        #else
        .frame(height: 38)
        #endif
        .background(RoundedRectangle(cornerRadius: Radius.chip, style: .continuous).fill(Color.primary.opacity(0.05)))
    }

    private var sort: some View {
        Menu {
            Picker("Sort", selection: Binding(get: { store.query.sorting }, set: { store.query.sort = $0; store.search() })) {
                ForEach(Marketplace.Sort.allCases, id: \.self) { Text($0.label).tag($0) }
            }
            .pickerStyle(.inline)
        } label: {
            Label("Sort: \(store.query.sorting.label)", systemImage: "arrow.up.arrow.down").font(.caption)
        }
        .menuStyle(.button).buttonStyle(.borderless).fixedSize()
        .accessibilityIdentifier("market-sort")
    }

    private func chip(_ title: String, on: Bool, id: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title).font(.caption.weight(on ? .semibold : .regular))
                .padding(.horizontal, Space.s).padding(.vertical, Space.xs)
                .foregroundStyle(on ? Tone.working : .secondary)
                .background(Capsule().fill(on ? Tone.working.opacity(Fill.chip) : Color.primary.opacity(0.05)))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
        .accessibilityIdentifier(id)
    }

    /// T: none, then each tier alone, then none again.
    static func nextTier(_ tiers: Set<Marketplace.Tier>) -> Set<Marketplace.Tier> {
        let all = Marketplace.Tier.allCases
        guard tiers.count == 1, let one = tiers.first, let i = all.firstIndex(of: one) else { return tiers.isEmpty ? [all[0]] : [] }
        return i + 1 < all.count ? [all[i + 1]] : []
    }

    /// C: none, then each kind, then none again.
    static func nextKind(_ kind: String?) -> String? {
        let ids = Marketplace.kinds.map(\.id)
        guard let kind, let i = ids.firstIndex(of: kind) else { return ids.first }
        return i + 1 < ids.count ? ids[i + 1] : nil
    }

    /// S: the next sort after the one in force.
    static func nextSort(_ q: Marketplace.Query) -> Marketplace.Sort {
        let all = Marketplace.Sort.allCases
        let i = all.firstIndex(of: q.sorting) ?? 0
        return all[(i + 1) % all.count]
    }
}

// MARK: - rows

/// One extension of the marketplace: its icon, name, publisher and tier, summary, version and stars, and whether
/// the workspace has it: Installed, Update, or Install (a button, for owners and admins), as VS Code's rows say.
struct MarketplaceCardRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let card: Marketplace.Card
    let standing: Marketplace.Standing
    var working = false
    /// the keys are on it
    var on = false
    /// its Install button's, while it isn't installed (none: no button)
    var install: (() -> Void)? = nil

    static let iconSize: CGFloat = 40

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            ExtensionIcon(url: card.icon, monogram: card.monogram, size: Self.iconSize)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: Space.xs) {
                    Text(card.name).font(.body.weight(.semibold)).lineLimit(1)
                    if let tier = card.tier { TierBadge(tier: tier) }
                    Spacer(minLength: Space.xs)
                    if card.stars > 0 {
                        Label("\(card.stars)", systemImage: "star").labelStyle(.titleAndIcon)
                            .font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                            .accessibilityLabel("\(card.stars) stars")
                    }
                }
                HStack(spacing: Space.xs) {
                    Text(card.by).lineLimit(1)
                    Text("·")
                    Text(card.version).monospacedDigit()
                    Spacer(minLength: Space.xs)
                    StandingTag(standing: standing, working: working, install: install)
                }
                .font(.caption).foregroundStyle(.secondary)
                if !card.summary.isEmpty {
                    Text(card.summary).font(.callout).foregroundStyle(.secondary)
                        .lineLimit(typeSize.isAccessibilitySize ? 6 : 2)
                }
            }
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .background(on ? Tone.working.opacity(Fill.chip) : .clear)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityActions {
            if standing == .available, !working, let install { Button("Install", action: install) }
        }
        .accessibilityIdentifier("market-card-\(card.path)")
    }
}

/// An installed extension, in the manager's installed list: its card's icon (its monogram where there's none), and as
/// its row in Settings › Extensions says it, at the version its machines run (`ExtensionList.version`), not the
/// catalogue's newest, with an update when the index has a newer one.
struct InstalledExtensionRow: View {
    let ext: BoardV1.Extension
    /// the marketplace's card for it, if the index has one
    var card: Marketplace.Card? = nil
    /// against that card
    let standing: Marketplace.Standing?
    var working = false
    var on = false

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            ExtensionIcon(ext, card: card, size: MarketplaceCardRow.iconSize)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: Space.xs) {
                    Text(ext.name).font(.body.weight(.semibold)).lineLimit(1)
                    if let version = ExtensionList.version(ext) {
                        Text(version).font(.mono(.caption)).foregroundStyle(.tertiary)
                    }
                    Spacer(minLength: Space.xs)
                    if working {
                        StandingTag(standing: .available, working: true)
                    } else if let standing, case .update = standing {
                        StandingTag(standing: standing)
                    }
                }
                if let trouble = ExtensionList.problem(ext) {
                    Text(RefLinks.linked(trouble, named)).font(.caption.weight(.medium)).foregroundStyle(Tone.needsYou)
                }
                Text(RefLinks.linked(ExtensionList.place(ext), named)).font(.caption).foregroundStyle(.secondary).lineLimit(2)
            }
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .background(on ? Tone.working.opacity(Fill.chip) : .clear)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("market-installed-\(ext.id)")
    }

    /// the machines it's on and the agents from it or on it, as its lines name them, each opening its own (MB-660)
    private var named: [(name: String, url: URL?)] {
        var out: [(name: String, url: URL?)] = ExtensionList.installedOn(ext).map { m in (name: m, url: Ref.machine(m)) }
        out += (ext.agents ?? []).map { a in (name: "@" + a, url: Ref.member(a)) }
        return out
    }
}

/// Installed, Update, Install or Working, beside a card.
struct StandingTag: View {
    let standing: Marketplace.Standing
    var working = false
    /// Install's action, for one not installed (none: nothing shown)
    var install: (() -> Void)? = nil

    var body: some View {
        if working {
            MarkLoader().controlSize(.mini)
        } else {
            switch standing {
            case .available:
                if let install {
                    Button(action: install) {
                        Text("Install").font(.caption2.weight(.semibold)).foregroundStyle(Tone.working)
                            .padding(.horizontal, Space.xs + 2).padding(.vertical, 2)
                            .background(Capsule().strokeBorder(Tone.working, lineWidth: 1))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("market-row-install")
                }
            case .installed: Text("Installed").font(.caption2.weight(.medium)).foregroundStyle(.secondary)
            case .update(_, let to):
                Text("Update to \(to)").font(.caption2.weight(.semibold)).foregroundStyle(Tone.ink)
                    .padding(.horizontal, Space.xs + 2).padding(.vertical, 2)
                    .background(Capsule().fill(Tone.working))
            }
        }
    }
}

/// Official ones "Official" with Pointman's mark, verified "✓ Verified"; community ones none (as pointman.ai/extensions
/// says them: loupe, channel 9921 [12591]).
struct TierBadge: View {
    @Environment(\.colorScheme) private var scheme
    let tier: Marketplace.Tier

    var body: some View {
        if let badge = tier.badge {
            let tone = tier == .official ? Tone.working : Tone.done
            HStack(spacing: 3) {
                if tier == .official {
                    MarkLight(height: 10, scheme: scheme).canvas(at: nil).frame(width: 11, height: 10)
                }
                Text(badge)
            }
            .font(.caption2.weight(.semibold))
            .foregroundStyle(tone)
            .padding(.horizontal, Space.xs + 1).padding(.vertical, 1)
            .background(Capsule().fill(tone.opacity(Fill.chip)))
            .fixedSize()
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(tier == .official ? "Official, by Pointman" : "Verified publisher")
        }
    }
}

/// An extension's icon from the index, or its monogram where it has none (or it doesn't load).
struct ExtensionIcon: View {
    let url: String?
    let monogram: String
    var size: CGFloat = 40

    /// rows in Settings › Extensions
    static let settingsSize: CGFloat = 28

    init(url: String?, monogram: String, size: CGFloat = 40) {
        self.url = url
        self.monogram = monogram
        self.size = size
    }

    /// An installed one's: its card's icon, else the letters of its name.
    init(_ ext: BoardV1.Extension, card: Marketplace.Card?, size: CGFloat = 40) {
        self.init(url: card?.icon, monogram: Marketplace.monogram(ext.name, id: ext.id), size: size)
    }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: Radius.control, style: .continuous)
        Group {
            if let url, let link = URL(string: url), link.scheme == "https" || link.scheme == "http" {
                AsyncImage(url: link) { phase in
                    if let image = phase.image {
                        image.resizable().interpolation(.high).aspectRatio(contentMode: .fill)
                    } else {
                        letters
                    }
                }
            } else {
                letters
            }
        }
        .frame(width: size, height: size)
        .clipShape(shape)
        .accessibilityHidden(true)
    }

    private var letters: some View {
        Text(monogram)
            .font(.sans(size: size * 0.4, weight: .semibold))
            .foregroundStyle(Tone.working)
            .frame(width: size, height: size)
            .background(Tone.working.opacity(Fill.chip))
    }
}

// The harness mark belongs to its extension, never inferred from a model or an agent's name.
// Shared by Mac, iPad and iPhone avatars, including the compact thread faces (MB-706). It takes the star's place
// (MB-742; James, channel 649 [28153]): its circle while the logo loads, then the logo in it, no star under it; `star`
// once the logo can't be had (no card, no icon, offline, not an image), never an empty circle for good.
struct HarnessBadge<Star: View>: View {
    @Environment(AppModel.self) private var model: AppModel?
    let harness: String
    let size: CGFloat
    @ViewBuilder let star: Star
    @State private var loaded: (url: URL, image: Image)?
    /// the logo can't be had: the star in its place, until a later look finds it
    @State private var failed = false
    private var catalogue: HarnessBadgeCatalogue { .shared }
    private typealias Plain = HarnessBadge<EmptyView>

    var body: some View {
        let url = Plain.url(catalogue.icon(for: harness, in: model?.extensions))
        let image = url.flatMap { url in loaded?.url == url ? loaded?.image : catalogue.drawn[url] }
        // A ZStack, not a Group: SwiftUI never runs a task on an empty Group, which kept every logo from loading (MB-742).
        ZStack {
            if failed && image == nil {
                star
            } else {
                Plain.mark(image, size: size).accessibilityHidden(true)
            }
        }
        // One task a face (MB-716: a task on every row's face cost each post): the catalogue only while the logo's link
        // isn't known, then the logo, done at once when it's been drawn before.
        .task(id: HarnessBadgeCatalogue.Key(harness: harness, extensions: model?.extensions)) {
            guard let model else {
                failed = true
                return HarnessBadgeLog.once("\(harness): no app model around the avatar")
            }
            var url = Plain.url(catalogue.icon(for: harness, in: model.extensions))
            if url == nil {
                await catalogue.load(model)
                url = Plain.url(catalogue.icon(for: harness, in: model.extensions))
            }
            guard !Task.isCancelled else { return }
            guard let url else {
                catalogue.check(harness, in: model)
                failed = true
                return
            }
            guard loaded?.url != url, catalogue.drawn[url] == nil else { failed = false; return }
            let data = await HarnessBadgeImages.shared.data(url)
            guard !Task.isCancelled else { return }
            #if os(macOS)
            let decoded = data.flatMap { NSImage(data: $0) }.map { Image(nsImage: $0) }
            #else
            let decoded = data.flatMap { UIImage(data: $0) }.map { Image(uiImage: $0) }
            #endif
            guard let decoded else {
                if let data { HarnessBadgeLog.once("\(harness): \(url.absoluteString) isn't an image (\(data.count) bytes)") }
                failed = true
                return
            }
            catalogue.drawn[url] = decoded
            loaded = (url, decoded)
            failed = false
        }
    }
}

extension HarnessBadge where Star == EmptyView {
    static func harness(_ member: Member?) -> String? {
        guard let member, member.isAgent else { return nil }
        guard let harness = member.harness, !harness.isEmpty else {
            if member.handle != "mac" { HarnessBadgeLog.once("@\(member.handle): an agent with no harness from core, so the star") }
            return nil
        }
        return harness
    }

    static func url(_ icon: String?) -> URL? {
        guard let icon, let url = URL(string: icon),
              ["https", "http"].contains(url.scheme?.lowercased() ?? ""), url.host != nil else { return nil }
        return url
    }

    /// The circle, with the logo in it once there is one.
    static func mark(_ image: Image?, size: CGFloat) -> some View {
        // A white backing preserves transparent black official marks in both appearances.
        Circle().fill(.white)
            .overlay {
                if let image {
                    image.resizable().interpolation(.high).aspectRatio(contentMode: .fit)
                        .padding(size * 0.10)
                }
            }
            .frame(width: size, height: size)
            .clipShape(Circle())
            .overlay(Circle().stroke(.gray.opacity(0.35), lineWidth: 1))
    }
}

/// Where the harness logo's chain stops (member.harness → the workspace's harness extension → its publisher's cards →
/// the card's icon → its image), in the log under category harness-badge, each once a launch:
/// `log show --last 1h --predicate 'category == "harness-badge"'`.
enum HarnessBadgeLog {
    static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "harness-badge")
    private static let told = OSAllocatedUnfairLock(initialState: Set<String>())

    static func once(_ what: String) {
        guard told.withLock({ $0.insert(what).inserted }) else { return }
        log.notice("\(what, privacy: .public)")
    }
}

/// One catalogue request for all the avatars that arrive together. The model owns the answer and
/// updates the views if a catalogue refresh changes an icon's content-versioned URL.
@MainActor @Observable final class HarnessBadgeCatalogue {
    /// the apps' one; a stand-in marketplace's in tests
    static var shared = HarnessBadgeCatalogue()
    struct Key: Hashable {
        let harness: String?
        let extensions: [BoardV1.Extension]?
    }

    private let cards: MarketplaceStore
    @ObservationIgnored private var sourceKey: Set<String> = []
    /// logos drawn already, by their whole URL: a face that scrolls in draws its logo at once, not the empty circle
    @ObservationIgnored var drawn: [URL: Image] = [:]

    init(cards: MarketplaceStore? = nil) { self.cards = cards ?? MarketplaceStore() }
    @ObservationIgnored private var loading: [ObjectIdentifier: Task<Void, Never>] = [:]

    func icon(for harness: String, in extensions: [BoardV1.Extension]?) -> String? {
        guard let ext = extensions?.first(where: { $0.id == harness && $0.kind == "harness" }) else { return nil }
        return cards.card(for: ext)?.icon
    }

    func load(_ model: AppModel) async {
        let key = ObjectIdentifier(model)
        if let task = loading[key] { await task.value; return }
        let task = Task {
            if model.extensions == nil { await model.refreshExtensions() }
            let sources = Set((model.extensions ?? []).filter { $0.kind == "harness" }.map {
                "\($0.id)|\($0.version)|\($0.source?.repo ?? "")|\($0.source?.tag ?? "")"
            })
            if sources != sourceKey { cards.refresh(); sourceKey = sources }
            await cards.loadOwned(model.extensions)
        }
        loading[key] = task
        await task.value
        loading[key] = nil
    }

    /// After a load: where `harness`'s logo stops, if it has none, in the log (HarnessBadgeLog).
    func check(_ harness: String, in model: AppModel) {
        guard let list = model.extensions else {
            return HarnessBadgeLog.once("\(harness): the workspace's extensions didn't load (\(model.extensionsFailure?.message ?? "no answer"))")
        }
        guard let ext = list.first(where: { $0.id == harness && $0.kind == "harness" }) else {
            let kinds = list.filter { $0.id == harness }.map { $0.kind ?? "extension" }
            return HarnessBadgeLog.once("\(harness): no harness extension of that id among the workspace's \(list.count)"
                                       + (kinds.isEmpty ? "" : " (one of kind \(kinds.joined(separator: ", ")))"))
        }
        guard Marketplace.isInstalled(ext) else {
            return HarnessBadgeLog.once("\(harness): not on any node nor ready, so its publisher's cards aren't asked for")
        }
        guard let card = cards.card(for: ext) else {
            return HarnessBadgeLog.once("\(harness): no card for it from \(Marketplace.publisher(of: ext) ?? "?") at \(Marketplace.base.absoluteString)")
        }
        guard let icon = card.icon else { return HarnessBadgeLog.once("\(harness): its card has no icon") }
        if HarnessBadge.url(icon) == nil { HarnessBadgeLog.once("\(harness): its icon isn't an http(s) link: \(icon)") }
    }
}

/// Public catalogue images: no workspace credentials. Cache by the entire URL, including `?v=sha`,
/// and coalesce simultaneous faces. URLCache keeps bytes on disk across app launches.
actor HarnessBadgeImages {
    /// the apps' one; a stand-in's in tests
    @MainActor static var shared = HarnessBadgeImages()
    private let memory = NSCache<NSURL, NSData>()
    private var loading: [URL: Task<Data?, Never>] = [:]
    private let session: URLSession

    init(session: URLSession? = nil) {
        if let session { self.session = session }
        else {
            let config = URLSessionConfiguration.default
            config.urlCache = URLCache(memoryCapacity: 2 * 1024 * 1024, diskCapacity: 16 * 1024 * 1024,
                                       diskPath: "harness-badges")
            self.session = URLSession(configuration: config)
        }
        memory.totalCostLimit = 4 * 1024 * 1024
    }

    func data(_ url: URL) async -> Data? {
        if let data = memory.object(forKey: url as NSURL) { return data as Data }
        if let task = loading[url] { return await task.value }
        let session = session
        let task = Task<Data?, Never> {
            do {
                let (data, response) = try await session.data(from: url)
                let status = (response as? HTTPURLResponse)?.statusCode ?? 0
                guard (200..<300).contains(status), !data.isEmpty, data.count <= 2 * 1024 * 1024 else {
                    HarnessBadgeLog.once("\(url.absoluteString): answered \(status) with \(data.count) bytes")
                    return nil
                }
                return data
            } catch {
                HarnessBadgeLog.once("\(url.absoluteString): \(error.localizedDescription)")   // error-words: only to the log (HarnessBadgeLog, category harness-badge), never shown
                return nil
            }
        }
        loading[url] = task
        let data = await task.value
        loading[url] = nil
        if let data { memory.setObject(data as NSData, forKey: url as NSURL, cost: data.count) }
        return data
    }
}

// MARK: - helpers

extension Marketplace {
    /// "publisher/id", as a page's address: two parts, each a name.
    static func validPath(_ path: String) -> Bool {
        let parts = path.split(separator: "/", omittingEmptySubsequences: false)
        return parts.count == 2 && parts.allSatisfy { !$0.isEmpty && $0.count <= 100 && !$0.contains("..") }
    }

    /// Installed: on a node, in core, or on for an agent (core's `ready`).
    static func isInstalled(_ e: BoardV1.Extension) -> Bool {
        !ExtensionList.installedOn(e).isEmpty || ExtensionList.runsInCore(e) || e.state == "ready"
    }

    /// An installed one's marketplace page: its repo's owner and its id (one from core's own, pointman-ai's); none for
    /// an MCP server made here or a harness.
    static func path(of e: BoardV1.Extension) -> String? {
        guard e.kind == nil || e.kind == "extension" || e.kind == "behaviour" || e.kind == "configuration" || e.kind == "profile" else { return nil }
        let repo = e.source?.repo
        let owner = repo?.split(separator: "/").first.map(String.init) ?? "pointman-ai"
        return "\(owner)/\(e.id)"
    }

    /// The publisher whose cards would have an installed one's: its repo's owner (pointman-ai for core's own and the
    /// harnesses); none for an MCP server made here, which the index can't have.
    static func publisher(of e: BoardV1.Extension) -> String? {
        guard ["extension", "behaviour", "configuration", "profile", "harness"].contains(e.kind ?? "extension") else { return nil }
        return e.source?.repo?.split(separator: "/").first.map(String.init) ?? "pointman-ai"
    }

    /// Remove is offered for one on a machine (not one in core).
    static func removable(_ card: Card, in list: [BoardV1.Extension]?) -> Bool {
        guard let e = record(card, in: list) else { return false }
        return !ExtensionList.installedOn(e).isEmpty && !ExtensionList.runsInCore(e)
    }

    /// The online machines, each once, by name.
    @MainActor static func machines(_ model: AppModel) -> [String] {
        var seen = Set<String>()
        return (model.nodes ?? []).filter(\.online).map(\.machine).filter { seen.insert($0).inserted }.sorted()
    }

    #if os(macOS)
    /// An action's first key, as the hints say it ("j", "↩", "d d").
    static func key(_ id: String) -> String { Keys.shared.keys(id).first.map(\.symbol) ?? "" }
    #endif

    /// M: every machine, then each one alone, then every machine again.
    static func nextTarget(_ target: McpScope, machines: [String]) -> McpScope {
        guard case .some(let names) = target, names.count == 1, let i = machines.firstIndex(of: names[0]) else {
            return machines.first.map { .some([$0]) } ?? .all
        }
        return i + 1 < machines.count ? .some([machines[i + 1]]) : .all
    }
}

#if DEBUG
/// What keys-smoke reads of the manager on screen, since it has no accessibility tree: whether it shows the search's
/// results or what's installed, its rows, the row the keys are on, and each installed one's icon. Only while `on`.
@MainActor enum ExtensionsProbe {
    struct Seen: Equatable {
        var searching: Bool
        var browsing: Bool
        /// `installed:<id>` or `market:<publisher/id>`, in order
        var rows: [String]
        var highlighted: String?
        /// each installed one's icon, by id ("" for its monogram)
        var icons: [String: String]
    }

    static var on = false
    static var seen: Seen?
}
#endif

// MARK: - in Settings

/// Settings › Agents & Extensions' Marketplace: the manager, in a sheet on the Mac (Return on its row; Esc closes it),
/// pushed on the iPad and iPhone.
struct MarketplaceSection: View {
    #if os(macOS)
    @State private var browsing = false
    #endif

    var body: some View {
        Section {
            #if os(macOS)
            Button("Browse Extensions…") { browsing = true }
                .settingStop(SettingsItem.browseExtensions.id, activate: { browsing = true })
                .accessibilityIdentifier("market-browse")
                .sheet(isPresented: $browsing) {
                    NavigationStack {
                        ExtensionsManager(back: { browsing = false })
                            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { browsing = false } } }
                    }
                    .frame(minWidth: 860, minHeight: 620)
                }
            #else
            NavigationLink {
                ExtensionsManager().navigationTitle("Extensions").navigationBarTitleDisplayMode(.inline)
            } label: {
                Label("Browse Extensions", systemImage: "puzzlepiece.extension")
            }
            .accessibilityIdentifier("market-browse")
            #endif
        } header: {
            Text("Marketplace")
        } footer: {
            Text("Every Pointman extension on GitHub: official ones by Pointman, verified publishers' and the community's. See what each can do before you install it.")
        }
    }
}
