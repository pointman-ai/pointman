import XCTest
@testable import MessageBoard

/// Code blocks in colour (Support/Syntax.swift, shared with the Mac).
final class SyntaxTests: XCTestCase {
    /// Numerals that aren't hex digits ("²", "½", "①", Arabic and CJK ones) went round for ever in the number
    /// scan, freezing a channel with such a code block on open (iobugs, channel 7376). Each language's tokens
    /// finish and are the code exactly.
    func testNumeralsThatArentDigitsFinish() {
        let code = """
        area = 10² + 3½ * ①
        echo 一二三 ٣ ๓
        name: 三号机
        x = 0x1F + 2.5e3
        """
        let done = expectation(description: "tokens")
        done.expectedFulfillmentCount = Syntax.Language.allCases.count
        for language in Syntax.Language.allCases {
            DispatchQueue.global().async {
                let tokens = Syntax.tokens(code, language)
                XCTAssertEqual(tokens.map(\.0).joined(), code, "\(language)")
                done.fulfill()
            }
        }
        wait(for: [done], timeout: 5)
    }

    /// A numeral on its own is a number, and an ASCII one still takes its hex digits, point and exponent.
    func testNumbersStillScan() {
        let tokens = Syntax.tokens("x = ½ + 0x1F + 2.5e3", .python)
        XCTAssertTrue(tokens.contains { $0 == ("½", .number) })
        XCTAssertTrue(tokens.contains { $0 == ("0x1F", .number) })
        XCTAssertTrue(tokens.contains { $0 == ("2.5e3", .number) })
    }
}
