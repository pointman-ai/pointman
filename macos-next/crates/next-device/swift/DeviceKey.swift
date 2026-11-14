// Pointman Next's device key, kept as the SwiftUI app keeps its own (ios/MessageBoard/Support/DeviceKey.swift, N3):
// a P-256 key made in the Secure Enclave that signs with no prompt while the Mac is unlocked
// (kSecAttrAccessibleWhenUnlockedThisDeviceOnly, .privateKeyUsage), the enclave's handle to it kept in a
// generic-password Keychain item (the service given, account "p256-signing", described "none": made asking for
// nothing). The private half never leaves the chip. src/enclave.rs calls these through C; nothing here logs a key.
//
// Errors are codes: 0 is done; 1, no Secure Enclave here; 2, the enclave refused (CryptoKit); 3, the buffer was too
// small; anything else is the Keychain's OSStatus.

import CryptoKit
import Foundation
import LocalAuthentication
import Security
import SystemConfiguration

private let account = "p256-signing"
/// what a key made now is kept as asking for: nothing (DeviceKey.signsUnasked)
private let signsUnasked = "none"

private struct Failed: Error { let code: Int32 }

/// What the Keychain gave for each service, read once a launch (MB-720: on the Mac a read of an item that trusts
/// another build asks for the login password each time).
private let lock = NSLock()
nonisolated(unsafe) private var kept: [String: Data] = [:]

private func query(_ service: String, _ account: String) -> [String: Any] {
    [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
}

private func read(_ service: String, _ account: String) throws -> Data? {
    var q = query(service, account)
    q[kSecReturnData as String] = true
    var out: AnyObject?
    let status = SecItemCopyMatching(q as CFDictionary, &out)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess else { throw Failed(code: status) }
    guard let data = out as? Data else { throw Failed(code: errSecDecode) }
    return data
}

/// the key's blob, made and kept the first time it's asked for
private func blob(_ service: String) throws -> Data {
    lock.lock()
    defer { lock.unlock() }
    if let held = kept[service] { return held }
    if let found = try read(service, account) {
        kept[service] = found
        return found
    }
    guard SecureEnclave.isAvailable else { throw Failed(code: 1) }
    guard let access = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage], nil) else {
        throw Failed(code: errSecParam)
    }
    let made: Data
    do {
        made = try SecureEnclave.P256.Signing.PrivateKey(compactRepresentable: false, accessControl: access).dataRepresentation
    } catch {
        throw Failed(code: 2)
    }
    var q = query(service, account)
    q[kSecValueData as String] = made
    q[kSecAttrDescription as String] = signsUnasked
    q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    let status = SecItemAdd(q as CFDictionary, nil)
    if status == errSecDuplicateItem {
        // another made one first: theirs is the key, read it rather than trust this one
        guard let theirs = try read(service, account) else { throw Failed(code: status) }
        kept[service] = theirs
        return theirs
    }
    guard status == errSecSuccess else { throw Failed(code: status) }
    kept[service] = made
    return made
}

private func key(_ service: String) throws -> SecureEnclave.P256.Signing.PrivateKey {
    let data = try blob(service)
    do {
        return try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: data)
    } catch {
        throw Failed(code: 2)
    }
}

private func run(_ body: () throws -> Void) -> Int32 {
    do {
        try body()
        return 0
    } catch let f as Failed {
        return f.code
    } catch {
        return 2
    }
}

/// Whether the Secure Enclave can make keys here (not an Intel Mac without a T2).
@_cdecl("next_device_enclave")
public func nextDeviceEnclave() -> Bool {
    SecureEnclave.isAvailable
}

/// The public half, X9.63 (65 bytes: 04 ‖ X ‖ Y), into `out`; the key is made if there's none.
@_cdecl("next_device_public_key")
public func nextDevicePublicKey(_ service: UnsafePointer<CChar>, _ out: UnsafeMutablePointer<UInt8>) -> Int32 {
    run {
        let x963 = try key(String(cString: service)).publicKey.x963Representation
        guard x963.count == 65 else { throw Failed(code: 2) }
        x963.copyBytes(to: out, count: 65)
    }
}

