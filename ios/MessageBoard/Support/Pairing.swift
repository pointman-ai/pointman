import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI
#if os(iOS)
import UIKit
#endif

// Pairing a new device from an app you're signed in on (James, channel 649 [1990]; core's side
// 6231d43, [1999]): Settings › Pair a device asks core for a one-time code (10 minutes) and shows
// its link as a QR; the new iPad, iPhone or Mac scans or pastes it and trades the code for its own
// app token (CreateApp), signed in as you. No node is involved, and the QR never holds a token.
// `mb pair`'s links, which carry a token, still work. Shared with the Mac.

/// A pairing link: dailies://pair?url=…&code=… (a one-time code from another of your apps) or
/// …&token=… (`mb pair`'s, a token itself). `sudo pointman pair`'s, for a board on your Wi-Fi, has its key's
/// pin too (`&pin=sha256/…`): the code is claimed, and the Mac allows it (MB-1012).
struct PairingLink: Hashable, Identifiable {
    let url: URL
    let token: String?
    let code: String?
    let name: String?
    var pin: String? = nil
    var id: String { url.absoluteString + (token ?? code ?? "") }
}

/// A pairing link opened from elsewhere, waiting for you to confirm it.
typealias PairingRequest = PairingLink

enum Pairing {
    /// This device's name, as Settings › Apps shows it on your other devices.
    static var deviceName: String {
        #if os(iOS)
        UIDevice.current.name
        #else
        ThisMacName.shown() ?? "Mac"
        #endif
    }

    /// Trades a one-time code for this device's own app token (CreateApp, which takes no token: the client's is empty).
    static func redeem(code: String, name: String, at server: URL) async throws -> String {
        let failed = "The board didn't take that code. Ask for a new one."
        let body = Components.Schemas.CreateAppRequest(app: .init(name: name), pairingCode: code)
        switch try await BoardV1(API(baseURL: server, token: "")).client.createApp(body: .json(body)) {
        case .created(let made):
            guard let token = try made.body.json.token, !token.isEmpty else {
                throw BoardV1.Failure(status: 201, code: "pairing", message: failed)
            }
            return token
        case .undocumented(let status, let payload):
            let said = await BoardV1.Failure(status, payload)
            throw BoardV1.Failure(status: status, code: "pairing", message: said.code == "http_\(status)" ? failed : said.message)
        }
    }

    /// How often a claim asks whether the Mac has allowed it.
    nonisolated(unsafe) static var askEvery: Duration = .seconds(2)
    /// what a claim's requests go on, the only Wire that trusts its key (tests: a stand-in core)
    nonisolated(unsafe) static var wire = Wire(claims: true)

    /// Claims `code` on a board on your Wi-Fi (its key pinned first: PinnedTrust): core answers with the claim, its
    /// secret and the 4 digits to type on the Mac. The secret becomes this device's token once the Mac allows it.
    static func claim(code: String, name: String, deviceKey: String?, at server: URL) async throws -> PairingClaim {
        var body: [String: Any] = ["code": code, "name": name, "device_kind": deviceKind]
        if let deviceKey { body["device_key"] = deviceKey }
        let (status, json) = try await ask(server, "v1/pair/claim", body: body)
        guard status == 201, let id = json["claim"] as? String, let secret = json["secret"] as? String,
              let match = json["match"] as? String, !secret.isEmpty else {
            throw BoardV1.Failure(status: status, code: "pairing", message: said(json) ?? "The board didn't take that code. Run `sudo\u{00A0}pointman\u{00A0}pair` again for a new one.")
        }
        return PairingClaim(url: server, id: id, secret: secret, match: match)
    }

    /// Whether the Mac has allowed `claim` yet.
    static func answer(to claim: PairingClaim) async throws -> PairingClaim.Answer {
        let (status, json) = try await ask(claim.url, "v1/pair/claim/\(claim.id)", secret: claim.secret)
        switch (status, json["state"] as? String) {
        case (200, "pending"): return .waiting
        case (200, "allowed"): return .allowed
        case (200, "denied"):
            guard let why = json["why"] as? String else {
                return .refused(AttributedString.ours("Your Mac didn't allow this device. Run `sudo\u{00A0}pointman\u{00A0}pair` there to try again."))
            }
            // the Mac's own words, never Markdown: a link or code in them is shown as typed
            return .refused(AttributedString("Your Mac didn't allow this device: \(why)\(why.hasSuffix(".") ? "" : ".")"))
        case (200, "expired"), (404, _):
            return .refused(AttributedString.ours("The code ran out before your Mac allowed it. Run `sudo\u{00A0}pointman\u{00A0}pair` there for a new one."))
        default: throw BoardV1.Failure(status: status, code: "pairing", message: said(json) ?? "The board didn't answer. Try again.")
        }
    }

