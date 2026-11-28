import XCTest
@testable import MessageBoard

/// A channel opens on its newest posts and pages back as you scroll up (MB-200, Support/ChannelPages.swift).
final class ChannelPagesTests: XCTestCase {
    private func post(_ id: Int, by author: Int = 2, body: String = "", deleted: Bool = false) -> Message {
        Message(id: id, channelId: 1,
                author: Member(id: author, handle: "m\(author)", name: "M\(author)", kind: "human", description: nil,
                               lastSeen: nil, wake: nil),
                body: body, kind: "message", meta: [:], createdAt: Double(id), editedAt: nil, deleted: deleted,
                attachments: [], attachmentCount: 0, reactions: [], mentions: [])
    }

    private func posts(_ ids: ClosedRange<Int>) -> [Message] { ids.map { post($0) } }

    private func page(_ ids: ClosedRange<Int>, earlier: Bool = true) -> ChannelPages.Page {
        ChannelPages.Page(posts: posts(ids), earlier: earlier ? "post_\(ids.lowerBound)" : nil)
    }

    func testAPostSentWhileAReloadWasOutStays() {
        // 322 was sent and shown while a reload asked when 321 was newest; core answered before it went out
        let loaded = ChannelPages.Page(posts: posts(271...322), earlier: "post_271")
        let merged = ChannelPages.merged(loaded, newest: page(272...321), knownBefore: 321)
        XCTAssertEqual(merged.posts.map(\.id), Array(271...322))
        // a short channel too
        let short = ChannelPages.merged(.init(posts: posts(1...13), earlier: nil), newest: page(1...12, earlier: false),
                                       knownBefore: 12)
        XCTAssertEqual(short.posts.map(\.id), Array(1...13))
        // but a post deleted before the reload (in what was loaded then) goes
        let deleted = ChannelPages.merged(.init(posts: posts(1...13), earlier: nil), newest: page(1...12, earlier: false),
                                         knownBefore: 13)
        XCTAssertEqual(deleted.posts.map(\.id), Array(1...12))
    }

    func testAShortChannelIsWholeFromTheStart() {
        let opened = ChannelPages.merged(.init(posts: [], earlier: nil), newest: page(1...12, earlier: false))
        XCTAssertEqual(opened.posts.map(\.id), Array(1...12))
        XCTAssertNil(opened.earlier)
        XCTAssertFalse(ChannelPages.needsEarlier(opened, focus: 3, unread: 12, me: 9, whole: true))
    }

    func testAReloadKeepsTheEarlierPostsLoaded() {
        // scrolled back to 151; a new post (321) moves the newest page on by one
        let loaded = ChannelPages.Page(posts: posts(151...320), earlier: "post_151")
        let merged = ChannelPages.merged(loaded, newest: page(272...321))
        XCTAssertEqual(merged.posts.map(\.id), Array(151...321))
        XCTAssertEqual(merged.earlier, "post_151")
    }

    func testAReloadShowsEditsAndDeletesInTheNewestPage() {
        let loaded = ChannelPages.Page(posts: posts(201...320), earlier: "post_201")
        var fresh = posts(270...320).filter { $0.id != 300 }      // 300 deleted, 310 edited
        fresh[fresh.firstIndex { $0.id == 310 }!] = post(310, body: "edited")
        let merged = ChannelPages.merged(loaded, newest: .init(posts: fresh, earlier: "post_270"))
        XCTAssertFalse(merged.posts.contains { $0.id == 300 })
        XCTAssertEqual(merged.posts.first { $0.id == 310 }?.body, "edited")
        XCTAssertEqual(merged.posts.first?.id, 201)
        XCTAssertEqual(merged.posts.count, 119)
    }

    func testMoreNewPostsThanAPageStartsAgainFromThem() {
        // 60 posts since: the newest page doesn't meet what's loaded, so there'd be a hole
        let loaded = ChannelPages.Page(posts: posts(251...320), earlier: "post_251")
        let merged = ChannelPages.merged(loaded, newest: page(331...380))
        XCTAssertEqual(merged.posts.map(\.id), Array(331...380))
        XCTAssertEqual(merged.earlier, "post_331")
    }

