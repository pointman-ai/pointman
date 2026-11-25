import XCTest
@testable import MessageBoard

/// The first screen in one request (GetLaunch, TYPES-11): each part is its own call's typed answer, read into the apps'
/// own models as that call's are, and a part core couldn't make is named in `errors`, the rest still drawn.
final class LaunchTests: XCTestCase {
    func testEachPartReadsAsItsOwnCall() async throws {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_launchtests")
        let asked = Locked<[String]>([])
        let launch: [String: Any] = ["launch": [
            "cursor": Typed.id("evt_9"),
            "me": Typed.me(role: "admin"),
            "members": ["members": [Typed.member(9, "james", name: "James", kind: "person"), Typed.loupe]],
            "channels": ["channels": [Typed.channel(3, name: "Planning"), Typed.channel(8, name: nil, kind: "dm", extra: ["members": [Typed.id("mem", 9), Typed.id("mem", 2)]])],
                         "linked": Typed.linked(members: [Typed.member(9, "james", name: "James", kind: "person"), Typed.loupe], channels: [])],
            "inbox": ["items": [["post": Typed.post(901, text: "@james look"), "why": "WHY_MENTION", "unread": true]],
                      "unread": 1, "linked": Typed.linked()],
            "themesVersion": 4,
            "docs": ["docs": [["source": "docs/dev/apps.md", "pageUrl": "https://docs.pointman.ai/apps"]]],
            "errors": [["part": "PART_RUNS", "message": "Runs took too long."]],
        ]]
        BoardV1.answer(api, with: Recorder { method, path, _ in
            asked.withLock { $0.append("\(method) \(path)") }
            switch (method, path) {
            case ("GET", Typed.mePath): return (200, String(decoding: Typed.json(Typed.me(role: "admin")), as: UTF8.self))
            case ("GET", Typed.path("/launch")): return (200, String(decoding: Typed.json(launch), as: UTF8.self))
            default: return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
            }
        })
        let got = try await api.launch(since: Date(timeIntervalSince1970: 1_792_800_000))
        XCTAssertEqual(got.cursor, "evt_9")
        XCTAssertEqual(got.me?.role, "admin")
        XCTAssertEqual(got.me?.member.handle, "james")
        XCTAssertEqual(got.members?.map(\.handle), ["james", "loupe"])
        XCTAssertEqual(got.channels?.map(\.title), ["Planning", "Loupe"], "a DM by who it's with, besides you")
        XCTAssertEqual(got.channels?.map(\.isDM), [false, true])
        XCTAssertEqual(got.inbox?.unread, 1)
        XCTAssertEqual(got.inbox?.items.map(\.message.id), [901])
        XCTAssertEqual(got.themes, 4)
        XCTAssertEqual(got.docs?.map(\.pageUrl), ["https://docs.pointman.ai/apps"])
        XCTAssertEqual(got.errors, ["runs": "Runs took too long."])
        XCTAssertNil(got.runs, "a part that failed is nil, beside the rest")
        XCTAssertNil(got.status)
        XCTAssertEqual(asked.withLock { $0 }.filter { $0.hasSuffix("/launch") }.count, 1)
    }
}
