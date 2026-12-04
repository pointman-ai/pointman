import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Who else may use a secret, typed in the add card (James, 649 [6585]): whatever's between the handles,
/// they come out as @handles one space apart, and the one being typed is left for the @ list.
final class SecretHandlesTests: XCTestCase {
    func testWhateverIsBetweenThemTheyComeOutTheSame() {
        XCTAssertEqual(HandleList.formatted("boardsmith, spark"), "@boardsmith @spark")
        XCTAssertEqual(HandleList.formatted("@boardsmith,@spark,"), "@boardsmith @spark ")
        XCTAssertEqual(HandleList.formatted("boardsmith;  spark\n"), "@boardsmith @spark ")
        XCTAssertEqual(HandleList.formatted("@@Spark-Triage"), "@spark-triage")
        XCTAssertEqual(HandleList.handles(in: "@boardsmith, spark;@cairn "), ["boardsmith", "spark", "cairn"])
    }

    func testTheOneBeingTypedIsLeftForTheList() {
        XCTAssertEqual(HandleList.formatted(""), "")
        XCTAssertEqual(HandleList.formatted("b"), "@b")
        XCTAssertEqual(HandleList.formatted("@"), "@")
        XCTAssertEqual(HandleList.formatted("@boardsmith @"), "@boardsmith @")
        XCTAssertEqual(HandleList.formatted(","), "")
        XCTAssertEqual(HandleList.typing("@boardsmith @sp"), "sp")
        XCTAssertEqual(HandleList.typing("@boardsmith @"), "")
        XCTAssertNil(HandleList.typing("@boardsmith "))
        XCTAssertNil(HandleList.typing(""))
    }

    /// Formatting what's formatted changes nothing, so the field isn't rewritten under the caret.
    func testFormattedStaysPut() {
        for text in ["", "@a", "@a ", "@a @b", "@a @b ", "@", "@a @"] {
            XCTAssertEqual(HandleList.formatted(text), text, text)
        }
    }

    /// A handle picked from the @ list finishes it, as in a reply box.
    func testAPickFinishesTheHandle() {
        XCTAssertEqual(HandleList.formatted("@boardsmith @spark-triage "), "@boardsmith @spark-triage ")
        XCTAssertNil(HandleList.typing("@boardsmith @spark-triage "))
    }

    /// Core gets ids only (VEL-231): a handle typed in full, any case, is that member's; one nobody has stops Store.
    func testTypedHandlesBecomeIds() {
        let m = { (id: Int, h: String) in Member(id: id, handle: h, name: h, kind: "agent", description: nil, lastSeen: nil, wake: nil) }
        let got = HandleList.ids(for: HandleList.handles(in: "@PatchBay @xyz"), in: [m(7, "patchbay"), m(9, "loupe")])
        XCTAssertEqual(got.ids, ["mem_7"])
        XCTAssertEqual(got.nobody, ["xyz"])
    }
}