    func testAChannelThatShrankUnderAPageIsWhole() {
        let loaded = ChannelPages.Page(posts: posts(1...51), earlier: nil)
        let merged = ChannelPages.merged(loaded, newest: .init(posts: posts(1...49), earlier: nil))
        XCTAssertEqual(merged.posts.map(\.id), Array(1...49))
        XCTAssertNil(merged.earlier)
    }

    func testEarlierPagesGoAboveWithoutDoubles() {
        let all = ChannelPages.prepended(page(221...271), to: posts(271...320))
        XCTAssertEqual(all.posts.map(\.id), Array(221...320))
        XCTAssertEqual(all.earlier, "post_221")
        let first = ChannelPages.prepended(.init(posts: posts(1...20), earlier: nil), to: all.posts)
        XCTAssertEqual(first.posts.first?.id, 1)
        XCTAssertNil(first.earlier)
    }

    func testPagesBackToAPostYouWereSentTo() {
        let opened = page(271...320)
        XCTAssertTrue(ChannelPages.needsEarlier(opened, focus: 20, unread: 0, me: 9))
        XCTAssertFalse(ChannelPages.needsEarlier(opened, focus: 300, unread: 0, me: 9))
        XCTAssertFalse(ChannelPages.needsEarlier(opened, focus: nil, unread: 0, me: 9))
        XCTAssertFalse(ChannelPages.needsEarlier(.init(posts: posts(1...320), earlier: nil), focus: 20, unread: 0, me: 9))
    }

    func testPagesBackToTheFirstUnread() {
        // others' posts: 60 unread is more than the newest page holds
        let opened = page(271...320)
        XCTAssertFalse(ChannelPages.needsEarlier(opened, focus: nil, unread: 12, me: 9))
        XCTAssertTrue(ChannelPages.needsEarlier(opened, focus: nil, unread: 60, me: 9))
        let back = ChannelPages.prepended(page(71...270), to: opened.posts)
        XCTAssertFalse(ChannelPages.needsEarlier(back, focus: nil, unread: 60, me: 9))
        XCTAssertEqual(ReadPlace.firstUnread(in: back.posts, unread: 60, me: 9), 261)
    }

    func testANewPostsReloadAddsOnlyWhatsAfter() {
        // 322 sent from here and 321 drawn from its event are already shown; core has 321–323
        var shown = posts(271...320) + [post(322, by: 9)]
        shown.insert(post(321, body: "from the event"), at: 50)
        let all = ChannelPages.appended([post(321, body: "as core has it"), post(322, by: 9), post(323)], to: shown)
        XCTAssertEqual(all.map(\.id), Array(271...323))
        XCTAssertEqual(all.first { $0.id == 321 }?.body, "as core has it")
    }

    func testEditsReactionsAndDeletesApplyInPlace() {
        let shown = posts(1...5)
        var edited = post(1, body: "reworded")
        edited.reactions = [Reaction(emoji: "👍", count: 1, handles: ["m2"], mine: false)]
        let changed = ChannelPages.changed(shown, edited: [edited, post(99, body: "not loaded")], removed: [3])
        XCTAssertEqual(changed?.map(\.id), [1, 2, 4, 5])
        XCTAssertEqual(changed?.first?.body, "reworded")
        XCTAssertEqual(changed?.first?.reactions.count, 1)
        XCTAssertNil(ChannelPages.changed(shown, edited: [post(99)], removed: [42]), "nothing loaded changed")
    }

    func testThePostsOnScreenStayPutAsEarlierOnesGoIn() {
        let scroll = ChannelScroll()
        XCTAssertNil(scroll.moved(to: .init(top: 300, height: 7_000)), "scrolling alone moves nothing")
        scroll.prepend()
        XCTAssertNil(scroll.moved(to: .init(top: 300, height: 7_000)), "not grown yet")
        XCTAssertEqual(scroll.moved(to: .init(top: 300, height: 14_200)), 7_500, "down by what went in")
        XCTAssertNil(scroll.moved(to: .init(top: 7_500, height: 14_200)), "once")
    }

