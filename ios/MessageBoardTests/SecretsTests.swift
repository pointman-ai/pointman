import CryptoKit
import SwiftUI
import XCTest
@testable import MessageBoard

/// /secrets from a reply box (Support/Secrets.swift; channel 2318): what counts as the command, and
/// the vault's v1 seal (checked against agent/vault.py's unseal by hand, [2333]).
final class SecretsTests: XCTestCase {
    func testTheCommand() {
        XCTAssertEqual(SecretCommand.parse("/secrets add GRAFANA_API_KEY")?.name, "GRAFANA_API_KEY")
        XCTAssertNil(SecretCommand.parse("/secrets add GRAFANA_API_KEY")?.value)
        XCTAssertEqual(SecretCommand.parse("/secrets add KEY glc_abc=/+x")?.value, "glc_abc=/+x")
        XCTAssertEqual(SecretCommand.parse("/secret add hetzner-ssh")?.name, "hetzner-ssh")
        XCTAssertNil(SecretCommand.parse("please /secrets add KEY"), "only at the start")
        XCTAssertNil(SecretCommand.parse("/secrets list"))
        XCTAssertNil(SecretCommand.ready("/secrets add GRAFANA"), "still typing the name")
        XCTAssertEqual(SecretCommand.ready("/secrets add GRAFANA_API_KEY ")?.name, "GRAFANA_API_KEY")
        XCTAssertEqual(SecretCommand.ready("/secrets add K v")?.value, "v")
    }

    /// The finish link core's callback page opens (MB-820): only its own scheme and host, and the token from the
    /// fragment, never a query.
    func testAFinishLinkGivesItsTokenOnly() {
        let token = String(repeating: "Ab3_-", count: 6)
        XCTAssertEqual(FinishSignInLink.token(in: URL(string: "pointman://finish-sign-in#\(token)")!), token)
        XCTAssertNil(FinishSignInLink.token(in: URL(string: "pointman://finish-sign-in?token=\(token)")!))
        XCTAssertNil(FinishSignInLink.token(in: URL(string: "https://board.example/finish-sign-in#\(token)")!))
        XCTAssertNil(FinishSignInLink.token(in: URL(string: "pointman://pinned#\(token)")!))
        XCTAssertNil(FinishSignInLink.token(in: URL(string: "pointman://finish-sign-in#short")!))
        // or the words core sent back instead
        XCTAssertEqual(FinishSignInLink.error(in: URL(string: "pointman://finish-sign-in?error=The%20user%20denied%20it")!),
                       "The user denied it")
        XCTAssertNil(FinishSignInLink.error(in: URL(string: "pointman://finish-sign-in#\(token)")!))
    }

    /// Only this board's go link opens in the system's sign-in window (MB-820): never a provider's link, another host's
    /// go link, or the board's callback.
    @MainActor func testOnlyThisBoardsGoLinksOpenInTheSignInWindow() {
        let board = URL(string: "https://delta.pointman.network")!
        let hash = String(repeating: "ab12", count: 16)
        XCTAssertTrue(SignInWindow.isSignIn(URL(string: "https://delta.pointman.network/oauth/go/\(hash)")!, board: board))
        XCTAssertFalse(SignInWindow.isSignIn(URL(string: "https://delta.pointman.network/oauth/go/\(hash)")!, board: nil))
        XCTAssertFalse(SignInWindow.isSignIn(URL(string: "https://evil.example/oauth/go/\(hash)")!, board: board))
        XCTAssertFalse(SignInWindow.isSignIn(URL(string: "http://delta.pointman.network/oauth/go/\(hash)")!, board: board))
        XCTAssertFalse(SignInWindow.isSignIn(URL(string: "https://delta.pointman.network/oauth/go/\(hash)?x=1")!, board: board))
        XCTAssertFalse(SignInWindow.isSignIn(URL(string: "https://delta.pointman.network/oauth/callback?state=s&code=c")!,
                                             board: board))
        let back = "https%3A%2F%2Fdelta.pointman.network%2Foauth%2Fcallback"
        XCTAssertFalse(SignInWindow.isSignIn(URL(string: "https://evil.example/x?redirect_uri=\(back)")!, board: board))
        XCTAssertFalse(SignInWindow.isSignIn(URL(string: "https://accounts.google.com/auth?redirect_uri=\(back)")!, board: board))
    }

    /// Typing past a command's last argument doesn't crash the suggestions (it did for /secrets).
    func testTypingPastTheArguments() {
        XCTAssertNil(CommandInput.typing("/secrets add KEY value more", commands: [CommandSuggestions.secrets()]))
        let bare = BoardCommand(name: "pin", usage: "/pin", summary: "", args: [])
        XCTAssertNil(CommandInput.typing("/pin a b", commands: [bare]))
    }

