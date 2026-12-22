import HTTPTypes
import OpenAPIRuntime
import SafariServices
import SwiftUI
import XCTest
@testable import MessageBoard

/// MB-1190: a command leaves one card where it was typed, from the moment it's sent, edited in place until it ends. A
/// form verb (`/gdrive add aurelio`) asks core for its card before the form opens, and the form passes that card on as
/// it starts the sign-in or stores the key; Cancel on the form or the card cancels it. The card's row for every state
/// of the spec's table, as whoever ran it and as anyone else. Renders of each state (light, dark, the largest text, and
/// the open Duo) go to COMMAND_RENDER_DIR (TEST_RUNNER_COMMAND_RENDER_DIR); without it, skipped.
@MainActor
final class CommandCardTests: XCTestCase {
    static let board = "https://command-card.example"
    static let people = [Typed.member(1, "james", name: "James", kind: "person"), Typed.member(3, "sam", name: "Sam", kind: "person"),
                         Typed.member(4, "mac-m4", name: "mac-m4")]

    /// An ExtensionAnswer block, as core writes a form verb's card.
    static func answer(state: String, cancelled: Bool? = nil, expired: Bool? = nil, signIn: Int? = nil, error: String? = nil,
                       form: String? = "account", label: String? = "aurelio", ext: String = "gdrive", name: String = "Google Drive",
                       job: Int? = nil) -> [String: Any] {
        var a: [String: Any] = ["extension": ["id": ext], "name": name, "command": "add",
                                "machine": ["id": "machine_1", "name": "mac-m4"], "askedBy": Typed.id("mem", 1),
                                "state": "STATE_\(state.uppercased())", "text": "/\(ext) add\(label.map { " \($0)" } ?? "")"]
        if let form { a["form"] = form }
        if let label { a["label"] = label }
        if let cancelled { a["cancelled"] = cancelled }
        if let expired { a["expired"] = expired }
        if let signIn { a["signIn"] = Typed.id("sgn", signIn) }
        if let error { a["error"] = error }
        if let job { a["job"] = Typed.id("job", job) }
        return ["extensionAnswer": a]
    }

    /// The card's post: the spec's sentence, then its answer (cardcore: exactly those two blocks).
    static func card(_ n: Int, _ words: String, _ answer: [String: Any], thread: Int? = nil) -> [String: Any] {
        Typed.post(n, channel: 649, author: 4, text: words, blocks: [answer], at: "2026-12-22T06:30:00Z",
                   extra: thread.map { ["inThread": Typed.id("post", $0)] } ?? [:])
    }

    static func signInSummary(_ n: Int, state: String, account: String? = nil) -> [String: Any] {
        var s: [String: Any] = ["id": "sgn_\(n)", "service": ["id": "gdrive"], "serviceName": "Google Drive", "person": Typed.id("mem", 1),
                                "machine": ["id": "machine_1", "name": "mac-m4"], "state": "STATE_\(state.uppercased())",
                                "expiresAt": "2026-12-22T07:00:00Z"]
        if let account { s["account"] = account }
        return s
    }

    static func message(_ post: [String: Any], signIns: [[String: Any]] = []) throws -> Message {
        let json: [String: Any] = ["post": post, "linked": ["members": people, "signIns": signIns]]
        let core = try BoardV1.decode(Components.Schemas.GetPostResponse.self, from: Typed.json(json))
        return try XCTUnwrap(V1Models.message(try XCTUnwrap(core.post), activity: core.activity, linked: Linked(core.linked)))
    }

    static func row(_ answer: [String: Any], me: String? = "james", signIns: [[String: Any]] = []) throws -> CommandCard.Row {
        let m = try message(card(77, "Adding aurelio to Google Drive (james): in progress.", answer), signIns: signIns)
        return CommandCard.formRow(try XCTUnwrap(m.extensionAnswer), me: me, machineName: { _ in "mac-m4" })
    }

    override func tearDown() { MachineNames.shared.forget() }

    func testAFormVerbsCardCarriesItsFormLabelAndTheCommandAsTyped() throws {
        let m = try Self.message(Self.card(77, "Adding aurelio to Google Drive (james): in progress.", Self.answer(state: "running")))
        let a = try XCTUnwrap(m.extensionAnswer)
        XCTAssertEqual(a.form, "account")
        XCTAssertEqual(a.label, "aurelio")
        XCTAssertEqual(a.text, "/gdrive add aurelio")
        XCTAssertEqual(a.askedBy, "james")
        XCTAssertEqual(a.phase, .running)
        XCTAssertEqual(CommandCard.title(a), "Google Drive · aurelio")
        XCTAssertEqual(CommandCard.meta(a, me: "james"), "You ran /gdrive add aurelio")
        XCTAssertEqual(CommandCard.meta(a, me: "sam"), "@james ran /gdrive add aurelio")
        XCTAssertEqual(CommandCard.what(a), "adding aurelio to Google Drive")
        XCTAssertEqual(m.body, "Adding aurelio to Google Drive (james): in progress.", "the words stay for search and agents")
    }

