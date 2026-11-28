import CryptoKit
import SwiftUI
import XCTest
@testable import MessageBoard

/// An agent's form (AskedForm.swift, MB-935): what Done needs, what's stored, and what's kept when it isn't.
@MainActor
final class AskedFormTests: XCTestCase {
    static let ask = SecretRequest(name: "browser.zoom", why: "To buy Zoom Pro for the meetup.", by: "event-planner", status: "open",
                                   fields: [CredentialField(name: "NUMBER", title: "Card number"),
                                            CredentialField(name: "EXPIRY", title: "Expiry (MM/YY)", plain: true),
                                            CredentialField(name: "NAME", title: "Name on card", plain: true, optional: true)],
                                   title: "Card for Zoom Pro")
    private let api = API(baseURL: URL(string: "https://secrets.test")!, token: "mb_test")

    private func wire() -> Wire { Wire(timeout: 5, reads: 5) { $0.protocolClasses = [SecretCore.self] } }

    override func tearDown() {
        SecretCore.reset()
        super.tearDown()
    }

    private func asked(_ r: SecretRequest = AskedFormTests.ask) -> AskedDraft {
        AskedDraft(SecretRequestCard.draft(for: r, post: 2902, channel: 2318))
    }

    func testWhatDoneNeeds() {
        let form = asked()
        XCTAssertEqual(form.fields.map(\.name), ["NUMBER", "EXPIRY", "NAME"])
        XCTAssertEqual(form.missing, "NUMBER")
        form.needed = form.missing
        form.set("NUMBER", "")
        XCTAssertEqual(form.needed, "NUMBER", "a field writes nothing as it takes the cursor: it's still needed")
        form.set("NUMBER", "4242")
        XCTAssertNil(form.needed, "typing in it takes Needed away")
        form.set("EXPIRY", "  ")
        XCTAssertEqual(form.missing, "EXPIRY", "a shown value of spaces is empty")
        form.set("EXPIRY", "08/29")
        XCTAssertNil(form.missing, "the optional one may be empty")
        let optional = asked(SecretRequest(name: "x", why: "", by: "a", status: "open",
                                           fields: [CredentialField(name: "A", title: "A", optional: true)]))
        XCTAssertEqual(optional.missing, "A", "nothing at all isn't stored")
        let one = asked(SecretRequest(name: "GRAFANA_API_KEY", why: "", by: "scene", status: "open"))
        XCTAssertEqual(one.fields.map(\.name), ["GRAFANA_API_KEY"])
        one.set("GRAFANA_API_KEY", "glc")
        XCTAssertNil(one.missing)
        one.note = String(repeating: "é", count: 400)
        XCTAssertEqual(one.note.unicodeScalars.count, 300)
    }

    func testTheWords() {
        XCTAssertEqual(Self.ask.sealedLine, "Sealed on this device. @event-planner never sees the hidden ones.")
        XCTAssertEqual(SecretRequest(name: "K", why: "", by: "scene", status: "open").sealedLine,
                       "Sealed on this device. @scene never sees it.")
    }