    /// The seal opens with the machine's key, and only for its own secret number.
    func testTheSealOpensForItsMachineOnly() throws {
        let machine = Curve25519.KeyAgreement.PrivateKey()
        let payload = try VaultSeal.payload(name: "K", value: "v")
        let sealed = try XCTUnwrap(Data(base64Encoded: try VaultSeal.seal(payload, to: machine.publicKey.rawRepresentation.base64EncodedString(), secret: 42)))
        let eph = sealed.prefix(32), box = sealed.dropFirst(32)
        func open(_ secret: Int) throws -> Data {
            let shared = try machine.sharedSecretFromKeyAgreement(with: try Curve25519.KeyAgreement.PublicKey(rawRepresentation: eph))
            let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(eph) + machine.publicKey.rawRepresentation,
                                                     sharedInfo: VaultSeal.info, outputByteCount: 32)
            return try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: box), using: key, authenticating: Data(String(secret).utf8))
        }
        XCTAssertEqual(try open(42), payload)
        XCTAssertThrowsError(try open(43))
        XCTAssertThrowsError(try VaultSeal.seal(payload, to: "not a key", secret: 1))
    }

    /// An agent's request on its post (MB-68): read from its Ask block, and its form answers that post, for that name,
    /// in its channel.
    func testARequestAndItsDraft() throws {
        let ask = try BoardV1.decode(Components.Schemas.Ask.self, from: Data(#"""
        {"asker": {"id": "mem_4"}, "state": "STATE_ANSWERED", "secret": {"name": "GRAFANA_API_KEY", "why": "to read the dashboards"},
         "answer": {"by": {"id": "mem_1"}}}
        """#.utf8))
        let linked = Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(Typed.linked(members: [
            Typed.member(1, "james", name: "James", kind: "person"), Typed.member(4, "scene")]))))
        let request = V1Models.secretRequest(try XCTUnwrap(ask.secret), ask, linked: linked)
        XCTAssertEqual(request, SecretRequest(name: "GRAFANA_API_KEY", why: "to read the dashboards", by: "scene", status: "stored", storedBy: "james"))
        XCTAssertFalse(request.isOpen)
        let draft = SecretRequestCard.draft(for: request, post: 2902, channel: 2318)
        XCTAssertEqual(draft.name, "GRAFANA_API_KEY")
        XCTAssertEqual(draft.request, 2902)
        XCTAssertEqual(draft.channel, 2318)
    }
}

/// Secrets in posts (SecretChips.swift; James, channel 7431 [13773]): the pointer the reply box posts in a value's
/// place, the value sealed before anything leaves the device, and the reveal, sealed to a key made for it alone.
@MainActor
final class SecretPointerTests: XCTestCase {
    private let ws = "ws_1"
    private let value = "sk-live-0123456789abcdef"

    override func setUp() async throws { SecretCore.reset() }

    private func wire() -> Wire { Wire(timeout: 5, reads: 5) { $0.protocolClasses = [SecretCore.self] } }
    private var api: API { API(baseURL: URL(string: "https://secrets.test")!, token: "mb_test") }

    // MARK: the pointer

    func testThePointerIsAPostNotAValue() {
        XCTAssertEqual(SecretPointers.command("OPENAI_KEY"), "/secrets add OPENAI_KEY pointman://secret/OPENAI_KEY")
        XCTAssertNil(SecretCommand.parse(SecretPointers.command("OPENAI_KEY")), "the pointer posts as it is")
        XCTAssertNil(SecretCommand.ready(SecretPointers.command("OPENAI_KEY")))
        XCTAssertEqual(SecretCommand.parse("/secrets add OPENAI_KEY \(value)")?.value, value)
        XCTAssertTrue(SecretCommand.holdsValue("/secrets add OPENAI_KEY \(value)"))
        XCTAssertTrue(SecretCommand.holdsValue("  /secrets add OPENAI_KEY \(value)\n"))
        XCTAssertFalse(SecretCommand.holdsValue("/secrets add OPENAI_KEY "))
        XCTAssertFalse(SecretCommand.holdsValue(SecretPointers.command("OPENAI_KEY")))
        XCTAssertFalse(SecretCommand.holdsValue("please add it"))
    }

    /// A value pasted whole is never kept as a draft, even for the moment before the box empties.
    func testNoDraftKeepsAValue() {
        let place = "secret-test-\(UUID().uuidString)"
        Drafts.save("/secrets add OPENAI_KEY \(value)", place)
        XCTAssertEqual(Drafts.text(place), "")
        XCTAssertFalse((UserDefaults.standard.dictionary(forKey: "drafts")?.description ?? "").contains(value))
        Drafts.save("/secrets add OPENAI_KEY", place)
        XCTAssertEqual(Drafts.text(place), "/secrets add OPENAI_KEY", "the name alone is kept")
        Drafts.save("/secrets add OPENAI_KEY \(value)", place)
        XCTAssertEqual(Drafts.text(place), "", "and forgotten once a value comes")
        Drafts.save("", place)
    }

    func testPointersInText() {
        typealias P = SecretPointers.Piece
        XCTAssertTrue(SecretPointers.has("use pointman://secret/OPENAI_KEY"))
        XCTAssertFalse(SecretPointers.has("pointman://secret/ alone"))
        XCTAssertFalse(SecretPointers.has("pointman://channel/12"))
        XCTAssertEqual(SecretPointers.pieces("Stored as pointman://secret/GRAFANA_KEY; use it."),
                       [P.text("Stored as "), .secret("GRAFANA_KEY"), .text("; use it.")])
        XCTAssertEqual(SecretPointers.pieces("It's pointman://secret/rota.work."),
                       [P.text("It's "), .secret("rota.work"), .text(".")], "the sentence's full stop isn't the name's")
        XCTAssertEqual(SecretPointers.pieces("in `pointman://secret/K` and <pointman://secret/J>"),
                       [P.text("in "), .secret("K"), .text(" and "), .secret("J")], "code and brackets go with it")
        XCTAssertEqual(SecretPointers.pieces("`pointman://secret/K and`"),
                       [P.text("`"), .secret("K"), .text(" and`")], "a backtick that isn't its own stays")
        XCTAssertEqual(SecretPointers.pieces("pointman://secret/A,pointman://secret/B"), [P.secret("A"), .text(","), .secret("B")])
        XCTAssertEqual(SecretPointers.names(in: "pointman://secret/A then pointman://secret/B and pointman://secret/A"), ["A", "B"])
        XCTAssertEqual(SecretPointers.blocks("Hi **there**\n\nkey: pointman://secret/K\nbye"),
                       [.text("Hi **there**\n"), .line([.text("key: "), .secret("K")]), .text("bye")])
        XCTAssertEqual(SecretPointers.blocks(SecretPointers.command("OPENAI_KEY")),
                       [.line([.text("/secrets add "), .secret("OPENAI_KEY")])], "the box's own post names it once")
        XCTAssertEqual(SecretPointers.blocks("/secrets add A pointman://secret/B"),
                       [.line([.text("/secrets add A "), .secret("B")])])
        XCTAssertEqual(PostLinks.shorten(SecretPointers.command("OPENAI_KEY")), "/secrets add 🔒 OPENAI_KEY", "previews")
        XCTAssertEqual(PostLinks.shorten("Hi\nuse `pointman://secret/K`."), "Hi\nuse 🔒 K.")
        XCTAssertEqual(PostLinks.shorten("nothing secret"), "nothing secret")
    }

    /// `/secrets share NAME` (James, channel 649 [15747]; `/secrets get` until TYPES-8's typed get took that name, pm-cli
    /// 5918 [20050]): posted as typed, never run privately or taken by the form; core posts it as `/secrets share NAME
    /// pointman://secret/NAME`, which reads "/secrets share" and the chip.
    func testSharePostsTheChip() {
        XCTAssertEqual(SecretPointers.shared("OPENAI_KEY"), "/secrets share OPENAI_KEY pointman://secret/OPENAI_KEY")
        XCTAssertEqual(SecretPointers.blocks(SecretPointers.shared("OPENAI_KEY")),
                       [.line([.text("/secrets share "), .secret("OPENAI_KEY")])], "named once")
        XCTAssertEqual(SecretPointers.blocks("/secrets share A pointman://secret/B"),
                       [.line([.text("/secrets share A "), .secret("B")])])
        XCTAssertEqual(PostLinks.shorten(SecretPointers.shared("OPENAI_KEY")), "/secrets share 🔒 OPENAI_KEY", "previews")
        let core = [BoardCommand(name: "secrets", usage: "/secrets", summary: "", args: [], isPrivate: true)]
        for text in ["/secrets share OPENAI_KEY", "  /secrets share rota.work\n", SecretPointers.shared("OPENAI_KEY")] {
            XCTAssertTrue(SecretPointers.isShare(text), text)
            XCTAssertNil(PrivateCommands.name(text, commands: core), "posted, as /pin is: \(text)")
            XCTAssertNil(SecretCommand.parse(text), "only add opens the form: \(text)")
            XCTAssertNil(SecretCommand.ready(text + " "))
        }
        for text in ["/secrets share A pointman://secret/B", "/secrets share", "/secrets list"] {
            XCTAssertFalse(SecretPointers.isShare(text), text)
            XCTAssertEqual(PrivateCommands.name(text, commands: core), "secrets", "run, and core says why: \(text)")
        }
    }

    /// `/secrets get NAME` is the typed get now (the item and its log), run for you rather than posted; a chip posted
    /// before the switch as `/secrets get NAME pointman://secret/NAME` still draws as one.
    func testGetIsTheTypedGetAndOldChipsStillDraw() {
        let core = [BoardCommand(name: "secrets", usage: "/secrets", summary: "", args: [], isPrivate: true)]
        for text in ["/secrets get OPENAI_KEY", "  /secrets get rota.work\n"] {
            XCTAssertFalse(SecretPointers.isShare(text), text)
            XCTAssertEqual(PrivateCommands.name(text, commands: core), "secrets", "the typed get, run for you: \(text)")
        }
        XCTAssertEqual(SecretPointers.gotName("  /secrets get rota.work\n"), "rota.work", "its answer leads with its chip")
        XCTAssertNil(SecretPointers.gotName("/secrets get OPENAI_KEY --log"))
        XCTAssertNil(SecretPointers.gotName("/secrets list"))
        XCTAssertEqual(SecretPointers.got("OPENAI_KEY"), "/secrets get OPENAI_KEY pointman://secret/OPENAI_KEY")
        XCTAssertEqual(SecretPointers.blocks(SecretPointers.got("OPENAI_KEY")),
                       [.line([.text("/secrets get "), .secret("OPENAI_KEY")])], "an old chip, named once")
        XCTAssertEqual(PostLinks.shorten(SecretPointers.got("OPENAI_KEY")), "/secrets get 🔒 OPENAI_KEY")
    }

    /// The "/" menu's /secrets is TYPES-8's: its usage word for word (docs/dev/commands.json), its verbs, the vault's names
    /// for those that take one, and who for update's access flags.
    func testTheSecretsMenuIsTheTypedOne() {
        let item = VaultItem(name: "DEER_API_KEY", note: nil, kind: "env", keys: nil, createdBy: "james", createdAt: 0, revokedAt: nil,
                             revokedBy: nil, version: 1, expiresAt: nil, expired: false, access: ["james"], machines: [], versions: [], log: [])
        let loupe = Member(id: 2, handle: "loupe", name: "Loupe", kind: "agent", description: nil, lastSeen: 9, wake: nil)
        let cmd = CommandSuggestions.secrets(vault: [item], members: [loupe])
        XCTAssertEqual(cmd.usage, "/secrets list [flags] · /secrets get <secret> [flags] · /secrets update <secret> [flags] · "
                       + "/secrets revoke <secret> [flags] · /secrets reveal <secret> --signed <Signed> · "
                       + "/secrets ask <secret> --why <text> --channel <channel id> · /secrets add <name> "
                       + "pointman://secret/<name> · /secrets share <name>", "core's own (commands.BY_NAME)")
        XCTAssertEqual(cmd.args.first?.choices, ["list", "get", "update", "revoke", "reveal", "ask", "add", "share"])
        XCTAssertEqual(CommandInput.choices(for: cmd.args[1], partial: "", earlier: ["action": "share"]), ["DEER_API_KEY"])
        XCTAssertEqual(CommandInput.choices(for: cmd.args[1], partial: "", earlier: ["action": "add"]), [], "add takes a new name")
        let add = cmd.args.first { $0.flag == "--access-add" }, remove = cmd.args.first { $0.flag == "--access-remove" }
        XCTAssertEqual(add.map { CommandInput.choices(for: $0, partial: "", earlier: ["action": "update", "name": "DEER_API_KEY"]) },
                       ["@loupe"], "who doesn't have it yet")
        XCTAssertEqual(remove.map { CommandInput.choices(for: $0, partial: "", earlier: ["action": "update", "name": "DEER_API_KEY"]) },
                       ["@james"], "who has it")
    }

    /// A line with a chip wraps by words: each word with its marks, a gap where the spaces were.
    func testWordsAroundAChip() {
        let words = SecretText.words(AttributedString("Use  **it** now"))
        XCTAssertEqual(words.map { $0.map { String($0.characters) } }, ["Use", nil, "**it**", nil, "now"])
        XCTAssertEqual(SecretText.words(AttributedString(" a")).map { $0 == nil }, [true, false])
    }

    // MARK: names that open (MB-660)

    /// The vault item's log, drawn from refset's parts as the Vault row's line is: who did it opens their profile and
    /// where its machine's page; a line without them stays words.
    func testTheVaultsNamesOpen() {
        func links(_ e: VaultLogEntry) -> [String: String] {
            Dictionary(RefWords.targets(VaultText.actionParts(e)).map { ($0.title, $0.url.absoluteString) }, uniquingKeysWith: { a, _ in a })
        }
        let stored = VaultLogEntry(id: 1, action: "stored", version: 2, by: "refvault", machine: "mac-m4", detail: nil, at: 0)
        XCTAssertEqual(RefWords.text(VaultText.actionParts(stored)), "@refvault stored v2 on mac-m4")
        XCTAssertEqual(links(stored), ["@refvault": "pointman://member/refvault", "mac-m4": "pointman://machine/mac-m4"])
        let sealed = VaultLogEntry(id: 2, action: "resealed", version: 3, by: "loupe", machine: "nixos", detail: nil, at: 0)
        XCTAssertEqual(links(sealed), ["nixos": "pointman://machine/nixos"], "no @loupe in its words")
        let gone = VaultLogEntry(id: 3, action: "revoked", version: nil, by: nil, machine: nil, detail: nil, at: 0)
        XCTAssertEqual(links(gone), [:])
    }

    /// The "/" menu's choices that name an object open it from their menu; the rest (verbs, folders, types) don't.
    func testTheMenusChoicesThatOpen() {
        func cmd(_ name: String) -> BoardCommand { BoardCommand(name: name, usage: "", summary: "", args: []) }
        XCTAssertEqual(CommandInput.ref("@loupe", arg: "access-add", in: CommandSuggestions.secrets())?.url.absoluteString,
                       "pointman://member/loupe")
        XCTAssertEqual(CommandInput.ref("refset", arg: "name", in: cmd("despawn"))?.title, "@refset")
        XCTAssertEqual(CommandInput.ref("refset", arg: "name", in: cmd("despawn"))?.url.absoluteString, "pointman://member/refset")
        XCTAssertEqual(CommandInput.ref("mac-m4", arg: "machine", in: cmd("spawn"))?.url.absoluteString, "pointman://machine/mac-m4")
        XCTAssertEqual(CommandInput.ref("nixos", arg: "nodes", in: cmd("add"))?.url.absoluteString, "pointman://machine/nixos")
        XCTAssertNil(CommandInput.ref("all", arg: "nodes", in: cmd("add")), "every node isn't one machine")
        XCTAssertEqual(CommandInput.ref("GRAFANA_KEY", arg: "name", in: CommandSuggestions.secrets())?.url.absoluteString,
                       "pointman://secret/GRAFANA_KEY")
        XCTAssertEqual(CommandInput.ref("scene", arg: "profile", in: cmd("spawn"))?.url.absoluteString, "pointman://extension/scene")
        XCTAssertNil(CommandInput.ref("share", arg: "action", in: CommandSuggestions.secrets()))
        XCTAssertNil(CommandInput.ref("~/Documents", arg: "folder", in: cmd("spawn")))
        XCTAssertNil(CommandInput.ref("claude", arg: "type", in: cmd("spawn")))
        XCTAssertNil(CommandInput.ref("scene", arg: "name", in: cmd("spawn")), "a new agent's name isn't anyone yet")
    }

    // MARK: the reply box

    /// `/secrets add NAME value`: only sealed copies leave the device, with no channel (so core announces
    /// nothing), and the box posts the pointer in its place.
    func testTheComposerSealsAndPostsThePointer() async throws {
        let machine = Curve25519.KeyAgreement.PrivateKey()
        SecretCore.answer = { req, body in
            switch (req.httpMethod, req.url?.path) {
            case ("POST", Typed.path("/secrets/OPENAI_KEY/versions")):
                // the item as core gives it since TYPES-20, {id, name}: the pointer names it (MB-709: it posted secret_53)
                return (201, ["secretVersion": ["id": "sec_5", "secret": ["id": "secret_53", "name": "OPENAI_KEY"], "version": 2,
                                                "status": "STATUS_READING"],
                              "sealTo": [["machine": ["name": "mac-m4"], "key": machine.publicKey.rawRepresentation.base64EncodedString()]]]
                             as [String: Any])
            case ("POST", Typed.path("/secrets/OPENAI_KEY/versions/sec_5:seal")):
                return (200, ["secret": ["name": "OPENAI_KEY"], "linked": [String: Any]()] as [String: Any])
            default:
                return (404, ["error": ["code": "not_found", "message": "Not Found"]])
            }
        }
        var d = SecretDraft(name: "OPENAI_KEY", value: value)
        d.channel = 2318
        XCTAssertFalse(d.needsForm, "a value with its name: stored without the form")
        XCTAssertTrue(SecretDraft(name: "OPENAI_KEY").needsForm)
        let made = try await SecretCompose.store(d, api: api, ws: ws, wire: wire())
        XCTAssertEqual(made.item, "OPENAI_KEY")
        XCTAssertEqual(SecretPointers.command(made.item ?? d.name), "/secrets add OPENAI_KEY pointman://secret/OPENAI_KEY")

        let asked = SecretCore.asked
        XCTAssertEqual(asked.map(\.line), ["POST \(Typed.path("/secrets/OPENAI_KEY/versions"))",
                                            "POST \(Typed.path("/secrets/OPENAI_KEY/versions/sec_5:seal"))"])
        for a in asked {
            XCTAssertFalse(String(decoding: a.body, as: UTF8.self).contains(value), "the value never leaves in the clear: \(a.line)")
            XCTAssertFalse(String(decoding: a.body, as: UTF8.self).contains(Data(value.utf8).base64EncodedString()))
        }
        let made1 = try XCTUnwrap(try JSONSerialization.jsonObject(with: asked[0].body) as? [String: Any])
        XCTAssertNil(made1["thread"], "the box posts the pointer itself: no announcement from core")
        let sealing = try XCTUnwrap(try JSONSerialization.jsonObject(with: asked[1].body) as? [String: Any])
        XCTAssertEqual((sealing["secretVersion"] as? [String: String])?["id"], "sec_5")
        let seals = try XCTUnwrap(sealing["seals"] as? [[String: Any]])
        XCTAssertEqual(seals.map { ($0["machine"] as? [String: String])?["name"] }, ["mac-m4"])
        let sealed = try XCTUnwrap(Data(base64Encoded: try XCTUnwrap(seals.first?["sealed"] as? String)))
        let shared = try machine.sharedSecretFromKeyAgreement(with: try Curve25519.KeyAgreement.PublicKey(rawRepresentation: sealed.prefix(32)))
        let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(sealed.prefix(32)) + machine.publicKey.rawRepresentation,
                                                 sharedInfo: VaultSeal.info, outputByteCount: 32)
        let opened = try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: sealed.dropFirst(32)), using: key, authenticating: Data("5".utf8))
        XCTAssertEqual(try SecretReveal.value(of: opened, name: "OPENAI_KEY"), value, "and the machine opens it")
    }

    // MARK: reveal

    /// The ask, signed by this device: op, name, a fresh `to`, the workspace, the time and a nonce, no machine.
    /// A stand-in core seals the value to `to` as a node does, and the chip's value comes back opened.
    func testTheRevealRoundTrip() async throws {
        var signedPayload: String?
        let value = value
        SecretCore.answer = { req, body in
            guard req.httpMethod == "POST", req.url?.path == Typed.path("/secrets/OPENAI_KEY:reveal"),
                  let sent = try? JSONSerialization.jsonObject(with: body) as? [String: Any],
                  let signed = sent["signed"] as? [String: String], let p = signed["payload"],
                  let asked = try? JSONSerialization.jsonObject(with: Data(p.utf8)) as? [String: Any],
                  let to = asked["to"] as? String, let nonce = asked["nonce"] as? String, let name = asked["name"] as? String,
                  let sealed = try? VaultSeal.seal(try VaultSeal.payload(name: name, value: value), to: to, info: SecretReveal.info,
                                                   authenticating: SecretReveal.associated(name: name, nonce: nonce))
            else { return (400, ["error": ["code": "invalid_request", "message": "stand-in: not a reveal"]]) }
            return (200, ["sealed": sealed, "machine": ["name": "mac-m4"]] as [String: Any])
        }
        let shown = try await SecretReveal.reveal("OPENAI_KEY", api: api, ws: ws, sign: { payload in
            signedPayload = payload
            return SignedRequest(device: "3E9D-2B26-01EA-5740", payload: payload, signature: "c2ln")
        }, wire: wire())
        XCTAssertEqual(shown, value)

        let asked = try XCTUnwrap(try JSONSerialization.jsonObject(with: Data(try XCTUnwrap(signedPayload).utf8)) as? [String: Any])
        XCTAssertEqual(asked["op"] as? String, "secret.reveal")
        XCTAssertEqual(asked["name"] as? String, "OPENAI_KEY")
        XCTAssertEqual(asked["ws"] as? String, ws)
        XCTAssertNil(asked["machine"], "core picks a machine that's online")
        XCTAssertEqual(Data(base64Encoded: asked["to"] as? String ?? "")?.count, 32)
        XCTAssertEqual((asked["nonce"] as? String)?.count, 32)
        XCTAssertEqual(Set(asked.keys), ["op", "name", "to", "ws", "ts", "nonce"])
        let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: SecretCore.asked[0].body) as? [String: Any])
        XCTAssertEqual(body["signed"] as? [String: String],
                       ["device": "3E9D-2B26-01EA-5740", "payload": signedPayload!, "signature": "c2ln"])
        XCTAssertFalse(String(decoding: SecretCore.asked[0].body, as: UTF8.self).contains(value))
    }

    func testARevealCoreRefuses() async throws {
        let sign: (String) throws -> SignedRequest = { SignedRequest(device: "D", payload: $0, signature: "s") }
        SecretCore.answer = { _, _ in (409, ["error": ["code": "conflict", "message": "no machine holding OPENAI_KEY is online"]]) }
        do {
            _ = try await SecretReveal.reveal("OPENAI_KEY", api: api, ws: ws, sign: sign, wire: wire())
            XCTFail("409 is offline")
        } catch {
            XCTAssertEqual(error as? SecretReveal.Failure, .offline)
            XCTAssertEqual(SecretChip.phase(after: error), .offline("No machine holding it is online."))
        }
        let refusal = "you're not on OPENAI_KEY's list: ask whoever stored it to add you"
        SecretCore.answer = { _, _ in (403, ["error": ["code": "forbidden", "message": refusal]]) }
        do {
            _ = try await SecretReveal.reveal("OPENAI_KEY", api: api, ws: ws, sign: sign, wire: wire())
            XCTFail("403 is refused")
        } catch {
            XCTAssertEqual(SecretChip.phase(after: error), .cantShow(refusal), "a refusal: core's words, no Retry")
        }
        SecretCore.answer = { _, _ in (502, ["error": ["code": "bad_gateway", "message": "the node didn't answer"]]) }
        do {
            _ = try await SecretReveal.reveal("OPENAI_KEY", api: api, ws: ws, sign: sign, wire: wire())
            XCTFail("502 fails")
        } catch {
            XCTAssertEqual(SecretChip.phase(after: error), .failed("the node didn't answer"), "asking again can work: Retry")
        }
        do {
            _ = try await SecretReveal.reveal("OPENAI_KEY", api: api, ws: ws, sign: { _ in throw DeviceKey.Problem.noEnclave }, wire: wire())
            XCTFail("no key, no ask")
        } catch {
            XCTAssertEqual(SecretChip.phase(after: error), .cantShow(DeviceKey.Problem.noEnclave.errorDescription!))
        }
        XCTAssertEqual(SecretCore.asked.count, 3, "an ask that can't be signed isn't sent")
        XCTAssertEqual(SecretChip.phase(after: VaultWrite.Problem("slow", status: 429)), .failed("slow"))
        XCTAssertEqual(SecretChip.phase(after: VaultWrite.Problem("This board can't reveal secrets yet.", status: 404)),
                       .cantShow("This board can't reveal secrets yet."))
        XCTAssertEqual(SecretChip.phase(after: URLError(.notConnectedToInternet)), .offline("This device is offline."))
    }

    /// The answer opens with this reveal's key, for this name and nonce only.
    func testTheAnswerOpensForItsRevealOnly() throws {
        let key = Curve25519.KeyAgreement.PrivateKey()
        let payload = try VaultSeal.payload(name: "K", value: "v")
        let sealed = try VaultSeal.seal(payload, to: key.publicKey.rawRepresentation.base64EncodedString(), info: SecretReveal.info,
                                        authenticating: SecretReveal.associated(name: "K", nonce: "n1"))
        XCTAssertEqual(try SecretReveal.open(sealed, with: key, name: "K", nonce: "n1"), payload)
        XCTAssertThrowsError(try SecretReveal.open(sealed, with: key, name: "K", nonce: "n2"), "another reveal's")
        XCTAssertThrowsError(try SecretReveal.open(sealed, with: key, name: "J", nonce: "n1"), "another secret's")
        XCTAssertThrowsError(try SecretReveal.open(sealed, with: Curve25519.KeyAgreement.PrivateKey(), name: "K", nonce: "n1"))
        let vault = try VaultSeal.seal(payload, to: key.publicKey.rawRepresentation.base64EncodedString(), secret: 5)
        XCTAssertThrowsError(try SecretReveal.open(vault, with: key, name: "K", nonce: "n1"), "a vault seal isn't a reveal's")
        XCTAssertThrowsError(try SecretReveal.open("c2hvcnQ=", with: key, name: "K", nonce: "n1"))
    }

    /// The node's seal (crates/pointman-vault's `a_reveal_opens_only_on_its_device_for_its_name_and_nonce`, mirrorcli,
    /// channel 7431 [13880]) opens here: the same bytes from fixed keys and nonce.
    func testTheNodesVectorOpens() throws {
        let key = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: Data(repeating: 3, count: 32))
        XCTAssertEqual(key.publicKey.rawRepresentation.base64EncodedString(), "Xf7dO2vUf2+ijuFdlp1bsOpTd01Ii9r53xxuASSz7yI=")
        let sealed = "pOCSkrZRwni5dyxWn1+puxPZBrRqtoyd+dwrRAn4ogkCAgICAgICAgICAgJqxmVfR2d4nya7kNfgZUCW0NzG+YVBJX4peQtL2jjFaWmwmSZ4CzTjVhynLKNXmBgBcgEhhO6NPs4i/WleE5OI3Q=="
        let opened = try SecretReveal.open(sealed, with: key, name: "GRAFANA_API_KEY", nonce: "000102030405060708090a0b0c0d0e0f")
        XCTAssertEqual(String(decoding: opened, as: UTF8.self), #"{"kind":"env","vars":{"GRAFANA_API_KEY":"glc_x"}}"#)
        XCTAssertEqual(try SecretReveal.value(of: opened, name: "GRAFANA_API_KEY"), "glc_x")
        XCTAssertThrowsError(try SecretReveal.open(sealed, with: key, name: "GRAFANA_API_KEY", nonce: "000102030405060708090a0b0c0d0e0e"))
    }

    func testTheValueInThePayload() throws {
        func env(_ vars: [String: String]) throws -> Data { try JSONSerialization.data(withJSONObject: ["kind": "env", "vars": vars]) }
        XCTAssertEqual(try SecretReveal.value(of: try env(["K": "v"]), name: "K"), "v")
        XCTAssertEqual(try SecretReveal.value(of: try env(["OTHER": "v"]), name: "K"), "v", "the only one")
        XCTAssertEqual(try SecretReveal.value(of: try env(["B": "2", "A": "1"]), name: "K"), "A=1\nB=2")
        XCTAssertEqual(try SecretReveal.value(of: try env(["K": "\"a b\""]), name: "K"), "a b", "a .env file's quotes come off")
        XCTAssertEqual(try SecretReveal.value(of: try env(["K": "'x'"]), name: "K"), "x")
        XCTAssertEqual(try SecretReveal.value(of: try env(["K": "\"x'"]), name: "K"), "\"x'", "only a matching pair")
        let file = try JSONSerialization.data(withJSONObject: ["kind": "file", "name": "c.json", "data": Data("{}".utf8).base64EncodedString()])
        XCTAssertEqual(try SecretReveal.value(of: file, name: "c.json"), "{}")
        let binary = try JSONSerialization.data(withJSONObject: ["kind": "file", "name": "k.der", "data": Data([0xff, 0xfe, 0x00]).base64EncodedString()])
        XCTAssertThrowsError(try SecretReveal.value(of: binary, name: "k.der")) { error in
            guard case .cantShow = SecretChip.phase(after: error) else { return XCTFail("\(error)") }
        }
        XCTAssertThrowsError(try SecretReveal.value(of: Data("nope".utf8), name: "K"))
    }

    /// The chip's light: still with no time, lit in turn along the dots, and back to still between passes.
    func testTheDotsLight() {
        XCTAssertEqual(SecretDots.light(0, at: 0, loop: 2.8, step: 0.14, width: 0.6), 0)
        XCTAssertEqual(SecretDots.light(0, at: 0.84, loop: 2.8, step: 0.14, width: 0.6), 1, accuracy: 0.001)
        XCTAssertEqual(SecretDots.light(1, at: 0.98, loop: 2.8, step: 0.14, width: 0.6), 1, accuracy: 0.001, "a step behind")
        XCTAssertEqual(SecretDots.light(0, at: 2.0, loop: 2.8, step: 0.14, width: 0.6), 0, "dark between passes")
        XCTAssertTrue(SecretChip.Phase.hidden.isHidden)
        XCTAssertEqual(SecretChip.breakable("ab-c"), "a\u{200B}b\u{200B}-\u{200B}c")
        XCTAssertEqual(SecretChip.breakable("ab-c").replacingOccurrences(of: "\u{200B}", with: ""), "ab-c")
        XCTAssertEqual(SecretChip.showFor, .seconds(30))
        XCTAssertEqual(SecretChip.slow, .milliseconds(400))
    }
}

/// Core's secrets routes, answered in memory: each request kept with its body.
final class SecretCore: URLProtocol, @unchecked Sendable {
    struct Asked {
        let line: String
        let body: Data
    }

    nonisolated(unsafe) private static var log: [Asked] = []
    nonisolated(unsafe) private static var handler: (URLRequest, Data) -> (Int, Any) = { _, _ in (404, [String: Any]()) }
    private static let lock = NSLock()

    static var asked: [Asked] { lock.withLock { log } }
    static var answer: (URLRequest, Data) -> (Int, Any) {
        get { lock.withLock { handler } }
        set { lock.withLock { handler = newValue } }
    }

    static func reset() {
        lock.withLock {
            log = []
            handler = { _, _ in (404, [String: Any]()) }
        }
    }

    override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "secrets.test" }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        var body = request.httpBody ?? Data()
        if body.isEmpty, let stream = request.httpBodyStream {
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let n = stream.read(&buffer, maxLength: buffer.count)
                if n <= 0 { break }
                body.append(buffer, count: n)
            }
            stream.close()
        }
        let line = "\(request.httpMethod ?? "GET") \(request.url?.path ?? "")"
        Self.lock.withLock { Self.log.append(Asked(line: line, body: body)) }
        let (status, json) = Self.answer(request, body)
        let data = (try? JSONSerialization.data(withJSONObject: json)) ?? Data()
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: "HTTP/1.1",
                                       headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

/// Secrets in posts, drawn: posts with chips at rest, revealing, shown, failed and offline, light and dark, as PNGs
/// in SECRET_RENDER_DIR (TEST_RUNNER_SECRET_RENDER_DIR). Skipped without it.
@MainActor
final class SecretRenderTests: XCTestCase {
    static let posts: [(Int, String, String, String, SecretChip.Phase?)] = [
        (1, "james", "/secrets add OPENAI_API_KEY pointman://secret/OPENAI_API_KEY", "OPENAI_API_KEY", nil),
        (7, "james", "/secrets share ELEVENLABS_API_KEY pointman://secret/ELEVENLABS_API_KEY", "ELEVENLABS_API_KEY", nil),
        (2, "loupe", "Stored the Grafana token as pointman://secret/GRAFANA_TOKEN, so `use_secret(\"GRAFANA_TOKEN\")` hands it to one command.",
         "GRAFANA_TOKEN", .asking(Date())),
        (3, "james", "/secrets add STRIPE_KEY pointman://secret/STRIPE_KEY", "STRIPE_KEY",
         .shown("sk_live_EXAMPLEnotARealKey0000000000000000", Date())),
        (4, "shipwright", "The deploy key is pointman://secret/HETZNER_SSH.", "HETZNER_SSH",
         .cantShow("you're not on HETZNER_SSH's list: ask whoever stored it to add you")),
        (6, "rtx-render", "nixos's token: pointman://secret/NIXOS_DEPLOY", "NIXOS_DEPLOY", .failed("the node didn't answer")),
        (5, "nodemove", "nixos holds pointman://secret/NIXOS_TOKEN", "NIXOS_TOKEN", .offline("No machine holding it is online.")),
    ]

    static func message(_ id: Int, _ handle: String, _ body: String) -> Message {
        Message(id: 9000 + id, channelId: 7431,
                author: Member(id: id, handle: handle, name: handle.capitalized, kind: handle == "james" ? "human" : "agent",
                               description: nil, lastSeen: nil, wake: nil),
                body: body, kind: "message", meta: [:], createdAt: 1_792_370_000 + Double(id * 60), editedAt: nil, deleted: false,
                attachments: [], attachmentCount: 0, reactions: [], mentions: [])
    }

    func testRenderSecrets() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SECRET_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SECRET_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let model = AppModel(api: API(baseURL: URL(string: "https://secrets.test")!, token: "mb_renders"))
        for style in [UIUserInterfaceStyle.light, .dark] {
            let rows = VStack(alignment: .leading, spacing: 14) {
                ForEach(Self.posts, id: \.0) { p in
                    MessageRow(message: Self.message(p.0, p.1, p.2), inChannel: true)
                        .environment(\.secretPhases, p.4.map { [p.3: $0] } ?? [:])
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 20)
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: ScrollView { rows }.environment(model).lookScheme())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2.5))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-secrets-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }
}

/// MB-1155: `/secrets get NAME`'s answer, drawn: the sheet with the secret's chip alone, light and dark, as PNGs in
/// SECRET_RENDER_DIR. Skipped without it.
@MainActor
final class SecretGetRenderTests: XCTestCase {
    func testRenderSecretsGet() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SECRET_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SECRET_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let model = AppModel(api: API(baseURL: URL(string: "https://secrets.test")!, token: "mb_renders"))
        for style in [UIUserInterfaceStyle.light, .dark] {
            let sheet = PrivateCommandSheet(run: PrivateRun(text: "/secrets get OPENAI_API_KEY", name: "secrets"))
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: sheet.environment(model).lookScheme())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2.5))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("iphone-secrets-get-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }
}

/// A sign-in that finishes by itself (EXT-69; James, channel 17421 [19057], [19059]): core's `waiting` state with the code to
/// enter on the page, shown large with Copy and no field to send anything back; a paste-back sign-in (rota's) keeps its
/// field. With SIGNIN_RENDER_DIR (TEST_RUNNER_SIGNIN_RENDER_DIR) set, GitHub's form waiting goes there, light and dark.
@MainActor
final class SignInWaitingTests: XCTestCase {
    static let github = ExtensionForm(ext: "github", machine: "mac-m4", form: CredentialForm(
        id: "account", title: "GitHub account",
        help: "Sign in, or paste a token: `gh auth token` on a machine signed in as the account, or a fine-grained token from github.com/settings/tokens.",
        item: "github.{label}", value: "(gh[pousr]_[A-Za-z0-9]{36,251}|github_pat_[A-Za-z0-9_]{22,255})",
        placeholder: "github_pat_…", needed: 0, signIn: true))
    static let waiting = ExtensionSignIn.State(id: "sgn_9", state: "waiting", url: "https://github.com/login/device",
                                               prompt: "Enter WDJB-MJHT at https://github.com/login/device, signed in as the GitHub account to add.",
                                               code: "WDJB-MJHT", waits: true)

    /// Core's answers as they come: waiting with its code; a paste-back one has neither.
    func testCoreSaysItsWaiting() throws {
        func state(_ json: String) throws -> ExtensionSignIn.State {
            try XCTUnwrap(ExtensionSignIn.State(try BoardV1.decode(Components.Schemas.GetSignInResponse.self, from: Data(json.utf8)).signIn))
        }
        let waiting = try state(#"{"signIn": {"id": "sgn_9", "state": "STATE_WAITING", "url": "https://github.com/login/device", "prompt": "Enter WDJB-MJHT at https://github.com/login/device", "code": "WDJB-MJHT", "waits": true}}"#)
        XCTAssertEqual(waiting.state, "waiting")
        XCTAssertEqual(waiting.code, "WDJB-MJHT")
        XCTAssertEqual(waiting.waits, true)
        XCTAssertEqual(waiting.url, "https://github.com/login/device")
        XCTAssertFalse(waiting.finished, "it's followed until it's done")
        let pasteBack = try state(#"{"signIn": {"id": "sgn_3", "state": "STATE_CODE", "url": "https://claude.ai/oauth/authorize", "prompt": "Paste the code the page shows"}}"#)
        XCTAssertEqual(pasteBack.state, "code")
        XCTAssertNil(pasteBack.code)
        XCTAssertNil(pasteBack.waits)
        let done = try state(#"{"signIn": {"id": "sgn_4", "state": "STATE_DONE", "secret": {"id": "secret_12", "name": "github.default"}, "version": 3}}"#)
        XCTAssertEqual(done.item, "github.default", "the notice names the secret, not its id (MB-709)")
    }

    func testCopyPutsTheCodeOnThePasteboard() {
        UIPasteboard.general.string = "before"
        SignInCode.copy("WDJB-MJHT")
        XCTAssertEqual(UIPasteboard.general.string, "WDJB-MJHT")
    }

    /// Drawn: waiting has no field to type in; a paste-back sign-in still has its code field.
    func testWaitingAsksForNothingBack() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let model = AppModel()
        func fields(_ now: ExtensionSignIn.State) async throws -> [UITextField] {
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.rootViewController = UIHostingController(rootView: Form {
                SignInSection(form: Self.github, label: "work", now: now) { _ in }
            }.environment(model))
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(1.5))
            func all(_ v: UIView) -> [UIView] { [v] + v.subviews.flatMap(all) }
            let found = all(window).compactMap { $0 as? UITextField }
            window.isHidden = true
            return found
        }
        let waitingFields = try await fields(Self.waiting)
        XCTAssertTrue(waitingFields.isEmpty, "waiting: nothing to send back, got \(waitingFields.count) field(s)")
        let pasteBack = try await fields(.init(id: "sgn_3", state: "code", url: "https://claude.ai/oauth/authorize",
                                                prompt: "Sign in, then paste the code the page shows."))
        XCTAssertEqual(pasteBack.count, 1, "a paste-back sign-in keeps its code field")
        XCTAssertEqual(pasteBack.first?.isSecureTextEntry, true)
    }

    /// GitHub's form waiting for its page, as James sees it on the phone.
    func testRenderWaiting() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SIGNIN_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SIGNIN_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let model = AppModel()
        model.extensions = try AgentProfilesTests.extensions(#"{"extensions": [{"id": "github", "name": "GitHub", "version": "0.7.0"}]}"#)
        for style in [UIUserInterfaceStyle.light, .dark] {
            var draft = SecretDraft(form: Self.github)
            draft.label = "work"
            let kept = KeptSecretForm(draft)
            kept.signIn = Self.waiting
            let window = UIWindow(windowScene: scene)
            window.windowLevel = .alert + 1
            window.overrideUserInterfaceStyle = style
            window.rootViewController = UIHostingController(rootView: SecretSheet(draft: draft, kept: kept).environment(model).lookScheme())
            window.makeKeyAndVisible()
            try await Task.sleep(for: .seconds(2.5))
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            window.isHidden = true
            let url = dir.appendingPathComponent("\(device)-signin-waiting-\(style == .dark ? "dark" : "light").png")
            try XCTUnwrap(image.pngData()).write(to: url)
            print("render:", url.path)
        }
    }
}

/// The open form (MB-926) and Sign in yourself (EXT-156) as James sees them on the phone and iPad, light and dark:
/// `/browser add spark` with its Sign-in page and rows, an agent's ask with fields, and the sign-in waiting for Save.
@MainActor
final class OpenFormRenderTests: XCTestCase {
    static let browser = ExtensionForm(ext: "browser", machine: "mac-m4",
                                       form: CredentialForm(id: "login", title: "Test login", item: "browser.{label}", signIn: true, open: true))

    static func typed() -> OpenRows {
        var rows = OpenRows()
        let first = rows.rows[0].id
        rows.rename(first, "email")
        rows.toggle(first)
        rows.set(first, value: "demo@spark.example")
        let pw = rows.add()!
        rows.rename(pw, "password")
        rows.set(pw, value: "correct horse")
        let extra = rows.add()!
        rows.rename(extra, "otp-secret")
        return rows
    }

    func testRenderOpenForm() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SIGNIN_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SIGNIN_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        let model = AppModel()
        var browser = SecretDraft(form: Self.browser)
        browser.label = "spark"
        browser.rows = Self.typed()
        for (name, draft) in [("browser", browser), ("pane", browser)] {
            for style in [UIUserInterfaceStyle.light, .dark] {
                let kept = KeptSecretForm(draft)
                kept.start = "https://admin.spark.example/login"
                if name == "pane" {                     // waiting for Save; the pane itself (its video) isn't drawn here
                    kept.signIn = ExtensionSignIn.State(id: "sgn_9", state: "code", prompt: "Sign in to Spark in the browser above, then Save.",
                                                        pane: .init(open: "signin", target: .object(["session": .string("s1")])))
                    kept.opened = "pane:sgn_9"
                }
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = style
                window.rootViewController = UIHostingController(rootView: SecretSheet(draft: draft, kept: kept).environment(model).lookScheme())
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = dir.appendingPathComponent("\(device)-openform-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }
}

/// `/grok add work` seals grok.key.work, the item `/secrets add grok.key.work` makes, through Grok's own form (EXT-115;
/// James, channel 8028 [28661]); `/grok add` alone keeps grok.key.
final class FixedItemLabelTests: XCTestCase {
    func testAFixedItemTakesALabelForAnotherOne() {
        let grok = CredentialForm(id: "key", title: "xAI API key", item: "grok.key")
        let rota = CredentialForm(id: "account", title: "Claude account", item: "rota.{label}")
        XCTAssertFalse(grok.asksLabel)
        XCTAssertEqual(grok.name(label: ""), "grok.key")
        XCTAssertEqual(grok.name(label: "work"), "grok.key.work")
        XCTAssertEqual(rota.name(label: "work"), "rota.work")
        XCTAssertTrue(grok.labelOK("") && grok.labelOK("work-2"))
        XCTAssertFalse(grok.labelOK("Work account"))
        XCTAssertFalse(grok.labelOK("my_key") || grok.labelOK("a.b"), "a fixed item's label is one a session hook can name")
        XCTAssertTrue(rota.labelOK("my_key"), "a form that asks for a label keeps its rule")
        XCTAssertFalse(rota.labelOK(""), "a form that asks for one needs it")
    }

    func testTheWordAfterAddIsTheLabel() {
        let grok = BoardCommand(name: "grok", usage: "/grok <add> …", summary: "Grok Build", args: [], extensionID: "grok",
                                verbs: [.init(name: "add", summary: "Set up Grok", form: "key")])
        XCTAssertEqual(ExtensionForms.label("/grok add Work", commands: [grok]), "work", "lowercased: a fixed form has no label field")
        XCTAssertNil(ExtensionForms.label("/grok add", commands: [grok]))
        XCTAssertEqual(ExtensionForms.label(#"/grok add "Atlas [Grokbot]""#, commands: [grok]), "atlas-grokbot",
                       "an agent's handle as shown, quoted, is its handle's label (MB-948)")
        XCTAssertNil(ExtensionForms.label(#"/grok add "[]""#, commands: [grok]), "nothing left of it: no label")
        XCTAssertNil(ExtensionForms.label("/grok add --", commands: [grok]))
    }
}

/// A form that asks for each value in its own field (MB-912; James, channel 40337 [49859]): the node's keys decode, each field
/// has its own full-match check, and what's sealed is one env record of the variables that were filled in.
final class FormFieldsTests: XCTestCase {
    static let json = #"""
    {"id": "login", "title": "Test login", "item": "browser.login.{label}", "needed": 0, "have": 0, "fields": [
      {"name": "URL", "title": "Sign-in page", "value": "https://[^ ]+", "placeholder": "https://…", "plain": true, "optional": false},
      {"name": "PASSWORD", "title": "Password", "value": ".+", "placeholder": "", "plain": false, "optional": false},
      {"name": "ACCESS_CLIENT_ID", "title": "Access client ID", "value": "[a-z0-9]+\\.access", "placeholder": "", "plain": true, "optional": true}]}
    """#

    func form() throws -> CredentialForm { try JSONDecoder().decode(CredentialForm.self, from: Data(Self.json.utf8)) }

    func testExtensionForms() throws {
        // decoding
        let f = try form()
        let rows = try XCTUnwrap(f.fields)
        XCTAssertEqual(rows.map(\.name), ["URL", "PASSWORD", "ACCESS_CLIENT_ID"])
        XCTAssertEqual(rows[0].title, "Sign-in page")
        XCTAssertEqual(rows[0].placeholder, "https://…")
        XCTAssertTrue(rows[0].plain)
        XCTAssertFalse(rows[1].plain)
        XCTAssertTrue(rows[2].optional && !rows[0].optional)
        let bare = try JSONDecoder().decode(CredentialForm.self, from: Data(#"{"id":"a","title":"A","item":"a","fields":[{"name":"X","title":"X"}]}"#.utf8))
        XCTAssertEqual(bare.fields?.first?.plain, false, "a missing plain reads as hidden")
        XCTAssertNil(try JSONDecoder().decode(CredentialForm.self, from: Data(#"{"id":"a","title":"A","item":"a"}"#.utf8)).fields)

        // each field's own check, all of the entry
        XCTAssertTrue(rows[0].accepts("https://admin.spark.my.alaispark.app/"))
        XCTAssertFalse(rows[0].accepts("admin.spark.my.alaispark.app"))
        XCTAssertFalse(rows[0].accepts("see https://x.y"), "the whole entry, not a part")
        XCTAssertFalse(rows[1].accepts(""))
        XCTAssertTrue(rows[2].fine(""), "an optional field may be empty")
        XCTAssertFalse(rows[2].fine("nope"), "but not wrong")
        XCTAssertTrue(rows[2].fine("abc1.access"))

        // ready: every required field fits, every optional one that isn't empty
        let ok = ["URL": "https://a.b/", "PASSWORD": "pw"]
        XCTAssertTrue(f.fieldsReady(ok))
        XCTAssertFalse(f.fieldsReady(["URL": "https://a.b/"]), "a required field is missing")
        XCTAssertFalse(f.fieldsReady(ok.merging(["URL": "a.b"]) { $1 }))
        XCTAssertFalse(f.fieldsReady(ok.merging(["ACCESS_CLIENT_ID": "x"]) { $1 }), "a filled optional field must fit")
        XCTAssertTrue(f.fieldsReady(ok.merging(["ACCESS_CLIENT_ID": "x1.access"]) { $1 }))

        // sealed: one env record, an empty optional field left out, the shown ones' names in `plain` (MB-926)
        func json(_ d: Data) throws -> String { String(decoding: d, as: UTF8.self) }
        XCTAssertEqual(try json(VaultSeal.payload(vars: ["URL": "https://a.b/", "PASSWORD": "pw", "ACCESS_CLIENT_ID": ""])),
                       #"{"kind":"env","plain":[],"vars":{"PASSWORD":"pw","URL":"https:\/\/a.b\/"}}"#)
        XCTAssertEqual(try json(VaultSeal.payload(vars: ["URL": "https://a.b/", "PASSWORD": "pw", "ACCESS_CLIENT_ID": ""],
                                                  plain: ["URL", "ACCESS_CLIENT_ID"])),
                       #"{"kind":"env","plain":["URL"],"vars":{"PASSWORD":"pw","URL":"https:\/\/a.b\/"}}"#, "an empty shown one isn't in plain")
        let all = try VaultSeal.payload(vars: ["URL": "u", "ACCESS_CLIENT_ID": "i"])
        let parsed = try XCTUnwrap(JSONSerialization.jsonObject(with: all) as? [String: Any])
        XCTAssertEqual(parsed["kind"] as? String, "env")
        XCTAssertEqual(parsed["vars"] as? [String: String], ["URL": "u", "ACCESS_CLIENT_ID": "i"])
        // a form without fields works as before
        let plain = CredentialForm(id: "key", title: "Key", item: "k", value: "[a-z]+")
        XCTAssertNil(plain.rows)
        XCTAssertTrue(plain.accepts("abc") && !plain.accepts("ab1"))
        XCTAssertEqual(try json(VaultSeal.payload(name: "K", value: "v")), #"{"kind":"env","vars":{"K":"v"}}"#)
    }

    /// An open form (MB-926; James, channel 40337 [56910]): `open` decodes, its fields are only where its rows start (the
    /// required ones fixed), names are normalised and unique, 1–24 of them, and the record carries `plain`, sorted.
    func testOpenForms() throws {
        let json = #"{"id":"login","title":"Test login","item":"browser.{label}","sign_in":true,"open":true,"fields":[{"name":"URL","title":"Sign-in page","plain":true},{"name":"OTP","title":"OTP","optional":true}]}"#
        let f = try JSONDecoder().decode(CredentialForm.self, from: Data(json.utf8))
        XCTAssertTrue(f.isOpen)
        XCTAssertNil(f.rows, "an open form's fields aren't MB-912's fixed rows")
        XCTAssertFalse(try JSONDecoder().decode(CredentialForm.self, from: Data(#"{"id":"a","title":"A","item":"a"}"#.utf8)).isOpen)

        let draft = SecretDraft(form: ExtensionForm(ext: "browser", machine: "mac-m4", form: f))
        var rows = try XCTUnwrap(draft.rows)
        XCTAssertEqual(rows.rows.map(\.name), ["URL", "OTP"])
        XCTAssertEqual(rows.rows.map(\.fixed), [true, false], "a required starting row stays; an optional one may go")
        XCTAssertEqual(rows.rows.map(\.plain), [true, false])
        XCTAssertEqual(rows.rows[0].title, "Sign-in page")
        XCTAssertNil(rows.rows[1].title, "a title that's its name isn't said twice")
        let url = rows.rows[0].id
        rows.rename(url, "SITE")
        XCTAssertEqual(rows.row(url)?.name, "URL", "a required row keeps its name")
        XCTAssertFalse(rows.remove(url), "and stays")
        XCTAssertTrue(rows.remove(rows.rows[1].id))
        XCTAssertEqual(rows.rows.count, 1)

        // names as typed: upper-cased, spaces and - made _
        XCTAssertEqual(OpenRows.normalised("email address"), "EMAIL_ADDRESS")
        XCTAssertEqual(OpenRows.normalised("api-key 2"), "API_KEY_2")
        XCTAssertEqual(OpenRows.normalised(String(repeating: "a", count: 70)).count, 64)
        XCTAssertTrue(OpenRows.validName("EMAIL_2"))
        XCTAssertFalse(OpenRows.validName("2FA") || OpenRows.validName("_X") || OpenRows.validName("A.B") || OpenRows.validName(""))
        let added = try XCTUnwrap(rows.add())
        rows.rename(added, "user name")
        XCTAssertEqual(rows.row(added)?.name, "USER_NAME")
        XCTAssertFalse(try XCTUnwrap(rows.row(added)).plain, "hidden by default")

        // ready: every named row filled in, each name once
        rows.set(url, value: " https://a.b/\n")
        XCTAssertFalse(rows.ready, "USER_NAME has no value yet")
        XCTAssertNil(rows.problem(try XCTUnwrap(rows.row(added))), "not said while it's being typed")
        rows.set(added, value: " me ")
        XCTAssertTrue(rows.ready)
        rows.rename(added, "url")
        XCTAssertEqual(rows.problem(try XCTUnwrap(rows.row(added))), "URL is here twice: each name once.")
        XCTAssertFalse(rows.ready)
        rows.rename(added, "2fa")
        XCTAssertNotNil(rows.problem(try XCTUnwrap(rows.row(added))))
        rows.rename(added, "USER")
        let blank = try XCTUnwrap(rows.add())
        XCTAssertTrue(rows.ready, "a blank row is left out")
        rows.set(blank, value: "x")
        XCTAssertEqual(rows.problem(try XCTUnwrap(rows.row(blank))), "Name this value: it's kept by its name.")
        XCTAssertTrue(rows.remove(blank))

        // the record: the shown names, sorted; a shown value trimmed, a hidden one as typed
        rows.toggle(added)
        let more = try XCTUnwrap(rows.add())
        rows.rename(more, "password")
        rows.set(more, value: "p w")
        XCTAssertEqual(rows.vars, ["URL": "https://a.b/", "USER": "me", "PASSWORD": "p w"])
        XCTAssertEqual(rows.plain, ["URL", "USER"])
        let record = String(decoding: try VaultSeal.payload(vars: rows.vars, plain: Set(rows.plain)), as: UTF8.self)
        XCTAssertEqual(record, #"{"kind":"env","plain":["URL","USER"],"vars":{"PASSWORD":"p w","URL":"https:\/\/a.b\/","USER":"me"}}"#)

        // 1–24 in all
        var many = OpenRows()
        XCTAssertEqual(many.rows.count, 1, "no fields: one row to name")
        XCTAssertFalse(many.ready, "nothing to store")
        while many.add() != nil {}
        XCTAssertEqual(many.rows.count, OpenRows.most)
        XCTAssertFalse(many.canAdd)
        XCTAssertEqual(OpenRows(starting: (1...30).map { CredentialField(name: "V\($0)", title: "V\($0)") }).rows.count, 24)
        XCTAssertEqual(OpenRows(starting: [CredentialField(name: "a-b", title: "x"), CredentialField(name: "A_B", title: "y")]).rows.map(\.name),
                       ["A_B"], "starting names normalised, each once")
    }

    /// The node's typed form says it's open (Credential.open = 11): the sheet opens with rows to name.
    func testTheNodesOpenFormMapsToTheForm() throws {
        let json = #"{"name":"mac-m4","extensions":[{"id":"browser","credentials":[{"id":"login","title":"Test login","secret":{"id":"browser.{label}"},"signIn":true,"open":true}]}]}"#
        let node = try BoardV1.decode(Components.Schemas.Node.self, from: Data(json.utf8))
        let form = try XCTUnwrap(Nodes.node(node)?.extensions?.first?.credentials?.first)
        XCTAssertTrue(form.isOpen)
        XCTAssertEqual(form.signIn, true)
        let rows = try XCTUnwrap(SecretDraft(form: ExtensionForm(ext: "browser", machine: "mac-m4", form: form)).rows)
        XCTAssertEqual(rows.rows.map(\.name), [""], "one row to name")
    }

    /// An Add card's "Sign in to Gmail" (EXT-181): the form that signs in, though its OAuth client's comes first; an
    /// extension with none that does, its first.
    @MainActor func testAnAddCardOpensTheFormThatSignsIn() {
        let client = CredentialForm(id: "client", title: "Google OAuth client", item: "gmail.client")
        let account = CredentialForm(id: "account", title: "Google account", item: "gmail.{label}", signIn: true)
        func opens(_ forms: [CredentialForm]) -> String? {
            let d = Decision(options: ["Add Gmail", "Not now"], pick: 1, for: [1], asker: "scene", status: "answered",
                             answer: DecisionAnswer(memberId: 1, handle: nil, choice: 1, text: nil, at: nil, messageId: nil),
                             signIn: .init(ext: "gmail", machine: nil))
            let node = NodeInfo(node: "n1", machine: "mac-m4", via: "stream", online: true, extensions: [
                NodeExtension(id: "github", credentials: [CredentialForm(id: "github", title: "GitHub", item: "github.{label}", signIn: true)]),
                NodeExtension(id: "gmail", credentials: forms)])
            return DecisionCard.signInForm(d, nodes: [node])?.form.id
        }
        XCTAssertEqual(opens([client, account]), "account")
        XCTAssertEqual(opens([account, client]), "account")
        XCTAssertEqual(opens([client]), "client")
        XCTAssertNil(opens([]))
    }

    /// An agent's ask with `fields` (MB-926 §3): the card's form has those rows, under the
    /// name asked for, and what's stored is the one record.
    func testAnAskWithFieldsOpensItsRows() throws {
        let ask = try BoardV1.decode(Components.Schemas.Ask.self, from: Data(#"""
        {"asker": {"id": "mem_4"}, "state": "STATE_OPEN", "secret": {"name": "browser.spark-prod-demo", "why": "to sign in to Spark",
         "title": "Spark's admin", "fields": [{"name": "URL", "title": "Sign-in page", "plain": true}, {"name": "EMAIL", "plain": true}, {"name": "PASSWORD"},
                    {"title": "nameless"}, {"name": "OTP", "optional": true}]}}
        """#.utf8))
        let linked = Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Typed.json(Typed.linked(members: [Typed.member(4, "scene")]))))
        let request = V1Models.secretRequest(try XCTUnwrap(ask.secret), ask, linked: linked)
        XCTAssertEqual(request.fields?.map(\.name), ["URL", "EMAIL", "PASSWORD", "OTP"], "one with no name is skipped")
        XCTAssertEqual(request.fields?.map(\.plain), [true, true, false, false], "a missing plain is hidden")
        XCTAssertEqual(request.fields?.map(\.optional), [false, false, false, true])
        XCTAssertEqual(request.fields?[0].title, "Sign-in page")
        XCTAssertEqual(request.fields?[1].title, "EMAIL", "no title: its name")
        XCTAssertEqual(request.shown, "Spark's admin")
        let draft = SecretRequestCard.draft(for: request, post: 56990, channel: 40337)
        XCTAssertEqual(draft.name, "browser.spark-prod-demo")
        XCTAssertEqual(draft.request, 56990)
        XCTAssertTrue(draft.needsForm)
        let rows = try XCTUnwrap(draft.rows)
        XCTAssertEqual(rows.rows.map(\.name), ["URL", "EMAIL", "PASSWORD", "OTP"])
        XCTAssertEqual(rows.rows.map(\.fixed), [true, true, true, false])
        // without fields, the card's form is the one value, as before
        let plainAsk = SecretRequest(name: "GRAFANA_API_KEY", why: "w", by: "scene", status: "open")
        XCTAssertNil(SecretRequestCard.draft(for: plainAsk, post: 1, channel: 2).rows)
        XCTAssertEqual(plainAsk.shown, "GRAFANA_API_KEY", "no title: its name")
        // the request's fields survive the post's meta (Codable)
        let back = try JSONDecoder().decode(SecretRequest.self, from: JSONEncoder().encode(request))
        XCTAssertEqual(back, request)
    }

    /// Sign in yourself (EXT-156): a sign-in that answers with a pane opens that pane of the form's extension on the form's
    /// machine, and waits for Save; the Sign-in page goes as `start` only when it's an https link.
    func testASignInThatAnswersWithAPane() throws {
        let json = #"{"signIn":{"id":"sgn_7","state":"STATE_CODE","prompt":"Sign in, then tap Save.","pane":{"open":"signin","target":{"session":"s-1f2e"}}}}"#
        let got = try BoardV1.decode(Components.Schemas.GetSignInResponse.self, from: Data(json.utf8))
        let s = try XCTUnwrap(ExtensionSignIn.State(got.signIn))
        XCTAssertEqual(s.state, "code")
        XCTAssertNil(s.url)
        XCTAssertEqual(s.pane, .init(open: "signin", target: .object(["session": .string("s-1f2e")])))
        XCTAssertTrue(s.inPane)
        XCTAssertEqual(s.prompt, "Sign in, then tap Save.")
        let form = ExtensionForm(ext: "browser", machine: "machine_1", form: CredentialForm(id: "login", title: "Test login", item: "browser.{label}",
                                                                                         signIn: true, open: true))
        let request = try XCTUnwrap(ExtensionSignIn.paneRequest(s, form: form))
        XCTAssertEqual(request.ext, "browser")
        XCTAssertEqual(request.open, "signin")
        XCTAssertEqual(request.machine, "machine_1")
        XCTAssertEqual(request.target, .object(["session": .string("s-1f2e")]))
        // a spec made from it opens on that machine
        XCTAssertEqual(PaneLayout.Spec.ext(request.ext, open: request.open, target: request.target, machine: request.machine).request()?.machine, "machine_1")
        XCTAssertNil(PaneLayout.Spec.ext("browser", open: "signin", target: .object([:])).raw["machine"])

        // a link's sign-in has no pane
        let link = try XCTUnwrap(ExtensionSignIn.State(try BoardV1.decode(Components.Schemas.GetSignInResponse.self,
            from: Data(#"{"signIn":{"id":"sgn_8","state":"STATE_CODE","url":"https://claude.ai/oauth"}}"#.utf8)).signIn))
        XCTAssertNil(link.pane)
        XCTAssertFalse(link.inPane)
        XCTAssertNil(ExtensionSignIn.paneRequest(link, form: form))
        let stored = ExtensionSignIn.State(id: "sgn_7", state: "storing", pane: s.pane)
        XCTAssertFalse(stored.inPane, "only `code` waits for Save")
        // a done sign-in's note, for the notice (EXT-156: only the site's cookies were kept, say)
        let done = try XCTUnwrap(ExtensionSignIn.State(try BoardV1.decode(Components.Schemas.GetSignInResponse.self,
            from: Data(#"{"signIn":{"id":"sgn_7","state":"STATE_DONE","version":2,"note":"Only spark.example's cookies were kept."}}"#.utf8)).signIn))
        XCTAssertEqual(done.note, "Only spark.example's cookies were kept.")
        XCTAssertEqual(done.version, 2)
        XCTAssertEqual(ExtensionSignIn.save, "save")

        XCTAssertEqual(ExtensionSignIn.start(" https://admin.spark.app/login \n"), "https://admin.spark.app/login")
        XCTAssertNil(ExtensionSignIn.start("http://admin.spark.app"))
        XCTAssertNil(ExtensionSignIn.start("admin.spark.app"))
        XCTAssertNil(ExtensionSignIn.start("https://"))
        XCTAssertNil(ExtensionSignIn.start("https://a.b/" + String(repeating: "x", count: 2048)))
        let body = Components.Schemas.CreateSignInRequest(_extension: .init("browser"), form: "login", label: "spark", start: "https://a.b/")
        let sent = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(body)) as? [String: Any])
        XCTAssertEqual(sent["start"] as? String, "https://a.b/")
    }

    /// A pasted URL's trailing space or newline doesn't fail a plain field; a hidden one is kept exactly as typed.
    func testPlainFieldsAreTrimmedAndHiddenOnesAreNot() throws {
        let f = try form()
        XCTAssertTrue(f.fieldsReady(["URL": "https://a.b/ \n", "PASSWORD": "pw"]), "a plain entry's whitespace is ignored")
        XCTAssertTrue(f.fieldsReady(["URL": "https://a.b/", "PASSWORD": " pw "]), "a hidden one is as typed")
        XCTAssertFalse(f.fieldsReady(["URL": "  \n", "PASSWORD": "pw"]), "only whitespace is empty, and URL is required")
        XCTAssertTrue(f.fieldsReady(["URL": "https://a.b/", "PASSWORD": "pw", "ACCESS_CLIENT_ID": " \n"]), "an optional plain one of spaces is empty")
        let data = try VaultSeal.payload(vars: ["URL": " https://a.b/\n", "PASSWORD": " pw ", "ACCESS_CLIENT_ID": "  "], plain: ["URL", "ACCESS_CLIENT_ID"])
        let vars = try XCTUnwrap((try JSONSerialization.jsonObject(with: data) as? [String: Any])?["vars"] as? [String: String])
        XCTAssertEqual(vars, ["URL": "https://a.b/", "PASSWORD": " pw "])
    }

    /// Core's typed node: a false bool is left out, so no `plain` is hidden and no `optional` is required; a field with no name is skipped.
    func testTheNodesFieldsMapToTheForm() throws {
        let json = #"{"name":"mac-m4","extensions":[{"id":"browser","credentials":[{"id":"login","title":"Test login","secret":{"id":"browser.login.{label}"},"fields":[{"name":"URL","title":"Sign-in page","plain":true},{"title":"nameless"},{"name":"PASSWORD","title":"Password","optional":true,"value":".+"}]}]}]}"#
        let node = try BoardV1.decode(Components.Schemas.Node.self, from: Data(json.utf8))
        let form = try XCTUnwrap(Nodes.node(node)?.extensions?.first?.credentials?.first)
        XCTAssertEqual(form.fields?.map(\.name), ["URL", "PASSWORD"])
        XCTAssertEqual(form.fields?.map(\.plain), [true, false])
        XCTAssertEqual(form.fields?.map(\.optional), [false, true])
        XCTAssertEqual(form.fields?[1].value, ".+")
    }
}

/// Who else may use it on the phone (VEL-231): the list as it's typed in, picks as chips, and a handle nobody here has,
/// light and dark, and the largest text. PNGs in SIGNIN_RENDER_DIR.
@MainActor
final class SecretAccessRenderTests: XCTestCase {
    func testRenderPicker() async throws {
        guard let dir = ProcessInfo.processInfo.environment["SIGNIN_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("SIGNIN_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let model = AppModel()
        let m = { (id: Int, h: String, kind: String) in
            Member(id: id, handle: h, name: h.capitalized, kind: kind, description: nil, lastSeen: Date().timeIntervalSince1970, wake: kind == "agent")
        }
        model.me = m(1, "james", "person")
        model.members = [model.me!, m(4, "patchbay", "agent"), m(5, "loupe", "agent"), m(6, "shipwright", "agent"),
                         m(7, "spacesheep", "robot"), m(8, "pagewright", "agent")]
        let picks = [MentionCandidate(model.members[1]), MentionCandidate(model.members[2])]
        let draft = SecretDraft(name: "STRIPE_KEY", value: "sk_live")
        let cases: [(String, SecretSheet)] = [
            ("list", SecretSheet(draft: draft, others: "@pa")),
            ("chips", SecretSheet(draft: draft, picked: picks)),
            ("error", SecretSheet(draft: draft, others: "@xyz ", picked: [picks[0]], noOne: ["xyz"])),
            ("unchecked", SecretSheet(draft: draft, others: "@patchbay ", unchecked: true)),
        ]
        for (name, sheet) in cases {
            for (style, size) in [(UIUserInterfaceStyle.light, DynamicTypeSize.large), (.dark, .large), (.light, .accessibility5)] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = style
                window.rootViewController = UIHostingController(rootView: sheet.environment(model).dynamicTypeSize(size).lookScheme())
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(1.5))
                if size == .accessibility5, let table = Self.all(window).compactMap({ $0 as? UICollectionView }).first {
                    for _ in 0..<3 {                     // its rows are sized as they scroll in: down to the end, again
                        table.layoutIfNeeded()
                        let end = table.contentSize.height + table.adjustedContentInset.bottom - table.bounds.height
                        table.setContentOffset(CGPoint(x: 0, y: max(end, 0)), animated: false)
                        try await Task.sleep(for: .seconds(0.4))
                    }
                }
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let tail = size == .accessibility5 ? "xxxl" : (style == .dark ? "dark" : "light")
                let url = dir.appendingPathComponent("secret-access-\(name)-\(tail).png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
    }

    private static func all(_ v: UIView) -> [UIView] { [v] + v.subviews.flatMap(all) }
}