    private static var deviceKind: String {
        #if os(iOS)
        "mobile"
        #else
        "desktop"
        #endif
    }

    /// A plain request on the Wire (its key checked by PinnedTrust): the status and the JSON object answered.
    private static func ask(_ server: URL, _ path: String, body: [String: Any]? = nil, secret: String? = nil) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: server.appending(path: path))
        if let body {
            req.httpMethod = "POST"
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        if let secret { req.setValue(secret, forHTTPHeaderField: "X-Claim-Secret") }
        do {
            let (data, answer) = try await wire.data(for: req)
            return ((answer as? HTTPURLResponse)?.statusCode ?? 0, (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:])
        } catch let e as URLError where e.code == .cancelled || e.code == .serverCertificateUntrusted {
            throw BoardV1.Failure(status: 0, code: "key_changed", message: "That board's key isn't the one in the code you scanned, so nothing was sent. Run `sudo\u{00A0}pointman\u{00A0}pair` on your Mac again.")
        }
    }

    /// core's words in `{"error": {"message"}}`
    private static func said(_ json: [String: Any]) -> String? {
        ((json["error"] as? [String: Any])?["message"] as? String).flatMap { $0.isEmpty ? nil : $0 }
    }

    /// A QR code of `text`, sharp at any size (draw it with .interpolation(.none)).
    static func qr(_ text: String) -> CGImage? {
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(text.utf8)
        filter.correctionLevel = "L"     // read off a screen, not paper: fewer, bigger squares scan sooner (649 [9157])
        guard let image = filter.outputImage else { return nil }
        return CIContext().createCGImage(image, from: image.extent)
    }

    /// "9:41" left of a code, or nil once it's expired.
    static func left(until expires: Double, now: Date) -> String? {
        let seconds = Int((expires - now.timeIntervalSince1970).rounded(.down))
        guard seconds > 0 else { return nil }
        return String(format: "%d:%02d", seconds / 60, seconds % 60)
    }
}

/// A device's claim on a board on your Wi-Fi, waiting for the Mac's Allow (MB-1012).
struct PairingClaim: Equatable, Sendable {
    let url: URL
    let id: String
    /// this device's token, once the Mac allows it (core keeps only its hash)
    let secret: String
    /// the 4 digits to type on the Mac
    let match: String

    enum Answer: Equatable {
        case waiting, allowed
        case refused(AttributedString)
    }
}

extension BoardV1 {
    /// A one-time code to sign a new device in as you, its link (for the QR) and when it runs out.
    struct PairingCode: Equatable {
        let code: String
        let link: String
        let expiresAt: Double?
    }

    /// A one-time code to sign a new device in as you; its `link` goes in a QR.
    func newPairing(name: String? = nil) async throws -> PairingCode {
        switch try await client.createPairing(body: .json(.init(pairing: .init(name: name)))) {
        case .created(let created):
            let made = try created.body.json.pairing
            return PairingCode(code: made?.code ?? "", link: made?.link ?? "", expiresAt: BoardV1.seconds(made?.expiresAt))
        case .undocumented(let status, let payload): throw await Failure(status, payload)
        }
    }
}

extension AppModel {
    /// Signs this device in with a pairing link: a code is traded for its own token first.
    func pair(_ link: PairingLink, newKey: Bool = false) async throws {
        if let token = link.token { return try await pair(url: link.url, token: token, name: link.name) }
        guard let code = link.code else { return }
        let name = link.name ?? Pairing.deviceName
        if let pin = link.pin {
            // another key for an address paired already: asked first (`newKey`), never swapped in silently
            if !newKey, let kept = PinnedTrust.place(link.url).flatMap(PinnedTrust.pin(at:)), kept != pin {
                self.newKey = link
                return
            }
            return try await pairNearby(link.url, code: code, pin: pin, name: name)
        }
        let token = try await Pairing.redeem(code: code, name: name, at: link.url)
        try await pair(url: link.url, token: token, name: name)
    }