    /// A wait for the scroll view ends when the channel goes off screen, where it says nothing more: you went
    /// back as earlier posts came, and the wait went round 20 times a second for as long as the app ran
    /// (iobugs, channel 7376).
    @MainActor
    func testTheEndIsShownOnceTheLastPostsBottomIs() {
        XCTAssertTrue(ChannelScroll.endShown(fromEnd: 0))         // at the very end
        XCTAssertTrue(ChannelScroll.endShown(fromEnd: -300))      // a short channel, less than its room
        XCTAssertTrue(ChannelScroll.endShown(fromEnd: 9))         // the last post's bottom, just on screen
        XCTAssertFalse(ChannelScroll.endShown(fromEnd: 10))
        XCTAssertFalse(ChannelScroll.endShown(fromEnd: 400))
        XCTAssertTrue(ChannelScroll.endShown(fromEnd: 0, margin: 0))    // a task with no comments: its last line's bottom
        XCTAssertFalse(ChannelScroll.endShown(fromEnd: 1, margin: 0))
    }

    func testWaitingOnTheScrollViewEndsOffScreen() async {
        let scroll = ChannelScroll()
        scroll.prepend()
        final class Shown: @unchecked Sendable { var now = true }
        let shown = Shown()
        Task { @MainActor in try? await Task.sleep(for: .milliseconds(200)); shown.now = false }
        let start = Date()
        let landed = await ChannelScroll.wait(until: { scroll.prepending == nil }, while: { shown.now })
        XCTAssertFalse(landed)
        XCTAssertLessThan(Date().timeIntervalSince(start), 2, "it stopped once off screen")
        scroll.moving = false
        let still = await ChannelScroll.wait(until: { !scroll.moving }, while: { false })
        XCTAssertTrue(still, "done already: off screen or not")
    }

    /// An earlier page with nothing new (all loaded already, or empty) puts nothing in above, so there's no
    /// growth to wait for.
    func testAnEarlierPageOfKnownPostsAddsNothing() {
        let loaded = page(51...100).posts
        XCTAssertEqual(ChannelPages.prepended(page(51...60), to: loaded).posts.count, loaded.count)
        XCTAssertEqual(ChannelPages.prepended(.init(posts: [], earlier: nil), to: loaded).posts.count, loaded.count)
    }

    func testATaskCardsChannelIsWhole() {
        XCTAssertTrue(ChannelPages.needsEarlier(page(271...320), focus: nil, unread: 0, me: 9, whole: true))
    }

    // MARK: where opening a channel lands (OpenMark, ChannelOpens; James, channel 649 [17099])

    func testOpeningLandsOnTheNewestOrTheFirstUnread() {
        let shown = posts(1...10)
        // opened by you with nothing new: its newest post
        XCTAssertEqual(OpenMark.post(in: shown, seen: nil, firstUnread: nil, me: 9, opened: true), 10)
        // posts you hadn't read: the first of them, however it opened
        XCTAssertEqual(OpenMark.post(in: shown, seen: nil, firstUnread: 7, me: 9, opened: true), 7)
        XCTAssertEqual(OpenMark.post(in: shown, seen: nil, firstUnread: 7, me: 9, opened: false), 7)
        // a tab or panel coming back with nothing new: no mark
        XCTAssertNil(OpenMark.post(in: shown, seen: nil, firstUnread: nil, me: 9, opened: false))
        // nothing to mark in an empty channel, and a deleted newest post isn't where it lands
        XCTAssertNil(OpenMark.post(in: [], seen: nil, firstUnread: nil, me: 9, opened: true))
        XCTAssertEqual(OpenMark.post(in: posts(1...4) + [post(5, deleted: true)], seen: nil, firstUnread: nil, me: 9, opened: true), 4)
    }

