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

    /// Trusts `pin`'s key, and only it, at `url`'s address from now on (a pairing link's). Connections already open go.
    static func keep(_ pin: String, for url: URL) {
        guard let place = place(url) else { return }
        var pins = UserDefaults.standard.dictionary(forKey: defaultsKey) as? [String: String] ?? [:]
        pins[place] = pin
        UserDefaults.standard.set(pins, forKey: defaultsKey)
        _ = Wire.shared.retire(Wire.shared.session)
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
    static func answer(_ challenge: URLAuthenticationChallenge) -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust, let trust = space.serverTrust,
              let pin = pin(at: place(space.host, space.port)) else { return (.performDefaultHandling, nil) }
        if matches(trust, pin: pin) { return (.useCredential, URLCredential(trust: trust)) }
        NotificationCenter.default.post(name: .boardKeyChanged, object: nil, userInfo: ["host": space.host])
        return (.cancelAuthenticationChallenge, nil)
    }

    /// The Wire's sessions' delegate, and `session`'s: every request to core is checked by `answer`.
    final class Delegate: NSObject, URLSessionDelegate {
        func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
            let (disposition, credential) = PinnedTrust.answer(challenge)
            completionHandler(disposition, credential)
        }
    }

    static let delegate = Delegate()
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
