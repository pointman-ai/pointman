import Foundation
#if os(macOS)
import SystemConfiguration

/// This Mac's name (macOS only: SCDynamicStore isn't on iOS, whose callers use UIDevice), taken from the system's settings with no lookup. `Host.current()` and `ProcessInfo.hostName`
/// resolve the Mac's names and addresses, `.local` included, which is an mDNS query macOS counts as a "find devices
/// on local networks?" request: an ad hoc signed harness (RenderBench, keys-smoke) raised the alert for it with every
/// build (MB-812). `SCDynamicStore` reads the same names from the configuration without asking the network.
enum ThisMacName {
    /// The name shown for this Mac (System Settings › Sharing's computer name), nil when the system gives none.
    static func shown(computerName: () -> String? = ThisMacName.systemComputerName) -> String? {
        let name = computerName()?.trimmingCharacters(in: .whitespaces)
        return name?.isEmpty == false ? name : nil
    }

    /// The host name before its first dot, the way the node takes it (node/src/config.rs): `gethostname` alone, so
    /// this Mac's name agrees with the node's whatever LocalHostName says.
    static func host(gethostname: () -> String? = ThisMacName.systemHostName) -> String? {
        guard let first = gethostname()?.split(separator: ".").first else { return nil }
        let trimmed = first.trimmingCharacters(in: .whitespaces)
        return trimmed.isEmpty ? nil : trimmed
    }

    static func systemComputerName() -> String? {
        SCDynamicStoreCopyComputerName(nil, nil).map { $0 as NSString as String }
    }

    static func systemHostName() -> String? {
        var buffer = [CChar](repeating: 0, count: 256)
        guard gethostname(&buffer, buffer.count) == 0 else { return nil }
        return String(cString: buffer)
    }
}
#endif