    func testEveryStateOfTheTableAsWhoeverRanIt() throws {
        XCTAssertEqual(try Self.row(Self.answer(state: "running")),
                       .init(word: "In progress", mark: .running, under: "Waiting for you", button: .cancel))
        XCTAssertEqual(try Self.row(Self.answer(state: "running", signIn: 5), signIns: [Self.signInSummary(5, state: "waiting")]),
                       .init(word: "In progress", mark: .running, under: "Waiting for you", button: .cancel))
        XCTAssertEqual(try Self.row(Self.answer(state: "running", signIn: 5), signIns: [Self.signInSummary(5, state: "finishing")]),
                       .init(word: "In progress", mark: .running, under: "Finishing", button: .cancel))
        XCTAssertEqual(try Self.row(Self.answer(state: "done", signIn: 5), signIns: [Self.signInSummary(5, state: "done", account: "aurelio@example.com")]),
                       .init(word: "Signed in", mark: .done, under: "As aurelio@example.com on mac-m4"))
        XCTAssertEqual(try Self.row(Self.answer(state: "done", form: "key", label: "work")),
                       .init(word: "Added", mark: .done, under: "As work on mac-m4"), "a typed key is Added")
        XCTAssertEqual(try Self.row(Self.answer(state: "failed", error: "Google refused the code.")),
                       .init(word: "Failed", mark: .failed, under: "Google refused the code.", button: .tryAgain))
        XCTAssertEqual(try Self.row(Self.answer(state: "failed")),
                       .init(word: "Failed", mark: .failed, under: "It didn't work.", button: .tryAgain))
        XCTAssertEqual(try Self.row(Self.answer(state: "failed", cancelled: true)), .init(word: "Cancelled", mark: .quiet("minus.circle")))
        XCTAssertEqual(try Self.row(Self.answer(state: "failed", expired: true)),
                       .init(word: "Expired", mark: .quiet("clock"), under: "Nobody finished it in time", button: .tryAgain))
    }

    func testAnyoneElseSeesTheStateButNoButtons() throws {
        XCTAssertEqual(try Self.row(Self.answer(state: "running"), me: "sam"),
                       .init(word: "In progress", mark: .running, under: "Waiting for @james"))
        XCTAssertEqual(try Self.row(Self.answer(state: "failed", error: "You closed the page before it finished."), me: "sam"),
                       .init(word: "Failed", mark: .failed, under: "@james closed the page before it finished."))
        XCTAssertEqual(try Self.row(Self.answer(state: "failed", expired: true), me: "sam"),
                       .init(word: "Expired", mark: .quiet("clock"), under: "Nobody finished it in time"))
        XCTAssertEqual(try Self.row(Self.answer(state: "running"), me: nil).button, nil)
    }

    func testCancelledAndExpiredStayFailedSoAnAppBeforeThemDrawsFailed() throws {
        let m = try Self.message(Self.card(77, "… was cancelled.", Self.answer(state: "failed", cancelled: true)))
        let a = try XCTUnwrap(m.extensionAnswer)
        XCTAssertEqual(a.status, "failed")
        XCTAssertEqual(a.phase, .cancelled)
        XCTAssertFalse(a.failed, "the red failed line is for a failure only")
    }