    /// Stored with its note, for its request; a failure keeps every value; then a Change answers nothing, its fields empty.
    func testStoringFailingAndChanging() async throws {
        let machine = Curve25519.KeyAgreement.PrivateKey()
        let versions = Typed.path("/secrets/browser.zoom/versions")
        let form = asked()
        form.set("NUMBER", "4242")
        form.set("EXPIRY", " 08/29 ")
        form.note = " Zoom and event costs only "

        SecretCore.answer = { _, _ in (503, ["error": ["code": "unavailable", "message": "The vault is resting."]]) }
        var stored = await form.store(api, wire: wire()) { "ws_1" }
        XCTAssertFalse(stored)
        XCTAssertEqual(form.failure, "Not stored: The vault is resting.")
        XCTAssertEqual(form.fields.map(\.value), ["4242", " 08/29 ", ""], "the values are kept")
        XCTAssertFalse(form.stored || form.saving || form.slow)
        stored = await form.store(api, wire: wire()) { throw URLError(.notConnectedToInternet) }
        XCTAssertFalse(stored)
        XCTAssertEqual(form.failure, "Not stored: This device is offline.")

        SecretCore.reset()
        SecretCore.answer = { req, _ in
            req.url?.path == versions
                ? (201, ["secretVersion": ["id": "sec_5", "secret": ["name": "browser.zoom"], "version": 1, "status": "STATUS_READING"],
                         "sealTo": [["machine": ["name": "mac-m4"], "key": machine.publicKey.rawRepresentation.base64EncodedString()]]] as [String: Any])
                : (200, ["secret": ["name": "browser.zoom"], "linked": [String: Any]()] as [String: Any])
        }
        form.change()
        XCTAssertEqual(form.fields.map(\.value), ["", "", ""], "a card stored elsewhere meanwhile: a Change, empty")

        let again = asked()
        again.set("NUMBER", "4242")
        again.set("EXPIRY", " 08/29 ")
        again.note = " Zoom and event costs only "
        stored = await again.store(api, wire: wire()) { "ws_1" }
        XCTAssertTrue(stored && again.stored)
        let made = try XCTUnwrap(try JSONSerialization.jsonObject(with: XCTUnwrap(SecretCore.asked.first?.body)) as? [String: Any])
        XCTAssertEqual(made["note"] as? String, "Zoom and event costs only")
        XCTAssertEqual((made["request"] as? [String: String])?["id"], "post_2902")
        XCTAssertFalse(SecretCore.asked.contains { String(decoding: $0.body, as: UTF8.self).contains("4242") })
        let seals = try XCTUnwrap(try JSONSerialization.jsonObject(with: XCTUnwrap(SecretCore.asked.last?.body)) as? [String: Any])
        let sealed = try XCTUnwrap(Data(base64Encoded: XCTUnwrap((seals["seals"] as? [[String: Any]])?.first?["sealed"] as? String)))
        let shared = try machine.sharedSecretFromKeyAgreement(with: try Curve25519.KeyAgreement.PublicKey(rawRepresentation: sealed.prefix(32)))
        let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: Data(sealed.prefix(32)) + machine.publicKey.rawRepresentation,
                                                 sharedInfo: VaultSeal.info, outputByteCount: 32)
        let opened = try ChaChaPoly.open(try ChaChaPoly.SealedBox(combined: sealed.dropFirst(32)), using: key, authenticating: Data("5".utf8))
        XCTAssertEqual(String(decoding: opened, as: UTF8.self), #"{"kind":"env","plain":["EXPIRY"],"vars":{"EXPIRY":"08\/29","NUMBER":"4242"}}"#)

        // once it's in: the fields are empty, and what's stored next answers no request and is announced nowhere
        XCTAssertEqual(again.fields.map(\.value), ["", "", ""])
        XCTAssertEqual(again.note, "")
        again.change()
        again.set("NUMBER", "5555")
        again.change()
        XCTAssertEqual(again.fields[0].value, "5555", "a Change closed before Done is kept too")
        again.set("EXPIRY", "09/30")
        SecretCore.reset()
        SecretCore.answer = { _, _ in (500, [String: Any]()) }
        _ = await again.store(api, wire: wire()) { "ws_1" }
        let change = try XCTUnwrap(try JSONSerialization.jsonObject(with: XCTUnwrap(SecretCore.asked.first?.body)) as? [String: Any])
        XCTAssertEqual(Set(change.keys), ["secret"], "no request, no channel, no note")
    }

