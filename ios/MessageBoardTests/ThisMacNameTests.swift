#if os(macOS)
import XCTest
@testable import Message_Board

final class ThisMacNameTests: XCTestCase {
    /// MB-812: the Mac's name comes from the system's settings, never from `Host` or `ProcessInfo.hostName`: those
    /// resolve the Mac's names over mDNS, and an ad hoc signed harness raised "find devices on local networks?" for it.
    func testThisMacsNameIsTakenWithNoLookup() throws {
        XCTAssertEqual(ThisMacName.shown(computerName: { " James's MacBook Air " }), "James's MacBook Air")
        XCTAssertNil(ThisMacName.shown(computerName: { " " }))
        XCTAssertNil(ThisMacName.shown(computerName: { nil }))
        XCTAssertEqual(ThisMacName.host(localHostName: { "Jamess-MacBook-Air" }, gethostname: { "other.local" }), "Jamess-MacBook-Air")
        XCTAssertEqual(ThisMacName.host(localHostName: { nil }, gethostname: { "studio.local" }), "studio")
        XCTAssertNil(ThisMacName.host(localHostName: { "" }, gethostname: { nil }))
        XCTAssertFalse((ThisMacName.systemHostName() ?? "").isEmpty, "this machine's own hostname")

        // the three places and the helper never name a call that looks the Mac up
        let ios = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        for path in ["MessageBoard/Support/ThisMacName.swift", "MessageBoard/Support/Pairing.swift",
                     "MessageBoard/Support/DeviceKey.swift", "../macos/MessageBoardMac/Support/ThisMacNode.swift"] {
            let code = try String(contentsOf: ios.appendingPathComponent(path), encoding: .utf8)
                .split(separator: "\n").filter { !$0.trimmingCharacters(in: .whitespaces).hasPrefix("//") }.joined(separator: "\n")
            XCTAssertFalse(code.contains("Host.current()"), "\(path) looks the Mac up")
            XCTAssertFalse(code.contains("processInfo.hostName"), "\(path) looks the Mac up")
        }
    }
}
#endif