    func testAnOrdinaryVerbsAnswerGetsTheSameRow() throws {
        let running = try XCTUnwrap(try Self.message(Self.card(78, "Rota usage", Self.answer(state: "running", form: nil, label: nil, job: 12))).extensionAnswer)
        XCTAssertEqual(running.job, "job_12")
        XCTAssertEqual(CommandCard.answerRow(running, me: "james", machineName: { _ in "mac-m4" }),
                       .init(word: "In progress", mark: .running, under: "Google Drive on mac-m4", button: .cancel))
        XCTAssertEqual(CommandCard.answerRow(running, me: "sam", machineName: { _ in "mac-m4" }).button, nil)
        // `/add`, `/remove`, `/upgrade`: a card with no job, form or sign-in, which nothing can stop (loupe, 649 [116122])
        let add = try XCTUnwrap(try Self.message(Self.card(79, "Adding gdrive", Self.answer(state: "running", form: nil, label: nil))).extensionAnswer)
        XCTAssertFalse(add.cancellable)
        XCTAssertEqual(CommandCard.answerRow(add, me: "james", machineName: { _ in "mac-m4" }).button, nil)
        let done = try XCTUnwrap(try Self.message(Self.card(78, "Rota usage", Self.answer(state: "done", form: nil, label: nil))).extensionAnswer)
        XCTAssertEqual(CommandCard.answerRow(done, me: "james"), .init(word: "Done", mark: .done))
        let failed = try XCTUnwrap(try Self.message(Self.card(78, "x", Self.answer(state: "failed", error: "No such sheet.", form: nil, label: nil))).extensionAnswer)
        XCTAssertEqual(CommandCard.answerRow(failed, me: "james"), .init(word: "Failed", mark: .failed, under: "No such sheet."))
        let cancelled = try XCTUnwrap(try Self.message(Self.card(78, "x", Self.answer(state: "failed", cancelled: true, form: nil, label: nil))).extensionAnswer)
        XCTAssertEqual(CommandCard.answerRow(cancelled, me: "james"), .init(word: "Cancelled", mark: .quiet("minus.circle")))
        let expired = try XCTUnwrap(try Self.message(Self.card(78, "x", Self.answer(state: "failed", expired: true, form: nil, label: nil))).extensionAnswer)
        XCTAssertEqual(CommandCard.answerRow(expired, me: "james"), .init(word: "Expired", mark: .quiet("clock"), under: "Nobody finished it in time"))
    }

    func testAnAnswerCachedBeforeTheseFieldsStillDecodes() throws {
        let old = #"{"id": "rota", "name": "Rota", "status": "failed", "error": "No.", "asked_by": "james"}"#
        let a = try JSONDecoder().decode(ExtensionAnswer.self, from: Data(old.utf8))
        XCTAssertEqual(a.phase, .failed)
        XCTAssertNil(a.form)
        let again = try JSONDecoder().decode(ExtensionAnswer.self, from: JSONEncoder().encode(
            ExtensionAnswer(id: "gdrive", name: "Google Drive", command: "add", machine: nil, askedBy: "james", status: "failed",
                            error: nil, problems: nil, tappedBy: nil, cancelled: true, form: "account", label: "aurelio",
                            text: "/gdrive add aurelio", signIn: "sgn_5", signInState: "waiting")))
        XCTAssertEqual(again.phase, .cancelled)
        XCTAssertEqual(again.signIn, "sgn_5")
    }

    func testTryAgainOpensTheSameFormAndLabelWithTheSameCard() throws {
        let form = ExtensionForm(ext: "gdrive", machine: "mac-m4", form: CredentialForm(id: "account", title: "Google account",
                                                                                         item: "gdrive.{label}", signIn: true))
        let client = ExtensionForm(ext: "gdrive", machine: "mac-m4", form: CredentialForm(id: "client", title: "OAuth client", item: "gdrive.client"))
        let a = try XCTUnwrap(try Self.message(Self.card(77, "x", Self.answer(state: "failed"))).extensionAnswer)
        let d = try XCTUnwrap(CommandCard.formAgain(a, post: 77, channel: 649, forms: [client, form]))
        XCTAssertEqual(d.form?.form.id, "account")
        XCTAssertEqual(d.label, "aurelio")
        XCTAssertEqual(d.post, 77)
        XCTAssertEqual(d.channel, 649)
        XCTAssertNil(CommandCard.formAgain(a, post: 77, channel: 649, forms: [client]), "its form on no machine now: nothing opens")
    }

    // MARK: the slow link and the button's size (loupe, 649 [116290] and [116304])

    func testTheSendButtonSpinsOnlyWhileASlowCoreAnswers() async throws {
        final class Box { var now = false; var ever = false }
        let box = Box()
        let opening = Binding(get: { box.now }, set: { box.now = $0; if $0 { box.ever = true } })
        _ = await CommandCard.whileSlow(opening, after: .milliseconds(400)) { 77 }
        XCTAssertFalse(box.ever, "a quick answer never flickers it")
        let post = await CommandCard.whileSlow(opening, after: .milliseconds(100)) { () async -> Int in
            try? await Task.sleep(for: .milliseconds(600))
            XCTAssertTrue(box.now, "a slow answer shows the spinner while it waits")
            return 77
        }
        XCTAssertEqual(post, 77)
        XCTAssertFalse(box.now, "it stops once the form opens")
        struct Refused: Error {}
        do {
            _ = try await CommandCard.whileSlow(opening, after: .milliseconds(50)) { () async throws -> Int in
                try? await Task.sleep(for: .milliseconds(300))
                throw Refused()
            }
            XCTFail("a refusal comes through")
        } catch is Refused {}
        XCTAssertFalse(box.now, "and once the line comes back")
    }

