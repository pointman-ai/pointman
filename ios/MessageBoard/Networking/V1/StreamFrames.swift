import Foundation

// The stream's frames (docs/dev/stream.md; stream.proto, TYPES-12): every frame on /v1/stream is one `Frame` in
// protobuf's standard JSON, its kind the one key that's set (`{"termCtl": {"id": …, "resize": {…}}}`). The types are
// the generated client's (Components.Schemas.Frame, from core's spec), read and written here with the same JSON rules:
// camelCase, ids as messages, 64-bit numbers as strings, times as RFC 3339, empty fields left out. A kind, an op or a
// field this app doesn't know reads as unset and is skipped. The direct paths to a node (TerminalDirect.swift) keep
// their own JSON.

typealias Frame = Components.Schemas.Frame

enum StreamFrames {
    /// The protocol the apps speak (stream.proto's, from the switch).
    static let version = 2

    /// The app's hello: which app, and its version. No `after`: its events start from now (the apps read events from
    /// ListEvents, not the stream).
    static func hello(app: String, version: String) -> Frame {
        Frame(appHello: .init(app: app, _protocol: Int64(Self.version), version: version))
    }

    /// A frame as the wire has it.
    static func data(_ frame: Frame) -> Data? { try? BoardV1.protoEncoder.encode(frame) }

    /// A frame from the wire; nil for text that isn't one.
    static func frame(_ data: Data) -> Frame? { try? BoardV1.decode(Frame.self, from: data) }

    /// Core's word when it turns down a hello it can't take (a protocol it doesn't speak): one frame in the stream's
    /// shape before the switch, `{"t": "error", "error": "Pointman needs an update…"}`, so an app from before can say
    /// why too, then a close with 4400. nil for anything else.
    static func refusal(_ data: Data) -> String? {
        guard let old = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any], old["t"] as? String == "error" else { return nil }
        return old["error"] as? String ?? ""
    }

    /// A uint64 as protobuf's JSON has it, a string (unset: 0); nil for one that isn't a number.
    static func number(_ text: String?) -> UInt64? {
        guard let text, !text.isEmpty else { return 0 }
        return UInt64(text)
    }

    /// The other way: 0 is left out, as protobuf's JSON leaves out an unset field.
    static func text(_ n: UInt64) -> String? { n == 0 ? nil : String(n) }
}

/// Core turned the stream down at hello: an app it can't talk to (it needs an update), or a token it won't take. Said
/// as core said it; nothing tries again on its own.
struct StreamRefused: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}
