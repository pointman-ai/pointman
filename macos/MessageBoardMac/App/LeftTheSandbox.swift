import Foundation

/// Pointman for Mac ran in the App Sandbox until 19 Oct 2026, and its settings were kept in its container. Out of the
/// sandbox (James, thread 1018 [13712]: a sandboxed app can't register This Mac's node), UserDefaults reads
/// ~/Library/Preferences instead, so what the container's file has is carried over, once, at the first launch: each
/// key this Mac doesn't have yet (a key set since wins). The container itself is left as it was. Caches and offline
/// files aren't carried: the app fetches them again.
enum LeftTheSandbox {
    /// set once the container's settings are carried over (or there were none)
    static let doneKey = "settingsFromTheSandbox"

    /// The container's settings file for `bundle` under `home`.
    static func containerSettings(home: URL, bundle: String) -> URL {
        home.appending(path: "Library/Containers/\(bundle)/Data/Library/Preferences/\(bundle).plist")
    }

    /// Carries the container's settings into `defaults`, once. Its keys, as carried (none: nothing to carry, or done).
    @discardableResult
    static func carryOver(into defaults: UserDefaults = .standard, home: URL = URL(filePath: NSHomeDirectory()),
                          bundle: String? = Bundle.main.bundleIdentifier) -> [String] {
        guard let bundle, !defaults.bool(forKey: doneKey) else { return [] }
        defer { defaults.set(true, forKey: doneKey) }
        guard let data = try? Data(contentsOf: containerSettings(home: home, bundle: bundle)),
              let kept = (try? PropertyListSerialization.propertyList(from: data, format: nil)) as? [String: Any] else { return [] }
        var carried: [String] = []
        for (key, value) in kept.sorted(by: { $0.key < $1.key }) where key != doneKey && defaults.object(forKey: key) == nil {
            defaults.set(value, forKey: key)
            carried.append(key)
        }
        return carried
    }
}