    func testTheCompactButtonIsSmallButTapsAt44Points() {
        func size(_ wide: Bool, _ type: DynamicTypeSize = .large) -> CGSize {
            UIHostingController(rootView: Button("Cancel") {}.buttonStyle(CommandCard.CompactButton(wide: wide)).dynamicTypeSize(type))
                .sizeThatFits(in: CGSize(width: 400, height: 400))
        }
        XCTAssertGreaterThanOrEqual(size(false).height, 44)
        XCTAssertGreaterThanOrEqual(size(false).width, 44)
        XCTAssertLessThan(size(false).width, 120, "it fits its word, not the card")
        XCTAssertGreaterThanOrEqual(size(true, .accessibility5).height, 44)
    }

    /// "/rota add work sk-ant-…": the box keeps it and says so, the label as typed and never the rest (loupe, 649 [116375])
    func testAKeyAfterAFormVerbStaysInTheBox() {
        let forms = [ExtensionForm(ext: "rota", machine: "mac-m4", form: CredentialForm(id: "account", title: "Claude account", item: "rota.{label}"))]
        let rota = BoardCommand(name: "rota", usage: "/rota <add> …", summary: "Rota", args: [], extensionID: "rota",
                                verbs: [.init(name: "add", summary: "Add an account", form: "account"),
                                        .init(name: "connect", summary: "Connect one", form: "account")])
        let said = ExtensionForms.keyInLine("/rota add work sk-ant-api03-secret", forms: forms, commands: [rota])
        XCTAssertEqual(said, "Put the key in the form, not here: /rota add work")
        XCTAssertFalse(said?.contains("sk-ant") ?? true)
        XCTAssertEqual(ExtensionForms.keyInLine("/rota connect Work  sk-ant-x\n", forms: forms, commands: [rota]),
                       "Put the key in the form, not here: /rota connect Work", "a verb that names a form, the label as typed")
        XCTAssertEqual(ExtensionForms.keyInLine("/rota add work sk-ant x y", forms: forms), "Put the key in the form, not here: /rota add work",
                       "the app's own /rota add, with no menu")
        XCTAssertNil(ExtensionForms.keyInLine("/rota add work", forms: forms, commands: [rota]), "only a label: the form opens")
        XCTAssertNil(ExtensionForms.keyInLine("/rota add work ", forms: forms, commands: [rota]))
        XCTAssertNil(ExtensionForms.keyInLine("/rota usage last week", forms: forms, commands: [rota]), "not a form verb: posted")
        XCTAssertNil(ExtensionForms.keyInLine("/gdrive add work sk-x", forms: forms), "no form for it here")
        XCTAssertNil(ExtensionForms.keyInLine("/secrets add NAME value", forms: forms), "/secrets has its own way")
        XCTAssertNil(ExtensionForms.keyInLine("we ran /rota add work sk-x", forms: forms), "only a line that starts with it")
        // core takes `label machine`: a machine that has the form after the label is run, as on the Mac (cardnext, 649 [116415])
        let nodes = [NodeInfo(node: "n-studio", machine: "studio", via: "stream", online: true, lastSeen: 0,
                              extensions: [NodeExtension(id: "rota", credentials: [forms[0].form])]),
                     NodeInfo(node: "n-air", machine: "air", via: "stream", online: true, lastSeen: 0,
                              extensions: [NodeExtension(id: "browser")])]
        XCTAssertNil(ExtensionForms.keyInLine("/rota add work studio", forms: forms, commands: [rota], nodes: nodes))
        XCTAssertNil(ExtensionForms.keyInLine("/rota add work Studio ", forms: forms, commands: [rota], nodes: nodes))
        XCTAssertEqual(ExtensionForms.keyInLine("/rota add work air", forms: forms, commands: [rota], nodes: nodes),
                       "Put the key in the form, not here: /rota add work", "a machine without the form is no machine here")
        XCTAssertEqual(ExtensionForms.keyInLine("/rota add work studio sk-ant-x", forms: forms, commands: [rota], nodes: nodes),
                       "Put the key in the form, not here: /rota add work", "a machine and more")
    }

