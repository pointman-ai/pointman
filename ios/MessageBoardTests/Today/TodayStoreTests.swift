import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Today's page on the device (Today/TodayStore.swift) against a fake core: an input shows at once and goes
/// in order; core's answer takes its place, or its refusal puts the page back and says why; offline, inputs
/// wait and go once core answers; `today.updated` reads just the sections it names; a kept page on a new day
/// keeps only what isn't the day's own. Shared with the Mac.
@MainActor
final class TodayStoreTests: XCTestCase {
    private func page(todos: [Todo] = [TodayFake.todo(1, "One"), TodayFake.todo(2, "Two")]) -> TodayPage {
        TodayFake.page(TodayStateBefore(machinesOnline: 1, machines: 2), todos: todos)
    }

    private func todos(_ page: TodayPage?) -> [PaneBlock.Check] {
        guard let blocks = page?.sections.first(where: { $0.id == "todos" })?.blocks,
              case .checklist(let c)? = PaneBlocks.decode(blocks).blocks.first?.kind else { return [] }
        return c.items
    }

    private func store(_ core: FakeTodayCore) -> (TodayStore, AppModel) {
        let store = TodayStore()
        store.core = { _ in core }
        return (store, AppModel())
    }

    /// Waits for what's sent to be answered (the store sends on its own task).
    private func settle(_ store: TodayStore) async {
        for _ in 0..<200 where !store.inputs.isEmpty { try? await Task.sleep(for: .milliseconds(10)) }
    }

    func testAnInputShowsAtOnceThenCoresAnswerTakesItsPlace() async {
        let core = FakeTodayCore(page: page())
        let (store, model) = store(core)
        await store.load(model)
        XCTAssertTrue(store.loaded)
        store.send("todos", .check(block: "todos", item: "todo_1", done: true), model)
        XCTAssertEqual(todos(store.shown).map(\.done), [true, false], "ticked before core answers")
        store.send("todos", .add(block: "todos", text: "Three"), model)
        XCTAssertEqual(todos(store.shown).map(\.text), ["One", "Two", "Three"])
        XCTAssertTrue(todos(store.shown)[2].id.hasPrefix("new:"))
        store.send("todos", .check(block: "todos", item: todos(store.shown)[2].id, done: true), model)
        await settle(store)
        XCTAssertEqual(store.inputs, [])
        XCTAssertEqual(todos(store.shown).map(\.id), ["todo_1", "todo_2", "todo_101"], "core's id for the new one")
        XCTAssertEqual(todos(store.shown).map(\.done), [true, false, true])
        XCTAssertEqual(core.inputs, [
            .object(["kind": .string("check"), "item": .string("todo_1")]),
            .object(["kind": .string("add"), "text": .string("Three")]),
            .object(["kind": .string("check"), "item": .string("todo_101")]),
        ], "in order, without `block` (it's beside) or the app's own id; the new one's tick names core's id")
    }

    func testARefusalPutsItBackAndSaysWhy() async {
        let core = FakeTodayCore(page: page())
        core.answer = { _, _, _ in .refused("That todo is gone") }
        let (store, model) = store(core)
        await store.load(model)
        store.send("todos", .delete(block: "todos", item: "todo_2"), model)
        XCTAssertEqual(todos(store.shown).map(\.id), ["todo_1"], "gone at once")
        await settle(store)
        XCTAssertEqual(todos(store.shown).map(\.id), ["todo_1", "todo_2"], "back once core says no")
        XCTAssertEqual(store.refusal?.reason, "That todo is gone")
        XCTAssertEqual(store.refusal?.section, "todos")
        XCTAssertEqual(store.refusal?.block, "todos")
    }

