import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// The GitHub viewer (Support/GitHubViewer.swift; James, 649 [4424]): which links open it, a patch as
/// lines with their numbers, which of a long file's lines it draws, the view's shape as it comes, and
/// the job that asks a node for it. Compiled into the Mac's tests too.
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
        XCTAssertNil(link("https://github.com/a/b/issues/7"))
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

    func testTheViewDecodesAsCoreSendsIt() throws {
        let json = """
        {"kind": "file", "repo": "a/b", "url": "https://github.com/a/b/blob/c949a47/x.py#L2-L3", "title": "x.py",
         "ref": "c949a47", "lines": [2, 3], "pull": {"number": 7, "title": "Fix x", "state": "merged"},
         "file": {"path": "x.py", "text": "a\\nb\\nc\\n", "language": "Python", "truncated": false},
         "files": [{"path": "x.py", "previous_path": "old.py", "status": "renamed", "additions": 1, "deletions": 0,
                    "patch": "@@ -1 +1,2 @@\\n a\\n+b"},
                   {"path": "logo.png", "previous_path": null, "status": "added", "additions": 0, "deletions": 0, "patch": null}]}
        """
        let view = try JSONDecoder().decode(GitHubView.self, from: Data(json.utf8))
        XCTAssertEqual(view.kind, "file")
        XCTAssertEqual(view.lines, [2, 3])
        XCTAssertEqual(view.pull?.state, "merged")
        XCTAssertEqual(view.file?.language, "Python")
        XCTAssertEqual(view.files[0].previousPath, "old.py")
        XCTAssertNil(view.files[1].patch)
        let pull = try JSONDecoder().decode(GitHubView.self, from: Data(#"{"kind": "pull", "repo": "a/b", "url": "u", "title": "t"}"#.utf8))
        XCTAssertEqual(pull.files, [])                                    // what it leaves out, empty
    }

    /// The one call: a github.view job for the link, its result once a node has run it, and nil (the link
    /// opens on GitHub) when it fails, when nobody takes it, or when core won't take it.
    func testTheViewIsAJobsResult() async throws {
        let asked = Asked()
        let view = #"{"kind": "pull", "repo": "a/b", "url": "u", "title": "Fix", "files": []}"#
        func job(_ id: String, _ status: String, result: String? = nil) -> Data {
            Data(#"{"id": "\#(id)", "kind": "github.view", "status": "\#(status)", "created_at": "2026-10-08T01:00:00Z", "updated_at": "2026-10-08T01:00:01Z""#
                 .appending(result.map { #", "result": \#($0)"# } ?? "").appending("}").utf8)
        }
        let v1 = BoardV1(base: URL(string: "https://core.test")!, token: "tok", transport: StubTransport { method, path, _ in
            let polls = await asked.add("\(method) \(path)")
            switch path {
            case "/v1/workspaces/ws_1/jobs": return (201, job(polls < 2 ? "job_1" : polls < 5 ? "job_2" : "job_3", "queued"))
            case "/v1/workspaces/ws_1/jobs/job_1": return (200, polls < 2 ? job("job_1", "running") : job("job_1", "done", result: view))
            case "/v1/workspaces/ws_1/jobs/job_2": return (200, job("job_2", "failed"))
            case "/v1/workspaces/ws_1/jobs/job_3": return (200, job("job_3", "queued"))
            default: return (200, job("job_3", "cancelled"))
            }
        })
        let shown = try await v1.gitHubView("https://github.com/a/b/pull/7", in: "ws_1", every: .milliseconds(5))
        XCTAssertEqual(shown?.title, "Fix")
        let first = await asked.all
        XCTAssertEqual(first, ["POST /v1/workspaces/ws_1/jobs", "GET /v1/workspaces/ws_1/jobs/job_1",
                               "GET /v1/workspaces/ws_1/jobs/job_1"])
        let failed = try await v1.gitHubView("https://github.com/a/b/pull/8", in: "ws_1", every: .milliseconds(5))
        XCTAssertNil(failed)                                              // the machine couldn't: GitHub's page
        let untaken = try await v1.gitHubView("https://github.com/a/b/pull/9", in: "ws_1", queued: .milliseconds(30),
                                              every: .milliseconds(5))
        XCTAssertNil(untaken)                                             // no machine has the extension
        let last = await asked.all.last
        XCTAssertEqual(last, "POST /v1/workspaces/ws_1/jobs/job_3/cancel")   // and it isn't left queued

        let refused = BoardV1(base: URL(string: "https://core.test")!, token: "tok", transport: StubTransport { _, _, _ in
            (404, Data(#"{"error": {"code": "not_found", "message": "no"}}"#.utf8))
        })
        let none = try await refused.gitHubView("https://github.com/a/b/pull/7", in: "ws_1")
        XCTAssertNil(none)
    }

    @MainActor func testAViewerShowsWhatItHasAndAnotherLinkAsksAgain() {
        let url = URL(string: "https://github.com/a/b/pull/7")!
        let view = GitHubView(kind: "pull", repo: "a/b", url: url.absoluteString, title: "Fix",
                              files: [.init(path: "x.py", status: "modified", additions: 1, deletions: 1, patch: "@@ -1 +1 @@\n-a\n+b")])
        let load = GitHubViewLoad(url: url, showing: view)
        XCTAssertEqual(load.state, .shown(view))
        XCTAssertEqual(load.diffs["x.py"]?.map(\.kind), [.hunk, .removed, .added])
        let ask = load.ask
        load.open(URL(string: "https://github.com/a/b/pull/8")!)
        XCTAssertEqual(load.state, .loading)
        XCTAssertEqual(load.ask, ask + 1)
    }
}

private actor Asked {
    var all: [String] = []
    /// how many it had asked before this one
    func add(_ s: String) -> Int {
        all.append(s)
        return all.count - 1
    }
}
