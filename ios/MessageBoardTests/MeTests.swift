import XCTest
@testable import MessageBoard

/// You, from GetMe (TYPES-11): who this app is signed in as, and its workspace with your role there, in the words the
/// apps keep.
final class MeTests: XCTestCase {
    /// GetMe's answer reads as you: ids as their text, your kind and role as words. This app's workspace is the first.
    func testGetMeReadsAsYou() async throws {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_metests")
        BoardV1.answer(api, with: Recorder { method, path, _ in
            guard method == "GET", path == Typed.mePath else { return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#) }
            return (200, String(decoding: Typed.json(Typed.me(9, role: "admin", ws: 4)), as: UTF8.self))
        })
        let v1 = BoardV1(api)
        let me = try await v1.me()
        XCTAssertEqual([me.id, me.handle, me.name, me.kind], ["mem_9", "james", "James", "person"])
        XCTAssertEqual(me.workspaces, [BoardV1.Workspace(id: "ws_4", name: "Example", role: "admin", slug: "example")])
        let ws = try await v1.workspace()
        XCTAssertEqual(ws.id, "ws_4")
        let you = try await api.me()
        XCTAssertEqual(you.role, "admin")
    }

    /// A workspace this device kept before the typed calls, in /v1's JSON, still reads: no GetMe at launch for it.
    func testAWorkspaceKeptBeforeStillReads() throws {
        let kept = Data(#"{"id": "ws_1", "slug": "example", "name": "Example", "role": "owner"}"#.utf8)
        XCTAssertEqual(try JSONDecoder().decode(BoardV1.Workspace.self, from: kept),
                       BoardV1.Workspace(id: "ws_1", name: "Example", role: "owner", slug: "example"))
    }
}
