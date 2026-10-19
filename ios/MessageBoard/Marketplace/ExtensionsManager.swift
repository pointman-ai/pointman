import SwiftUI

// The extensions manager, as VS Code's (James, thread 9921 [12540]): the workspace's installed extensions, then the
// marketplace's, searched and filtered, and each one's page with what it can do before you install it. A panel kind on
// the Mac and in Settings › Agents & Extensions; on the iPad and iPhone from Settings and the + menu's panes. Opened by
// `pointman://extensions/{publisher}/{id}` (the website's Open in Pointman) on that extension's page.
//
// On the Mac it's the keyboard's (James, 5179 [5994]): typing searches as soon as it opens, ↑/↓ move from the field
// too, Return opens; out of the field, keys.toml's extensions.* (j/k, l, h, I to install, U to update, ⌫ to remove,
// T, C and S for tier, kind and sort, / back to the field) and any other letter is typed into the search. Wide, the
// page shows beside the list, of the row the keys are on. Shared with the Mac.

struct ExtensionsManager: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openURL) private var openURL
    /// the page it opens on, `publisher/id` (a link's), else Browse
    var start: String? = nil
    /// it takes the keys when this turns true (its panel got the focus), and when it shows with it true
    var focusWhen = true
    /// set true to put the keys in its search, Browse showing (the Mac's ⇧⌘X): it sets it back to false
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
            // a community extension's Install, or one core said is unverified: its warning first (James, thread 9921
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
        // since it last asked (James, thread 9921 [14478]: resolve 0.3.0 here, 0.4.1 in core and on the machine)
        .task { await reload() }
        .onReceive(NotificationCenter.default.publisher(for: GitHubSettingsView.becameActive)) { _ in Task { await reload() } }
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
            MarketplaceFilters(store: shop, focus: $focus, move: move, openHighlighted: openHighlighted, leave: leaveField)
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

    @ViewBuilder private var rowsList: some View {
        let installed = installedShown
        if !installed.isEmpty {
            header("Installed")
            ForEach(installed, id: \.id) { e in
                InstalledExtensionRow(ext: e, standing: installedStanding(e), on: highlighted == "installed:\(e.id)")
                    .id("installed:\(e.id)")
                    .contentShape(Rectangle())
                    .onTapGesture { highlighted = "installed:\(e.id)"; openInstalled(e) }
                Divider().padding(.leading, Space.m + MarketplaceCardRow.iconSize + Space.m)
            }
        }
        header(shop.query.words.isEmpty && shop.query.tiers.isEmpty && shop.query.kind == nil ? "Marketplace" : "Results")
        ForEach(shop.cards) { card in
            MarketplaceCardRow(card: card, standing: Marketplace.standing(card, in: model.extensions),
                               working: shop.working[card.id] != nil, on: highlighted == "market:\(card.path)")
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
            .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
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

    /// The workspace's installed extensions, needing you first, while nothing's searched or filtered.
    private var installedShown: [BoardV1.Extension] {
        let q = shop.query
        guard q.words.isEmpty, q.tiers.isEmpty, q.kind == nil else { return [] }
        return ExtensionList.ordered(model.extensions ?? []).filter(Marketplace.isInstalled)
    }

    /// Where an installed one stands against the marketplace's card for it, if Browse has that card.
    private func installedStanding(_ e: BoardV1.Extension) -> Marketplace.Standing? {
        shop.cards.first { $0.id == e.id }.map { Marketplace.standing($0, in: model.extensions) }
    }

    /// The rows the keys move through, in order.
    private var rowIDs: [String] {
        installedShown.map { "installed:\($0.id)" } + shop.cards.map { "market:\($0.path)" }
    }

    /// The page of the highlighted row (wide: shown beside the list).
    private var highlightedPath: String? {
        guard let id = highlighted ?? rowIDs.first else { return nil }
        if id.hasPrefix("market:") { return String(id.dropFirst(7)) }
        if id.hasPrefix("installed:"), let e = model.extensions?.first(where: { "installed:\($0.id)" == id }) {
            return Marketplace.path(of: e)
        }
        return nil
    }

    /// The online machines, an Install's choices.
    private var machines: [String] { Marketplace.machines(model) }

    // MARK: doing

    /// The marketplace's list and the page showing, and the workspace's extensions, read again.
    private func reload() async {
        shop.refresh()
        await model.refreshExtensions()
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

    /// An installed one opens its marketplace page; one the index can't have (an MCP server you made, a client)
    /// opens Settings › Agents & Extensions at its row.
    private func openInstalled(_ e: BoardV1.Extension) {
        if let path = Marketplace.path(of: e) {
            show(path)
        } else if let url = URL(string: "pointman://settings/agents#agents.extension.\(e.id)") {
            openURL(url)
        }
    }

    private func openHighlighted() {
        guard let id = highlighted ?? rowIDs.first else { return }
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

    /// Esc in the field with nothing typed, or ↓ past it: the keys go to the list.
    private func leaveField() {
        if highlighted == nil { highlighted = rowIDs.first }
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
        case .act("extensions.tier"): shop.query.tiers = MarketplaceFilters.nextTier(shop.query.tiers); shop.search(); return .handled
        case .act("extensions.kind"): shop.query.kind = MarketplaceFilters.nextKind(shop.query.kind); shop.search(); return .handled
        case .act("extensions.sort"): shop.query.sort = MarketplaceFilters.nextSort(shop.query); shop.search(); return .handled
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
                if !shop.query.words.isEmpty || !shop.query.tiers.isEmpty || shop.query.kind != nil {
                    shop.query = Marketplace.Query(sort: shop.query.sort)
                    shop.search()
                    return .handled
                }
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

    /// The keys, at the foot of the list.
    private var hints: some View {
        func k(_ id: String) -> String { Marketplace.key(id) }
        var line = "\(k("extensions.next"))/\(k("extensions.previous")) Move · \(Keys.shared.label("extensions.open")) Open · "
        line.append("\(k("extensions.install")) Install on \(target.isAll ? "every machine" : ExtensionList.list(target.names))")
        line.append(" (\(k("extensions.machine")) picks) · \(k("extensions.tier")) Tier · \(k("extensions.kind")) Kind · \(k("extensions.sort")) Sort")
        line.append(" · \(k("extensions.search")) Search")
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

/// The search field, the tier and kind chips, and the sort.
struct MarketplaceFilters: View {
    @Bindable var store: MarketplaceStore
    var focus: FocusState<ExtensionsManager.Focus?>.Binding
    let move: (Int) -> Void
    let openHighlighted: () -> Void
    let leave: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: Space.s) {
            field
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
            TextField("Search extensions", text: $store.query.q)
                .textFieldStyle(.plain)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                .submitLabel(.search)
                #endif
                .focused(focus, equals: .field)
                .onChange(of: store.query.q) { _, _ in store.search(after: .milliseconds(250)) }
                .onSubmit { openHighlighted() }
                .onKeyPress(.downArrow) { move(1); return .handled }
                .onKeyPress(.upArrow) { move(-1); return .handled }
                .onKeyPress(.escape) {
                    if !store.query.q.isEmpty { store.query.q = ""; return .handled }
                    leave()
                    return .handled
                }
                .onKeyPress(.tab) { leave(); return .handled }
                .accessibilityIdentifier("market-search")
            if !store.query.q.isEmpty {
                Button { store.query.q = "" } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.tertiary) }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Clear the search")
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
/// the workspace has it.
struct MarketplaceCardRow: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let card: Marketplace.Card
    let standing: Marketplace.Standing
    var working = false
    /// the keys are on it
    var on = false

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
                    StandingTag(standing: standing, working: working)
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
        .accessibilityIdentifier("market-card-\(card.path)")
    }
}

/// An installed extension, in the manager's Installed section: as its row in Settings › Extensions says it, at the
/// version its machines run (the oldest one's), not the catalogue's newest.
struct InstalledExtensionRow: View {
    let ext: BoardV1.Extension
    /// against the marketplace's card for it, if Browse has one
    let standing: Marketplace.Standing?
    var on = false

    var body: some View {
        HStack(alignment: .top, spacing: Space.m) {
            Image(systemName: ExtensionList.icon(ext)).font(.title3).foregroundStyle(.secondary)
                .frame(width: MarketplaceCardRow.iconSize, height: MarketplaceCardRow.iconSize)
                .background(RoundedRectangle(cornerRadius: Radius.control, style: .continuous).fill(Color.primary.opacity(0.05)))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: Space.xs) {
                    Text(ext.name).font(.body.weight(.semibold)).lineLimit(1)
                    if let have = Marketplace.lowest(ext), have.contains(".") {
                        Text(have).font(.caption.monospacedDigit()).foregroundStyle(.tertiary)
                    }
                    Spacer(minLength: Space.xs)
                    if let standing, case .update = standing { StandingTag(standing: standing) }
                }
                if let trouble = ExtensionList.problem(ext) {
                    Text(trouble).font(.caption.weight(.medium)).foregroundStyle(Tone.needsYou)
                }
                Text(ExtensionList.place(ext)).font(.caption).foregroundStyle(.secondary).lineLimit(2)
            }
        }
        .padding(.horizontal, Space.m).padding(.vertical, Space.s)
        .background(on ? Tone.working.opacity(Fill.chip) : .clear)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("market-installed-\(ext.id)")
    }
}

/// Installed, Update or Working, beside a card.
struct StandingTag: View {
    let standing: Marketplace.Standing
    var working = false

    var body: some View {
        if working {
            MarkLoader().controlSize(.mini)
        } else {
            switch standing {
            case .available: EmptyView()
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
/// says them: loupe, thread 9921 [12591]).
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
            .font(.system(size: size * 0.4, weight: .semibold, design: .rounded))
            .foregroundStyle(Tone.working)
            .frame(width: size, height: size)
            .background(Tone.working.opacity(Fill.chip))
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
    /// an MCP server made here or a client.
    static func path(of e: BoardV1.Extension) -> String? {
        guard e.kind == nil || e.kind == "extension" || e.kind == "behaviour" || e.kind == "profile" else { return nil }
        let repo = e.source?.additionalProperties.value["repo"] as? String
        let owner = repo?.split(separator: "/").first.map(String.init) ?? "pointman-ai"
        return "\(owner)/\(e.id)"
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
