import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// MB-739: the Keychain is read once a launch, off the main thread; the main thread answers from memory.
final class KeychainPreloadTests: XCTestCase {
    func testPreloadThenGetAnswersFromMemory() async {
        let key = "mb739-\(UUID().uuidString)"
        Keychain.set("v1", for: key)
        defer { Keychain.delete(key) }
        await Keychain.preload([key])
        XCTAssertEqual(Keychain.get(key), "v1")
        Keychain.delete(key)
        XCTAssertNil(Keychain.get(key), "a delete is remembered, not read again")
    }

    func testColdLaunchFindsTheItemAfterPreload() async {
        let key = "mb739-cold-\(UUID().uuidString)"
        Keychain.set("tok", for: key)
        defer { Keychain.delete(key) }
        Keychain.dropSeenForTests()                      // a fresh launch: nothing read yet
        await Keychain.preload([key])
        XCTAssertEqual(Keychain.get(key), "tok")
    }

    func testPreloadOfMissingKeyIsRemembered() async {
        let key = "mb739-missing-\(UUID().uuidString)"
        await Keychain.preload([key])
        XCTAssertNil(Keychain.get(key))
    }

    func testMachineTrustPreloadsOffMain() async {
        await Task.detached { MachineTrust.preload() }.value
        _ = MachineTrust.all()
    }
}
