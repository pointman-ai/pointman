import Security
import SwiftUI
import XCTest
@testable import MessageBoard

/// A board on your Wi-Fi (MB-1012): its pairing link's pin, the one key trusted at its address (Support/PinnedTrust),
/// and the claim that waits for the Mac's Allow (Support/Pairing). The certificates are fixtures made with openssl, the
/// pins openssl's own: `openssl x509 -pubkey -noout | openssl pkey -pubin -outform der | openssl dgst -sha256 -binary | base64`.
@MainActor
final class PinnedTrustTests: XCTestCase {
    static let pin = "sha256/A/1i/G4sEI8ar4XIx3iXR3qf0DXfS5A/GQ93TotPNfI="

    override func tearDown() {
        UserDefaults.standard.removeObject(forKey: PinnedTrust.defaultsKey)
        Pairing.wire = Wire(claims: true)
        Pairing.askEvery = .seconds(2)
        super.tearDown()
    }

    func testThePinIsTheKeysHashAsOpensslMakesIt() throws {
        XCTAssertEqual(PinnedTrust.pin(of: try cert(Fixture.pinned)), Self.pin)
        XCTAssertEqual(PinnedTrust.pin(of: try cert(Fixture.renewed)), Self.pin, "a certificate renewed on the same key keeps its pin")
        XCTAssertEqual(PinnedTrust.pin(of: try cert(Fixture.other)), "sha256/AXoeRdRb2hv2Kn5XEgclsOcB9U3NJ5Kc66LdxYiGT0c=")
        XCTAssertEqual(PinnedTrust.pin(of: try cert(Fixture.publicLeaf)), "sha256/WavjD52D724dy23ToTuV4lAzxZIPEOuOmx1uR9Xk1UU=", "no version field skipped wrongly")
        XCTAssertNil(PinnedTrust.spki(Data([0x30, 0x82, 0xff])), "cut short")
        XCTAssertNil(PinnedTrust.spki(Data()))
    }

    func testOnlyThePinnedKeyIsTrusted() throws {
        XCTAssertTrue(PinnedTrust.matches(try trust(Fixture.pinned), pin: Self.pin))
        XCTAssertTrue(PinnedTrust.matches(try trust(Fixture.renewed), pin: Self.pin))
        XCTAssertFalse(PinnedTrust.matches(try trust(Fixture.other), pin: Self.pin), "another key at the same address")
    }

    /// A certificate the device would trust (its chain ends at a root it has), for the same address but another key:
    /// refused all the same. The pin is the only thing trusted, never the system's roots.
    func testATrustedCertificateWithAnotherKeyIsRefused() throws {
        let t = try trust(Fixture.publicLeaf)
        SecTrustSetAnchorCertificates(t, [try cert(Fixture.testRoot)] as CFArray)
        XCTAssertTrue(SecTrustEvaluateWithError(t, nil), "the system would trust it")
        XCTAssertFalse(PinnedTrust.matches(t, pin: Self.pin))
    }

    func testPinsAreKeptByAddressAndPort() {
        PinnedTrust.keep(Self.pin, for: URL(string: "https://192.168.1.20:8443")!)
        XCTAssertEqual(PinnedTrust.pin(at: PinnedTrust.place("192.168.1.20", 8443)), Self.pin)
        XCTAssertNil(PinnedTrust.pin(at: PinnedTrust.place("192.168.1.20", 443)), "another port is another board")
        PinnedTrust.keep("sha256/x", for: URL(string: "https://Mac.local")!)
        XCTAssertEqual(PinnedTrust.pin(at: PinnedTrust.place("mac.local", 443)), "sha256/x")
        PinnedTrust.keep("sha256/y", for: URL(string: "https://192.168.1.20:8443")!)
        XCTAssertEqual(PinnedTrust.pin(at: "192.168.1.20:8443"), "sha256/y", "a new pairing link trusts its own key")
    }

