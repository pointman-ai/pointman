import AppKit
import SwiftUI

// ⌘, : Settings as a sidebar of pages beside the page (James, thread 649 [9157]: "very very messy"; the proposal,
// [9171]–[9173], and loupe's picks, [9176]), as System Settings is: the account card, then General, Appearance,
// Keys; Terminals, Agents & Extensions, Privacy & Security; Advanced. It opens on the page it was last on.
//
// All of it by keys (James, 5179 [5994]): ↑↓ (or j/k) go through the pages, showing each at once; → Tab or
// Return go into the page, whose rows are stops (SettingStop.swift: ↑↓, Return/Space, ←→, ⌫), and ← or Esc come
// back. ⌃Tab and ⌃⇧Tab are the next and previous page from anywhere. / or ⌘F search every setting: ↑↓ through
// what's found, Return lands on it. Esc clears the search, then closes the window. Not ⌘1–9: the main window's
// Channel 1–6 have those, and a menu's keys go to whichever window is in front.

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    /// the main window's, where a page's links open (MB-660); none in keys-smoke's and the tests' windows
    @Environment(Navigator.self) private var board: Navigator?
    @Environment(\.openWindow) private var openWindow
    @Environment(\.colorScheme) private var scheme
    @Bindable private var nav = SettingsNav.shared
    @State private var query = ""
    /// the search result the keys are on
    @State private var found = 0
    @FocusState private var side: SideStop?
    /// the page's row the keys are on (the page has the focus as one: .page)
    @State private var stop: String?
    @State private var order = SettingStopOrder()
    /// the window it's in, for Esc to close (the key window may be another's while keys are posted to it)
    @State private var window: NSWindow?
    /// the window's keys that work wherever the focus is: ⌃Tab and ⌘F
    @State private var monitor: Any?

    /// Where the keys are: the search field; the list of pages, as one (↑↓ change the page, not the focus, so the
    /// keys never lose their place as a page comes in); or the page, as one, its row being `stop`.
    enum SideStop: Hashable {
        case search
        case pages
        case page
    }

    var body: some View {
        HStack(spacing: 0) {
            sidebar
                .frame(width: 236)
            Rectangle().fill(.separator).frame(width: 1)
            VStack(spacing: 0) {
                header
                ScrollViewReader { proxy in
                    Form { SettingsPageContent(page: nav.page) }
                        .formStyle(.grouped)
                        .environment(\.settingStops, SettingStops(current: $stop, order: order, back: back, focusPage: focusPage))
                        .focusable()
                        .focused($side, equals: .page)
                        .focusEffectDisabled()
                        .onKeyPress(phases: [.down, .repeat]) { order.press($0, current: $stop, back: back) }
                        .task(id: LandingKey(page: nav.page, target: nav.target)) { await land(proxy) }
                        .onChange(of: stop) { _, now in
                            if let now { withAnimation(.snappy) { proxy.scrollTo(now) } }
                        }
                        .accessibilityIdentifier("settings-page")
                }
                Rectangle().fill(.separator).frame(height: 1)
                hints
            }
        }
        .frame(width: 880)
        // a height of its own, so the page scrolls (James, 649 [2235]); the window still grows if you drag it
        .frame(minHeight: 520, idealHeight: 720, maxHeight: .infinity)
        .navigationTitle(nav.page.title)
        .background(WindowReader { window = $0 })
        .onKeyPress(phases: .down) { windowKey($0) }
        .onAppear {
            if nav.target == nil { side = .pages }
            follow()
            installKeys()
        }
        .onDisappear {
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
        }
        .onChange(of: side) { follow() }
        .onChange(of: stop) { follow() }
        .environment(\.openURL, OpenURLAction { open($0) })
        .accessibilityIdentifier("settings-window")
    }

    // MARK: the sidebar

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 2) {
            searchField
                .padding(.bottom, Space.s)
            if query.isEmpty {
                ScrollView {
                    VStack(alignment: .leading, spacing: 2) {
                        accountRow
                            .padding(.bottom, Space.xs)
                        ForEach(Array(SettingsPage.groups.enumerated()), id: \.offset) { i, group in
                            if i > 0 { Rectangle().fill(.separator).frame(height: 1).padding(.vertical, Space.xs).padding(.horizontal, Space.s) }
                            ForEach(group.filter(\.shown)) { pageRow($0) }
                        }
                    }
                    .padding(.leading, Space.xs)
                }
                .scrollIndicators(.never)
                .focusable()
                .focused($side, equals: .pages)
                .focusEffectDisabled()
                .onKeyPress(keys: [.downArrow, .upArrow, "j", "k"]) { press in
                    let by = press.key == .downArrow || press.key == "j" ? 1 : -1
                    let pages = SettingsPage.all
                    if let i = pages.firstIndex(of: nav.page), pages.indices.contains(i + by) { nav.page = pages[i + by] }
                    return .handled
                }
                .onKeyPress(keys: [.rightArrow, .return, .tab, "l"]) { press in
                    guard press.key != .tab || press.modifiers.isEmpty else { return .ignored }
                    enterPage()
                    return .handled
                }
                .accessibilityIdentifier("settings-pages")
            } else {
                results
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, Space.s)
        .padding(.top, Space.m)
        .padding(.bottom, Space.s)
        .background(.background.secondary)
    }

    private var searchField: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField("Search settings", text: $query)
                .textFieldStyle(.plain)
                .focused($side, equals: .search)
                .onChange(of: query) { found = 0 }
                .onKeyPress(.downArrow) { found = min(found + 1, max(hits.count - 1, 0)); return .handled }
                .onKeyPress(.upArrow) { found = max(found - 1, 0); return .handled }
                .onKeyPress(.return) {
                    if hits.indices.contains(found) { go(to: hits[found]) }
                    return .handled
                }
                .onKeyPress(.escape) {
                    if query.isEmpty { side = .pages } else { query = "" }
                    return .handled
                }
                .accessibilityIdentifier("settings-search")
            if query.isEmpty {
                Text("/").font(.mono(.caption).weight(.semibold)).foregroundStyle(.secondary)
                    .padding(.horizontal, 5).padding(.vertical, 1)
                    .background(RoundedRectangle(cornerRadius: Radius.chip).fill(.secondary.opacity(0.14)))
            }
        }
        .padding(.horizontal, Space.s).padding(.vertical, 6)
        .background(RoundedRectangle(cornerRadius: Radius.control).fill(.quaternary.opacity(0.6)))
        .overlay(RoundedRectangle(cornerRadius: Radius.control)
            .strokeBorder(side == .search ? Tone.working : .clear, lineWidth: 1.5))
    }

    private var hits: [SettingsItem] { SettingsItem.search(query) }

    private var results: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 2) {
                if hits.isEmpty {
                    Text("Nothing called that").foregroundStyle(.secondary).padding(Space.s)
                }
                ForEach(Array(hits.enumerated()), id: \.element.id) { i, item in
                    Button { go(to: item) } label: {
                        HStack(spacing: Space.s) {
                            Image(systemName: item.page.symbol).frame(width: 18).foregroundStyle(.secondary)
                            VStack(alignment: .leading, spacing: 1) {
                                Text(item.title).lineLimit(1)
                                Text(item.page.title).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, Space.s).padding(.vertical, 5)
                        .background(RoundedRectangle(cornerRadius: Radius.control)
                            .fill(i == found ? Tone.working.opacity(Fill.chip) : .clear))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("settings-result-\(item.id)")
                }
            }
        }
    }

    private var accountRow: some View {
        sideRow(.account) {
            Avatar(member: model.me, size: 34)
            VStack(alignment: .leading, spacing: 1) {
                Text(model.me?.name ?? "Your account").fontWeight(.semibold).lineLimit(1)
                Text("Account & devices").font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    private func pageRow(_ page: SettingsPage) -> some View {
        sideRow(page) {
            Image(systemName: page.symbol)
                .font(.system(size: 12, weight: .medium))
                .frame(width: 22, height: 22)
                .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary))
                .foregroundStyle(nav.page == page ? Brand.mark(scheme) : .primary)
            Text(page.title).lineLimit(1)
        }
    }

    /// A page in the sidebar: picked when you click it or the keys land on it; the page showing is marked by the
    /// mark's dot (the highlight: white by night, black by day), and while the keys are in the list, by their highlight.
    private func sideRow<Label: View>(_ page: SettingsPage, @ViewBuilder label: () -> Label) -> some View {
        let picked = nav.page == page
        let keyed = picked && side == .pages
        return HStack(spacing: Space.s) {
            label()
            Spacer(minLength: 0)
            if let count = waiting(page), count > 0 {
                Text("\(count)").font(.caption2.weight(.bold)).foregroundStyle(.white)
                    .padding(.horizontal, 5).frame(minWidth: 17, minHeight: 17)
                    .background(Capsule().fill(Tone.needsYou))
                    .accessibilityLabel("\(count) waiting")
            }
        }
        .padding(.horizontal, Space.s).padding(.vertical, page == .account ? 6 : 4)
        .background {
            RoundedRectangle(cornerRadius: Radius.control)
                .fill(keyed ? Tone.working.opacity(Fill.chip) : picked ? Color.secondary.opacity(0.14) : .clear)
        }
        .overlay(alignment: .leading) {
            if picked {
                Circle().fill(Brand.mark(scheme)).frame(width: 6, height: 6)
                    .offset(x: -6)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture { show(page) }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("settings-page-\(page.rawValue)")
    }

    /// A link on a page (a machine, an agent, an extension: MB-660) opens where the main window's links do, that window
    /// brought forward; Settings' own (a page, the vault for a secret) land here. A web link the main window doesn't take
    /// opens in the browser.
    private func open(_ url: URL) -> OpenURLAction.Result {
        guard let board, board.handle(url, links: (model.config ?? AppConfig()).linksOpen) else { return .systemAction }
        if !Self.landsHere(url) { openWindow(id: "main") }
        return .handled
    }

    /// Whether a link opens in Settings itself: a settings link, or a secret (the vault).
    nonisolated static func landsHere(_ url: URL) -> Bool {
        if SettingsNav.link(url) != nil { return true }
        if case .secret? = AppModel.route(for: url) { return true }
        return false
    }

    /// what's waiting on you on a page: devices to let in, machines to approve
    private func waiting(_ page: SettingsPage) -> Int? {
        switch page {
        case .account:
            let net = DeviceNetwork(devices: model.myDevices ?? [])
            return net.devices.filter { net.canLetIn($0) }.count
        case .security:
            return model.machineProblems.contains { $0.kind == .keys } ? 1 : 0
        default:
            return nil
        }
    }

    // MARK: the page

    private var header: some View {
        HStack(spacing: Space.m) {
            Text(nav.page.title).font(.title2.weight(.bold))
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("settings-title")
            Spacer()
        }
        .padding(.horizontal, Space.xl).padding(.top, Space.l).padding(.bottom, Space.xs)
    }

    private var hints: some View {
        let keys: [(String, String)] = switch side {
        case _ where nav.typing: [("Return", "next row"), ("↑↓", "rows"), ("⌘Return", "save"), ("Esc", "back to the row")]
        case .page where nav.form: [("↑↓", "rows"), ("Return", "do it"), ("←→", "change"), ("⌘Return", "save"), ("Esc", "cancel")]
        case .search: [("↑↓", "results"), ("Return", "go"), ("Esc", "clear")]
        case .page: [("↑↓", "rows"), ("Return", "do it"), ("←→", "change"), ("⌫", "remove"), ("Esc", "back"), ("⌃Tab", "next page")]
        default: [("↑↓", "pages"), ("→", "into the page"), ("/", "search"), ("⌃Tab", "next page"), ("Esc", "close")]
        }
        return HStack(spacing: Space.l) {
            ForEach(keys, id: \.0) { key, what in
                (Text(key).fontWeight(.semibold).foregroundStyle(.primary) + Text(" " + what).foregroundStyle(.secondary))
                    .font(.mono(.caption))
            }
            Spacer()
        }
        .padding(.horizontal, Space.l)
        .frame(height: 28)
        .accessibilityIdentifier("settings-hints")
    }

    // MARK: keys

    private func show(_ page: SettingsPage) {
        nav.page = page
        stop = nil
        side = .pages
    }

    /// The keys back on the page's rows from a field on it. A field's focus counts as the page's, so `side` may
    /// still say .page with nothing focused once the field lets go: set it afresh.
    private func focusPage() {
        guard side == .page else { side = .page; return }
        side = nil
        DispatchQueue.main.async { side = .page }
    }

    /// Back to the sidebar from the page.
    private func back() {
        stop = nil
        side = .pages
    }

    /// Into the page: its first stop, once it's drawn.
    private func enterPage() {
        side = .page
        Task {
            for _ in 0..<60 {
                if let first = order.next(after: nil, by: 1) { stop = first; return }
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
    }

    /// Where the keys are, for the hints and keys-smoke: "search", "pages", or the page's row.
    private func follow() {
        nav.keysAt = switch side {
        case .search: "search"
        case .pages: "pages"
        case .page: stop ?? "page"
        case nil: nil
        }
    }

    /// A search's pick: its page, then its row.
    private func go(to item: SettingsItem) {
        query = ""
        nav.page = item.page
        nav.target = item.id
    }

    /// Once the page shows: the row asked for (a search's, a link's), or the sidebar.
    private func land(_ proxy: ScrollViewProxy) async {
        guard let target = nav.target else { return }
        for _ in 0..<20 {
            if order.ids.contains(target) { break }
            try? await Task.sleep(for: .milliseconds(50))
        }
        withAnimation(.snappy) { proxy.scrollTo(target, anchor: .center) }
        nav.target = nil
        if order.ids.contains(target) {
            side = .page
            stop = target
        } else if let first = order.next(after: nil, by: 1) {
            side = .page
            stop = first
        } else {
            side = .pages
        }
    }

    /// Keys for this window that mustn't depend on where SwiftUI's focus is: ⌃Tab and ⌃⇧Tab (AppKit's own focus
    /// keys, which a view may not be asked) and ⌘F. ⌃Tab also brings the keys back to the sidebar.
    private func installKeys() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            guard let window, event.window === window, window.attachedSheet == nil else { return event }
            let mods = event.modifierFlags.intersection([.command, .control, .option, .shift])
            if event.keyCode == 48, mods.contains(.control), !mods.contains(.command) {     // ⌃Tab, ⌃⇧Tab
                step(mods.contains(.shift) ? -1 : 1)
                return nil
            }
            if mods == .command, event.charactersIgnoringModifiers == "f" {
                side = .search
                return nil
            }
            return event
        }
    }

    /// The page `by` along in the sidebar, round at the ends; with the keys in the sidebar unless `focus` is false.
    private func step(_ by: Int, focus: Bool = true) {
        let pages = SettingsPage.all
        let i = pages.firstIndex(of: nav.page) ?? 0
        let next = pages[(i + by + pages.count) % pages.count]
        if focus { show(next) } else { nav.page = next }
    }

    private func windowKey(_ press: KeyPress) -> KeyPress.Result {
        // a form open on the page (MCP servers' Add or Edit) takes Esc and ⌘Return first, wherever the keys are on it
        if side != .search, side != .pages, let keys = nav.formKeys, keys(press) == .handled { return .handled }
        let mods = press.modifiers.subtracting([.numericPad, .function, .capsLock])
        // ⌃Tab, ⌃⇧Tab: the next page, the one before (the monitor's, when AppKit asks a view at all)
        if press.key == .tab, mods.contains(.control) {
            step(mods.contains(.shift) ? -1 : 1)
            return .handled
        }
        // / or ⌘F: search (a / typed into a field on the page is the field's)
        let typing = (window ?? NSApp.keyWindow)?.firstResponder is NSTextView
        if (press.key == "/" && mods.isEmpty && !typing) || (press.key == "f" && mods == .command) {
            side = .search
            return .handled
        }
        if press.key == .escape {
            // a row with keys of its own (Keep awake's date row) takes Esc before the page's back
            if side == .page, order.press(press, current: $stop, back: back) == .handled { return .handled }
            if side == .page { back() } else { (window ?? NSApp.keyWindow)?.performClose(nil) }
            return .handled
        }
        return .ignored
    }
}

/// The window a view is in, once it's in one.
private struct WindowReader: NSViewRepresentable {
    let found: (NSWindow?) -> Void

    func makeNSView(context: Context) -> NSView { Reader(found: found) }
    func updateNSView(_ view: NSView, context: Context) {}

    final class Reader: NSView {
        let found: (NSWindow?) -> Void
        init(found: @escaping (NSWindow?) -> Void) {
            self.found = found
            super.init(frame: .zero)
        }
        required init?(coder: NSCoder) { nil }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            let window = self.window
            DispatchQueue.main.async { self.found(window) }
        }
    }
}

/// What a page's landing waits on: the page and the row asked for.
private struct LandingKey: Hashable {
    let page: SettingsPage
    let target: String?
}
