import SwiftUI
import XCTest
@testable import MessageBoard

/// MB-1056: a post's sign-ins, as core names them in its text and summarizes them in Linked, become one card: its
/// headline for every mix of states, its rows' words, and only the person it's for gets the buttons. Renders of every
/// state (as the person, as someone else, and at the largest text) go to SIGNIN_RENDER_DIR
/// (TEST_RUNNER_SIGNIN_RENDER_DIR); without it, skipped.
@MainActor
final class SignInCardTests: XCTestCase {
    static let board = "https://signin-card.example"
    static let at = "2026-12-03T02:16:00Z"
    static let people = [Typed.member(1, "james", name: "James", kind: "person"), Typed.member(2, "cfo", name: "cfo"),
                         Typed.member(3, "sam", name: "Sam", kind: "person")]

    static func iso(_ d: Date) -> String { ISO8601DateFormatter().string(from: d) }
    static func go(_ n: Int) -> String { "\(board)/oauth/go/" + String(repeating: String(format: "%x", n % 16), count: 64) }

    /// A SignInSummary as core's Linked carries it.
    static func summary(_ n: Int, _ service: String, _ name: String, state: String, agent: Int? = 2, expires: Date,
                        done: Date? = nil, account: String? = nil, error: String? = nil) -> [String: Any] {
        var s: [String: Any] = ["id": "sgn_\(n)", "service": ["id": service], "serviceName": name, "person": Typed.id("mem", 1),
                                "machine": ["id": "machine_1", "name": "mac-m4"], "state": "STATE_\(state.uppercased())",
                                "expiresAt": iso(expires)]
        if let agent { s["agent"] = Typed.id("mem", agent) }
        if let done { s["doneAt"] = iso(done) }
        if let account { s["account"] = account }
        if let error { s["error"] = error }
        return s
    }

    /// A post whose text names sign-ins, by go link (or `bare`: sgn_N), with its refs as PostActivity carries them.
    static func post(_ n: Int, channel: Int = 649, by: Int = 2, _ words: String, naming: [Int], bare: Bool = false)
        -> (post: [String: Any], activity: [String: Any]) {
        var text = words
        var refs: [[String: Any]] = []
        for s in naming {
            let written = bare ? "sgn_\(s)" : go(s)
            text += text.isEmpty ? "" : " "
            let start = text.utf16.count
            text += written
            refs.append(["block": ["id": "block_\(n * 100 + 1)"], "start": start, "end": start + written.utf16.count,
                         "written": written, "object": ["signIn": ["id": "sgn_\(s)"]], "state": "STATE_OPEN"])
        }
        return (Typed.post(n, channel: channel, author: by, text: text, at: at), ["post": Typed.id("post", n), "refs": refs])
    }

    static func message(_ p: (post: [String: Any], activity: [String: Any]), _ summaries: [[String: Any]]) throws -> Message {
        let json: [String: Any] = ["post": p.post, "activity": p.activity, "linked": ["members": people, "signIns": summaries]]
        let core = try BoardV1.decode(Components.Schemas.GetPostResponse.self, from: Typed.json(json))
        let post = try XCTUnwrap(core.post)
        return try XCTUnwrap(V1Models.message(post, activity: core.activity, linked: Linked(core.linked)))
    }

    override func tearDown() { MachineNames.shared.forget() }

    func testAPostsSignInsBecomeItsRowsInTheOrderItNamesThem() throws {
        let soon = Date().addingTimeInterval(15 * 60)
        let m = try Self.message(Self.post(1001, "Two sign-ins for the finance review, read only.", naming: [2, 1, 2]),
                                 [Self.summary(1, "paypal", "PayPal", state: "waiting", expires: soon),
                                  Self.summary(2, "mercury", "Mercury", state: "done", expires: soon, done: Date(), account: "aurelio")])
        let rows = try XCTUnwrap(m.signIns)
        XCTAssertEqual(rows.map(\.id), ["sgn_2", "sgn_1"], "in the order the text names them, once each")
        XCTAssertEqual(rows[0].name, "Mercury")
        XCTAssertEqual(rows[0].person, "james")
        XCTAssertEqual(rows[0].agent, "cfo")
        XCTAssertEqual(rows[0].account, "aurelio")
        XCTAssertEqual(rows[1].state, "waiting")
        XCTAssertEqual(rows[1].link, Self.go(1), "its go link, which opens it")
        XCTAssertEqual(MachineNames.shared.name(try XCTUnwrap(rows[1].machine)), "mac-m4")
    }

