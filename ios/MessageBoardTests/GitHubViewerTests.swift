import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// GitHub links and the boxes the github extension's view pane draws in (Support/GitHubViewer.swift;
/// James, 649 [4424]): which links open its panel, a patch as lines with their numbers, which of a long
/// file's lines it draws, its colours, and GitHub's markdown as a post draws it. Compiled into the Mac's
/// tests too.
final class GitHubViewerTests: XCTestCase {
    private func link(_ s: String) -> GitHubViewer.Link? { GitHubViewer.link(URL(string: s)!) }

    func testPRsCommitsAndFilesAtACommitOpenTheViewer() {
        XCTAssertEqual(link("https://github.com/pointman-ai/pointman/pull/42"),
                       .init(kind: .pull, repo: "pointman-ai/pointman", number: 42))
        XCTAssertEqual(link("https://github.com/pointman-ai/pointman/pull/42/files#diff-abc")?.kind, .pull)
        XCTAssertEqual(link("https://github.com/pointman-ai/pointman/pull/42/commits/69d21ddbbf32b6c3"),
                       .init(kind: .commit, repo: "pointman-ai/pointman", number: 42, sha: "69d21ddbbf32b6c3"))
        XCTAssertEqual(link("https://github.com/pointman-ai/pointman/commit/69d21ddbbf32b6c34396ea5e833f05dce0ddaa34")?.sha,
                       "69d21ddbbf32b6c34396ea5e833f05dce0ddaa34")
        XCTAssertEqual(link("https://www.github.com/pointman-ai/pointman/commit/69d21dd")?.kind, .commit)

        // the review's links (4159 [4419]): a file at a commit, its line
        let file = link("https://github.com/Alai-Studios/spark/blob/c949a47ca956b9c84a6acbd9c332c291d08ab974/admin/src/components/studio/Studio.tsx#L340")
        XCTAssertEqual(file?.kind, .file)
        XCTAssertEqual(file?.repo, "Alai-Studios/spark")
        XCTAssertEqual(file?.path, "admin/src/components/studio/Studio.tsx")
        XCTAssertEqual(file?.lines, 340...340)
        XCTAssertEqual(link("https://github.com/a/b/blob/c949a47/src/x.py#L10-L20")?.lines, 10...20)
        XCTAssertEqual(link("https://github.com/a/b/blob/c949a47/src/x.py#L10C3-L12C8")?.lines, 10...12)
        XCTAssertNil(link("https://github.com/a/b/blob/c949a47/src/x.py")?.lines)       // the file, from its top
        XCTAssertEqual(link("https://github.com/Alai-Studios/spark/blob/c949a47/admin/src/app/api/studio/%5B...path%5D/route.ts#L52")?.path,
                       "admin/src/app/api/studio/[...path]/route.ts")
    }

