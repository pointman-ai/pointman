import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI
#if os(iOS)
import UIKit
#endif

// Pairing a new device from an app you're signed in on (James, thread 649 [1990]; core's side
// 6231d43, [1999]): Settings › Pair a device asks core for a one-time code (10 minutes) and shows
// its link as a QR; the new iPad, iPhone or Mac scans or pastes it and trades the code for its own
// app token (POST /v1/pair), signed in as you. No node is involved, and the QR never holds a token.
// `mb pair`'s links, which carry a token, still work. Shared with the Mac.

/// A pairing link: dailies://pair?url=…&code=… (a one-time code from another of your apps) or
/// …&token=… (`mb pair`'s, a token itself).
struct PairingLink: Hashable, Identifiable {
    let url: URL
    let token: String?
    let code: String?
    let name: String?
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
        Host.current().localizedName ?? "Mac"
        #endif
    }

    /// Trades a one-time code for this device's own app token (no token needed to ask).
    static func redeem(code: String, name: String, at server: URL) async throws -> String {
        var req = URLRequest(url: server.appending(path: "v1/pair"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: ["code": code, "name": name])
        let (data, response) = try await Wire.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let body = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        guard (200..<300).contains(status), let token = body?["token"] as? String else {
            let message = (body?["error"] as? [String: Any])?["message"] as? String
            throw BoardV1.Failure(status: status, code: "pairing",
                                  message: message ?? "The board didn't take that code. Ask for a new one.")
        }
        return token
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
    func pair(_ link: PairingLink) async throws {
        if let token = link.token { return try await pair(url: link.url, token: token, name: link.name) }
        guard let code = link.code else { return }
        let name = link.name ?? Pairing.deviceName
        let token = try await Pairing.redeem(code: code, name: name, at: link.url)
        try await pair(url: link.url, token: token, name: name)
    }
}

/// Settings › Pair a device: a QR another device scans to sign in as you, with how long it lasts,
/// the link to copy (for a Mac, which has no camera to scan with), and a new code once it runs out.
struct PairDeviceView: View {
    /// big enough for a phone's camera across a desk: 260 was hard to scan from the Mac (James, thread 649 [9157])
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