    func testABareIdHasNoLinkAndAPostWithoutSummariesHasNoCard() throws {
        let m = try Self.message(Self.post(1005, by: 1, "Signed in to Google Drive as aurelio on mac-m4.", naming: [9], bare: true),
                                 [Self.summary(9, "gdrive", "Google Drive", state: "done", agent: nil, expires: Date(), done: Date(), account: "aurelio")])
        XCTAssertNil(try XCTUnwrap(m.signIns).first?.link)
        let older = try Self.message(Self.post(1006, "words", naming: [9]), [])     // a core before MB-1056: no summaries
        XCTAssertNil(older.signIns)
    }

    /// The card draws the links, so the words go without them: a bare one, one in a markdown link (its words stay), a bare sgn_N; and a
    /// task named after them is still marked where it is.
    func testTheWordsGoWithoutTheLinksTheCardDraws() throws {
        let link = Self.go(1)
        let text = "Sign in to [PayPal](\(link)) and \(Self.go(2)) please, MB-5"
        let u = text as NSString
        func ref(_ written: String, _ object: [String: Any]) -> [String: Any] {
            let r = u.range(of: written)
            return ["block": ["id": "block_100101"], "start": r.location, "end": r.location + r.length, "written": written,
                    "object": object, "state": "STATE_OPEN"]
        }
        let post = Typed.post(1001, channel: 649, author: 2, text: text, at: Self.at)
        let activity: [String: Any] = ["post": Typed.id("post", 1001),
                                       "refs": [ref(link, ["signIn": ["id": "sgn_1"]]), ref(Self.go(2), ["signIn": ["id": "sgn_2"]]),
                                                ref("MB-5", ["task": ["id": "task_5"]])]]
        let soon = Date().addingTimeInterval(600)
        let m = try Self.message((post, activity), [Self.summary(1, "paypal", "PayPal", state: "waiting", expires: soon),
                                                    Self.summary(2, "mercury", "Mercury", state: "waiting", expires: soon)])
        XCTAssertEqual(m.body, "Sign in to PayPal and please, MB-5")
        XCTAssertEqual(m.signIns?.map(\.link), [link, Self.go(2)])
        let mention = try XCTUnwrap(PostRefs.refs(for: m.body).first)
        XCTAssertEqual((m.body as NSString).substring(with: NSRange(location: mention.start, length: mention.end - mention.start)), "MB-5")
        let form = try Self.message(Self.post(1005, by: 1, "Signed in to Google Drive as aurelio on mac-m4.", naming: [9], bare: true),
                                    [Self.summary(9, "gdrive", "Google Drive", state: "done", agent: nil, expires: soon, done: Date(), account: "aurelio")])
        XCTAssertEqual(form.body, "Signed in to Google Drive as aurelio on mac-m4.")
    }

    /// A line the cut leaves as only a label ("Mercury:") goes, with its break; a line with more on it, or a label the
    /// author wrote with no link on it, stays.
    func testALineLeftAsOnlyALabelGoes() {
        func hide(_ text: String, _ links: [String]) -> String {
            let u = text as NSString
            let refs: [Components.Schemas.TextRef] = links.enumerated().map { i, l in
                let r = u.range(of: l)
                return .init(end: Int32(r.location + r.length), object: .init(signIn: .init(id: "sgn_\(i + 1)")),
                             start: Int32(r.location), written: l)
            }
            let rows = links.indices.map { SignInRow(id: "sgn_\($0 + 1)", service: "s", name: "S", state: "waiting") }
            return SignInCard.hidingNamed(text, refs: refs, block: nil, rows: rows).text
        }
        let (a, b) = (Self.go(1), Self.go(2))
        XCTAssertEqual(hide("Two sign-ins, read only:\nMercury: \(a)\n- **PayPal:** \(b)\nThanks", [a, b]),
                       "Two sign-ins, read only:\nThanks")
        XCTAssertEqual(hide("Read only.\nMercury: \(a)", [a]), "Read only.", "the last line takes the break before it")
        XCTAssertEqual(hide("Notes:\nMercury: \(a) for the review", [a]), "Notes:\nMercury: for the review",
                       "more on the line, and a label with no link on it, stay")
        XCTAssertEqual(hide("Mercury: \(a)\nPayPal: \(b)", [a, b]), "", "every line a label")
        XCTAssertEqual(hide("Read only.\nMercury: \(a)\nPayPal: \(b)", [a, b]), "Read only.", "the last two lines, whose cuts share a break")
    }

