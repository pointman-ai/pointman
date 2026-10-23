import Observation
import XCTest
@testable import MessageBoard

/// GitHub through the board's App (Support/GitHub.swift, shared with the Mac): which links core can
/// say the state of, how a pill looks once it has, and the Integrations row.
final class GitHubTests: XCTestCase {
    private func live(_ kind: String, _ state: String?, checks: String? = nil) -> BoardV1.GitHubLink {
        BoardV1.GitHubLink(checks: checks, kind: kind, number: 42, repo: "pointman-ai/message-board", state: state, title: "A PR")
    }

    /// A link's news re-draws only the posts showing it (thread 1018: one shared store re-laid out
    /// every pill post on screen for each answer, and the Mac froze opening a thread of commit links).
    @MainActor func testALinksNewsOnlyRedrawsItsOwnPosts() {
        let states = GitHubLinkStates()
        let commit = URL(string: "https://github.com/jamescalam/message-board/commit/abc1234")!
        let pr = URL(string: "https://github.com/jamescalam/message-board/pull/7")!
        var commitPost = 0, prPost = 0
        func watch() {
            withObservationTracking { _ = states.state(commit) } onChange: { commitPost += 1 }
            withObservationTracking { _ = states.state(pr) } onChange: { prPost += 1 }
        }
        watch()
        states.record(live("pull", "open"), key: GitHub.linkKey(pr.absoluteString)!.key)
        XCTAssertEqual(prPost, 1)
        XCTAssertEqual(commitPost, 0, "the commit's post isn't re-drawn for the PR's news")
        XCTAssertEqual(states.state(pr)?.state, "open")

        watch()
        states.record(live("pull", "open"), key: GitHub.linkKey(pr.absoluteString)!.key)   // the same again
        XCTAssertEqual(prPost, 1, "an answer that changes nothing re-draws nothing")
    }

    func testOnlyPRsIssuesAndCommitsAreAsked() {
        let pr = GitHub.linkKey("https://github.com/Pointman-AI/message-board/pull/42/files#diff-1")
        XCTAssertEqual(pr?.owner, "pointman-ai")
        XCTAssertEqual(pr?.key, "pointman-ai/message-board/pull/42")           // its suffix doesn't matter
        XCTAssertEqual(GitHub.linkKey("https://github.com/jamescalam/message-board/issues/7")?.key, "jamescalam/message-board/issues/7")
        XCTAssertEqual(GitHub.linkKey("https://github.com/jamescalam/message-board/commit/abc1234")?.key,
                       "jamescalam/message-board/commit/abc1234")
        XCTAssertNil(GitHub.linkKey("https://github.com/jamescalam/message-board/blob/main/README.md#L10"))
        XCTAssertNil(GitHub.linkKey("https://github.com/jamescalam/message-board"))
        XCTAssertNil(GitHub.linkKey("http://github.com/jamescalam/message-board/pull/42"))
    }

    func testPillsLookAsOnGitHub() {
        XCTAssertNil(GitHub.look(nil))                                           // not known: as the link reads
        XCTAssertEqual(GitHub.look(live("pull", "open"))?.tone, "open")
        XCTAssertEqual(GitHub.look(live("pull", "draft"))?.tone, "draft")
        XCTAssertEqual(GitHub.look(live("pull", "merged"))?.icon, "arrow.triangle.merge")
        XCTAssertEqual(GitHub.look(live("pull", "closed"))?.tone, "closed")
        XCTAssertEqual(GitHub.look(live("issue", "closed"))?.words, "closed")     // done: purple, as GitHub
        XCTAssertEqual(GitHub.look(live("issue", "closed"))?.tone, "merged")
        XCTAssertEqual(GitHub.look(live("issue", "not_planned"))?.tone, "draft")
        XCTAssertNil(GitHub.look(live("commit", nil)))
        XCTAssertEqual(GitHub.checks(live("pull", "open", checks: "failing"))?.words, "CI failing")
        XCTAssertNil(GitHub.checks(live("pull", "merged")))
        XCTAssertTrue(GitHub.settled(live("pull", "merged")))
        XCTAssertFalse(GitHub.settled(live("pull", "closed", checks: "pending")))
        XCTAssertFalse(GitHub.settled(live("pull", "open")))
        XCTAssertTrue(GitHub.settled(live("commit", nil, checks: "passing")), "a commit doesn't change")
        XCTAssertTrue(GitHub.settled(live("commit", nil, checks: "failing")))
        XCTAssertFalse(GitHub.settled(live("commit", nil)), "none yet: just pushed, its CI may not have started")
        XCTAssertFalse(GitHub.settled(live("commit", nil, checks: "pending")), "its checks still may")
    }

