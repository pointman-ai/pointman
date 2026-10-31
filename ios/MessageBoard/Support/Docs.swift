import SwiftUI
import WebKit

// Our docs inside the apps (James, 868 [1922]): a link to a Spacesheep page, or to one of our docs on
// GitHub that has a page, opens in the app as the rendered page instead of in the browser. Which
// docs have pages, and where, comes from core (GET /v1/workspaces/{ws}/docs, refreshed by
// AppModel.refreshDocs); before core has said, the pages published by hand are the fallback. The pages are private, so the first one asks for a Spacesheep sign-in, kept from then on:
// the iPhone shows them in Safari's in-app view (where Google's sign-in works too), the Mac above the
// thread, in its column, or filling the window (James, 1018 [2376]). A doc with no page yet still
// opens on GitHub. Shared with the Mac.

enum Docs {
    /// docs/dev pages published on Spacesheep by hand (docs/dev/tools/spaces.json); README is the index.
    static let published: Set<String> = ["agents-mcp", "api", "apps", "arch-prd", "architecture", "cli",
                                         "mac-agent", "operations", "overview", "server"]
    /// the repo the docs are in (it moved here from jamescalam/message-board on 7 Oct)
    static let repo = "pointman-ai/pointman"
    static let index = "docs/dev/README.md"

    /// Core's pages, by the doc's path in the repo (docs/dev/extensions.md); empty until core has said.
    nonisolated(unsafe) static var pages: [String: URL] = [:]

    /// Takes core's list of docs (`source` nil is the index).
    static func learn(_ docs: [(source: String?, page: String)]) {
        var known: [String: URL] = [:]
        for doc in docs {
            if let url = URL(string: doc.page), url.scheme == "https" { known[doc.source ?? index] = url }
        }
        pages = known
    }

    /// The page to show in the app for a link, or nil to open it as before.
    static func page(for url: URL) -> URL? {
        guard let host = url.host?.lowercased(), url.scheme == "https" else { return nil }
        if host == "spacesheep.dev" || host.hasSuffix(".spacesheep.dev") { return url }
        guard host == "github.com" || host == "www.github.com" else { return nil }
        // /jamescalam/message-board/blob/<any branch or commit>/<path>
        let parts = url.path.split(separator: "/").map(String.init)
        guard parts.count >= 5, "\(parts[0])/\(parts[1])" == repo, parts[2] == "blob" else { return nil }
        let path = parts[4...].joined(separator: "/")
        var page: URLComponents?
        if let known = pages[path] {
            page = URLComponents(url: known, resolvingAgainstBaseURL: false)
        } else if parts.count == 7, parts[4] == "docs", parts[5] == "dev", parts[6].hasSuffix(".md") {
            let name = String(parts[6].dropLast(3))
            if let space = name == "README" ? "docs" : published.contains(name) ? name : nil {
                page = URLComponents(string: "https://spacesheep.dev/@james/message-board-\(space)")
            }
        }
        guard var page else { return nil }
        if let fragment = url.fragment, !fragment.hasPrefix("L") { page.fragment = fragment }   // a heading, not a line
        return page.url
    }
}


#if os(macOS)
/// A page open above a thread (James, 1018 [2376]): the page and the talk about it in one column,
/// each thread keeping its own (Navigator.pages). Its web view lives in `page`, so it keeps its
/// place while the column changes around it: full window and back, another thread and back.
@MainActor @Observable final class OpenPage {
    let page = WebPageModel()
    private(set) var url: URL

    init(url: URL) { self.url = url }

    /// Another link while it's open: the same pane, the new page.
    func show(_ url: URL) {
        self.url = url
        page.navigate(to: url)
    }
}

/// A page above the open thread: its bar, then the page. Right-click anything on it › Add to Chat
/// puts that element in the reply below (PageRefs).
struct PagePane: View {
    @Environment(Navigator.self) private var nav
    @Environment(\.panelBar) private var panelBar
    let thread: Int
    let open: OpenPage
    /// in a Tiles panel beside the thread: the panel's strip zooms and closes it
    var inPanel = false
    /// its name, whatever page it's on: a sign-in's extension ("Rota"; James, Rota thread 8028 [8035])
    var title: String? = nil