    /// cfo's post: three label lines and a task after them, which still marks its own words.
    func testThreeLabelLinesGoAndTheRefsAfterThemMove() throws {
        let links = [Self.go(1), Self.go(2), Self.go(3)]
        let text = "Three sign-ins for the review:\nMercury: \(links[0])\nGoogle Drive: \(links[1])\n- **PayPal:** \(links[2])\nThen MB-5, read only."
        let u = text as NSString
        func ref(_ w: String, _ object: Components.Schemas.ObjectRef) -> Components.Schemas.TextRef {
            let r = u.range(of: w)
            return .init(end: Int32(r.location + r.length), object: object, start: Int32(r.location), written: w)
        }
        let refs = links.enumerated().map { i, l in ref(l, .init(signIn: .init(id: "sgn_\(i + 1)"))) } + [ref("MB-5", .init(task: .init(id: "task_5")))]
        let rows = (1...3).map { SignInRow(id: "sgn_\($0)", service: "s", name: "S", state: "waiting") }
        let shown = SignInCard.hidingNamed(text, refs: refs, block: nil, rows: rows)
        XCTAssertEqual(shown.text, "Three sign-ins for the review:\nThen MB-5, read only.")
        let task = try XCTUnwrap(shown.refs?.first { $0.object?.task != nil })
        let at = NSRange(location: Int(task.start ?? 0), length: Int((task.end ?? 0) - (task.start ?? 0)))
        XCTAssertEqual((shown.text as NSString).substring(with: at), "MB-5")
        XCTAssertEqual(shown.refs?.count, 1, "the cut links' refs go")
    }

    /// The words leave the links out, but an edit starts from them as stored: saving keeps the sign-ins (go link and sgn_N).
    func testAnEditStartsFromTheStoredWordsAndKeepsTheLinks() throws {
        let soon = Date().addingTimeInterval(600)
        let m = try Self.message(Self.post(1001, "Sign in to PayPal please.", naming: [1]),
                                 [Self.summary(1, "paypal", "PayPal", state: "waiting", expires: soon)])
        XCTAssertEqual(m.body, "Sign in to PayPal please.")
        XCTAssertEqual(m.editable, "Sign in to PayPal please. \(Self.go(1))")
        let form = try Self.message(Self.post(1005, by: 1, "Signed in to Google Drive.", naming: [9], bare: true),
                                    [Self.summary(9, "gdrive", "Google Drive", state: "done", agent: nil, expires: soon, done: Date())])
        XCTAssertEqual(form.editable, "Signed in to Google Drive. sgn_9")
        // the edit saved, and core's answer read back: the link is still there, so the card is too
        let edited = m.editable.replacingOccurrences(of: "please", with: "now")
        let saved = try Self.message((Typed.post(1001, channel: 649, author: 2, text: edited, at: Self.at),
                                      Self.post(1001, "Sign in to PayPal now.", naming: [1]).activity),
                                     [Self.summary(1, "paypal", "PayPal", state: "waiting", expires: soon)])
        XCTAssertEqual(saved.signIns?.map(\.link), [Self.go(1)])
        XCTAssertEqual(saved.body, "Sign in to PayPal now.")
        let plain = try Self.message(Self.post(1006, "No sign-ins here.", naming: []), [])
        XCTAssertNil(plain.source, "a post whose words are all shown keeps only its body")
        XCTAssertEqual(plain.editable, "No sign-ins here.")
    }