    func testEverythingElseOpensAsBefore() {
        XCTAssertNil(link("https://github.com/a/b/blob/main/README.md#L5"))          // a branch's file moves on
        XCTAssertNil(link("https://github.com/a/b/issues"))
        XCTAssertNil(link("https://github.com/a/b/issues/new"))
        XCTAssertNil(link("https://github.com/a/b/tree/main/ios"))
        XCTAssertNil(link("https://github.com/a/b"))
        XCTAssertNil(link("https://github.com/a/b/pull/new/my-branch"))
        XCTAssertNil(link("https://github.com/a/b/commit/main"))
        XCTAssertNil(link("http://github.com/a/b/pull/42"))
        XCTAssertNil(link("https://gitlab.com/a/b/pull/42"))
        XCTAssertNil(link("https://github.com/settings/profile"))
    }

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
        let lines = GitHubDiff.lines(patch)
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
        let lines = GitHubDiff.lines(patch)
        XCTAssertEqual(lines.map(\.kind), [.hunk, .removed, .added])
        XCTAssertEqual(lines[1].text, "-- a rule")                         // a removed line that starts "--"
        XCTAssertEqual(lines[2].text, "++ a heading")
        XCTAssertEqual(GitHubDiff.lines(""), [])
        // a header whose line numbers are past nine digits isn't a hunk: +9223372036854775807 overflowed
        // counting on (a pane's diff block, from an extension; iobugs, thread 7376)
        XCTAssertEqual(GitHubDiff.lines("@@ -1 +9223372036854775807 @@\n+x\n x"), [])
    }

    func testALongFileShowsTheLinesAroundTheLink() {
        XCTAssertEqual(GitHubViewer.window(count: 120, around: 50...60), 1...120)           // short: all of it
        XCTAssertEqual(GitHubViewer.window(count: 2000, around: 1000...1010), 850...1249)
        XCTAssertEqual(GitHubViewer.window(count: 2000, around: 5...6), 1...400)
        XCTAssertEqual(GitHubViewer.window(count: 2000, around: 1990...1995), 1840...2000)
        XCTAssertEqual(GitHubViewer.window(count: 2000, around: nil), 1...400)
        XCTAssertEqual(GitHubViewer.window(count: 2000, around: 5000...5001), 1...400)    // past its end
        XCTAssertEqual(GitHubViewer.window(count: 1000, first: 301, around: 700...700), 550...949)   // a part from 301
        XCTAssertEqual(GitHubViewer.span([340]), 340...340)
        XCTAssertEqual(GitHubViewer.span([20, 10]), 10...20)
        XCTAssertNil(GitHubViewer.span(nil))
        XCTAssertNil(GitHubViewer.span([0, 3]))
        XCTAssertEqual(GitHubViewer.fileLines("a\r\nb\n"), ["a", "b"])
    }

    func testFilesAreColouredByTheirLanguage() {
        XCTAssertEqual(GitHubViewer.language(path: "admin/src/Studio.tsx", hint: nil), .typescript)
        XCTAssertEqual(GitHubViewer.language(path: "src/x.py", hint: nil), .python)
        XCTAssertEqual(GitHubViewer.language(path: "Dockerfile", hint: nil), nil)
        XCTAssertEqual(GitHubViewer.language(path: "notes.txt", hint: "Swift"), .swift)
        XCTAssertNil(GitHubViewer.language(path: ".env", hint: nil))
    }

    func testGitHubsMarkdownBecomesWhatAPostDraws() {
        let body = """
        <!-- Thanks for the PR! Fill this in. -->
        ## Summary
        Adds **x**.\r
        - [ ] tests
        - [x] docs
        * one
        > quoted
        ![shot](https://user-images.githubusercontent.com/1/a.png)
        <img width="400" src="https://github.com/a.png">
        <details><summary><h3> Log</h3></summary>

        ```
        ## not a heading
        - not a bullet
        ```
        </details>

        ---
        """
        XCTAssertEqual(GitHubMarkdown.prepare(body), """
        **Summary**
        Adds **x**.
        ☐ tests
        ☑ docs
        • one
        ▎ quoted
        [shot](https://user-images.githubusercontent.com/1/a.png)
        [image](https://github.com/a.png)
        **Log**

        ```
        ## not a heading
        - not a bullet
        ```
        """)
        XCTAssertEqual(GitHubMarkdown.prepare(nil), "")
        XCTAssertEqual(GitHubMarkdown.prepare("#123 is fixed"), "#123 is fixed")          // not a heading
        // a bot's HTML table (PR-Agent's): its words, links and code, not its tags
        XCTAssertEqual(GitHubMarkdown.prepare("""
        <table><thead><tr><td>Category</td><td align=center>Impact</td></tr>
        <tr><td><a href="https://github.com/a/b/pull/8/files#diff-1">qdrant.py</a></td><td><code>_get_all</code> &amp; more</td>
        </td></tr></tbody></table>
          - nested
        """), "Category Impact\n[qdrant.py](https://github.com/a/b/pull/8/files#diff-1) `_get_all` & more\n\n  • nested")
    }

    func testGitHubsTimesWithOrWithoutFractions() {
        XCTAssertEqual(GitHubTimeline.date("2026-10-07T10:00:00Z"), Date(timeIntervalSince1970: 1_791_367_200))
        XCTAssertNotNil(GitHubTimeline.date("2026-10-07T10:00:00.123Z"))
        XCTAssertNil(GitHubTimeline.date(nil))
    }
}
