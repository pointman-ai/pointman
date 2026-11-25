import SwiftUI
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
        // counting on (a pane's diff block, from an extension; iobugs, channel 7376)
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

    /// In a post, a file over 20 lines starts folded to its header, as GitHub's review pages fold one (MB-685); a
    /// pane keeps its 300.
    func testAPostFoldsALongFileAndAPaneKeepsItsOwnRule() {
        XCTAssertFalse(UnifiedDiff.folds(20, inPost: true), "short: folding it costs a tap")
        XCTAssertTrue(UnifiedDiff.folds(21, inPost: true))
        XCTAssertTrue(UnifiedDiff.folds(208, inPost: true), "[23973]'s 207-line file, with its hunk's header")
        XCTAssertFalse(UnifiedDiff.folds(208, inPost: false), "a pane has the room")
        XCTAssertTrue(UnifiedDiff.folds(301, inPost: false))
    }

    /// z on a selected post opens its folded files and folds them again; a post with none says so.
    @MainActor func testZOpensAPostsFoldedFiles() {
        func patch(_ n: Int) -> String { "@@ -0,0 +1,\(n) @@\n" + (1...n).map { "+line \($0)" }.joined(separator: "\n") }
        func blocks(_ json: String) -> [PaneBlock] { PostComponents(PaneFixture.json(json)).blocks }
        func diff(_ n: Int) -> String {
            #"{"type": "diff", "id": "d", "files": [{"path": "a.py", "status": "added", "additions": \#(n), "patch": \#(String(reflecting: patch(n)))}]}"#
        }
        let long = blocks("[\(diff(207))]"), short = blocks("[\(diff(3))]")
        let text = (1...30).map { "x\($0)" }.joined(separator: "\\n")
        let file = blocks(#"[{"type": "code", "id": "c", "path": "io.py", "text": "\#(text)"}]"#)
        let fenced = blocks(#"[{"type": "code", "id": "c", "text": "\#(text)"}]"#)
        let stacked = blocks(#"[{"type": "stack", "id": "s", "children": [\#(diff(30))]}]"#)
        XCTAssertTrue(PostFolds.folds(long))
        XCTAssertFalse(PostFolds.folds(short), "a short diff stays open")
        XCTAssertTrue(PostFolds.folds(file), "a code file with its path")
        XCTAssertFalse(PostFolds.folds(fenced), "fenced code, drawn as a post's code is")
        XCTAssertTrue(PostFolds.folds(stacked), "inside a stack too")

        let model = AppModel()
        let post = 99_685
        XCTAssertFalse(FoldKeys.press("post.copy_link", post: post, blocks: long, model: model), "not its key")
        XCTAssertTrue(FoldKeys.press("post.unfold", post: post, blocks: long, model: model))
        XCTAssertTrue(PostFolds.shared.isOpen(post))
        XCTAssertTrue(FoldKeys.press("post.unfold", post: post, blocks: long, model: model))
        XCTAssertFalse(PostFolds.shared.isOpen(post), "z again folds them")
        XCTAssertTrue(FoldKeys.press("post.unfold", post: post, blocks: short, model: model))
        XCTAssertFalse(PostFolds.shared.isOpen(post))
        XCTAssertEqual(model.notice, "That post has no folded files")
    }

    /// [23973]'s post as a channel draws it (MB-685): its two long files folded to their headers, a short one open, and
    /// a long code file folded, by day and by night, as PNGs in DIFF_RENDER_DIR (TEST_RUNNER_DIFF_RENDER_DIR on the
    /// iPhone), `diffs-*`. Skipped without it.
    @MainActor func testRenders() async throws {
        guard let dir = ProcessInfo.processInfo.environment["DIFF_RENDER_DIR"].map({ URL(fileURLWithPath: $0) }) else {
            throw XCTSkip("DIFF_RENDER_DIR not set")
        }
        func added(_ path: String, _ n: Int) -> String {
            let patch = "@@ -0,0 +1,\(n) @@\n" + (1...n).map { "+    line \($0) of \(path)" }.joined(separator: "\n")
            return #"{"path": "\#(path)", "status": "added", "additions": \#(n), "patch": \#(String(reflecting: patch))}"#
        }
        let small = #"{"path": "gtm-extension/README.md", "status": "modified", "additions": 1, "deletions": 1, "patch": "@@ -3,3 +3,3 @@\n The traffic page's numbers,\n-refreshed by an agent.\n+refreshed on nixos, no agent woken.\n every hour."}"#
        let code = (1...64).map { "x = \($0)" }.joined(separator: "\\n")
        let components = PostComponents(PaneFixture.json(#"""
            [{"type": "diff", "id": "d", "files": [\#(added("gtm-extension/pointman_gtm/io.py", 207)), \#(added("gtm-extension/tests/test_io.py", 416)), \#(small)]},
             {"type": "code", "id": "c", "path": "gtm-extension/pointman_gtm/core.py", "text": "\#(code)", "language": "python"}]
            """#))
        XCTAssertEqual(components.problems, [])
        let post = VStack(alignment: .leading, spacing: Space.s) {
            Text("@sheepgpt the two changed gtm files for the Connection: close fix, as added-file diffs.")
            PostComponentsView(components: components, post: 23_973)
        }
        .environment(AppModel())
        for dark in [false, true] {
            #if os(iOS)
            try await render(dir, "diffs-post-\(dark ? "night" : "day")", post, size: CGSize(width: 390, height: 420), dark: dark)
            #else
            try await render(dir, "diffs-post-\(dark ? "night" : "day")", post, size: CGSize(width: 760, height: 360), dark: dark)
            #endif
        }
    }

    #if os(iOS)
    @MainActor private func render<V: View>(_ dir: URL, _ name: String, _ view: V, size: CGSize, dark: Bool) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(origin: .zero, size: size)
        window.windowLevel = .alert + 1
        window.overrideUserInterfaceStyle = dark ? .dark : .light
        window.rootViewController = UIHostingController(rootView: view.padding(Space.m).frame(width: size.width, height: size.height, alignment: .top)
            .background(Color(uiColor: .systemBackground)).ignoresSafeArea())
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(700))
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let url = dir.appendingPathComponent("iphone-\(name).png")
        try XCTUnwrap(image.pngData()).write(to: url)
        print("render:", url.path)
    }
    #else
    @MainActor private func render<V: View>(_ dir: URL, _ name: String, _ view: V, size: CGSize, dark: Bool) async throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: size.width, height: size.height), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
        let host = NSHostingView(rootView: view.padding(Space.m).frame(width: size.width, height: size.height, alignment: .top)
            .background(Color(nsColor: .windowBackgroundColor)))
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(700))
        host.layoutSubtreeIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let url = dir.appendingPathComponent("mac-\(name).png")
        try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
        print("render:", url.path)
    }
    #endif
}