    func testHeadlines() {
        let now = Date(timeIntervalSince1970: 1_764_728_160)          // 02:16 UTC
        func row(_ id: Int, _ name: String, _ state: String, agent: String? = "cfo", expires: Double = 900, account: String? = nil) -> SignInRow {
            SignInRow(id: "sgn_\(id)", service: name.lowercased(), name: name, person: "james", agent: agent, machine: nil,
                      state: state, expiresAt: now.timeIntervalSince1970 + expires, doneAt: now.timeIntervalSince1970, account: account)
        }
        let t: (Double) -> String = { _ in "02:31" }
        func head(_ rows: [SignInRow], me: String? = "james") -> String {
            let h = SignInCard.headline(rows, me: me, now: now, time: t)
            return "\(h.title) | \(h.sub)"
        }
        XCTAssertEqual(head([row(1, "PayPal", "waiting"), row(2, "Mercury", "waiting")]), "2 sign-ins wait for you | Links expire 02:31, in 15 min")
        XCTAssertEqual(head([row(1, "PayPal", "waiting"), row(2, "Mercury", "waiting")], me: "sam"), "2 sign-ins wait for @james | Links expire 02:31, in 15 min")
        XCTAssertEqual(head([row(2, "Mercury", "failed"), row(3, "Google Drive", "finishing"), row(1, "PayPal", "done")]),
                       "1 of 3 signed in | Mercury failed · Google Drive is finishing")
        XCTAssertEqual(head([row(1, "PayPal", "done", account: "aurelio")]), "PayPal is signed in | cfo can use it")
        XCTAssertEqual(head([row(2, "Mercury", "expired", expires: -60)]), "Mercury's link expired | It ran out at 02:31 · For @cfo")
        XCTAssertEqual(head([row(9, "Google Drive", "done", agent: nil)]), "Google Drive is signed in | Agents can use it")
        XCTAssertEqual(head([row(1, "PayPal", "waiting", expires: -1)]), "PayPal's link expired | It ran out at 02:31 · For @cfo",
                       "waiting past its expiry, before the post is fetched again: expired")
    }

    func testRowWords() {
        let now = Date()
        let done = SignInRow(id: "sgn_1", service: "paypal", name: "PayPal", person: "james", agent: "cfo", state: "done",
                             doneAt: 0, account: "aurelio")
        XCTAssertEqual(SignInCard.status(done, me: "james", now: now, time: { _ in "02:24" }), "as aurelio · 02:24")
        let finishing = SignInRow(id: "sgn_3", service: "gdrive", name: "Google Drive", person: "james", state: "finishing")
        XCTAssertEqual(SignInCard.status(finishing, me: "james", now: now), "Finishing in your browser…")
        XCTAssertEqual(SignInCard.status(finishing, me: "sam", now: now), "Finishing in @james's browser…")
        let failed = SignInRow(id: "sgn_2", service: "mercury", name: "Mercury", person: "james", state: "failed",
                               error: "You cancelled on Mercury's page.")
        XCTAssertEqual(SignInCard.status(failed, me: "james", now: now), "You cancelled on Mercury's page.")
        XCTAssertEqual(SignInCard.status(failed, me: "sam", now: now), "@james cancelled on Mercury's page.", "core words it for its person")
        XCTAssertEqual(SignInCard.askWords(SignInRow(id: "sgn_2", service: "mercury", name: "Mercury", person: "james", agent: "cfo", state: "failed")),
                       "@cfo Mercury's sign-in didn't work. Please send a new one.", "a failed go link can't be used again")
        let expired = SignInRow(id: "sgn_2", service: "mercury", name: "Mercury", person: "james", agent: "cfo", state: "expired")
        XCTAssertEqual(SignInCard.askWords(expired), "@cfo Mercury's sign-in link expired. Please send a new one.")
        XCTAssertNil(SignInCard.askWords(finishing), "a form's sign-in has no agent to ask")
    }

    // MARK: renders