    /// In a panel its corners are the panel's (James, 5966 [5967]: the page's square ones showed outside the
    /// panel's rounded edge): its bar's top two, unless the panel's strip is above it, and the page's bottom two.
    /// Only the page's: a thread's title bar and reply box keep theirs (rounding those looped the Mac's layout
    /// at launch, 1018 [6007]).
    private var corner: CGFloat { inPanel ? Radius.card : 0 }
    private var barCorner: CGFloat { inPanel && panelBar != .always ? Radius.card : 0 }

    var body: some View {
        let page = open.page
        VStack(spacing: 0) {
            HStack(spacing: 4) {
                Image(systemName: "doc.richtext").foregroundStyle(.secondary)
                Text(title ?? (page.title.isEmpty ? (open.url.host ?? "Page") : page.title))
                    .font(.callout.weight(.semibold)).lineLimit(1).truncationMode(.middle)
                    .help("Right-click anything on the page › Add to Chat puts it in your reply")
                if page.loading { MarkLoader().controlSize(.small).padding(.leading, 4) }
                Spacer(minLength: 8)
                if page.canGoBack {
                    Button { page.web?.goBack() } label: { Image(systemName: "chevron.backward").hoverTarget() }
                        .help("The page before this one")
                }
                Button { if page.held { page.loadNow() } else { page.web?.reload() } } label: { Image(systemName: "arrow.clockwise").hoverTarget() }
                    .help(page.held ? "Load" : "Reload")
                Button { NSWorkspace.shared.open(page.web?.url ?? open.url) } label: { Image(systemName: "safari").hoverTarget() }
                    .help("Open in Browser")
                if !inPanel {
                    Button { withAnimation(.snappy(duration: 0.25)) { nav.pageFull.toggle() } } label: {
                        Image(systemName: nav.pageFull ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
                            .hoverTarget()
                    }
                    .help(nav.pageFull ? "Show the thread again" : "Fill the window with the page")
                    .accessibilityLabel(nav.pageFull ? "Show the thread" : "Full window")
                    Button { withAnimation(.snappy(duration: 0.25)) { nav.closePage(thread) } } label: {
                        Image(systemName: "xmark").hoverTarget()
                    }
                    .help("Close the page")
                    .accessibilityLabel("Close the page")
                }
            }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            .padding(.horizontal, 12).padding(.vertical, 5)
            .background(.bar, in: UnevenRoundedRectangle(topLeadingRadius: barCorner, topTrailingRadius: barCorner, style: .continuous))
            .overlay(alignment: .bottom) { Divider() }
            DocWebView(page: page, url: open.url, bottomCorners: corner) { pick, url in
                NotificationCenter.default.post(name: .addToReply, object: PageAddition(thread: thread, pick: pick, page: url))
            }
            .overlay { if page.held { HeldPage(name: open.url.host() ?? open.url.absoluteString) { page.loadNow() } } }
        }
    }
}

/// The open thread with its page above it: the page on top, the thread below, split where you drag
/// the line between them; or the page alone, filling the window. The thread stays the same view
/// throughout, so its draft and its place survive the page coming and going.
struct PageSplit<Thread: View>: View {
    let thread: Int
    let open: OpenPage?
    let full: Bool
    @ViewBuilder var content: Thread
    @AppStorage("pageSplit") private var split = 0.55
    @State private var dragFrom: Double?

    var body: some View {
        GeometryReader { geo in
            let height = geo.size.height
            let filled = full && open != nil
            VStack(spacing: 0) {
                if let open {
                    PagePane(thread: thread, open: open)
                        .id(ObjectIdentifier(open))             // its own web view and delegate, per page
                        .frame(height: filled ? height : pageHeight(height))
                    if !filled { divider(height) }
                }
                content
                    .frame(maxHeight: filled ? 0 : .infinity)
                    .clipped()
                    .allowsHitTesting(!filled)
                    .accessibilityHidden(filled)
            }
        }
    }

    /// the page's share, keeping room for both it and the thread's title, posts and reply box
    private func pageHeight(_ height: CGFloat) -> CGFloat {
        max(120, min(height * split, height - 220))
    }

