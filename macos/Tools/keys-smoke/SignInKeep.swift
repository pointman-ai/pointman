import AppKit
import Network
import SwiftUI

extension NWParameters {
    /// TCP on 127.0.0.1 only: a listener on `.any` is on every interface, and macOS asks James whether this ad hoc
    /// build may "find devices on local networks" (MB-788). Loopback needs no permission.
    static var loopbackTCP: NWParameters {
        let parameters = NWParameters.tcp
        parameters.requiredLocalEndpoint = NWEndpoint.hostPort(host: "127.0.0.1", port: .any)
        return parameters
    }
}

// A reply box's credential form and its sign-in outlive the page it opens (James, thread 17421 [18748]: `/github add`'s
// form closed as GitHub's page opened beside the thread, and the code to type there went with it; EXT-64). Against a core
// of its own over HTTP, where the form's calls go (VaultWrite): the GitHub extension on mac-m4, whose form signs in. In a
// window of its own, one thread's panel: `/github add ` opens the form, "work" and Return start the sign-in, and once core
// has GitHub's link its page opens in a panel beside the thread. The form must still be there, its label as typed and the
// sign-in's code field, and core still asked about the one sign-in; Return in the code sends it, and once the value's
// stored the page's panel closes and the form with it. Esc closes a form, and the next one starts empty.
// A side thread's reply box has a form of its own (James, [19051]; EXT-68): opened there, the thread's box stays empty; both
// can be open at once, and each keeps its own across the page opening. A sign-in that waits (EXT-69) shows the code for the
// page, selectable, with no field to send anything back, and finishes by itself once the page says yes.
// `KEYS_SMOKE_ONLY=signinkeep` runs just these; with KEYS_SMOKE_SHOTS set, the window before and after the page opens goes
// there as mac-signin-before and mac-signin-after, a side thread's form and its thread's as mac-signin-side, and a sign-in
// waiting as mac-signin-waiting, by day and by night.

/// Core for the sign-in checks, over HTTP on a port of its own: you, thread 120 with one post, and GitHub's sign-ins, sgn_7
/// on: each starting, then with GitHub's link and code, storing once a code's sent, then done. One started with `waits` set
/// is waiting instead, the code to enter on the page with it (EXT-69), until `approve` (GitHub says yes): then done. Anything
/// else is a 404. Each request is noted as "METHOD /path", and each code as it was sent, by sign-in.
final class SignInCore: @unchecked Sendable {
    static let link = "https://github.com/login/device"
    static let prompt = "Enter WDJB-MJHT at \(link), signed in as the GitHub account to add, then paste WDJB-MJHT here"
    private let listener: NWListener
    private let lock = NSLock()
    private var seen: [String] = []
    private var sent: [String: [String]] = [:]
    private var started = 0
    private var approved: Set<String> = []
    /// the next sign-in waits for the page rather than for a code back
    var waits: Bool {
        get { lock.withLock { nextWaits } }
        set { lock.withLock { nextWaits = newValue } }
    }
    private var nextWaits = false
    private var waiting: Set<String> = []

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var requests: [String] { lock.withLock { seen } }
    /// the codes sent back, for sgn_7 unless told
    func codes(_ id: String = "sgn_7") -> [String] { lock.withLock { sent[id] ?? [] } }
    func hits(_ request: String) -> Int { requests.filter { $0 == request }.count }
    /// GitHub says yes to a waiting sign-in: its next state is done
    func approve(_ id: String) { _ = lock.withLock { approved.insert(id) } }

    private init() throws { listener = try NWListener(using: .loopbackTCP) }

    static func start() async -> SignInCore? {
        guard let core = try? SignInCore() else { return nil }
        core.listener.newConnectionHandler = { [core] c in
            c.start(queue: .global())
            core.read(c, Data())
        }
        let ready = AsyncStream<Bool> { go in
            core.listener.stateUpdateHandler = { state in
                switch state {
                case .ready: go.yield(true); go.finish()
                case .failed, .waiting, .cancelled: go.yield(false); go.finish()
                default: break
                }
            }
        }
        core.listener.start(queue: .global())
        for await ok in ready { return ok ? core : nil }
        return nil
    }

    func stop() { listener.cancel() }