    /// Every state on two screens: cfo's waiting and mixed posts, then a confirmed, an expired and a form's.
    private func model(me: Int, showing: [Int], channel: Int = 649) throws -> AppModel {
        let now = Date()
        let soon = now.addingTimeInterval(15 * 60), done = now.addingTimeInterval(-8 * 60)
        let summaries = [
            Self.summary(1, "paypal", "PayPal", state: "waiting", expires: soon),
            Self.summary(2, "mercury", "Mercury", state: "waiting", expires: soon),
            Self.summary(3, "mercury", "Mercury", state: "failed", expires: soon, error: "You cancelled on Mercury's page."),
            Self.summary(4, "gdrive", "Google Drive", state: "finishing", expires: soon),
            Self.summary(5, "paypal", "PayPal", state: "done", expires: soon, done: done, account: "aurelio"),
            Self.summary(6, "paypal", "PayPal", state: "done", expires: soon, done: done, account: "aurelio"),
            Self.summary(7, "mercury", "Mercury", state: "expired", expires: now.addingTimeInterval(-60)),
            Self.summary(9, "gdrive", "Google Drive", state: "done", agent: nil, expires: soon, done: done, account: "aurelio"),
        ]
        let posts = [Self.post(1001, "Two sign-ins for the finance review, read only.", naming: [1, 2]),
                     Self.post(1002, "Three sign-ins for the finance review, read only.", naming: [3, 4, 5]),
                     Self.post(1003, "Sign in to PayPal so I can read balances for the finance review.", naming: [6]),
                     Self.post(1004, "Sign in to Mercury so I can read the account for the review.", naming: [7]),
                     Self.post(1005, by: 1, "Signed in to Google Drive as aurelio on mac-m4.", naming: [9], bare: true)]
            .filter { p in showing.contains { "post_\($0)" == p.post["id"] as? String } }
        let linked: [String: Any] = ["members": Self.people, "channels": [Typed.channelSummary(channel, name: "Finance")], "signIns": summaries]
        let out: [String: Any] = ["channel": Typed.channel(channel, name: "Finance", posts: posts.count),
                                  "posts": posts.map(\.post), "activity": posts.map(\.activity), "linked": linked]
        let api = API(baseURL: URL(string: Self.board)!, token: "mb_test")
        let model = AppModel(api: api)
        let handle = me == 1 ? "james" : "sam"
        let meJSON = #"{"me": {"id": "mem_\#(me)", "handle": "\#(handle)", "name": "\#(handle.capitalized)", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "slug": "aurelio", "name": "Aurelio", "role": "ROLE_OWNER"}]}}"#
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Data(meJSON.utf8)) }
            if method == "GET", path.contains("/channels/ch_\(channel)") { return (200, Typed.json(out)) }
            if method == "GET", path.contains("/posts") { return (200, Typed.json(["posts": posts.map(\.post), "activity": posts.map(\.activity), "linked": linked])) }
            if method == "POST" || method == "PATCH" { return (200, Data("{}".utf8)) }
            return (200, Data("{}".utf8))
        })
        model.members = try [(1, "james", "James", "person"), (2, "cfo", "cfo", "agent"), (3, "sam", "Sam", "person")].map { p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": p.0, "handle": p.1, "name": p.2, "kind": p.3]))
        }
        model.me = model.members.first { $0.id == me }
        Directory.shared.learn(members: model.members)
        model.channelCache[channel] = V1Models.detail(try BoardV1.decode(Components.Schemas.GetChannelResponse.self, from: Typed.json(out)))
        model.channels = [Channel(id: channel, kind: "channel", title: "Finance", createdAt: 1, lastPostAt: 1, unread: 0, joined: true)]
        return model
    }

    private func tiles() throws -> TouchTiles {
        let kept = try XCTUnwrap(UserDefaults(suiteName: "signin-render"))
        kept.removePersistentDomain(forName: "signin-render")
        return TouchTiles(defaults: kept, key: "tiles")
    }

    private func shoot(_ name: String, in dir: URL, wait: Double = 2.5, _ screen: @escaping () throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: try screen())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(wait))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderSignInCards() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SIGNIN_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SIGNIN_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        func screen(_ me: Int, _ posts: [Int], largest: Bool = false) throws -> AnyView {
            let model = try self.model(me: me, showing: posts)
            return AnyView(NavigationStack { ChannelView(channelId: 649) }.environment(model).environment(try self.tiles())
                .lookScheme().dynamicTypeSize(largest ? .accessibility5 : .large))
        }
        let shots: [(String, [Int])] = [("1-waiting", [1001]), ("2-finishing-failed", [1002]), ("3-confirmed-5-expired-form", [1003, 1004, 1005])]
        for (who, me) in [("james", 1), ("other", 3)] {
            for (name, posts) in shots {
                try await shoot("\(who)-\(name)", in: dir) { try screen(me, posts) }
            }
        }
        for (n, post) in [1001, 1002, 1003, 1004, 1005].enumerated() {      // Dynamic Type at its largest, a post each
            try await shoot("james-largest-\(n + 1)", in: dir) { try screen(1, [post], largest: true) }
        }
    }
}