    private func divider(_ height: CGFloat) -> some View {
        Color(nsColor: .separatorColor).frame(height: 1)
            .frame(maxWidth: .infinity).frame(height: 7)
            .contentShape(Rectangle())
            .pointerStyle(.rowResize)
            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .global)
                .onChanged { drag in
                    let from = dragFrom ?? split
                    dragFrom = from
                    split = min(0.85, max(0.15, from + drag.translation.height / max(height, 1)))
                }
                .onEnded { _ in dragFrom = nil })
            .accessibilityHidden(true)
    }
}

/// A doc page in the Mac's detail column on its own, where there's no thread to put it above
/// (Today, a card): the page, with Close, Back, Reload and Open in Browser.
struct DocPageView: View {
    @Environment(Navigator.self) private var nav: Navigator?
    let url: URL
    @State private var page = WebPageModel()

    var body: some View {
        DocWebView(page: page, url: url)
            .overlay { if page.held { HeldPage(name: url.host() ?? url.absoluteString) { page.loadNow() } } }
            .navigationTitle(SignInPages.title(for: url.absoluteString) ?? (page.title.isEmpty ? (url.host ?? "Doc") : page.title))
            .toolbar {
                ToolbarItemGroup {
                    Button { close() } label: { Image(systemName: "xmark") }
                        .help("Close the page").accessibilityLabel("Close the page")
                    Button { page.web?.goBack() } label: { Image(systemName: "chevron.backward") }
                        .disabled(!page.canGoBack).help("The page before this one")
                    Button { page.web?.reload() } label: { Image(systemName: "arrow.clockwise") }.help("Reload")
                    Button { NSWorkspace.shared.open(page.web?.url ?? url) } label: { Image(systemName: "safari") }
                        .help("Open in Browser")
                }
            }
            .overlay(alignment: .top) {
                if page.loading { MarkLoader().controlSize(.small).padding(Space.s) }
            }
    }

    /// back to what was under it (a thread, a file), however it was reached
    private func close() {
        guard let nav, let at = nav.detailPath.lastIndex(of: .doc(url)) else { return }
        nav.detailPath.removeSubrange(at...)
    }
}

@MainActor @Observable final class WebPageModel {
    var title = ""
    var loading = false
    var canGoBack = false
    /// not loaded by itself this launch (PageLoads): it waits for Load
    private(set) var held = !PageLoads.automatic
    @ObservationIgnored private var heldURL: URL?
    /// made once and kept here, not by SwiftUI, so the page keeps its place when its view is rebuilt
    @ObservationIgnored private(set) var web: PageWebView?
    /// its first load is timed, from the web view made to the page loaded ("PERF page")
    @ObservationIgnored private var timing: (key: String, host: String)?

    /// The page's web view, made the first time with the default (persistent) website data, so a
    /// sign-in lasts.
    func webView(loading url: URL) -> PageWebView {
        if let web { return web }
        let config = WKWebViewConfiguration.board()
        config.websiteDataStore = .default()
        let picker = PagePicker.install(in: config.userContentController)
        let web = PageWebView(frame: .zero, configuration: config)
        picker.web = web
        web.allowsBackForwardNavigationGestures = true
        self.web = web
        if held { heldURL = url } else { load(url, in: web) }
        return web
    }

    /// Another page in the same web view: loaded, or while it's held, the one Load loads.
    func navigate(to url: URL) {
        if held { heldURL = url } else if let web { load(url, in: web) }
    }

    /// The page held this launch, loaded now that it's asked for.
    func loadNow() {
        guard held, let web, let url = heldURL else { return }
        held = false
        load(url, in: web)
    }

    private func load(_ url: URL, in web: WKWebView) {
        PageLoads.starting()
        timing = ("page-\(ObjectIdentifier(self).hashValue)", url.host() ?? "")
        Perf.start(timing!.key)
        web.load(URLRequest(url: url))
    }

    /// Its first load ended (loaded or not).
    func loaded(_ ok: Bool) {
        if ok { PageLoads.clear() }                  // the app got through a page: pages load by themselves again
        guard let t = timing else { return }
        timing = nil
        Perf.end(t.key, t.host + (ok ? "" : " (failed)"), as: "page")
    }
}