    private func read(_ c: NWConnection, _ got: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { [self] data, _, finished, error in
            let all = got + (data ?? Data())
            guard let head = all.range(of: Data("\r\n\r\n".utf8)) else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let lines = String(decoding: all[..<head.lowerBound], as: UTF8.self).split(separator: "\r\n")
            let length = lines.first { $0.lowercased().hasPrefix("content-length:") }
                .flatMap { Int($0.dropFirst("content-length:".count).trimmingCharacters(in: .whitespaces)) } ?? 0
            let body = all[head.upperBound...]
            guard body.count >= length else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let first = (lines.first ?? "").split(separator: " ")
            let method = first.first.map(String.init) ?? "", target = first.dropFirst().first.map(String.init) ?? ""
            let path = String(target.split(separator: "?").first ?? "")
            let (status, json) = answer(method, path, (try? JSONSerialization.jsonObject(with: Data(body.prefix(length)))) as? [String: Any])
            let out = json.flatMap { try? JSONSerialization.data(withJSONObject: $0) } ?? Data()
            var reply = Data(("HTTP/1.1 \(status) \(status < 300 ? "OK" : "Not Found")\r\nContent-Type: application/json\r\n"
                              + "Content-Length: \(out.count)\r\nConnection: close\r\n\r\n").utf8)
            reply.append(out)
            c.send(content: reply, completion: .contentProcessed { _ in c.cancel() })
        }
    }

    /// thread 120's one post, as the typed calls answer it (TYPES-11), with what it links
    private static let post = TypedJSON.post(1200, thread: 120, by: 9,
                                             "Sharing TUIs between my machines: I'll sign in to GitHub with /github add.",
                                             at: "2026-10-23T20:40:00Z")
    private static let linked: [String: Any] = ["members": [TypedJSON.james],
                                                "threads": [TypedJSON.threadSummary(120, title: "pointman-tuis")]]