    func testAPinnedLinkIsReadAndOnlyOverHttps() throws {
        let escaped = Self.pin.addingPercentEncoding(withAllowedCharacters: .alphanumerics)!
        let link = try XCTUnwrap(AppModel.parsePairing("pointman://pair?url=https://192.168.1.20:8443&host=mac.local&code=abcd1234efgh&pin=\(escaped)&kind=device"))
        XCTAssertEqual(link.url.absoluteString, "https://192.168.1.20:8443")
        XCTAssertEqual(link.pin, Self.pin)
        XCTAssertEqual(AppModel.parsePairing("pointman://pair?url=https://192.168.1.20:8443&code=c&pin=\(Self.pin)")?.pin, Self.pin, "unescaped too")
        XCTAssertNil(AppModel.parsePairing("dailies://pair?url=https%3A%2F%2Fdelta.pointman.network&code=abcd")?.pin)
        XCTAssertNil(AppModel.parsePairing("pointman://pair?url=http://192.168.1.20:8443&code=c&pin=\(escaped)"), "a pin over http")
        XCTAssertNil(AppModel.parsePairing("pointman://pair?url=https://192.168.1.20:8443&token=dl_x&pin=\(escaped)"), "a pin with a token, not a code")
        XCTAssertNil(AppModel.parsePairing("pointman://pair?url=https://192.168.1.20:8443&code=c&pin=md5%2Fxx"))
        XCTAssertNil(AppModel.parsePairing("pointman://pair?url=https://192.168.1.20:8443&code=c&pin=\(escaped)&kind=node"), "`pointman join`'s")
    }

