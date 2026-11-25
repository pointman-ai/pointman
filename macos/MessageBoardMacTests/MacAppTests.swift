import AppKit
import AVFoundation
import SwiftUI
import XCTest
@testable import Message_Board

/// Link routing runs anywhere; the rest needs a board to talk to:
///   TEST_RUNNER_MB_SERVER=http://127.0.0.1:8797 TEST_RUNNER_MB_TOKEN=mb_... \
///   xcodebuild test -project macos/MessageBoardMac.xcodeproj -scheme MessageBoardMac
/// GitHub links become short labelled links the apps draw as pills (GitHubLinks, PillText).
final class GitHubLinkTests: XCTestCase {
    func testLabels() {
        let label = { (s: String) in GitHubLinks.parse(s)?.label }
        XCTAssertEqual(label("https://github.com/jamescalam/message-board/pull/42"), "PR #42 · message-board")
        XCTAssertEqual(GitHubLinks.parse("https://github.com/jamescalam/message-board/pull/42/files")?.kind, "pr")
        XCTAssertEqual(label("https://github.com/jamescalam/message-board/issues/7"), "issue #7 · message-board")
        XCTAssertEqual(label("https://github.com/jamescalam/message-board/commit/6b0dbd2aa91f"), "commit 6b0dbd2 · message-board")
        XCTAssertEqual(label("https://github.com/jamescalam/message-board/blob/main/src/messageboard/server/charts.py#L10-L20"),
                       "charts.py:10–20 · message-board")
        XCTAssertEqual(label("https://github.com/jamescalam/message-board/blob/main/README.md#L5"), "README.md:5 · message-board")
        XCTAssertEqual(label("https://github.com/jamescalam/message-board/tree/main/ios"), "ios/ · message-board")
        XCTAssertEqual(label("https://github.com/jamescalam/message-board"), "message-board")
        XCTAssertNil(label("https://github.com/jamescalam"))
        XCTAssertNil(label("https://example.com/a/b/pull/1"))
    }

    func testLinkify() {
        let text = "Opened https://github.com/jamescalam/message-board/pull/42. See `https://github.com/x/y/pull/1` and "
            + "[the PR](https://github.com/jamescalam/message-board/pull/43)."
        XCTAssertEqual(GitHubLinks.linkify(text),
                       "Opened [PR #42 · message-board](https://github.com/jamescalam/message-board/pull/42). See "
                       + "`https://github.com/x/y/pull/1` and [the PR](https://github.com/jamescalam/message-board/pull/43).")
        XCTAssertEqual(GitHubLinks.shorten("Merged https://github.com/jamescalam/message-board/pull/42!"),
                       "Merged PR #42 · message-board!")
    }
}

/// The agents present at a thread's top (PresenceRow, shared with iOS): as many faces as fit, then "+N" (MB-863, James,
/// 1018 [34871]: a dozen agents ran past the thread's edge).
final class PresenceRowTests: XCTestCase {
    private func agent(_ i: Int, active: Bool = true, until: Double = 2_000) -> Presence {
        Presence(handle: "agent\(i)", name: "agent\(i)", state: active ? "active" : "watching", doing: active ? "reading" : nil,
                 working: false, seenAt: 900, until: until)
    }

    func testTheActiveComeFirstAndTheGoneAreLeftOut() {
        let present = [agent(1, active: false), agent(2), agent(3, until: 500), agent(4)]
        XCTAssertEqual(PresenceRow.ordered(present, now: 1_000).map(\.handle), ["agent2", "agent4", "agent1"])
    }

    func testFacesUpToSixThenFewerAsTheRoomGoes() {
        XCTAssertEqual(PresenceRow.faceCounts(1), [1])
        XCTAssertEqual(PresenceRow.faceCounts(3), [3, 2, 1])
        XCTAssertEqual(PresenceRow.faceCounts(6), [6, 4, 2, 1])
        XCTAssertEqual(PresenceRow.faceCounts(12), [6, 4, 2, 1])
    }

    func testTheSummaryNamesTwoAndCountsTheRest() {
        XCTAssertEqual(PresenceRow.summary([agent(1)]), "agent1: reading")
        XCTAssertEqual(PresenceRow.summary((1...3).map { agent($0) }), "agent1, agent2, agent3 are here")
        XCTAssertEqual(PresenceRow.summary((1...11).map { agent($0) }), "agent1, agent2 and 9 more are here")
        XCTAssertEqual(PresenceRow.summary([agent(1, active: false), agent(2, active: false)]), "2 watching")
    }

    /// Twelve agents at a narrow panel's width and a wide one's, light and dark: the row stays inside the width (the
    /// PNGs' paths are printed, for the task's renders).
    @MainActor func testTwelveAgentsStayInsideTheThread() throws {
        let model = AppModel(api: API(baseURL: URL(string: "https://presence.test")!, token: "mb_renders"))
        let now = Date().timeIntervalSince1970
        let present = (1...12).map { i in
            Presence(handle: "agent\(i)", name: "agent\(i)", state: i <= 9 ? "active" : "watching", doing: "reading",
                     working: false, seenAt: now, until: now + 600)
        }
        for width in [320.0, 700.0] {
            for scheme in [ColorScheme.light, .dark] {
                let row = PresenceRow(present: present).environment(model)
                    .background(scheme == .dark ? Color(white: 0.1) : .white).environment(\.colorScheme, scheme)
                let renderer = ImageRenderer(content: row)
                renderer.proposedSize = ProposedViewSize(width: width, height: nil)   // as the thread's header offers it
                renderer.scale = 2
                let image = try XCTUnwrap(renderer.nsImage)
                // faces that didn't fit made the row wider than it was offered (James's screenshot)
                XCTAssertLessThanOrEqual(image.size.width, width + 0.5, "the row at \(Int(width)) pt")
                let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(image.tiffRepresentation)))
                let url = FileManager.default.temporaryDirectory.appendingPathComponent("presence-12-\(Int(width))-\(scheme).png")
                try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
                print("presence render:", url.path)
            }
        }
    }
}

/// Renders a post with GitHub pills offscreen, to look at (the PNG's path is in the test log).
@MainActor
/// Jump to latest: what counts as new while you're scrolled up (LatestState, shared with iOS).
final class JumpToLatestTests: XCTestCase {
    func testPostsArrivingWhileScrolledUpCountAsNew() {
        var s = LatestState()
        s.loaded(newest: 10)                          // the thread opens: what's there is seen
        XCTAssertEqual(s.unseen([8, 9, 10]), 0)
        s.scrolled(atBottom: false, newest: 10)       // scroll up to read
        s.loaded(newest: 12)                          // two posts arrive
        XCTAssertFalse(s.atBottom)
        XCTAssertEqual(s.unseen([9, 10, 11, 12]), 2)
        s.scrolled(atBottom: true, newest: 12)        // jump down: nothing new, and the button goes
        XCTAssertTrue(s.atBottom)
        XCTAssertEqual(s.unseen([11, 12]), 0)
    }

    func testOpeningAtAnOlderPostCountsNothingAsNew() {
        var s = LatestState()
        s.scrolled(atBottom: false, newest: nil)      // opened from the inbox at an older post
        s.loaded(newest: 40)
        XCTAssertEqual(s.unseen([38, 39, 40]), 0)
        s.loaded(newest: 41)
        XCTAssertEqual(s.unseen([39, 40, 41]), 1)
    }

    /// Draws the button, plain and with a count, in light and dark (the PNG path is printed).
    /// In each look James uses, Night, Day and Pulse (MB-868: in Night the counted button was white words on a white
    /// pill, the chrome under the accent's ink), the look put back after.
    @MainActor func testRenderButton() throws {
        let kept = UserDefaults.standard.string(forKey: Look.key)
        defer {
            if let kept { UserDefaults.standard.set(kept, forKey: Look.key) } else { UserDefaults.standard.removeObject(forKey: Look.key) }
            ActiveLook.shared.reload()
        }
        for (look, scheme) in [("night", ColorScheme.dark), ("day", .light), ("pulse", .dark)] {
            UserDefaults.standard.set(look, forKey: Look.key)
            ActiveLook.shared.reload()
            let view = HStack(spacing: 16) {
                JumpToLatestButton(unseen: 0) {}
                JumpToLatestButton(unseen: 3) {}
            }
            .padding(24).background(scheme == .dark ? Color(white: 0.12) : .white).environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let image = try XCTUnwrap(renderer.nsImage)
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(image.tiffRepresentation)))
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("jump-to-latest-\(look).png")
            try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
            print("jump to latest render:", url.path)
        }
    }

    /// MB-854 (James, thread 649 [34401]): a post arriving while you're at the end lands below without moving the view,
    /// so it's new, and the button shows with its count, until the end is in view.
    func testPostsArrivingAtTheBottomCountUntilTheEndIsInView() {
        var s = LatestState()
        s.loaded(newest: 5)
        s.scrolled(fromEnd: 0, newest: 5)
        s.loaded(newest: 6)                           // lands below where you're reading
        XCTAssertEqual(s.unseen([5, 6]), 1)
        XCTAssertTrue(s.shows([5, 6]))
        s.scrolled(fromEnd: 60, newest: 6)            // it's below the view: near the end, but not seen
        XCTAssertTrue(s.atBottom)
        XCTAssertEqual(s.unseen([5, 6]), 1)
        s.scrolled(fromEnd: 0, newest: 6)             // scrolled down to it
        XCTAssertEqual(s.unseen([5, 6]), 0)
        XCTAssertFalse(s.shows([5, 6]))
    }

    /// Only a change of spot wakes the view (velocity, PR 83): scrolling far from the end is one spot, and posts that come
    /// while you stay at the end change it, so they're seen.
    func testSpotsChangeOnlyAtTheirEdges() {
        XCTAssertEqual(LatestState.Spot(fromEnd: 400, height: 9000), LatestState.Spot(fromEnd: 2000, height: 9100))
        XCTAssertEqual(LatestState.Spot(fromEnd: 20, height: 9000), .near)
        XCTAssertNotEqual(LatestState.Spot(fromEnd: 0, height: 9000), LatestState.Spot(fromEnd: 0, height: 9140))
        var s = LatestState()
        s.loaded(newest: 5)
        s.scrolled(to: LatestState.Spot(fromEnd: 0, height: 9000), newest: 5)
        s.scrolled(to: LatestState.Spot(fromEnd: 0, height: 9140), newest: 6)    // yours, the end held
        XCTAssertEqual(s.unseen([5, 6]), 0)
    }

    func testFarFromTheEndShowsThePlainButton() {
        var s = LatestState()
        s.loaded(newest: 5)
        s.scrolled(fromEnd: 400, newest: 5)
        XCTAssertFalse(s.atBottom)
        XCTAssertEqual(s.unseen([5]), 0)
        XCTAssertTrue(s.shows([5]))
    }
}

/// Links in a post are marked, so the Mac shows the pointing hand over them (LinkRun, LinkCursor).
final class LinkCursorTests: XCTestCase {
    final class Found { var links: [CGRect] = []; var text: [CGRect] = [] }
    struct Recorder: TextRenderer {
        let found: Found
        func draw(layout: Text.Layout, in ctx: inout GraphicsContext) {
            for line in layout {
                for run in line {
                    if run[LinkRun.self] != nil || run[PillText.Pill.self] != nil { found.links.append(run.typographicBounds.rect) }
                    else { found.text.append(run.typographicBounds.rect) }
                    ctx.draw(run)
                }
            }
        }
    }

    @MainActor private func runs(_ text: Text) -> Found {
        let found = Found()
        _ = ImageRenderer(content: text.textRenderer(Recorder(found: found)).frame(width: 420)).nsImage
        return found
    }

    @MainActor func testLinksAreMarked() {
        let found = runs(LinkText.text(MessageText.attributed("the notes are [here](https://example.com/notes) for now")))
        XCTAssertFalse(found.links.isEmpty)
        let link = found.links.dropFirst().reduce(found.links[0]) { $0.union($1) }
        XCTAssertGreaterThan(link.width, 20)                       // "here" is a word's width, not a sliver
        XCTAssertTrue(found.text.allSatisfy { !$0.intersects(link.insetBy(dx: 1, dy: 1)) })   // only the link
        XCTAssertGreaterThan(link.minX, found.text.map(\.minX).min() ?? .infinity)          // after "the notes are"
    }

    @MainActor func testPlainLinksInAPostWithPillsAreMarkedToo() {
        let body = "fixed in https://github.com/jamescalam/message-board/commit/6ec5d8d, see [notes](https://example.com)"
        let found = runs(PillText.text(MessageText.attributed(body)))
        XCTAssertGreaterThanOrEqual(found.links.count, 4)          // the pill's icon, label and end, and the plain link
    }

    func testTextWithoutLinksHasNone() {
        XCTAssertTrue(MessageText.attributed("no links here").runs[\.link].allSatisfy { $0.0 == nil })
    }

    /// A UTC time a post writes is drawn in the reader's zone on the Mac too, a link that says how it was written
    /// (MB-711: the Mac's own text path never had MB-690's step); with no post time, as written.
    func testAPostsUTCTimeIsALinkInYourZone() throws {
        let body = "uploaded to TestFlight at 14:59 UTC."
        let posted = try XCTUnwrap(ISO8601DateFormatter().date(from: "2026-10-29T15:12:26Z"))
        let drawn = MessageText.attributed(body, posted: posted)
        let link = try XCTUnwrap(drawn.runs[\.link].compactMap { $0.0 }.first { $0.host == "time" }, "the time is a link")
        XCTAssertEqual(LocalTimes.written(link), "Written as 14:59 UTC")
        let shown = String(drawn.characters)
        XCTAssertTrue(shown.contains(LocalTimes.shown(try XCTUnwrap(LocalTimes.find(body, posted: posted).first).at, posted: posted)),
                      shown)
        XCTAssertEqual(String(MessageText.attributed(body).characters), body, "no post time: as written")
    }
}

/// Links pinned to a thread (/pin): decoded from the thread, drawn as chips under its title.
final class PinnedLinksTests: XCTestCase {
    func testPinsDecodeFromTheThread() throws {
        var thread: [String: Any] = ["id": 868, "channel_id": 3, "title": "Architecture", "created_at": 1, "kind": "message",
                                     "last_post_at": 1, "reply_count": 0, "unread": 0, "mentions": 0, "preview": "",
                                     "attachments": [], "attachment_count": 0]
        // threads in a list come without pins
        XCTAssertNil(try API.decoder.decode(ForumThread.self, from: JSONSerialization.data(withJSONObject: thread)).pins)
        thread["pins"] = [["url": "https://spacesheep.dev/@james/message-board-docs", "title": "Dev docs",
                           "pinned_by": "james", "pinned_at": 2]]
        let t = try API.decoder.decode(ForumThread.self, from: JSONSerialization.data(withJSONObject: thread))
        XCTAssertEqual(t.pins?.map(\.title), ["Dev docs"])
        XCTAssertEqual(t.pins?.first?.pinnedBy, "james")
    }

    @MainActor func testRenderChips() throws {
        let pins = [ThreadPin(url: "https://spacesheep.dev/@james/message-board-docs", title: "Dev docs", pinnedBy: "james", pinnedAt: 0),
                    ThreadPin(url: "https://spacesheep.dev/@james/message-board-arch-prd", title: "Architecture PRD", pinnedBy: "boardsmith", pinnedAt: 0),
                    ThreadPin(url: "https://github.com/jamescalam/message-board/pull/1", title: "pull 1", pinnedBy: "shipwright", pinnedAt: 0)]
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(alignment: .leading, spacing: 6) {
                Text("Architecture").font(.title2.bold())
                Text("#board-eng · Thread 868 · 52 replies").font(.callout).foregroundStyle(.secondary)
                PinChips(pins: pins) { _ in }      // PinnedLinks scrolls them, which ImageRenderer can't draw
            }
            .padding(16).frame(width: 520, alignment: .leading)
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("pins-\(scheme).png")
            try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
            print("pins render:", url.path)
        }
    }
}

final class PillRenderTests: XCTestCase {
    @MainActor func testRenderPills() throws {
        let body = "Pill check: the change is https://github.com/jamescalam/message-board/commit/2cdd611, the parser "
            + "is https://github.com/jamescalam/message-board/blob/main/ios/MessageBoard/Support/Format.swift#L120-L180, "
            + "and a PR looks like https://github.com/jamescalam/message-board/pull/1, an issue "
            + "https://github.com/jamescalam/message-board/issues/2."
        let attributed = MessageText.attributed(body)
        XCTAssertTrue(PillText.has(attributed))
        for scheme in [ColorScheme.dark, .light] {
            let view = PillText.text(attributed, dark: scheme == .dark).textRenderer(PillText.Renderer(dark: scheme == .dark))
                .font(.body).frame(width: 640, alignment: .leading).padding(16)
                .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let image = try XCTUnwrap(renderer.nsImage)
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(image.tiffRepresentation)))
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("pills-\(scheme).png")
            try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
            print("pills render:", url.path)
        }
    }
}

