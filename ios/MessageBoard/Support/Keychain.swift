import Foundation
import os
import Security

enum Keychain {
    /// The items' service: the name the first app gave it. The Mac shares this file and keeps its bundle id, so
    /// a new name would sign it out; the iPhone app under ai.pointman.ios starts with no items either way (MB-119).
    private static var service: String { PairedBoard.keychain("ai.aurelio.dailies") }

    /// A harness's items (keys-smoke), in memory and never SecItem: an ad-hoc signed harness is a new app to macOS
    /// with every build, so reading any item had macOS ask for James's password on his screen, and the run waited
    /// on it (approveapps, thread 10562 [11425]: 18 min in SecItemCopyMatching, from Settings' Switch Workspace).
    /// On the Mac it starts that way in anything but Pointman itself (`startsInMemory`).
    nonisolated(unsafe) private static var memory: [String: String]? = startsInMemory ? [:] : nil
    private static let lock = NSLock()
    private static let log = Logger(subsystem: "ai.aurelio.messageboard", category: "keychain")

    /// From here on, items live in this process's memory only (a harness calls it first thing).
    static func inMemory() { lock.withLock { memory = [:] } }

    /// Whether items live in memory only: DeviceKey and MachineTrust keep theirs there too, so a harness or a test
    /// makes no SecItem call at all (MB-740).
    static var inMemoryOnly: Bool { lock.withLock { memory != nil } }

    /// On the Mac, only Pointman itself, outside XCTest, uses the login Keychain (MB-740). The bench, keys-smoke and
    /// the test host are each a new build to macOS, so each read of an item another build made asked James for his
    /// password, even after "Always Allow": 34 of 36 prompts in an afternoon (shipwright, thread 26805 [28079]).
    /// Those run under their own bundle ids (ai.aurelio.renderbench…, ai.aurelio.keyssmoke…) or with XCTest loaded.
    static var startsInMemory: Bool {
        #if os(macOS)
        Bundle.main.bundleIdentifier != "ai.aurelio.messageboard.mac" || NSClassFromString("XCTestCase") != nil
            || ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
        #else
        false
        #endif
    }

    /// What the Keychain gave for each key, read once a launch (MB-739): a read of an item that trusts another build asks for
    /// the login password, and on the main thread the window waited on it (12 reads at every launch). The values are
    /// the ones the app keeps itself, so holding them is what it already did in its own model.
    nonisolated(unsafe) private static var seen: [String: String?] = [:]

    #if DEBUG
    /// Tests: forgets what was read, as at a fresh launch.
    static func dropSeenForTests() { lock.withLock { seen = [:] } }
    #endif

    /// Reads `keys` off the main thread, once, so `get` on the main thread answers from memory.
    static func preload(_ keys: [String]) async {
        if inMemoryOnly { return }
        await Task.detached(priority: .userInitiated) {
            for key in keys where lock.withLock({ seen[key] == nil }) {
                let value = read(key)
                lock.withLock { seen[key] = .some(value) }
            }
        }.value
    }

    static func set(_ value: String, for key: String) {
        if lock.withLock({ memory != nil }) { return lock.withLock { memory?[key] = value } }
        lock.withLock { seen[key] = .some(value) }
        delete(key, forget: false)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
            kSecValueData as String: Data(value.utf8),
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlock,
        ]
        SecItemAdd(query as CFDictionary, nil)
    }

    static func get(_ key: String) -> String? {
        if let items = lock.withLock({ memory }) { return items[key] }
        if let known = lock.withLock({ seen[key] }) { return known }
        // Not read yet: never on the main thread, where a prompt would freeze the window. The app waits for `preload`
        // before it asks (AppModel.loadKeychain); tests have the Keychain to themselves.
        if Thread.isMainThread && NSClassFromString("XCTestCase") == nil {
            log.fault("Keychain.get(\(key, privacy: .public)) on the main thread before it was preloaded: answered nil")
            assertionFailure("Keychain key \(key) wasn't preloaded; add it to AppModel.loadKeychain")
            return nil
        }
        let value = read(key)
        lock.withLock { seen[key] = .some(value) }
        return value
    }

    private static func read(_ key: String) -> String? {
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
            kSecReturnData as String: true,
        ]
        var out: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &out) == errSecSuccess, let data = out as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    static func delete(_ key: String) { delete(key, forget: true) }

    private static func delete(_ key: String, forget: Bool) {
        if lock.withLock({ memory != nil }) { return lock.withLock { memory?[key] = nil } }
        if forget { lock.withLock { seen[key] = .some(nil) } }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
        ]
        SecItemDelete(query as CFDictionary)
    }
}