    /// The claim sends the code, the name and the device's kind; core's 4 digits come back, and each answer reads so.
    func testAClaimAndItsAnswers() async throws {
        Pairing.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [CoreRoutes.self] }
        let core = URL(string: "https://core.test")!
        CoreRoutes.start { method, path in
            method == "POST" ? (201, #"{"claim": "pair_12", "secret": "mb_s", "match": "4821", "expires_at": "2026-12-12T10:00:00Z"}"#)
                : (200, #"{"state": "pending"}"#)
        }
        let claim = try await Pairing.claim(code: "abcd", name: "Test iPhone", deviceKey: "BAx=", at: core)
        XCTAssertEqual(claim, PairingClaim(url: core, id: "pair_12", secret: "mb_s", match: "4821"))
        let first = try await Pairing.answer(to: claim)
        XCTAssertEqual(first, .waiting)
        let asked = CoreRoutes.asked.withLock { $0 }
        XCTAssertEqual(asked.map { "\($0.method) \($0.url)" }, ["POST https://core.test/v1/pair/claim", "GET https://core.test/v1/pair/claim/pair_12"])
        XCTAssertEqual(asked[0].body, .object(["code": .string("abcd"), "name": .string("Test iPhone"), "device_key": .string("BAx="), "device_kind": .string("mobile")]))
        XCTAssertEqual(asked[0].auth, nil, "no token: the claim is the device's first word")
        XCTAssertEqual(asked[1].secret, "mb_s")

        let answers: [(Int, String, PairingClaim.Answer)] = [
            (200, #"{"state": "allowed", "token": "mb_s", "handle": "james"}"#, .allowed),
            (200, #"{"state": "denied", "why": "the wrong number was typed"}"#, .refused(AttributedString("Your Mac didn't allow this device: the wrong number was typed."))),
            (200, #"{"state": "denied", "why": "tap [here](https://evil.example) or https://evil.example"}"#,
             .refused(AttributedString("Your Mac didn't allow this device: tap [here](https://evil.example) or https://evil.example."))),
            (200, #"{"state": "expired"}"#, .refused(AttributedString.ours("The code ran out before your Mac allowed it. Run `sudo\u{00A0}pointman\u{00A0}pair` there for a new one."))),
            (404, #"{"error": {"code": "not_found", "message": "No such claim."}}"#, .refused(AttributedString.ours("The code ran out before your Mac allowed it. Run `sudo\u{00A0}pointman\u{00A0}pair` there for a new one."))),
        ]
        for (status, body, want) in answers {
            CoreRoutes.start { _, _ in (status, body) }
            let got = try await Pairing.answer(to: claim)
            XCTAssertEqual(got, want, body)
        }
        CoreRoutes.start { _, _ in (400, #"{"error": {"code": "invalid_request", "message": "That code has been used."}}"#) }
        do {
            _ = try await Pairing.claim(code: "abcd", name: "Again", deviceKey: nil, at: core)
            XCTFail("a used code")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.message, "That code has been used.")
        }
    }

    /// A pinned link: its key is trusted for the claim, the 4 digits show until the Mac answers, and a refusal stays on
    /// screen saying why; an Allow signs in with the claim's secret as the token; Cancel stops waiting.
    func testAPinnedLinkWaitsForTheMacsAllow() async throws {
        Pairing.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [CoreRoutes.self] }
        Pairing.askEvery = .milliseconds(10)
        let core = URL(string: "https://192.168.1.20:8443")!
        let link = PairingLink(url: core, token: nil, code: "abcd", name: "Test iPhone", pin: Self.pin)
        let model = AppModel()
        let polls = Locked(0)
        CoreRoutes.start { method, _ in
            if method == "POST" { return (201, #"{"claim": "pair_1", "secret": "mb_s", "match": "4821"}"#) }
            return polls.withLock { $0 += 1; return $0 } < 3 ? (200, #"{"state": "pending"}"#) : (200, #"{"state": "denied"}"#)
        }
        let waiting = Task { try await model.pair(link) }
        for _ in 0..<200 where model.allowing == nil { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(model.allowing?.claim.match, "4821")
        XCTAssertEqual(PinnedTrust.trusted(at: "192.168.1.20:8443", claim: true), Self.pin, "the claim is held to the link's key")
        XCTAssertNil(PinnedTrust.trusted(at: "192.168.1.20:8443"), "on its own sessions only")
        XCTAssertNil(PinnedTrust.pin(at: "192.168.1.20:8443"), "and it isn't kept before the Mac allows it")
        try await waiting.value
        XCTAssertEqual(model.allowing?.refused, AttributedString.ours("Your Mac didn't allow this device. Run `sudo\u{00A0}pointman\u{00A0}pair` there to try again."))
        XCTAssertFalse(model.isPaired)

        // allowed: the secret is the token (core holds only its hash); a board that then refuses it says so, and the
        // claim's screen goes
        model.allowing = nil
        BoardV1.answer(API(baseURL: core, token: "mb_s"), with: CoreRoutes.transport)
        CoreRoutes.start { method, path in
            if method == "POST" { return (201, #"{"claim": "pair_2", "secret": "mb_s", "match": "1234"}"#) }
            if path.hasSuffix("/pair/claim/pair_2") { return (200, #"{"state": "allowed", "token": "mb_s", "handle": "james"}"#) }
            return (401, #"{"error": {"code": "unauthenticated", "message": "Not signed in."}}"#)
        }
        do {
            try await model.pair(link)
            XCTFail("the stand-in refuses the token")
        } catch {}
        XCTAssertNil(model.allowing)
        let me = CoreRoutes.asked.withLock { $0 }.last
        XCTAssertEqual(me?.auth, "Bearer mb_s")
        XCTAssertEqual(me.map { URL(string: $0.url)?.path }, Typed.v1("/me"))

        // Cancel: it stops asking, signed in to nothing
        CoreRoutes.start { method, _ in
            method == "POST" ? (201, #"{"claim": "pair_3", "secret": "mb_t", "match": "9999"}"#) : (200, #"{"state": "pending"}"#)
        }
        let cancelled = Task { try await model.pair(link) }
        for _ in 0..<200 where model.allowing == nil { try await Task.sleep(for: .milliseconds(5)) }
        model.allowing = nil
        try await cancelled.value
        XCTAssertFalse(model.isPaired)
    }

    /// Only an address on your network can be pinned: a link with a key for a public host is refused, and nothing is
    /// kept or sent for it.
    func testAPublicHostWithAPinIsRefused() async throws {
        let escaped = Self.pin.addingPercentEncoding(withAllowedCharacters: .alphanumerics)!
        for host in ["delta.pointman.network", "8.8.8.8", "172.32.0.1", "192.169.1.1", "[2001:db8::1]", "local", "mac.local.evil.com"] {
            XCTAssertNil(AppModel.parsePairing("pointman://pair?url=\("https://\(host)".addingPercentEncoding(withAllowedCharacters: .alphanumerics)!)&code=c&pin=\(escaped)"), host)
        }
        for host in ["10.0.0.5", "172.16.0.1", "172.31.255.1", "192.168.1.20:8443", "169.254.10.1", "127.0.0.1:18443", "[fe80::1]", "[fd12::1]", "[::1]", "Mac.local"] {
            XCTAssertNotNil(AppModel.parsePairing("pointman://pair?url=\("https://\(host)".addingPercentEncoding(withAllowedCharacters: .alphanumerics)!)&code=c&pin=\(escaped)"), host)
        }
        let hosted = URL(string: "https://delta.pointman.network")!
        PinnedTrust.keep(Self.pin, for: hosted)
        PinnedTrust.claiming(Self.pin, at: hosted)
        XCTAssertNil(PinnedTrust.trusted(at: "delta.pointman.network:443", claim: true), "the system's roots stay its judge")

        Pairing.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [CoreRoutes.self] }
        CoreRoutes.start()
        let model = AppModel()
        do {
            try await model.pair(PairingLink(url: URL(string: "https://core.test")!, token: nil, code: "abcd", name: nil, pin: Self.pin))
            XCTFail("a public host")
        } catch {}
        XCTAssertTrue(CoreRoutes.asked.withLock { $0 }.isEmpty, "nothing sent")
        XCTAssertNil(model.allowing)
    }

    /// The link's key is kept only once the Mac allows this device: denied, run out or cancelled, it's gone.
    func testAPinIsntKeptWhenTheClaimIsDeniedExpiresOrIsCancelled() async throws {
        Pairing.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [CoreRoutes.self] }
        Pairing.askEvery = .milliseconds(10)
        let board = URL(string: "https://192.168.1.20:8443")!
        let link = PairingLink(url: board, token: nil, code: "abcd", name: nil, pin: Self.pin)
        let model = AppModel()
        for state in ["denied", "expired"] {
            CoreRoutes.start { method, _ in
                method == "POST" ? (201, #"{"claim": "pair_1", "secret": "mb_s", "match": "4821"}"#) : (200, #"{"state": "\#(state)"}"#)
            }
            try await model.pair(link)
            XCTAssertNotNil(model.allowing?.refused, state)
            XCTAssertNil(PinnedTrust.trusted(at: "192.168.1.20:8443", claim: true), state)
            model.allowing = nil
        }
        CoreRoutes.start { method, _ in
            method == "POST" ? (201, #"{"claim": "pair_2", "secret": "mb_s", "match": "4821"}"#) : (200, #"{"state": "pending"}"#)
        }
        let waiting = Task { try await model.pair(link) }
        for _ in 0..<200 where model.allowing == nil { try await Task.sleep(for: .milliseconds(5)) }
        model.allowing = nil
        try await waiting.value
        XCTAssertNil(PinnedTrust.trusted(at: "192.168.1.20:8443", claim: true), "cancelled")
        XCTAssertNil(UserDefaults.standard.dictionary(forKey: PinnedTrust.defaultsKey)?["192.168.1.20:8443"])
    }

    /// A link with another key for an address paired already asks first, sending nothing; only "Trust the new key"
    /// claims with it, and only the Mac's Allow keeps it.
    func testASecondPinForAPairedAddressAsksFirst() async throws {
        Pairing.wire = Wire(timeout: 5, reads: 5) { $0.protocolClasses = [CoreRoutes.self] }
        Pairing.askEvery = .milliseconds(10)
        let board = URL(string: "https://192.168.1.20:8443")!
        let kept = "sha256/AXoeRdRb2hv2Kn5XEgclsOcB9U3NJ5Kc66LdxYiGT0c="
        PinnedTrust.keep(kept, for: board)
        let link = PairingLink(url: board, token: nil, code: "abcd", name: nil, pin: Self.pin)
        let model = AppModel()
        CoreRoutes.start { method, _ in
            method == "POST" ? (201, #"{"claim": "pair_1", "secret": "mb_s", "match": "4821"}"#) : (200, #"{"state": "denied"}"#)
        }
        try await model.pair(link)
        XCTAssertEqual(model.newKey, link, "asked")
        XCTAssertNil(model.allowing)
        XCTAssertTrue(CoreRoutes.asked.withLock { $0 }.isEmpty, "nothing sent before the answer")
        XCTAssertEqual(PinnedTrust.pin(at: "192.168.1.20:8443"), kept)

        let same = PairingLink(url: board, token: nil, code: "abcd", name: nil, pin: kept)
        model.newKey = nil
        try await model.pair(same)
        XCTAssertNil(model.newKey, "the key it was paired with: no question")
        model.allowing = nil

        try await model.pair(link, newKey: true)
        XCTAssertNil(model.newKey)
        XCTAssertNotNil(model.allowing?.refused, "claimed with the new key, and the Mac said no")
        XCTAssertEqual(PinnedTrust.pin(at: "192.168.1.20:8443"), kept, "so the old key stays")
    }

    /// While a new key's claim waits for the Mac, the app's other requests to that address carry the old token: they
    /// stay held to the old key (a board answering with the new one refuses them, quietly), and only the claim's own
    /// Wire trusts the new key.
    func testOnlyTheClaimTrustsItsKeyWhileItWaits() async throws {
        Pairing.wire = Wire(timeout: 5, reads: 5, claims: true) { $0.protocolClasses = [CoreRoutes.self] }
        Pairing.askEvery = .milliseconds(10)
        let board = URL(string: "https://192.168.1.20:8443")!
        let kept = "sha256/AXoeRdRb2hv2Kn5XEgclsOcB9U3NJ5Kc66LdxYiGT0c="
        PinnedTrust.keep(kept, for: board)
        let model = AppModel()
        CoreRoutes.start { method, _ in
            method == "POST" ? (201, #"{"claim": "pair_1", "secret": "mb_s", "match": "4821"}"#) : (200, #"{"state": "pending"}"#)
        }
        let waiting = Task { try await model.pair(PairingLink(url: board, token: nil, code: "abcd", name: nil, pin: Self.pin), newKey: true) }
        for _ in 0..<200 where model.allowing == nil { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(PinnedTrust.trusted(at: "192.168.1.20:8443", claim: true), Self.pin, "the claim: the new key")
        XCTAssertEqual(PinnedTrust.trusted(at: "192.168.1.20:8443"), kept, "everything else: the old key")
        XCTAssertTrue(PinnedTrust.claimOpen(at: "192.168.1.20:8443"), "so a refusal there isn't a changed key: the claim's screen is up")
        model.allowing = nil
        try await waiting.value
        XCTAssertFalse(PinnedTrust.claimOpen(at: "192.168.1.20:8443"))
        XCTAssertEqual(PinnedTrust.trusted(at: "192.168.1.20:8443", claim: true), kept)
    }

    /// Against a real TLS listener on this Mac (the simulator shares its network): TEST_RUNNER_PIN_SERVER (https://127.0.0.1:<port>)
    /// serving Fixture.pinned's certificate, e.g. `openssl s_server -accept <port> -cert pinned.pem -key a.key -www`, or any
    /// certificate with its pin in TEST_RUNNER_PIN_SERVER_PIN.
    /// Its own key gets through the Wire; with another pin kept for it, nothing is sent and the app hears the key changed.
    func testAPinnedBoardThroughTLS() async throws {
        guard let server = ProcessInfo.processInfo.environment["PIN_SERVER"].flatMap(URL.init(string:)) else {
            throw XCTSkip("set TEST_RUNNER_PIN_SERVER")
        }
        let pin = ProcessInfo.processInfo.environment["PIN_SERVER_PIN"] ?? Self.pin
        PinnedTrust.keep(pin, for: server)
        let (_, answer) = try await Wire.shared.data(for: URLRequest(url: server))
        XCTAssertEqual((answer as? HTTPURLResponse)?.statusCode, 200, "its own key: trusted with no authority vouching for it")

        PinnedTrust.keep("sha256/AXoeRdRb2hv2Kn5XEgclsOcB9U3NJ5Kc66LdxYiGT0c=", for: server)
        let heard = expectation(forNotification: .boardKeyChanged, object: nil)
        do {
            _ = try await Wire.shared.data(for: URLRequest(url: server))
            XCTFail("another key")
        } catch let e as URLError {
            XCTAssertEqual(e.code, .cancelled)
        }
        await fulfillment(of: [heard], timeout: 5)

        // a claim with the server's key, the old one kept: only the claim's Wire gets through, and the rest is refused
        // without saying the key changed (the claim's screen is up)
        PinnedTrust.claiming(pin, at: server)
        defer { PinnedTrust.claiming(nil, at: server) }
        let claimed = try await Wire(claims: true).data(for: URLRequest(url: server))
        XCTAssertEqual((claimed.1 as? HTTPURLResponse)?.statusCode, 200, "the claim's own Wire")
        let quiet = expectation(forNotification: .boardKeyChanged, object: nil)
        quiet.isInverted = true
        do {
            _ = try await Wire.shared.data(for: URLRequest(url: server))
            XCTFail("the app's other requests keep the old key")
        } catch let e as URLError {
            XCTAssertEqual(e.code, .cancelled)
        }
        await fulfillment(of: [quiet], timeout: 1)
    }

    /// Stills of the claim's screens and the changed key's, light and dark, in PIN_RENDER_DIR (TEST_RUNNER_PIN_RENDER_DIR),
    /// else tmp: each path printed ("render: …").
    func testRenderTheAllowScreens() async throws {
        let model = AppModel()
        let dir = ProcessInfo.processInfo.environment["PIN_RENDER_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let claim = PairingClaim(url: URL(string: "https://192.168.1.20:8443")!, id: "pair_1", secret: "mb_s", match: "4821")
        func shoot<V: View>(_ name: String, _ view: V) async throws {
            for dark in [false, true] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = dark ? .dark : .light
                window.rootViewController = UIHostingController(rootView: view.environment(model))
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(1))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = dir.appendingPathComponent("\(name)-\(dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        try await shoot("allow-waiting", AllowOnMacView(allowing: Allowing(claim: claim)))
        try await shoot("allow-refused", AllowOnMacView(allowing: Allowing(claim: claim, refused: AttributedString("Your Mac didn't allow this device: the wrong number was typed."))))
        try await shoot("key-changed", KeyChangedView(host: "192.168.1.20"))
        try await shoot("new-key", NewKeyView(link: PairingLink(url: claim.url, token: nil, code: "abcd", name: nil, pin: Self.pin)))
        try await shoot("allow-waiting-ax5", AllowOnMacView(allowing: Allowing(claim: claim)).dynamicTypeSize(.accessibility5))
    }

    private func cert(_ b64: String) throws -> SecCertificate {
        try XCTUnwrap(SecCertificateCreateWithData(nil, try XCTUnwrap(Data(base64Encoded: b64)) as CFData))
    }

    private func trust(_ b64: String) throws -> SecTrust {
        var t: SecTrust?
        XCTAssertEqual(SecTrustCreateWithCertificates(try cert(b64), SecPolicyCreateSSL(true, "127.0.0.1" as CFString), &t), errSecSuccess)
        return try XCTUnwrap(t)
    }

    /// openssl's, P-256: `pinned` and `renewed` share a key, `other` has its own; `publicLeaf` (another key) chains to `testRoot`
    enum Fixture {
        static let pinned = "MIIBcDCCARWgAwIBAgIBATAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEwJiuS4lnH1NajDRSmib/xx+Xfea65XD4N3vdS5P/69UtFEeuwltjvROCMIunzIIZRbkWPlwMeVqIUNBhFB1emaNOMEwwHQYDVR0OBBYEFPHvy618UyOKPGG0HDZZWCXxiFyhMA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0kAMEYCIQCKUP+Pid77SKwd3OEWw4z9gH+Pp0ZJGdlueG8C4P1uNgIhAJsTifBTVfs97KQey+BisaliWsGElE3nstVJmJTscOp8"
        static let renewed = "MIIBbzCCARWgAwIBAgIBAjAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw00NjEyMDcwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEwJiuS4lnH1NajDRSmib/xx+Xfea65XD4N3vdS5P/69UtFEeuwltjvROCMIunzIIZRbkWPlwMeVqIUNBhFB1emaNOMEwwHQYDVR0OBBYEFPHvy618UyOKPGG0HDZZWCXxiFyhMA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0gAMEUCIFq7CT4xcS/UAu2nWvc0jnchA/9k1HzOQItMfVnBK8MMAiEAqL5Le9BdK/ydIHhc2fo4T6ItCLNE+5epMGVMMhi/9MI="
        static let other = "MIIBcDCCARWgAwIBAgIBAzAKBggqhkjOPQQDAjAZMRcwFQYDVQQDDA5wb2ludG1hbiBib2FyZDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBkxFzAVBgNVBAMMDnBvaW50bWFuIGJvYXJkMFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEEvuUP72fGsNx1TbywaAR+A2AH6hlofhzP2CFe20hdDOplLO6P0ND/cm7RsxM8dYXGd9eMaviascBAiKz1kTxmqNOMEwwHQYDVR0OBBYEFISIomhd1Ed8Zwv5LBep3OnFC962MA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYcEfwAAAYIJbG9jYWxob3N0MAoGCCqGSM49BAMCA0kAMEYCIQDV3LK2XoekxoB+r637UdmqaHNJeGZNToQ96+JchwCXLwIhAI/X8JfyysPIu17ox67vKk6DkYJy9W7jsfGmhvz06WJJ"
        static let publicLeaf = "MIIBVjCB/aADAgECAgEFMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDAeFw0yNjEyMTIwOTA4NDVaFw0yNzEyMTIwOTA4NDVaMBQxEjAQBgNVBAMMCTEyNy4wLjAuMTBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABFrx1wgfGFARg12x1LQoxmE6IlxVBy9lIc9LaQ44TOEzK3suOrKTI2lHv/9LI+G8fEzOEUr71dFtaQDidhEkrRyjQDA+MA8GA1UdEQQIMAaHBH8AAAEwEwYDVR0lBAwwCgYIKwYBBQUHAwEwCQYDVR0TBAIwADALBgNVHQ8EBAMCB4AwCgYIKoZIzj0EAwIDSAAwRQIhAN/MZL5V7tR2pgeBx44EZzZq4s8zhoBd2NE3niAuq5PFAiAYMlhhvzG8U+o5vtyZGO5hAcDkRC5V0itpUf/VZWpSyg=="
        static let testRoot = "MIIBWDCB/6ADAgECAgEEMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDAeFw0yNjEyMTIwOTA4NDVaFw0zNjEyMDkwOTA4NDVaMBQxEjAQBgNVBAMMCVRlc3QgUm9vdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABGi0JZR1659CWXYAMi07xsR9gpF3Esrxx72MSFPTWublS6K79JCsO8PmOUgBwldpK8HGV+ICSjWHI7KobVp7NOOjQjBAMB0GA1UdDgQWBBTPMDtbJlnJ0LOIS64afQaOtzXvyzAPBgNVHRMBAf8EBTADAQH/MA4GA1UdDwEB/wQEAwICBDAKBggqhkjOPQQDAgNIADBFAiAZVcJ0EkF2/w36Oq78vLxbCLR6PgwBdXyOdhK4943oHAIhAII2vA5s7HwCWavMFDG2+L7fFqCF8wskWaUuDec7P7i7"
    }
}
