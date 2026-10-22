import AppKit
import Network
import SwiftUI

// A reply box's credential form and its sign-in outlive the page it opens (James, thread 17421 [18748]: `/github add`'s
// form closed as GitHub's page opened beside the thread, and the code to type there went with it; EXT-64). Against a core
// of its own over HTTP, where the form's calls go (VaultWrite): the GitHub extension on mac-m4, whose form signs in. In a
// window of its own, one thread's panel: `/github add ` opens the form, "work" and Return start the sign-in, and once core
// has GitHub's link its page opens in a panel beside the thread. The form must still be there, its label as typed and the
// sign-in's code field, and core still asked about the one sign-in; Return in the code sends it, and once the value's
// stored the page's panel closes and the form with it. Esc closes a form, and the next one starts empty.
// `KEYS_SMOKE_ONLY=signinkeep` runs just these; with KEYS_SMOKE_SHOTS set, the window before and after the page opens goes
// there as mac-signin-before and mac-signin-after, by day and by night.

/// Core for the sign-in checks, over HTTP on a port of its own: you, thread 120 with one post, and GitHub's sign-in sgn_7,
/// starting, then with GitHub's link and code, storing once a code's sent, then done. Anything else is a 404. Each request
/// is noted as "METHOD /path", and each code as it was sent.
final class SignInCore: @unchecked Sendable {
    static let link = "https://github.com/login/device"
    static let prompt = "Enter WDJB-MJHT at \(link), signed in as the GitHub account to add, then paste WDJB-MJHT here"
    private let listener: NWListener
    private let lock = NSLock()
    private var seen: [String] = []
    private var sent: [String] = []

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var requests: [String] { lock.withLock { seen } }
    var codes: [String] { lock.withLock { sent } }
    func hits(_ request: String) -> Int { requests.filter { $0 == request }.count }

    private init() throws { listener = try NWListener(using: .tcp, on: .any) }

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

    private static let post: [String: Any] = [
        "id": "post_1200", "thread": "thr_120", "channel": "ch_3", "created_at": "2026-10-23T20:40:00Z",
        "author": ["id": "mem_9", "handle": "james", "name": "James Briggs", "kind": "human"],
        "text": "Sharing TUIs between my machines: I'll sign in to GitHub with /github add.",
    ]

    private func answer(_ method: String, _ path: String, _ body: [String: Any]?) -> (Int, Any?) {
        lock.withLock {
            seen.append("\(method) \(path)")
            let ws = "/v1/workspaces/ws_1"
            switch (method, path) {
            case ("GET", "/v1/me"):
                return (200, ["id": "mem_9", "handle": "james", "name": "James", "kind": "human",
                              "workspaces": [["id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "owner"]]])
            case ("POST", "\(ws)/extensions/github/sign-in"):
                return (200, ["id": "sgn_7", "state": "starting"])
            case ("GET", "\(ws)/sign-ins/sgn_7"):
                if sent.isEmpty { return (200, ["id": "sgn_7", "state": "code", "url": Self.link, "prompt": Self.prompt]) }
                return (200, ["id": "sgn_7", "state": "done", "item": "github.work", "version": 1])
            case ("POST", "\(ws)/sign-ins/sgn_7/code"):
                sent.append(body?["code"] as? String ?? "")
                return (200, ["id": "sgn_7", "state": "storing"])
            case ("GET", "\(ws)/threads/thr_120/posts"):
                return (200, ["items": [Self.post]])
            case ("GET", "\(ws)/threads/thr_120"):
                return (200, ["id": "thr_120", "channel": "ch_3", "title": "pointman-tuis", "created_at": "2026-10-23T20:40:00Z",
                              "replies": 0, "posts": [Self.post]])
            case ("GET", _) where path.hasSuffix("/follows"):
                return (200, [Any]())
            case ("POST", _) where path.hasSuffix("/read"):
                return (204, nil)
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
            + "fields [\(shown.joined(separator: ", "))], sign-ins started \(core.hits("POST /v1/workspaces/ws_1/extensions/github/sign-in")), "
            + "asked \(core.hits("GET /v1/workspaces/ws_1/sign-ins/sgn_7")) times, codes \(core.codes), notice \(model.notice ?? "none")"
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
    let askedThen = core.hits("GET /v1/workspaces/ws_1/sign-ins/sgn_7")
    await settle(2.5)
    let carriesOn = core.hits("GET /v1/workspaces/ws_1/sign-ins/sgn_7") > askedThen
    check("Sign in's page opens in a panel beside the thread, and the form stays: its label, the code field, one sign-in still followed",
          pages().count == 1 && pages().first?.content?.url == SignInCore.link
            && nav.panels.tree.panel(threadPanel)?.content == .thread(120) && label() != nil && codeField() != nil
            && core.hits("POST /v1/workspaces/ws_1/extensions/github/sign-in") == 1 && carriesOn, state())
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
          core.codes == ["WDJB-MJHT"] && pages().isEmpty && hidden().isEmpty && nav.panels.count == 1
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
}