    private func answer(_ method: String, _ path: String, _ body: [String: Any]?) -> (Int, Any?) {
        lock.withLock {
            seen.append("\(method) \(path)")
            let ws = TypedJSON.v1("/workspaces/ws_1")
            switch (method, path) {
            case ("GET", TypedJSON.v1("/me")):
                return (200, TypedJSON.me)
            case ("POST", "\(ws)/signIns"):                              // CreateSignIn, a form's on its machine
                let id = "sgn_\(7 + started)"
                started += 1
                if nextWaits { waiting.insert(id) }
                let label = body?["label"] as? String ?? "work"
                return (201, ["signIn": ["id": id, "state": "STATE_STARTING", "secret": ["name": "github.\(label)"]]])
            case ("GET", _) where path.hasPrefix("\(ws)/signIns/sgn_"):
                let id = String(path.split(separator: "/").last ?? "")
                func signIn(_ fields: [String: Any]) -> (Int, Any?) {
                    (200, ["signIn": fields.merging(["id": id]) { $1 }])
                }
                if waiting.contains(id) {
                    if approved.contains(id) { return signIn(["state": "STATE_DONE", "secret": ["name": "github.work"], "version": 1]) }
                    return signIn(["state": "STATE_WAITING", "url": Self.link, "code": "WDJB-MJHT", "waits": true,
                                   "prompt": "Enter WDJB-MJHT at \(Self.link), signed in as the GitHub account to add."])
                }
                if sent[id] == nil { return signIn(["state": "STATE_CODE", "url": Self.link, "prompt": Self.prompt]) }
                return signIn(["state": "STATE_DONE", "secret": ["name": "github.work"], "version": 1])
            case ("POST", _) where path.hasPrefix("\(ws)/signIns/sgn_") && path.hasSuffix(":answer"):
                let id = String((path.split(separator: "/").last ?? "").dropLast(":answer".count))
                sent[id, default: []].append(body?["code"] as? String ?? "")
                return (200, ["signIn": ["id": id, "state": "STATE_STORING"]])
            case ("GET", "\(ws)/posts"):                                  // ListPosts in thread 120 (its query cut off)
                return (200, ["posts": [Self.post], "linked": Self.linked])
            case ("GET", "\(ws)/threads/thr_120"):
                return (200, ["thread": ["id": "thr_\(120)", "channel": TypedJSON.id("ch", 3), "title": "pointman-tuis",
                                         "createdAt": "2026-10-23T20:40:00Z"],
                              "posts": [Self.post], "linked": Self.linked])
            case ("GET", _) where path.hasSuffix("/follows"):
                return (200, [String: Any]())
            case ("PATCH", _) where path.hasSuffix("/readState"):
                return (200, [String: Any]())
            default:
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
        }
    }
}

/// A window of its own, its own model (on SignInCore) and navigator: the panels as the app's window has them, its links
/// opening as the app's do (a web link in a page panel beside the thread, never the browser).
@MainActor func signInKeepChecks(model main: AppModel) async {
    guard let core = await SignInCore.start() else { stop("the sign-in's stand-in core didn't start") }
    let api = API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "keys-smoke-signin")
    let model = AppModel(api: api)
    model.me = main.me
    model.members = main.members
    model.channels = main.channels
    model.nodes = [NodeInfo(node: "nod_4", machine: "mac-m4", via: "stream", online: true, extensions: [
        NodeExtension(id: "github", credentials: [CredentialForm(
            id: "account", title: "GitHub account",
            help: "Sign in, or paste a token: `gh auth token` on a machine signed in as the account, or a fine-grained token from github.com/settings/tokens.",
            item: "github.{label}", value: "(gh[pousr]_[A-Za-z0-9]{36,251}|github_pat_[A-Za-z0-9_]{22,255})",
            placeholder: "github_pat_…", needed: 0, signIn: true)]),
    ])]
    model.extensions = (try? BoardV1.decode(Components.Schemas.ListExtensionsResponse.self,
                                            from: Data(#"{"extensions": [{"id": "github", "name": "GitHub", "version": "0.7.0"}]}"#.utf8)))
        .map(BoardV1.Extension.listed)
    let now = Date().timeIntervalSince1970
    let james = member(9, "james", "James Briggs", kind: "human")
    let thread = decode(ForumThread.self, ["id": 120, "channel_id": 3, "title": "pointman-tuis", "author": james,
                                           "created_at": now - 3_600, "kind": "thread", "last_post_at": now - 600, "reply_count": 0,
                                           "unread": 0, "mentions": 0, "preview": "", "attachments": [], "attachment_count": 0])
    let post = decode(Message.self, ["id": 1200, "channel_id": 3, "thread_id": 120, "author": james,
                                     "body": "Sharing TUIs between my machines: I'll sign in to GitHub with /github add.",
                                     "kind": "message", "meta": [:], "created_at": now - 600, "deleted": false, "reply_count": 0,
                                     "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []])
    model.threadCache[120] = ThreadDetail(thread: thread, posts: [post])
    _ = try? await model.workspaceID(BoardV1(api))

    let nav = Navigator()
    nav.sidebar = .channel(3)
    while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
    nav.show(thread: 120)
    let rect = NSRect(x: -9000, y: 200, width: 1200, height: 820)
    let window = SmokeWindow(contentRect: rect, styleMask: [.titled, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
    window.identifier = NSUserInterfaceItemIdentifier("signin-smoke")    // not "main": PanelKeys leaves its keys alone
    window.isReleasedWhenClosed = false
    window.contentView = NSHostingView(rootView: PanelsView().paneBackdrop(.sky)
        .environment(\.openURL, OpenURLAction { url in nav.handle(url, links: .pane) ? .handled : .discarded })
        .environment(model).environment(nav).lookScheme())
    window.setFrame(rect, display: true)
    window.orderFrontRegardless()
    window.makeKey()
    await settle(2.0)
    defer {
        window.orderOut(nil)
        core.stop()
    }

    @MainActor func until(_ seconds: Double, _ done: () -> Bool) async {
        for _ in 0..<Int(seconds * 4) where !done() { await settle(0.25) }
    }
    @MainActor func typeText(_ text: String) async {
        for c in text {
            let key = c == " " ? "space" : c.isUppercase ? "shift+\(c.lowercased())" : String(c)
            await press(key, window: window, gap: 0.05)
        }
    }
    @MainActor func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
    /// the text fields on screen: the form's label, its value and the sign-in's code are the only hidden ones (SecureField)
    @MainActor func fields() -> [NSTextField] { window.contentView.map(all)?.compactMap { $0 as? NSTextField }.filter { $0.isEditable } ?? [] }
    @MainActor func hidden() -> [NSTextField] { fields().filter { $0 is NSSecureTextField } }
    @MainActor func label() -> NSTextField? { fields().first { !($0 is NSSecureTextField) && $0.stringValue == "work" } }
    /// the sign-in's code: the hidden field above the value's ("Or paste one")
    @MainActor func codeField() -> NSTextField? {
        let shown = hidden()
        guard shown.count == 2 else { return nil }
        return shown.max { $0.convert($0.bounds, to: nil).midY < $1.convert($1.bounds, to: nil).midY }
    }
    @MainActor func pages() -> [Panel] { nav.panels.tree.leaves.filter { $0.content?.kind == .page } }
    @MainActor func replyBox() -> NSTextView? { textView(window).flatMap { $0.isFieldEditor ? $0 : nil } }
    @MainActor func state() -> String {
        let shown = fields().map { "\($0 is NSSecureTextField ? "hidden" : "text") \"\($0 is NSSecureTextField ? String(repeating: "•", count: $0.stringValue.count) : $0.stringValue)\"" }
        return "panels \(nav.panels.tree.leaves.map { $0.content?.kind.rawValue ?? "empty" }), pages \(pages().map { $0.content?.url ?? "-" }), "
            + "fields [\(shown.joined(separator: ", "))], sign-ins started \(core.hits("POST \(TypedJSON.path("/signIns"))")), "
            + "asked \(core.hits("GET \(TypedJSON.path("/signIns/sgn_7"))")) times, codes \(core.codes()), notice \(model.notice ?? "none")"
    }
    let threadPanel = nav.panels.focused

    // `/github add ` in the thread's reply box: GitHub's form opens in place over it, its label taking the typing
    nav.replyFocus = true
    await until(3) { replyBox() != nil }
    await typeText("/github add ")
    await until(3) { hidden().count == 1 }
    await settle(0.6)
    await typeText("work")
    await settle(0.4)
    check("`/github add ` in a thread's reply box opens GitHub's form there, and its label takes \"work\"",
          hidden().count == 1 && label() != nil && pages().isEmpty, state())
    await shots("signin-before", window)

    // Return in the label signs in: once core has GitHub's link, its page opens in a panel beside the thread, and the form
    // stays in the thread's reply box, its label as typed and the code field, the sign-in carrying on (the one started)
    await press("enter", window: window)
    await until(8) { !pages().isEmpty }
    await settle(1.5)
    let askedThen = core.hits("GET \(TypedJSON.path("/signIns/sgn_7"))")
    await settle(2.5)
    let carriesOn = core.hits("GET \(TypedJSON.path("/signIns/sgn_7"))") > askedThen
    check("Sign in's page opens in a panel beside the thread, and the form stays: its label, the code field, one sign-in still followed",
          pages().count == 1 && pages().first?.content?.url == SignInCore.link
            && nav.panels.tree.panel(threadPanel)?.content == .thread(120) && label() != nil && codeField() != nil
            && core.hits("POST \(TypedJSON.path("/signIns"))") == 1 && carriesOn, state())
    await shots("signin-after", window)

    // Return in the code sends it, once; once the value's stored, the page's panel closes and the form with it
    if let field = codeField() {
        window.makeFirstResponder(field)
        await settle(0.4)
        await typeText("WDJB-MJHT")
        await press("enter", window: window)
        await until(8) { pages().isEmpty && hidden().isEmpty }
        await settle(0.6)
    }
    check("Return in the code sends it once; once it's in the vault the page's panel closes, and the form",
          core.codes() == ["WDJB-MJHT"] && pages().isEmpty && hidden().isEmpty && nav.panels.count == 1
            && model.notice?.hasPrefix("Signed in: github.work v1") == true, state())

    // Esc closes a form; the next one starts afresh, nothing typed in the last one kept
    nav.panels.focus(threadPanel)
    nav.replyFocus = true
    await until(3) { replyBox() != nil }
    await typeText("/github add ")
    await until(3) { hidden().count == 1 }
    await settle(0.6)
    await typeText("work")
    await press("escape", window: window, gap: 0.6)
    let closed = hidden().isEmpty
    nav.replyFocus = true
    await until(3) { replyBox() != nil }
    await typeText("/github add ")
    await until(3) { hidden().count == 1 }
    await settle(0.6)
    check("Esc closes the form, and the next one starts empty", closed && hidden().count == 1 && label() == nil, state())
    await press("escape", window: window, gap: 0.6)

    // the rest in a function of its own: fewer awaits in one body for the compiler to copy (1018 [11376])
    @MainActor func sideAndWaiting() async {
        let start = "POST \(TypedJSON.path("/signIns"))"
        @MainActor func mid(_ v: NSView) -> CGPoint { let r = v.convert(v.bounds, to: nil); return CGPoint(x: r.midX, y: r.midY) }
        @MainActor func labelField(_ typed: String) -> NSTextField? {
            fields().first { !($0 is NSSecureTextField) && $0.stringValue == typed }
        }
        /// the hidden fields of the form whose label is `typed`: the code (if it's asked) over the value
        @MainActor func secure(of typed: String) -> [NSTextField] {
            var up = labelField(typed)?.superview
            while let v = up {
                let found = all(v).compactMap { $0 as? NSSecureTextField }.filter { $0.isEditable }
                if !found.isEmpty { return found.sorted { mid($0).y > mid($1).y } }
                up = v.superview
            }
            return []
        }

        // a side thread's reply box has its own form (EXT-68): the side thread on the thread's post, inside its panel
        let ref = SideRef(thread: 120, root: 1200)
        nav.panels.focus(threadPanel)
        nav.panels.openSide(ref)                        // this window's panels (SideThreads.open would tell the main window's too)
        await until(4) { nav.panels.focusedSide == ref }
        await settle(1.5)
        let boxes = fields().filter { !($0 is NSSecureTextField) }.sorted { mid($0).x < mid($1).x }
        let threadEdge = boxes.first.map { $0.convert($0.bounds, to: nil).maxX } ?? 0
        if boxes.count == 2, let sideBox = boxes.last { window.makeFirstResponder(sideBox) }
        await settle(0.4)
        await typeText("/github add ")
        await until(3) { !hidden().isEmpty }
        await settle(0.6)
        await typeText("work")
        await settle(0.4)
        check("a form opened in a side thread's reply box is that box's: the thread's box beside it stays empty",
              boxes.count == 2 && hidden().count == 1 && hidden().allSatisfy { mid($0).x > threadEdge } && labelField("work") != nil,
              "reply boxes \(boxes.count), " + state())

        // the thread's box opens its own; Return in the side thread's label signs in, and both forms stay as the page opens
        if let box = fields().filter({ !($0 is NSSecureTextField) && mid($0).x < threadEdge }).min(by: { mid($0).y < mid($1).y }) {
            window.makeFirstResponder(box)
        }
        await settle(0.4)
        await typeText("/github add ")
        await until(3) { hidden().count == 2 }
        await settle(0.6)
        await typeText("home")
        await settle(0.4)
        if let work = labelField("work") { window.makeFirstResponder(work) }
        await settle(0.4)
        await press("enter", window: window)
        await until(8) { !pages().isEmpty }
        await settle(1.5)
        check("both open at once, each keeps its own as the side thread's sign-in opens its page: its code field, the thread's form as it was",
              pages().count == 1 && secure(of: "work").count == 2 && secure(of: "home").count == 1 && core.hits(start) == 2,
              "side's hidden \(secure(of: "work").count), thread's \(secure(of: "home").count), " + state())
        await shots("signin-side", window)

        // the side thread's code sent: its page and form close, and the thread's form stays
        if let code = secure(of: "work").first, secure(of: "work").count == 2 {
            window.makeFirstResponder(code)
            await settle(0.4)
            await typeText("WDJB-MJHT")
            await press("enter", window: window)
            await until(8) { pages().isEmpty && labelField("work") == nil }
            await settle(0.6)
        }
        check("Return in the side thread's code sends it; once it's in, its page and form close, and the thread's form stays",
              core.codes("sgn_8") == ["WDJB-MJHT"] && pages().isEmpty && labelField("work") == nil && secure(of: "home").count == 1,
              state())
        if let home = labelField("home") { window.makeFirstResponder(home) }
        await settle(0.3)
        await press("escape", window: window, gap: 0.6)
        nav.panels.closeSide(threadPanel)
        nav.panels.focus(threadPanel)
        await settle(1.0)

        // a sign-in that waits (EXT-69): the code for the page, selectable, nothing to send back, and it finishes by itself
        core.waits = true
        nav.replyFocus = true
        await until(3) { replyBox() != nil }
        await typeText("/github add ")
        await until(3) { hidden().count == 1 }
        await settle(0.6)
        await typeText("work")
        await press("enter", window: window)
        await until(8) { !pages().isEmpty }
        await settle(1.5)
        let shown = selectableTexts(window.contentView!).contains { $0.stringValue == "WDJB-MJHT" }
        check("a sign-in that waits shows the code for its page, selectable, and asks for nothing back",
              pages().count == 1 && shown && hidden().count == 1 && labelField("work") != nil, "code shown \(shown), " + state())
        await shots("signin-waiting", window)
        core.approve("sgn_9")
        await until(8) { pages().isEmpty && hidden().isEmpty }
        await settle(0.6)
        check("…and once the page says yes it finishes by itself: its page's panel closes, and the form, nothing sent back",
              pages().isEmpty && hidden().isEmpty && core.codes("sgn_9").isEmpty && core.hits(start) == 3
                && model.notice?.hasPrefix("Signed in: github.work") == true, state())
    }
    await sideAndWaiting()
}
