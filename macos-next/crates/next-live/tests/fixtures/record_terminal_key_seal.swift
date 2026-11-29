// A terminal's key sealed to a machine as the SwiftUI app seals it (VaultSeal.seal in ios/MessageBoard/Support/
// Secrets.swift, in the terminal's domain: Support/Terminals.swift's keyInfo and keyContext), with the ephemeral key
// and the nonce fixed so the answer is known: next-live's seal (src/open.rs) must give the same bytes.
//   swift record_terminal_key_seal.swift
// prints the machine's public key, then the sealed key (base64 of ephemeral key ‖ nonce ‖ ciphertext ‖ tag).

import CryptoKit
import Foundation

let machine = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: Data(repeating: 9, count: 32))
let ephemeral = try Curve25519.KeyAgreement.PrivateKey(rawRepresentation: Data(repeating: 7, count: 32))
let theirs = machine.publicKey.rawRepresentation
let mine = ephemeral.publicKey.rawRepresentation
let shared = try ephemeral.sharedSecretFromKeyAgreement(with: machine.publicKey)
let key = shared.hkdfDerivedSymmetricKey(using: SHA256.self, salt: mine + theirs,
                                         sharedInfo: Data("pointman terminal v1".utf8), outputByteCount: 32)
let box = try ChaChaPoly.seal(Data(repeating: 0x42, count: 32), using: key, nonce: try ChaChaPoly.Nonce(data: Data(1...12)),
                              authenticating: Data("mac-m4\nshell".utf8))
print(theirs.base64EncodedString())
print((mine + box.combined).base64EncodedString())