    func testOfflineInputsWaitAndGoInOrder() async throws {
        let core = FakeTodayCore(page: page())
        let (store, model) = store(core)
        await store.load(model)
        core.away = true
        store.send("todos", .editText(block: "todos", item: "todo_1", text: "Uno"), model)
        store.send("todos", .reorder(block: "todos", item: "todo_2", before: "todo_1"), model)
        XCTAssertEqual(todos(store.shown).map(\.text), ["Two", "Uno"], "shown while core's away")
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(store.inputs.count, 2, "still waiting")
        core.away = false
        for _ in 0..<600 where !store.inputs.isEmpty { try await Task.sleep(for: .milliseconds(10)) }   // the retry is 2 s on
        XCTAssertEqual(store.inputs, [])
        XCTAssertEqual(core.inputs.map { $0.object?["kind"]?.string }, ["edit", "move"])
        XCTAssertEqual(todos(store.shown).map(\.text), ["Two", "Uno"])
    }

    /// Done on what's waiting on you: the card goes, and the ring that counts it moves with it.
    func testASwipedCardGoesAndItsRingMoves() async throws {
        let core = FakeTodayCore(page: page())
        let rings = try XCTUnwrap(core.page.sections.first { $0.id == "rings" })
        core.page.sections[core.page.sections.firstIndex { $0.id == "needs_you" }!].blocks = .array([.object([
            "id": .string("needs_you"), "type": .string("list"), "style": .string("cards"), "items": .array([
                .object(["id": .string("post_1"), "title": .string("A"), "badge": .string("Decision")]),
                .object(["id": .string("post_2"), "title": .string("B"), "badge": .string("Question")])])])])
        core.page.sections[0].blocks = TodayInputs.changing(rings.blocks!, block: "ring.needs_you") { ring in
            guard case .object(var o) = ring else { return ring }
            o["value"] = .number(2)
            o["fill"] = .number(2.0 / 3)
            return .object(o)
        }
        let (store, model) = store(core)
        await store.load(model)
        store.send("needs_you", .swipe(block: "needs_you", item: "post_1", action: "done"), model)
        let shown = try XCTUnwrap(store.shown)
        guard case .list(let items, _, _, _, _)? = PaneBlocks.decode(shown.sections[1].blocks!).blocks.first?.kind else { return XCTFail() }
        XCTAssertEqual(items.map(\.id), ["post_2"])
        guard case .stack(let children, _, _)? = PaneBlocks.decode(shown.sections[0].blocks!).blocks.first?.kind,
              case .ring(let ring)? = children.first?.kind else { return XCTFail("rings") }
        XCTAssertEqual(ring.value, "1")
        XCTAssertEqual(ring.fill, 1.0 / 3, accuracy: 0.001)
        XCTAssertEqual(ring.detail, "1 question", "every one left is in the list: its line says what")
    }

