import Foundation
import Security

enum Keychain {
    /// The items' service: the name the first app gave it. The Mac shares this file and keeps its bundle id, so
    /// a new name would sign it out; the iPhone app under ai.pointman.ios starts with no items either way (MB-119).
    private static var service: String { PairedBoard.keychain("ai.aurelio.dailies") }

    /// A harness's items (keys-smoke), in memory and never SecItem: an ad-hoc signed harness is a new app to macOS
    /// with every build, so reading any item had macOS ask for James's password on his screen, and the run waited
    /// on it (approveapps, thread 10562 [11425]: 18 min in SecItemCopyMatching, from Settings' Switch Workspace).
    nonisolated(unsafe) private static var memory: [String: String]?
    private static let lock = NSLock()

    /// From here on, items live in this process's memory only (a harness calls it first thing).
    static func inMemory() { lock.withLock { memory = [:] } }

    static func set(_ value: String, for key: String) {
        if lock.withLock({ memory != nil }) { return lock.withLock { memory?[key] = value } }
        delete(key)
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

    static func delete(_ key: String) {
        if lock.withLock({ memory != nil }) { return lock.withLock { memory?[key] = nil } }
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: key,
        ]
        SecItemDelete(query as CFDictionary)
    }
}
