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

    #if os(macOS)
    /// MB-740: the Mac's test host is a new build to macOS each time, so a read of an item another build made asked James
    /// for his password on his screen. Its items, device key and trusted machines live in memory only.
    func testTheMacTestHostNeverTouchesTheKeychain() throws {
        XCTAssertTrue(Keychain.startsInMemory)
        XCTAssertTrue(Keychain.inMemoryOnly)
        let saved = MachineTrust.all()
        defer { MachineTrust.save(saved) }
        MachineTrust.trust("7574198efee49ade", for: "mb740")
        XCTAssertTrue(MachineTrust.isTrusted("7574-198E-FEE4-9ADE", for: "mb740"), "kept in memory")
    }
    #endif
}