    /// The box never keeps a key typed after a form verb as a draft, before the refusal or after it (loupe, 649 [116419]).
    func testAKeyAfterAFormVerbIsNeverKeptAsADraft() {
        let model = AppModel(api: API(baseURL: URL(string: Self.board)!, token: "mb_test"))
        let account = CredentialForm(id: "account", title: "Claude account", item: "rota.{label}")
        model.nodes = [NodeInfo(node: "n-studio", machine: "studio", via: "stream", online: true, lastSeen: 0,
                                extensions: [NodeExtension(id: "rota", credentials: [account])])]
        let place = "thread-test-\(UUID().uuidString)"
        defer { Drafts.save("", place) }
        Drafts.save(Drafts.keepable("/rota add work", model: model), place)
        XCTAssertEqual(Drafts.text(place), "/rota add work", "a label alone is kept")
        Drafts.save(Drafts.keepable("/rota add work sk-ant-api03-x", model: model), place)
        XCTAssertEqual(Drafts.text(place), "", "the key goes, and the draft kept a moment ago with it")
        Drafts.save(Drafts.keepable("/rota add work sk-ant-api03-xy", model: model), place)
        XCTAssertEqual(Drafts.text(place), "", "nor at the next edit after the refusal")
        XCTAssertEqual(Drafts.keepable("/rota add work studio", model: model), "/rota add work studio", "a machine is kept")
        XCTAssertEqual(Drafts.keepable("/rota usage last week", model: model), "/rota usage last week")
        XCTAssertEqual(Drafts.keepable("/rota add work sk-x", model: nil), "/rota add work sk-x", "no model: as before")
    }

    // MARK: what the app sends

    func testAFormVerbAsksForItsCardInTheThreadItsTypedIn() async throws {
        let (api, core) = Self.api { _, path, _ in path.hasSuffix("/commands/gdrive:run") ? (200, ["post": Typed.id("post", 77)]) : nil }
        let post = try await api.runFormCommand("/gdrive add aurelio", channel: 649, inThread: 5)
        XCTAssertEqual(post, 77)
        let sent = try XCTUnwrap(core.sent.first { $0.path.hasSuffix("/commands/gdrive:run") })
        XCTAssertEqual(sent.body["channel"] as? [String: String], ["id": "ch_649"])
        XCTAssertEqual(sent.body["inThread"] as? [String: String], ["id": "post_5"])
        XCTAssertEqual(sent.body["args"] as? String, "add aurelio")
    }

    func testACoreBeforeCardsRefusingTheVerbOpensTheFormWithoutOne() async throws {
        let refused: [String: Any] = ["error": ["code": "invalid_argument",
                                                "message": "Open /gdrive add in the app to fill in its Google account"]]
        let (api, _) = Self.api { _, path, _ in path.hasSuffix("/commands/gdrive:run") ? (400, refused) : nil }
        let post = try await api.runFormCommand("/gdrive add aurelio", channel: 649)
        XCTAssertNil(post)
        let (offline, _) = Self.api { _, path, _ in
            path.hasSuffix("/commands/gdrive:run") ? (403, ["error": ["code": "permission_denied", "message": "Only members can run commands here."]]) : nil
        }
        do {
            _ = try await offline.runFormCommand("/gdrive add aurelio", channel: 649)
            XCTFail("a real refusal is said, so the box keeps the line")
        } catch let f as BoardV1.Failure {
            XCTAssertEqual(f.message, "Only members can run commands here.")
        }
    }

    func testCancelSendsTheCardAndShowsItAsItIsNow() async throws {
        let cancelled = Self.card(77, "Adding aurelio to Google Drive (james) was cancelled.", Self.answer(state: "failed", cancelled: true))
        let (api, core) = Self.api { method, path, _ in
            if path.hasSuffix("/commands:cancel") { return (200, ["post": Typed.id("post", 77)]) }
            if method == "GET", path.hasSuffix("/posts/post_77") { return (200, ["post": cancelled, "linked": ["members": Self.people]]) }
            return nil
        }
        let card = try await api.cancelCommand(post: 77)
        XCTAssertEqual(card.extensionAnswer?.phase, .cancelled)
        let sent = try XCTUnwrap(core.sent.first { $0.path.hasSuffix("/commands:cancel") })
        XCTAssertEqual(sent.body["post"] as? [String: String], ["id": "post_77"])
    }

