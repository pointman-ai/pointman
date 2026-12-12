import CryptoKit
import Foundation
import Security

extension Notification.Name {
    /// A pinned board answered with another key: `host` in userInfo. Nothing was sent to it.
    static let boardKeyChanged = Notification.Name("boardKeyChanged")
}

/// A board on your Wi-Fi has a certificate it made itself, so no authority vouches for it. Its pairing link carries its
/// key's hash (`pin=sha256/<base64 of SHA-256 over the certificate's SubjectPublicKeyInfo>`), kept here for that address.
/// There, that key is the only one trusted: not the system's roots, not the address's name. A certificate renewed on the
/// same key keeps working. A changed key is refused and said (`.boardKeyChanged`); only a new pairing link trusts another.
enum PinnedTrust {
    static let defaultsKey = "boardPins"

    /// "host:port", as a link's address and a TLS challenge both give it
    static func place(_ host: String, _ port: Int) -> String { "\(host.lowercased()):\(port)" }

    static func place(_ url: URL) -> String? {
        guard let host = url.host(percentEncoded: false) else { return nil }
        return place(host, url.port ?? (url.scheme == "http" ? 80 : 443))
    }

    /// The pin kept for `place`, if the board there was paired by its key.
    static func pin(at place: String) -> String? {
        (UserDefaults.standard.dictionary(forKey: defaultsKey) as? [String: String])?[place]
    }

    /// Trusts `pin`'s key, and only it, at `url`'s address from now on: once its Mac has allowed this device. Connections
    /// already open go. An address that isn't on your network (`isNearby`) is never pinned.
    static func keep(_ pin: String, for url: URL) {
        guard let place = place(url), isNearby(url) else { return }
        var pins = UserDefaults.standard.dictionary(forKey: defaultsKey) as? [String: String] ?? [:]
        pins[place] = pin
        UserDefaults.standard.set(pins, forKey: defaultsKey)
        _ = Wire.shared.retire(Wire.shared.session)
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var claiming: [String: String] = [:]

    /// Trusts `pin` at `url`'s address for one claim only, on the claim's own sessions (`Wire(claims: true)`), over any
    /// pin kept there; nil ends it. Nothing is kept. The app's other requests there carry the old token, so they stay
    /// held to the kept pin: a board answering with the claim's key refuses them until the Mac allows it.
    static func claiming(_ pin: String?, at url: URL) {
        guard let place = place(url), pin == nil || isNearby(url) else { return }
        lock.withLock { claiming[place] = pin }
        for wire in [Wire.shared, Pairing.wire] { _ = wire.retire(wire.session) }
    }

    /// The pin a TLS challenge at `place` is held to: on a claim's session its claim's, else the one kept.
    static func trusted(at place: String, claim: Bool = false) -> String? {
        (claim ? lock.withLock { claiming[place] } : nil) ?? pin(at: place)
    }

    static func claimOpen(at place: String) -> Bool { lock.withLock { claiming[place] != nil } }

    /// Whether `url` is on your own network: a private, link-local or loopback IP, or a `.local` name. Only such an
    /// address can be pinned, so a link can't move a public board (hosted Pointman) off the system's roots.
    static func isNearby(_ url: URL) -> Bool {
        guard let host = url.host(percentEncoded: false)?.lowercased().trimmingCharacters(in: CharacterSet(charactersIn: "[]")) else { return false }
        if host.hasSuffix(".local") { return true }
        var v4 = in_addr(), v6 = in6_addr()
        if inet_pton(AF_INET, host, &v4) == 1 {
            let b = withUnsafeBytes(of: v4) { Array($0) }
            return b[0] == 10 || b[0] == 127 || (b[0] == 172 && (16...31).contains(b[1])) || (b[0] == 192 && b[1] == 168) || (b[0] == 169 && b[1] == 254)
        }
        guard inet_pton(AF_INET6, host, &v6) == 1 else { return false }
        let b = withUnsafeBytes(of: v6) { Array($0) }
        return b[0] & 0xfe == 0xfc || (b[0] == 0xfe && b[1] & 0xc0 == 0x80) || b == [UInt8](repeating: 0, count: 15) + [1]
    }

    /// "sha256/<base64>" of a certificate's key; nil if its DER can't be read.
    static func pin(of certificate: SecCertificate) -> String? {
        guard let key = spki(SecCertificateCopyData(certificate) as Data) else { return nil }
        return "sha256/" + Data(SHA256.hash(data: key)).base64EncodedString()
    }

    /// Whether the leaf `trust` was offered is `pin`'s key. Nothing else counts: a chain the system trusts with another
    /// key is refused.
    static func matches(_ trust: SecTrust, pin: String) -> Bool {
        guard let leaf = (SecTrustCopyCertificateChain(trust) as? [SecCertificate])?.first else { return false }
        return Self.pin(of: leaf) == pin
    }

    /// A TLS challenge's answer: a pinned address's own key is trusted, any other there refused (and said); an address
    /// with no pin is the system's to judge, as before.
    static func answer(_ challenge: URLAuthenticationChallenge, claim: Bool = false) -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        let space = challenge.protectionSpace, at = place(space.host, space.port)
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust, let trust = space.serverTrust,
              let pin = trusted(at: at, claim: claim) else { return (.performDefaultHandling, nil) }
        if matches(trust, pin: pin) { return (.useCredential, URLCredential(trust: trust)) }
        // a claim there has its own screen, which says how it went: the app's other requests just wait for it
        if !claimOpen(at: at) { NotificationCenter.default.post(name: .boardKeyChanged, object: nil, userInfo: ["host": space.host]) }
        return (.cancelAuthenticationChallenge, nil)
    }

