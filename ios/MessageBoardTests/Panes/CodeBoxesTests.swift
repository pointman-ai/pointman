import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The boxes a pane's `code` and `diff` blocks are drawn in (Panes/CodeBoxes.swift): a patch as lines with
/// their numbers, which of a long file's lines it draws, its colours. Compiled into the Mac's tests too.
final class CodeBoxesTests: XCTestCase {
    func testAPatchBecomesNumberedLines() {
        let patch = """
        @@ -10,4 +10,5 @@ struct Panels {
             let a = 1
        -    let b = 2
        +    let b = 3
        +    let c = 4

         }
        @@ -40 +41,2 @@
        -old
        \\ No newline at end of file
        +new
        +newer
        """
        let lines = UnifiedDiff.lines(patch)
        XCTAssertEqual(lines.map(\.kind), [.hunk, .context, .removed, .added, .added, .context, .context,
                                           .hunk, .removed, .note, .added, .added])
        XCTAssertEqual(lines[0].text, "@@ -10,4 +10,5 @@ struct Panels {")
        XCTAssertEqual(lines[1].text, "    let a = 1")                      // its space gone, its indent kept
        XCTAssertEqual([lines[1].old, lines[1].new], [10, 10])
        XCTAssertEqual([lines[2].old, lines[2].new], [11, nil])
        XCTAssertEqual([lines[3].old, lines[3].new], [nil, 11])
        XCTAssertEqual([lines[4].old, lines[4].new], [nil, 12])
        XCTAssertEqual([lines[5].old, lines[5].new], [12, 13])             // a blank line that lost its space
        XCTAssertEqual(lines[5].text, "")
        XCTAssertEqual([lines[6].old, lines[6].new], [13, 14])
        XCTAssertEqual([lines[8].old, lines[8].new], [40, nil])            // "-40" with no count
        XCTAssertEqual(lines[9].text, "No newline at end of file")
        XCTAssertEqual([lines[10].new, lines[11].new], [41, 42])
        XCTAssertEqual(lines.map(\.id), Array(0..<12))
    }

    func testAWholeGitDiffSkipsItsFileLines() {
        let patch = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n--- a rule\n+++ a heading\n"
        let lines = UnifiedDiff.lines(patch)
        XCTAssertEqual(lines.map(\.kind), [.hunk, .removed, .added])
        XCTAssertEqual(lines[1].text, "-- a rule")                         // a removed line that starts "--"
        XCTAssertEqual(lines[2].text, "++ a heading")
        XCTAssertEqual(UnifiedDiff.lines(""), [])
        // a header whose line numbers are past nine digits isn't a hunk: +9223372036854775807 overflowed
        // counting on (a pane's diff block, from an extension; iobugs, thread 7376)
        XCTAssertEqual(UnifiedDiff.lines("@@ -1 +9223372036854775807 @@\n+x\n x"), [])
    }

    func testALongFileShowsTheLinesAroundTheOnesPickedOut() {
        XCTAssertEqual(CodeBoxes.window(count: 120, around: 50...60), 1...120)           // short: all of it
        XCTAssertEqual(CodeBoxes.window(count: 2000, around: 1000...1010), 850...1249)
        XCTAssertEqual(CodeBoxes.window(count: 2000, around: 5...6), 1...400)
        XCTAssertEqual(CodeBoxes.window(count: 2000, around: 1990...1995), 1840...2000)
        XCTAssertEqual(CodeBoxes.window(count: 2000, around: nil), 1...400)
        XCTAssertEqual(CodeBoxes.window(count: 2000, around: 5000...5001), 1...400)    // past its end
        XCTAssertEqual(CodeBoxes.window(count: 1000, first: 301, around: 700...700), 550...949)   // a part from 301
        XCTAssertEqual(CodeBoxes.fileLines("a\r\nb\n"), ["a", "b"])
    }

    func testFilesAreColouredByTheirLanguage() {
        XCTAssertEqual(CodeBoxes.language(path: "admin/src/Studio.tsx", hint: nil), .typescript)
        XCTAssertEqual(CodeBoxes.language(path: "src/x.py", hint: nil), .python)
        XCTAssertEqual(CodeBoxes.language(path: "Dockerfile", hint: nil), nil)
        XCTAssertEqual(CodeBoxes.language(path: "notes.txt", hint: "Swift"), .swift)
        XCTAssertNil(CodeBoxes.language(path: ".env", hint: nil))
    }
}