    func testTheSignInAndTheTypedKeyPassTheCardOn() async throws {
        let (api, core) = Self.api { _, _, _ in (500, ["error": ["code": "internal", "message": "stop here"]]) }
        _ = try? await BoardV1(api).signIn("gdrive", nodes: ["mac-m4"], form: "account", label: "aurelio", post: 77, in: "ws_1")
        var d = SecretDraft(name: "gdrive.work", value: "k")
        d.post = 77
        d.channel = 649
        _ = try? await VaultWrite.store(d, api: api, ws: "ws_1")
        let signIn = try XCTUnwrap(core.sent.first { $0.path.contains("signIns") || $0.path.contains("sign-ins") })
        XCTAssertEqual(signIn.body["post"] as? [String: String], ["id": "post_77"])
        let key = try XCTUnwrap(core.sent.first { $0.path.contains("/versions") })
        XCTAssertEqual(key.body["post"] as? [String: String], ["id": "post_77"])
    }

    // MARK: the form

    func testSwipingAnEmptyFormCancelsItsCardButClosingItselfDoesnt() {
        let ending = FormEnding()
        ending.opened(77)
        XCTAssertEqual(ending.swipedAway(), 77, "swiped down: its card is cancelled")
        ending.opened(77)
        ending.closedByForm = true
        XCTAssertNil(ending.swipedAway(), "Add, Cancel or a finished sign-in closed it: Cancel says so itself")
        ending.opened(nil)
        XCTAssertNil(ending.swipedAway(), "no card")
        var d = SecretDraft(name: "gdrive.work")
        XCTAssertFalse(d.typedSomething, "nothing typed: a swipe may close it")
        d.vars["key"] = "k"
        XCTAssertTrue(d.typedSomething, "a key typed: Cancel only")
    }

    func testACardsFormNamesTheExtensionAndMachineInPlainWords() {
        let linked = FormLinks.named("gdrive", Ref.ext("gdrive"), card: nil)
        let plain = FormLinks.named("gdrive", Ref.ext("gdrive"), card: 77)
        XCTAssertEqual(String(plain.characters), "gdrive")
        XCTAssertTrue(plain.runs.allSatisfy { $0.link == nil }, "nothing to tap that would close the form")
        XCTAssertTrue(linked.runs.contains { $0.link != nil }, "a form opened anywhere else keeps its link")
    }

    /// loupe, 649 [115944]: the help's "get a key" link opens over the form; back from it, the same form is there, with
    /// what's typed in it, and its card is still in progress (nothing cancelled it).
    func testTheFormsWebLinkOpensOverItAndTheFormAndItsCardStay() async throws {
        let (api, core) = Self.api { _, _, _ in nil }
        let model = AppModel(api: api)
        let form = ExtensionForm(ext: "gdrive", machine: "mac-m4", form: CredentialForm(
            id: "key", title: "API key", help: "Make one at [the console](https://console.example.com/keys).", item: "gdrive.key"))
        var d = SecretDraft(form: form)
        d.post = 77
        d.channel = 649
        d.value = "typed-key"
        let links = FormLinks(), ending = FormEnding()
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        let root = UIViewController()
        window.rootViewController = root
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        let sheet = UIHostingController(rootView: SecretSheet(draft: d, ending: ending, links: links).environment(model))
        root.present(sheet, animated: false)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertTrue(links.open(URL(string: "https://console.example.com/keys")!, browser: false))
        try await Task.sleep(for: .milliseconds(1200))
        XCTAssertTrue(Self.shows(SFSafariViewController.self, over: sheet), "the page opens over the form")
        links.reading = nil                                        // Safari's Close
        try await Task.sleep(for: .milliseconds(1200))
        XCTAssertTrue(root.presentedViewController === sheet, "the same form, and what's typed in it, is still there")
        XCTAssertNil(sheet.presentedViewController)
        XCTAssertFalse(ending.closedByForm)
        XCTAssertNil(core.sent.first { $0.path.hasSuffix("/commands:cancel") }, "the card is still in progress")
        XCTAssertFalse(links.open(URL(string: "pointman://extensions/gdrive")!, browser: false), "an app link is the app's")
        XCTAssertFalse(links.open(URL(string: "https://console.example.com/keys")!, browser: true), "Safari itself, when that's the setting")
        sheet.dismiss(animated: false)
    }

    static func shows<T: UIViewController>(_ kind: T.Type, over vc: UIViewController) -> Bool {
        var next = vc.presentedViewController
        while let p = next {
            var stack = [p]
            while let c = stack.popLast() {
                if c is T { return true }
                stack += c.children
            }
            next = p.presentedViewController
        }
        return false
    }

    // MARK: a stand-in core that keeps what it's sent

    final class Core: @unchecked Sendable {
        struct Sent { let method: String; let path: String; let body: [String: Any] }
        private let lock = NSLock()
        private var list: [Sent] = []
        var sent: [Sent] { lock.withLock { list } }
        func keep(_ s: Sent) { lock.withLock { list.append(s) } }
    }