    /// The Wire's sessions' delegate, and `session`'s: every request to core is checked by `answer`. `claim`: a
    /// claim's own sessions, which alone trust its key.
    final class Delegate: NSObject, URLSessionDelegate {
        let claim: Bool
        init(claim: Bool) { self.claim = claim }

        func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
            let (disposition, credential) = PinnedTrust.answer(challenge, claim: claim)
            completionHandler(disposition, credential)
        }
    }

    static let delegate = Delegate(claim: false), claimDelegate = Delegate(claim: true)
    /// For a WebSocket to core (the stream), which isn't on the Wire.
    static let session = URLSession(configuration: .default, delegate: delegate, delegateQueue: nil)

    /// The DER SubjectPublicKeyInfo inside a certificate's DER: tbsCertificate's seventh field (after an optional
    /// version, the serial, signature, issuer, validity and subject). Nil if it isn't shaped so.
    static func spki(_ der: Data) -> Data? {
        let d = [UInt8](der)
        guard let cert = element(d, at: 0, tag: 0x30), let tbs = element(d, at: cert.body.lowerBound, tag: 0x30) else { return nil }
        var i = tbs.body.lowerBound
        if i < d.count, d[i] == 0xA0, let version = element(d, at: i, tag: 0xA0) { i = version.all.upperBound }
        for _ in 0..<5 {
            guard let field = element(d, at: i, tag: nil) else { return nil }
            i = field.all.upperBound
        }
        guard let key = element(d, at: i, tag: 0x30), key.all.upperBound <= tbs.body.upperBound else { return nil }
        return Data(d[key.all])
    }

    /// The DER element at `i`: all of it and its contents. Nil if it runs past the end or isn't `tag`.
    private static func element(_ d: [UInt8], at i: Int, tag: UInt8?) -> (all: Range<Int>, body: Range<Int>)? {
        guard i + 2 <= d.count, tag == nil || d[i] == tag else { return nil }
        var length = Int(d[i + 1]), at = i + 2
        if length & 0x80 != 0 {
            let bytes = length & 0x7f
            guard (1...4).contains(bytes), at + bytes <= d.count else { return nil }
            length = d[at..<at + bytes].reduce(0) { $0 << 8 | Int($1) }
            at += bytes
        }
        guard at + length <= d.count else { return nil }
        return (i..<at + length, at..<at + length)
    }
}