    func testComingBackMarksOnlyWhatCameMeanwhile() {
        // it had shown up to 10; 11 is yours (from another device), 12 someone else's
        let shown = posts(1...10) + [post(11, by: 9), post(12)]
        XCTAssertEqual(OpenMark.post(in: shown, seen: 10, firstUnread: nil, me: 9, opened: false), 12)
        XCTAssertEqual(OpenMark.post(in: shown, seen: 10, firstUnread: nil, me: 9, opened: true), 12)
        // nothing since: none coming back, the newest opened again by you
        XCTAssertNil(OpenMark.post(in: shown, seen: 12, firstUnread: nil, me: 9, opened: false))
        XCTAssertEqual(OpenMark.post(in: shown, seen: 12, firstUnread: nil, me: 9, opened: true), 12)
        // only yours since: nothing new to you
        XCTAssertNil(OpenMark.post(in: posts(1...10) + [post(11, by: 9)], seen: 10, firstUnread: nil, me: 9, opened: false))
        // what it had shown beats the first unread it opened with
        XCTAssertNil(OpenMark.post(in: shown, seen: 12, firstUnread: 5, me: 9, opened: false))
    }

    func testAThreadLandsOnItsNewestOrFirstUnreadReply() {
        let replies = [post(21), post(22, by: 9), post(23)]
        XCTAssertEqual(OpenMark.post(in: replies, seen: nil, firstUnread: ReadPlace.firstUnread(in: replies, unread: 0, me: 9),
                                     me: 9, opened: true), 23)
        XCTAssertEqual(OpenMark.post(in: replies, seen: nil, firstUnread: ReadPlace.firstUnread(in: replies, unread: 2, me: 9),
                                     me: 9, opened: true), 21)
        XCTAssertNil(OpenMark.post(in: [], seen: nil, firstUnread: nil, me: 9, opened: true), "the root alone: nothing to mark")
    }

    @MainActor func testEachOpenMarksOnce() async {
        let opens = ChannelOpens()
        XCTAssertNil(opens.fresh(channel: 4))
        let first = opens.ask(channel: 4)
        XCTAssertEqual(opens.fresh(channel: 4), first)
        XCTAssertNil(opens.fresh(channel: 5), "another channel's")
        XCTAssertNil(opens.fresh(channel: 4, root: 7), "the channel's isn't its thread's")
        opens.landed(first)
        XCTAssertNil(opens.fresh(channel: 4), "a view made again for the same open doesn't flash again")
        let again = opens.ask(channel: 4)
        XCTAssertGreaterThan(again.n, first.n)
        XCTAssertEqual(opens.fresh(channel: 4), again)
        let thread = opens.ask(channel: 4, root: 7)
        XCTAssertEqual(opens.fresh(channel: 4, root: 7), thread)
        XCTAssertNil(opens.fresh(channel: 4), "the latest ask is its thread's")
    }

    @MainActor func testAThreadAJumpOpenedMarksTheJumpsPostNotItsNewest() async {
        PostJumps.shared.ask(PostJump(channel: 40_001, post: 40_005, root: 40_002))
        let before = ChannelOpens.shared.latest?.n
        Threads.opening(ThreadRef(channel: 40_001, root: 40_002))
        XCTAssertEqual(ChannelOpens.shared.latest?.n, before, "no open: the jump marks its own post")
        Threads.opening(ThreadRef(channel: 40_001, root: 40_003))
        XCTAssertEqual(ChannelOpens.shared.latest?.root, 40_003, "another thread of it: an open")
    }

