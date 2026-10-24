import HTTPTypes
import OpenAPIRuntime
import SwiftUI
import XCTest
@testable import MessageBoard

/// Closing a task as done, not needed or a duplicate, and deleting one (MB-576; James, thread 2141 [17201]): the
/// request each choice sends core, what the card shows after, core's refusals in its words, and who sees Delete….
@MainActor
final class TaskCloseTests: XCTestCase {
    /// what core was sent: "POST /next/v1/workspaces/ws_1/tasks/task_1:transition {"outcome":"OUTCOME_NOT_PLANNED",…}"
    private let sent = Locked<[String]>([])

    // MARK: Close as

    func testDoneSendsAMoveToDoneCompleted() async throws {
        let model = try await board("done")
        await model.closeTask("item_1", as: .done)
        XCTAssertEqual(moves(), [#"POST /next/v1/workspaces/ws_1/tasks/task_1:transition {"outcome":"OUTCOME_COMPLETED","task":{"id":{"value":"task_1"}},"to":"done"}"#])
        let it = try XCTUnwrap(model.projects.items["item_1"])
        XCTAssertEqual(it.category, "done")
        XCTAssertNil(ProjectsModel.outcome(of: it))                 // done is done: nothing more on its card
        XCTAssertEqual(model.projects.lastMove?.text, "MB-1 closed: done")
        XCTAssertNil(model.notice)
    }

    func testNotNeededSendsAMoveToDoneNotPlanned() async throws {
        let model = try await board("notneeded")
        await model.closeTask("item_1", as: .notNeeded)
        XCTAssertEqual(moves(), [#"POST /next/v1/workspaces/ws_1/tasks/task_1:transition {"outcome":"OUTCOME_NOT_PLANNED","task":{"id":{"value":"task_1"}},"to":"done"}"#])
        let it = try XCTUnwrap(model.projects.items["item_1"])
        XCTAssertEqual(it.state, "Done")
        XCTAssertEqual(ProjectsModel.outcome(of: it), "Not needed")
        XCTAssertEqual(model.projects.lastMove?.text, "MB-1 closed: not needed")
    }

    func testDuplicateSendsItsOriginalAndTheCardLinksIt() async throws {
        let model = try await board("duplicate")
        await model.closeTask("item_1", as: .duplicate(of: "MB-3"))
        XCTAssertEqual(moves(), [#"POST /next/v1/workspaces/ws_1/tasks/task_1:transition {"duplicateOf":{"ref":"MB-3"},"outcome":"OUTCOME_DUPLICATE","task":{"id":{"value":"task_1"}},"to":"done"}"#])
        let it = try XCTUnwrap(model.projects.items["item_1"])
        XCTAssertEqual(it.duplicateKeys, ["MB-3"])                     // core's copy, read after the move
        XCTAssertEqual(ProjectsModel.outcome(of: it), "Duplicate of MB-3")
        XCTAssertEqual(ProjectsModel.original(of: it), "MB-3")
        XCTAssertEqual(model.projects.lastMove?.text, "MB-1 closed: duplicate of MB-3")
    }

    /// Core's 400 ("an item can't be a duplicate of itself") shows as it comes, and the card goes back to where it was.
    func testARefusedCloseShowsCoresSentenceAndPutsTheCardBack() async throws {
        let model = try await board("refused", refuseMove: "an item can't be a duplicate of itself")
        await model.closeTask("item_1", as: .duplicate(of: "MB-1"))
        XCTAssertEqual(model.notice, "Couldn't close MB-1: an item can't be a duplicate of itself")
        let it = try XCTUnwrap(model.projects.items["item_1"])
        XCTAssertEqual(it.category, "active")
        XCTAssertEqual(it.state, "In progress")
        XCTAssertNil(it.outcome)
        XCTAssertNil(model.projects.lastMove)
    }

    /// Core won't close what's closed ("it's already Done"): Close as is off there, and on for an open task.
    func testCloseAsIsOffOnAClosedTask() async throws {
        let model = try await board("closed")
        XCTAssertTrue(model.canClose("item_1"))
        XCTAssertFalse(model.canClose("item_4"))
    }

    // MARK: Duplicate of…

    /// The picker lists the board's other tasks, open ones first, the task itself left out; typing its number finds one.
    func testThePickerLeavesTheTaskOutAndFindsOneByItsNumber() async throws {
        let model = try await board("picker")
        let rows = model.projects.duplicateRows(for: "item_1")
        XCTAssertEqual(rows.map(\.id), ["MB-3", "MB-2", "MB-4"])     // Todo, In progress, then the closed one
        XCTAssertEqual(rows.first?.detail, "MB-3 · Todo")
        XCTAssertEqual(KeyPicks.filtered(rows, "4").first?.id, "MB-4")
        XCTAssertEqual(KeyPicks.filtered(rows, "logs").first?.id, "MB-3")
        model.askDuplicate("item_1")
        XCTAssertEqual(model.taskAsked?.kind, .duplicate)
        XCTAssertEqual(DuplicatePicker.title(try XCTUnwrap(model.taskAsked)), "MB-1 is a duplicate of…")
    }

    // MARK: Delete…

    func testDeleteSendsADeleteAndTheCardLeavesTheBoard() async throws {
        let model = try await board("delete")
        model.askDelete("item_1")
        let ask = try XCTUnwrap(model.taskAsked)
        XCTAssertEqual(ask.kind, .delete)
        XCTAssertEqual(ask.name, "MB-1")
        XCTAssertEqual(TaskCloseAsks.deleteLine(ask), "“Ship the relay” goes for good, with its moves, evidence and links. This can't be undone.")
        await model.deleteTask("item_1")
        XCTAssertEqual(sent.withLock { $0.filter { $0.hasPrefix("DELETE") } }, ["DELETE /next/v1/workspaces/ws_1/tasks/task_1 "])
        XCTAssertNil(model.projects.items["item_1"])
        XCTAssertFalse(model.projects.boards["MB"]?.contains("item_1") ?? true)
        XCTAssertTrue(model.projects.deleted.isSuperset(of: ["item_1", "MB-1"]))  // an open card on it puts itself away
        XCTAssertEqual(model.notice, "Deleted MB-1")
    }

    /// Core refuses while items sit under it: its sentence shows, and the card stays as it is.
    func testARefusedDeleteShowsCoresSentenceAndLeavesTheCard() async throws {
        let model = try await board("undeleted", refuseDelete: "MB-1 has items under it: move or delete those first")
        await model.deleteTask("item_1")
        XCTAssertEqual(model.notice, "Couldn't delete MB-1: MB-1 has items under it: move or delete those first")
        XCTAssertNotNil(model.projects.items["item_1"])
        XCTAssertTrue(model.projects.deleted.isEmpty)
    }

    /// Only the workspace's owners and admins see Delete… (core deletes for them alone); a member's ask does nothing.
    func testOnlyOwnersAndAdminsSeeDelete() async throws {
        for (role, sees) in [("owner", true), ("admin", true), ("member", false), ("guest", false)] {
            let model = try await board("role-\(role)", role: role)
            XCTAssertEqual(model.canDeleteTasks, sees, role)
            model.askDelete("item_1")
            XCTAssertEqual(model.taskAsked != nil, sees, role)
        }
    }

    // MARK: how a closed card looks

    /// A board's cards on the iPhone, by day and by night: open, closed as not needed, closed as a duplicate (its
    /// original a link). PNGs in TASKCLOSE_RENDER_DIR (TEST_RUNNER_TASKCLOSE_RENDER_DIR), else tmp; each path printed.
    func testRenderClosedCards() async throws {
        let model = try await board("render")
        await model.closeTask("item_1", as: .duplicate(of: "MB-3"))
        var notNeeded = try XCTUnwrap(model.projects.items["item_2"])
        notNeeded.category = "done"
        notNeeded.state = "Done"
        notNeeded.outcome = "not_planned"
        let cards = try [XCTUnwrap(model.projects.items["item_3"]), notNeeded, XCTUnwrap(model.projects.items["item_1"])]
        XCTAssertEqual(cards.map { ProjectsModel.outcome(of: $0) }, [nil, "Not needed", "Duplicate of MB-3"])
        let dir = ProcessInfo.processInfo.environment["TASKCLOSE_RENDER_DIR"].map { URL(fileURLWithPath: $0) }
            ?? FileManager.default.temporaryDirectory
        for (scheme, name) in [(ColorScheme.light, "day"), (.dark, "night")] {
            let view = VStack(alignment: .leading, spacing: Space.s) {
                ForEach(cards, id: \.id) { ProjectCard(item: $0) }
            }
            .padding(Space.l)
            .frame(width: 390, alignment: .topLeading)
            .background(scheme == .dark ? Color.black : Color(white: 0.95))
            .environment(model)
            .environment(\.colorScheme, scheme)
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2
            let png = try XCTUnwrap(renderer.uiImage?.pngData())
            let url = dir.appendingPathComponent("taskclose-cards-\(name).png")
            try png.write(to: url)
            print("render:", url.path)
        }
    }

    // MARK: a stand-in core

    /// A board on MB with four tasks, as core lists them: MB-1 In progress (the one closed here), MB-2 In progress,
    /// MB-3 Todo, MB-4 Done; no epics.
    private func board(_ name: String, role: String = "owner", refuseMove: String? = nil,
                       refuseDelete: String? = nil) async throws -> AppModel {
        let api = API(baseURL: URL(string: "https://board.invalid")!, token: "mb_taskclose_\(name)")
        let closed = Locked<String?>(nil)                            // MB-1 as core has it after the move
        let sent = sent
        let mb = Typed.projectSummary(1, key: "MB", title: "Message Board")
        let first = Typed.task(1, "Ship the relay", "In progress", "active", rank: "a")
        BoardV1.answer(api, with: Recorder { method, path, body in
            if method != "GET" { sent.withLock { $0.append("\(method) \(path) \(body)") } }
            switch (method, path) {
            case ("GET", Typed.mePath):
                return (200, #"{"me": {"id": {"value": "mem_9"}, "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": {"value": "ws_1"}, "slug": "aurelio", "name": "Aurelio", "role": "ROLE_\#(role.uppercased())"}]}}"#)
            case ("GET", Typed.path("/tasks")):
                return (200, Typed.string(["tasks": [first, Typed.task(2, "Watch the relay", "In progress", "active", rank: "b"),
                                                     Typed.task(3, "Read the logs", rank: "c"),
                                                     Typed.task(4, "Old relay", "Done", "done", rank: "d",
                                                                work: ["outcome": "OUTCOME_COMPLETED", "closedAt": Typed.at])],
                                           "linked": Typed.linkedItems(projects: [mb])]))
            case ("GET", Typed.path("/epics")):
                return (200, "{}")
            case ("GET", Typed.path("/tasks/task_1")):
                return (200, closed.withLock { $0 } ?? Typed.string(["task": first, "linked": Typed.linkedItems(projects: [mb])]))
            case ("POST", Typed.path("/tasks/task_1:transition")):
                if let refuseMove { return (400, #"{"error": {"code": "invalid_request", "message": "\#(refuseMove)"}}"#) }
                let o = try JSONSerialization.jsonObject(with: Data(body.utf8)) as? [String: Any] ?? [:]
                var work: [String: Any] = ["closedAt": Typed.at]
                work["outcome"] = o["outcome"]
                var extra: [String: Any] = [:]
                var tasks = [Typed.taskSummary(1, "Ship the relay", "Done", "done")]
                if (o["duplicateOf"] as? [String: Any])?["ref"] as? String == "MB-3" {
                    extra["duplicateOf"] = Typed.id("task", 3)
                    tasks.append(Typed.taskSummary(3, "Read the logs"))
                }
                let after = Typed.task(1, "Ship the relay", "Done", "done", rank: "a", revision: 2, work: work, extra: extra)
                let linked = Typed.linkedItems(tasks: tasks, projects: [mb])
                closed.withLock { $0 = Typed.string(["task": after, "linked": linked]) }
                return (200, Typed.string(["task": after, "linked": linked,
                                           "move": Typed.move(7, task: 1, from: ("In progress", "active"), to: ("Done", "done"), by: 1)]))
            case ("DELETE", Typed.path("/tasks/task_1")):
                if let refuseDelete { return (409, #"{"error": {"code": "conflict", "message": "\#(refuseDelete)"}}"#) }
                return (200, "{}")
            default:
                return (404, #"{"error": {"code": "not_found", "message": "Not Found"}}"#)
            }
        })
        let model = AppModel(api: api)
        let ws = try await model.workspaceID(BoardV1(api))
        XCTAssertEqual(ws, "ws_1")
        await model.projects.loadBoard("MB", api: api, ws: "ws_1")
        XCTAssertEqual(model.projects.boards["MB"]?.count, 4)
        return model
    }

    /// The moves sent, in order.
    private func moves() -> [String] { sent.withLock { $0.filter { $0.contains(":transition") } } }
}

/// Core's answers from a closure that sees each request's body as one line, its keys sorted (StubTransport doesn't
/// see bodies). The projects tests share it.
struct Recorder: ClientTransport {
    let answer: @Sendable (_ method: String, _ path: String, _ body: String) async throws -> (Int, String)

    func send(_ request: HTTPRequest, body: HTTPBody?, baseURL: URL, operationID: String) async throws -> (HTTPResponse, HTTPBody?) {
        var sent = ""
        if let body {
            let data = try await Data(collecting: body, upTo: 1 << 20)
            if let value = try? JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed) {
                sent = String(decoding: try JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .fragmentsAllowed]), as: UTF8.self)
            }
        }
        let path = (request.path ?? "").components(separatedBy: "?").first ?? ""
        let full = baseURL.path.trimmingCharacters(in: CharacterSet(charactersIn: "/")).isEmpty ? path : baseURL.path + path
        let (status, data) = try await answer(request.method.rawValue, full, sent)
        return (HTTPResponse(status: .init(code: status), headerFields: [.contentType: "application/json"]), HTTPBody(data))
    }
}