    func testTodayUpdatedReadsJustTheSectionsItNames() async throws {
        let core = FakeTodayCore(page: page())
        let (store, model) = store(core)
        await store.load(model)
        store.appeared(model)
        core.page = page(todos: [TodayFake.todo(1, "One, from another device")])
        store.changed(["todos"], model)
        for _ in 0..<100 where core.reads.count < 2 { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(core.reads.last, ["todos"])
        XCTAssertEqual(todos(store.shown).map(\.text), ["One, from another device"])
        XCTAssertEqual(store.shown?.sections.map(\.id), ["rings", "needs_you", "todos", "done"], "the rest as they were")
        store.disappeared()
        store.changed(["rings"], model)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(core.reads.count, 2, "off screen: read when Today's back (\(core.reads))")
        store.appeared(model)
        for _ in 0..<100 where core.reads.count < 3 { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(core.reads.last, ["rings"])
    }

    /// An event says its own version (todaycore, [7990]): one the page has already isn't read again.
    func testAnEventThePageHasAlreadyIsntReadAgain() async throws {
        let core = FakeTodayCore(page: page())
        core.page.version = 40
        let (store, model) = store(core)
        await store.load(model)
        store.appeared(model)
        store.changed(["todos"], version: 40, model)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(core.reads.count, 1, "version 40 is the page's")
        store.changed(["todos"], version: 41, model)
        for _ in 0..<100 where core.reads.count < 2 { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(core.reads.last, ["todos"])
    }

    /// The launch's `today` (core's TodayOut) is the page as GET …/today has it.
    func testTheLaunchsTodayIsThePage() throws {
        let json = #"""
        {"day": "2026-10-12", "version": 7, "sections": [
          {"id": "rings", "title": null, "pane": null, "blocks": [{"id": "rings", "type": "stack", "axis": "h", "children": []}]},
          {"id": "ext:rota/accounts", "title": "Claude accounts", "blocks": null,
           "pane": {"extension": "rota", "pane": "accounts", "target": {}}}]}
        """#
        let core = try JSONDecoder().decode(Components.Schemas.TodayOut.self, from: Data(json.utf8))
        let page = try JSONDecoder().decode(TodayPage.self, from: JSONEncoder().encode(core))
        XCTAssertEqual(page.day, "2026-10-12")
        XCTAssertEqual(page.version, 7)
        XCTAssertEqual(page.sections.map(\.id), ["rings", "ext:rota/accounts"])
        XCTAssertTrue(page.sections[0].isCore)
        XCTAssertEqual(page.sections[1].pane, TodayPane(ext: "rota", pane: "accounts", target: .object([:])))
        XCTAssertFalse(page.sections[1].isCore)
    }

    /// Yesterday's page, kept: what needs you and the machines stay, and the todos still open; no one's at
    /// work yet and nothing's done.
    func testAKeptPageOnANewDayKeepsOnlyWhatIsntTheDays() throws {
        let busy = TodayStateBefore(machinesOnline: 1, machines: 2)
        var page = TodayFake.page(busy, todos: [TodayFake.todo(1, "Open"), TodayFake.todo(2, "Done", done: true)], day: "2026-10-11")
        page.sections[0].blocks = TodayInputs.changing(page.sections[0].blocks!, block: "ring.working") { ring in
            guard case .object(var o) = ring else { return ring }
            o["value"] = .number(2)
            o["of"] = .number(5)
            o["fill"] = .number(0.4)
            return .object(o)
        }
        page.sections[3].blocks = .array([.object(["id": .string("done"), "type": .string("list"), "style": .string("lines"),
                                                   "items": .array([.object(["id": .string("post_1"), "title": .string("✅ x")])])])])
        let next = TodayInputs.newDay(page, today: "2026-10-12")
        XCTAssertEqual(next.day, "2026-10-12")
        XCTAssertEqual(todos(next).map(\.text), ["Open"])
        guard case .list(let done, _, _, _, _)? = PaneBlocks.decode(next.sections[3].blocks!).blocks.first?.kind else { return XCTFail() }
        XCTAssertEqual(done, [])
        guard case .stack(let rings, _, _)? = PaneBlocks.decode(next.sections[0].blocks!).blocks.first?.kind,
              case .ring(let working) = rings[1].kind, case .ring(let machines) = rings[2].kind else { return XCTFail() }
        XCTAssertEqual(working, .init(value: "0", fill: 0, tone: .working, title: "Agents at work", detail: "none right now",
                                      link: "messageboard://working"))
        XCTAssertEqual(machines.value, "1")
        XCTAssertEqual(machines.of, "2")
        let kept = try JSONDecoder().decode(KeptToday.self, from: JSONEncoder().encode(KeptToday(page: page, inputs: [
            TodayInput(section: "todos", block: "todos", input: .object(["kind": .string("delete"), "item": .string("todo_1")]))])))
        XCTAssertEqual(kept.page, page)
        XCTAssertEqual(kept.inputs.count, 1, "inputs not yet sent are kept with it")
    }

    /// Your order: as written, each once; with none set, core's four.
    func testTheOrderIsYours() {
        XCTAssertEqual(AppConfig().todaySections, ["rings", "needs_you", "todos", "done"])
        let mine = AppConfig(values: [AppConfig.todayKey: .array([.string("todos"), .string("ext:rota/accounts"), .string("todos")])])
        XCTAssertEqual(mine.todaySections, ["todos", "ext:rota/accounts"])
        let page = TodayFake.page(TodayStateBefore())
        let drawn = TodayContent.decoded(page, order: ["done", "rings", "gone", "todos"]).filter(TodayContent.drawn).map(\.section.id)
        XCTAssertEqual(drawn, ["rings", "todos"], "done has nothing today; a section core doesn't have isn't drawn; the todos' field is")
    }
}