    /// Against a board (TEST_RUNNER_DAILIES_SERVER/_TOKEN, and _LONG_CHANNEL: a channel of more than 50
    /// posts): it opens on the newest 50, and paging back reaches its first post, each post once.
    func testOpensOnTheNewestAndPagesBackToTheFirst() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let server = env["DAILIES_SERVER"].flatMap(URL.init(string:)), let token = env["DAILIES_TOKEN"],
              let channel = env["DAILIES_LONG_CHANNEL"].flatMap(Int.init) else {
            throw XCTSkip("set TEST_RUNNER_DAILIES_SERVER, _TOKEN and _LONG_CHANNEL")
        }
        let api = API(baseURL: server, token: token)
        let opened = try await api.channelScreen(channel).detail
        XCTAssertEqual(opened.posts.count, ChannelPages.first)
        XCTAssertNotNil(opened.earlier)
        XCTAssertEqual(opened.posts.map(\.id), opened.posts.map(\.id).sorted())
        var all = ChannelPages.Page(posts: opened.posts, earlier: opened.earlier)
        var pages = 1
        while let cursor = all.earlier {
            all = ChannelPages.prepended(try await api.earlierPosts(in: opened.channel, before: cursor), to: all.posts)
            pages += 1
        }
        XCTAssertEqual(all.posts.count, opened.channel.postCount, "every post in the channel itself, back to its first")
        XCTAssertEqual(Set(all.posts.map(\.id)).count, all.posts.count)
        XCTAssertEqual(all.posts.map(\.id), all.posts.map(\.id).sorted())
        let twentieth = all.posts[20].id
        let reached = try await api.reachBack(in: opened.channel, .init(posts: opened.posts, earlier: opened.earlier),
                                              focus: twentieth, unread: 0, me: nil)
        XCTAssertTrue(reached.posts.contains { $0.id == twentieth })
        print("CHANNEL-PAGES \(all.posts.count) posts in \(pages) pages")
    }
}

import SwiftUI

/// The channel's posts keep their height whether the margin below them is drawn or not (MB-994). It used to be the lazy
/// stack's last row, so while it wasn't drawn its height was guessed at a row's, ~200 pt: a sheet or the keyboard
/// resizing the channel near its end then made the posts' height jump and the margin come and go, again and again.
@MainActor
final class ChannelEndTests: XCTestCase {
    private func scrollView(in view: UIView) -> UIScrollView? {
        var best: UIScrollView?
        func walk(_ v: UIView) {
            if let s = v as? UIScrollView, !(s is UITextView), s.contentSize.height > (best?.contentSize.height ?? 0) { best = s }
            v.subviews.forEach(walk)
        }
        walk(view)
        return best
    }

    /// A channel two posts unread, about a screen and a half of them, from its cache (no server).
    private func model() -> AppModel {
        let text = "The dashboards for the meetup are ready to read, with the numbers from last week beside this week's. "
        func post(_ id: Int) -> Message {
            let human = id == 1
            let author = Member(id: human ? 2 : 3, handle: human ? "james" : "planner", name: human ? "James" : "Planner",
                                kind: human ? "human" : "agent", description: nil, lastSeen: nil, wake: nil)
            let at: Double = Date().timeIntervalSince1970 - Double(10 - id) * 60
            return Message(id: id, channelId: 1, author: author, body: String(repeating: text, count: id + 1), kind: "message",
                           meta: [:], createdAt: at, editedAt: nil, deleted: false, attachments: [], attachmentCount: 0,
                           reactions: [], mentions: [])
        }
        let posts: [Message] = [post(1), post(2), post(3), post(4)]
        var channel = Channel(id: 1, kind: "channel", title: "Meetup", createdAt: 1, lastPostAt: 1, joined: true)
        channel.unread = 2
        let model = AppModel()
        model.me = Member(id: 2, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        model.channelCache[1] = ChannelDetail(channel: channel, posts: posts)
        return model
    }

    /// At each spot near the end, the channel's room shrinks as a sheet's and the keyboard's do and grows back; the
    /// posts' height is read after each layout. It must be the same height throughout. Only the last 100 pt: further
    /// up, rows above go out of the lazy stack as the room shrinks and theirs are guessed too, on main as with this.
    func testThePostsKeepTheirHeightAsTheRoomChangesNearTheEnd() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 402, height: 874)
        window.windowLevel = .alert + 1
        window.rootViewController = UIHostingController(rootView: NavigationStack { ChannelView(channelId: 1) }.environment(model()))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        for _ in 0..<12 { try await Task.sleep(for: .milliseconds(100)) }     // past the 400 ms scroll to the first unread
        let s = try XCTUnwrap(scrollView(in: window))
        func settle() { window.layoutIfNeeded(); CATransaction.flush() }
        var heights: [Int: Set<Int>] = [:]       // by distance from the end: the heights read there
        for fromEnd in stride(from: 0, through: 100, by: 10) {
            for room in [874, 607, 382, 355, 607, 874] {
                window.frame.size.height = CGFloat(room)
                settle()
                let end = s.contentSize.height + s.adjustedContentInset.bottom - s.bounds.height
                s.contentOffset.y = max(-s.adjustedContentInset.top, end - CGFloat(fromEnd))
                settle()
                heights[fromEnd, default: []].insert(Int(s.contentSize.height.rounded()))
            }
        }
        let all = heights.values.reduce(into: Set<Int>()) { $0.formUnion($1) }
        for (fromEnd, seen) in heights.sorted(by: { $0.key < $1.key }) { print("CHANNEL-END", fromEnd, "pt from the end:", seen.sorted()) }
        XCTAssertEqual(all.count, 1, "the posts' height moved: \(all.sorted())")
    }
}

