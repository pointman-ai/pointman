// Records term_session.jsonl: an agent's session as the node sends it to the app on the stream (protocol 2's
// typed Frames, docs/dev/stream.md), sealed with CryptoKit as the apps seal (docs/dev/terminals.md: ChaCha20-Poly1305,
// the nonce the direction then the seq, big-endian; epoch n's key HKDF-SHA256 of the terminal's, info
// "pointman-term-epoch-v1" ‖ n). The terminal's key is 32 nines, as in the node's known answers.
//
//   swift record_term_session.swift > term_session.jsonl
import CryptoKit
import Foundation

let key = SymmetricKey(data: Data(repeating: 9, count: 32))
func epoch(_ n: UInt32) -> SymmetricKey {
    if n == 0 { return key }
    var info = Data("pointman-term-epoch-v1".utf8)
    withUnsafeBytes(of: n.bigEndian) { info.append(contentsOf: $0) }
    return HKDF<SHA256>.deriveKey(inputKeyMaterial: key, info: info, outputByteCount: 32)
}
func seal(_ text: String, seq: UInt64, epoch e: UInt32) -> String {
    var n = Data()
    withUnsafeBytes(of: UInt32(1).bigEndian) { n.append(contentsOf: $0) }  // node → app
    withUnsafeBytes(of: seq.bigEndian) { n.append(contentsOf: $0) }
    let box = try! ChaChaPoly.seal(Data(text.utf8), using: epoch(e), nonce: ChaChaPoly.Nonce(data: n))
    return (box.ciphertext + box.tag).base64EncodedString()
}
func line(_ o: [String: Any]) {
    let d = try! JSONSerialization.data(withJSONObject: o, options: [.sortedKeys, .withoutEscapingSlashes])
    print(String(data: d, encoding: .utf8)!)
}
let t: [String: Any] = ["id": "term_7"]
func term(_ text: String, _ seq: UInt64, epoch e: UInt32 = 0) {
    var f: [String: Any] = ["terminal": t, "data": seal(text, seq: seq, epoch: e)]
    if seq > 0 { f["seq"] = String(seq) }  // an int64 is a string in the standard JSON, and 0 is left out
    line(["term": f])
}
func ctl(_ op: String, _ body: [String: Any]) { line(["termCtl": ["terminal": t, op: body]]) }

ctl("opened", ["cols": 100, "rows": 30])
term("\u{1b}[2J\u{1b}[H\u{1b}[1m> \u{1b}[0mVEL-47\r\n", 0)                 // a session's first: its screen
term("\u{1b}[32m\u{25cf}\u{1b}[0m Read(lib.rs)\r\n", 1)
term("\u{1b}[32m\u{25cf}\u{1b}[0m Read(lib.rs)\r\n", 1)                    // the same frame again: dropped
line(["term": ["terminal": ["id": "term_9"], "seq": "2", "data": seal("not ours", seq: 2, epoch: 0)]])
term("  Read 977 lines\r\n", 2)
ctl("away", [:])
ctl("resumed", ["epoch": 1, "screen": true])
term("\u{1b}[2J\u{1b}[Hback\r\n", 0, epoch: 1)                           // epoch 1 counts from 0 again
term("late from before\r\n", 3)                                            // epoch 0's straggler: dropped
term("\u{1b}[32m\u{25cf}\u{1b}[0m Done\r\n", 1, epoch: 1)
ctl("closed", ["reason": "the session ended"])
FileHandle.standardError.write(Data((epoch(1).withUnsafeBytes { Data($0) }.map { String(format: "%02x", $0) }.joined() + "\n").utf8))