/// Pages wait to be asked for after a launch that stopped responding while its pages loaded (9 Oct, from
/// 16:25 UTC: launch after launch froze as the page panels loaded, inside macOS's own code, any build;
/// without its pages the app ran normally; thread 6216). A file marks pages loading; it goes once a page
/// has loaded, or once the app has gone on answering for 15 s. A launch that finds it there didn't get
/// that far: its pages wait for Load, and one that loads clears it.
@MainActor enum PageLoads {
    private static let mark = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
        .appending(path: PairedBoard.folder() + (PairedBoard.usable ? "/pages-loading" : "/pages-loading.tests"))   // tests share the app's container
    /// pages load by themselves: the last launch left no mark, or this one has since got through a page
    private(set) static var automatic: Bool = mark.map { !FileManager.default.fileExists(atPath: $0.path) } ?? true
    private static var marked = false

    /// A page is about to load: marked until the app shows it got through.
    static func starting() {
        guard !marked, let mark else { return }
        marked = true
        try? FileManager.default.createDirectory(at: mark.deletingLastPathComponent(), withIntermediateDirectories: true)
        FileManager.default.createFile(atPath: mark.path, contents: Data())
        Task {
            try? await Task.sleep(for: .seconds(15))
            clear()
        }
    }

    /// The app got through its pages: from now on, and next launch, they load by themselves (pages
    /// already held wait for their Load).
    static func clear() {
        automatic = true
        guard let mark else { return }
        try? FileManager.default.removeItem(at: mark)
    }
}

/// A page held this launch (PageLoads): where it is, why it waits, and Load, which takes the keys when its
/// panel is the focused one (Return), as everything on the Mac does (James, 5179 [5994]).
struct HeldPage: View {
    @Environment(\.panelFocused) private var panelFocused
    @FocusState private var focused: Bool
    /// what the page is: its host, or a pane's title
    let name: String
    let load: () -> Void

    var body: some View {
        VStack(spacing: Space.s) {
            Image(systemName: "pause.circle").font(.title2).foregroundStyle(.secondary)
            Text(name).font(.headline)
            Text("Not loaded yet: last time the app stopped responding while pages loaded.")
                .font(.callout).foregroundStyle(.secondary).multilineTextAlignment(.center)
            Button("Load Page", action: load)
                .focused($focused)
                .onKeyPress(.return) { load(); return .handled }
        }
        .onChange(of: panelFocused, initial: true) { _, now in focused = now }
        .padding(Space.l)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Color(nsColor: .windowBackgroundColor))
        .accessibilityIdentifier("held-page")
    }
}

/// Holds a view that outlives SwiftUI's hosts for it (a page's web view, a terminal), so moving it
/// between views moves that one view. SwiftUI can make a second host for it and drop it again (a panel
/// appearing, MB-334): the second took the view and went, and the host left on screen stayed empty, a
/// blank terminal or page. So a host on screen takes the view back whenever it's elsewhere off screen,
/// and a host leaving the window hands it to one still there.
class KeptViewHost: NSView {
    private weak var kept: NSView?
    private static let hosts = NSHashTable<KeptViewHost>.weakObjects()

    /// This host shows `view`: at once when SwiftUI has just made it (`force`), else once no host on
    /// screen has it (an update, so two hosts on screen don't pass it back and forth). An update off
    /// screen waits too: SwiftUI updates hidden hosts (such as the terminal's inspector while a panel has it),
    /// and one that took the view as a setting changed left the panel's terminal blank (James, 5827 [6700]).
    func keep(_ view: NSView, force: Bool = true) {
        kept = view
        Self.hosts.add(self)
        take(force: force)
    }

    private func take(force: Bool) {
        guard let kept, kept.superview !== self else { return }
        if !force, let other = kept.superview, other.window != nil { return }      // a host on screen has it
        for view in subviews { view.removeFromSuperview() }
        unzoom()
        kept.frame = bounds
        // sized by unzoom alone, not autoresized: autoresized, its own views were laid out by the window's Auto Layout in
        // this frame's points, not the zoomed bounds', and WebKit drew a page in 1/zoom of its panel, the top left two
        // thirds at 150% (1018 [10915])
        kept.autoresizingMask = []
        addSubview(kept)
    }