    /// A board on your Wi-Fi: its key alone is trusted there for the claim, and `allowing` shows the 4 digits until the
    /// Mac allows this device (then the key is kept and it signs in with the claim's secret) or doesn't (`allowing` says
    /// why). Cancelled (`allowing` cleared): returns, signed in to nothing. Not allowed, the key isn't kept.
    private func pairNearby(_ url: URL, code: String, pin: String, name: String) async throws {
        guard PinnedTrust.isNearby(url) else {
            throw BoardV1.Failure(status: 0, code: "pairing", message: "A link with a key is only for a board on your Wi-Fi, and this one's address isn't, so nothing was sent.")
        }
        PinnedTrust.claiming(pin, at: url)
        defer { PinnedTrust.claiming(nil, at: url) }
        let claim = try await Pairing.claim(code: code, name: name, deviceKey: try? DeviceKey.publicKey(), at: url)
        newKey = nil
        allowing = Allowing(claim: claim)
        do {
            while true {
                try await Task.sleep(for: Pairing.askEvery)
                guard allowing?.claim == claim else { return }
                switch try await Pairing.answer(to: claim) {
                case .waiting: continue
                case .allowed:
                    PinnedTrust.keep(pin, for: url)
                    try await pair(url: url, token: claim.secret, name: name)
                    allowing = nil
                    return
                case .refused(let why):
                    allowing?.refused = why
                    return
                }
            }
        } catch {
            if allowing?.claim == claim { allowing = nil }    // the screen that asked says why
            throw error
        }
    }
}

extension View {
    /// The pairing screens' frame: centred, at most 440 wide, buttons 44 pt to tap, and scrolling once the largest text
    /// sizes don't fit (the words were cut short at AX5).
    func pairingScreen() -> some View {
        let framed = controlSize(.large).padding(Space.xl).frame(maxWidth: 440)
        return ViewThatFits(in: .vertical) {
            framed.frame(maxWidth: .infinity, maxHeight: .infinity)
            ScrollView { framed.frame(maxWidth: .infinity) }
        }
    }
}

/// A claim the Mac hasn't allowed yet, or why it didn't.
struct Allowing: Equatable {
    let claim: PairingClaim
    var refused: AttributedString?
}

/// A pairing step on the board's own screen: the new-key question, then the Mac's Allow.
struct NearbyView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if let allowing = model.allowing {
            AllowOnMacView(allowing: allowing)
        } else if let link = model.newKey {
            NewKeyView(link: link)
        }
    }
}

/// A link with another key for an address paired already: trusted only when you say so, since a board's key changes
/// only when it's set up again. Nothing is sent to it before.
struct NewKeyView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    let link: PairingLink
    @State private var busy = false
    @State private var error: String?

    var body: some View {
        VStack(spacing: Space.l) {
            Spacer()
            Image(systemName: "exclamationmark.shield").font(.system(size: 52)).foregroundStyle(Tone.needsYou)
            Text("This board has a new key").font(.title2.bold())
            Text("\(link.url.host(percentEncoded: false) ?? "This board") was paired with another key. Only trust this one if you've just run `sudo\u{00A0}pointman\u{00A0}pair` on that Mac.")
                .foregroundStyle(.secondary).multilineTextAlignment(.center)
            if let error { Text(error).foregroundStyle(Tone.needsYou).multilineTextAlignment(.center) }
            Button(busy ? "Connecting…" : "Trust the new key") {
                Task {
                    busy = true
                    do {
                        try await model.pair(link, newKey: true)
                        if model.allowing == nil { dismiss() }
                    } catch { self.error = LoadFailure(error).message }
                    busy = false
                }
            }
            .inkButton().disabled(busy)
            Button("Cancel") { model.newKey = nil }.buttonStyle(.bordered)
            Spacer()
        }
        .pairingScreen()
    }
}

/// "Allow on your Mac": the 4 digits to type where `sudo pointman pair` asks, while the claim waits; why not, if it
/// didn't. Cancel and Close clear it.
struct AllowOnMacView: View {
    @Environment(AppModel.self) private var model
    let allowing: Allowing
    @State private var scanning = false
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        VStack(spacing: Space.l) {
            Spacer()
            if !typeSize.isAccessibilitySize {                     // the largest sizes: the title and digits first
                Image(systemName: allowing.refused == nil ? "desktopcomputer" : "xmark.shield")
                    .font(.system(size: 52)).foregroundStyle(allowing.refused == nil ? Color.secondary : Tone.needsYou)
            }
            if let why = allowing.refused {
                Text("Not allowed").font(.title2.bold())
                Text(why).foregroundStyle(.secondary).multilineTextAlignment(.center)
                #if os(iOS)
                Button("Pair again") { scanning = true }.inkButton()     // a new code from the Mac: the way forward
                Button("Close") { model.allowing = nil }.buttonStyle(.bordered)
                #else
                Button("Close") { model.allowing = nil }.inkButton()
                #endif
            } else {
                Text("Allow on your Mac").font(.title2.bold())
                // the number first, at every size: it's all the person needs
                Text(allowing.claim.match.map(String.init).joined(separator: " "))
                    .font(.system(size: 56, weight: .semibold, design: .monospaced))
                    .accessibilityLabel("The number to type: \(allowing.claim.match.map(String.init).joined(separator: " "))")
                HStack(spacing: Space.s) {
                    ProgressView()
                    Text("Waiting for your Mac…").font(.footnote).foregroundStyle(.secondary)
                }
                Text("Type this number on your Mac, where `sudo\u{00A0}pointman\u{00A0}pair` is asking. This device will then be able to approve for you.")
                    .foregroundStyle(.secondary).multilineTextAlignment(.center)
                Button("Cancel") { model.allowing = nil }.buttonStyle(.bordered)
            }
            Spacer()
        }
        .pairingScreen()
        #if os(iOS)
        .sheet(isPresented: $scanning) {
            QRScannerSheet { text in
                scanning = false
                guard let link = AppModel.parsePairing(text) else { return }
                model.allowing = nil
                Task {
                    do { try await model.pair(link) }
                    catch { model.allowing = Allowing(claim: allowing.claim, refused: AttributedString(LoadFailure(error).message)) }
                }
            }
        }
        #endif
    }
}