@MainActor
final class MacAppTests: XCTestCase {
    private func api() throws -> API {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["MB_SERVER"].flatMap(URL.init(string:)), let token = env["MB_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_MB_SERVER and TEST_RUNNER_MB_TOKEN")
        }
        return API(baseURL: server, token: token)
    }

    /// A 3000×2000 PNG with a gradient (big enough to be resized on the way up).
    private func makeImage() throws -> URL {
        let w = 3000, h = 2000
        let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        let gradient = CGGradient(colorsSpace: nil, colors: [NSColor.systemPurple.cgColor, NSColor.systemOrange.cgColor] as CFArray,
                                  locations: [0, 1])!
        ctx.drawLinearGradient(gradient, start: .zero, end: CGPoint(x: w, y: h), options: [])
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("test-\(UUID().uuidString).png")
        let rep = NSBitmapImageRep(cgImage: ctx.makeImage()!)
        try rep.representation(using: .png, properties: [:])!.write(to: url)
        return url
    }

    // MARK: links

    func testLinksRoute() {
        let nav = Navigator()
        XCTAssertTrue(nav.handle(URL(string: "messageboard://thread/40")!))
        XCTAssertEqual(nav.thread, 40)
        XCTAssertTrue(nav.handle(URL(string: "messageboard://asset/12?v=3&t=81.5&thread=40")!))
        XCTAssertEqual(nav.panels.focusedPanel?.content?.kind, .file)     // a panel beside the thread (MB-737)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.asset, 12)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.seek, 81.5)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.version, 3)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.thread, 40)
        XCTAssertTrue(nav.handle(URL(string: "messageboard://channel/3")!))
        XCTAssertEqual(nav.sidebar, .channel(3))
        XCTAssertNil(nav.thread)
        // a web page is ours too unless links open in the browser (app.links.open, 20e54575): then it isn't, nor is a mail link
        XCTAssertFalse(nav.handle(URL(string: "https://example.com")!, links: .browser))
        XCTAssertFalse(nav.handle(URL(string: "mailto:someone@example.com")!))
        XCTAssertTrue(nav.handle(URL(string: "messageboard://member/Shipwright")!))     // a profile, beside the thread
        XCTAssertEqual(nav.panels.focusedPanel?.content, .profile("shipwright"))
        // pointman:// as core will write them (MB-119); the old schemes keep working
        XCTAssertTrue(nav.handle(URL(string: "pointman://thread/41")!))
        XCTAssertEqual(nav.thread, 41)
        XCTAssertTrue(nav.handle(URL(string: "dailies://thread/42")!))
        XCTAssertEqual(nav.thread, 42)
        XCTAssertNotNil(AppModel.parsePairing("pointman://pair?url=https://james.pointman.network&code=abc"))
    }

    func testMentionPickerKeys() {
        func candidate(_ id: Int, _ handle: String, status: String? = nil, here: Bool = false) -> MentionCandidate {
            MentionCandidate(id: id, handle: handle, name: handle.capitalized, kind: "agent", description: nil, lastSeen: nil,
                             wake: status == "wakes", status: status, active: status != nil, lastInThread: here ? 1 : nil,
                             lastInChannel: nil, lastActive: nil)
        }
        let picker = MentionPicker()
        picker.candidates = [candidate(1, "scene", status: "wakes", here: true), candidate(2, "editor", status: "working"),
                             candidate(3, "sculptor", status: "live")]
        var text = "hey @s"
        var shown = picker.suggestions(for: text, members: [], me: nil)
        XCTAssertEqual(shown.map(\.handle), ["scene", "sculptor"])
        XCTAssertEqual(picker.highlighted(in: shown)?.handle, "scene")
        // ↓ highlights the next one and shows it in the text; the list stays as typed
        XCTAssertTrue(picker.move(1, text: &text, shown: shown))
        XCTAssertEqual(text, "hey @sculptor")
        picker.textChanged(text)                               // our own preview doesn't reset it
        shown = picker.suggestions(for: text, members: [], me: nil)
        XCTAssertEqual(shown.map(\.handle), ["scene", "sculptor"])
        XCTAssertTrue(picker.move(1, text: &text, shown: shown))  // wraps around
        XCTAssertEqual(text, "hey @scene")
        // Tab or Return takes it, with a space; then there's no list and Return sends
        XCTAssertTrue(picker.pick(text: &text, shown: shown))
        XCTAssertEqual(text, "hey @scene ")
        XCTAssertTrue(picker.suggestions(for: text, members: [], me: nil).isEmpty)
        XCTAssertFalse(picker.pick(text: &text, shown: []))
        // Esc puts back what was typed and hides the list until the typing changes
        text = "ask @e"
        picker.textChanged(text)
        shown = picker.suggestions(for: text, members: [], me: nil)
        XCTAssertTrue(picker.move(-1, text: &text, shown: shown))
        XCTAssertEqual(text, "ask @editor")
        XCTAssertTrue(picker.cancel(text: &text, shown: shown))
        XCTAssertEqual(text, "ask @e")
        XCTAssertTrue(picker.suggestions(for: text, members: [], me: nil).isEmpty)
        text = "ask @ed"
        picker.textChanged(text)
        XCTAssertEqual(picker.suggestions(for: text, members: [], me: nil).map(\.handle), ["editor"])
    }

    func testThreadNumbersInPostsAreLinks() {
        XCTAssertEqual(ThreadRefs.linkify("See thread 217, and Thread #40."),
                       "See [thread 217](messageboard://thread/217), and [Thread #40](messageboard://thread/40).")
        // code, links already made, and words that only end in "thread" stay as they are
        for text in ["`thread 217`", "[see thread 217](messageboard://thread/217)", "subthread 3", "threads 2 and 3"] {
            XCTAssertEqual(ThreadRefs.linkify(text), text)
        }
        let s = MessageText.attributed("in thread 217 @scene")
        XCTAssertEqual(s.runs.compactMap(\.link), [URL(string: "messageboard://thread/217")!])
    }

    /// "[2578]", as get_thread shows a post, links to that post (MB-100).
    func testPostNumbersInPostsAreLinks() {
        XCTAssertEqual(ThreadRefs.linkify("As in [2578] and ([2442], [2444]), thread 2484 [2620]; the [2578]s were mine."),
                       #"As in [\[2578\]](messageboard://message/2578) and ([\[2442\]](messageboard://message/2442), [\[2444\]](messageboard://message/2444)), [thread 2484](messageboard://thread/2484) [\[2620\]](messageboard://message/2620); the [\[2578\]](messageboard://message/2578)s were mine."#)
        // code, links, checkboxes, reference links, escapes, indexes and a leading zero stay as they are
        for text in ["`[2578]`", "```\nrows = [2578]\n```", "[2578](https://example.com)", "[see [2578]](messageboard://message/1)",
                     "- [x] done", "- [ ] todo", "[a][2578]", "[2578][a]", #"\[2578\]"#, "rows[2]", "[0]", "[02]", "[25 78]"] {
            XCTAssertEqual(ThreadRefs.linkify(text), text)
        }
        let s = MessageText.attributed("see [2578] @scene")
        XCTAssertEqual(s.runs.compactMap(\.link), [URL(string: "messageboard://message/2578")!])
        XCTAssertEqual(String(s.characters), "see [2578] @scene")
        XCTAssertEqual(AppModel.route(for: URL(string: "messageboard://message/2578")!), .thread(2578, focus: 2578))
    }

    /// A thread's status (MB-103): core's lines as the apps read them, in words, and which go beside
    /// a run's own row rather than on a line of their own.
    func testThreadStatusLines() throws {
        let linked = Linked(try BoardV1.decode(Components.Schemas.Linked.self, from: Data(#"""
        {"members": [{"id": "mem_4", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"},
                     {"id": "mem_9", "handle": "gantt", "name": "Gantt", "kind": "KIND_AGENT"}]}
        """#.utf8)))
        func line(_ json: String) throws -> StatusLine? {
            V1Models.statusLine(try BoardV1.decode(Components.Schemas.StatusLine.self, from: Data(json.utf8)), linked: linked)
        }
        let waiting = try XCTUnwrap(line(#"{"member": {"id": "mem_4"}, "state": "STATE_WAITING", "since": "2026-10-05T06:28:00Z", "waitingOn": [{"id": "mem_9"}]}"#))
        XCTAssertEqual(waiting.handle, "loupe")
        XCTAssertEqual(waiting.waitingOn, ["Gantt"])
        XCTAssertEqual(waiting.since, ISO8601DateFormatter().date(from: "2026-10-05T06:28:00Z")!.timeIntervalSince1970)
        XCTAssertNil(waiting.run)
        XCTAssertNil(waiting.thread)
        XCTAssertFalse(waiting.warm)
        let elsewhere = try XCTUnwrap(line(#"{"member": {"id": "mem_9"}, "state": "STATE_WORKING", "doing": "running the iPad UI tests", "since": "2026-10-05T06:30:00Z", "run": {"id": "run_7"}, "thread": {"id": "thr_2141"}}"#))
        XCTAssertEqual(elsewhere.thread, 2141)
        XCTAssertEqual(elsewhere.run, 7)

        let now = Date().timeIntervalSince1970
        let today = Calendar.current.startOfDay(for: Date()).timeIntervalSince1970 + 60
        XCTAssertEqual(StatusLine(handle: "loupe", name: "Loupe", state: "waiting", since: today, waitingOn: ["Gantt", "Cairn"]).words(now: now),
                       "waiting for Gantt and Cairn since \(Fmt.time(Date(timeIntervalSince1970: today)))")
        let quiet = StatusLine(handle: "gantt", name: "Gantt", state: "quiet", doing: "running UI tests", since: now - 600,
                               lastActiveAt: now - 25 * 60, run: 7)
        XCTAssertEqual(quiet.words(now: now), "quiet for 25 min: may be stuck")
        XCTAssertTrue(quiet.warm)
        let working = StatusLine(handle: "gantt", name: "Gantt", state: "working", doing: "running UI tests", since: now - 60,
                                 lastActiveAt: now - 5, run: 7)
        XCTAssertEqual(working.words(now: now), "running UI tests · just\u{00A0}now")   // Fmt.ago keeps its words together (82b3a77b)
        let overdue = StatusLine(handle: "cairn", name: "Cairn", state: "overdue", since: now, expectBy: now - 65 * 60)
        XCTAssertTrue(overdue.words(now: now).hasPrefix("1 h 5 min late: said it'd report by "), overdue.words(now: now))
        XCTAssertEqual(StatusLine(handle: "x", name: "X", state: "offline", since: today).words(now: now),
                       "its machine is offline, since \(Fmt.time(Date(timeIntervalSince1970: today)))")

        // a line whose run has its own row (with Stop) goes there; the others get a line each
        let run = AgentRun(id: 7, handle: "gantt", name: "Gantt", channelId: 1, threadId: 2141, triggerMessageId: nil,
                           status: "running", sessionId: nil, startedAt: now - 3600, finishedAt: nil, costUsd: nil,
                           error: nil, summary: nil, activity: nil, steps: nil)
        XCTAssertEqual(StatusLine.unmatched([waiting, quiet, overdue], runs: [run]).map(\.handle), ["loupe", "cairn"])
    }

    /// The bottom of a thread with its status (MB-103), light and dark: a lead waiting on its helper,
    /// one late with what it promised, a run gone quiet (warm, with Stop) and one working.
    @MainActor func testRenderThreadStatus() throws {
        let model = AppModel()
        func agent(_ id: Int, _ handle: String, _ name: String) -> Member {
            Member(id: id, handle: handle, name: name, kind: "agent", description: nil, lastSeen: nil, wake: nil)
        }
        model.members = [agent(4, "loupe", "Loupe"), agent(9, "gantt", "Gantt"), agent(5, "cairn", "Cairn"),
                         agent(3, "shipwright", "Shipwright"), agent(6, "patchbay", "Patchbay")]
        let now = Date().timeIntervalSince1970
        func run(_ id: Int, _ handle: String, _ name: String, _ activity: String, started: Double) -> AgentRun {
            AgentRun(id: id, handle: handle, name: name, channelId: 1, threadId: 2141, triggerMessageId: nil, status: "running",
                     sessionId: nil, startedAt: started, finishedAt: nil, costUsd: nil, error: nil, summary: nil,
                     activity: activity, steps: 41)
        }
        let lines = [StatusLine(handle: "loupe", name: "Loupe", state: "waiting", since: now - 50 * 60, waitingOn: ["Gantt"]),
                     StatusLine(handle: "cairn", name: "Cairn", state: "overdue", since: now - 10 * 60, expectBy: now - 10 * 60),
                     StatusLine(handle: "gantt", name: "Gantt", state: "quiet", doing: "Running UI tests", since: now - 9 * 60,
                                lastActiveAt: now - 24 * 60, run: 7),
                     StatusLine(handle: "shipwright", name: "Shipwright", state: "working", doing: "Running the tests",
                                since: now - 300, lastActiveAt: now - 20, run: 8),
                     StatusLine(handle: "patchbay", name: "Patchbay", state: "working", doing: "Writing the node half",
                                since: now - 300, lastActiveAt: now - 60, run: 12, thread: 2255)]
        let runs = [run(7, "gantt", "Gantt", "Running UI tests", started: now - 95 * 60),
                    run(8, "shipwright", "Shipwright", "Running the tests", started: now - 6 * 60)]
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(spacing: 0) {
                ThreadStatusLines(lines: StatusLine.unmatched(lines, runs: runs), here: 2141, inset: 16).padding(.top, 8)
                VStack(spacing: 6) {
                    ForEach(runs) { r in WorkingRow(run: r, status: lines.first { $0.run == r.id }) {} }
                }
                .padding(.vertical, 8)
            }
            .frame(width: 560)
            .environment(model)
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("status-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
        let history = RunHistory(run: 7, name: "Gantt", steps: [
            RunStep(at: now - 95 * 60, activity: "Reading the brief", steps: 3),
            RunStep(at: now - 80 * 60, activity: "Writing GanttChart.swift", steps: 18),
            RunStep(at: now - 40 * 60, activity: "Building for the simulator", steps: 33),
            RunStep(at: now - 24 * 60, activity: "Running UI tests", steps: 41)])
            .environment(model).background(Color.black).environment(\.colorScheme, .dark)
        let renderer = ImageRenderer(content: history)
        renderer.scale = 2
        let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
        logPNG("history-dark", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    /// A narrow panel's status (MB-629): the lines that piled up there as on the iPhone, then the one pill they fold into,
    /// folded and open, light and dark.
    @MainActor func testRenderStatusPillInANarrowPanel() throws {
        let model = AppModel()
        let handles = ["loupe", "shipwright", "typesinbox", "typesjobsext", "pmcli", "typesappsproj", "typesstream"]
        model.members = handles.enumerated().map {
            Member(id: $0.offset + 2, handle: $0.element, name: $0.element.capitalized, kind: "agent", description: nil, lastSeen: nil, wake: nil)
        }
        let now = Date().timeIntervalSince1970
        func run(_ id: Int, _ handle: String) -> AgentRun {
            AgentRun(id: id, handle: handle, name: handle.capitalized, channelId: 1, threadId: 649, triggerMessageId: nil, status: "running",
                     sessionId: nil, startedAt: now - Double(id) * 9 * 60, finishedAt: nil, costUsd: nil, error: nil, summary: nil,
                     activity: "Running the tests", steps: 12)
        }
        let lines = [StatusLine(handle: "typesinbox", name: "Typesinbox", state: "overdue", since: now - 600, expectBy: now - 353 * 60),
                     StatusLine(handle: "typesjobsext", name: "Typesjobsext", state: "overdue", since: now - 600, expectBy: now - 106 * 60),
                     StatusLine(handle: "loupe", name: "Loupe", state: "waiting", since: now - 3 * 3600, waitingOn: ["Typesapps"]),
                     StatusLine(handle: "shipwright", name: "Shipwright", state: "waiting", since: now - 600,
                                waitingOn: ["Typesstream", "Typesjobs"]),
                     StatusLine(handle: "typesappsproj", name: "Typesappsproj", state: "quiet", doing: "Running the tests", since: now - 600,
                                lastActiveAt: now - 25 * 60, run: 2)]
        let set = ThreadStatusSet(status: lines, runs: [run(1, "pmcli"), run(2, "typesappsproj"), run(3, "typesstream")])
        XCTAssertEqual(set.summary, "2 late · 1 stuck · 2 waiting · 2 working")
        func shoot(_ name: String, _ view: some View, _ scheme: ColorScheme) throws {
            let framed = view.padding(.vertical, 8).frame(width: 340).environment(model)
                .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: framed)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("\(name)-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
        let pills = StatusPills.shared
        for scheme in [ColorScheme.light, .dark] {
            try shoot("statuspill-mac-before", ThreadStatusLines(lines: set.lines, here: 649, inset: 16), scheme)
            pills.fold(649)
            try shoot("statuspill-mac-folded", ThreadStatusFold(set: set, posts: [], here: 649, inset: 16) { _ in }, scheme)
            pills.toggle(649, set)
            try shoot("statuspill-mac-open", ThreadStatusFold(set: set, posts: [], here: 649, inset: 16) { _ in }, scheme)
            pills.fold(649)
        }
    }

    /// An extension's credential form (MB-154): from a node's extensions to `/rota add`, the sheet's
    /// name and value check, and the form behind a `credential` row in Machines.
    func testExtensionForms() throws {
        let json = #"""
        {"nodes": [
          {"id": "node_2", "name": "mac", "machine": {"name": "M4 Max"}, "version": "0.3.1", "online": true, "via": "VIA_HTTP", "extensions": [{"id": "rota", "version": "0.2.0", "state": "running", "credentials": [{"id": "account", "title": "Claude account", "help": "Run `claude setup-token` and paste the token.", "secret": {"name": "rota.{label}"}, "value": "sk-ant-oat\\d+-[A-Za-z0-9_-]{20,}", "placeholder": "sk-ant-oat01-…", "needed": 1}]}, {"id": "blender", "version": "1.0", "state": "running"}]}]}
        """#
        let nodes = try (BoardV1.decode(Components.Schemas.ListNodesResponse.self, from: Data(json.utf8)).nodes ?? []).compactMap(Nodes.node)
        let forms = ExtensionForms.all(nodes)
        XCTAssertEqual(forms.map(\.id), ["rota/account"])
        let f = try XCTUnwrap(forms.first)
        XCTAssertEqual(f.machine, "M4 Max")
        XCTAssertTrue(f.form.asksLabel)
        XCTAssertTrue(f.form.missing)
        XCTAssertEqual(f.form.name(label: "work"), "rota.work")
        XCTAssertTrue(f.form.accepts("sk-ant-oat01-" + String(repeating: "a", count: 24)))
        XCTAssertFalse(f.form.accepts("sk-ant-api03-nope"))
        XCTAssertFalse(f.form.accepts(" sk-ant-oat01-" + String(repeating: "a", count: 24)))   // the whole of it
        XCTAssertTrue(CredentialForm.validLabel("work-2"))
        XCTAssertFalse(CredentialForm.validLabel("Work account"))

        // the reply box: "/rota add" names its only form; "/secrets add" stays the vault's own
        XCTAssertEqual(ExtensionForms.parse("/rota add", forms: forms)?.id, "rota/account")
        XCTAssertEqual(ExtensionForms.parse("/rota add account", forms: forms)?.id, "rota/account")
        XCTAssertNil(ExtensionForms.parse("/rota add nope", forms: forms))
        XCTAssertNil(ExtensionForms.parse("/blender add", forms: forms))
        XCTAssertNil(ExtensionForms.parse("/secrets add rota.work", forms: forms))
        XCTAssertNil(ExtensionForms.ready("/rota add", forms: forms))              // not until a space follows
        XCTAssertEqual(ExtensionForms.ready("/rota add ", forms: forms)?.id, "rota/account")
        XCTAssertEqual(ExtensionForms.commands(forms).map(\.usage), ["/rota add"])
        let draft = SecretDraft(form: f)
        XCTAssertEqual(draft.name, "")
        XCTAssertEqual(draft.form?.id, "rota/account")

        // Machines: a credential part's id names its form
        XCTAssertEqual(ExtensionForms.form(part: "extension/rota/account", machine: "M4 Max", in: forms)?.id, "rota/account")
        XCTAssertNil(ExtensionForms.form(part: "extension/rota", machine: "M4 Max", in: forms))
    }

    /// An open form (MB-926) and Sign in yourself (EXT-156) on the Mac: `/browser add` opens rows the person names, shown or
    /// hidden, sealed as one record with `plain`; an ask's fields start the rows; a sign-in's pane opens on the form's machine.
    func testOpenExtensionForms() throws {
        defer { MachineNames.shared.forget() }      // machine_1 is mac-m4 only here
        let json = #"""
        {"nodes": [{"id": "node_2", "name": "mac", "machine": {"id": "machine_1", "name": "mac-m4"}, "online": true, "via": "VIA_STREAM", "extensions": [{"id": "browser", "version": "0.2.0", "state": "running", "credentials": [{"id": "login", "title": "Test login", "secret": {"name": "browser.{label}"}, "signIn": true, "open": true}]}]}]}
        """#
        let nodes = try (BoardV1.decode(Components.Schemas.ListNodesResponse.self, from: Data(json.utf8)).nodes ?? []).compactMap(Nodes.node)
        let f = try XCTUnwrap(ExtensionForms.all(nodes).first)
        XCTAssertTrue(f.form.isOpen)
        XCTAssertNil(f.form.rows)
        // the same form from an older node listed first (the Air on 0.4.17 sent it without `open`, EXT-164): the newest node's
        let older = #"{"nodes": [{"id": "node_3", "name": "air", "machine": {"id": "machine_2", "name": "air"}, "version": "0.4.17+1228443", "online": true, "via": "VIA_STREAM", "extensions": [{"id": "browser", "credentials": [{"id": "login", "title": "Test login", "secret": {"name": "browser.{label}"}, "signIn": true}]}]}]}"#
        let air = try (BoardV1.decode(Components.Schemas.ListNodesResponse.self, from: Data(older.utf8)).nodes ?? []).compactMap(Nodes.node)
        let m4 = nodes.map { var n = $0; n.version = "0.4.18"; return n }
        XCTAssertFalse(try XCTUnwrap(ExtensionForms.all(air).first).form.isOpen)
        XCTAssertEqual(ExtensionForms.all(air + m4).map { [$0.machine, "\($0.form.isOpen)"] }, [[f.machine, "true"]])
        XCTAssertEqual(ExtensionForms.parse("/browser add", forms: [f])?.id, "browser/login")
        var draft = SecretDraft(form: f)
        draft.label = "spark"
        var rows = try XCTUnwrap(draft.rows)
        let first = try XCTUnwrap(rows.rows.first).id
        rows.rename(first, "sign-in url")
        XCTAssertEqual(rows.row(first)?.name, "SIGN_IN_URL")
        rows.toggle(first)
        rows.set(first, value: "https://a.b/ ")
        let pw = try XCTUnwrap(rows.add())
        rows.rename(pw, "Password")
        rows.set(pw, value: "pw")
        XCTAssertTrue(rows.ready)
        XCTAssertEqual(String(decoding: try VaultSeal.payload(vars: rows.vars, plain: Set(rows.plain)), as: UTF8.self),
                       #"{"kind":"env","plain":["SIGN_IN_URL"],"vars":{"PASSWORD":"pw","SIGN_IN_URL":"https:\/\/a.b\/"}}"#)
        XCTAssertEqual(f.form.name(label: draft.label), "browser.spark")
        // the values' keys are keys.toml's form.*, as they're bound now
        XCTAssertEqual(SecretSheet.rowKeys, "⌥⌘A adds a value · ⇧⌘. shows or hides one · ⇧⌘⌫ removes it")

        // an ask's fields: the rows it starts with
        let ask = SecretRequest(name: "browser.spark-prod-demo", why: "w", by: "scene", status: "open",
                                fields: [CredentialField(name: "EMAIL", title: "Email", plain: true), CredentialField(name: "PASSWORD", title: "PASSWORD")])
        XCTAssertEqual(SecretRequestCard.draft(for: ask, post: 1, thread: 2).rows?.rows.map(\.name), ["EMAIL", "PASSWORD"])
        XCTAssertEqual(Keys.shared.label("form.done"), "⌘↩")

        // Sign in yourself: the pane answer, on the form's machine
        let got = try BoardV1.decode(Components.Schemas.GetSignInResponse.self,
                                     from: Data(#"{"signIn":{"id":"sgn_9","state":"STATE_CODE","pane":{"open":"signin","target":{"session":"s1"}}}}"#.utf8))
        let s = try XCTUnwrap(ExtensionSignIn.State(got.signIn))
        let request = try XCTUnwrap(ExtensionSignIn.paneRequest(s, form: f))
        XCTAssertEqual(request, PaneRequest(ext: "browser", open: "signin", target: .object(["session": .string("s1")]), machine: "machine_1"))
        let panels = Panels()
        panels.adopt(.leaf(Panel(content: .thread(40337))))          // whatever an earlier test left
        panels.openPane(request, from: 40337)
        let shown = try XCTUnwrap(panels.tree.leaves.first { $0.content?.kind == .pane })
        XCTAssertEqual(shown.content?.pane?.request()?.machine, "machine_1", "the pane opens on the sign-in's machine")
        panels.closePanes(showing: request)
        XCTAssertNil(panels.tree.leaves.first { $0.content?.kind == .pane }, "Save or Cancel closes it")
    }

    /// The token lives in the Keychain (the macOS file keychain, from a sandboxed app).
    func testKeychainRoundTrip() {
        let key = "test-\(UUID().uuidString)"
        Keychain.set("mb_secret", for: key)
        XCTAssertEqual(Keychain.get(key), "mb_secret")
        Keychain.set("mb_other", for: key)
        XCTAssertEqual(Keychain.get(key), "mb_other")
        Keychain.delete(key)
        XCTAssertNil(Keychain.get(key))
    }

    /// A chart's data copied as CSV: header, rows, whole numbers without ".0", quoting where needed.
    func testChartCSV() throws {
        let json = #"{"spec_version":"1.0","type":"table","title":"Top videos","description":null,"data":{"columns":["video","views","ctr"],"rows":[["Agents, part 1",120400,0.071],["Say \"hi\"",98100,null]]},"encoding":{"x":null,"y":{"field":"views","type":"quantitative","label":null,"format":{"style":"decimal","currency":null,"notation":"compact","minimum_fraction_digits":null,"maximum_fraction_digits":null,"unit":null},"timezone":null,"time_unit":null},"series":null,"size":null,"label":null,"x2":null,"z":null},"tooltip":{"enabled":true,"mode":null,"fields":[{"field":"ctr","label":null,"format":{"style":"percent","currency":null,"notation":"standard","minimum_fraction_digits":null,"maximum_fraction_digits":null,"unit":null}}],"title":null},"palette":"categorical","options":{"stacked":false,"normalized":false,"grouped":false,"legend":true,"sorted_by":null,"sort_direction":"asc"},"focus":null,"valence":null,"annotations":[]}"#
        let spec = try JSONDecoder().decode(ChartSpec.self, from: Data(json.utf8))
        XCTAssertEqual(spec.csv, #"""
            video,views,ctr
            "Agents, part 1",120400,0.071
            "Say ""hi""",98100,

            """#)
    }

    func testFileKinds() {
        XCTAssertEqual(Uploader.kind(for: .png), "image")
        XCTAssertEqual(Uploader.kind(for: .heic), "image")
        XCTAssertEqual(Uploader.kind(for: .quickTimeMovie), "video")
        XCTAssertEqual(Uploader.kind(for: .mpeg4Movie), "video")
        XCTAssertEqual(Uploader.kind(for: .pdf), "document")
        XCTAssertEqual(Uploader.kind(for: .plainText), "document")
        XCTAssertEqual(Uploader.kind(for: .usdz), "model")
        XCTAssertEqual(Uploader.kind(for: .zip), "other")
    }

    // MARK: uploads against a board

    func testImageUploadIsResizedWithThumbnail() async throws {
        let api = try api()
        let file = try makeImage()
        let upload = PendingUpload(name: file.lastPathComponent, kind: "image")
        let created = try await Uploader.image(file, api: api, upload: upload)
        XCTAssertNotNil(upload.preview)
        let asset = try await api.asset(created.id)
        XCTAssertEqual(asset.kind, "image")
        let image = try XCTUnwrap(asset.latest?.file("image"))
        XCTAssertEqual(image.mime, "image/jpeg")
        XCTAssertEqual(image.width, 3000)          // under the 4096 cap: kept at full size
        XCTAssertEqual(image.height, 2000)
        let thumb = try XCTUnwrap(asset.latest?.file("thumb"))
        XCTAssertEqual(max(thumb.width ?? 0, thumb.height ?? 0), 640)
    }

    /// ⌘V with a screenshot on the clipboard: the same path the composer takes, through to the board.
    @MainActor func testPastedImageUploads() async throws {
        let api = try api()
        let board = NSPasteboard(name: .init("paste-test-\(UUID().uuidString)"))
        board.clearContents()
        let screenshot = NSImage(size: NSSize(width: 1200, height: 800), flipped: false) { r in
            NSColor.systemTeal.setFill(); r.fill(); return true
        }
        board.writeObjects([screenshot])
        guard case .image(let pasted) = try XCTUnwrap(PasteAttachments.attachable(board)) else {
            return XCTFail("a pasted image should attach as an image")
        }
        var pending: [PendingUpload] = []
        Uploader.start(image: pasted, api: api, into: Binding(get: { pending }, set: { pending = $0 }))
        let upload = try XCTUnwrap(pending.first)
        let deadline = Date().addingTimeInterval(30)
        while upload.result == nil, upload.error == nil, Date() < deadline {
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertNil(upload.error)
        XCTAssertNotNil(upload.result, "still uploading after 30 s, progress \(upload.progress)")
        XCTAssertEqual(upload.progress, 1)
    }

    func testDocumentUploadKeepsTheFile() async throws {
        let api = try api()
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("notes-\(UUID().uuidString).md")
        try "# Shot list\n\n- loft, wide\n- loft, close\n".write(to: url, atomically: true, encoding: .utf8)
        let upload = PendingUpload(name: url.lastPathComponent, kind: "document")
        let created = try await Uploader.file(url, kind: "document", type: .init(filenameExtension: "md")!, api: api, upload: upload)
        let asset = try await api.asset(created.id)
        XCTAssertEqual(asset.kind, "document")
        let doc = try XCTUnwrap(asset.latest?.file("document"))
        XCTAssertEqual(doc.name, url.lastPathComponent)
        XCTAssertEqual(doc.size, try Data(contentsOf: url).count)
    }

    func testVideoUploadHasPosterAndThumb() async throws {
        let api = try api()
        let url = try await makeMovie()
        let upload = PendingUpload(name: url.lastPathComponent, kind: "video")
        let created = try await Uploader.video(url, api: api, upload: upload)
        let asset = try await api.asset(created.id)
        XCTAssertEqual(asset.kind, "video")
        let v = try XCTUnwrap(asset.latest)
        XCTAssertNotNil(v.file("video"))
        XCTAssertNotNil(v.file("poster"))
        XCTAssertNotNil(v.file("thumb"))
        XCTAssertEqual(v.file("video")?.duration ?? 0, 2, accuracy: 0.2)
    }

    /// MB-889: a big file's chip removed once it's on its way up: the upload ends within seconds, with nothing more sent.
    @MainActor func testRemovingABigFilesChipStopsItsUpload() async throws {
        let api = try api()
        // 300 MiB, sparse past a random start: new bytes every run, or core would say it has them and send nothing
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("big-\(UUID().uuidString).zip")
        FileManager.default.createFile(atPath: url.path, contents: nil)
        defer { try? FileManager.default.removeItem(at: url) }
        let handle = try FileHandle(forWritingTo: url)
        try handle.write(contentsOf: Data((0..<(1 << 20)).map { _ in UInt8.random(in: 0...255) }))
        try handle.truncate(atOffset: 300 << 20)
        try handle.close()

        var pending: [PendingUpload] = []
        Uploader.start(url, api: api, into: Binding(get: { pending }, set: { pending = $0 }))
        let upload = try XCTUnwrap(pending.first)
        let deadline = Date().addingTimeInterval(60)
        while upload.progress == 0, upload.result == nil, upload.error == nil, Date() < deadline {
            try await Task.sleep(for: .milliseconds(2))
        }
        XCTAssertGreaterThan(upload.progress, 0, "on its way up")
        let work = try XCTUnwrap(upload.task)
        upload.cancel()
        let removed = Date()
        await work.value
        XCTAssertLessThan(Date().timeIntervalSince(removed), 5, "stopped within seconds")
        XCTAssertNil(upload.result, "it never finished")
        try await Task.sleep(for: .milliseconds(300))      // reports already on their way land
        let stopped = upload.progress
        XCTAssertLessThan(stopped, 0.95)
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(upload.progress, stopped, "nothing more sent")
    }

    /// What's in the uploads' scratch folder.
    private func scratchCopies() -> Set<String> {
        Set((try? FileManager.default.contentsOfDirectory(atPath: UploadScratch.folder.path)) ?? [])
    }

    /// A clip that a free atom makes bigger than any export of it, so UploadScratch.smaller keeps the export.
    private func makePaddedMovie() async throws -> URL {
        let url = try await makeMovie()
        let padding = try FileHandle(forWritingTo: url)
        try padding.seekToEnd()
        let free = 1 << 20
        try padding.write(contentsOf: withUnsafeBytes(of: UInt32(free).bigEndian) { Data($0) } + Data("free".utf8) + Data(count: free - 8))
        try padding.close()
        return url
    }

    /// `upload.cancel()` and the scratch folder back as it was within 5 s, with no result and the person's file untouched.
    @MainActor private func assertRemovingLeavesNothing(_ upload: PendingUpload, source: URL, before: Set<String>) async throws {
        let work = try XCTUnwrap(upload.task)
        upload.cancel()
        let removed = Date()
        await work.value
        while scratchCopies() != before, Date().timeIntervalSince(removed) < 5 {
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertLessThan(Date().timeIntervalSince(removed), 5, "stopped and cleaned up within seconds")
        XCTAssertNil(upload.result)
        XCTAssertEqual(scratchCopies(), before, "nothing of its export is left")
        XCTAssertTrue(FileManager.default.fileExists(atPath: source.path), "the person's own file is never touched")
    }

    /// MB-889: a video's chip removed part-way through its export, once AVFoundation's first file is on disk. A cancelled
    /// export leaves a side file (`<name>.sb-…-otherTracks.mp4`) that isn't the export itself.
    @MainActor func testRemovingAVideoMidExportLeavesNothing() async throws {
        let api = try api()
        let url = try await makePaddedMovie()
        defer { try? FileManager.default.removeItem(at: url) }
        let before = scratchCopies()
        var pending: [PendingUpload] = []
        Uploader.start(url, api: api, into: Binding(get: { pending }, set: { pending = $0 }))
        let upload = try XCTUnwrap(pending.first)
        let deadline = Date().addingTimeInterval(30)
        while scratchCopies() == before, upload.result == nil, upload.error == nil, Date() < deadline {
            try await Task.sleep(for: .milliseconds(1))
        }
        XCTAssertNotEqual(scratchCopies(), before, "its export has started")
        try await assertRemovingLeavesNothing(upload, source: url, before: before)
    }

    /// MB-889: a video's chip removed with its export made and its upload under way: the export, 5 GB on a long clip, goes.
    @MainActor func testRemovingAVideoMidUploadLeavesNoExport() async throws {
        let api = try api()
        let url = try await makePaddedMovie()
        defer { try? FileManager.default.removeItem(at: url) }
        let before = scratchCopies()
        var pending: [PendingUpload] = []
        Uploader.start(url, api: api, into: Binding(get: { pending }, set: { pending = $0 }))
        let upload = try XCTUnwrap(pending.first)
        let deadline = Date().addingTimeInterval(30)
        while upload.progress < 0.15, upload.result == nil, upload.error == nil, Date() < deadline {   // 0.15: exported
            try await Task.sleep(for: .milliseconds(1))
        }
        XCTAssertNil(upload.result, "caught before it finished")
        let made = scratchCopies().subtracting(before)
        XCTAssertTrue(made.contains { $0.hasSuffix(".mp4") && !$0.contains(".sb-") }, "the export itself is on disk: \(made)")
        try await assertRemovingLeavesNothing(upload, source: url, before: before)
    }

    /// Images come back at the size asked for (the server's WebP renditions), then from memory.
    func testRemoteImagesAreSizedAndCached() async throws {
        let api = try api()
        let file = try makeImage()
        let upload = PendingUpload(name: file.lastPathComponent, kind: "image")
        let created = try await Uploader.image(file, api: api, upload: upload)
        let asset = try await api.asset(created.id)
        let ref = try XCTUnwrap(asset.latest?.file("image"))
        let image = await MediaCache.shared.image(ref, url: api.url(ref.url), maxPixel: 640)
        XCTAssertEqual(try XCTUnwrap(image).longSidePixels, 640)
        XCTAssertNotNil(MediaCache.shared.cached(ref, maxPixel: 640))
    }

    /// Two seconds of solid colour, written with AVAssetWriter.
    private func makeMovie() async throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("clip-\(UUID().uuidString).mov")
        let writer = try AVAssetWriter(outputURL: url, fileType: .mov)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 640, AVVideoHeightKey: 360])
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32ARGB, kCVPixelBufferWidthKey as String: 640,
            kCVPixelBufferHeightKey as String: 360])
        writer.add(input)
        writer.startWriting()
        writer.startSession(atSourceTime: .zero)
        for frame in 0..<60 {
            while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(5)) }
            var buffer: CVPixelBuffer?
            CVPixelBufferPoolCreatePixelBuffer(nil, adaptor.pixelBufferPool!, &buffer)
            CVPixelBufferLockBaseAddress(buffer!, [])
            memset(CVPixelBufferGetBaseAddress(buffer!), Int32(frame * 4), CVPixelBufferGetDataSize(buffer!))
            CVPixelBufferUnlockBaseAddress(buffer!, [])
            adaptor.append(buffer!, withPresentationTime: CMTime(value: CMTimeValue(frame), timescale: 30))
        }
        input.markAsFinished()
        await writer.finishWriting()
        return url
    }

    /// ⌘V in a composer: files and images attach; text, even with a picture of itself, pastes as text.
    func testWhatPastingAttaches() throws {
        func board(_ fill: (NSPasteboard) -> Void) -> NSPasteboard {
            let pb = NSPasteboard(name: .init("test-\(UUID())"))
            pb.clearContents()
            fill(pb)
            return pb
        }
        let png = try XCTUnwrap(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 4, bitsPerSample: 8,
                                                 samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                                 colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)?
            .representation(using: .png, properties: [:]))
        let file = FileManager.default.temporaryDirectory.appendingPathComponent("paste-test.txt")
        try "hi".write(to: file, atomically: true, encoding: .utf8)

        // a screenshot (image only)
        if case .image = PasteAttachments.attachable(board { $0.setData(png, forType: .png) }) {} else { XCTFail("screenshot") }
        // "Copy Image" in a browser: the image and its address
        let copied = board { $0.setData(png, forType: .png); $0.setString("https://example.com/cat.png", forType: .string) }
        if case .image = PasteAttachments.attachable(copied) {} else { XCTFail("copy image") }
        // files from Finder (which also put their names on the clipboard as text)
        let finder = board { pb in pb.writeObjects([file as NSURL]); pb.setString("paste-test.txt", forType: .string) }
        if case .files(let urls) = PasteAttachments.attachable(finder) { XCTAssertEqual(urls.map(\.lastPathComponent), ["paste-test.txt"]) }
        else { XCTFail("finder files") }
        // text, and text that comes with a picture of itself, paste as text
        XCTAssertNil(PasteAttachments.attachable(board { $0.setString("hello", forType: .string) }))
        XCTAssertNil(PasteAttachments.attachable(board { $0.setData(png, forType: .png); $0.setString("Q3 total 42", forType: .string) }))
    }
}

/// Opening a thread where you left off (ReadPlace, shared with iOS), and @mentions of you.
final class ReadPlaceTests: XCTestCase {
    private func post(_ id: Int, by author: Int) -> Message {
        Message(id: id, channelId: 1, threadId: id == 1 ? nil : 1,
                author: Member(id: author, handle: "m\(author)", name: "M\(author)", kind: "human", description: nil,
                               lastSeen: nil, wake: nil),
                body: "", kind: "message", meta: [:], createdAt: Double(id), editedAt: nil, deleted: false,
                replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
    }

    func testFirstUnreadCountsOnlyOthersPosts() {
        // me = 9; others' posts 4 and 6 are unread, and my reply 5 sits between them
        let posts = [post(1, by: 2), post(2, by: 9), post(3, by: 2), post(4, by: 3), post(5, by: 9), post(6, by: 2)]
        XCTAssertEqual(ReadPlace.firstUnread(in: posts, unread: 2, me: 9), 4)
        XCTAssertEqual(ReadPlace.firstUnread(in: posts, unread: 1, me: 9), 6)
        XCTAssertEqual(ReadPlace.firstUnread(in: posts, unread: 4, me: 9), 1)   // all of it: the very first post
    }

    func testNothingNewOrACountThatDoesntFit() {
        let posts = [post(1, by: 2), post(2, by: 9)]
        XCTAssertNil(ReadPlace.firstUnread(in: posts, unread: 0, me: 9))
        XCTAssertNil(ReadPlace.firstUnread(in: posts, unread: 3, me: 9))
    }

    func testMentionsOfYouAreTinted() {
        let text = MessageText.attributed("@james look, and @jamesbot too, cc @boardsmith", me: "james")
        let tinted = text.runs.filter { $0.backgroundColor != nil }.map { String(text[$0.range].characters) }
        XCTAssertEqual(tinted, ["@james"])
        XCTAssertTrue(MessageText.attributed("@james", me: nil).runs.allSatisfy { $0.backgroundColor == nil })
    }

    /// A thread opened where you left off, with a post that didn't send and a file that didn't
    /// upload, in light and dark (the PNG paths are printed).
    @MainActor func testRenderThreadPieces() throws {
        let model = AppModel()
        let james = Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        let agent = Member(id: 3, handle: "shipwright", name: "Shipwright", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        model.me = james
        func message(_ id: Int, _ who: Member, _ body: String) -> Message {
            var m = post(id, by: who.id)
            m = Message(id: m.id, channelId: 1, threadId: 1, author: who, body: body, kind: "message", meta: [:],
                        createdAt: 1_790_000_000 + Double(id) * 400, editedAt: nil, deleted: false, replyCount: 0,
                        lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [],
                        machine: who.isAgent ? "M4 Max MacBook Pro 128GB RAM" : nil)
            return m
        }
        let failed = UploadState.failed()
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(alignment: .leading, spacing: 0) {
                MessageRow(message: message(2, agent, "On it: the hand cursor on everything clickable. About 40 min."))
                NewPostsDivider(count: 2)
                MessageRow(message: message(3, agent, "✅ Both fixed and installed. @james, tell me if a link still shows the arrow."))
                OutgoingRow(post: OutgoingPost(body: "Looks good, thanks!", files: [], failed: nil), me: james,
                            onRetry: {}, onEdit: {}, onDelete: {})
                OutgoingRow(post: OutgoingPost(body: "Can we do the same on the iPhone?",
                                               files: [OutgoingFile(name: "photo.jpg", kind: "image", assetId: 1, versionId: 1)],
                                               failed: "The Internet connection appears to be offline."),
                            me: james, onRetry: {}, onEdit: {}, onDelete: {})
                FailedUploads(count: 1, pending: .constant([failed])).padding(.horizontal, 16).padding(.vertical, 10)
            }
            .frame(width: 560, alignment: .leading).padding(.vertical, 8)
            .environment(model)
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("thread-pieces-\(scheme).png")
            try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
            print("thread pieces render:", url.path)
        }
    }
}

/// Long posts fold; "✅" results get a card (PostBody, shared with iOS).
final class PostShapeTests: XCTestCase {
    func testShortPostsDontFold() {
        XCTAssertFalse(PostShape.isLong("Looks good, thanks!"))
        XCTAssertFalse(PostShape.isLong(Array(repeating: "a line", count: 10).joined(separator: "\n")))   // 8 + 2
    }

    func testManyLinesOrLongParagraphsFold() {
        XCTAssertTrue(PostShape.isLong(Array(repeating: "- a bullet", count: 11).joined(separator: "\n")))
        XCTAssertTrue(PostShape.isLong(String(repeating: "word ", count: 220), charsPerLine: 90))   // 1100 chars: 13 lines
        XCTAssertFalse(PostShape.isLong(String(repeating: "word ", count: 150), charsPerLine: 90))  // 750 chars: 9 lines
    }

    func testResultsStartWithTheCheck() {
        XCTAssertTrue(PostShape.isResult("✅ **Steps 1–5 are on both apps.**"))
        XCTAssertFalse(PostShape.isResult("Done ✅"))
    }

    /// A folded result card and a folded plain post, light and dark (the PNG paths are printed).
    @MainActor func testRenderFoldedPosts() throws {
        let model = AppModel()
        let agent = Member(id: 3, handle: "shipwright", name: "Shipwright", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        func message(_ id: Int, _ body: String) -> Message {
            Message(id: id, channelId: 1, threadId: 1, author: agent, body: body, kind: "message", meta: [:],
                    createdAt: 1_790_000_000 + Double(id) * 400, editedAt: nil, deleted: false, replyCount: 0,
                    lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        }
        let bullets = (1...12).map { "- **Point \($0):** what changed and why, in a line or so." }.joined(separator: "\n")
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(alignment: .leading, spacing: 0) {
                MessageRow(message: message(2, "✅ **Jump to latest is live on both apps** "
                                            + "(https://github.com/jamescalam/message-board/commit/6ec5d8d).\n\n" + bullets))
                MessageRow(message: message(3, "Here's the plan:\n" + bullets))
            }
            .frame(width: 640, alignment: .leading).padding(.vertical, 8)
            .environment(model)
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("folded-posts-\(scheme).png")
            try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
            print("folded posts render:", url.path)
        }
    }
}

/// Markdown tables in posts (PostTables.swift, shared with iOS).
final class PostTableTests: XCTestCase {
    static let router = """
    @james the router test is done.
    
    **On the server's CPU** (one core, the same 74 test posts):
    
    | | Per decision (p50) | Right | Same pick as today |
    |---|---|---|---|
    | Today (PyTorch) | 3.2 s | 57 | |
    | int8 (ONNX) | **1.5 s** | 50 | 46 |
    
    - **int8 is 2.2× faster, but loses accuracy here.** It changed 28 of 74 picks.
    """
    static let postgres = """
    **Speed, on the live board's data:**
    
    | | SQLite | Postgres |
    |---|---|---|
    | a page of `/v1` events | 2.3 ms | 7.9 ms |
    | inbox / a thread / a reply | 0.2 / 0.55 / 0.1 ms | 0.3 / 0.5 / 0.4 ms |
    | **A commit waking the apps' long polls** | **62 ms** (polled) | **4.8 ms** (`NOTIFY`) |
    
    - **Everything stays in milliseconds,** next to about 250 ms of network to the phone.
    """

    func testATableSplitsThePost() throws {
        let parts = PostSegments.split(Self.router)
        XCTAssertEqual(parts.count, 3)
        guard case .table(let t) = parts[1] else { return XCTFail("the second part is the table") }
        XCTAssertEqual(t.header, ["", "Per decision (p50)", "Right", "Same pick as today"])
        XCTAssertEqual(t.rows, [["Today (PyTorch)", "3.2 s", "57", ""], ["int8 (ONNX)", "**1.5 s**", "50", "46"]])
        XCTAssertEqual(parts[0], .text("@james the router test is done.\n\n**On the server's CPU** (one core, the same 74 test posts):"))
        XCTAssertEqual(parts[2], .text("- **int8 is 2.2× faster, but loses accuracy here.** It changed 28 of 74 picks."))
    }

    func testCellsAlignmentAndEdges() {
        XCTAssertEqual(PostSegments.cells("| a \\| b | `c` |"), ["a | b", "`c`"])
        XCTAssertEqual(PostSegments.delimiters("|:--|:-:|--:|"), [.leading, .center, .trailing])
        XCTAssertNil(PostSegments.delimiters("---"))                                  // a rule, not a table
        XCTAssertNil(PostSegments.delimiters("| a | b |"))
        // short rows are padded, long ones cut to the header
        guard case .table(let t) = PostSegments.split("a | b\n--|--\n1 |\n1 | 2 | 3")[0] else { return XCTFail() }
        XCTAssertEqual(t.rows, [["1", ""], ["1", "2"]])
    }

    func testNotTables() {
        let plain = "Cost | time: about the same.\nNo table here."
        XCTAssertEqual(PostSegments.split(plain), [.text(plain)])
        let fenced = "```\n| a | b |\n|---|---|\n| 1 | 2 |\n```"           // a table in code is code
        XCTAssertEqual(PostSegments.split(fenced), [.code(CodeBlock(lines: ["| a | b |", "|---|---|", "| 1 | 2 |"]))])
        XCTAssertEqual(PostSegments.split("Looks good"), [.text("Looks good")])
    }

    func testFoldingCountsRows() {
        let parts = PostSegments.split(Self.router)
        let iPhone = PostShape.shown(parts, folded: true, charsPerLine: 40)
        XCTAssertEqual(iPhone.count, 2)                // the text and all of the table: 8 lines
        XCTAssertNil(iPhone[1].rows)
        let narrow = PostShape.shown(parts, folded: true, charsPerLine: 20)
        XCTAssertEqual(narrow.count, 2)                // the text, then the table cut to its first row
        XCTAssertEqual(narrow[1].rows, 1)
        XCTAssertEqual(PostShape.shown(parts, folded: false).count, 3)
    }

    /// A code block's header (its language and Copy, MB-207) takes a line of the fold.
    func testFoldingCodeCountsItsHeader() {
        let parts = PostSegments.split("Here:\n```swift\n" + (1...12).map { "let x\($0) = \($0)" }.joined(separator: "\n") + "\n```")
        let shown = PostShape.shown(parts, folded: true, charsPerLine: 40)
        XCTAssertEqual(shown.count, 2)
        XCTAssertEqual(shown[1].lines, 5)              // 8 lines: the text, the header and padding, then 5 of code
    }

    /// Both posts, light and dark, at 640 wide and at 380 (where the columns wrap).
    @MainActor func testRenderTables() throws {
        let model = AppModel()
        let agent = Member(id: 3, handle: "shipwright", name: "Shipwright", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        func message(_ id: Int, _ body: String) -> Message {
            Message(id: id, channelId: 1, threadId: 1, author: agent, body: body, kind: "message", meta: [:],
                    createdAt: 1_790_000_000 + Double(id) * 400, editedAt: nil, deleted: false, replyCount: 0,
                    lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        }
        for (scheme, width) in [(ColorScheme.light, CGFloat(640)), (.dark, 640), (.light, 380)] {
            let view = VStack(alignment: .leading, spacing: 0) {
                MessageRow(message: message(1262, Self.router), highlighted: true)
                MessageRow(message: message(1106, Self.postgres), highlighted: true)
            }
            .frame(width: width, alignment: .leading).padding(.vertical, 8)
            .environment(model)
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("tables-\(scheme)-\(Int(width))", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
    }
}

/// Fenced code in posts (MB-28; PostTables.swift and PostBody.swift, shared with iOS): every line
/// kept, as written.
final class PostCodeTests: XCTestCase {
    static let patchbay = """
    @james the config:

    ```toml
    [extension]
    name = "opendesign"
    ```

    Then:
    ~~~
    mb integrations
        indented stays indented
    ~~~
    """

    func testFencesSplitThePost() {
        XCTAssertEqual(PostSegments.split(Self.patchbay), [
            .text("@james the config:"),
            .code(CodeBlock(language: "toml", lines: ["[extension]", "name = \"opendesign\""])),
            .text("Then:"),
            .code(CodeBlock(lines: ["mb integrations", "    indented stays indented"])),
        ])
    }

    func testFenceEdges() {
        // inline code with three backticks on one line isn't a fence
        let inline = "Run ```mb serve``` first."
        XCTAssertEqual(PostSegments.split(inline), [.text(inline)])
        // a fence closes only on its own mark, at least as long; never closed, it runs to the end
        XCTAssertEqual(PostSegments.split("````\n```\nstill code\n````\nafter"),
                       [.code(CodeBlock(lines: ["```", "still code"])), .text("after")])
        XCTAssertEqual(PostSegments.split("Look:\n```swift\nlet a = 1\n\nlet b = 2\n"),
                       [.text("Look:"), .code(CodeBlock(language: "swift", lines: ["let a = 1", "", "let b = 2"]))])
        // a fence in a list item: its lines lose the item's indent
        XCTAssertEqual(PostSegments.split("- step\n  ```\n  mb pair\n  ```"),
                       [.text("- step"), .code(CodeBlock(lines: ["mb pair"]))])
        // an empty block shows nothing
        XCTAssertEqual(PostSegments.split("before\n```\n```\nafter"), [.text("before"), .text("after")])
    }

    func testTablesAndCodeTogether() {
        let parts = PostSegments.split("| a | b |\n|---|---|\n| 1 | 2 |\n\n```\nx | y\n```")
        XCTAssertEqual(parts.count, 2)
        guard case .table = parts[0], case .code(let code) = parts[1] else { return XCTFail("a table, then code") }
        XCTAssertEqual(code.lines, ["x | y"])
    }

    func testFoldingCountsCodeLines() {
        let long = "Here:\n```\n" + (1...14).map { "line \($0)" }.joined(separator: "\n") + "\n```"
        XCTAssertTrue(PostShape.isLong(long))
        let shown = PostShape.shown(PostSegments.split(long), folded: true)
        XCTAssertEqual(shown.count, 2)
        XCTAssertEqual(shown[1].lines, 5)          // 8 lines: the text's 1, then 7 of code less its header and padding
        XCTAssertFalse(PostShape.isLong("```\nshort\n```"))
    }
}

/// The real thread view, against a test core (MB_POSTS_SERVER, MB_POSTS_TOKEN, MB_POSTS_THREADS:
/// thread ids, comma-separated; /tmp/mb-posts/seed.py makes them), light and dark, in an off-screen
/// window: code blocks scroll, which ImageRenderer doesn't draw (MB-28, MB-31). PNGs go to the log.
@MainActor
final class ThreadRenderTests: XCTestCase {
    func testRenderThreads() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let s = env["MB_POSTS_SERVER"], let url = URL(string: s), let token = env["MB_POSTS_TOKEN"],
              let threads = env["MB_POSTS_THREADS"]?.split(separator: ",").compactMap({ Int($0) })
        else { throw XCTSkip("set TEST_RUNNER_MB_POSTS_SERVER, _TOKEN and _THREADS") }
        let model = AppModel(api: API(baseURL: url, token: token))
        await model.refreshBoard()
        for thread in threads {
            for dark in [false, true] {
                let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 720, height: 1800),   // borderless: not cut to the screen
                                      styleMask: [.borderless], backing: .buffered, defer: false)
                window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                // the test host's own app may have taught the shared directory the real board's people
                Directory.shared.learn(members: model.members)
                window.contentView = NSHostingView(rootView: ThreadView(threadId: thread)
                    .environment(model).environment(Navigator())
                    .background(Color(nsColor: .windowBackgroundColor)))   // the window's, which the view's image leaves out
                window.setFrameOrigin(NSPoint(x: -6000, y: 0))
                window.orderFront(nil)
                try await Task.sleep(for: .seconds(4))          // (not RunLoop.run: the thread loads on the main actor)
                window.displayIfNeeded()
                let view = try XCTUnwrap(window.contentView)
                let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
                view.cacheDisplay(in: view.bounds, to: rep)
                logPNG("thread-\(thread)-\(dark ? "dark" : "light")", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
                window.orderOut(nil)
                window.contentView = nil
            }
        }
    }
}

/// A narrow main window folds the sidebar away so the thread keeps its room (MainWindow.swift).
final class SidebarFoldTests: XCTestCase {
    func testNarrowingFoldsWideningBringsItBack() {
        var fold = SidebarFold()
        XCTAssertNil(fold.resized(to: 1400, showing: true))
        XCTAssertNil(fold.resized(to: 1150, showing: true))
        XCTAssertEqual(fold.resized(to: 1000, showing: true), false)    // fold
        XCTAssertNil(fold.resized(to: 760, showing: false))             // stays folded
        XCTAssertNil(fold.resized(to: 1120, showing: false))            // not quite wide enough
        XCTAssertEqual(fold.resized(to: 1200, showing: false), true)    // back
    }

    func testOpensNarrowFolded() {
        var fold = SidebarFold()
        XCTAssertEqual(fold.resized(to: 800, showing: true), false)
    }

    /// The real split view in an off-screen window: wide, all three columns; narrowed, the
    /// sidebar folds and the thread keeps at least 400 pt. The fold without its animation: AppKit runs animations on
    /// the display, so with the display asleep (as it often is when the suite runs) an animated fold never lands.
    @MainActor func testTheThreadKeepsItsRoom() throws {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1300, height: 800),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.contentViewController = NSHostingController(rootView: BoardSplitView()
            .environment(AppModel()).environment(Navigator())
            .transaction { $0.animation = nil })
        func settle() {
            for _ in 0..<10 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)); window.layoutIfNeeded() }
        }
        func split(_ v: NSView) -> NSSplitView? { (v as? NSSplitView) ?? v.subviews.lazy.compactMap(split).first }
        func widths() -> [Int] {
            guard let s = split(window.contentView!) else { return [] }
            return s.arrangedSubviews.map { s.isSubviewCollapsed($0) || $0.isHidden ? 0 : Int($0.frame.width) }
        }
        window.setContentSize(NSSize(width: 1300, height: 800))   // the hosting controller sized it to fit first
        settle()
        print("columns at 1300:", widths())
        XCTAssertEqual(widths().filter { $0 > 0 }.count, 3)
        for width in [1000.0, 880, 760] {               // James's window was about 1000 wide
            window.setContentSize(NSSize(width: width, height: 800))
            settle()
            print("columns at \(Int(width)):", widths())
            XCTAssertGreaterThanOrEqual(widths().last ?? 0, 400, "at \(width) the thread keeps 400 pt")
        }
        XCTAssertEqual(widths().first, 0, "narrow: the sidebar has folded away")
        window.setContentSize(NSSize(width: 1300, height: 800))
        settle()
        print("columns back at 1300:", widths())
        XCTAssertEqual(widths().filter { $0 > 0 }.count, 3, "wide again: the sidebar is back")
    }

    /// The Roadmap is a panel (James, thread 2141 [16126]): it opens where a thread picked in the list goes, the window
    /// keeping its columns, and opening it again brings that panel forward.
    @MainActor func testTheRoadmapOpensInAPanel() {
        let nav = Navigator()
        while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
        nav.sidebar = .channel(3)
        nav.show(thread: 40)
        nav.panels.show(thread: 40)
        nav.open(.roadmap)
        XCTAssertEqual(nav.panels.focusedPanel?.content, .roadmap, "in the thread's place")
        XCTAssertEqual(nav.panels.count, 1)
        XCTAssertEqual(nav.sidebar, .channel(3), "the list beside it as it was")
        XCTAssertNil(nav.thread, "the thread it took the place of isn't the open one")
        nav.panels.open(.thread(41))
        nav.showRoadmap()
        XCTAssertEqual(nav.panels.focusedPanel?.content, .roadmap, "open already: that panel")
        XCTAssertEqual(nav.panels.count, 2)
    }

    /// Workflows is a panel (FLOW-6: "workflows should exist as a panel type", 21252 [21273]), as Pinned is: ⇧⌘E and its
    /// sidebar row open it beside the thread, the window keeping its columns, with the keys in its list; again brings that
    /// panel forward. The layout keeps it as an inbox pane's list, which an agent's open_pane(list="workflows") opens.
    @MainActor func testWorkflowsOpenInAPanelBesideTheThread() {
        let nav = Navigator()
        while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
        nav.sidebar = .channel(3)
        nav.show(thread: 40)
        nav.panels.show(thread: 40)
        nav.openList(.workflows)
        XCTAssertEqual(nav.panels.focusedPanel?.content, .list(.workflows), "a Workflows panel, in front")
        XCTAssertEqual(nav.panels.count, 2, "beside the thread")
        XCTAssertEqual(nav.panels.tree.leaves.first?.content, .thread(40), "the thread where it was")
        XCTAssertEqual(nav.sidebar, .channel(3), "the list beside it as it was")
        XCTAssertEqual(nav.panels.focusedPanel?.content?.label, "Workflows")
        XCTAssertEqual(nav.panels.focusedPanel?.content?.symbol, "arrow.triangle.branch")
        nav.panelListFocus = false
        nav.enterPanel()
        XCTAssertTrue(nav.panelListFocus, "the keys go to its list")
        nav.panelListFocus = false
        nav.openList(.inbox)
        XCTAssertEqual(nav.panels.count, 3)
        nav.openList(.workflows)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.shownList, .workflows)
        XCTAssertEqual(nav.panels.count, 3, "open already: that panel")
        XCTAssertEqual(PanelLayoutBridge.spec(.list(.workflows)).raw, ["kind": .string("inbox"), "list": .string("workflows")])
        let opened = PaneLayout.Spec(["kind": .string("inbox"), "list": .string("workflows"), "opened_by": .string("loupe")])
        XCTAssertEqual(PanelLayoutBridge.content(opened)?.shownList, .workflows, "an agent's, as it opened it")
        XCTAssertTrue(PanelList.allCases.contains(.workflows), "the panels' chooser offers it (PanelChooser lists every list)")
    }

    /// A workflow's link (MB-657; James, thread 22216 [22626]): the Workflows panel beside the thread, its editor asked
    /// for on the workflow, on its Log at a run; the Mac's post text draws the link as its pill.
    @MainActor func testWorkflowLinksOpenTheWorkflowsPanelOnIt() {
        WorkflowStates.shared.reset()
        defer { WorkflowStates.shared.reset() }
        let nav = Navigator()
        while nav.panels.count > 1, let other = nav.panels.tree.leaves.last { nav.panels.close(other.id) }
        nav.sidebar = .channel(3)
        nav.show(thread: 40)
        nav.panels.show(thread: 40)
        XCTAssertTrue(nav.handle(URL(string: "pointman://workflow/flow_12?run=flowrun_3")!))
        XCTAssertEqual(nav.panels.focusedPanel?.content, .list(.workflows), "a Workflows panel, in front")
        XCTAssertEqual(nav.panels.tree.leaves.first?.content, .thread(40), "the thread where it was")
        XCTAssertEqual(WorkflowStates.shared.asked?.workflow, "flow_12")
        XCTAssertEqual(WorkflowStates.shared.asked?.run, 3)
        XCTAssertTrue(nav.handle(URL(string: "pointman://workflow/canary")!))
        XCTAssertEqual(nav.panels.count, 2, "open already: that panel")
        XCTAssertEqual(WorkflowStates.shared.asked?.workflow, "canary")
        XCTAssertNil(WorkflowStates.shared.asked?.run)
        let attributed = MessageText.attributed("Canary flow_12 failed again")
        XCTAssertTrue(PillText.has(attributed), "drawn as a pill")
        XCTAssertEqual(WorkflowRefs.links(in: attributed).map(\.absoluteString), ["pointman://workflow/flow_12"])
    }

    /// MB-76 in the real window: the middle pane (Inbox) on the theme behind its list. Uses the
    /// paired board, so its render is for checking here, not for sharing.
    @MainActor func testRealPaneOnTheTheme() throws {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1300, height: 800),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        let nav = Navigator()
        nav.openList(.inbox)                    // the Inbox is a panel's list now, not a sidebar place
        window.contentViewController = NSHostingController(rootView: BoardSplitView()
            .environment(AppModel()).environment(nav).lookScheme())
        window.setContentSize(NSSize(width: 1300, height: 800))
        for _ in 0..<80 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)); window.layoutIfNeeded() }
        let view = try XCTUnwrap(window.contentView)
        let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        logPNG("real-pane", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    /// MB-178 in the real window: a thread on the theme's sky, beside the middle pane. Uses the
    /// paired board, so its render is for checking here, not for sharing.
    @MainActor func testRealThreadOnTheSky() throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 1300, height: 800),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        let nav = Navigator()
        nav.openList(.inbox)                    // the Inbox is a panel's list now, not a sidebar place
        nav.thread = 649
        window.contentViewController = NSHostingController(rootView: BoardSplitView()
            .environment(AppModel()).environment(nav).lookScheme())
        window.setContentSize(NSSize(width: 1300, height: 800))
        for _ in 0..<120 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)); window.layoutIfNeeded() }
        let view = try XCTUnwrap(window.contentView)
        let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        logPNG("real-thread", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    /// No thread open: the right-hand pane is the sky edge to edge, not a box of it behind
    /// "No thread selected" (1018 [2856]).
    @MainActor func testRealEmptyDetailOnTheSky() throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 1300, height: 800),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        let nav = Navigator()
        nav.sidebar = .today
        window.contentViewController = NSHostingController(rootView: BoardSplitView()
            .environment(AppModel()).environment(nav).lookScheme())
        window.setContentSize(NSSize(width: 1300, height: 800))
        for _ in 0..<120 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)); window.layoutIfNeeded() }
        let view = try XCTUnwrap(window.contentView)
        let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        logPNG("real-empty-detail", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    /// MB-58: Machines with the board's new agents under the machines (paired board: for a look).
    @MainActor func testRealMachinesWithNewAgents() throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 1300, height: 900),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        let nav = Navigator()
        nav.openList(.machines)
        window.contentViewController = NSHostingController(rootView: BoardSplitView()
            .environment(AppModel()).environment(nav).lookScheme())
        window.setContentSize(NSSize(width: 1300, height: 900))
        for _ in 0..<200 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)); window.layoutIfNeeded() }
        let view = try XCTUnwrap(window.contentView)
        let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        logPNG("real-machines", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    /// MB-178: the Roadmap's names column and axis on the pane's sky (nothing scrolls under them).
    @MainActor func testRealRoadmapOnTheSky() throws {
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 1300, height: 800),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        let nav = Navigator()
        nav.showRoadmap()                                         // a panel (2141 [16126])
        window.contentViewController = NSHostingController(rootView: BoardSplitView()
            .environment(AppModel()).environment(nav).lookScheme())
        window.setContentSize(NSSize(width: 1300, height: 800))
        for _ in 0..<160 { RunLoop.main.run(until: Date().addingTimeInterval(0.05)); window.layoutIfNeeded() }
        let view = try XCTUnwrap(window.contentView)
        let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        logPNG("real-roadmap", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
    }

    /// MB-76: a pane (a channel's threads) in each theme, flat, on its sky, and on its blurred scene,
    /// for James to pick from (base64 in the log). The theme comes in through the environment only,
    /// so the test app's settings (which may be James's) are left alone.
    @MainActor func testRenderPanes() throws {
        let themes = [("dawn", "dawn"), ("pulse", "pulse"), ("dusk", "dusk"), ("aurora", "aurora"), ("loft", "loft"),
                      ("hackerman", "hackerman"), ("latte", "catppuccin-latte"), ("mocha", "catppuccin-mocha")]
        for (name, id) in themes {
            let theme = try XCTUnwrap(ThemeRegistry.shared.theme(id), id)
            let accent = theme.hues.accent
            TypeLook.shared.use(theme.font)                       // its type in every style (Type.swift), as lookPalette sets it
            defer { TypeLook.shared.use(nil) }
            for style in PaneStyle.allCases {
                let rows = VStack(alignment: .leading, spacing: 0) {
                    Text(name == "hackerman" ? "board-eng" : "UI/UX").font(.title3.weight(.bold)).padding(.horizontal, 14).padding(.vertical, 10)
                    ForEach(Array(PaneSamples.threads.enumerated()), id: \.offset) { i, t in
                        HStack(alignment: .top, spacing: 8) {
                            Circle().fill(i < 2 ? accent : .clear).frame(width: 8, height: 8).padding(.top, 5)
                            VStack(alignment: .leading, spacing: 2) {
                                HStack { Text(t.0).font(.body.weight(i < 2 ? .semibold : .regular)); Spacer(); Text(t.2).font(.caption).foregroundStyle(.secondary) }
                                Text(t.1).font(.callout).foregroundStyle(.secondary).lineLimit(2)
                            }
                        }
                        .padding(.horizontal, 12).padding(.vertical, 8)
                        if i < PaneSamples.threads.count - 1 { Divider().padding(.leading, 28) }
                    }
                    Spacer(minLength: 0)
                }
                let view = rows
                    .frame(width: 360, height: 520, alignment: .top)
                    .background(style == .flat ? Color(nsColor: .controlBackgroundColor) : .clear)
                    .background { PaneBackdrop(style: style) }
                    .environment(\.look, Look(id)).environment(\.colorScheme, theme.scheme)
                    .fontDesign(theme.font)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2
                let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
                logPNG("pane-\(name)-\(style.rawValue)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
            }
        }
    }

    func testWhatYouChoseStays() {
        var fold = SidebarFold()
        XCTAssertNil(fold.resized(to: 1300, showing: false))            // you hid it: never comes back on its own
        XCTAssertNil(fold.resized(to: 800, showing: false))
        XCTAssertNil(fold.resized(to: 1300, showing: false))
        XCTAssertEqual(fold.resized(to: 800, showing: true), false)     // shown again, then narrowed: folds
        fold.folded = false                                             // you opened it while narrow
        XCTAssertNil(fold.resized(to: 820, showing: true))              // so it stays
    }
}

/// Themes you unlock (Looks.swift): earned by core's counts, kept once earned, or all open when an
/// owner unlocks them for you (unlock_all), which isn't kept.
final class ThemeUnlockTests: XCTestCase {
    func testEarnedKeptOrUnlockedForYou() throws {
        let themes = ThemeRegistry.shared
        let pulse = try XCTUnwrap(themes.theme("pulse")), dusk = try XCTUnwrap(themes.theme("dusk"))
        let loft = try XCTUnwrap(themes.theme("loft")), aurora = try XCTUnwrap(themes.theme("aurora"))
        let early = ThemeProgress(daysOnBoard: 3, daysInARow: 2, decisionsAnswered: 10)
        XCTAssertTrue(pulse.open(early, earned: []))                          // free
        XCTAssertFalse(dusk.open(early, earned: []))
        XCTAssertTrue(dusk.open(early, earned: ["dusk"]))                     // earned before: stays
        XCTAssertTrue(loft.open(ThemeProgress(decisionsAnswered: 50), earned: []))
        var unlocked = early
        unlocked.unlockAll = true
        for theme in themes.builtIns { XCTAssertTrue(theme.open(unlocked, earned: []), theme.id) }
        XCTAssertFalse(aurora.reached(unlocked), "unlocked for you isn't earned, so it isn't kept")
    }
}

/// ⌘K: what matches what's typed, best first (Jump, in JumpSheet.swift).
final class JumpTests: XCTestCase {
    private func member(_ id: Int, _ handle: String, _ name: String, kind: String = "agent") -> Member {
        Member(id: id, handle: handle, name: name, kind: kind, description: nil, lastSeen: nil, wake: nil)
    }

    private func channel(_ id: Int, _ name: String, unread: Int = 0, at: Double = 0, dm: [Member]? = nil) -> Channel {
        Channel(id: id, name: dm == nil ? name : nil, kind: dm == nil ? "channel" : "dm", topic: nil, projectSlug: nil,
                createdAt: at, lastMessageAt: at, unread: unread, lastRead: 0, mentions: 0, members: dm,
                title: dm == nil ? "#\(name)" : name, lastMessage: nil)
    }

    func testScoresPreferTheStartThenAWord() {
        XCTAssertEqual(Jump.score("board-eng", "board"), 3)
        XCTAssertEqual(Jump.score("UI/UX review", "ux"), 2)
        XCTAssertEqual(Jump.score("shipwright", "wright"), 1)
        XCTAssertNil(Jump.score("scene", "board"))
    }

    func testNothingTypedListsInboxThenChannelsWithNews() {
        let items = Jump.local("", channels: [channel(1, "general", at: 5), channel(2, "board-eng", unread: 3, at: 1)],
                               members: [], me: 9)
        XCTAssertEqual(items.map(\.title), ["Inbox", "board-eng", "general"])
    }

    func testThreadNumbersChannelsPeopleAndActions() {
        let james = member(9, "james", "James", kind: "human")
        let ship = member(3, "shipwright", "Shipwright"), board = member(4, "boardsmith", "Boardsmith")
        let channels = [channel(1, "board-eng"), channel(2, "Boardsmith", dm: [james, board])]
        XCTAssertEqual(Jump.local("#217", channels: channels, members: [], me: 9).first?.target,
                       .thread(217, channel: nil, focus: nil))
        let board_ = Jump.local("board", channels: channels, members: [james, ship, board], me: 9)
        // the channel and the DM with boardsmith first (not its profile too), then "Search the Board"
        XCTAssertEqual(board_.map(\.target), [.channel(1), .channel(2), .action(.search)])
        XCTAssertEqual(Jump.local("ship", channels: channels, members: [james, ship, board], me: 9).first?.target,
                       .profile("shipwright"))
        XCTAssertEqual(Jump.local("new thr", channels: channels, members: [], me: 9).first?.target, .action(.newThread))
    }

    /// The switcher with nothing typed, and the key map (the PNG paths are printed).
    @MainActor func testRenderJumpAndKeys() throws {
        let model = AppModel()
        let james = member(9, "james", "James", kind: "human")
        model.me = james
        model.channels = [channel(1, "general", at: 5), channel(2, "board-eng", unread: 3, at: 4),
                          channel(3, "scene", at: 3), channel(4, "Boardsmith", at: 2, dm: [james, member(4, "boardsmith", "Boardsmith")])]
        let items = Jump.local("bo", channels: model.channels, members: [member(4, "boardsmith", "Boardsmith")], me: 9)
            + [JumpItem(id: "t", title: "UI/UX", detail: "#board-eng · thread 649", icon: "text.bubble",
                        target: .thread(649, channel: 2, focus: nil))]
        let rows = VStack(spacing: 2) {
            ForEach(Array(items.enumerated()), id: \.element.id) { i, item in JumpRow(item: item, on: i == 0) }
        }.padding(6).frame(width: 620)
        let views: [(String, AnyView)] = [("jump", AnyView(rows)), ("keys", AnyView(KeyMapSheet()))]
        for (name, view) in views {
            let content = view.environment(model).environment(Navigator()).background(Color.white)
                .environment(\.colorScheme, .light)
            let renderer = ImageRenderer(content: content)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(name).png")
            try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
            print("render:", url.path)
        }
    }
}

/// The working row against the agent's own estimate (Estimate, RunPace: shared with iOS).
final class EstimateTests: XCTestCase {
    func testEstimatesInAgentsWords() {
        XCTAssertEqual(Estimate.minutes(in: "On it: the hand cursor on everything clickable. About 40 min."), 40)
        XCTAssertEqual(Estimate.minutes(in: "About 25 minutes, then I'll relaunch the app."), 25)
        XCTAssertEqual(Estimate.minutes(in: "I'll post here when it's deployed (~1 h)."), 60)
        XCTAssertEqual(Estimate.minutes(in: "about an hour"), 60)
        XCTAssertEqual(Estimate.minutes(in: "Around 20–30 min, Mac first"), 30)
        XCTAssertNil(Estimate.minutes(in: "boardsmith couldn't finish this: stopped after 30 minutes"))
        XCTAssertNil(Estimate.minutes(in: "a stalled part retries after about 30 s"))
    }

    private func run(started: Double, handle: String = "shipwright") -> AgentRun {
        AgentRun(id: 1, handle: handle, name: "Shipwright", channelId: 1, threadId: 1, triggerMessageId: nil,
                 status: "running", sessionId: nil, startedAt: started, finishedAt: nil, costUsd: nil, error: nil,
                 summary: nil, activity: nil, steps: nil)
    }

    private func post(_ body: String, by handle: String, at: Double) -> Message {
        Message(id: Int(at), channelId: 1, threadId: 1,
                author: Member(id: 3, handle: handle, name: handle, kind: "agent", description: nil, lastSeen: nil, wake: nil),
                body: body, kind: "message", meta: [:], createdAt: at, editedAt: nil, deleted: false, replyCount: 0,
                lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
    }

    func testTheRunsOwnLatestEstimateCounts() {
        let r = run(started: 1000)
        let posts = [post("About 90 min", by: "shipwright", at: 500),          // an earlier run
                     post("About 15 min", by: "boardsmith", at: 1010),         // someone else
                     post("On it. About 40 min.", by: "shipwright", at: 1030)]
        XCTAssertEqual(Estimate.end(of: r, posts: posts), 1030 + 40 * 60)
        let pace = RunPace(run: r, end: Estimate.end(of: r, posts: posts), now: 1000 + 14 * 60)
        XCTAssertEqual(pace?.label, "14 of ~41 min")
        XCTAssertEqual(pace?.late, false)
        XCTAssertEqual(RunPace(run: r, end: 1000 + 40 * 60, now: 1000 + 70 * 60)?.label, "70 of ~40 min, running long")
        XCTAssertNil(RunPace(run: r, end: nil))
    }

    /// On time and running long (the PNG path is printed).
    @MainActor func testRenderWorkingRows() throws {
        let model = AppModel()
        let now = Date().timeIntervalSince1970
        let view = VStack(spacing: 6) {
            WorkingRow(run: run(started: now - 14 * 60), end: now + 26 * 60) {}
            WorkingRow(run: run(started: now - 70 * 60, handle: "boardsmith"), end: now - 30 * 60) {}
        }
        .padding(.vertical, 8).frame(width: 560).environment(model).background(Color.white).environment(\.colorScheme, .light)
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2
        let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("working-rows.png")
        try png.write(to: url)
        print("render:", url.path)
        // also in the log: the container is the test host's, and reading it from outside can prompt
        print("render-png-base64 working-rows:", png.base64EncodedString())
    }
}

/// Decisions as buttons (DecisionCard, shared with iOS): what the board sends, and how it looks.
final class DecisionTests: XCTestCase {
    private func message(_ decision: [String: Any]?) throws -> Message {
        var json: [String: Any] = ["id": 1200, "channel_id": 3, "thread_id": 1115,
                                   "author": ["id": 4, "handle": "boardsmith", "name": "Boardsmith", "kind": "agent"],
                                   "body": "Which image generator for avatars? @james", "kind": "message", "meta": [:],
                                   "created_at": 1_790_000_000, "deleted": false, "reply_count": 0, "attachments": [],
                                   "attachment_count": 0, "reactions": [], "mentions": ["james"]]
        json["decision"] = decision ?? NSNull()
        return try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private let open: [String: Any] = ["options": ["FLUX on this Mac", "OpenAI gpt-image-1", "Gemini image"], "pick": 1,
                                       "for": [9], "asker": "boardsmith", "status": "open"]

    func testDecodesOpenAndAnsweredDecisions() throws {
        XCTAssertNil(try message(nil).decision)
        let d = try XCTUnwrap(try message(open).decision)
        XCTAssertEqual(d.options.count, 3)
        XCTAssertEqual(d.pick, 1)
        XCTAssertEqual(d.for, [9])
        XCTAssertTrue(d.isOpen)
        var answered = open
        answered["status"] = "answered"
        answered["answer"] = ["member_id": 9, "handle": "james", "choice": 1, "text": "FLUX on this Mac",
                              "at": 1_790_000_100, "message_id": 1201]
        let a = try XCTUnwrap(try message(answered).decision?.answer)
        XCTAssertEqual(a.choice, 1)
        XCTAssertEqual(a.messageId, 1201)
    }

    func testABadDecisionDoesntBreakThePost() throws {
        var json: [String: Any] = ["id": 1, "channel_id": 3, "body": "hi", "kind": "message", "meta": [:],
                                   "created_at": 1, "deleted": false, "reply_count": 0, "attachments": [],
                                   "attachment_count": 0, "reactions": [], "mentions": []]
        json["decision"] = "not an object"
        let m = try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(m.decision?.options, [])
    }

    func testNeedsYouDecodes() throws {
        let m = try message(open)
        let json: [String: Any] = ["items": [["kind": "decision",
                                              "message": try JSONSerialization.jsonObject(with: API.encoder.encode(m)),
                                              "thread": ["id": 1115, "title": "Decision examples"],
                                              "channel": ["id": 3, "name": "board-eng", "kind": "channel"]]]]
        let page = try API.decoder.decode(NeedsYouPage.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(page.items.first?.isDecision, true)
        XCTAssertEqual(page.items.first?.thread.title, "Decision examples")
        XCTAssertEqual(page.items.first?.message.decision?.pick, 1)
    }

    /// Yours to answer, someone else's, and answered (the PNG goes to the log as base64 too).
    @MainActor func testRenderDecisionCards() throws {
        let model = AppModel()
        model.me = Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        model.members = [model.me!]
        var others = open
        others["for"] = [7]
        var answered = open
        answered["status"] = "answered"
        answered["answer"] = ["member_id": 9, "handle": "james", "choice": 1, "text": "FLUX on this Mac",
                              "at": 1_790_000_100, "message_id": 1201]
        let cards = try [open, others, answered].map { try message($0) }
        for scheme in [ColorScheme.light, .dark] {     // on Day's and Night's skies (brand v2), for render-from-log.py
            let view = VStack(alignment: .leading, spacing: 12) {
                ForEach(cards, id: \.decision) { m in DecisionCard(message: m, decision: m.decision!) }
            }
            .padding(16).frame(width: 560).environment(model)
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("decision-cards-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
    }
}

/// One look per state (Tokens.swift, shared with iOS).
final class TokenTests: XCTestCase {
    func testOneBadgeForNewAndOneForYou() {
        XCTAssertNil(CountBadge(unread: 0, mentions: 0))
        XCTAssertEqual(CountBadge(unread: 3, mentions: 0, suffix: " new")?.text, "3 new")
        XCTAssertEqual(CountBadge(unread: 3, mentions: 0)?.tone, Tone.new)
        XCTAssertEqual(CountBadge(unread: 3, mentions: 2)?.text, "@2")          // mentions of you win
        XCTAssertEqual(CountBadge(unread: 3, mentions: 2)?.tone, Tone.needsYou)
    }

    /// Thread rows with something new, mentioning you, and read; then the status cards (base64 in the log).
    @MainActor func testRenderStates() throws {
        let model = AppModel()
        model.me = Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        func thread(_ id: Int, _ title: String, unread: Int, mentions: Int) throws -> ForumThread {
            let json: [String: Any] = ["id": id, "channel_id": 3, "title": title, "created_at": 1, "kind": "message",
                                       "last_post_at": Date().timeIntervalSince1970 - Double(id * 60), "reply_count": 12,
                                       "unread": unread, "mentions": mentions, "preview": "",
                                       "last_post": ["author": "shipwright", "author_name": "Shipwright",
                                                     "body": "On it: the hand cursor on everything clickable.",
                                                     "created_at": 1],
                                       "attachments": [], "attachment_count": 0]
            return try API.decoder.decode(ForumThread.self, from: JSONSerialization.data(withJSONObject: json))
        }
        let rows = try [thread(649, "UI/UX", unread: 3, mentions: 0), thread(868, "Architecture PRD", unread: 5, mentions: 2),
                        thread(221, "Agents spawning agents", unread: 0, mentions: 0)]
        let view = VStack(alignment: .leading, spacing: 10) {
            ForEach(rows) { ThreadRow(thread: $0) }
            HStack(spacing: 10) {
                Text("✅ Done").padding(8).statusCard(Tone.done)
                Text("Your call").padding(8).statusCard(Tone.warm)
                Text("Shipwright is working…").padding(8).statusCard(Tone.working)
                Text("Answered").padding(8).statusCard(Tone.warm, quiet: true)
            }
        }
        .padding(16).frame(width: 560).environment(model).background(Color.white).environment(\.colorScheme, .light)
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2
        let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        print("render-png-base64 states:", png.base64EncodedString())
    }
}

/// Machines: what's wrong, most serious first, and the badge (MachineHealth, shared with iOS).
final class MachineHealthTests: XCTestCase {
    private let now = 1_790_000_000.0

    private func status(online: Bool, disk: Double, failed: Int) throws -> ServerStatus {
        let json: [String: Any] = [
            "server": ["version": "0.9", "storage": "s3", "time": now],
            "counts": ["assets": 1, "versions": 1, "open_notes": 0, "open_requests": 0, "stored_bytes": 0],
            "agents": [["name": "mac", "last_seen": now - 7200, "online": online,
                        "info": ["hostname": "M4 Max", "disk_free_gb": disk,
                                 "queue": ["failed": failed],
                                 "failures": failed > 0 ? [["path": "/a/b/render.mp4", "error": "ffmpeg exited 1"]] : []]]]]
        return try API.decoder.decode(ServerStatus.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func run(_ id: Int, _ status: String, finished: Double) -> AgentRun {
        AgentRun(id: id, handle: "boardsmith", name: "Boardsmith", channelId: 1, threadId: 649, triggerMessageId: nil,
                 status: status, sessionId: nil, startedAt: finished - 600, finishedAt: finished, costUsd: nil,
                 error: status == "failed" ? "stopped after 30 minutes" : nil, summary: nil, activity: nil, steps: nil)
    }

    func testAllGood() throws {
        let p = MachineHealth.problems(status: try status(online: true, disk: 400, failed: 0),
                                       runs: [run(1, "done", finished: now - 60)], keys: [], now: now)
        XCTAssertTrue(p.isEmpty)
    }

    func testProblemsMostSeriousFirst() throws {
        let key = MachineKey(machine: "linux", status: "pending", fingerprint: "ab:cd", approvedFingerprint: nil,
                             sentAt: now, approvedAt: nil, approvedBy: nil)
        let p = MachineHealth.problems(status: try status(online: false, disk: 12, failed: 2),
                                       runs: [run(1, "failed", finished: now - 600), run(2, "failed", finished: now - 3 * 86400)],
                                       keys: [key], now: now)
        XCTAssertEqual(p.map(\.kind), [.offline, .failedRuns, .failedFiles, .lowDisk, .keys])
        XCTAssertEqual(p[0].title, "M4 Max is offline")
        XCTAssertEqual(p[1].title, "Boardsmith's run failed")          // the one from 3 days ago is too old
        XCTAssertEqual(p[1].route, .thread(649, focus: nil))
        XCTAssertEqual(p[2].title, "2 files didn't publish on M4 Max")
        XCTAssertEqual(p[3].title, "M4 Max has 12 GB free")
        // the badge: everything wrong now, and failed runs only if they're new since you looked
        XCTAssertEqual(MachineHealth.badge(p, seenAt: now - 3600), 5)
        XCTAssertEqual(MachineHealth.badge(p, seenAt: now), 4)
    }

    /// Problems and machines (base64 in the log).
    @MainActor func testRenderMachines() throws {
        let s = try status(online: false, disk: 12, failed: 2)
        let p = MachineHealth.problems(status: s, runs: [run(1, "failed", finished: now - 600)], keys: [], now: now)
        let good = try status(online: true, disk: 400, failed: 0)
        let view = VStack(alignment: .leading, spacing: 10) {
            Text("Needs attention").font(.headline)
            ForEach(p) { MachineProblemRow(problem: $0) }
            Divider()
            AllGoodRow(machines: 2)
            Divider()
            Text("Machines").font(.headline)
            MachineRow(agent: s.agents[0])
            MachineRow(agent: good.agents[0])
        }
        .padding(16).frame(width: 520).background(Color.white).environment(\.colorScheme, .light)
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2
        let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        logPNG("machines", png)
    }
}

/// Slack's keyboard for posts (PostKeys.swift): moving, links, replies.
final class PostKeysTests: XCTestCase {
    func testMovingStopsAtTheEnds() {
        let ids = [10, 11, 12]
        XCTAssertEqual(PostKeys.step(ids, from: nil, by: -1), 12)      // nothing yet: the newest
        XCTAssertEqual(PostKeys.step(ids, from: 12, by: -1), 11)
        XCTAssertEqual(PostKeys.step(ids, from: 10, by: -1), 10)
        XCTAssertEqual(PostKeys.step(ids, from: 12, by: 1), 12)
        XCTAssertEqual(PostKeys.step(ids, from: 99, by: 1), 12)       // it was deleted: the newest
        XCTAssertNil(PostKeys.step([], from: nil, by: 1))
    }

    private func post(_ id: Int, by handle: String, authorId: Int) throws -> Message {
        let json: [String: Any] = ["id": id, "channel_id": 3, "thread_id": 649,
                                   "author": ["id": authorId, "handle": handle, "name": handle, "kind": "agent"],
                                   "body": "hi", "kind": "message", "meta": [:], "created_at": 1, "deleted": false,
                                   "reply_count": 0, "attachments": [], "attachment_count": 0, "reactions": [], "mentions": []]
        return try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
    }

    @MainActor func testAPostsLinkOpensItsThreadAtIt() throws {
        let m = try post(1170, by: "loupe", authorId: 5)
        XCTAssertEqual(PostActions.link(m), "pointman://thread/649?post=1170")
        XCTAssertEqual(AppModel.route(for: URL(string: PostActions.link(m))!), .thread(649, focus: 1170))
        XCTAssertEqual(AppModel.route(for: URL(string: "messageboard://thread/649")!), .thread(649, focus: nil))
        XCTAssertEqual(AppModel.route(for: URL(string: "messageboard://message/1170")!), .thread(1170, focus: 1170))
    }

    /// A selected post waiting for a reaction's number, between two others; and the key map.
    @MainActor func testRenderSelectedPost() throws {
        let model = AppModel()
        model.me = Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        let posts = try [post(1, by: "shipwright", authorId: 3), post(2, by: "boardsmith", authorId: 4),
                         post(3, by: "shipwright", authorId: 3)]
        let view = VStack(alignment: .leading, spacing: 0) {
            MessageRow(message: posts[0])
            MessageRow(message: posts[1], selected: true)
                .overlay(alignment: .bottomTrailing) { ReactKeysHint().padding(.trailing, 16) }
            MessageRow(message: posts[2])
        }
        .padding(.vertical, 8).frame(width: 620).environment(model).background(Color.white).environment(\.colorScheme, .light)
        for (name, content) in [("selected-post", AnyView(view)),
                                ("key-map", AnyView(KeyMapSheet().background(Color.white).environment(\.colorScheme, .light)))] {
            let renderer = ImageRenderer(content: content)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG(name, try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
    }
}

/// h/l through a selected post's items (MB-682; James, thread 5179 [23634]: "starting with poster profile icon (enter to
/// open), any links/tasks, then mentions or other pills in the text itself"): its face, its chips, its files, then what its
/// words name, each once; round from the last to the first; what VoiceOver says; the ringed link marked alone; and renders.
final class PostItemsTests: XCTestCase {
    private let body = "@james its numbers are in: PFE-13 for @loupe, see [the notes](https://example.com/notes) and ask @shipwright"

    private func post(_ extra: [String: Any] = [:]) throws -> Message {
        var json: [String: Any] = ["id": 1603, "channel_id": 3, "thread_id": 160,
                                   "author": ["id": 6, "handle": "loupe", "name": "Loupe", "kind": "agent"],
                                   "body": body, "kind": "message", "meta": [:], "created_at": 1, "deleted": false, "reply_count": 0,
                                   "attachments": [], "attachment_count": 0, "reactions": [], "mentions": [],
                                   "items": [["id": "task_12", "ref": "PFE-12", "title": "Ship the relay", "state": "In progress", "category": "active"],
                                             ["id": "task_13", "ref": "PFE-13", "title": "Relay numbers", "state": "Done", "category": "done"]],
                                   "links": ["https://example.org/docs/setup"]]
        json.merge(extra) { _, new in new }
        return try API.decoder.decode(Message.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func file(_ id: Int) -> [String: Any] {
        ["asset": ["id": id, "path": "renders/shot-\(id).png", "title": "shot-\(id).png", "kind": "image", "project": ["slug": "p", "name": "P"],
                   "created_at": 1, "updated_at": 1, "version_count": 1, "open_notes": 0]]
    }

    /// its words as a row links them, the people and the project known. The Directory is shared by every test after this
    /// one, and V1Models.member takes its copy of a handle: so James and Loupe as the typed fixtures have them (Typed.james
    /// is 1, a person). James as 20 made ThreadArchiveTests' "Archived by you" read "Archived by James" (nov04-i, 34705 [36519]).
    @MainActor private func words(_ m: Message) -> [AttributedString] {
        Directory.shared.learn(members: [
            Member(id: 1, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil),
            Member(id: 2, handle: "loupe", name: "Loupe", kind: "agent", description: nil, lastSeen: nil, wake: nil),
            Member(id: 30, handle: "shipwright", name: "Shipwright", kind: "agent", description: nil, lastSeen: nil, wake: nil),
        ])
        return [MessageText.attributed(m.body, tasks: ["PFE"])]
    }

    @MainActor func testItsFaceThenChipsThenWhatItsWordsNameEachOnce() throws {
        let m = try post()
        let items = PostItems.of(m, threadTask: nil, words: words(m))
        XCTAssertEqual(items.map(\.id), ["author", "task task_12", "task task_13", "link https://example.org/docs/setup",
                                         "words pointman://member/james", "words https://example.com/notes",
                                         "words pointman://member/shipwright"])       // PFE-13 has its chip, @loupe their face
        XCTAssertEqual(items.map(\.label), ["Loupe's profile", "Task PFE-12, In progress: Ship the relay", "Task PFE-13, Done: Relay numbers",
                                            "Link: example.org/docs/setup", "@james", "the notes", "@shipwright"])
        XCTAssertEqual(items[0].url, Ref.member("loupe"))
        XCTAssertEqual(items[1].url, Ref.item("PFE-12"))
        XCTAssertEqual(items.map(\.kind), [.author, .chip, .chip, .chip, .words, .words, .words])

        // a reply about its thread's task leaves that chip off, so it isn't ringed either; nor is anything on a deleted post
        XCTAssertEqual(PostItems.of(m, threadTask: "task_12", words: words(m)).map(\.id).filter { $0.hasPrefix("task") }, ["task task_13"])
        XCTAssertEqual(PostItems.of(try post(["deleted": true]), threadTask: nil, words: words(m)), [])
    }

    /// Under the post before it by the same person its row draws no face: the ring starts at its chips, and @ its author in
    /// its words is ringed then.
    @MainActor func testNoFaceWhereTheRowDrawsNone() throws {
        let m = try post()
        let items = PostItems.of(m, threadTask: nil, face: false, words: words(m))
        XCTAssertEqual(items.first?.id, "task task_12")
        XCTAssertTrue(items.contains { $0.id == "words pointman://member/loupe" })
        XCTAssertFalse(items.contains { $0.kind == .author })
    }

    /// Its files as the row draws them: one each, at most eight, the eighth "+n" opening them all.
    @MainActor func testItsFilesAsDrawn() throws {
        let one = try post(["attachments": [file(700)], "attachment_count": 1, "items": [], "links": []])
        let single = PostItems.of(one, threadTask: nil, words: [])
        XCTAssertEqual(single.map(\.id), ["author", "file 700"])
        XCTAssertEqual(single[1].route, .asset(700, thread: 160))
        XCTAssertEqual(single[1].label, "File: shot-700.png")

        let many = try post(["attachments": (700..<710).map(file), "attachment_count": 10, "items": [], "links": []])
        let files = PostItems.of(many, threadTask: nil, words: []).filter { $0.kind == .file }
        XCTAssertEqual(files.count, 8)
        XCTAssertEqual(files[6].route, .asset(706, thread: 160))
        XCTAssertEqual(files[7].route, .message(1603))
        XCTAssertEqual(files[7].label, "3 more files")
    }

    /// A UTC time in its words is a link as the row draws it (MB-690), so h/l ring it too: its words are read with the
    /// post's time, as PostBody gives the row (cairn, PR 85).
    @MainActor func testItsUTCTimesAreRingedAsTheRowLinksThem() throws {
        let m = try post(["body": "the apps release ships at 03:51 UTC, then the checks", "items": [], "links": []])
        let items = PostItems.of(m, threadTask: nil, words: PostItems.words(of: m, model: nil))
        XCTAssertTrue(items.contains { $0.kind == .words && $0.url?.scheme == "pointman" && $0.url?.host() == "time" },
                      "\(items.map(\.id))")
    }

    @MainActor func testLAndHGoRoundAndSayWhereTheyAre() throws {
        let m = try post()
        let items = PostItems.of(m, threadTask: nil, words: words(m))
        XCTAssertEqual(PostItems.step(items, from: nil, by: 1)?.id, "author")             // l from the post: its face
        XCTAssertEqual(PostItems.step(items, from: nil, by: -1)?.id, items.last?.id)      // h from the post: its last
        XCTAssertEqual(PostItems.step(items, from: "author", by: 1)?.id, "task task_12")
        XCTAssertEqual(PostItems.step(items, from: items.last?.id, by: 1)?.id, "author")  // round
        XCTAssertEqual(PostItems.step(items, from: "author", by: -1)?.id, items.last?.id)
        XCTAssertEqual(PostItems.step(items, from: "gone", by: 1)?.id, "author")          // edited away: from the start
        XCTAssertNil(PostItems.step([], from: nil, by: 1))
        XCTAssertEqual(PostItems.said(items[1], in: items), "Task PFE-12, In progress: Ship the relay, 2 of 7")
    }

    /// The ringed link alone is marked, in plain text and as a pill (its icon, label and end): its runs are some of the
    /// links' runs (a link can be laid out as several), never another link's.
    @MainActor func testOnlyTheRingedLinkIsMarked() {
        final class Found { var ringed: [CGRect] = []; var links: [CGRect] = [] }
        struct Recorder: TextRenderer {
            let found: Found
            func draw(layout: Text.Layout, in ctx: inout GraphicsContext) {
                for line in layout {
                    for run in line where run.typographicBounds.rect.width > 0.5 {
                        if run[LinkRun.self] != nil || run[PillText.Pill.self] != nil { found.links.append(run.typographicBounds.rect) }
                        if run[ItemRing.self] != nil { found.ringed.append(run.typographicBounds.rect) }
                        ctx.draw(run)
                    }
                }
            }
        }
        func runs(_ text: Text) -> Found {
            let found = Found()
            _ = ImageRenderer(content: text.textRenderer(Recorder(found: found)).frame(width: 420)).nsImage
            return found
        }
        /// the ringed runs: some, all of them a link's, and fewer than every link's
        func onlySome(_ f: Found) -> Bool { !f.ringed.isEmpty && f.ringed.allSatisfy(f.links.contains) && f.ringed.count < f.links.count }
        let notes = URL(string: "https://example.com/notes")!
        let plain = MessageText.attributed("see [the notes](https://example.com/notes) and [more](https://example.com/more)")
        let ringedNotes = runs(LinkText.text(plain, ring: notes))
        XCTAssertTrue(onlySome(ringedNotes), "ringed \(ringedNotes.ringed), links \(ringedNotes.links)")
        XCTAssertLessThan(ringedNotes.ringed.map(\.maxX).max() ?? .infinity, ringedNotes.links.map(\.maxX).max() ?? 0)   // not "more"
        XCTAssertTrue(runs(LinkText.text(plain)).ringed.isEmpty)
        XCTAssertTrue(runs(LinkText.text(plain, ring: URL(string: "https://example.com/gone")!)).ringed.isEmpty)
        let pills = MessageText.attributed("fixed in https://github.com/jamescalam/message-board/commit/6ec5d8d, see [notes](https://example.com/notes)")
        let commit = pills.runs[\.link].compactMap { url, _ in url }.first { $0.host() == "github.com" }!
        let ringedPill = runs(PillText.text(pills, ring: commit)), ringedLink = runs(PillText.text(pills, ring: notes))
        XCTAssertTrue(onlySome(ringedPill) && ringedPill.ringed.count >= 3, "\(ringedPill.ringed)")   // the pill's icon, label and end
        XCTAssertTrue(onlySome(ringedLink) && ringedLink.ringed.count <= ringedLink.links.count - 3, "\(ringedLink.ringed)")
        XCTAssertGreaterThan(ringedLink.ringed.map(\.minX).min() ?? 0, ringedPill.ringed.map(\.maxX).max() ?? .infinity)   // after the pill
        XCTAssertTrue(runs(PillText.text(pills)).ringed.isEmpty)
    }

    /// The ring on its face, a chip, a file and a link in its words, by day and night: post-ring-*-day/-night.png.
    @MainActor func testRenderTheRing() throws {
        let model = AppModel()
        model.me = Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        let m = try post(["attachments": [file(700), file(701)], "attachment_count": 2])
        _ = words(m)
        for (name, ring) in [("face", "author"), ("chip", "task task_13"), ("file", "file 701"), ("words", "words https://example.com/notes")] {
            for (look, scheme) in [("day", ColorScheme.light), ("night", .dark)] {
                let view = MessageRow(message: m, selected: true, ring: ring)
                    .padding(.vertical, 8).frame(width: 620).environment(model)
                    .background(scheme == .dark ? Color.black : Color.white).environment(\.colorScheme, scheme)
                let renderer = ImageRenderer(content: view)
                renderer.scale = 2
                let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
                logPNG("post-ring-\(name)-\(look)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
            }
        }
    }
}

/// Tap-to-content on the Mac against a board (MB_PERF_SERVER, MB_PERF_TOKEN, MB_PERF_THREAD,
/// MB_PERF_CHANNEL): each screen is put in a window twice, and the app logs "PERF …" (Perf.swift)
/// when its content is on screen. Also times the per-post text work that scrolling pays for.
@MainActor
final class PerfTests: XCTestCase {
    private func board() throws -> (AppModel, Navigator, Int, Int) {
        let env = ProcessInfo.processInfo.environment
        guard let s = env["MB_PERF_SERVER"], let url = URL(string: s), let token = env["MB_PERF_TOKEN"],
              let thread = env["MB_PERF_THREAD"].flatMap(Int.init), let channel = env["MB_PERF_CHANNEL"].flatMap(Int.init)
        else { throw XCTSkip("set TEST_RUNNER_MB_PERF_SERVER, _TOKEN, _THREAD and _CHANNEL") }
        return (AppModel(api: API(baseURL: url, token: token)), Navigator(), thread, channel)
    }

    private func show<V: View>(_ view: V, for seconds: Double) {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 760, height: 900), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: view)
        window.center()
        window.makeKeyAndOrderFront(nil)
        RunLoop.main.run(until: Date().addingTimeInterval(seconds))
        window.orderOut(nil)
        window.contentView = nil
    }

    func testScreens() async throws {
        let (model, nav, thread, channel) = try board()
        await model.refreshBoard()
        for _ in 0..<2 {
            show(ThreadListView(channelId: channel).environment(model).environment(nav), for: 2)
            show(ThreadView(threadId: thread).environment(model).environment(nav), for: 3)
            show(InboxListView().environment(model).environment(nav), for: 2)
            show(NeedsYouListView().environment(model).environment(nav), for: 2)
        }
    }

    /// What drawing each post costs in text work (markdown, links, pills, mentions), for a thread.
    func testPostTextCost() async throws {
        let (model, _, thread, _) = try board()
        let detail = try await model.api!.threadScreen(thread).detail
        let start = Date()
        for m in detail.posts { _ = MessageText.attributed(m.body, me: "james") }
        let ms = Date().timeIntervalSince(start) * 1000
        print(String(format: "PERF-TEXT %d posts: %.1f ms, %.2f ms a post", detail.posts.count, ms, ms / Double(detail.posts.count)))
    }
}

/// The apps' timings as they go to core for the latency bench (Timings; MB-199), and a 150-post
/// thread drawn on its own, with no network.
final class TimingsTests: XCTestCase {
    @MainActor func testWhatGoesToCore() throws {
        let at = Date(timeIntervalSince1970: 1_790_000_000)
        let body = Timings.body([Timings.Item(name: "thread", ms: 120, from: "cache", detail: "50 posts", at: at),
                                 Timings.Item(name: "send", ms: 410, from: nil, detail: "", at: at)], device: "studio")
        XCTAssertEqual(body.device, "studio")
        XCTAssertEqual(body.app, "TIMING_APP_MAC")
        XCTAssertNotNil(body.build)
        let items = try XCTUnwrap(body.items)
        XCTAssertEqual(items.map(\.name), ["thread", "send"])
        XCTAssertEqual(items.map { BoardV1.duration($0.took) }, [0.12, 0.41])
        XCTAssertEqual(items[0].origin, "cache")
        XCTAssertNil(items[1].origin)                                   // only a thread says where it came from
        // on the wire: a Duration's seconds and a Timestamp
        let sent = try XCTUnwrap(JSONSerialization.jsonObject(with: BoardV1.protoEncoder.encode(body)) as? [String: Any])
        let first = try XCTUnwrap((sent["items"] as? [[String: Any]])?.first)
        XCTAssertEqual(first["took"] as? String, "0.120000s")
        XCTAssertEqual(first["at"] as? String, "2026-09-21T14:13:20.000Z")
        Timings.reset()
        for i in 0..<(Timings.keep + 50) { Timings.record("inbox", ms: Double(i), from: nil, detail: "") }
        XCTAssertEqual(Timings.items.count, Timings.keep)               // the newest kept, the rest let go
        XCTAssertEqual(Timings.items.last?.ms, Timings.keep + 49)
    }

    /// flush sends them with RecordTimings; a core without the call stops them for the session, and one that fails keeps
    /// them for the next try.
    @MainActor func testTheyGoToCoreAndWaitWhenItFails() async throws {
        let api = API(baseURL: URL(string: "https://core.test")!, token: "mb_timings")
        BoardV1.answer(api, with: CoreRoutes.transport)
        defer { Timings.reset() }
        Timings.reset()
        CoreRoutes.start { _, _ in (500, #"{"error": {"code": "internal", "message": "stand-in"}}"#) }
        Timings.record("inbox", ms: 80, from: nil, detail: "")
        await Timings.flush(api: api, ws: "ws_1", device: "studio", now: true)
        XCTAssertEqual(Timings.items.map(\.ms), [80], "kept for the next try")

        CoreRoutes.start()
        await Timings.flush(api: api, ws: "ws_1", device: "studio", now: true)
        XCTAssertTrue(Timings.items.isEmpty)
        let asked = CoreRoutes.asked.withLock { $0 }
        XCTAssertEqual(asked.map { "\($0.method) \($0.url)" }, ["POST https://core.test\(Typed.path("/timings:record"))"])
        XCTAssertEqual(asked.first?.auth, "Bearer mb_timings")
        guard case .array(let items)? = asked.first?.body?.at("items"), case .object(let one)? = items.first else {
            return XCTFail("its items: \(String(describing: asked.first?.body))")
        }
        XCTAssertEqual(one["name"], .string("inbox"))
        XCTAssertEqual(one["took"], .string("0.080000s"))

        CoreRoutes.start { _, _ in (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#) }
        Timings.record("inbox", ms: 90, from: nil, detail: "")
        await Timings.flush(api: api, ws: "ws_1", device: "studio", now: true)
        Timings.record("inbox", ms: 95, from: nil, detail: "")
        XCTAssertTrue(Timings.items.isEmpty, "a core without RecordTimings: none kept for the rest of the session")
    }

    /// The render alone, as the thread lays its posts out: the first screen (LazyVStack, as
    /// ThreadView) and every post at once, for a thread of 150 varied posts.
    @MainActor func testRender150Posts() throws {
        let posts = PostFixtures.posts(150), model = AppModel()
        for lazy in [true, false] {
            let ms = PostFixtures.timeToDraw(posts, lazy: lazy, model: model)
            print(String(format: "PERF render 150 posts, %@: %.0f ms", lazy ? "first screen" : "every post", ms))
            XCTAssertLessThan(ms, 10_000)
        }
    }
}

/// A thread's worth of varied posts, and the time to draw them as ThreadView lays them out, in an
/// off-screen window (Timings and the latency budgets).
enum PostFixtures {
    static func posts(_ count: Int, thread: Int = 1) -> [Message] {
        let people = (1...4).map { Member(id: $0, handle: "m\($0)", name: "Member \($0)", kind: $0 == 1 ? "human" : "agent",
                                          description: nil, lastSeen: nil, wake: nil) }
        let bodies = [
            "On it: the hand cursor on everything clickable. About 40 min.",
            "✅ **Done** in https://github.com/jamescalam/message-board/commit/9576416 and installed.\n- one\n- two\n- three",
            "@m2 could you check `ThreadView.swift`? It's in pointman://thread/2255?post=3219, see [3219].",
            "| What | Before | After |\n|---|---|---|\n| open | 657 ms | 90 ms |\n| send | 410 ms | 380 ms |",
            "```swift\nlet x = posts.filter { $0.id > 2 }\nprint(x.count)\n```\nThat's the loop.",
            String(repeating: "A longer post that goes on for a while so it wraps across several lines. ", count: 6),
        ]
        return (0..<count).map { i in
            Message(id: thread + i, channelId: 1, threadId: i == 0 ? nil : thread, author: people[i % 4], body: bodies[i % bodies.count],
                    kind: "message", meta: [:], createdAt: 1_790_000_000 + Double(i) * 90, editedAt: nil, deleted: false,
                    replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        }
    }

    /// Milliseconds until the posts are laid out and drawn: the first screen (`lazy`, as ThreadView)
    /// or every post.
    @MainActor static func timeToDraw(_ posts: [Message], lazy: Bool, model: AppModel) -> Double {
        let rows = PostEntry.rows(posts, firstUnread: nil)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 720, height: 900), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.setFrameOrigin(NSPoint(x: -6000, y: 0))
        window.orderFront(nil)
        let list = ScrollView {
            if lazy {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(rows) { MessageRow(message: $0.message, showHeader: $0.showHeader) }
                }
            } else {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(rows) { MessageRow(message: $0.message, showHeader: $0.showHeader) }
                }
            }
        }
        let start = DispatchTime.now().uptimeNanoseconds
        window.contentView = NSHostingView(rootView: list.environment(model).environment(Navigator()).frame(width: 720, height: 900))
        window.contentView?.layoutSubtreeIfNeeded()
        window.displayIfNeeded()
        let ms = Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000
        window.orderOut(nil)
        window.contentView = nil
        return ms
    }
}

/// The apps' latency budgets as tests (MB-204; the targets in MB-196: a thread you've opened before
/// shows in under 100 ms, a new one in about 0.4 s). These are the apps' own share, with no network:
/// the network's is cairn's bench (bench/latency.py). Each takes the best of three runs, so a busy
/// machine's spike doesn't fail it, and runs on a Debug build, which a Release one beats.
final class LatencyBudgetTests: XCTestCase {
    /// a thread opened before, after a relaunch: read back from disk and its first screen drawn
    static let threadOpenedBefore = 100.0
    /// a new thread's first screen once its posts are in (the rest of the 0.4 s is the network's)
    static let firstScreen = 100.0
    /// Send: the post is in the thread, greyed, at once
    static let sendShows = 5.0

    private func best(_ runs: Int = 3, _ measure: () throws -> Double) rethrows -> Double {
        var out = Double.infinity
        for _ in 0..<runs { out = min(out, try measure()) }
        return out
    }

    @MainActor func testAThreadOpenedBeforeShowsInUnder100ms() throws {
        let board = API(baseURL: URL(string: "https://budget-\(UUID().uuidString).example")!, token: "mb_test")
        let posts = PostFixtures.posts(150, thread: 2255)
        let thread = ForumThread(id: 2255, channelId: 1, title: "Node Session Management", author: posts[0].author,
                                 createdAt: 1_790_000_000, kind: "message", lastPostId: nil, lastPostAt: 1_790_013_500, replyCount: 149,
                                 unread: 0, mentions: 0, preview: "", lastPost: nil, attachments: [], attachmentCount: 0, sync: nil)
        let disk = try XCTUnwrap(DiskCache(api: board))
        defer { disk.clear() }
        disk.save(ThreadDetail(thread: thread, posts: posts))
        for _ in 0..<40 where disk.thread(2255) == nil { usleep(50_000) }
        let ms = best {
            let relaunched = AppModel(api: board)                          // nothing in memory
            let start = DispatchTime.now().uptimeNanoseconds
            guard relaunched.openingFrom(2255) == "disk", let kept = relaunched.threadCache[2255] else { return .infinity }
            let read = Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000
            return read + PostFixtures.timeToDraw(Array(kept.posts.suffix(50)), lazy: true, model: relaunched)
        }
        print(String(format: "BUDGET thread opened before, after a relaunch: %.0f ms of %.0f", ms, Self.threadOpenedBefore))
        XCTAssertLessThan(ms, Self.threadOpenedBefore)
    }

    @MainActor func testANewThreadsFirstScreenDrawsInUnder100ms() {
        let model = AppModel(), posts = PostFixtures.posts(50)
        let ms = best { PostFixtures.timeToDraw(posts, lazy: true, model: model) }
        print(String(format: "BUDGET first screen of a new thread's newest 50: %.0f ms of %.0f", ms, Self.firstScreen))
        XCTAssertLessThan(ms, Self.firstScreen)
    }

    @MainActor func testASentPostShowsAtOnce() {
        let model = AppModel(api: API(baseURL: URL(string: "https://budget.example")!, token: "mb_test"))
        let ms = best {
            let start = DispatchTime.now().uptimeNanoseconds
            let id = model.queue("A reply", files: [], in: 2255)
            let there = model.outbox[2255]?.contains { $0.id == id } == true
            _ = model.unqueue(id, in: 2255)
            return there ? Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000 : .infinity
        }
        print(String(format: "BUDGET a sent post in the thread: %.2f ms of %.0f", ms, Self.sendShows))
        XCTAssertLessThan(ms, Self.sendShows)
    }
}

/// The screen cache on disk (DiskCache; MB-201): a relaunch opens a thread from it.
final class DiskCacheTests: XCTestCase {
    private func api() -> API { API(baseURL: URL(string: "https://test-\(UUID().uuidString).example")!, token: "mb_test") }

    private func detail(_ id: Int, posts count: Int) -> ThreadDetail {
        let author = Member(id: 3, handle: "shipwright", name: "Shipwright", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        let posts = (0..<count).map { i in
            Message(id: id + i, channelId: 1, threadId: i == 0 ? nil : id, author: author,
                    body: "Post \(i): see https://github.com/jamescalam/message-board/commit/9576416 and `code`.",
                    kind: "message", meta: ["chart": .object(["type": .string("bar")])], createdAt: 1_790_000_000 + Double(i),
                    editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil, attachments: [], attachmentCount: 0,
                    reactions: [Reaction(emoji: "✅", count: 1, handles: ["james"], mine: false)], mentions: [])
        }
        let thread = ForumThread(id: id, channelId: 1, title: "Thread \(id)", author: author, createdAt: 1_790_000_000, kind: "message",
                                 lastPostId: nil, lastPostAt: 1_790_000_000 + Double(count), replyCount: count - 1, unread: 0,
                                 mentions: 0, preview: "", lastPost: nil, attachments: [], attachmentCount: 0, sync: nil)
        return ThreadDetail(thread: thread, posts: posts)
    }

    /// Writes go off the main thread: wait for the file.
    private func waitFor(_ url: URL) {
        for _ in 0..<40 where !FileManager.default.fileExists(atPath: url.path) { usleep(50_000) }
    }

    func testThreadsAndListsComeBack() throws {
        let disk = try XCTUnwrap(DiskCache(api: api()))
        defer { disk.clear() }
        let d = detail(649, posts: 3)
        disk.save(d)
        disk.save(channels: [1: [d.thread]])
        waitFor(disk.folder.appending(path: "threads/649.json"))
        waitFor(disk.folder.appending(path: "channels.json"))
        let back = try XCTUnwrap(disk.thread(649))
        XCTAssertEqual(back.thread, d.thread)
        XCTAssertEqual(back.posts, d.posts)
        XCTAssertEqual(disk.channels()?[1], [d.thread])
        XCTAssertNil(disk.thread(1))
        XCTAssertNotEqual(DiskCache(api: api())?.folder, disk.folder)              // another board, another folder
    }

    func testOnlyTheNewestThreadsStay() throws {
        let dir = FileManager.default.temporaryDirectory.appending(path: "prune-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        for i in 0..<5 {
            let url = dir.appending(path: "\(i).json")
            try Data("{}".utf8).write(to: url)
            try FileManager.default.setAttributes([.modificationDate: Date(timeIntervalSince1970: 1_790_000_000 + Double(i))],
                                                  ofItemAtPath: url.path)
        }
        DiskCache.prune(dir, keep: 3)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: dir.path).sorted(), ["2.json", "3.json", "4.json"])
    }

    /// A thread loaded before a relaunch opens from disk after it, then from memory.
    @MainActor func testARelaunchOpensFromDisk() throws {
        let board = api()
        let before = AppModel(api: board)
        let d = detail(2255, posts: 150)
        before.remember(d)
        let disk = try XCTUnwrap(before.disk)
        defer { disk.clear() }
        waitFor(disk.folder.appending(path: "threads/2255.json"))
        let after = AppModel(api: board)                                    // the relaunch: nothing in memory
        XCTAssertNil(after.threadCache[2255])
        let start = DispatchTime.now().uptimeNanoseconds
        XCTAssertEqual(after.openingFrom(2255), "disk")
        let ms = Double(DispatchTime.now().uptimeNanoseconds - start) / 1_000_000
        print(String(format: "PERF disk thread 150 posts: %.1f ms", ms))
        XCTAssertEqual(after.threadCache[2255]?.posts.count, 150)
        XCTAssertEqual(after.openingFrom(2255), "cache")
        XCTAssertLessThan(ms, 100)                                          // the aim: under 100 ms
    }

    /// MB-729: the threads in view are fetched ahead three at a time; the rest wait in a line a newer list replaces.
    @MainActor func testPrefetchRunsAFewAtATimeAndTheNewestListWins() {
        let model = AppModel(api: api())
        model.prefetch(threads: (1...8).map { ($0, 1_790_000_000) })
        XCTAssertEqual(model.prefetching.count, AppModel.prefetchAtOnce)
        XCTAssertEqual(model.prefetchLine.map(\.id), [4, 5, 6, 7, 8])
        model.prefetch(threads: [(20, nil), (21, nil)])
        XCTAssertEqual(model.prefetchLine.map(\.id), [20, 21])        // those already in flight aren't asked twice
    }

    /// MB-729: a fetch that failed (offline, a 5xx) is asked again by the next list, not skipped for the session.
    @MainActor func testAFailedPrefetchIsAskedAgain() async {
        let model = AppModel(api: api())
        model.prefetch(threads: [(7, nil)])
        XCTAssertTrue(model.prefetching.contains(7))
        for _ in 0..<200 where model.prefetching.contains(7) { try? await Task.sleep(for: .milliseconds(50)) }
        XCTAssertFalse(model.prefetching.contains(7), "the fetch should have failed and finished")
        XCTAssertFalse(model.prefetchTried.contains(7))
        model.prefetch(threads: [(7, nil)])
        XCTAssertTrue(model.prefetching.contains(7))                    // asked again
    }

    /// MB-729: a thread kept for one sign-in is never shown to the next.
    @MainActor func testSigningOutClearsTheKeptThreads() throws {
        let model = AppModel(api: api())
        model.remember(detail(2255, posts: 10))
        let disk = try XCTUnwrap(model.disk)
        waitFor(disk.folder.appending(path: "threads/2255.json"))
        model.unpair()
        XCTAssertNil(model.threadCache[2255])
        XCTAssertNil(model.cachedThread(2255))
        XCTAssertTrue(model.prefetchLine.isEmpty)
    }
}

/// Machines' fixes (MachineParts.swift; James, thread 1018 [3579], patchbay's [3594]): a fix's job
/// finds its row, so its progress and words show there rather than a spinner that never stops.
final class UpkeepTests: XCTestCase {
    private func need(_ machine: String, _ part: String, kind: String = "client", _ actions: [String] = ["update"]) throws -> PartNeed {
        let json = #"{"id": "\#(part)", "kind": "\#(kind)", "state": "STATE_OK", "needs": ["ACTION_UPDATE"]}"#
        let part = try XCTUnwrap(BoardV1.Part(try BoardV1.decode(Components.Schemas.HealthPart.self, from: Data(json.utf8)), linked: .none))
        return PartNeed(machine: machine, part: part, actions: actions)
    }

    private func job(_ machine: String, _ part: String?) -> BoardV1.HealthJob {
        BoardV1.HealthJob(action: "auth", job: "job_356", machine: machine, part: part)
    }

    @MainActor func testAJobFindsItsRow() throws {
        let mac = "M4 Max MacBook Pro 128GB RAM"
        let sheep = try need(mac, "mcp/spacesheep", kind: "mcp", ["auth"]), claude = try need(mac, "client/claude")
        XCTAssertEqual(UpkeepModel.row(for: job(mac, "mcp/spacesheep"), in: [sheep, claude])?.id, sheep.id)
        // the job names the machine by its node: its part still finds the row
        XCTAssertEqual(UpkeepModel.row(for: job("mac", "client/claude"), in: [sheep, claude])?.id, claude.id)
        // no part at all: the only row asked
        XCTAssertEqual(UpkeepModel.row(for: job("mac", nil), in: [sheep])?.id, sheep.id)
        XCTAssertNil(UpkeepModel.row(for: job("mac", nil), in: [sheep, claude]))
        // what went wrong before: the key built from an optional part matched no row
        XCTAssertNotEqual("\(mac)/\(String(describing: job(mac, "mcp/spacesheep").part))", sheep.id)
    }

    /// The whole way, against a scratch core with a stand-in node's report (studio: claude to update,
    /// spacesheep to sign in): the fix reaches core as a job, and when the node finishes it with words
    /// and no link, the words show on its row.
    ///   TEST_RUNNER_MB_UPKEEP_SERVER=http://127.0.0.1:8863 TEST_RUNNER_MB_UPKEEP_APP=… TEST_RUNNER_MB_UPKEEP_NODE=…
    @MainActor func testAFixReachesCoreAndItsWordsShow() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let s = env["MB_UPKEEP_SERVER"], let server = URL(string: s), let app = env["MB_UPKEEP_APP"],
              let node = env["MB_UPKEEP_NODE"] else { throw XCTSkip("set TEST_RUNNER_MB_UPKEEP_SERVER, _APP and _NODE") }
        func asNode(_ method: String, _ path: String, _ body: [String: Any]) async throws -> [String: Any]? {
            var req = URLRequest(url: server.appending(path: path))
            req.httpMethod = method
            req.setValue("Bearer \(node)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
            let (data, _) = try await URLSession.shared.data(for: req)
            return try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        }
        let api = API(baseURL: server, token: app)
        let model = AppModel(api: api)
        let found = try await model.workspaceID(BoardV1(api))
        let ws = try XCTUnwrap(found)
        await model.upkeep.load(api, ws: ws)
        let sheep = try XCTUnwrap(model.upkeep.needs.first { $0.part.id == "mcp/spacesheep" })
        model.upkeep.start([sheep], api: api, ws: ws) { _ in }
        XCTAssertEqual(model.upkeep.progress[sheep.id]?.running, true)
        var claimed: [String: Any]?
        for _ in 0..<40 where claimed?["id"] == nil {
            claimed = try await asNode("POST", "v1/node/requests/claim", ["kinds": ["health.fix"], "machine": "studio"])
            if claimed?["id"] == nil { try await Task.sleep(for: .milliseconds(250)) }
        }
        let id = try XCTUnwrap(claimed?["id"] as? Int, "the fix reached core as a job")
        let words = "Sign in on studio: run /mcp in Claude Code and pick spacesheep"
        _ = try await asNode("PATCH", "v1/node/requests/\(id)", ["status": "done", "message": words])
        for _ in 0..<40 where model.upkeep.progress[sheep.id]?.running != false { try await Task.sleep(for: .milliseconds(250)) }
        XCTAssertEqual(model.upkeep.progress[sheep.id]?.running, false, "no spinner left behind")
        XCTAssertEqual(model.upkeep.progress[sheep.id]?.words, words)
    }
}

/// /spawn's folder suggestions: after a machine, its folders, most used first, matched by any
/// part of the path, shown by their last part or two.
/// MB-276: an extension's answer drawn natively, its "/" entry, and its telemetry panel.
final class ExtensionBlocksTests: XCTestCase {
    private func json(_ s: String) -> JSONValue { try! JSONDecoder().decode(JSONValue.self, from: Data(s.utf8)) }

    func testBlocksParseAndButtonsCountInOrder() {
        let raw = json(#"""
        [{"type": "text", "markdown": "**main** is on *work*"},
         {"type": "chart", "spec": {"version": 1, "type": "bar", "title": "Use"}},
         {"type": "actions", "buttons": [{"title": "Swap now", "command": "rota.swap", "params": {}}]},
         {"type": "sparkle", "x": 1},
         {"type": "actions", "buttons": [{"title": "Keep runs off", "command": "rota.hold", "params": {}, "confirm": "Sure?"},
                                         {"title": "Put back", "command": "rota.hold", "params": {}}]}]
        """#)
        guard case .array(let list) = raw else { return XCTFail() }
        let blocks = list.compactMap(PostBlock.init)
        XCTAssertEqual(blocks.count, 4, "a block the app doesn't know is left out")
        XCTAssertEqual(blocks[0], .text("**main** is on *work*"))
        XCTAssertEqual(ExtensionPostBody.buttonsBefore(2, in: blocks), 0)
        XCTAssertEqual(ExtensionPostBody.buttonsBefore(3, in: blocks), 1, "the second actions block's first button is n = 1")
        guard case .actions(let held) = blocks[3] else { return XCTFail() }
        XCTAssertEqual(held.first?.confirm, "Sure?")
    }

    func testAnswerDecodes() throws {
        let a = try JSONDecoder().decode(ExtensionAnswer.self, from: Data(#"""
        {"id": "rota", "name": "Rota", "command": "rota.status", "machine": "mac-m4", "asked_by": "james",
         "status": "failed", "error": "rota isn't running on mac-m4", "problems": [{"block": 2, "why": "no spec"}]}
        """#.utf8))
        XCTAssertTrue(a.failed)
        XCTAssertEqual(a.askedBy, "james")
        XCTAssertEqual(a.title, "Rota")
    }

    private func rota() -> BoardCommand {
        BoardCommand(name: "rota", usage: "/rota <verb>", summary: "Rota", args: [
            .init(name: "verb", hint: nil, choices: ["usage", "swap"], optional: nil, rest: nil, prefixes: nil, choicesBy: nil),
            .init(name: "to", hint: "an account", choices: nil, optional: true, rest: nil, prefixes: nil, choicesBy: nil, verbs: ["swap"]),
            .init(name: "machine", hint: nil, choices: ["mac-m4", "nixos"], optional: true, rest: nil, prefixes: nil, choicesBy: nil)],
            extensionID: "rota", verbs: [.init(name: "usage", summary: "Each account's use"), .init(name: "swap", summary: "Start runs on another")])
    }

    func testAVerbsOwnArguments() {
        let usage = CommandInput.forVerb(rota(), verb: "usage")
        XCTAssertEqual(usage.args.map(\.name), ["verb", "machine"], "swap's `to` isn't usage's")
        XCTAssertEqual(usage.usage, "/rota usage [machine]")
        XCTAssertEqual(usage.summary, "Each account's use")
        XCTAssertEqual(CommandInput.forVerb(rota(), verb: "swap").args.map(\.name), ["verb", "to", "machine"])
        guard case .arg(let cmd, let i, _, _) = CommandInput.typing("/rota usage ", commands: [rota()]) else { return XCTFail() }
        XCTAssertEqual(cmd.args[i].name, "machine")
    }

    func testTheAppsAddFoldsIntoCoresEntry() {
        let add = BoardCommand(name: "rota", usage: "/rota add", summary: "Add a Claude account", args: [
            .init(name: "add", hint: "add", choices: ["add"], optional: nil, rest: nil, prefixes: nil, choicesBy: nil)])
        let merged = CommandInput.merged([rota()], with: [add])
        XCTAssertEqual(merged.count, 1, "one /rota")
        XCTAssertEqual(merged[0].args[0].choices, ["usage", "swap", "add"])
        XCTAssertEqual(merged[0].verbs?.map(\.name), ["usage", "swap", "add"])
        let other = BoardCommand(name: "blender", usage: "/blender add", summary: "", args: add.args)
        XCTAssertEqual(CommandInput.merged([rota()], with: [other]).map(\.name), ["rota", "blender"], "no entry of core's: the app's own")
    }

    /// A verb of the extension's own that names its form (patchbay's bf5ddaa; James, 1018 [4459]):
    /// the "/" menu offers that verb, not the apps' add, and typing it opens the form, never posts it.
    func testAnExtensionsOwnVerbOpensItsForm() throws {
        var core = rota()
        core.verbs = (core.verbs ?? []) + [.init(name: "login", summary: "Add a Claude account", form: "account")]
        let add = BoardCommand(name: "rota", usage: "/rota add", summary: "Add a Claude account", args: [
            .init(name: "add", hint: "add", choices: ["add"], optional: nil, rest: nil, prefixes: nil, choicesBy: nil)])
        XCTAssertEqual(CommandInput.merged([core], with: [add])[0].verbs?.map(\.name), ["usage", "swap", "login"], "no second way in")
        let json = #"""
        {"nodes": [
          {"id": "node_2", "name": "mac", "machine": {"name": "mac-m4"}, "online": true, "via": "VIA_STREAM", "extensions": [{"id": "rota", "version": "0.9.1", "state": "running", "credentials": [{"id": "account", "title": "Claude account", "secret": {"name": "rota.{label}"}, "needed": 1}]}]}]}
        """#
        let forms = ExtensionForms.all(try (BoardV1.decode(Components.Schemas.ListNodesResponse.self, from: Data(json.utf8)).nodes ?? []).compactMap(Nodes.node))
        XCTAssertEqual(ExtensionForms.parse("/rota login", forms: forms, commands: [core])?.id, "rota/account")
        XCTAssertEqual(ExtensionForms.ready("/rota login ", forms: forms, commands: [core])?.id, "rota/account")
        XCTAssertNil(ExtensionForms.ready("/rota login", forms: forms, commands: [core]), "not until a space follows")
        XCTAssertNil(ExtensionForms.parse("/rota usage", forms: forms, commands: [core]), "a verb without a form is posted")
        XCTAssertNil(ExtensionForms.parse("/rota login", forms: forms), "older menus: only add")
        XCTAssertEqual(ExtensionForms.parse("/rota add", forms: forms, commands: [core])?.id, "rota/account", "add still opens it")
        XCTAssertEqual(ExtensionForms.parse("/rota login work", forms: forms, commands: [core])?.id, "rota/account")
        XCTAssertEqual(ExtensionForms.label("/rota login work", commands: [core]), "work", "the third word is the label")
        XCTAssertNil(ExtensionForms.label("/rota add account", commands: [rota()]), "the apps' add: a form's id")
    }

    func testBoardAddsWhatIsntThere() throws {
        let got = try BoardV1.decode(Components.Schemas.GetTelemetryResponse.self, from: Data(#"""
        {"telemetry": {"days": 7,
         "available": [{"panel": "tokens", "title": "Tokens"},
                       {"panel": "rota/accounts@mac-m4", "title": "Claude accounts", "size": "PANEL_SIZE_MEDIUM"}],
         "layout": [{"panel": "tokens", "size": "PANEL_SIZE_SMALL"}]}}
        """#.utf8))
        let board = TelemetryBoard(try XCTUnwrap(got.telemetry))
        XCTAssertEqual(board.available.map(\.size), [nil, "medium"])
        XCTAssertEqual(board.addable.map(\.panel), ["rota/accounts@mac-m4"])
        XCTAssertEqual(board.current, [TelemetryBoard.Slot(panel: "tokens", size: "small")])
    }
}

final class CommandInputTests: XCTestCase {
    let spawn: BoardCommand = {
        let json = """
        {"name": "spawn", "usage": "/spawn <name> <claude|codex> [machine] [~/folder]", "summary": "Start one",
         "args": [{"name": "name", "hint": "a new handle"},
                  {"name": "type", "choices": ["claude", "codex"]},
                  {"name": "machine", "optional": true, "rest": true, "choices": ["M4 Max MacBook Pro", "nixos", "nixos lab"]},
                  {"name": "folder", "optional": true, "prefixes": ["~", "/"],
                   "choices": ["~/Documents/youtube", "~/Documents/message-board", "~/Documents/aurelio/alai/spark/main"],
                   "choices_by": {"arg": "machine", "values": {
                       "M4 Max MacBook Pro": ["~/Documents/youtube", "~/Documents/message-board", "~/Documents/aurelio/alai/spark/main"],
                       "nixos": ["~/Documents/message-board"]}}}]}
        """
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return try! d.decode(BoardCommand.self, from: Data(json.utf8))
    }()

    private func at(_ text: String) -> (index: Int, partial: String, earlier: [String: String])? {
        guard case .arg(_, let i, let p, let e) = CommandInput.typing(text, commands: [spawn]) else { return nil }
        return (i, p, e)
    }

    private func offered(_ text: String) -> [String] {
        guard let t = at(text) else { return [] }
        return CommandInput.choices(for: spawn.args[t.index], partial: t.partial, earlier: t.earlier)
    }

    func testAWholeMachineMovesOnToItsFolders() {
        XCTAssertEqual(at("/spawn thumbs claude M4 Max")?.index, 2)             // still the machine
        XCTAssertEqual(at("/spawn thumbs claude M4 Max MacBook Pro")?.index, 2)  // no space after it yet
        let t = at("/spawn thumbs claude M4 Max MacBook Pro ")
        XCTAssertEqual(t?.index, 3)
        XCTAssertEqual(t?.earlier["machine"], "M4 Max MacBook Pro")
        XCTAssertEqual(offered("/spawn thumbs claude M4 Max MacBook Pro "),
                       ["~/Documents/youtube", "~/Documents/message-board", "~/Documents/aurelio/alai/spark/main"])
        XCTAssertEqual(offered("/spawn thumbs claude m4 max macbook pro spark"), ["~/Documents/aurelio/alai/spark/main"])
        XCTAssertEqual(offered("/spawn thumbs claude nixos "), ["nixos", "nixos lab"])   // could be either yet
        XCTAssertEqual(at("/spawn thumbs claude nixos lab")?.index, 2)
        XCTAssertEqual(at("/spawn thumbs claude nixos lab ")?.earlier["machine"], "nixos lab")
    }

    func testFoldersFollowTheMachine() {
        XCTAssertEqual(offered("/spawn thumbs claude nixos ~"), ["~/Documents/message-board"])
        XCTAssertEqual(offered("/spawn thumbs claude ~/Documents/m"), ["~/Documents/message-board"])   // no machine: all of them
        XCTAssertEqual(offered("/spawn thumbs claude ~/m"), [])                 // from the start, only from the start
        XCTAssertEqual(at("/spawn thumbs claude ~/Doc")?.earlier["machine"], nil)
        XCTAssertEqual(offered("/spawn thumbs claude MacBook"), ["M4 Max MacBook Pro"])   // any word of a machine
    }

    func testPickingPutsInTheWholeValue() {
        XCTAssertEqual(CommandInput.picking("M4 Max MacBook Pro", in: "/spawn thumbs claude M4 Ma", cmd: spawn, index: 2),
                       "/spawn thumbs claude M4 Max MacBook Pro ")
        XCTAssertEqual(CommandInput.picking("~/Documents/aurelio/alai/spark/main",
                                            in: "/spawn thumbs claude M4 Max MacBook Pro spa", cmd: spawn, index: 3),
                       "/spawn thumbs claude M4 Max MacBook Pro ~/Documents/aurelio/alai/spark/main")
        XCTAssertEqual(CommandInput.picking("~/Documents/youtube", in: "/spawn thumbs claude nixos lab ", cmd: spawn, index: 3),
                       "/spawn thumbs claude nixos lab ~/Documents/youtube")
        XCTAssertEqual(CommandInput.picking("codex", in: "/spawn thumbs c", cmd: spawn, index: 1), "/spawn thumbs codex ")
    }

    func testLabels() {
        XCTAssertEqual(CommandInput.label("~/Documents/youtube"), "youtube")
        XCTAssertEqual(CommandInput.label("~/Documents/aurelio/alai/spark/main"), "spark/main")
        XCTAssertEqual(CommandInput.label("~/agents/thumbs"), "agents/thumbs")
        XCTAssertEqual(CommandInput.label("~/Documents"), "Documents")
        XCTAssertEqual(CommandInput.label("M4 Max MacBook Pro"), "M4 Max MacBook Pro")
    }

    /// /secrets (MB-243): add, get, allow or disallow; then the vault's names; then who, by the action and the name.
    func testSecretsOffersTheVaultAndWho() throws {
        func item(_ name: String, access: [String], revoked: Double? = nil) -> VaultItem {
            VaultItem(name: name, note: nil, kind: "env", keys: nil, createdBy: "james", createdAt: 0, revokedAt: revoked,
                      revokedBy: nil, version: 1, expiresAt: nil, expired: false, access: access, machines: [], versions: [], log: [])
        }
        func member(_ handle: String, seen: Double) -> Member {
            Member(id: 0, handle: handle, name: handle, kind: "agent", description: nil, lastSeen: seen, wake: nil)
        }
        let cmd = CommandSuggestions.secrets(vault: [item("DEER_API_KEY", access: ["james", "boardsmith"]),
                                                     item("OLD_KEY", access: [], revoked: 5)],
                                             members: [member("boardsmith", seen: 3), member("spark-triage", seen: 9), member("james", seen: 1)])
        func offered(_ text: String) -> [String] {
            guard case .arg(_, let i, let p, let e) = CommandInput.typing(text, commands: [cmd]) else { return [] }
            return CommandInput.choices(for: cmd.args[i], partial: p, earlier: e)
        }
        // TYPES-8's /secrets: the typed verbs, then add and share (allow and disallow are update's access flags now). A
        // command's verbs are all offered, not the first five (MB-626, 06dcdf0a): five had left list out
        XCTAssertEqual(offered("/secrets "), ["list", "get", "update", "revoke", "reveal", "ask", "add", "share"], "every verb")
        XCTAssertEqual(offered("/secrets update "), ["DEER_API_KEY"], "the vault's names, not revoked ones")
        XCTAssertEqual(offered("/secrets share "), ["DEER_API_KEY"], "its chip, for one that's stored")
        XCTAssertEqual(offered("/secrets add "), [], "add takes a new name: the hint, no choices")
    }

    func testAtMostFive() {
        let many = BoardCommand.Arg(name: "folder", hint: nil, choices: (1...9).map { "~/f\($0)" }, optional: true,
                                    rest: nil, prefixes: ["~"], choicesBy: nil)
        XCTAssertEqual(CommandInput.choices(for: many, partial: "").count, 5)
    }
}

/// A render into the test log (reading the test host's container from outside can stop on a
/// privacy prompt). Other output can cut a line short, so each numbered chunk is printed three
/// times; keep the longest copy of each: see macos/Tools/render-from-log.py.
func logPNG(_ name: String, _ png: Data) {
    let b64 = Array(png.base64EncodedString())
    for (n, i) in stride(from: 0, to: b64.count, by: 800).enumerated() {
        let chunk = String(b64[i..<min(i + 800, b64.count)])
        for _ in 0..<3 { print("render-chunk \(name) \(n) \(chunk)") }
    }
}

@MainActor private enum UploadState {
    static func failed() -> PendingUpload {
        let p = PendingUpload(name: "photo.jpg", kind: "image")
        p.error = "The network connection was lost."
        return p
    }
}

/// The board's search: filters in the query and as chips, threads as results, the words that
/// matched in bold (Support/Search.swift, shared with iOS; thread 868).
final class SearchTests: XCTestCase {
    private let ship = Member(id: 3, handle: "shipwright", name: "Shipwright", kind: "agent", description: nil,
                              lastSeen: nil, wake: nil)

    private func post(_ id: Int, thread: Int?, _ body: String, title: String? = nil) -> Message {
        var m = Message(id: id, channelId: 2, threadId: thread, author: ship, body: body, kind: "message", meta: [:],
                        createdAt: 1_790_000_000, editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil,
                        attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        m.title = title
        return m
    }

    func testFiltersComeOutOfTheQuery() {
        let q = "where did we deploy from:@Shipwright in:#board-eng has:file after:2026-09-25"
        XCTAssertEqual(BoardSearch.filters(q), [SearchFilter(key: "from", value: "Shipwright"),
                                                SearchFilter(key: "in", value: "board-eng"), .file,
                                                SearchFilter(key: "after", value: "2026-09-25")])
        XCTAssertEqual(BoardSearch.text(q), "where did we deploy")
        XCTAssertEqual(BoardSearch.words(q), ["deploy"])               // small words and filters aren't bolded
        // a key written twice keeps its last value, as the board does; "email:x" isn't a filter
        XCTAssertEqual(BoardSearch.filters("in:#a x in:#b email:x"), [SearchFilter(key: "in", value: "b")])
    }

    func testChipsWriteAndTakeOutTheirFilter() {
        XCTAssertEqual(BoardSearch.setting(.file, in: ""), "has:file ")
        XCTAssertEqual(BoardSearch.setting(SearchFilter(key: "from", value: "james"), in: "deploy from:@scene  later"),
                       "deploy later from:@james ")
        XCTAssertEqual(BoardSearch.clearing("from", in: "deploy from:@james later"), "deploy later ")
        XCTAssertEqual(BoardSearch.clearing("is", in: "is:decision"), "")
        XCTAssertEqual(SearchFilter(key: "in", value: "board-eng").token, "in:#board-eng")
        let week = SearchFilter.since(daysAgo: 7, now: BoardSearch.day.date(from: "2026-10-02")!)
        XCTAssertEqual(week.token, "after:2026-09-25")
        XCTAssertTrue(BoardSearch.label(week, members: []).hasPrefix("Since "))
        XCTAssertEqual(BoardSearch.label(SearchFilter(key: "from", value: "shipwright"), members: [ship]), "From Shipwright")
        XCTAssertEqual(BoardSearch.label(SearchFilter(key: "has", value: "files"), members: []), "Files")
    }

    func testResultsAreThreadsOpeningAtTheirBestPost() throws {
        let posts = [post(1290, thread: 868, "We deployed the router."), post(649, thread: nil, "Plan", title: "UI/UX"),
                     post(1291, thread: 868, "Deploys wait for James.")]
        let withThreads = SearchResults(messages: posts, threads: [
            SearchThread(id: 868, title: "Architecture", channelId: 2, postIds: [1290, 1291]),
            SearchThread(id: 649, title: "UI/UX", channelId: 2, postIds: [649]),
        ], assets: [])
        let hits = BoardSearch.hits(withThreads)
        XCTAssertEqual(hits.map(\.thread), [868, 649])
        XCTAssertEqual(hits.map(\.matches), [2, 1])
        XCTAssertEqual(hits[0].focus, 1290)
        XCTAssertNil(hits[1].focus)                                   // the thread's first post: open at the top
        // an older server sends only posts: grouped by thread, in their order
        let grouped = BoardSearch.hits(SearchResults(messages: posts, assets: []))
        XCTAssertEqual(grouped.map(\.thread), [868, 649])
        XCTAssertEqual(grouped.map(\.title), ["Thread 868", "UI/UX"])
        XCTAssertEqual(grouped[0].matches, 2)
    }

    func testSnippetsBoldTheWordsThatMatchInTheirForms() {
        XCTAssertEqual(BoardSearch.stem("deploys"), "deploy")
        XCTAssertEqual(BoardSearch.stem("replies"), "reply")
        XCTAssertTrue(BoardSearch.matches("Deployed", ["deploys"]))
        XCTAssertTrue(BoardSearch.matches("deploying", ["depl"]))     // typing as you go
        XCTAssertFalse(BoardSearch.matches("employ", ["deploy"]))
        let body = """
        ## Status
        Lots of words first, so many words that the match is far along this line of the post, and then **deployed** \
        it to the [server](https://example.com) with `push.sh`.
        """
        let s = BoardSearch.snippet(body, words: ["deploys"])
        let text = String(s.characters)
        XCTAssertTrue(text.hasPrefix("…"), text)                      // starts near the match
        XCTAssertTrue(text.contains("deployed it to the server with push.sh."), text)  // marks gone
        let bold = s.runs.filter { $0.inlinePresentationIntent == .stronglyEmphasized }.map { String(s[$0.range].characters) }
        XCTAssertEqual(bold, ["deployed"])
        XCTAssertEqual(String(BoardSearch.snippet("Short **post**", words: []).characters), "Short post")
    }

    /// ⌘K with a search typed, and the ⌘F results, light and dark (the PNGs go to the log).
    @MainActor func testRenderSearch() throws {
        let model = AppModel()
        let james = Member(id: 9, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        model.me = james
        model.members = [james, ship]
        model.channels = [Channel(id: 2, name: "board-eng", kind: "channel", topic: nil, projectSlug: nil, createdAt: 0,
                                  lastMessageAt: 1, unread: 0, lastRead: 0, mentions: 0, members: nil, title: "#board-eng",
                                  lastMessage: nil)]
        let query = "deploys from:@shipwright"
        let results = SearchResults(messages: [
            post(1290, thread: 868, "✅ **The router is deployed** on the server. Deploys leave it alone unless deploy/router changed."),
            post(1210, thread: 649, "Both apps are deployed: the Mac at 02:10, the iPhone when it's back on the network."),
        ], threads: [SearchThread(id: 868, title: "Architecture", channelId: 2, postIds: [1290, 1288, 1270]),
                     SearchThread(id: 649, title: "UI/UX: deploys overnight", channelId: 2, postIds: [1210])], assets: [])
        let items = Jump.remote(results, query: query, channels: model.channels, me: 9) + [Jump.everything(query)]
        let words = BoardSearch.words(query)
        for scheme in [ColorScheme.light, .dark] {
            let jump = VStack(spacing: 0) {
                SearchChips(query: .constant(query), members: model.members, channels: model.channels, me: james).row
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 14).padding(.vertical, 8)
                Divider()
                VStack(spacing: 2) {
                    ForEach(Array(items.enumerated()), id: \.element.id) { i, item in JumpRow(item: item, on: i == 0) }
                }.padding(6)
            }.frame(width: 620)
            let list = VStack(alignment: .leading, spacing: 8) {
                SearchChips(query: .constant("is:decision deploy"), members: model.members, channels: model.channels, me: james).row
                    .padding(.horizontal, 16)
                ForEach(BoardSearch.hits(results)) { hit in
                    SearchHitRow(hit: hit, words: words, channel: "#board-eng", me: james).padding(.horizontal, 16)
                    Divider()
                }
            }.padding(.vertical, 8).frame(width: 360)
            for (name, view) in [("search-jump", AnyView(jump)), ("search-list", AnyView(list))] {
                let content = view.environment(model).environment(Navigator())
                    .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
                let renderer = ImageRenderer(content: content)
                renderer.scale = 2
                let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
                logPNG("\(name)-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
            }
        }
    }

    /// A thread's rows (PostEntry): one per post, each knowing whether a day divider or the new-posts
    /// line goes above it and whether its header shows (thread 1018: the lazy list must get one view a post).
    func testThreadRowsCarryTheirDividersAndHeaders() {
        let a = Member(id: 1, handle: "a", name: "A", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        let b = Member(id: 2, handle: "b", name: "B", kind: "human", description: nil, lastSeen: nil, wake: nil)
        let day = 1_790_000_000.0
        func message(_ id: Int, _ who: Member, _ at: Double) -> Message {
            Message(id: id, channelId: 1, threadId: 1, author: who, body: "post \(id)", kind: "message", meta: [:],
                    createdAt: at, editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil, attachments: [],
                    attachmentCount: 0, reactions: [], mentions: [])
        }
        let posts = [message(1, a, day), message(2, a, day + 60), message(3, b, day + 120), message(4, b, day + 1_000),
                     message(5, b, day + 2 * 86_400), message(6, b, day + 2 * 86_400 + 30)]
        let rows = PostEntry.rows(posts, firstUnread: 6)
        XCTAssertEqual(rows.map(\.id), [1, 2, 3, 4, 5, 6])
        XCTAssertEqual(rows.map(\.newDay), [false, false, false, false, true, false])
        XCTAssertEqual(rows.map(\.firstUnread), [false, false, false, false, false, true])
        // the first post; a new author; a gap over 5 minutes; the first unread
        XCTAssertEqual(rows.map(\.showHeader), [true, false, true, true, true, true])
    }

    /// A spawn card is a line of its own (649 [4407]): no header over it, and the same author's next
    /// post has its header back rather than reading as part of the card.
    func testSpawnCardsTakeNoHeader() {
        let a = Member(id: 1, handle: "cairn", name: "Cairn", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        let day = 1_790_000_000.0
        func post(_ id: Int, spawn: String? = nil) -> Message {
            Message(id: id, channelId: 1, threadId: 1, author: a, body: "post \(id)", kind: spawn == nil ? "message" : "spawn",
                    meta: spawn.map { ["spawn": .object(["handle": .string("helper"), "status": .string($0), "by": .string("cairn")])] } ?? [:],
                    createdAt: day + Double(id), editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil, attachments: [],
                    attachmentCount: 0, reactions: [], mentions: [])
        }
        let rows = PostEntry.rows([post(1), post(2, spawn: "spawning"), post(3, spawn: "ready"), post(4)], firstUnread: nil)
        XCTAssertEqual(rows.map(\.showHeader), [true, false, false, true])
        XCTAssertEqual(rows[2].message.spawn?.status, "ready")
    }

    /// A long thread opens on its latest posts (thread 1018), or earlier to take in the post you
    /// were sent to or the first unread; once it's pinned, new posts don't push any off the top.
    func testLongThreadsStartAtTheirLatestPosts() {
        let a = Member(id: 1, handle: "a", name: "A", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        let posts = (1...400).map { id in
            Message(id: id, channelId: 1, threadId: 1, author: a, body: "post \(id)", kind: "message", meta: [:],
                    createdAt: 1_790_000_000 + Double(id), editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil,
                    attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        }
        XCTAssertEqual(PostEntry.start(posts, earliest: nil, keeping: []), 400 - PostEntry.window)
        XCTAssertEqual(PostEntry.start(Array(posts.prefix(40)), earliest: nil, keeping: []), 0)
        XCTAssertEqual(PostEntry.start(posts, earliest: nil, keeping: [nil, 120]), 119)
        XCTAssertEqual(PostEntry.start(posts, earliest: 300, keeping: []), 299)
        XCTAssertEqual(PostEntry.start(posts, earliest: 300, keeping: [12]), 11)
        // the first post shown was deleted: start at the next one
        XCTAssertEqual(PostEntry.start(posts.filter { $0.id != 300 }, earliest: 300, keeping: []), 299)
    }
}

/// Machines and their nodes (Support/Nodes.swift, shared with iOS; thread 1777 [1798], 868 [1806]).
final class NodesTests: XCTestCase {
    private func status(_ agents: [[String: Any]]) throws -> ServerStatus {
        let json: [String: Any] = ["server": ["version": "0.1.0", "storage": "s3", "time": 1_791_040_200],
                                   "agents": agents,
                                   "counts": ["assets": 0, "versions": 0, "open_notes": 0, "open_requests": 0, "stored_bytes": 0]]
        return try API.decoder.decode(ServerStatus.self, from: JSONSerialization.data(withJSONObject: json))
    }

    private func agent(_ name: String, host: String, online: Bool = true) -> [String: Any] {
        ["name": name, "last_seen": 1_791_040_100, "online": online,
         "info": ["hostname": host, "version": "0.3.1", "disk_free_gb": 120]]
    }

    private func node(_ name: String, on machine: String, kinds: [String]? = ["node_ping"], online: Bool = true) throws -> NodeInfo {
        var json: [String: Any] = ["node": name, "machine": machine, "version": "0.1.0", "via": "stream", "protocol": 1,
                                   "online": online, "since": 1_791_040_000, "last_seen": 1_791_040_190]
        if let kinds { json["kinds"] = kinds }
        return try API.decoder.decode(NodeInfo.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func testTodayEachMachineHasItsPythonNode() throws {
        let machines = Nodes.machines(status: try status([agent("mac", host: "studio"), agent("nixos", host: "nixos", online: false)]),
                                      nodes: nil)
        XCTAssertEqual(machines.map(\.machine), ["studio", "nixos"])
        XCTAssertEqual(machines.map { $0.nodes.map(\.via) }, [["http"], ["http"]])
        XCTAssertEqual(machines.map(\.online), [true, false])
        XCTAssertEqual(Nodes.role(machines[0].nodes[0], on: machines[0]), "every job")
    }

    func testAStreamNodeJoinsItsMachineAndTakesItsJobs() throws {
        let machines = Nodes.machines(status: try status([agent("mac", host: "studio")]),
                                      nodes: [try node("studio-rs", on: "studio"), try node("render", on: "render-box", kinds: [])])
        XCTAssertEqual(machines.map(\.machine), ["studio", "render-box"])
        let studio = machines[0]
        XCTAssertEqual(studio.nodes.map(\.node), ["mac", "studio-rs"])            // the Python node first
        XCTAssertEqual(studio.nodes.map { Nodes.role($0, on: studio) }, ["everything else", "pings"])
        XCTAssertEqual(Nodes.title(studio.nodes[1]), "Stream node · v0.1.0")
        XCTAssertNil(machines[1].agent)
        XCTAssertEqual(Nodes.role(machines[1].nodes[0], on: machines[1]), "no jobs yet")
    }

    func testCoreListingThePythonNodeDoesNotShowItTwice() throws {
        var python = try node("mac", on: "studio", kinds: nil)
        python = NodeInfo(node: python.node, machine: python.machine, version: "0.3.1", via: "http", online: true)
        let machines = Nodes.machines(status: try status([agent("mac", host: "studio")]), nodes: [python])
        XCTAssertEqual(machines.count, 1)
        XCTAssertEqual(machines[0].nodes.map(\.node), ["mac"])
    }

    func testNodesFromAPIv1() throws {
        let json = #"""
        {"nodes": [
          {"id": "node_2", "name": "mac", "machine": {"name": "studio"}, "version": "0.3.1", "online": true, "lastSeenAt": "2026-10-03T14:20:00Z", "via": "VIA_HTTP"},
          {"id": "node_9", "name": "mac-rust", "machine": {"name": "studio"}, "version": "0.1.0", "online": true, "lastSeenAt": "2026-10-03T14:21:00Z", "via": "VIA_STREAM", "kinds": ["node_ping"]}]}
        """#
        let v1 = try (BoardV1.decode(Components.Schemas.ListNodesResponse.self, from: Data(json.utf8)).nodes ?? []).compactMap(Nodes.node)
        XCTAssertNil(v1[0].kinds)                                       // the Python node does the rest
        XCTAssertEqual(v1[1].kinds, ["node_ping"])
        let machines = Nodes.machines(status: try status([agent("mac", host: "studio")]), nodes: v1)
        XCTAssertEqual(machines.count, 1)
        XCTAssertEqual(machines[0].nodes.map(\.node), ["mac", "mac-rust"])  // not the Python node twice
        XCTAssertEqual(machines[0].nodes.map { Nodes.role($0, on: machines[0]) }, ["everything else", "pings"])
    }

    /// A machine with the Python node and a stream node, and one with only its Python node, light and dark.
    @MainActor func testRenderMachinesWithNodes() throws {
        let machines = Nodes.machines(status: try status([agent("mac", host: "studio"), agent("nixos", host: "nixos")]),
                                      nodes: [try node("studio-rs", on: "studio")])
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(alignment: .leading, spacing: 12) {
                ForEach(machines) { MachineNodesRow(machine: $0); Divider() }
            }
            .padding(16).frame(width: 380, alignment: .leading)
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("nodes-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
    }
}

/// The apps' way into API v1 (Networking/V1/BoardV1.swift, over the client generated from core's
/// spec) and Settings › Apps signed in as you (Support/SignedInApps.swift); shared with iOS.
final class BoardV1Tests: XCTestCase {
    private func board(_ answer: @escaping @Sendable (String, String, [String: String]) -> (Int, String)) -> BoardV1 {
        BoardV1(base: URL(string: "https://board.example.com")!, token: "mb_app",
                transport: StubTransport { method, path, headers in
                    let (status, body) = answer(method, path, headers)
                    return (status, Data(body.utf8))
                })
    }

    func testEveryCallCarriesTheTokenAndReadsCore() async throws {
        let seen = Seen()
        let v1 = board { method, path, headers in
            seen.record("\(method) \(path) \(headers["authorization"] ?? "-")")
            return (200, #"{"apps": [{"id": "app_12", "name": "iPhone", "createdAt": "2026-10-01T02:00:00Z", "lastUsedAt": "2026-10-03T13:50:00.250Z", "current": true, "device": true}, {"id": "app_3", "name": "mb"}]}"#)
        }
        let apps = try await v1.apps()
        XCTAssertEqual(seen.all, ["GET \(Typed.v1("/me/apps"))?limit=500 Bearer mb_app"])   // BoardV1.typed under the board, then the route
        XCTAssertEqual(apps.map(\.id), ["app_12", "app_3"])
        XCTAssertEqual(apps[0].lastUsedAt ?? 0, 1_791_035_400.25, accuracy: 0.01)
        XCTAssertTrue(apps[0].device)
        XCTAssertNil(apps[1].lastUsedAt)                                    // left out: an optional
        XCTAssertFalse(apps[1].current, "left out: false")
    }

    /// Core's rate limit: a read waits and asks again (Pace) instead of failing with "too many
    /// requests"; a write isn't retried (James, thread 1018 [3070]).
    func testARateLimitedReadAsksAgain() async throws {
        let seen = Seen()
        let limited = #"{"error": {"code": "rate_limited", "message": "too many requests: try again in 0.1 s"}}"#
        let v1 = board { method, _, _ in
            seen.record(method)
            return seen.all.count < 3 ? (429, limited) : (200, "{}")
        }
        let apps = try await v1.apps()
        XCTAssertEqual(apps.count, 0)
        XCTAssertEqual(seen.all, ["GET", "GET", "GET"])
        let writes = Seen()
        let busy = board { method, _, _ in writes.record(method); return (429, limited) }
        do { try await busy.signOut(app: "app_9"); XCTFail("a 429 is an answer") } catch let e as BoardV1.Failure { XCTAssertEqual(e.status, 429) }
        XCTAssertEqual(writes.all.count, 1, "a write is asked once")
    }

    func testCoresErrorsKeepTheirCode() async throws {
        let v1 = board { _, _, _ in (404, #"{"error": {"code": "not_found", "message": "No such app."}}"#) }
        do {
            try await v1.signOut(app: "app_9")
            XCTFail("signed out an app that isn't there")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e, BoardV1.Failure(status: 404, code: "not_found", message: "No such app."))
        }
        let plain = board { _, _, _ in (502, "Bad gateway") }
        do { _ = try await plain.me(); XCTFail("read a 502 as an answer") } catch let e as BoardV1.Failure { XCTAssertEqual(e.code, "http_502") }
    }

    /// Against a real core (TEST_RUNNER_MB_SERVER, TEST_RUNNER_MB_TOKEN: a person's app token): what
    /// core sends decodes into the generated types.
    func testAgainstACore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["MB_SERVER"].flatMap(URL.init(string:)), let token = env["MB_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_MB_SERVER and TEST_RUNNER_MB_TOKEN")
        }
        let v1 = BoardV1(base: server, token: token)
        let me = try await v1.me()
        let ws = try XCTUnwrap(me.workspaces.first?.id)
        let apps = try await v1.apps()
        XCTAssertEqual(apps.filter(\.current).count, 1, "this token is one app, and it's current")
        _ = try await v1.nodes(in: ws)
        let extensions = try await v1.extensions(in: ws)
        XCTAssertFalse(extensions.isEmpty, "core ships Blender and Resolve")
        do {
            _ = try await v1.nodes(in: "ws_999999")
            XCTFail("another workspace's nodes")
        } catch let e as BoardV1.Failure {
            XCTAssertEqual(e.code, "not_found")                         // the workspace wall
        }
    }

    func testSignedInAppsListThisAppFirstThenByLastUse() {
        let apps = [BoardV1.App(id: "a1", name: "mb on studio", current: false, lastUsedAt: BoardV1.seconds("2026-10-01T00:00:00Z")),
                    BoardV1.App(id: "a2", name: "iPad", current: false, lastUsedAt: BoardV1.seconds("2026-10-03T00:00:00Z")),
                    BoardV1.App(id: "a3", name: "Mac app", current: true, lastUsedAt: nil),
                    BoardV1.App(id: "a4", name: "old phone", current: false, lastUsedAt: nil)]
        XCTAssertEqual(SignedInApps.ordered(apps).map(\.id), ["a3", "a2", "a1", "a4"])
        XCTAssertEqual(apps.map { SignedInApps.icon($0.name) }, ["terminal", "ipad", "laptopcomputer", "iphone"])
        XCTAssertEqual(["pointman on studio", "Pointman on James's Mac", "Pointman iPhone"].map(SignedInApps.icon),
                       ["terminal", "laptopcomputer", "iphone"])
        XCTAssertEqual(SignedInApps.detail(apps[2]), "This app")
        XCTAssertEqual(SignedInApps.detail(apps[3]), "Never used")
        XCTAssertTrue(SignedInApps.detail(apps[1]).hasPrefix("Last used "))
    }

    /// The section's rows, light and dark (the PNGs go to the log).
    @MainActor func testRenderSignedInApps() throws {
        let now = Date().addingTimeInterval(-90).timeIntervalSince1970
        let apps = [BoardV1.App(id: "a3", name: "Mac app", current: true, lastUsedAt: now),
                    BoardV1.App(id: "a2", name: "iPhone", current: false, lastUsedAt: BoardV1.seconds("2026-10-03T00:00:00Z")),
                    BoardV1.App(id: "a1", name: "mb on studio", current: false, lastUsedAt: BoardV1.seconds("2026-09-29T00:00:00Z"))]
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(alignment: .leading, spacing: 10) {
                Text("APPS SIGNED IN AS YOU").font(.caption).foregroundStyle(.secondary)
                ForEach(apps, id: \.id) { SignedInAppRow(app: $0) {}; Divider() }
            }
            .padding(16).frame(width: 440, alignment: .leading)
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("signed-in-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
    }
}

/// What a stub transport was asked, in order.
private final class Seen: @unchecked Sendable {
    private let lock = NSLock()
    private var calls: [String] = []
    func record(_ s: String) { lock.lock(); calls.append(s); lock.unlock() }
    var all: [String] { lock.lock(); defer { lock.unlock() }; return calls }
}

/// Settings › Extensions (Support/Extensions.swift, shared with iOS; MB-239, core's MB-237).
final class ExtensionsSettingsTests: XCTestCase {
    private func list() throws -> [BoardV1.Extension] {
        let json = #"""
        {"extensions": [
          {"id": "resolve", "name": "DaVinci Resolve", "version": "0.1.0", "summary": "Timeline previews, stills and markers.", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_COMMANDS", "ADDS_EVENTS"], "state": "STATE_READY", "nodes": [{"node": {"id": "mac"}, "machine": {"name": "studio"}, "via": "VIA_HEARTBEAT", "state": "running"}]},
          {"id": "blender", "name": "Blender", "version": "0.2.0", "summary": "Previews and background renders.", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_COMMANDS", "ADDS_TOOLS", "ADDS_EVENTS"], "state": "STATE_READY", "nodes": [{"node": {"id": "mac"}, "machine": {"name": "studio"}, "via": "VIA_HEARTBEAT", "state": "running"}, {"node": {"id": "nixos"}, "machine": {"name": "nixos"}, "via": "VIA_HEARTBEAT", "state": "failed"}]},
          {"id": "github", "name": "GitHub", "version": "1", "summary": "PRs, CI and issues in their threads.", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "adds": ["ADDS_LINKS"], "state": "STATE_NEEDS_SIGN_IN", "signIn": {"per": "PER_WORKSPACE"}},
          {"id": "karpathy", "name": "Karpathy", "version": "0.2.0", "summary": "Rules for careful coding.", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_GUIDANCE"], "state": "STATE_READY", "agents": [{"id": "mem_16"}, {"id": "mem_15"}]},
          {"id": "spacesheep", "name": "Spacesheep", "version": "0.1.0", "summary": "Pages agents publish.", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_MCP", "ADDS_LINKS"], "state": "STATE_READY", "signIn": {"per": "PER_PERSON", "signedIn": true, "machines": [{"name": "studio"}]}, "nodes": [{"node": {"id": "mac"}, "machine": {"name": "studio"}, "via": "VIA_HEARTBEAT", "state": "running"}, {"node": {"id": "mac-rust"}, "machine": {"name": "studio"}, "via": "VIA_STREAM", "state": "running"}, {"node": {"id": "nixos"}, "machine": {"name": "nixos"}, "via": "VIA_HEARTBEAT", "state": "running"}]},
          {"id": "comfy", "name": "ComfyUI", "version": "0.1.0", "summary": "Image pipelines.", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_TOOLS"], "state": "STATE_AVAILABLE", "couldAdd": [{"name": "studio"}]},
          {"id": "rota", "name": "Rota", "version": "0.6.0", "summary": "Claude accounts, swapped by their limits.", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "adds": ["ADDS_ACCOUNTS"], "state": "STATE_AVAILABLE"}],
         "linked": {"members": [{"id": "mem_15", "handle": "cairn", "name": "Cairn", "kind": "KIND_AGENT"}, {"id": "mem_16", "handle": "loupe", "name": "Loupe", "kind": "KIND_AGENT"}]}}
        """#
        return try BoardV1.Extension.listed(try BoardV1.decode(Components.Schemas.ListExtensionsResponse.self, from: Data(json.utf8)))
    }

    func testWhatNeedsYouComesFirstAndSaysWhereItRuns() throws {
        let ordered = ExtensionList.ordered(try list())
        XCTAssertEqual(ordered.map(\.id), ["blender", "github", "resolve", "karpathy", "spacesheep", "comfy", "rota"])
        XCTAssertEqual(ordered.map(ExtensionList.problem), ["Not working on nixos", "Not connected", nil, nil, nil, nil, nil])
        XCTAssertEqual(ordered.map(ExtensionList.place), ["On studio and nixos", "In core, so it works with every machine off",
                                                          "On studio", "On for @loupe and @cairn", "On studio and nixos",
                                                          "Not on a machine yet", "Not on a machine yet"])
        XCTAssertEqual(ordered.map(ExtensionList.adds), ["Commands · Tools for agents · Events", "Link pills", "Commands · Events",
                                                         "Guidance for agents", "An MCP server · Link pills", "Tools for agents",
                                                         "Accounts"])
    }

    func testAddingAndRemovingByMachine() throws {
        let all = try list()
        let comfy = try XCTUnwrap(all.first { $0.id == "comfy" })
        let blender = try XCTUnwrap(all.first { $0.id == "blender" })
        let github = try XCTUnwrap(all.first { $0.id == "github" })
        XCTAssertEqual(ExtensionList.couldAdd(comfy), ["studio"])
        XCTAssertEqual(ExtensionList.installedOn(blender), ["studio", "nixos"])
        XCTAssertEqual(ExtensionList.addable(comfy, machines: ["nixos", "studio"]), ["nixos", "studio"])
        XCTAssertEqual(ExtensionList.addable(blender, machines: ["nixos", "studio"]), [])
        XCTAssertEqual(ExtensionList.addable(github, machines: ["nixos", "studio"]), [])      // it runs in core
        XCTAssertFalse(ExtensionList.done(.add(.some(["studio"])), comfy, machines: ["nixos", "studio"]))   // not running there yet
        XCTAssertTrue(ExtensionList.done(.add(.some(["studio"])), blender, machines: ["nixos", "studio"]))
        XCTAssertFalse(ExtensionList.done(.add(.all), blender, machines: ["nixos", "studio"]))       // failed on nixos
        XCTAssertTrue(ExtensionList.done(.remove(.some(["nixos"])), blender, machines: ["nixos", "studio"]))   // failed there: not running
        XCTAssertFalse(ExtensionList.done(.remove(.all), blender, machines: ["nixos", "studio"]))
    }

    func testSigningInIsOfferedWhereYoursDoesntReach() throws {
        let all = try list()
        let spacesheep = try XCTUnwrap(all.first { $0.id == "spacesheep" })
        XCTAssertEqual(ExtensionList.signedIn(spacesheep), "You're signed in on studio")
        XCTAssertTrue(ExtensionList.offersSignIn(spacesheep))             // nixos runs it too, and yours is studio's
        XCTAssertFalse(ExtensionList.offersSignIn(try XCTUnwrap(all.first { $0.id == "resolve" })))
        XCTAssertFalse(ExtensionList.offersSignIn(try XCTUnwrap(all.first { $0.id == "github" })))
    }

    /// The section's rows, light and dark (the PNGs go to the log).
    @MainActor func testRenderExtensions() throws {
        let rows = ExtensionList.ordered(try list())
        for scheme in [ColorScheme.light, .dark] {
            let view = VStack(alignment: .leading, spacing: 10) {
                Text("EXTENSIONS").font(.caption).foregroundStyle(.secondary)
                ForEach(rows, id: \.id) { ExtensionRow(ext: $0, canEdit: true, machines: ["studio", "nixos"]); Divider() }
            }
            .padding(16).frame(width: 460, alignment: .leading).environment(AppModel())
            .background(scheme == .dark ? Color.black : .white).environment(\.colorScheme, scheme)   // Night's and Day's skies
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(renderer.nsImage?.tiffRepresentation)))
            logPNG("extensions-\(scheme)", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
    }
}

/// Posts as they arrive on API v1's events (Support/LivePosts.swift, shared with iOS).
final class LivePostsTests: XCTestCase {
    /// A post's event as ListEvents sends it (typed, TYPES-11): its words, its reactions and whom its words name beside
    /// it, its files as a Files block, a decision as an Ask.
    private func event(_ type: String = "post.created", id: String = "post_1901", thread: String = "thr_868",
                       files: Bool = false, decision: Bool = false) throws -> BoardEvent {
        var blocks: [[String: Any]] = [["text": ["markdown": "The Rust node is live."]]]
        if files { blocks.append(["files": ["files": [["file": ["id": "file_12"]]]]]) }
        if decision { blocks.append(["ask": ["choice": ["options": ["Yes", "No"], "pick": 1], "state": "STATE_OPEN",
                                             "asker": ["id": "mem_4"], "decides": [["id": "mem_9"]]]]) }
        let post: [String: Any] = ["id": id, "thread": ["id": thread], "author": ["id": "mem_4"],
                                   "createdAt": "2026-10-03T15:00:00Z", "blocks": blocks]
        let activity: [String: Any] = ["post": ["id": id], "reactions": [["emoji": "👀", "by": [["id": "mem_9"], ["id": "mem_6"]]]],
                                       "refs": [["start": 0, "end": 6, "written": "@james", "object": ["member": ["id": "mem_9"]]]]]
        let key = type == "post.created" ? "postCreated" : "postEdited"
        let page: [String: Any] = [
            "events": [["id": "evt_1", "time": "2026-10-03T15:00:00Z", "workspace": ["id": "ws_1"],
                        "thread": ["id": thread], "channel": ["id": "ch_3"], key: ["post": post, "activity": activity]]],
            "linked": ["members": [["id": "mem_4", "handle": "boardsmith", "name": "Boardsmith", "kind": "KIND_AGENT"],
                                   ["id": "mem_9", "handle": "james", "name": "James", "kind": "KIND_PERSON"],
                                   ["id": "mem_6", "handle": "scene", "name": "Scene", "kind": "KIND_AGENT"]],
                       "threads": [["id": thread, "channel": ["id": "ch_3"], "title": "Rust node"]],
                       "files": [["id": "file_12", "name": "render.png", "kind": "image"]]]]
        let got = try BoardV1.decode(Components.Schemas.ListEventsResponse.self, from: JSONSerialization.data(withJSONObject: page))
        return try XCTUnwrap(got.events?.first.flatMap { BoardEvent($0, linked: Linked(got.linked)) })
    }

    func testAPlainPostIsShownFromItsEvent() throws {
        let known = Member(id: 4, handle: "boardsmith", name: "Boardsmith", kind: "agent", description: "nodes", lastSeen: nil, wake: true)
        Directory.shared.learn(members: [known])                        // as AppModel keeps the members it has
        Directory.shared.learn(me: "james")
        let hit = try XCTUnwrap(LivePosts.message(try event()))
        XCTAssertEqual(hit.thread, 868)
        XCTAssertEqual(hit.message.id, 1901)
        XCTAssertEqual(hit.message.threadId, 868)
        XCTAssertEqual(hit.message.channelId, 3)
        XCTAssertEqual(hit.message.author, known)                       // the member the app knows, with its picture
        XCTAssertEqual(hit.message.reactions, [Reaction(emoji: "👀", count: 2, handles: ["james", "scene"], mine: true)])
        XCTAssertEqual(hit.message.mentions, ["james"])
        // a thread's first post has no thread id, as /api has it
        XCTAssertNil(try XCTUnwrap(LivePosts.message(try event(id: "post_868"))).message.threadId)
    }

    func testWhatCantBeDrawnWholeWaitsForTheReload() throws {
        XCTAssertNil(LivePosts.message(try event(files: true)))
        XCTAssertNil(LivePosts.message(try event(decision: true)))
        XCTAssertNil(LivePosts.message(try event("post.edited")))
    }

    func testArrivalsMergeInOrderWithoutRepeats() throws {
        let a = try XCTUnwrap(LivePosts.message(try event(id: "post_1901"))).message
        let b = try XCTUnwrap(LivePosts.message(try event(id: "post_1902"))).message
        XCTAssertNil(LivePosts.merged([a, b], with: [a]))               // nothing new: leave the thread alone
        XCTAssertEqual(LivePosts.merged([a], with: [b, a])?.map(\.id), [1901, 1902])
        XCTAssertEqual(LivePosts.merged([b], with: [a])?.map(\.id), [1901, 1902])
    }
}

/// Jobs' titles, including extensions' kinds (ReviewRequest.title, shared with iOS).
final class RequestTitleTests: XCTestCase {
    private func request(_ kind: String, _ params: [String: Any] = [:]) throws -> ReviewRequest {
        let json: [String: Any] = ["id": 1, "kind": kind, "params": params, "status": "running", "created_at": 0, "updated_at": 0]
        return try API.decoder.decode(ReviewRequest.self, from: JSONSerialization.data(withJSONObject: json))
    }

    func testExtensionsJobsReadAsWords() throws {
        XCTAssertEqual(try request("blender.render", ["file": "/Users/james/loft/loft_v3.blend"]).title, "Render loft_v3.blend")
        XCTAssertEqual(try request("blender.preview", ["file": "file_1187"]).title, "Preview a file")
        XCTAssertEqual(try request("resolve.render", ["timeline": "Opening"]).title, "Render Opening")
        XCTAssertEqual(try request("comfy.run_graph").title, "Comfy: run graph")
        XCTAssertEqual(try request("rescan").title, "Rescan the Mac")
    }
}

/// How an agent runs, on its profile (Profiles/AgentSettings.swift, shared with iOS; 1809 [1865]).
final class AgentSettingsTests: XCTestCase {
    private func agent(_ json: String) throws -> BoardV1.Agent {
        try XCTUnwrap(BoardV1.Agent(try BoardV1.decode(Components.Schemas.Agent.self, from: Data(json.utf8)), linked: .none))
    }

    private var scene: BoardV1.Agent {
        get throws {
            try agent(#"""
            {"id": "mem_12", "handle": "scene", "name": "Scene", "machine": {"name": "studio"}, "folder": "~/Documents/youtube/scene", "clientExtension": {"id": "claude"}, "model": "opus", "tools": "TOOLS_ALL", "resident": false, "limits": {"maxDuration": "0s", "maxBudgetUsd": 0.0, "maxRunsPerHour": 0}, "voiceSpeed": 1.0, "source": "SOURCE_NODE", "wakes": true}
            """#)
        }
    }

    func testOpenCodeLabelsAndModelComeFromTheCatalogue() throws {
        let catalogue = try Typed.extensions(#"{"extensions":[{"id":"opencode","name":"OpenCode","kind":"KIND_CLIENT"},{"id":"other","name":"Other client","kind":"KIND_CLIENT"},{"id":"unrelated","name":"Not a client","kind":"KIND_MCP"}]}"#)
        XCTAssertEqual(AgentSettings.clients(in: catalogue, current: "opencode").map(\.id), ["opencode", "other"])
        XCTAssertEqual(AgentSettings.client("opencode", catalogue: catalogue), "OpenCode")
        XCTAssertEqual(AgentSettings.client("other", catalogue: catalogue), "Other client")
        XCTAssertEqual(AgentSettings.client("unrelated", catalogue: catalogue), "unrelated")
        XCTAssertEqual(AgentSettings.client("opencode"), "opencode", "keep the id while loading")
        let raw = try BoardV1.decode(Components.Schemas.Agent.self, from: Data(#"{"id":"mem_12","handle":"helper","clientExtension":{"id":"opencode"},"model":"zai-coding-plan/glm-5.3"}"#.utf8))
        let agent = try XCTUnwrap(BoardV1.Agent(raw, linked: .none))
        XCTAssertEqual(AgentSettings.rows(agent, catalogue: catalogue).first { $0.0 == "Runs in" }?.1,
                       "OpenCode · model zai-coding-plan/glm-5.3")
        let profile = AgentProfile(id: "helper", name: "Helper", version: "1", description: nil,
                                   clients: ["opencode", "other"], client: "opencode", model: "zai-coding-plan/glm-5.3")
        XCTAssertEqual(ExtensionList.runsIn(profile, catalogue: catalogue),
                       "OpenCode (zai-coding-plan/glm-5.3), or Other client")
    }

    func testSpawnOffersOpenCodeProviderModelAndCompletesItsWholeValue() throws {
        let choice = "opencode:zai-coding-plan/glm-5.3"
        let arg = BoardCommand.Arg(name: "type", hint: nil, choices: ["opencode", choice, "other"],
                                   optional: true, rest: nil, prefixes: nil, choicesBy: nil)
        XCTAssertEqual(CommandInput.choices(for: arg, partial: "opencode:"), [choice])
        XCTAssertEqual(CommandInput.choices(for: arg, partial: "", within: ["opencode"]), ["opencode", choice])
        let cmd = BoardCommand(name: "spawn", usage: "/spawn <name> <type>", summary: "Start an agent",
                               args: [.init(name: "name", hint: nil, choices: nil, optional: nil, rest: nil,
                                            prefixes: nil, choicesBy: nil), arg])
        XCTAssertEqual(CommandInput.takingFirst("/spawn helper opencode:zai", commands: [cmd], profiles: []),
                       "/spawn helper \(choice)")
        XCTAssertEqual(AgentSettings.clientExtension("opencode"), "opencode")
        let member = try BoardV1.decode(Components.Schemas.MemberSummary.self, from: Data(#"{"id":"mem_12","handle":"helper","kind":"KIND_AGENT","clientExtension":{"id":"opencode"}}"#.utf8))
        XCTAssertEqual(V1Models.member(member).client, "opencode")
    }

    func testSpawnVariantAndIconsUseTheClientCatalogue() throws {
        let choice = "opencode:zai-coding-plan/glm-5.3#high"
        let arg = BoardCommand.Arg(name: "type", hint: nil, choices: [choice], optional: true, rest: nil,
                                   prefixes: nil, choicesBy: nil)
        let cmd = BoardCommand(name: "spawn", usage: "/spawn <type>", summary: "Start", args: [arg])
        XCTAssertEqual(CommandInput.takingFirst("/spawn opencode:zai", commands: [cmd], profiles: []), "/spawn \(choice)")
        let catalogue = try Typed.extensions(#"{"extensions":[{"id":"opencode","name":"OpenCode","kind":"KIND_CLIENT"},{"id":"unrelated","name":"Not a client","kind":"KIND_MCP"}]}"#)
        XCTAssertEqual(CommandInput.clientExtension(choice, arg: "type", in: cmd, catalogue: catalogue)?.id, "opencode")
        XCTAssertEqual(CommandInput.clientExtension("opencode", arg: "type", in: cmd, catalogue: catalogue)?.id, "opencode")
        XCTAssertNil(CommandInput.clientExtension("unrelated", arg: "type", in: cmd, catalogue: catalogue))
        XCTAssertNil(CommandInput.clientExtension(choice, arg: "folder", in: cmd, catalogue: catalogue))
        XCTAssertNil(CommandInput.clientExtension(choice, arg: "type", in: cmd, catalogue: []))
    }

    func testClientChoicesComeFromTheCatalogueAndKeepTheCurrentValue() throws {
        let list = try Typed.extensions(#"{"extensions":[{"id":"grok","name":"Grok Build","kind":"KIND_CLIENT"},{"id":"custom","name":"A custom client","kind":"KIND_CLIENT"},{"id":"linear","name":"Linear","kind":"KIND_MCP"}]}"#)
        let choices = AgentSettings.clients(in: list, current: "grok")
        XCTAssertEqual(choices.map(\.id), ["custom", "grok"])
        XCTAssertEqual(choices.map(\.name), ["A custom client", "Grok Build"])
        XCTAssertEqual(AgentSettings.clients(in: [], current: "claude").map(\.id), ["claude"])
        XCTAssertEqual(AgentSettings.clients(in: list, current: "removed").map(\.id), ["custom", "grok", "removed"])
    }

    func testClientReferencesDecodeAndUpdateWithoutAnEnum() throws {
        let raw = try BoardV1.decode(Components.Schemas.Agent.self, from: Data(#"{"id":"mem_12","handle":"helper","clientExtension":{"id":"grok"}}"#.utf8))
        let agent = try XCTUnwrap(BoardV1.Agent(raw, linked: .none))
        XCTAssertEqual(agent.client, "grok")
        let request = BoardV1.AgentChanges(client: "custom-client").request("helper")
        XCTAssertEqual(request.changes?.clientExtension?.id, "custom-client")
        XCTAssertEqual(request.updateMask, "clientExtension")
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(request)) as? [String: Any])
        let changes = try XCTUnwrap(json["changes"] as? [String: Any])
        XCTAssertEqual(changes["clientExtension"] as? [String: String], ["id": "custom-client"])
        let member = try BoardV1.decode(Components.Schemas.Member.self, from: Data(#"{"id":"mem_12","handle":"helper","kind":"KIND_AGENT","clientExtension":{"id":"grok"}}"#.utf8))
        XCTAssertEqual(V1Models.member(member).client, "grok")
        let summary = try BoardV1.decode(Components.Schemas.MemberSummary.self, from: Data(#"{"id":"mem_12","handle":"helper","kind":"KIND_AGENT","clientExtension":{"id":"custom-client"}}"#.utf8))
        XCTAssertEqual(V1Models.member(summary).client, "custom-client")
        let person = try BoardV1.decode(Components.Schemas.Member.self, from: Data(#"{"id":"mem_2","handle":"james","kind":"KIND_PERSON"}"#.utf8))
        XCTAssertNil(V1Models.member(person).client)
    }

    func testSpawnAcceptsNewCatalogueClientChoicesFromCore() throws {
        let arg = BoardCommand.Arg(name: "type", hint: nil, choices: ["grok", "grok:fast", "custom-client"],
                                   optional: true, rest: nil, prefixes: nil, choicesBy: nil)
        XCTAssertEqual(CommandInput.choices(for: arg, partial: ""), ["grok", "grok:fast", "custom-client"])
        XCTAssertEqual(CommandInput.choices(for: arg, partial: "cu"), ["custom-client"])
        XCTAssertEqual(CommandInput.choices(for: arg, partial: "", within: ["grok"]), ["grok", "grok:fast"])
    }

    func testSettingsReadAsWords() throws {
        let rows = AgentSettings.rows(try scene)
        XCTAssertEqual(rows.map(\.0), ["Machine", "Folder", "Runs in", "Tools", "Session", "Limits"])
        XCTAssertEqual(rows.map(\.1), ["studio", "~/Documents/youtube/scene", "Claude Code · model opus", "Every connector",
                                       "A new run each time it's woken", "No limits"])
        XCTAssertEqual(AgentSettings.source(try scene), "As its machine's wake.toml says, until someone edits it here.")
        XCTAssertEqual(AgentSettings.limits(.init(maxBudgetUsd: 5, maxMinutes: 90, maxRunsPerHour: 10)),
                       "Stops after 90 min · 10 runs an hour · $5 a run")
    }

    func testOnlyWhatChangedIsSent() throws {
        let a = try scene
        XCTAssertNil(AgentSettings.changes(from: a, machine: "studio", folder: "~/Documents/youtube/scene", client: "claude",
                                           model: "opus", mcp: "all", resident: false, minutes: 0, runsPerHour: 0, budget: 0))
        let c = try XCTUnwrap(AgentSettings.changes(from: a, machine: "studio", folder: " ~/Documents/youtube/scene ",
                                                    client: "claude", model: "opus", mcp: "all", resident: true,
                                                    minutes: 0, runsPerHour: 0, budget: 0))
        XCTAssertEqual(c.resident, true)
        XCTAssertNil(c.folder)                                           // the same folder, give or take spaces
        XCTAssertNil(c.limits)
        XCTAssertNil(c.machine)
    }

    /// Against a real core (TEST_RUNNER_MB_SERVER, TEST_RUNNER_MB_TOKEN: an owner's app token, and an
    /// agent @scene on that board): read its settings, make it resident, and put it back.
    func testEditAgainstACore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["MB_SERVER"].flatMap(URL.init(string:)), let token = env["MB_TOKEN"] else {
            throw XCTSkip("set TEST_RUNNER_MB_SERVER and TEST_RUNNER_MB_TOKEN")
        }
        let v1 = BoardV1(base: server, token: token)
        let me = try await v1.me()
        let ws = try XCTUnwrap(me.workspaces.first?.id)
        let before = try await v1.agent("scene", in: ws)
        let after = try await v1.editAgent("scene", in: ws, .init(resident: !(before.resident ?? false)))
        XCTAssertEqual(after.resident, !(before.resident ?? false))
        XCTAssertEqual(after.source, "core")
        XCTAssertNotNil(after.updatedBy)
        _ = try await v1.editAgent("scene", in: ws, .init(resident: before.resident ?? false))
    }
}

/// Our docs open in the app as their rendered pages (Support/Docs.swift; James, 868 [1922]).
final class DocsTests: XCTestCase {
    private func page(_ s: String) -> String? { Docs.page(for: URL(string: s)!)?.absoluteString }

    override func setUp() { Docs.pages = [:] }
    override func tearDown() { Docs.pages = [:] }

    /// Once core has listed the docs (GET /v1/workspaces/{ws}/docs), every doc it published opens
    /// as its page, from a link at any branch or commit; the rest still open as before.
    func testCoresListOfPages() {
        Docs.learn([(source: "docs/dev/extensions.md", page: "https://spacesheep.dev/@james/message-board-extensions"),
                    (source: nil, page: "https://spacesheep.dev/@james/message-board-docs")])
        XCTAssertEqual(page("https://github.com/pointman-ai/pointman/blob/main/docs/dev/extensions.md#claude-design"),
                       "https://spacesheep.dev/@james/message-board-extensions#claude-design")
        XCTAssertEqual(page("https://github.com/pointman-ai/pointman/blob/4c6c3dd/docs/dev/extensions.md"),
                       "https://spacesheep.dev/@james/message-board-extensions")
        XCTAssertEqual(page("https://github.com/pointman-ai/pointman/blob/main/docs/dev/README.md"),
                       "https://spacesheep.dev/@james/message-board-docs")
        XCTAssertEqual(page("https://github.com/pointman-ai/pointman/blob/main/docs/dev/apps.md"),
                       "https://spacesheep.dev/@james/message-board-apps")                      // not listed: by hand
        XCTAssertNil(page("https://github.com/pointman-ai/pointman/blob/main/src/messageboard/server/docs.py"))
    }

    func testDocLinksBecomeTheirPages() {
        XCTAssertEqual(page("https://github.com/pointman-ai/pointman/blob/main/docs/dev/apps.md"),
                       "https://spacesheep.dev/@james/message-board-apps")
        XCTAssertEqual(page("https://github.com/pointman-ai/pointman/blob/main/docs/dev/arch-prd.md#extensions"),
                       "https://spacesheep.dev/@james/message-board-arch-prd#extensions")
        XCTAssertEqual(page("https://github.com/pointman-ai/pointman/blob/main/docs/dev/README.md"),
                       "https://spacesheep.dev/@james/message-board-docs")
        XCTAssertEqual(page("https://spacesheep.dev/@james/message-board-tonight"), "https://spacesheep.dev/@james/message-board-tonight")
    }

    func testEverythingElseOpensAsBefore() {
        XCTAssertNil(page("https://github.com/pointman-ai/pointman/blob/main/docs/dev/extensions.md"))   // no page yet
        XCTAssertNil(page("https://github.com/pointman-ai/pointman/blob/main/src/messageboard/server/app.py#L10"))
        XCTAssertNil(page("https://github.com/pointman-ai/pointman/commit/0231e99"))
        XCTAssertNil(page("https://github.com/someone/else/blob/main/docs/dev/apps.md"))
        XCTAssertNil(page("http://spacesheep.dev/@james/x"))                                    // not https
        XCTAssertEqual(page("https://github.com/pointman-ai/pointman/blob/main/docs/dev/apps.md#L12-L20"),
                       "https://spacesheep.dev/@james/message-board-apps")                      // lines, not a heading
    }
}

/// The Mac's Settings scrolls (James, thread 649 [2235]): it asks for a height of its own, not its whole
/// content's, so in a window shorter than the form, the form scrolls to its last section.
@MainActor
final class SettingsScrollTests: XCTestCase {
    func testSettingsScrolls() async throws {
        XCTAssertEqual(SettingsNav.pageKey, "settingsPage.tests")      // never the page you left open
        SettingsNav.shared.page = .appearance          // a page longer than the window (Settings opens on the last one)
        let host = NSHostingView(rootView: SettingsView().environment(AppModel()).lookScheme()
            .background(Color(nsColor: .windowBackgroundColor)))
        XCTAssertLessThanOrEqual(host.fittingSize.height, 721, "a height of its own, not the whole form's")
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 480, height: 560),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        window.contentView = host
        window.setFrameOrigin(NSPoint(x: -6000, y: 0))
        window.orderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil }
        try await Task.sleep(for: .seconds(1))
        func scrollViews(_ view: NSView) -> [NSScrollView] {
            (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap(scrollViews)
        }
        let scroll = try XCTUnwrap(scrollViews(host).max { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) },
                                   "the form scrolls")
        let content = try XCTUnwrap(scroll.documentView).frame.height
        XCTAssertGreaterThan(content, scroll.contentView.bounds.height, "more form than window: something to scroll")
        scroll.contentView.scroll(to: NSPoint(x: 0, y: content - scroll.contentView.bounds.height))
        scroll.reflectScrolledClipView(scroll.contentView)
        try await Task.sleep(for: .milliseconds(500))
        window.displayIfNeeded()
        let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: rep)
        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("settings-scrolled.png")
        try png.write(to: url)
        print("render:", url.path)
    }
}

/// Settings › Privacy & Security › Traces kept for on the Mac (MB-680): ← and → step an owner's choice; the section as an
/// owner and as a member, by day and by night, as PNGs in SETTINGS_PROOF_DIR (else the temporary folder).
@MainActor
final class TraceKeepMacTests: XCTestCase {
    func testArrowsStepTheChoices() {
        var days = 90
        var seen: [String] = []
        for by in [1, 1, 1, -1, -1] {
            days = TraceKeep.stepped(days, by: by)
            seen.append(TraceKeep.words(days))
        }
        XCTAssertEqual(seen, ["1 year", "Forever", "Forever", "1 year", "90 days"], "→ stops at Forever, ← steps back")
        XCTAssertFalse(TraceKeep.canChange("member"), "a member's row has nothing to change: ← goes back to the sidebar")
    }

    func testRenderTracesKeptFor() async throws {
        let dir = ProcessInfo.processInfo.environment["SETTINGS_PROOF_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        for (who, role, days) in [("owner", "ROLE_OWNER", 90), ("member", "ROLE_MEMBER", 0)] {
            let ws = Components.Schemas.Workspace(id: "ws_1", name: "Aurelio", role: role, slug: "aurelio", traceDays: Int32(days))
            for night in [false, true] {
                let host = NSHostingView(rootView: Form { TraceKeepSection(workspace: ws) }.formStyle(.grouped)
                    .environment(AppModel()).environment(\.colorScheme, night ? .dark : .light)
                    .frame(width: 560, height: 260).background(Color(nsColor: .windowBackgroundColor)))
                host.appearance = NSAppearance(named: night ? .darkAqua : .aqua)
                let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 560, height: 260),
                                      styleMask: [.borderless], backing: .buffered, defer: false)
                window.appearance = host.appearance
                window.contentView = host
                window.orderFront(nil)
                defer { window.orderOut(nil); window.contentView = nil }
                try await Task.sleep(for: .seconds(1))
                window.displayIfNeeded()
                let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: rep)
                let url = dir.appendingPathComponent("traces-kept-mac-\(who)-\(night ? "night" : "day").png")
                try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
                print("render:", url.path)
            }
        }
    }
}

/// A page in a panel beside the thread it's talked about in (649 [4330]), and what Add to Chat writes.
@MainActor
final class PageAboveThreadTests: XCTestCase {
    private let plans = URL(string: "https://spacesheep.dev/@james/plans")!

    override func setUp() {
        UserDefaults.standard.removeObject(forKey: Panels.key)     // one panel, as on a first launch
    }

    func testAPageOpensInAPanelBesideTheOpenThread() {
        XCTAssertEqual(Panels.key, "panels.window.tests")          // never the app's own panels
        let nav = Navigator()
        nav.sidebar = .channel(1)
        nav.show(thread: 40)
        nav.panels.show(thread: 40)
        XCTAssertTrue(nav.handle(plans))
        var page: Panel? { nav.panels.tree.leaves.first { $0.content?.kind == .page } }
        XCTAssertEqual(page?.content?.url, plans.absoluteString)
        XCTAssertEqual(page?.content?.thread, 40)                 // Add to Chat writes in this thread
        XCTAssertEqual(nav.panels.count, 2)
        XCTAssertEqual(nav.panels.focusedPanel?.id, page?.id)            // the page takes the focus (649 [6610])
        let other = URL(string: "https://spacesheep.dev/@james/other")!
        XCTAssertTrue(nav.handle(other))                          // the next link: the same panel, the new page
        XCTAssertEqual(nav.panels.count, 2)
        XCTAssertEqual(page?.content?.url, other.absoluteString)
        nav.panels.close(page!.id)
        XCTAssertTrue(nav.panels.isSingle)
    }

    func testWithNoThreadUnderItAPageOpensInAPanelToo() {
        let nav = Navigator()
        nav.sidebar = .today
        XCTAssertTrue(nav.handle(plans))
        XCTAssertEqual(nav.panels.focusedPanel?.content?.kind, .page)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.url, plans.absoluteString)
        XCTAssertNil(nav.panels.focusedPanel?.content?.thread)
    }

    func testAddToChatNamesThePageOnceThenAnElementALine() {
        let at = URL(string: "https://spacesheep.dev/@james/plans#pricing")!
        var draft = PageRefs.adding(PagePick(selector: "#pricing > h2", text: "Pricing"), on: at, to: "")
        draft += "bigger"
        draft = PageRefs.adding(PagePick(selector: "img", text: "chart.png"), on: plans, to: draft)
        XCTAssertEqual(draft, "On https://spacesheep.dev/@james/plans:\n- `#pricing > h2` “Pricing” bigger\n- `img` “chart.png” ")
        XCTAssertEqual(PageRefs.adding(PagePick(selector: "li", text: ""), on: plans, to: "Thoughts:  "),
                       "Thoughts:\nOn https://spacesheep.dev/@james/plans:\n- `li` ")
    }
}

/// GitHub's links are web links (James, Github thread 8446: GitHub's own pages, its pane gone): a page
/// beside the thread, or the browser where links open there; a GitHub panel saved before comes back as a page.
@MainActor
final class GitHubPageTests: XCTestCase {
    private let pr = URL(string: "https://github.com/pointman-ai/pointman/pull/42")!

    override func setUp() {
        UserDefaults.standard.removeObject(forKey: Panels.key)     // one panel, as on a first launch
    }

    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }

    func testAGitHubLinkOpensItsPageBesideTheThread() {
        let nav = Navigator()
        nav.sidebar = .channel(1)
        nav.show(thread: 40)
        nav.panels.show(thread: 40)
        XCTAssertFalse(nav.handle(pr, links: .browser))            // the browser, at once
        XCTAssertEqual(nav.panels.count, 1)
        XCTAssertTrue(nav.handle(pr))
        XCTAssertEqual(nav.panels.count, 2)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.kind, .page, "in the web panel beside the thread")
        XCTAssertEqual(nav.panels.focusedPanel?.content?.url, pr.absoluteString)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.thread, 40)
    }

    /// With no thread to put it beside, the page opens on its own.
    func testWithNoThreadItsPageOpensInAPanelToo() {
        let nav = Navigator()
        nav.sidebar = .today
        XCTAssertFalse(nav.handle(pr, links: .browser))
        XCTAssertTrue(nav.handle(pr))
        XCTAssertEqual(nav.panels.focusedPanel?.content?.kind, .page)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.url, pr.absoluteString)
    }

    /// The window and a saved layout kept from before, each with a GitHub panel: both load, the panel a
    /// page of its link beside the same thread.
    func testASavedGitHubPanelComesBackAsItsPage() throws {
        struct Saved: Encodable {
            let tree: PanelNode
            let focused: UUID
            let layouts: [SavedLayout]
            let current: Int?
        }
        let thread = Panel(content: .thread(40))
        let page = Panel(content: PanelContent(kind: .page, thread: 40, url: pr.absoluteString))
        let tree = PanelNode.split(axis: .h, ratio: 0.5, first: .leaf(thread), second: .leaf(page))
        let saved = Saved(tree: tree, focused: page.id, layouts: [SavedLayout(name: "Review", tree: tree)], current: 0)
        let json = String(decoding: try JSONEncoder().encode(saved), as: UTF8.self)
        XCTAssertEqual(json.components(separatedBy: #""kind":"page""#).count, 3)
        UserDefaults.standard.set(Data(json.replacingOccurrences(of: #""kind":"page""#, with: #""kind":"github""#).utf8),
                                  forKey: Panels.key)

        let panels = Panels()
        XCTAssertEqual(panels.tree, tree, "loaded, not a fresh window")
        XCTAssertEqual(panels.focused, page.id)
        XCTAssertEqual(panels.focusedPanel?.content?.kind, .page)
        XCTAssertEqual(panels.focusedPanel?.content?.url, pr.absoluteString)
        XCTAssertEqual(panels.layouts.map(\.name), ["Review"])
        XCTAssertEqual(panels.layouts.first?.tree, tree)
    }
}

/// Stand-in threads for the pane renders (MB-76).
enum PaneSamples {
    static let threads: [(String, String, String)] = [
        ("Bug reports", "Loupe: drafts are kept now, everywhere you type", "13:20"),
        ("Projects UI design", "Loupe: the task card is on main", "12:58"),
        ("Node Session Management", "Patchbay: health reads again with shipwright's fix", "11:42"),
        ("Core Telemetry", "Pm: added to MB as two epics", "11:11"),
        ("Architecture", "Boardsmith: nodes, cores and apps", "Fri"),
        ("Loft Renders", "Linux: WindowAngle is ready", "Fri"),
    ]
}

/// Code blocks in colour (Support/Syntax.swift; James, thread 649 [2994]; MB-208).
final class SyntaxTests: XCTestCase {
    private func kinds(_ code: String, _ language: Syntax.Language) -> [String: Syntax.Kind] {
        let tokens = Syntax.tokens(code, language)
        XCTAssertEqual(tokens.map(\.0).joined(), code, "the runs are the code exactly")
        var out: [String: Syntax.Kind] = [:]
        for (text, kind) in tokens where kind != .plain { out[text.trimmingCharacters(in: .whitespacesAndNewlines)] = kind }
        return out
    }

    func testPython() {
        let k = kinds("def load(path):  # read it\n    return open(path, \"r\").read() + 42\n", .python)
        XCTAssertEqual(k["def"], .keyword)
        XCTAssertEqual(k["load"], .function)
        XCTAssertEqual(k["# read it"], .comment)
        XCTAssertEqual(k["\"r\""], .string)
        XCTAssertEqual(k["42"], .number)
    }

    func testSwiftAndRust() {
        let swift = kinds("let model = AppModel() // one\nguard let x else { return }", .swift)
        XCTAssertEqual(swift["AppModel"], .function)
        XCTAssertEqual(swift["// one"], .comment)
        XCTAssertEqual(swift["guard"], .keyword)
        let rust = kinds("fn main() {\n    let mut v: Vec<u8> = Vec::new();\n}", .rust)
        XCTAssertEqual(rust["fn"], .keyword)
        XCTAssertEqual(rust["Vec"], .type)
    }

    func testDataFormats() {
        let json = kinds(#"{"name": "GRAFANA_API_KEY", "n": 3, "on": true}"#, .json)
        XCTAssertEqual(json[#""name""#], .key)
        XCTAssertEqual(json[#""GRAFANA_API_KEY""#], .string)
        XCTAssertEqual(json["true"], .keyword)
        let toml = kinds("[behavior]\nclients = [\"claude\"] # only\n", .toml)
        XCTAssertEqual(toml["[behavior]"], .type)
        XCTAssertEqual(toml["clients"], .key)
        XCTAssertEqual(toml["# only"], .comment)
        let sql = kinds("SELECT id FROM secrets WHERE item = 'K' -- the latest", .sql)
        XCTAssertEqual(sql["SELECT"], .keyword)
        XCTAssertEqual(sql["'K'"], .string)
        XCTAssertEqual(sql["-- the latest"], .comment)
    }

    func testDiffAndShell() {
        let diff = Syntax.tokens("@@ -1,2 +1,2 @@\n-old\n+new\n same", .diff)
        XCTAssertEqual(diff.map(\.1), [.key, .removed, .added, .plain])
        let shell = kinds("export MB_DATA=/tmp/x  # here\necho \"$MB_DATA\"", .shell)
        XCTAssertEqual(shell["export"], .keyword)
        XCTAssertEqual(shell["# here"], .comment)
    }

    func testTheLanguage() {
        XCTAssertEqual(Syntax.language("py"), .python)
        XCTAssertEqual(Syntax.language("TSX"), .typescript)
        XCTAssertNil(Syntax.language("brainfuck"))
        XCTAssertEqual(Syntax.guess(#"{"a": 1, "b": [2]}"#), .json)
        XCTAssertEqual(Syntax.guess("$ git status\nOn branch main"), .shell)
        XCTAssertEqual(Syntax.guess("fn main() {\n    println!(\"hi\");\n}"), .rust)
        XCTAssertEqual(Syntax.guess("diff --git a/x b/x\n@@ -1 +1 @@"), .diff)
        XCTAssertEqual(Syntax.guess("def f():\n    pass"), .python)
        XCTAssertNil(Syntax.guess("Just some words in a block."))
        // a fence that names a language it doesn't know is left alone, not guessed at
        XCTAssertNil(Syntax.attributed("def f(): pass", fence: "text", palette: .githubDark))
        XCTAssertNotNil(Syntax.attributed("def f():\n    pass", fence: nil, palette: .githubDark))
    }
}

/// A right-click on a post's text opens the post's menu, not AppKit's text menu (PostTextMenus,
/// MB-226; James, thread 1018 [3160]). The reply box keeps its own.
final class PostTextMenuTests: XCTestCase {
    @MainActor func testRightClickOnAPostsTextOpensThePostsMenu() throws {
        let model = AppModel()
        let agent = Member(id: 3, handle: "patchbay", name: "Patchbay", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        func message(_ id: Int, _ body: String) -> Message {
            Message(id: id, channelId: 1, threadId: 1, author: agent, body: body, kind: "message", meta: [:],
                    createdAt: 1_790_000_000 + Double(id), editedAt: nil, deleted: false, replyCount: 0,
                    lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        }
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 640, height: 600),
                              styleMask: [.borderless], backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                MessageRow(message: message(2, "Thanks, shipwright, that settles it. The fix is in the app."))
                MessageRow(message: message(3, "Run this:\n```sh\npointman node update\n```"))
                TextField("Reply", text: .constant("a draft"), axis: .vertical).padding()
            }
        }
        .environment(model).frame(width: 640, height: 600))
        window.setFrameOrigin(NSPoint(x: -6000, y: 0))
        window.orderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil }
        RunLoop.main.run(until: Date().addingTimeInterval(1))

        func views(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(views) }
        func rightClick(_ v: NSView) -> NSEvent {
            NSEvent.mouseEvent(with: .rightMouseDown, location: v.convert(NSPoint(x: v.bounds.midX, y: v.bounds.midY), to: nil),
                               modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                               windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
        }
        let fields = views(try XCTUnwrap(window.contentView)).compactMap { $0 as? NSTextField }
        let texts = fields.filter { $0.isSelectable && !$0.isEditable }
        XCTAssertEqual(texts.count, 3, "the posts' text, and the second's code")
        for text in texts {
            let (menu, _) = try XCTUnwrap(PostTextMenus.menu(for: rightClick(text)), "\(text.stringValue)")
            // Link to Task… is the post's own (MB-536), after React; Pin (MB-624) before the copies; its author opens (MB-660)
            XCTAssertEqual(menu.items.map(\.title).filter { !$0.isEmpty }, ["React", "Link to Task…", "Open @patchbay", "Pin", "Copy Text", "Copy Link"])
        }
        let reply = try XCTUnwrap(fields.first { $0.isEditable })
        XCTAssertNil(PostTextMenus.menu(for: rightClick(reply)), "the reply box keeps its text menu")
    }
}

/// A reply goes while its files are still uploading (MB-242; James, thread 649 [3319]): the outbox
/// holds it, "Uploading…", and sends it once they're in.
@MainActor
final class OutboxUploadTests: XCTestCase {
    private func model() -> AppModel { AppModel(api: API(baseURL: URL(string: "https://outbox.invalid")!, token: "t")) }

    func testItWaitsForItsFilesAndSaysWhichDidntUpload() async throws {
        let model = model()
        let photo = PendingUpload(name: "photo.jpg", kind: "image")
        let id = model.queue("the render", files: [], uploads: [photo], in: 5)
        let delivered = Task { await model.deliver(id, in: 5) }
        try await Task.sleep(for: .milliseconds(600))
        let waiting = try XCTUnwrap(model.outbox[5]?.first)
        XCTAssertTrue(waiting.uploading)
        XCTAssertNil(waiting.failed, "still sending, not failed")

        photo.error = "The Internet connection appears to be offline."
        let sent = await delivered.value
        XCTAssertNil(sent)
        XCTAssertEqual(model.outbox[5]?.first?.failed, "photo.jpg didn't upload: The Internet connection appears to be offline.")

        // Retry uploads it again first, then sends (here core can't be reached, so that's what it says)
        photo.restart = { photo.result = CreatedAttachment(id: 9, versionId: 10) }
        let again = await model.deliver(id, in: 5)
        XCTAssertNil(again)
        let failed = try XCTUnwrap(model.outbox[5]?.first?.failed)
        XCTAssertFalse(failed.contains("didn't upload"), failed)
        XCTAssertFalse(try XCTUnwrap(model.outbox[5]?.first).uploading)
    }

    func testDeletingItWhileItsFilesUploadStopsIt() async throws {
        let model = model()
        let id = model.queue("", files: [], uploads: [PendingUpload(name: "clip.mov", kind: "video")], in: 7)
        let delivered = Task { await model.deliver(id, in: 7) }
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertNotNil(model.unqueue(id, in: 7))
        let sent = await delivered.value
        XCTAssertNil(sent)
        XCTAssertEqual(model.outbox[7] ?? [], [])
    }
}

/// Links to an extension's service are pills, as GitHub's are, while the workspace runs it
/// (ExtensionLinks; James, thread 649 [3299]: Spacesheep pages).
final class ExtensionLinkTests: XCTestCase {
    private let sheep = ExtensionLinks.Rule(ext: "spacesheep", name: "Spacesheep", kind: "page",
                                            match: "https://spacesheep.dev/@{owner}/{space}", show: ["title"])

    func testALinkMatchesItsExtensionsRule() {
        let rules = [sheep]
        XCTAssertEqual(ExtensionLinks.parse("https://spacesheep.dev/@james/pointman-cli-today", rules: rules),
                       .init(ext: "spacesheep", name: "Spacesheep", label: "pointman-cli-today"))
        XCTAssertEqual(ExtensionLinks.parse("https://spacesheep.dev/@james/pointman-cli-today/?v=2#top", rules: rules)?.label,
                       "pointman-cli-today")
        XCTAssertEqual(ExtensionLinks.parse("https://spacesheep.dev/@james/pointman-projects-one-syntax-to-define-and-track-work-v1",
                                            rules: rules)?.label, "pointman-projects-one-syntax-to-define-…")
        for other in ["https://spacesheep.dev/mcp", "https://spacesheep.dev/@james/a/b", "https://example.com/@james/a",
                      "https://spacesheep.dev.evil.com/@james/a"] {
            XCTAssertNil(ExtensionLinks.parse(other, rules: rules), other)
        }
        XCTAssertNil(ExtensionLinks.parse("https://spacesheep.dev/@james/pointman-cli-today", rules: []))
        // the parts GitHub's pills have, from the link itself
        let issue = ExtensionLinks.Rule(ext: "linear", name: "Linear", kind: "issue",
                                        match: "https://linear.app/{team}/issue/{number}/{slug}", show: ["number", "title", "checks"])
        XCTAssertEqual(ExtensionLinks.parse("https://linear.app/aurelio/issue/ALA-12/fix-the-voice", rules: [issue])?.label,
                       "#ALA-12 · fix-the-voice")
    }

    func testBareLinksBecomeShortLinksAndPills() {
        let rules = [sheep]
        XCTAssertEqual(ExtensionLinks.linkify("here it is: https://spacesheep.dev/@james/pointman-cli-today.", rules: rules),
                       "here it is: [pointman-cli-today](https://spacesheep.dev/@james/pointman-cli-today).")
        for text in ["`https://spacesheep.dev/@james/a`", "[the page](https://spacesheep.dev/@james/a)",
                     "<https://spacesheep.dev/@james/a>", "https://spacesheep.dev/mcp"] {
            XCTAssertEqual(ExtensionLinks.linkify(text, rules: rules), text)
        }
        XCTAssertEqual(ExtensionLinks.shorten("see https://spacesheep.dev/@james/pointman-cli-today", rules: rules),
                       "see pointman-cli-today")
        let s = MessageText.attributed("see https://spacesheep.dev/@james/pointman-cli-today and [its page](https://spacesheep.dev/@james/x)",
                                       links: rules)
        XCTAssertEqual(String(s.characters), "see pointman-cli-today and its page")
        XCTAssertTrue(PillText.has(s, links: rules))
        XCTAssertFalse(PillText.has(MessageText.attributed("see https://spacesheep.dev/@james/a", links: []), links: []))
    }

    func testOnlyExtensionsSomeNodeRunsDrawPills() throws {
        let json = #"""
        {"extensions": [
          {"id": "spacesheep", "name": "Spacesheep", "version": "0.1.0", "summary": "", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac"}, "machine": {"name": "studio"}, "via": "VIA_STREAM", "state": "running"}], "links": [{"kind": "page", "match": "https://spacesheep.dev/@{owner}/{space}", "show": ["PART_TITLE"]}]},
          {"id": "blender", "name": "Blender", "version": "0.1.0", "summary": "", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_AVAILABLE", "nodes": [{"node": {"id": "mac"}, "machine": {"name": "studio"}, "via": "VIA_STREAM", "state": "stopped"}], "links": [{"kind": "scene", "match": "https://example.com/{scene}", "show": ["PART_TITLE"]}]},
          {"id": "github", "name": "GitHub", "version": "1", "summary": "", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_CORE", "state": "STATE_READY", "links": [{"kind": "pull", "match": "https://github.com/{owner}/{repo}/pull/{number}", "show": ["PART_STATE"]}]},
          {"id": "resolve", "name": "DaVinci Resolve", "version": "0.1.0", "summary": "", "kind": "KIND_EXTENSION", "scope": {"all": true}, "runsIn": "RUNS_IN_NODE", "state": "STATE_READY", "nodes": [{"node": {"id": "mac"}, "machine": {"name": "studio"}, "via": "VIA_STREAM", "state": "running"}]}]}
        """#
        let list = try BoardV1.Extension.listed(try BoardV1.decode(Components.Schemas.ListExtensionsResponse.self, from: Data(json.utf8)))
        XCTAssertEqual(ExtensionLinks.rules(from: list), [sheep])
    }
}

/// A task's ref in a post is a link to the task (TaskRefs; James, thread 649 [3774]).
final class TaskRefTests: XCTestCase {
    private let keys: Set<String> = ["MB", "SR"]

    func testRefsOfTheWorkspacesProjectsBecomeLinks() {
        XCTAssertEqual(TaskRefs.linkify("Fixes MB-241, and SR-7 next.", keys: keys),
                       "Fixes [MB-241](pointman://item/MB-241), and [SR-7](pointman://item/SR-7) next.")
        XCTAssertEqual(TaskRefs.linkify("(MB-12) MB-3: done", keys: keys),
                       "([MB-12](pointman://item/MB-12)) [MB-3](pointman://item/MB-3): done")
        // not another project's, not code, links or URLs, not a version or a hash
        for text in ["UTF-8 and SHA-256", "ALA-1886 is Linear's", "`MB-12`", "[the card](pointman://item/MB-12)",
                     "https://example.com/MB-12", "?ref=MB-12", "MB-0", "MB-12a", "pre-MB-12", "#MB-12"] {
            XCTAssertEqual(TaskRefs.linkify(text, keys: keys), text, text)
        }
        XCTAssertEqual(TaskRefs.linkify("MB-12", keys: []), "MB-12", "no projects known yet")
    }

    func testATaskLinkOpensTheTask() throws {
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(URL(string: "pointman://item/MB-241"))), .item("MB-241"))
        let s = MessageText.attributed("see MB-241", tasks: keys)
        XCTAssertEqual(String(s.characters), "see MB-241")
        XCTAssertEqual(s.runs.compactMap(\.link), [URL(string: "pointman://item/MB-241")!])
    }
}

/// A file's image zooms and pans where it is (MB-258; James, thread 649 [3729]): the arithmetic
/// behind PinnedImage, where a pinned note stays on its spot at any zoom.
final class ImageZoomTests: XCTestCase {
    private let box = CGSize(width: 1000, height: 600)

    func testItFitsWhole() {
        XCTAssertEqual(ImageZoom.fitted(aspect: 0.8, in: box), CGSize(width: 480, height: 600))     // tall: the height
        XCTAssertEqual(ImageZoom.fitted(aspect: 2, in: box), CGSize(width: 1000, height: 500))      // wide: the width
        XCTAssertEqual(ImageZoom.actualSize(pixels: 2000, fit: CGSize(width: 480, height: 600), backing: 2) ?? 0, 2000 / 960, accuracy: 0.001)
    }

    func testItStaysOverTheBox() {
        let fit = ImageZoom.fitted(aspect: 0.8, in: box)
        XCTAssertEqual(ImageZoom(scale: 0.3, offset: CGSize(width: 50, height: 50)).clamped(fit: fit, box: box), ImageZoom())
        // at 2× the image is 960×1200: 0 room across a 1000-wide box, 300 up and down
        let far = ImageZoom(scale: 2, offset: CGSize(width: 400, height: -900)).clamped(fit: fit, box: box)
        XCTAssertEqual(far.offset, CGSize(width: 0, height: -300))
        XCTAssertEqual(ImageZoom(scale: 50).clamped(fit: fit, box: box).scale, ImageZoom.most)
    }

    func testZoomingKeepsWhatsUnderThePointer() throws {
        let fit = ImageZoom.fitted(aspect: 1.5, in: box)                       // 900×600
        let pointer = CGPoint(x: 700, y: 200)
        let before = try XCTUnwrap(ImageZoom().spot(at: pointer, fit: fit, box: box))
        let zoomed = ImageZoom().zoomed(to: 3, at: CGSize(width: pointer.x - 500, height: pointer.y - 300), fit: fit, box: box)
        let after = try XCTUnwrap(zoomed.spot(at: pointer, fit: fit, box: box))
        XCTAssertEqual(after.x, before.x, accuracy: 0.0001)
        XCTAssertEqual(after.y, before.y, accuracy: 0.0001)
        // and a pin there is drawn there
        let drawn = zoomed.place(after, fit: fit, box: box)
        XCTAssertEqual(drawn.x, pointer.x, accuracy: 0.01)
        XCTAssertEqual(drawn.y, pointer.y, accuracy: 0.01)
        XCTAssertNil(ImageZoom().spot(at: CGPoint(x: 10, y: 300), fit: fit, box: box), "off the image, beside it")
    }
}

/// The reply box past its tenth line scrolls (James, thread 1018 [3679]): the trackpad scrolls its
/// text, and the cursor's line stays in sight as it moves (WrappingFields).
@MainActor
final class ReplyBoxScrollTests: XCTestCase {
    private final class KeyWindow: NSWindow {
        override var canBecomeKey: Bool { true }
        override var isKeyWindow: Bool { true }
    }

    private struct Box: View {
        @State var text: String
        var body: some View {
            TextField("Reply", text: $text, axis: .vertical)
                .textFieldStyle(.plain).lineLimit(1...10).frame(width: 360).padding(20)
        }
    }

    private func editing(_ text: String) async throws -> (NSWindow, NSTextField, NSTextView, NSClipView) {
        let window = KeyWindow(contentRect: NSRect(x: -6000, y: 0, width: 400, height: 400), styleMask: .borderless,
                               backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: Box(text: text))
        window.orderFrontRegardless()
        addTeardownBlock { window.orderOut(nil) }
        try await Task.sleep(for: .milliseconds(500))
        func find(_ v: NSView) -> NSTextField? { (v as? NSTextField) ?? v.subviews.lazy.compactMap(find).first }
        let field = try XCTUnwrap(window.contentView.flatMap(find))
        XCTAssertTrue(window.makeFirstResponder(field))
        try await Task.sleep(for: .milliseconds(200))
        let editor = try XCTUnwrap(field.currentEditor() as? NSTextView)
        let clip = try XCTUnwrap(editor.superview as? NSClipView)
        return (window, field, editor, clip)
    }

    /// The cursor's line, and what of the text shows, in the clip view.
    private func caretShows(_ field: NSTextField, _ editor: NSTextView, _ clip: NSClipView) throws -> Bool {
        let caret = try XCTUnwrap(WrappingFields.caret(editor, in: clip))
        let shown = clip.convert(field.bounds, from: field).intersection(clip.bounds)
        return caret.minY >= shown.minY - 1 && caret.maxY <= shown.maxY + 1
    }

    func testTheCursorsLineStaysInSight() async throws {
        let text = (1...30).map { "line \($0)" }.joined(separator: "\n")
        let (_, field, editor, clip) = try await editing(text)
        XCTAssertEqual(field.frame.height, 160, accuracy: 1, "ten lines, then it scrolls")
        // a jump to the end with nothing else scrolling (as when the box grows under the cursor)
        editor.setSelectedRange(NSRange(location: (text as NSString).length, length: 0))
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertTrue(try caretShows(field, editor, clip), "the last line shows")
        XCTAssertGreaterThan(clip.bounds.minY, 200)
        editor.setSelectedRange(NSRange(location: 0, length: 0))
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertTrue(try caretShows(field, editor, clip), "and the first, back at the top")
    }

    func testTheTrackpadScrollsItsText() async throws {
        let (window, field, editor, clip) = try await editing((1...30).map { "line \($0)" }.joined(separator: "\n"))
        editor.setSelectedRange(NSRange(location: 0, length: 0))
        try await Task.sleep(for: .milliseconds(200))
        let point = field.convert(NSPoint(x: 20, y: 20), to: nil)
        let top = clip.bounds.minY
        XCTAssertTrue(WrappingFields.scroll(by: -60, at: point, in: window))      // fingers up: further down the text
        XCTAssertEqual(clip.bounds.minY, top + 60, accuracy: 0.5)
        XCTAssertTrue(WrappingFields.scroll(by: -10_000, at: point, in: window))
        XCTAssertEqual(clip.bounds.maxY, editor.frame.maxY + 4, accuracy: 0.5, "no further than the text goes")
        XCTAssertTrue(WrappingFields.scroll(by: 10_000, at: point, in: window))
        XCTAssertEqual(clip.bounds.minY, editor.frame.minY - 2, accuracy: 0.5)
    }

    func testAShortBoxLeavesTheTrackpadToTheThread() async throws {
        let (window, field, _, _) = try await editing("one line")
        XCTAssertFalse(WrappingFields.scroll(by: -60, at: field.convert(NSPoint(x: 20, y: 8), to: nil), in: window))
    }
}

/// 1018 [3162]), and Copy Link gives pointman:// ([3161]).
final class BoardLinkTests: XCTestCase {
    func testBareBoardLinksBecomeShortLinks() {
        let thread: (Int) -> BoardLinks.Place? = { $0 == 2318 ? .init(title: "Core Telemetry", channel: 7) : nil }
        let channel: (Int) -> String? = { $0 == 7 ? "#mb" : nil }
        // the thread's title and the post as agents write it ([3285]); its channel first when the post is elsewhere
        XCTAssertEqual(BoardLinks.linkify("See pointman://thread/2318?post=3075.", thread: thread, here: 7, channel: channel),
                       #"See [↗ Core Telemetry\#u{00A0}·\#u{00A0}\[3075\]](pointman://thread/2318?post=3075)."#)
        XCTAssertEqual(BoardLinks.linkify("See pointman://thread/2318?post=3075.", thread: thread, here: 1, channel: channel),
                       #"See [↗ #mb › Core Telemetry\#u{00A0}·\#u{00A0}\[3075\]](pointman://thread/2318?post=3075)."#)
        XCTAssertEqual(BoardLinks.linkify("pointman://thread/2318", thread: thread, here: 1, channel: channel),
                       "[↗ #mb › Core Telemetry](pointman://thread/2318)")
        XCTAssertEqual(BoardLinks.linkify("messageboard://thread/40, then pointman://message/2578", thread: thread, here: 7),
                       #"[↗ thread 40](messageboard://thread/40), then [↗ \[2578\]](pointman://message/2578)"#)
        XCTAssertEqual(BoardLinks.linkify("ask pointman://member/shipwright"), "ask [↗ @shipwright](pointman://member/shipwright)")
        XCTAssertEqual(BoardLinks.linkify("pointman://thread/5?post=6", thread: { _ in .init(title: "Bug [x] *fix*", channel: 1) }),
                       #"[↗ Bug \[x\] \*fix\*\#u{00A0}·\#u{00A0}\[6\]](pointman://thread/5?post=6)"#)
        // code, links already made, files (MessageText.linkify's), and what the apps don't open stay as they are
        for text in ["`pointman://thread/1`", "[see](pointman://thread/1)", "<pointman://thread/1>", "pointman://asset/3?v=4",
                     "pointman://nothing/3", "https://example.com/x/pointman://thread/1"] {
            XCTAssertEqual(BoardLinks.linkify(text), text)
        }
    }

    func testAPostsLinkReadsAsItsThread() throws {
        let s = MessageText.attributed("see pointman://thread/2318?post=3075 @scene",
                                       thread: { _ in .init(title: "Core Telemetry", channel: 7) }, here: 7)
        XCTAssertEqual(String(s.characters), "see ↗ Core Telemetry\u{00A0}·\u{00A0}[3075] @scene")
        // one link: the [3075] in it isn't made a link of its own (ThreadRefs)
        XCTAssertEqual(s.runs.compactMap(\.link), [URL(string: "pointman://thread/2318?post=3075")!])
        let escaped = MessageText.attributed("pointman://thread/5", thread: { _ in .init(title: "Bug [x] *fix*", channel: 1) })
        XCTAssertEqual(String(escaped.characters), "↗ Bug [x] *fix*")
    }

    @MainActor func testCopyLinkIsPointman() throws {
        let m = Message(id: 3075, channelId: 1, threadId: 2318, author: nil, body: "", kind: "message", meta: [:],
                        createdAt: 0, editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil, attachments: [],
                        attachmentCount: 0, reactions: [], mentions: [])
        XCTAssertEqual(PostActions.link(m), "pointman://thread/2318?post=3075")
        XCTAssertEqual(PostActions.thread(2318), "pointman://thread/2318")
        XCTAssertEqual(AppModel.link(asset: 12, version: 34, time: 81.5), "pointman://asset/12?v=34&t=81.5")
        XCTAssertEqual(AppModel.route(for: URL(string: AppModel.link(asset: 12, version: 34))!), .asset(12, seek: nil, version: 34))
        XCTAssertEqual(AppModel.route(for: try XCTUnwrap(URL(string: PostActions.link(m)))), .thread(2318, focus: 3075))
    }
}

/// Signing an extension's account in from the app (ExtensionSignIn, SignInSection; MB-216, thread 2255
/// [3156]). Against a board, the test plays the machine's node:
///   TEST_RUNNER_MB_SIGNIN_SERVER=http://127.0.0.1:8863 TEST_RUNNER_MB_SIGNIN_APP=<james's app token> \
///   TEST_RUNNER_MB_SIGNIN_NODE=<the Mac daemon's token> (machine "studio", its key approved)
final class ExtensionSignInTests: XCTestCase {
    private static let rota = ExtensionForm(ext: "rota", machine: "studio",
                                            form: CredentialForm(id: "claude", title: "Claude account", item: "rota.{label}",
                                                                 signIn: true))

    func testAFormSaysItSignsIn() throws {
        let json = #"{"id":"rota","credentials":[{"id":"claude","title":"Claude account","item":"rota.{label}","needed":1,"have":0,"sign_in":true},{"id":"key","title":"API key","item":"rota.key"}]}"#
        let ext = try JSONDecoder().decode(NodeExtension.self, from: Data(json.utf8))
        XCTAssertEqual(ext.credentials?.map(\.signIn), [true, nil])
        XCTAssertEqual(ext.credentials?.first?.missing, true)
    }

    /// The whole sign-in as core has it: the app starts, the node gives the link, the app sends the
    /// code, the node takes it once and stores the value, and the app sees it's done.
    func testSigningInThroughCore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let s = env["MB_SIGNIN_SERVER"], let server = URL(string: s), let app = env["MB_SIGNIN_APP"],
              let node = env["MB_SIGNIN_NODE"] else { throw XCTSkip("set TEST_RUNNER_MB_SIGNIN_SERVER, _APP and _NODE") }
        let api = API(baseURL: server, token: app)
        let ws = "ws_1"
        func asNode(_ method: String, _ path: String, _ body: [String: Any]? = nil, query: [URLQueryItem] = []) async throws -> Any {
            var req = URLRequest(url: server.appending(path: path).appending(queryItems: query))
            req.httpMethod = method
            req.setValue("Bearer \(node)", forHTTPHeaderField: "Authorization")
            if let body {
                req.setValue("application/json", forHTTPHeaderField: "Content-Type")
                req.httpBody = try JSONSerialization.data(withJSONObject: body)
            }
            let (data, response) = try await URLSession.shared.data(for: req)
            XCTAssertLessThan((response as! HTTPURLResponse).statusCode, 300, String(decoding: data, as: UTF8.self))
            return try JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed)
        }
        func claim(_ kind: String) async throws -> [String: Any] {
            let got = try await asNode("POST", "v1/node/requests/claim", ["kinds": [kind], "machine": "studio"])
            return try XCTUnwrap(got as? [String: Any], "no \(kind) job")
        }

        let started = try await ExtensionSignIn.start(Self.rota, label: "work", api: api, ws: ws)
        XCTAssertTrue(started.id.hasPrefix("sgn_"))
        XCTAssertEqual(started.state, "starting")
        let start = try await claim("credential.sign_in")
        XCTAssertEqual((start["params"] as? [String: Any])?["sign_in"] as? String, started.id)
        _ = try await asNode("PATCH", "v1/node/requests/\(start["id"]!)", ["status": "done", "message": "ok", "result": [
            "url": "https://claude.ai/oauth/authorize?code=true", "prompt": "Paste the code the page shows", "item": "rota.work"]])

        let waiting = try await ExtensionSignIn.state(started.id, api: api, ws: ws)
        XCTAssertEqual(waiting.state, "code")
        XCTAssertEqual(waiting.url, "https://claude.ai/oauth/authorize?code=true")
        XCTAssertEqual(waiting.prompt, "Paste the code the page shows")
        let storing = try await ExtensionSignIn.code("abc-123#state", for: started.id, api: api, ws: ws)
        XCTAssertEqual(storing.state, "storing")
        do {
            _ = try await ExtensionSignIn.code("again", for: started.id, api: api, ws: ws)
            XCTFail("a second code")
        } catch {
            XCTAssertTrue(error.localizedDescription.contains("isn't waiting for a code"), error.localizedDescription)
        }

        let job = try await claim("credential.code")
        let code = try await asNode("GET", "v1/node/sign-ins/\(started.id)/code", query: [.init(name: "machine", value: "studio")])
            as? [String: Any]
        XCTAssertEqual(code?["code"] as? String, "abc-123#state")
        let stored = try await asNode("POST", "v1/node/secrets", ["sign_in": started.id, "name": "rota.work"])
        let made = try XCTUnwrap(stored as? [String: Any])
        let secret = try XCTUnwrap(made["id"] as? String)
        _ = try await asNode("PUT", "v1/node/secrets/\(secret)/seals", ["seals": [["machine": "studio", "sealed": "SEALED"]]])
        _ = try await asNode("PATCH", "v1/node/requests/\(job["id"]!)", ["status": "done", "message": "ok",
                                                                          "result": ["item": "rota.work", "version": 1]])
        let done = try await ExtensionSignIn.state(started.id, api: api, ws: ws)
        XCTAssertEqual(done.state, "done")
        XCTAssertEqual(done.item, "rota.work")
        XCTAssertEqual(done.version, 1)
        XCTAssertTrue(done.finished)

        do {
            _ = try await ExtensionSignIn.state("sgn_999999", api: api, ws: ws)
            XCTFail("no such sign-in")
        } catch {
            XCTAssertNotEqual(error.localizedDescription, "This board can't sign extensions in yet.")
        }
    }

    /// Each reply box keeps its own form (EXT-64, EXT-68; James, thread 17421 [19051]): a thread's and a side thread's in it
    /// are two boxes, both can be open at once, and closing one leaves the other.
    @MainActor func testEachReplyBoxKeepsItsOwnForm() {
        let nav = Navigator()
        let thread = Navigator.ReplyBox(thread: 17421), side = Navigator.ReplyBox(thread: 17421, root: 18710)
        nav.secretForm(side).wrappedValue = SecretDraft(form: Self.rota)
        XCTAssertNil(nav.secretForm(thread).wrappedValue, "the side thread's form isn't its thread's")
        nav.secretForm(thread).wrappedValue = SecretDraft(name: "OPENAI_KEY")
        XCTAssertEqual(nav.secretForm(side).wrappedValue?.form?.ext, "rota")
        XCTAssertEqual(nav.secretForm(thread).wrappedValue?.name, "OPENAI_KEY")
        let kept = nav.secretForms[side]
        nav.secretForm(side).wrappedValue?.label = "work"                 // the same form changed: the same keep
        XCTAssertTrue(nav.secretForms[side] === kept)
        XCTAssertEqual(nav.secretForms[side]?.draft.label, "work")
        nav.secretForm(side).wrappedValue = nil
        XCTAssertNil(nav.secretForms[side])
        XCTAssertEqual(nav.secretForm(thread).wrappedValue?.name, "OPENAI_KEY", "closing one leaves the other")
    }

    /// Sign in on the form's sheet as it goes: not started, waiting for the link, the code, the code to enter on a page that
    /// finishes by itself (EXT-69), storing, and failed (the PNG paths are printed).
    @MainActor func testRenderSignIn() throws {
        let model = AppModel()
        let states: [(String, ExtensionSignIn.State?)] = [
            ("new", nil),
            ("starting", .init(id: "sgn_1", state: "starting")),
            ("code", .init(id: "sgn_1", state: "code", url: "https://claude.ai/oauth/authorize", prompt: "Sign in, then paste the code the page shows.")),
            ("waiting", .init(id: "sgn_1", state: "waiting", url: "https://github.com/login/device",
                              prompt: "Enter WDJB-MJHT at https://github.com/login/device, signed in as the account to add.",
                              code: "WDJB-MJHT", waits: true)),
            ("storing", .init(id: "sgn_1", state: "storing")),
            ("failed", .init(id: "sgn_1", state: "failed", error: "rota isn't running on studio")),
        ]
        for (name, now) in states {
            let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 480, height: 300),
                                  styleMask: [.borderless], backing: .buffered, defer: false)
            window.contentView = NSHostingView(rootView: Form {
                SignInSection(form: Self.rota, label: "work", now: now) { _ in }
                Section { SecureField("Value", text: .constant("")) } header: { Text("Or paste one") }
            }
            .formStyle(.grouped).environment(model).frame(width: 480, height: 300))
            window.setFrameOrigin(NSPoint(x: -6000, y: 0))
            window.orderFront(nil)
            RunLoop.main.run(until: Date().addingTimeInterval(0.6))
            let view = try XCTUnwrap(window.contentView)
            let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
            view.cacheDisplay(in: view.bounds, to: rep)
            let url = FileManager.default.temporaryDirectory.appendingPathComponent("sign-in-\(name).png")
            try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
            print("sign-in render:", url.path)
            window.orderOut(nil)
            window.contentView = nil
        }
    }
}

/// The admin commands as slash commands (PrivateCommands, PrivateCommandSheet; MB-224, thread 2318
/// [3195]): run as you through core, never posted. Against a board where you're an admin:
///   TEST_RUNNER_MB_CMD_SERVER=http://127.0.0.1:8863 TEST_RUNNER_MB_CMD_APP=<james's app token>
final class PrivateCommandTests: XCTestCase {
    func testPrivateCommandsAreNeverPosted() {
        let core = [BoardCommand(name: "spawn", usage: "/spawn", summary: "", args: [], isPrivate: false),
                    BoardCommand(name: "audit", usage: "/audit", summary: "", args: [], isPrivate: true)]
        XCTAssertEqual(PrivateCommands.name("/token create ci member", commands: []), "token")
        XCTAssertEqual(PrivateCommands.name("  /Member list\n", commands: []), "member")
        XCTAssertEqual(PrivateCommands.name("/pair", commands: []), "pair")
        XCTAssertEqual(PrivateCommands.name("/audit last", commands: core), "audit")      // core says so
        for text in ["/spawn thumbs claude", "/pin https://x.com", "token create ci", "see /token", "/tokens", "/"] {
            XCTAssertNil(PrivateCommands.name(text, commands: core), text)
        }
        XCTAssertEqual(PrivateCommands.copyable("Token ci (member, @james), shown this once:\n\n`mb_abc-123`"), "mb_abc-123")
        XCTAssertEqual(PrivateCommands.copyable("Added @thumbs (agent). Its token, shown this once:\n\n`mb_x`\n\nConnect:\n```\nclaude mcp add\n```"), "mb_x")
        XCTAssertNil(PrivateCommands.copyable("- @james · human · 2 token(s)"))
    }

    func testRunningThemThroughCore() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let s = env["MB_CMD_SERVER"], let server = URL(string: s), let app = env["MB_CMD_APP"]
        else { throw XCTSkip("set TEST_RUNNER_MB_CMD_SERVER and _APP") }
        let api = API(baseURL: server, token: app)
        let commands = try await api.commands()
        XCTAssertEqual(commands.filter { $0.isPrivate == true }.map(\.name).sorted(), ["machine", "member", "pair", "token"])
        XCTAssertEqual(commands.first { $0.name == "spawn" }?.isPrivate, false)
        let members = try await api.runCommand("/member list")
        XCTAssertTrue(members.contains("@james"), members)
        let made = try await api.runCommand("/token create ci-\(Int(Date().timeIntervalSince1970)) member @james")
        let token = try XCTUnwrap(PrivateCommands.copyable(made), made)
        let me = try await BoardV1(API(baseURL: server, token: token)).me()       // the new token works
        XCTAssertEqual(me.handle, "james")
        do {
            _ = try await api.runCommand("/member frob")
            XCTFail("a wrong line")
        } catch {
            XCTAssertTrue(LoadFailure(error).message.contains("/member list, add or remove"), LoadFailure(error).message)
        }
    }

    /// The sheet with /member add's answer: a token to copy and a command in a code block.
    @MainActor func testRenderReply() throws {
        let model = AppModel()
        let reply = "Added @thumbs (agent). Its token, shown this once:\n\n`mb_Q2x9fakeTokenForTheRender`\n\nConnect Claude Code there:\n```\nclaude mcp add --scope user --transport http message-board https://james.pointman.network/mcp --header \"Authorization: Bearer mb_Q2x9…\"\n```"
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 560, height: 420), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.contentView = NSHostingView(rootView: PrivateCommandSheet(run: PrivateRun(text: "/member add thumbs agent makes thumbnails", name: "member"),
                                                                         reply: reply)
            .environment(model).frame(width: 560, height: 420)
            .background(Color(nsColor: .windowBackgroundColor)))       // the window's, which the view's image leaves out
        window.setFrameOrigin(NSPoint(x: -6000, y: 0))
        window.orderFront(nil)
        RunLoop.main.run(until: Date().addingTimeInterval(0.8))
        let view = try XCTUnwrap(window.contentView)
        let rep = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("private-command.png")
        try XCTUnwrap(rep.representation(using: .png, properties: [:])).write(to: url)
        print("private command render:", url.path)
        window.orderOut(nil)
        window.contentView = nil
    }
}

/// This Mac's node token through CreateMyMachine (ThisMacNode.newNode, typespeople [20203]): the name goes as a
/// MachineId, a name core says is taken (409 `machine_exists`) is tried again as -2, -3 …, and any other no stops at
/// once with core's words and code. Against a stand-in core: nothing reaches a board.
final class ThisMacNodeTokenTests: XCTestCase {
    /// core for these tests, over URLProtocol: each request noted with the name it asked for
    final class MachineCore: URLProtocol, @unchecked Sendable {
        nonisolated(unsafe) static var taken: Set<String> = []
        /// set: every ask is refused with this code and message (409)
        nonisolated(unsafe) static var refuse: (code: String, message: String)?
        struct Asked {
            let line: String
            let name: String?
        }

        nonisolated(unsafe) private static var log: [Asked] = []
        static let lock = NSLock()
        static var asked: [Asked] { lock.withLock { log } }

        static func reset(taken: Set<String> = [], refuse: (code: String, message: String)? = nil) {
            lock.withLock {
                Self.taken = taken
                Self.refuse = refuse
                log = []
            }
        }

        override class func canInit(with request: URLRequest) -> Bool { request.url?.host == "machines.invalid" }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            var body = request.httpBody ?? Data()
            if body.isEmpty, let stream = request.httpBodyStream {
                stream.open()
                var buffer = [UInt8](repeating: 0, count: 4096)
                while stream.hasBytesAvailable {
                    let n = stream.read(&buffer, maxLength: buffer.count)
                    if n <= 0 { break }
                    body.append(buffer, count: n)
                }
                stream.close()
            }
            let sent = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any]
            let name = ((sent?["myMachine"] as? [String: Any])?["machine"] as? [String: Any])?["name"] as? String
            let line = "\(request.httpMethod ?? "GET") \(request.url?.path ?? "")"
            let (status, json): (Int, Any) = Self.lock.withLock {
                Self.log.append(Asked(line: line, name: name))
                if let refuse = Self.refuse { return (409, ["error": ["code": refuse.code, "message": refuse.message]]) }
                if let name, Self.taken.contains(name) {
                    return (409, ["error": ["code": "machine_exists", "message": "\(name) is one of your machines in this workspace already."]])
                }
                return (201, ["myMachine": ["machine": ["name": name ?? ""], "app": ["id": "app_3"]],
                              "token": "mb_node_\(name ?? "")"] as [String: Any])
            }
            let data = (try? JSONSerialization.data(withJSONObject: json)) ?? Data()
            let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: "HTTP/1.1",
                                           headerFields: ["Content-Type": "application/json"])!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        }

        override func stopLoading() {}
    }

    /// An app on the stand-in: its typed calls go through a Wire that only MachineCore answers.
    private func api() -> API {
        let api = API(baseURL: URL(string: "https://machines.invalid")!, token: "mb_node_tests_\(UUID().uuidString)")
        BoardV1.answer(api, with: H3Transport(wire: Wire(timeout: 5, reads: 5) { $0.protocolClasses = [MachineCore.self] }))
        return api
    }

    func testATakenNameIsTriedAgainNumbered() async throws {
        MachineCore.reset(taken: ["studio", "studio-2"])
        let (name, token) = try await ThisMacNode.newNode(named: "studio", api: api())
        XCTAssertEqual(name, "studio-3")
        XCTAssertEqual(token, "mb_node_studio-3")
        XCTAssertEqual(MachineCore.asked.map(\.line), Array(repeating: "POST \(Typed.v1("/me/machines"))", count: 3))
        XCTAssertEqual(MachineCore.asked.map(\.name), ["studio", "studio-2", "studio-3"], "each name as the machine's id")
    }

    func testAnyOtherNoIsSaidAtOnce() async throws {
        let limit = "You have five machines in this workspace: remove one in Settings › Machines first."
        MachineCore.reset(refuse: ("machine_limit", limit))
        do {
            _ = try await ThisMacNode.newNode(named: "studio", api: api())
            XCTFail("a sixth machine")
        } catch let p as ThisMacNode.Problem {
            XCTAssertEqual(p.code, "machine_limit")
            XCTAssertEqual(p.errorDescription, limit, "core's words, as they come")
        }
        XCTAssertEqual(MachineCore.asked.map(\.name), ["studio"], "only a taken name is tried again")
    }
}

/// A post's links (EXT-83) as chips beside its tasks' on the Mac, and robots (@spacesheep, an extension's own account)
/// marked by their name and listed after people and agents in the @ picker.
@MainActor
final class LinkChipsMacTests: XCTestCase {
    private let spacesheep = ExtensionLinks.Rule(ext: "spacesheep", name: "Spacesheep", kind: "page",
                                                 match: "https://spacesheep.dev/@{owner}/{space}", show: ["title"])
    private let page = "https://spacesheep.dev/@james/ext-83-plan?comment=c_12"
    private let james = Member(id: 1, handle: "james", name: "James", kind: "person", description: nil, lastSeen: nil, wake: nil)
    private let bot = Member(id: 7, handle: "spacesheep", name: "Spacesheep", kind: "robot", description: "Spacesheep pages",
                             lastSeen: nil, wake: nil, extensionId: "spacesheep")
    private let shipwright = Member(id: 3, handle: "shipwright", name: "Shipwright", kind: "agent", description: nil, lastSeen: nil,
                                    wake: true)
    private let sam = Member(id: 4, handle: "sam", name: "Sam", kind: "person", description: nil, lastSeen: nil, wake: nil)

    /// robots after the people and agents it matches, even those who wouldn't answer now
    func testThePickerListsRobotsLast() {
        let picker = MentionPicker()
        let shown = picker.suggestions(for: "hi @s", members: [james, bot, sam, shipwright], me: 1)
        XCTAssertEqual(shown.map(\.handle), ["shipwright", "sam", "spacesheep"])
        XCTAssertEqual(shown.map(\.isRobot), [false, false, true])
    }

    /// @spacesheep's post with two task chips and its page's chip, a person's with a plain link, and the @ picker with
    /// Robots, light and dark: logged as PNGs (macos/Tools/render-from-log.py).
    func testRenderLinkChipsAndARobot() async throws {
        let kept = ExtensionLinks.rules
        ExtensionLinks.rules = [spacesheep]               // as the extensions list says (never `learn`: it saves them)
        defer { ExtensionLinks.rules = kept }
        let model = AppModel()
        model.me = james
        model.members = [james, bot, sam, shipwright]
        func message(_ id: Int, by: Member, _ body: String) -> Message {
            Message(id: id, channelId: 3, threadId: 6914, author: by, body: body, kind: "message", meta: [:],
                    createdAt: 1_790_000_000 + Double(id) * 60, editedAt: nil, deleted: false, replyCount: 0, lastReplyAt: nil,
                    attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        }
        var comment = message(1, by: bot, "James commented on **EXT-83 plan**: “Can a chip say the page's title?”")
        comment.items = [PostTask(id: "item_83", ref: "EXT-83", title: "Extensions post as their own account", state: "In progress",
                                  category: "active"),
                         PostTask(id: "item_618", ref: "MB-618", title: "A post is about every task it names", state: "Done",
                                  category: "done")]
        comment.links = [page]
        var plain = message(2, by: james, "The chip for a page no extension knows: its host and path.")
        plain.links = ["https://developer.apple.com/documentation/swiftui/viewthatfits"]
        for scheme in [ColorScheme.light, .dark] {
            let size = CGSize(width: 640, height: 400)
            let view = VStack(alignment: .leading, spacing: 0) {
                MessageRow(message: comment)
                MessageRow(message: plain)
                Spacer()
                MentionSuggestions(picker: MentionPicker(), text: .constant("@s")).frame(width: 420).padding(16)
            }
            .frame(width: size.width, height: size.height, alignment: .topLeading)
            .environment(model)
            .background(Color(nsColor: .windowBackgroundColor))
            let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: size.width, height: size.height), styleMask: [.borderless],
                                  backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            let host = NSHostingView(rootView: view)
            window.contentView = host
            window.orderFront(nil)
            try await Task.sleep(for: .milliseconds(800))
            host.layoutSubtreeIfNeeded()
            let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
            host.cacheDisplay(in: host.bounds, to: rep)
            window.orderOut(nil)
            logPNG("linkchips-mac-\(scheme == .dark ? "dark" : "light")", try XCTUnwrap(rep.representation(using: .png, properties: [:])))
        }
    }
}

/// Open a Reference… (⌥⌘L) on what has the keys (MB-660): each surface says what it names, and the place with the keys
/// (the sidebar, the thread list, the focused panel) is what the picker lists, its selection before its header.
@MainActor
final class SelectionRefsTests: XCTestCase {
    override func setUp() { RefSelection.shared.clear() }
    override func tearDown() { RefSelection.shared.clear() }

    private func entry(_ title: String, _ urls: [String], _ level: RefLevel, _ scope: RefScope, focused: Bool = true) -> RefSelection.Entry {
        RefSelection.Entry(title: title, targets: urls.map { RefTarget($0, URL(string: $0)!) }, level: level, scope: scope, focused: focused)
    }

    func testTheNearestLevelOfThePlaceWithTheKeysWins() {
        let s = RefSelection.shared
        let header = entry("Relay", ["pointman://channel/3"], .header, .panel)
        let post = entry("Loupe's post", ["pointman://member/loupe"], .selection, .panel)
        let other = entry("Another panel's post", ["pointman://member/james"], .selection, .panel, focused: false)
        let row = entry("Relay", ["pointman://thread/160"], .selection, .list)
        let (h, p, o, r) = (UUID(), UUID(), UUID(), UUID())
        s.set(h, header); s.set(o, other); s.set(r, row)
        XCTAssertEqual(s.current(in: .panel), header, "no post selected: the header; never an unfocused panel's")
        s.set(p, post)
        XCTAssertEqual(s.current(in: .panel), post, "a selected post comes before its header")
        XCTAssertEqual(s.current(in: .list), row)
        XCTAssertNil(s.current(in: .sidebar))
        s.set(p, nil)                                               // the post's no longer selected
        XCTAssertEqual(s.current(in: .panel), header)
        s.set(h, entry("Relay", [], .header, .panel))                // naming nothing is the same as not saying
        XCTAssertNil(s.current(in: .panel))
    }

    func testOfTwoAtTheSameLevelTheLatestSaidWins() {
        let s = RefSelection.shared
        let a = entry("First", ["pointman://thread/1"], .selection, .list), b = entry("Second", ["pointman://thread/2"], .selection, .list)
        let (x, y) = (UUID(), UUID())
        s.set(x, a); s.set(y, b)
        XCTAssertEqual(s.current(in: .list), b)
        s.set(x, entry("First again", ["pointman://thread/1"], .selection, .list))
        XCTAssertEqual(s.current(in: .list)?.title, "First again")
    }

    func testOptCmdLOpensThePickerForThePlaceWithTheKeys() {
        let model = AppModel(), nav = Navigator()
        let act = MacActions(model: model, nav: nav)
        XCTAssertFalse(act.can("task.references"), "nothing selected names anything")
        XCTAssertFalse(act.run("task.references"))
        let row = entry("#board-eng", ["pointman://channel/5", "pointman://member/james"], .selection, .sidebar)
        RefSelection.shared.set(UUID(), row)
        XCTAssertFalse(act.can("task.references"), "the sidebar's, while the keys are elsewhere")
        nav.keys(in: .sidebar, true)
        XCTAssertTrue(act.can("task.references"))
        XCTAssertTrue(act.run("task.references"))
        XCTAssertEqual(RefSelection.shared.asked, row)
        nav.keys(in: .sidebar, false)
    }

    func testThePickersRowsSayEachOnesStateAndFindItByItsLink() {
        let e = RefSelection.Entry(title: "Loupe's post", targets: [
            RefTarget("studio", URL(string: "pointman://machine/studio")!, symbol: "desktopcomputer", state: "online"),
            RefTarget("PFE-13 Relay numbers", URL(string: "pointman://item/PFE-13")!, symbol: "checklist")], level: .selection, scope: .panel)
        let rows = SelectionRefPicker.rows(e.targets)
        XCTAssertEqual(rows.map(\.title), ["studio", "PFE-13 Relay numbers"])
        XCTAssertEqual(rows.map(\.detail), ["online", nil])
        XCTAssertEqual(SelectionRefPicker.title(e), "Loupe's post refers to…")
        XCTAssertEqual(KeyPicks.filtered(rows, "machine").map(\.title), ["studio"], "typing what it is finds it")
        XCTAssertEqual(KeyPicks.filtered(rows, "num").map(\.title), ["PFE-13 Relay numbers"])
    }

    func testAPostsReferencesAreItsAuthorMachineAnswerTasksLinksFilesAndPlace() {
        let loupe = Member(id: 6, handle: "loupe", name: "Loupe", kind: "agent", description: nil, lastSeen: nil, wake: nil)
        var m = Message(id: 1601, channelId: 3, threadId: 160, author: loupe, body: "See MB-12 and https://example.com/a",
                        kind: "message", meta: [:], createdAt: 1_790_000_000, editedAt: nil, deleted: false, replyCount: 2,
                        lastReplyAt: nil, attachments: [], attachmentCount: 0, reactions: [], mentions: [])
        m.machine = "studio"
        m.replyTo = 1600
        m.items = [PostTask(id: "task_13", ref: "PFE-13", title: "Relay numbers", state: "Done", category: "done")]
        let urls = RefTargets.post(m, thread: (160, "Relay"), channel: (3, "#ops")).map(\.url.absoluteString)
        XCTAssertEqual(Array(urls.prefix(4)), ["pointman://member/loupe", "pointman://machine/studio",
                                               "pointman://thread/160?post=1600", "pointman://item/PFE-13"])
        XCTAssertTrue(urls.contains("https://example.com/a"), "\(urls)")
        XCTAssertTrue(urls.contains("pointman://thread/160?post=1601&side=1"), "its side thread: \(urls)")
        XCTAssertEqual(Array(urls.suffix(2)), ["pointman://thread/160", "pointman://channel/3"])
        XCTAssertEqual(Set(urls).count, urls.count, "each once")
    }
}

// MARK: MB-660 in Settings: what a row names opens it

extension ExtensionsSettingsTests {
    /// Each machine, agent and account an extension's row names is a link to it (MB-660); its words are as they were.
    func testARowsNamesOpenWhatTheyName() throws {
        let ordered = ExtensionList.ordered(try list())
        XCTAssertEqual(ordered.map { RefWords.text(ExtensionList.placeParts($0)) }, ordered.map(ExtensionList.place))
        XCTAssertEqual(ordered.map { ExtensionList.problemParts($0).map(RefWords.text) }, ordered.map(ExtensionList.problem))
        XCTAssertEqual(ordered.map { ExtensionList.signedInParts($0).map(RefWords.text) }, ordered.map(ExtensionList.signedIn))
        func links(_ parts: [RefWords.Part]?) -> [String] { RefWords.targets(parts ?? []).map(\.url.absoluteString) }
        XCTAssertEqual(links(ExtensionList.placeParts(ordered[0])), ["pointman://machine/studio", "pointman://machine/nixos"])
        XCTAssertEqual(links(ExtensionList.problemParts(ordered[0])), ["pointman://machine/nixos"], "where it's failing")
        XCTAssertEqual(links(ExtensionList.problemParts(ordered[1])), [], "Not connected names nothing")
        XCTAssertEqual(links(ExtensionList.placeParts(ordered[3])), ["pointman://member/loupe", "pointman://member/cairn"])
        XCTAssertEqual(links(ExtensionList.signedInParts(ordered[4])), ["pointman://machine/studio"])
        XCTAssertEqual(RefWords.text(ExtensionList.couldAddParts(["studio", "nixos"])), "Installed on studio, nixos; add it for the agents there?")
        XCTAssertEqual(GitHub.account("pointman-ai")?.absoluteString, "https://github.com/pointman-ai")
        let repo = GitHub.repoTargets("pointman-ai/pointman", followedIn: ["ch_5", "ch_9"], names: ["ch_5": "board-eng"])
        XCTAssertEqual(repo.map(\.title), ["pointman-ai/pointman on GitHub", "#board-eng", "#channel 9"])
        XCTAssertEqual(repo.map(\.url.absoluteString), ["https://github.com/pointman-ai/pointman", "pointman://channel/5", "pointman://channel/9"])
        let sent = GitHub.noteParts("Sent @james a one-time link to make it.")
        XCTAssertEqual(RefWords.text(sent), "Sent @james a one-time link to make it.")
        XCTAssertEqual(RefWords.targets(sent).map(\.url.absoluteString), ["pointman://member/james"])
        XCTAssertEqual(GitHub.noteParts("Finish on GitHub, then come back here."), [.words("Finish on GitHub, then come back here.")])
    }
}

extension AgentSettingsTests {
    /// How it runs: whoever edited it last opens their profile, its machine and profile are what ⌥⌘L lists (MB-660).
    func testWhoEditedItAndItsMachineOpen() throws {
        var a = try scene
        XCTAssertEqual(AgentSettings.targets(a).map(\.url.absoluteString), ["pointman://machine/studio"])
        a.source = "core"
        a.updatedBy = "james"
        a.profile = "pointman-dev"
        let parts = AgentSettings.sourceParts(a, by: "james")
        XCTAssertEqual(RefWords.text(parts), AgentSettings.source(a))
        XCTAssertEqual(RefWords.targets(parts).map(\.url.absoluteString), ["pointman://member/james"])
        XCTAssertEqual(AgentSettings.targets(a).map(\.url.absoluteString),
                       ["pointman://machine/studio", "pointman://extension/pointman-dev", "pointman://member/james"])
    }
}

@MainActor
final class SettingRefsTests: XCTestCase {
    private func links(_ parts: [RefWords.Part]) -> [String] { RefWords.targets(parts).map(\.url.absoluteString) }

    /// An MCP server's row: its secrets by name (a value never in a link), its agents and machines (MB-660).
    func testAnMcpServersNamesOpenAndNeverAValue() {
        let linear = McpServer(name: "linear", url: "https://mcp.linear.app/mcp",
                               headers: ["Authorization": "secret:LINEAR_TOKEN", "X-Team": "eng"], auth: .header,
                               agents: ["loupe", "cairn"], nodes: .some(["mac-m4"]))
        XCTAssertEqual(RefWords.text(McpText.authParts(linear)), McpText.auth(linear))
        XCTAssertEqual(links(McpText.authParts(linear)), ["pointman://secret/LINEAR_TOKEN"], "a typed value stays words")
        XCTAssertEqual(RefWords.text(McpText.whoParts(linear)), "\(McpText.agents(linear.agents)) · \(McpText.nodes(linear.nodes))")
        XCTAssertEqual(links(McpText.whoParts(linear)), ["pointman://member/cairn", "pointman://member/loupe", "pointman://machine/mac-m4"])
        let notion = McpServer(name: "notion", url: "https://mcp.notion.com/mcp", auth: .oauth, agents: [], signedIn: ["mac-m4"])
        XCTAssertEqual(RefWords.text(McpText.authParts(notion, machines: ["mac-m4", "nixos"])), "Signed in on mac-m4, not nixos")
        XCTAssertEqual(links(McpText.authParts(notion, machines: ["mac-m4", "nixos"])), ["pointman://machine/mac-m4", "pointman://machine/nixos"])
        XCTAssertEqual(RefWords.text(McpText.whoParts(notion)), "No agents yet · Every machine")
        XCTAssertEqual(links(McpText.whoParts(notion)), [])
        let failing = (text: "Failing on mac-m4: LINEAR_TOKEN isn't sealed to mac-m4 yet", failing: true, machine: "mac-m4")
        XCTAssertEqual(RefWords.text(McpText.notRunningParts(failing)), failing.text)
        XCTAssertEqual(links(McpText.notRunningParts(failing)), ["pointman://machine/mac-m4"])
    }

    /// A vault row's line: who has it, who used it last and where, each opening; the same words (MB-660).
    func testAVaultRowsPeopleAndMachineOpen() {
        let run = VaultLogEntry(id: 1, action: "run", version: 2, by: "scene", machine: "studio", detail: nil, at: 0)
        let item = VaultItem(name: "GRAFANA_KEY", note: nil, kind: "env", keys: nil, createdBy: "james", createdAt: 0, revokedAt: nil,
                             revokedBy: nil, version: 2, expiresAt: nil, expired: false, access: ["james", "scene"], machines: ["studio"],
                             versions: [], log: [run])
        XCTAssertEqual(RefWords.text(VaultText.summaryParts(item)), VaultText.summary(item))
        XCTAssertEqual(links(VaultText.summaryParts(item)),
                       ["pointman://member/james", "pointman://member/scene", "pointman://member/scene", "pointman://machine/studio"])
        let resealed = VaultLogEntry(id: 2, action: "resealed", version: 3, by: nil, machine: "nixos", detail: nil, at: 0)
        XCTAssertEqual(RefWords.text(VaultText.actionParts(resealed)), VaultText.action(resealed))
        XCTAssertEqual(links(VaultText.actionParts(resealed)), ["pointman://machine/nixos"])
    }

    /// A row's links come after it by keys, even one drawn where the row starts; then the next row (SettingStop.swift).
    func testARowsLinksFollowIt() {
        let order = SettingStopOrder()
        order.set("security.machine.nixos", CGPoint(x: 20, y: 200))
        order.set("security.machine.studio.ref.machine.studio", CGPoint(x: 20, y: 101))     // its chip, at its corner
        order.set("security.machine.studio", CGPoint(x: 20, y: 100))
        order.set("security.machine.studio.ref.member.james", CGPoint(x: 60, y: 140))       // a line below
        XCTAssertEqual(order.ids, ["security.machine.studio", "security.machine.studio.ref.machine.studio",
                                   "security.machine.studio.ref.member.james", "security.machine.nixos"])
        XCTAssertEqual(SettingRefs.stop("agents.extension.blender", URL(string: "pointman://machine/nixos")!),
                       "agents.extension.blender.ref.machine.nixos")
    }

    /// Drawn on a page: each link in a row's line is a stop after the row's, and Return on one opens its link as a click
    /// does (the page's openURL), not the row's action (MB-660).
    func testReturnOnALinkOpensIt() async throws {
        let order = SettingStopOrder()
        var current: String? = nil
        var opened: [URL] = []
        var rowActed = 0
        let stops = SettingStops(current: Binding(get: { current }, set: { current = $0 }), order: order, back: {})
        let parts = ExtensionList.couldAddParts(["studio", "nixos"])
        let view = Form {
            VStack(alignment: .leading) {
                Text("Blender")
                RefWords(parts, stop: "agents.extension.blender").font(.caption)
            }
            .settingStop("agents.extension.blender", activate: { rowActed += 1 })
            Text("Next").settingStop("agents.extension.comfy")
        }
        .formStyle(.grouped)
        .environment(\.settingStops, stops)
        .environment(\.openURL, OpenURLAction { opened.append($0); return .handled })
        .frame(width: 460, height: 300)
        let host = NSHostingView(rootView: view)
        let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 460, height: 300), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.contentView = host
        window.orderFront(nil)
        defer { window.orderOut(nil); window.contentView = nil }
        for _ in 0..<40 where order.ids.count < 4 { try await Task.sleep(for: .milliseconds(50)) }
        XCTAssertEqual(order.ids, ["agents.extension.blender", "agents.extension.blender.ref.machine.studio",
                                   "agents.extension.blender.ref.machine.nixos", "agents.extension.comfy"])
        XCTAssertEqual(order.next(after: "agents.extension.blender", by: 1), "agents.extension.blender.ref.machine.studio", "↓ from the row")
        // Return on a stop is its activate (SettingStopOrder.press; KeyPress has no initializer to post one)
        order.actions("agents.extension.blender.ref.machine.nixos")?.activate?()
        XCTAssertEqual(opened.map(\.absoluteString), ["pointman://machine/nixos"])
        XCTAssertEqual(rowActed, 0, "the link's own, not the row's")
        order.actions("agents.extension.blender")?.activate?()
        XCTAssertEqual(rowActed, 1)
        XCTAssertNil(current)
    }

    /// The Mac's Settings window: a secret's link and Settings' own land in Settings; the rest open in the main window.
    func testWhatLandsInSettings() {
        XCTAssertTrue(SettingsView.landsHere(Ref.secret("GRAFANA_KEY")))
        XCTAssertTrue(SettingsView.landsHere(SettingsNav.link(.security, item: SettingsItem.vault.id)))
        XCTAssertFalse(SettingsView.landsHere(Ref.machine("studio")))
        XCTAssertFalse(SettingsView.landsHere(Ref.member("loupe")))
        XCTAssertFalse(SettingsView.landsHere(URL(string: "https://github.com/pointman-ai")!))
    }
}

/// MB-697: refreshes drain cancelled requests, including transports that ignore cancellation.
@MainActor
final class TelemetryRefreshTests: XCTestCase {
    func testNewSelectionWaitsForOldRequestAndDiscardsItsResult() async {
        let state = TelemetryRequestState()
        var release: CheckedContinuation<Void, Never>?
        var firstStarted = false
        var secondStarted = false
        var secondEntered = false
        let first = Task {
            await state.load {
                firstStarted = true
                await withCheckedContinuation { release = $0 }
                return TelemetryBoard(panels: [], layout: [.init(panel: "old", size: "full")])
            }
        }
        while !firstStarted { await Task.yield() }
        let second = Task {
            secondEntered = true
            await state.load {
                secondStarted = true
                return TelemetryBoard(panels: [], layout: [.init(panel: "new", size: "full")])
            }
        }
        while !secondEntered { await Task.yield() }
        XCTAssertFalse(secondStarted)
        release?.resume()
        await first.value
        await second.value
        XCTAssertTrue(secondStarted)
        XCTAssertEqual(state.board?.layout?.first?.panel, "new")
        XCTAssertFalse(state.loading)
    }

    func testOffscreenCancellationDiscardsLateResponseAndKeepsExistingBoard() async {
        let state = TelemetryRequestState(board: TelemetryBoard(panels: [], layout: [.init(panel: "cached", size: "full")]))
        var release: CheckedContinuation<Void, Never>?
        let load = Task {
            await state.load {
                await withCheckedContinuation { release = $0 }
                return TelemetryBoard(panels: [], layout: [.init(panel: "late", size: "full")])
            }
        }
        while release == nil { await Task.yield() }
        state.cancel()
        XCTAssertFalse(state.loading)
        release?.resume()
        await load.value
        XCTAssertEqual(state.board?.layout?.first?.panel, "cached")
        XCTAssertNil(state.error)
    }

    func testParentCancellationDoesNotShowError() async {
        let state = TelemetryRequestState()
        var started = false
        let load = Task {
            await state.load {
                started = true
                try await Task.sleep(for: .seconds(60))
                return TelemetryBoard(panels: [])
            }
        }
        while !started { await Task.yield() }
        load.cancel()
        await load.value
        XCTAssertNil(state.board)
        XCTAssertNil(state.error)
        XCTAssertFalse(state.loading)
    }

    func testFailedRefreshRetainsBoardAndRetryClearsError() async {
        let state = TelemetryRequestState(board: TelemetryBoard(panels: []))
        await state.load { throw URLError(.notConnectedToInternet) }
        XCTAssertNotNil(state.board)
        XCTAssertNotNil(state.error)
        await state.load { TelemetryBoard(panels: []) }
        XCTAssertNil(state.error)
        XCTAssertFalse(state.loading)
    }
}

/// Render the production panel grid with six stacked series (top five plus Other).
@MainActor
final class TelemetryRenderTests: XCTestCase {
    func testRenderTelemetryBreakdown() throws {
        // Use the built-in palette so a person's monochrome/custom theme cannot mask missing bars.
        let defaults = UserDefaults.standard
        let previousLook = defaults.object(forKey: Look.key)
        defer {
            if let previousLook { defaults.set(previousLook, forKey: Look.key) }
            else { defaults.removeObject(forKey: Look.key) }
            ActiveLook.shared.reload()
        }
        let names = ["loupe", "shipwright", "boardsmith", "telemetry", "scene", "Other"]
        let rows: [[Any]] = (0..<3).flatMap { day in
            names.enumerated().map { index, name in
                ["2026-10-\(25 + day)", name, (index + 1) * (day + 1) * 12500] as [Any]
            }
        }
        let json: [String: Any] = [
            "type": "bar", "title": "Output tokens", "palette": "categorical", "annotations": [],
            "data": ["columns": ["day", "agent", "tokens"], "rows": rows],
            "encoding": ["x": ["field": "day", "type": "temporal"],
                         "y": ["field": "tokens", "type": "quantitative"],
                         "series": ["field": "agent", "type": "nominal"]],
            "options": ["stacked": true, "normalized": false, "grouped": false, "legend": true, "sort_direction": "asc"]
        ]
        let spec = try JSONDecoder().decode(ChartSpec.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertTrue(spec.options.stacked)
        XCTAssertEqual(ChartTheme.unique(rows.compactMap { $0[1] as? String }).count, 6)
        let board = TelemetryBoard(panels: [.init(panel: "output_tokens", size: "full", spec: spec, drill: nil)])
        for width in [CGFloat(390), 800] {
            for scheme in [ColorScheme.light, .dark] {
                let theme = try XCTUnwrap(ThemeRegistry.shared.theme(scheme == .dark ? "night" : "day"))
                defaults.set(theme.id, forKey: Look.key)
                ActiveLook.shared.reload()
                XCTAssertEqual(ActiveLook.shared.shown(scheme).id, theme.id)
                // Resolve the same six colours as the chart, including dynamic system colours.
                let expectedColors = try ChartTheme.scale(spec, names: names).range.map { color in
                    let swatch = ImageRenderer(content: Rectangle().fill(color).frame(width: 8, height: 8)
                        .environment(\.colorScheme, scheme))
                    let image = try XCTUnwrap(swatch.cgImage)
                    let pixels = try XCTUnwrap(Self.rgbaPixels(image))
                    let center = (image.height / 2 * image.width + image.width / 2) * 4
                    return Array(pixels[center..<(center + 3)])
                }
                for size in [DynamicTypeSize.large, .accessibility5] {
                    let content = TelemetryPanels(panels: board.panels, width: width - 32)
                        .padding(16)
                        .dynamicTypeSize(size)
                        .frame(width: width)
                        .fixedSize(horizontal: false, vertical: true)
                        .background { SkyBackground() }
                        .lookPalette(theme)
                        .environment(\.colorScheme, scheme)
                    let renderer = ImageRenderer(content: content)
                    renderer.scale = 2
                    let cgImage = try XCTUnwrap(renderer.cgImage)
                    let counts = Self.seriesPixelCounts(cgImage, colors: expectedColors)
                    XCTAssertEqual(counts.count, 6)
                    XCTAssertTrue(counts.allSatisfy { $0 >= 4 },
                                  "All six series must be visible (bar or legend): \(counts); \(width), \(scheme), \(size)")
                    #if os(macOS)
                    let image = try XCTUnwrap(renderer.nsImage)
                    let rep = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(image.tiffRepresentation)))
                    let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
                    #else
                    let png = try XCTUnwrap(renderer.uiImage?.pngData())
                    #endif
                    let name = "telemetry-\(Int(width))-\(scheme)-\(size.isAccessibilitySize ? "ax5" : "default").png"
                    let url = FileManager.default.temporaryDirectory.appendingPathComponent(name)
                    try png.write(to: url)
                    print("telemetry render:", url.path)
                }
            }
        }
    }

    /// Read every pixel at native resolution: thin bars and small legend swatches must survive.
    private static func rgbaPixels(_ image: CGImage) -> [UInt8]? {
        var pixels = [UInt8](repeating: 0, count: image.width * image.height * 4)
        let drawn = pixels.withUnsafeMutableBytes { bytes -> Bool in
            guard let context = CGContext(data: bytes.baseAddress, width: image.width, height: image.height,
                                          bitsPerComponent: 8, bytesPerRow: image.width * 4,
                                          space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                          bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue
                                              | CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            return true
        }
        return drawn ? pixels : nil
    }

    /// Match the chart's expected colours, not how much of the image the bars fill.
    /// Four interior pixels per series tolerate antialiasing but still reject blank/placeholder images.
    private static func seriesPixelCounts(_ image: CGImage, colors: [[UInt8]]) -> [Int] {
        guard let pixels = rgbaPixels(image) else { return [] }
        var counts = [Int](repeating: 0, count: colors.count)
        var remaining = colors.count
        for pixel in stride(from: 0, to: pixels.count, by: 4) where pixels[pixel + 3] >= 250 {
            for (index, color) in colors.enumerated() where counts[index] < 4 {
                if abs(Int(pixels[pixel]) - Int(color[0])) <= 8,
                   abs(Int(pixels[pixel + 1]) - Int(color[1])) <= 8,
                   abs(Int(pixels[pixel + 2]) - Int(color[2])) <= 8 {
                    counts[index] += 1
                    if counts[index] == 4 { remaining -= 1 }
                    if remaining == 0 { return counts }
                }
            }
        }
        return counts
    }

    private static let testColors: [[UInt8]] = [
        [0, 112, 143], [238, 92, 42], [10, 13, 20], [154, 82, 0], [85, 93, 112], [0, 199, 190]
    ]

    private static func containsSeriesPixels(_ image: CGImage) -> Bool {
        let counts = seriesPixelCounts(image, colors: testColors)
        return counts.count == 6 && counts.allSatisfy { $0 >= 4 }
    }

    func testImageCheckRejectsBackgroundOnlyRenders() throws {
        let context = try XCTUnwrap(CGContext(data: nil, width: 160, height: 120, bitsPerComponent: 8,
                                              bytesPerRow: 640, space: CGColorSpaceCreateDeviceRGB(),
                                              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        for white in [CGFloat(0), 1] {
            context.setFillColor(CGColor(gray: white, alpha: 1))
            context.fill(CGRect(x: 0, y: 0, width: 160, height: 120))
            XCTAssertFalse(Self.containsSeriesPixels(try XCTUnwrap(context.makeImage())))
        }
        let gradient = try XCTUnwrap(CGGradient(colorsSpace: CGColorSpaceCreateDeviceRGB(),
                                                colors: [CGColor(red: 0.02, green: 0.04, blue: 0.2, alpha: 1),
                                                         CGColor(red: 0.2, green: 0.4, blue: 0.8, alpha: 1)] as CFArray,
                                                locations: [0, 1]))
        context.drawLinearGradient(gradient, start: .zero, end: CGPoint(x: 160, y: 120), options: [])
        XCTAssertFalse(Self.containsSeriesPixels(try XCTUnwrap(context.makeImage())))
        // An unsupported-view warning adds one hue, which must not count as a chart.
        context.setFillColor(CGColor(red: 1, green: 0.3, blue: 0, alpha: 1))
        context.fill(CGRect(x: 70, y: 45, width: 20, height: 30))
        XCTAssertFalse(Self.containsSeriesPixels(try XCTUnwrap(context.makeImage())))
    }

    func testImageCheckAcceptsThinSeriesAndRejectsMissingSeries() throws {
        let context = try XCTUnwrap(CGContext(data: nil, width: 1600, height: 600, bitsPerComponent: 8,
                                              bytesPerRow: 6400, space: CGColorSpace(name: CGColorSpace.sRGB)!,
                                              bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(gray: 1, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: 1600, height: 600))
        for (index, color) in Self.testColors.enumerated() {
            context.setFillColor(try XCTUnwrap(CGColor(colorSpace: CGColorSpace(name: CGColorSpace.sRGB)!,
                                                      components: color.map { CGFloat($0) / 255 } + [1])))
            context.fill(CGRect(x: index * 10, y: 20, width: 1, height: 8))
            let image = try XCTUnwrap(context.makeImage())
            if index < 5 { XCTAssertFalse(Self.containsSeriesPixels(image)) }
            else { XCTAssertTrue(Self.containsSeriesPixels(image)) }
        }
    }

}

/// No page fills the window (MB-737; James, thread 649 [27860]): a profile, a file, a post's files and a task's card each
/// open as a panel beside the others, the one already showing it takes the focus, and a saved layout brings them back.
@MainActor
final class RoutesOpenPanelsTests: XCTestCase {
    override func setUp() { UserDefaults.standard.removeObject(forKey: Panels.key) }
    override func tearDown() { UserDefaults.standard.removeObject(forKey: Panels.key) }

    private func threadOpen() -> Navigator {
        let nav = Navigator()
        nav.sidebar = .channel(1)
        nav.show(thread: 40)
        nav.panels.show(thread: 40)
        return nav
    }

    func testAProfileOpensAPanelBesideTheThread() {
        let nav = threadOpen()
        nav.open(.profile("Loupe"))
        XCTAssertEqual(nav.panels.count, 2)
        XCTAssertEqual(nav.panels.focusedPanel?.content, .profile("Loupe"))
        XCTAssertTrue(nav.panels.tree.leaves.contains { $0.content?.isThread(40) == true }, "the thread is still there")
        nav.open(.profile("loupe"))                                  // already open: it takes the focus, no second panel
        XCTAssertEqual(nav.panels.count, 2)
        nav.open(.profile("shipwright"))
        XCTAssertEqual(nav.panels.count, 3)
    }

    func testAProfileClosesLikeAnyPanel() throws {
        let nav = threadOpen()
        nav.open(.profile("loupe"))
        nav.panels.close(try XCTUnwrap(nav.panels.focusedPanel).id)
        XCTAssertTrue(nav.panels.isSingle)
    }

    func testAPostsFilesAndATasksCardOpenPanelsToo() {
        let nav = threadOpen()
        nav.open(.message(77))
        XCTAssertEqual(nav.panels.focusedPanel?.content, .attachments(of: 77))
        nav.open(.item("MB-737"))
        XCTAssertEqual(nav.panels.focusedPanel?.content, .item("MB-737"))
        nav.open(.asset(12))
        XCTAssertEqual(nav.panels.focusedPanel?.content?.kind, .file)
        nav.open(.asset(12, seek: 5))                                // the same file: its panel, at the new place
        XCTAssertEqual(nav.panels.count, 4)
        XCTAssertEqual(nav.panels.focusedPanel?.content?.seek, 5)
    }

    func testTheyOpenWithNoThreadOpenToo() {
        let nav = Navigator()
        nav.sidebar = .today
        nav.open(.profile("james"))
        XCTAssertEqual(nav.panels.focusedPanel?.content, .profile("james"))
    }

    func testTheyAreKeptInALayout() {
        let kept = [PanelContent.profile("loupe"), .item("MB-737"), .attachments(of: 77),
                    PanelContent(kind: .file, thread: 40, asset: 12, version: 3, seek: 81.5)]
        for content in kept {
            XCTAssertEqual(PanelLayoutBridge.content(PanelLayoutBridge.spec(content)), content)
        }
    }
}

/// The Inbox's two tabs on the Mac (MB-849), by day and by night, off screen: For you with Asked of you's orange group on
/// top (never red), the second one picked; and Pinned by newest activity, one with "2 new". PNGs go to the log
/// (macos/Tools/render-from-log.py): inbox-mac-asked-light, …-pinned-dark.
@MainActor
final class InboxAskedPinnedRenderTests: XCTestCase {
    private func model() throws -> AppModel {
        let model = AppModel()
        func decode<T: Decodable>(_ type: T.Type, _ json: [String: Any]) throws -> T {
            try API.decoder.decode(T.self, from: JSONSerialization.data(withJSONObject: json))
        }
        // James is id 1, as the typed fixtures have him: the Directory outlives this class, and later tests (ThreadArchiveTests'
        // "Archived by you") find him there by handle
        let people: [[String: Any]] = [["id": 1, "handle": "james", "name": "James", "kind": "human"],
                                       ["id": 4, "handle": "shipwright", "name": "Shipwright", "kind": "agent"],
                                       ["id": 5, "handle": "boardsmith", "name": "Boardsmith", "kind": "agent"]]
        model.members = try people.map { try decode(Member.self, $0) }
        model.me = model.members.first
        Directory.shared.learn(members: model.members)        // the test host's app may have taught it the real board's
        let now = Date().timeIntervalSince1970
        model.channels = try [(3, "board-eng"), (7, "pm-wake")].map { id, name in
            try decode(Channel.self, ["id": id, "name": name, "kind": "channel", "created_at": now - 86400, "unread": 0,
                                      "last_read": 0, "mentions": 0, "title": "#\(name)"])
        }
        Directory.shared.learn(channels: model.channels)
        func ask(_ id: Int, _ kind: String, by: Int, in channel: Int, _ title: String, _ text: String, ago: Double) throws -> NeedsYouItem {
            let who = people.first { $0["id"] as? Int == by }!
            return try decode(NeedsYouItem.self, [
                "kind": kind, "thread": ["id": 700 + id, "title": title],
                "channel": ["id": channel, "name": channel == 3 ? "board-eng" : "pm-wake", "kind": "channel"],
                "message": ["id": id, "channel_id": channel, "thread_id": 700 + id, "author": who, "body": text, "kind": "message",
                            "meta": [:], "created_at": now - ago, "deleted": false, "reply_count": 0, "attachments": [],
                            "attachment_count": 0, "reactions": [], "mentions": ["james"]]])
        }
        model.keepAsked([try ask(1, "request", by: 4, in: 7, "Google sign-in", "Run /gcal add work when you're at the Mac.", ago: 7200),
                         try ask(2, "question", by: 5, in: 3, "mac-m4's charger", "@james is a 140 W charger on mac-m4 today?", ago: 5400)])
        func pin(_ post: Int, side: Bool, title: String, channel: Int, text: String, active: Double, unread: Int) -> PostPin {
            var p = PostPin(post: post, thread: 800 + post, channel: channel, side: side, pinnedAt: now - 86400, author: "shipwright",
                            authorLabel: "@shipwright", excerpt: text, threadTitle: title,
                            channelName: channel == 3 ? "#board-eng" : "#pm-wake", missing: false)
            p.activeAt = now - active
            p.unread = unread
            return p
        }
        model.pins.took([pin(10, side: false, title: "nov04-b release", channel: 7, text: "Release nov04-b: three PRs", active: 3600, unread: 0),
                         pin(11, side: true, title: "MB-854 · new posts never move the view", channel: 3,
                             text: "New posts never move the view", active: 240, unread: 2)], whole: true)
        return model
    }

    func testTheInboxsTabs() async throws {
        for pinned in [false, true] {
            for dark in [false, true] {
                let model = try model()
                let window = NSWindow(contentRect: NSRect(x: -6000, y: 0, width: 440, height: 420), styleMask: [.borderless],
                                      backing: .buffered, defer: false)
                window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                let host = NSHostingView(rootView: InboxListView(pinned: pinned)
                    .environment(model).environment(Navigator())
                    .paneBackdrop(.sky)
                    .background(Color(nsColor: .windowBackgroundColor)))
                window.contentView = host
                window.orderFront(nil)
                try await Task.sleep(for: .seconds(2))
                host.layoutSubtreeIfNeeded()
                let rep = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: rep)
                window.orderOut(nil)
                window.contentView = nil
                logPNG("inbox-mac-\(pinned ? "pinned" : "asked")-\(dark ? "dark" : "light")",
                       try XCTUnwrap(rep.representation(using: .png, properties: [:])))
            }
        }
    }
}