/// ECDSA P-256 over SHA-256 of `data`: raw r ‖ s (64 bytes) into `out`.
@_cdecl("next_device_sign")
public func nextDeviceSign(_ service: UnsafePointer<CChar>, _ data: UnsafePointer<UInt8>, _ len: Int,
                           _ out: UnsafeMutablePointer<UInt8>) -> Int32 {
    run {
        let signed: Data
        do {
            signed = try key(String(cString: service)).signature(for: Data(bytes: data, count: len)).rawRepresentation
        } catch let f as Failed {
            throw f
        } catch {
            throw Failed(code: 2)
        }
        guard signed.count == 64 else { throw Failed(code: 2) }
        signed.copyBytes(to: out, count: 64)
    }
}

/// A generic-password item's data (MachineTrust's list): its length in `len`, copied into `out` when it fits
/// (else 3, with the length needed); -1 in `len` when there's none.
@_cdecl("next_keychain_read")
public func nextKeychainRead(_ service: UnsafePointer<CChar>, _ account: UnsafePointer<CChar>,
                             _ out: UnsafeMutablePointer<UInt8>, _ cap: Int, _ len: UnsafeMutablePointer<Int>) -> Int32 {
    run {
        guard let data = try read(String(cString: service), String(cString: account)) else {
            len.pointee = -1
            return
        }
        len.pointee = data.count
        guard data.count <= cap else { throw Failed(code: 3) }
        data.copyBytes(to: out, count: data.count)
    }
}

/// Keeps `data` as the item, in place of what was there, readable while the Mac is unlocked (MachineTrust.save).
@_cdecl("next_keychain_write")
public func nextKeychainWrite(_ service: UnsafePointer<CChar>, _ account: UnsafePointer<CChar>,
                              _ data: UnsafePointer<UInt8>, _ len: Int) -> Int32 {
    run {
        let q = query(String(cString: service), String(cString: account))
        SecItemDelete(q as CFDictionary)
        var add = q
        add[kSecValueData as String] = Data(bytes: data, count: len)
        add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        let status = SecItemAdd(add as CFDictionary, nil)
        guard status == errSecSuccess else { throw Failed(code: status) }
    }
}

/// This Mac's name as System Settings › Sharing gives it (ThisMacName.shown), UTF-8 into `out`: its length, or -1
/// when there's none or it doesn't fit.
@_cdecl("next_device_computer_name")
public func nextDeviceComputerName(_ out: UnsafeMutablePointer<UInt8>, _ cap: Int) -> Int {
    guard let name = SCDynamicStoreCopyComputerName(nil, nil).map({ $0 as String })?.trimmingCharacters(in: .whitespaces),
          !name.isEmpty else { return -1 }
    let bytes = Array(name.utf8)
    guard bytes.count <= cap else { return -1 }
    out.update(from: bytes, count: bytes.count)
    return bytes.count
}

/// The device owner's check (LocalAuthentication's device-owner policy: Touch ID, or the login password), as the
/// SwiftUI app's OwnerCheck asks before Approve, Let in and Remove (TrustedDevices.swift), with `reason` saying what
/// for ("let mac-m4 run pm post as you"). Blocks the calling thread until it's answered, so never call it on the main
/// thread. 0: it's you; 4: cancelled; 5: no password set to check; 6: the check didn't pass; 7: it can't be asked here.
@_cdecl("next_device_owner_check")
public func nextDeviceOwnerCheck(_ reason: UnsafePointer<CChar>) -> Int32 {
    let context = LAContext()
    var why: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &why) else {
        return why?.code == LAError.passcodeNotSet.rawValue ? 5 : 7
    }
    final class Answer: @unchecked Sendable { var code: Int32 = 6 }
    let answer = Answer()
    let done = DispatchSemaphore(value: 0)
    context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: String(cString: reason)) { ok, error in
        if ok {
            answer.code = 0
        } else if let e = error as? LAError, [.userCancel, .systemCancel, .appCancel].contains(e.code) {
            answer.code = 4
        } else {
            answer.code = 6
        }
        done.signal()
    }
    done.wait()
    return answer.code
}