/// Settings › Pair a device: a QR another device scans to sign in as you, with how long it lasts,
/// the link to copy (for a Mac, which has no camera to scan with), and a new code once it runs out.
struct PairDeviceView: View {
    /// big enough for a phone's camera across a desk: 260 was hard to scan from the Mac (James, channel 649 [9157])
    #if os(macOS)
    static let qrSize: CGFloat = 380
    #else
    static let qrSize: CGFloat = 340
    #endif
    @Environment(AppModel.self) private var model
    @State private var code: BoardV1.PairingCode?
    @State private var expires: Double = 0
    @State private var failure: String?
    @State private var copied = false

    var body: some View {
        VStack(spacing: Space.l) {
            Text("On your new iPad, iPhone or Mac, open Pointman and scan this code, or use the Camera app. That device signs in as you, and shows in Settings › Account & devices.")
                .font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if let code {
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    if let left = Pairing.left(until: expires, now: context.date) {
                        VStack(spacing: Space.m) {
                            if let image = Pairing.qr(code.link) {
                                Image(decorative: image, scale: 1).interpolation(.none).resizable().scaledToFit()
                                    .padding(Space.m)
                                    .background(.white, in: RoundedRectangle(cornerRadius: Radius.card))
                                    .frame(maxWidth: Self.qrSize)
                                    .accessibilityLabel("Pairing code")
                            }
                            Text("Works once, for \(left) more").font(.footnote.monospacedDigit()).foregroundStyle(.secondary)
                        }
                    } else {
                        VStack(spacing: Space.m) {
                            Image(systemName: "clock.badge.xmark").font(.system(size: 44)).foregroundStyle(.secondary)
                            Text("This code has run out.").font(.headline)
                            Button("New code") { Task { await make() } }.inkButton()
                        }
                        .frame(minHeight: 260)
                    }
                }
                Button {
                    copy(code.link)
                    copied = true
                } label: {
                    Label(copied ? "Copied" : "Copy link", systemImage: copied ? "checkmark" : "doc.on.doc")
                }
                .buttonStyle(.bordered)
            } else if let failure {
                VStack(spacing: Space.m) {
                    Text(failure).foregroundStyle(Tone.needsYou).multilineTextAlignment(.center)
                    Button("Try again") { Task { await make() } }
                }
                .frame(minHeight: 260)
            } else {
                MarkLoader().frame(minHeight: 260)
            }
        }
        .padding(Space.xl)
        .frame(maxWidth: Self.qrSize + 2 * Space.xl + 40)
        .frame(maxWidth: .infinity)
        .navigationTitle("Pair a device")
        .task { await make() }
    }

    private func make() async {
        guard let api = model.api else { return }
        failure = nil
        copied = false
        do {
            let made = try await BoardV1(api).newPairing()
            expires = made.expiresAt ?? Date().timeIntervalSince1970 + 600
            code = made
        } catch {
            code = nil
            failure = (error as? BoardV1.Failure)?.message ?? LoadFailure.line("Couldn't make a code", error)
        }
    }

    private func copy(_ text: String) {
        #if os(iOS)
        UIPasteboard.general.string = text
        #else
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #endif
    }
}

extension AttributedString {
    /// Our own sentence, its backticks drawn as code. A board's or a Mac's words go in as plain `AttributedString(_:)`. A static
    /// func, not an init: an unlabelled `AttributedString.init` (as in `.map(AttributedString.init)`) would match it too.
    static func ours(_ words: String) -> AttributedString {
        (try? AttributedString(markdown: words, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(words)
    }
}