    /// Done pressed twice stores once.
    func testDoneTwiceStoresOnce() async {
        SecretCore.answer = { _, _ in (500, [String: Any]()) }
        let form = asked()
        async let first = form.store(api, wire: wire()) { try await Task.sleep(for: .milliseconds(600)); return "ws_1" }
        try? await Task.sleep(for: .milliseconds(500))
        XCTAssertTrue(form.saving && form.slow, "progress after 400 ms")
        let second = await form.store(api, wire: wire()) { XCTFail("stored twice"); return "ws_1" }
        XCTAssertFalse(second)
        _ = await first
        XCTAssertFalse(form.saving || form.slow)
    }

    /// The card and its form, light and dark, as PNGs in ASKED_RENDER_DIR (TEST_RUNNER_ASKED_RENDER_DIR). Skipped without it.
    func testRenderAskedForm() async throws {
        guard let dir = ProcessInfo.processInfo.environment["ASKED_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("ASKED_RENDER_DIR not set")
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let device = UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone"
        func draw(_ name: String, _ view: some View, size: DynamicTypeSize = .large) async throws {
            for style in [UIUserInterfaceStyle.light, .dark] {
                let window = UIWindow(windowScene: scene)
                window.windowLevel = .alert + 1
                window.overrideUserInterfaceStyle = style
                window.rootViewController = UIHostingController(rootView: view.lookScheme().dynamicTypeSize(size))
                window.makeKeyAndVisible()
                try await Task.sleep(for: .seconds(2))
                let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                    window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
                }
                window.isHidden = true
                let url = dir.appendingPathComponent("\(device)-asked-\(name)-\(style == .dark ? "dark" : "light").png")
                try XCTUnwrap(image.pngData()).write(to: url)
                print("render:", url.path)
            }
        }
        let model = Self.model(api)
        try await draw("card", Self.cards(model))
        try await draw("card-largest", Self.cards(model), size: .accessibility5)
        for (name, form) in Self.forms() { try await draw(name, AskedForm(typed: form, request: Self.ask) {}.environment(model)) }
        try await draw("needed-largest", AskedForm(typed: Self.forms()[2].1, request: Self.ask) {}.environment(model), size: .accessibility5)
    }

    static func model(_ api: API) -> AppModel {
        let model = AppModel(api: api)
        model.me = Member(id: 2, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        return model
    }

    static func forms() -> [(String, AskedDraft)] {
        let draft = SecretRequestCard.draft(for: ask, post: 2902, channel: 2318)
        func filled(_ form: AskedDraft) -> AskedDraft {
            form.set("NUMBER", "4242 4242 4242 4242")
            form.set("EXPIRY", "08/29")
            form.note = "Zoom and event costs only"
            return form
        }
        return [("empty", AskedDraft(draft)), ("filled", filled(AskedDraft(draft))), ("needed", AskedDraft(draft, needed: "NUMBER")),
                ("failed", filled(AskedDraft(draft, failure: "Not stored: This device is offline."))),
                ("saving", filled(AskedDraft(draft, slow: true)))]
    }

    /// The card in a channel, as its post draws it: open, then filled in.
    static func cards(_ model: AppModel) -> some View {
        var open = SecretRenderTests.message(11, "event-planner", "I'll open a card form so you can add the card you want for Zoom.")
        open.secretRequest = ask
        var one = SecretRenderTests.message(12, "scene", "I need a key for the dashboards.")
        one.secretRequest = SecretRequest(name: "GRAFANA_API_KEY", why: "To read the dashboards.", by: "scene", status: "open")
        var stored = SecretRenderTests.message(13, "event-planner", "I'll open a card form so you can add the card you want for Zoom.")
        stored.secretRequest = SecretRequest(name: ask.name, why: ask.why, by: ask.by, status: "stored", storedBy: "james", fields: ask.fields, title: ask.title)
        return ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                MessageRow(message: open, inChannel: true)
                MessageRow(message: one, inChannel: true)
                MessageRow(message: stored, inChannel: true)
            }
            .padding(.horizontal, 12).padding(.vertical, 20)
        }
        .environment(model)
    }
}