    private struct Recording: ClientTransport {
        let core: Core
        let answer: @Sendable (String, String, [String: Any]) -> (Int, [String: Any])?

        func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
            var sent: [String: Any] = [:]
            if let body, let data = try? await Data(collecting: body, upTo: 1 << 20) {
                sent = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
            }
            let base = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty ? "" : baseURL.path
            let path = (base + (request.path ?? "")).components(separatedBy: "?")[0]
            let method = request.method.rawValue
            core.keep(.init(method: method, path: path, body: sent))
            let (status, json) = path == Typed.mePath ? (200, Typed.me(1)) : answer(method, path, sent) ?? (200, [String: Any]())
            return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(Typed.json(json)))
        }
    }

    static func api(_ answer: @escaping @Sendable (String, String, [String: Any]) -> (Int, [String: Any])?) -> (API, Core) {
        let api = API(baseURL: URL(string: board)!, token: "mb_test")
        let core = Core()
        BoardV1.answer(api, with: Recording(core: core, answer: answer))
        return (api, core)
    }
}

// MARK: - stills

/// Each state of the card in a thread on an iPhone, as whoever ran it and as anyone else, light and dark and at the
/// largest text, and one on the open Duo (951 × 669, regular both ways).
extension CommandCardTests {
    static let states: [(name: String, words: String, answer: [String: Any])] = [
        ("1-waiting", "Adding aurelio to Google Drive (james): in progress.", answer(state: "running")),
        ("2-finishing", "Adding aurelio to Google Drive (james): in progress.", answer(state: "running", signIn: 5)),
        ("3-signed-in", "Google Drive is signed in as aurelio.", answer(state: "done", signIn: 6)),
        ("4-failed", "Adding aurelio to Google Drive didn't work: Google refused the code.",
         answer(state: "failed", error: "Google refused the code: it was used already.")),
        ("5-cancelled", "Adding aurelio to Google Drive (james) was cancelled.", answer(state: "failed", cancelled: true)),
        ("6-expired", "Adding aurelio to Google Drive (james) expired.", answer(state: "failed", expired: true)),
        ("7-added-key", "Added work to Google Drive.", answer(state: "done", form: "key", label: "work")),
    ]

    private func model(me: Int, state: Int, ordinary: Bool = true) throws -> AppModel {
        let channel = 649
        let root = Typed.post(5, channel: channel, author: 1, text: "Sign Drive in for the deck review.", at: "2026-12-22T06:29:00Z")
        let s = Self.states[state]
        let posts = [root, Self.card(6, s.words, s.answer, thread: 5)]
        let answer = Self.card(7, "Rota usage, by week.", Self.answer(state: state % 2 == 0 ? "running" : "done", form: nil, label: nil, ext: "rota", name: "Rota", job: 12), thread: 5)
        let signIns = [Self.signInSummary(5, state: "finishing"), Self.signInSummary(6, state: "done", account: "aurelio@example.com")]
        let linked: [String: Any] = ["members": Self.people, "channels": [Typed.channelSummary(channel, name: "board-eng")], "signIns": signIns]
        let api = API(baseURL: URL(string: Self.board)!, token: "mb_test")
        let model = AppModel(api: api)
        let all = posts + (ordinary ? [answer] : [])
        let thread: [String: Any] = ["thread": Typed.thread(of: 5, channel: channel, replies: all.count - 1, people: [4]), "posts": all, "linked": linked]
        BoardV1.answer(api, with: StubTransport { method, path, _ in
            if path.hasSuffix("/me") { return (200, Typed.json(Typed.me(me))) }
            if method == "GET", path.contains("/threads/") || path.contains("thread") { return (200, Typed.json(thread)) }
            if method == "GET", path.contains("/posts") { return (200, Typed.json(["posts": all, "linked": linked])) }
            return (200, Data("{}".utf8))
        })
        model.members = try [(1, "james", "James", "person"), (3, "sam", "Sam", "person"), (4, "mac-m4", "mac-m4", "agent")].map { p in
            try API.decoder.decode(Member.self, from: JSONSerialization.data(withJSONObject: ["id": p.0, "handle": p.1, "name": p.2, "kind": p.3]))
        }
        model.me = model.members.first { $0.id == me }
        Directory.shared.learn(members: model.members)
        let messages = try all.map { p in try Self.message(p, signIns: signIns) }
        let ch = Channel(id: channel, kind: "channel", title: "board-eng", createdAt: 1, lastPostAt: 1, unread: 0, joined: true)
        model.channels = [ch]
        model.channelCache[channel] = ChannelDetail(channel: ch, posts: [messages[0]])
        model.hold(messages, channel: channel, root: 5)
        return model
    }