    /// The window's zoom (View › Zoom In, AppZoom) undone here: its bounds over its frame, 1 when it isn't zoomed.
    var zoom: CGFloat { bounds.width > 0 && frame.width > 0 ? bounds.width / frame.width : 1 }

    /// Its view 1:1 on the screen in a zoomed window: its bounds the zoom's times its frame, so a terminal's
    /// and a page's own text isn't stretched but sharp, and each zooms on its own (its font, its page zoom).
    private func unzoom() {
        let scale = superview.map { abs($0.convert(NSSize(width: 1, height: 1), to: nil).width) } ?? 1
        let size = NSSize(width: frame.width * scale, height: frame.height * scale)
        if abs(bounds.width - size.width) > 0.01 || abs(bounds.height - size.height) > 0.01 { setBoundsSize(size) }
        if let kept, kept.superview === self, kept.frame != bounds { kept.frame = bounds }
    }

    override func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        unzoom()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        unzoom()                                                                 // the zoom changed (ZoomBox)
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil { unzoom(); take(force: false); return }
        guard let kept, kept.superview === self else { return }                 // leaving: to a host still on screen
        Self.hosts.allObjects.first { $0 !== self && $0.window != nil && $0.kept === kept }?.take(force: true)
    }

    override func layout() {
        super.layout()
        if window != nil { unzoom(); take(force: false) }
    }
}

/// Holds the page's web view (WebPageModel's), so moving the page between views moves that one view.
final class PageHost: KeptViewHost {
    func show(_ web: WKWebView, force: Bool = true) { keep(web, force: force) }

    /// Rounds its two bottom corners (a panel's; 0: square), through its layer, which clips the web view
    /// drawing in WebKit's own process. Only the layer: nothing here asks for layout, and it's left alone
    /// when it's already so.
    func round(bottom radius: CGFloat) {
        if radius == 0 && !wantsLayer { return }
        if !wantsLayer { wantsLayer = true }
        guard let layer, layer.cornerRadius != radius * zoom || layer.masksToBounds != (radius > 0) else { return }
        layer.cornerRadius = radius * zoom                // its bounds are the screen's points (unzoom)
        layer.cornerCurve = .continuous
        layer.maskedCorners = [.layerMinXMinYCorner, .layerMaxXMinYCorner]      // the bottom two: an NSView's layer counts y up
        layer.masksToBounds = radius > 0
    }
}

struct DocWebView: NSViewRepresentable {
    let page: WebPageModel
    let url: URL
    /// its bottom corners' radius, in a panel
    var bottomCorners: CGFloat = 0
    /// Right-click › Add to Chat: the element, and the page it's on. Without it, only Copy.
    var addToChat: ((PagePick, URL) -> Void)? = nil

    func makeNSView(context: Context) -> PageHost {
        let host = PageHost()
        context.coordinator.made = true
        updateNSView(host, context: context)
        return host
    }

    func updateNSView(_ host: PageHost, context: Context) {
        let web = page.webView(loading: url)
        context.coordinator.page = page
        web.navigationDelegate = context.coordinator
        web.uiDelegate = context.coordinator
        web.addToChat = addToChat
        host.show(web, force: context.coordinator.made)   // made just now: it takes the page; after, only if no one on screen has it
        host.round(bottom: bottomCorners)
        context.coordinator.made = false
    }

    func makeCoordinator() -> Coordinator { Coordinator(page) }

    final class Coordinator: NSObject, WKNavigationDelegate, WKUIDelegate {
        var page: WebPageModel
        /// its host was just made (makeNSView): the next show takes the page
        var made = false
        init(_ page: WebPageModel) { self.page = page }
        func webView(_ web: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) { update(web, loading: true) }
        func webView(_ web: WKWebView, didFinish navigation: WKNavigation!) { update(web, loading: false); page.loaded(true) }
        func webView(_ web: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
            update(web, loading: false)
            page.loaded(false)
        }
        func webView(_ web: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
            update(web, loading: false)
            page.loaded(false)
        }
        /// a link meant for a new tab or window opens here, before WebKit's new window can stop the app (PageLinks)
        func webView(_ web: WKWebView, decidePolicyFor action: WKNavigationAction,
                     decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
            PageLinks.decide(action, in: web, decisionHandler)
        }
        /// and any that still asks for a window (window.open) does too
        func webView(_ web: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                     for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
            if action.targetFrame == nil { web.load(action.request) }
            return nil
        }
        private func update(_ web: WKWebView, loading: Bool) {
            page.loading = loading
            page.title = web.title ?? ""
            page.canGoBack = web.canGoBack
        }
    }
}