    /// What links are now is kept between launches, so pills show it at once (sprint, thread 6216).
    @MainActor
    func testLinksAreKeptBetweenLaunches() async throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "gh-\(UUID().uuidString)/github-links.json")
        defer { try? FileManager.default.removeItem(at: file.deletingLastPathComponent()) }
        let url = URL(string: "https://github.com/pointman-ai/message-board/pull/42")!
        let first = GitHubLinkStates()
        first.readKept(from: file)                                       // nothing yet
        XCTAssertNil(first.state(url))
        first.record(live("pull", "merged"), key: GitHub.linkKey(url.absoluteString)!.key)
        try await Task.sleep(for: .seconds(3.5))
        let next = GitHubLinkStates()                                    // the next launch
        next.readKept(from: file)
        XCTAssertEqual(next.state(url)?.state, "merged")
        withExtendedLifetime(first) {}
    }

    /// A commit with no checks is asked every minute for its first answers (its CI may just be starting),
    /// then every ten, as one without CI; one whose checks came is asked as its state says.
    @MainActor
    func testACommitWithoutChecksWaitsOnceItsQuiet() {
        let states = GitHubLinkStates()
        let key = "pointman-ai/pointman/commit/67d0bb5d"
        for _ in 1..<GitHubLinkStates.quietAfter {
            states.record(live("commit", nil), key: key)
            XCTAssertFalse(states.canWait(key), "its CI may still be starting")
        }
        states.record(live("commit", nil), key: key)
        XCTAssertTrue(states.canWait(key), "quiet three times: a commit without CI")
        states.record(live("commit", nil, checks: "pending"), key: key)
        XCTAssertFalse(states.canWait(key), "its checks started after all")
        states.record(live("commit", nil, checks: "passing"), key: key)
        XCTAssertTrue(states.canWait(key))
    }

    func testPillsShowWhatTheTomlSays() {
        var pr = live("pull", "open", checks: "pending")
        XCTAssertNil(GitHub.show(pr))                                           // a core that doesn't say: today's pill
        pr.show = ["lines", "state", "sparkles", "number"]
        XCTAssertEqual(GitHub.show(pr), ["lines", "state", "number"])           // its order; unknown parts skipped
        pr.show = ["sparkles"]
        XCTAssertNil(GitHub.show(pr))
        XCTAssertNil(GitHub.lines(pr))
        pr.additions = 120
        pr.deletions = 1
        XCTAssertEqual(GitHub.lines(pr)?.added, "+120")
        XCTAssertEqual(GitHub.lines(pr)?.removed, "\u{2212}1")
        XCTAssertEqual(GitHub.lines(pr)?.words, "120 lines added, 1 removed")
    }

    /// GetGithubLink's link: its kind, state, CI and parts as the words the pills read; a part a newer core adds is
    /// its own word, which `show` skips.
    func testALinkAsCoreSaysIt() throws {
        let got = try BoardV1.protoDecoder.decode(Components.Schemas.GetGithubLinkResponse.self, from: Data(#"""
        {"link": {"repo": "pointman-ai/message-board", "kind": "KIND_PULL", "number": 42, "state": "STATE_NOT_PLANNED",
                  "checks": "CHECKS_FAILING", "title": "A PR", "additions": 120, "deletions": 3, "changedFiles": 4,
                  "show": ["PART_STATE", "PART_NUMBER", "PART_LINES", "PART_SPARKLE"]}}
        """#.utf8))
        let link = BoardV1.GitHubLink(try XCTUnwrap(got.link))
        XCTAssertEqual(link, BoardV1.GitHubLink(additions: 120, changedFiles: 4, checks: "failing", deletions: 3, kind: "pull", number: 42,
                                                repo: "pointman-ai/message-board", show: ["state", "number", "lines", "sparkle"],
                                                state: "not_planned", title: "A PR"))
        XCTAssertEqual(GitHub.show(link), ["state", "number", "lines"])
        XCTAssertEqual(GitHub.checks(link)?.words, "CI failing")
        // kept between launches with /v1's keys, as before
        let kept = try JSONDecoder().decode(BoardV1.GitHubLink.self, from: JSONEncoder().encode(link))
        XCTAssertEqual(kept, link)
        XCTAssertTrue(String(decoding: try JSONEncoder().encode(link), as: UTF8.self).contains(#""changed_files":4"#))
    }

    func testReposFollowedFirstAndWhere() {
        let repos = [BoardV1.GitHubRepo(account: "jamescalam", followedIn: [], isPrivate: false, repo: "jamescalam/youtube"),
                     BoardV1.GitHubRepo(account: "pointman-ai", followedIn: ["ch_2"], isPrivate: true, repo: "pointman-ai/loft"),
                     BoardV1.GitHubRepo(account: "jamescalam", followedIn: [], isPrivate: false, repo: "jamescalam/Atlas")]
        XCTAssertEqual(GitHub.ordered(repos).map(\.repo), ["pointman-ai/loft", "jamescalam/Atlas", "jamescalam/youtube"])
        let names = ["ch_2": "board-eng", "ch_3": "loft"]
        XCTAssertEqual(GitHub.channels([], names: names), "Not followed")
        XCTAssertEqual(GitHub.channels(["ch_2", "ch_3", "ch_9"], names: names), "#board-eng, #loft and #ch_9")
    }

    func testTheExtensionsRowSaysWhatsConnected() throws {
        let json = #"""
        [{"id": "github", "name": "GitHub", "version": "1", "summary": "PRs.", "settings": {}, "runs_in": "core",
          "adds": ["links"], "state": "ready", "sign_in": {"per": "workspace", "signed_in": true},
          "detail": {"connected": true, "hook_url": "https://core/v1/hooks/github",
                     "installations": [{"id": "ghi_77", "account": "pointman-ai", "repos": "selected", "suspended": false},
                                       {"id": "ghi_78", "account": "jamescalam", "repos": "all", "suspended": false}],
                     "follows": [{"repo": "jamescalam/message-board", "channel": "ch_2"},
                                 {"repo": "jamescalam/message-board", "channel": "ch_3"},
                                 {"repo": "pointman-ai/loft", "channel": "ch_3"}],
                     "app": {"slug": "message-board", "owner": "pointman-ai"}}},
         {"id": "github", "name": "GitHub", "version": "1", "summary": "PRs.", "settings": {}, "runs_in": "core",
          "state": "needs_sign_in", "sign_in": {"per": "workspace", "signed_in": false},
          "detail": {"connected": false, "follows": [], "installations": [], "app": null}}]
        """#
        let rows = try JSONDecoder().decode([BoardV1.Extension].self, from: Data(json.utf8))
        XCTAssertEqual(ExtensionList.place(rows[0]), "Connected to pointman-ai, jamescalam · 2 repos followed")
        XCTAssertNil(GitHub.place(rows[1]))
        XCTAssertEqual(ExtensionList.problem(rows[1]), "Not connected")
        XCTAssertEqual(ExtensionList.place(rows[1]), "In core, so it works with every machine off")
        XCTAssertFalse(ExtensionList.offersSignIn(rows[1]))            // GitHub connects on its own screen
    }
}