    private func shoot(_ name: String, in dir: URL, duo: Bool = false, largest: Bool = false, _ screen: @escaping () throws -> AnyView) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        for style in [UIUserInterfaceStyle.light, .dark] {
            let window = UIWindow(windowScene: scene)
            if duo { window.frame = CGRect(x: 0, y: 0, width: 951, height: 669) }
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            let host = UIHostingController(rootView: try screen())
            if duo {
                host.additionalSafeAreaInsets.bottom = 21
                host.traitOverrides.horizontalSizeClass = .regular
                host.traitOverrides.verticalSizeClass = .regular
            }
            if largest { host.traitOverrides.preferredContentSizeCategory = .accessibilityExtraExtraExtraLarge }
            window.rootViewController = host
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(name)-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }

    func testRenderCommandCards() async throws {
        guard let dir = ProcessInfo.processInfo.environment["COMMAND_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("COMMAND_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        func screen(_ me: Int, _ state: Int, largest: Bool = false, ordinary: Bool = true) throws -> AnyView {
            let model = try self.model(me: me, state: state, ordinary: ordinary)
            return AnyView(NavigationStack { ThreadView(channel: 649, root: 5) }.environment(model)
                .lookScheme().dynamicTypeSize(largest ? .accessibility5 : .large))
        }
        // the card alone, from its top: a thread opens at its newest post, which a tall card's header is above
        func card(_ me: Int, _ state: Int, largest: Bool = false) throws -> AnyView {
            let model = try self.model(me: me, state: state)
            let s = Self.states[state]
            let m = try Self.message(Self.card(6, s.words, s.answer, thread: 5),
                                     signIns: [Self.signInSummary(5, state: "finishing"), Self.signInSummary(6, state: "done", account: "aurelio@example.com")])
            return AnyView(ScrollView { ExtensionPostBody(message: m).padding(16).frame(maxWidth: .infinity, alignment: .leading) }
                .environment(model).lookScheme().dynamicTypeSize(largest ? .accessibility5 : .large))
        }
        for i in Self.states.indices {
            try await shoot("james-\(Self.states[i].name)", in: dir) { try screen(1, i) }
            try await shoot("james-largest-\(Self.states[i].name)", in: dir, largest: true) { try card(1, i, largest: true) }
        }
        // a key typed after a form verb: the box keeps it and says so under it (loupe, 649 [116636])
        func keyInBox(largest: Bool) throws -> AnyView {
            let model = try self.model(me: 1, state: 6, ordinary: false)
            let form = CredentialForm(id: "account", title: "Claude account", item: "rota.{label}")
            model.nodes = [NodeInfo(node: "n-m4", machine: "mac-m4", via: "stream", online: true, lastSeen: 0,
                                    extensions: [NodeExtension(id: "rota", credentials: [form])])]
            model.boardCommands = [BoardCommand(name: "rota", usage: "/rota <add> …", summary: "Rota", args: [], extensionID: "rota",
                                                verbs: [.init(name: "add", summary: "Add an account", form: "account")])]
            let m = try Self.message(Self.card(6, Self.states[6].words, Self.states[6].answer, thread: 5), signIns: [])
            return AnyView(NavigationStack {
                ScrollView { ExtensionPostBody(message: m).padding(16).frame(maxWidth: .infinity, alignment: .leading) }
                    .defaultScrollAnchor(.bottom)
                    .safeAreaInset(edge: .bottom, spacing: 0) {
                        Composer(text: .constant("/rota add work sk-ant-api03-EXAMPLE"), pending: .constant([]),
                                 placeholder: "Reply in the thread", sending: false) {}
                    }
                    .navigationTitle("Thread").navigationBarTitleDisplayMode(.inline)
            }.environment(model).lookScheme().dynamicTypeSize(largest ? .accessibility5 : .large))
        }
        try await shoot("james-key-in-box", in: dir) { try keyInBox(largest: false) }
        try await shoot("james-largest-key-in-box", in: dir, largest: true) { try keyInBox(largest: true) }
        for i in [0, 3] { try await shoot("other-\(Self.states[i].name)", in: dir) { try screen(3, i) } }
        try await shoot("duo-open-\(Self.states[0].name)", in: dir, duo: true) { try screen(1, 0, ordinary: false) }
        try await shoot("duo-open-\(Self.states[3].name)", in: dir, duo: true) { try screen(1, 3, ordinary: false) }
    }
}