/// A task with no comments yet keeps its height whether the end below it is drawn or not (MB-996), as a channel's posts
/// do (`ChannelEndTests`). Its 1 pt end marker was the lazy stack's last row, read by its onAppear and onDisappear.
@MainActor
final class TaskEndTests: XCTestCase {
    private func scrollView(in view: UIView) -> UIScrollView? {
        var best: UIScrollView?
        func walk(_ v: UIView) {
            if let s = v as? UIScrollView, !(s is UITextView), s.contentSize.height > (best?.contentSize.height ?? 0) { best = s }
            v.subviews.forEach(walk)
        }
        walk(view)
        return best
    }

    /// A task about two screens long, with no channel yet, from what the app has (no server).
    private func model() throws -> AppModel {
        let text = "The dashboards for the meetup are ready to read, with the numbers from last week beside this week's. "
        let task = Typed.task(1, "Read the meetup's dashboards", "In progress", "active", ref: "MB-1",
                              work: ["body": String(repeating: text, count: 40)])
        let item = try XCTUnwrap(BoardV1.Item(BoardV1.decode(Components.Schemas.Task.self, from: Typed.json(task)), linked: Linked(nil)))
        XCTAssertNil(ProjectItemView.number(item.channelKey))
        let model = AppModel()
        model.me = Member(id: 2, handle: "james", name: "James", kind: "human", description: nil, lastSeen: nil, wake: nil)
        model.projects.took(item)
        return model
    }

    /// At each spot in the last 100 pt, the task's room shrinks as a sheet's and the keyboard's do and grows back; its
    /// height is read after each layout. It must be the same height throughout.
    func testTheTaskKeepsItsHeightAsTheRoomChangesNearTheEnd() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 402, height: 874)
        window.windowLevel = .alert + 1
        let kept = UserDefaults(suiteName: "task-end") ?? .standard
        kept.removePersistentDomain(forName: "task-end")
        window.rootViewController = UIHostingController(rootView: NavigationStack { ProjectItemView(id: "MB-1") }
            .environment(try model()).environment(TouchTiles(defaults: kept, key: "tiles")))
        window.makeKeyAndVisible()
        defer { window.isHidden = true }
        for _ in 0..<5 { try await Task.sleep(for: .milliseconds(100)) }
        let s = try XCTUnwrap(scrollView(in: window))
        func settle() { window.layoutIfNeeded(); CATransaction.flush() }
        XCTAssertGreaterThan(s.contentSize.height, 1200, "the task is longer than the room")
        var heights: [Int: Set<Int>] = [:]       // by distance from the end: the heights read there
        for fromEnd in stride(from: 0, through: 100, by: 10) {
            for room in [874, 607, 382, 355, 607, 874] {
                window.frame.size.height = CGFloat(room)
                settle()
                let end = s.contentSize.height + s.adjustedContentInset.bottom - s.bounds.height
                s.contentOffset.y = max(-s.adjustedContentInset.top, end - CGFloat(fromEnd))
                settle()
                heights[fromEnd, default: []].insert(Int(s.contentSize.height.rounded()))
            }
        }
        let all = heights.values.reduce(into: Set<Int>()) { $0.formUnion($1) }
        for (fromEnd, seen) in heights.sorted(by: { $0.key < $1.key }) { print("TASK-END", fromEnd, "pt from the end:", seen.sorted()) }
        XCTAssertEqual(all.count, 1, "the task's height moved: \(all.sorted())")
    }
}