/// The page's web view: a right-click on anything in it offers to put that element in the reply
/// (James, 1018 [2376]), by its id where it has one, else a CSS path that finds only it.
final class PageWebView: WKWebView {
    /// what the latest right-click was on, as the page's picker script described it
    var picked: PagePick?
    var addToChat: ((PagePick, URL) -> Void)?

    override func willOpenMenu(_ menu: NSMenu, with event: NSEvent) {
        super.willOpenMenu(menu, with: event)
        guard let picked, Date().timeIntervalSince(picked.at) < 2 else { return }   // this click's, not an earlier one
        var items: [NSMenuItem] = []
        if addToChat != nil { items.append(NSMenuItem(title: "Add to Chat", action: #selector(addPicked), keyEquivalent: "")) }
        items.append(NSMenuItem(title: "Copy Element Reference", action: #selector(copyPicked), keyEquivalent: ""))
        for item in items { item.target = self }
        items.append(.separator())
        for (i, item) in items.enumerated() { menu.insertItem(item, at: i) }
    }

    override func didCloseMenu(_ menu: NSMenu, with event: NSEvent?) {
        super.didCloseMenu(menu, with: event)
        picker("unmark")
    }

    @objc private func addPicked() {
        guard let picked, let url else { return }
        addToChat?(picked, url)
        picker("flash")
    }

    @objc private func copyPicked() {
        guard let picked, let url else { return }
        Pasteboard.copy(PageRefs.adding(picked, on: url, to: "").trimmingCharacters(in: .whitespaces))
        picker("flash")
    }

    /// The outline round the picked element, in the frame it's in.
    private func picker(_ call: String) {
        evaluateJavaScript("window.__mbPick && __mbPick.\(call)()", in: picked?.frame, in: PagePicker.world,
                           completionHandler: nil)
    }
}

/// An element picked on a page: how to find it, and what it says (or the words selected in it).
struct PagePick {
    let selector: String
    let text: String
    var frame: WKFrameInfo? = nil
    var at = Date()
}

/// What the page says when you pick a page's element for the reply.
struct PageAddition {
    let thread: Int
    let pick: PagePick
    let page: URL
}

extension Notification.Name {
    static let addToReply = Notification.Name("mb.addToReply")
}

/// How picked elements read in a reply: the page once, then a line per element, each by its
/// selector (an agent finds it with document.querySelector) and its words, then yours.
enum PageRefs {
    static func line(_ pick: PagePick) -> String {
        pick.text.isEmpty ? "`\(pick.selector)`" : "`\(pick.selector)` “\(pick.text)”"
    }

    static func adding(_ pick: PagePick, on page: URL, to draft: String) -> String {
        var bare = URLComponents(url: page, resolvingAgainstBaseURL: false)
        bare?.fragment = nil
        let address = bare?.url?.absoluteString ?? page.absoluteString
        var out = draft
        while out.hasSuffix(" ") { out.removeLast() }
        if !out.isEmpty && !out.hasSuffix("\n") { out += "\n" }
        if !draft.contains(address) { out += "On \(address):\n" }
        return out + "- " + line(pick) + " "
    }
}

/// The script that notes what a right-click was on (PageWebView's menu reads it). It runs in a world
/// of its own, so the page's scripts can't see it or send it picks.
enum PagePicker {
    static let world = WKContentWorld.world(name: "messageboard")

    @MainActor static func install(in controller: WKUserContentController) -> Handler {
        let handler = Handler()
        controller.add(handler, contentWorld: world, name: "mbPick")
        controller.addUserScript(WKUserScript(source: script, injectionTime: .atDocumentEnd, forMainFrameOnly: false,
                                              in: world))
        return handler
    }

    /// Hands picks to the web view without the page's controller keeping it alive.
    @MainActor final class Handler: NSObject, WKScriptMessageHandler {
        weak var web: PageWebView?
        func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
            guard let body = message.body as? [String: Any], let selector = body["selector"] as? String else { return }
            web?.picked = PagePick(selector: selector, text: body["text"] as? String ?? "", frame: message.frameInfo)
        }
    }

    /// Picks the element under a right-click (the selected words' element, if you right-clicked a
    /// selection; a word in bold counts as its paragraph), outlines it while the menu shows, and
    /// names it by a selector that matches it alone: its id; a path from an id a few levels up
    /// (#pricing > p:nth-of-type(2)); or the shortest path that's unique on the page.
    static let script = #"""
    (() => {
      if (window.__mbPick) return;
      const styling = new Set(['B', 'I', 'EM', 'STRONG', 'SPAN', 'SMALL', 'MARK', 'U', 'S', 'SUB', 'SUP', 'ABBR', 'CITE', 'Q', 'TIME', 'FONT']);
      const one = sel => { try { return document.querySelectorAll(sel).length === 1 } catch (_) { return false } };
      const byId = n => n.id && one('#' + CSS.escape(n.id)) ? '#' + CSS.escape(n.id) : null;
      function selector(el) {
        const parts = [];
        let short = null;
        for (let n = el, depth = 0; n && n.nodeType === 1; n = n.parentElement, depth++) {
          const id = byId(n);
          if (id) { parts.unshift(id); return parts.join(' > '); }
          if (short && depth >= 4) return short;
          const tag = n.tagName.toLowerCase();
          if (n === document.body || n === document.documentElement) { parts.unshift(tag); break; }
          const same = n.parentElement ? Array.from(n.parentElement.children).filter(c => c.tagName === n.tagName) : [];
          parts.unshift(same.length > 1 ? tag + ':nth-of-type(' + (same.indexOf(n) + 1) + ')' : tag);
          if (!short && one(parts.join(' > '))) short = parts.join(' > ');
        }
        return short || parts.join(' > ');
      }
      function words(el, quote) {
        let t = quote || el.innerText || el.getAttribute('alt') || el.getAttribute('aria-label') || el.getAttribute('title')
          || (el.currentSrc || el.getAttribute('src') || '').split(/[?#]/)[0].split('/').pop() || '';
        t = t.replace(/\s+/g, ' ').trim();
        return t.length > 80 ? t.slice(0, 79).trimEnd() + '…' : t;
      }
      function pick(target) {
        let el = target && target.nodeType === 1 ? target : target && target.parentElement;
        let quote = '';
        const s = window.getSelection();
        if (el && s && !s.isCollapsed && s.rangeCount && s.getRangeAt(0).intersectsNode(el)) {
          quote = String(s);
          const c = s.getRangeAt(0).commonAncestorContainer;
          el = c.nodeType === 1 ? c : c.parentElement;
        }
        while (el && !el.id && styling.has(el.tagName) && el.parentElement && el.parentElement !== document.body) el = el.parentElement;
        return { el, quote };
      }
      let last = null, marked = null, saved = null, timer = null;
      function mark(el) {
        unmark();
        marked = el;
        saved = [el.style.outline, el.style.outlineOffset];
        el.style.outline = '2px solid ACCENT';
        el.style.outlineOffset = '2px';
      }
      function unmark() {
        if (!marked) return;
        [marked.style.outline, marked.style.outlineOffset] = saved;
        marked = null;
      }
      addEventListener('contextmenu', e => {
        const { el, quote } = pick(e.target);
        if (!el) return;
        last = el;
        mark(el);
        window.webkit.messageHandlers.mbPick.postMessage({ selector: selector(el), text: words(el, quote) });
      }, true);
      window.__mbPick = {
        selector, unmark,
        flash() { if (!last) return; mark(last); clearTimeout(timer); timer = setTimeout(unmark, 900); },
      };
    })();
    """#.replacingOccurrences(of: "ACCENT", with: accent)

    /// the system's accent colour, as the page's CSS takes it
    private static var accent: String {
        guard let c = NSColor.controlAccentColor.usingColorSpace(.sRGB) else { return "#0a84ff" }
        return String(format: "#%02x%02x%02x", Int(c.redComponent * 255), Int(c.greenComponent * 255), Int(c.blueComponent * 255))
    }
}
#endif
