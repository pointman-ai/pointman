import Foundation
import SwiftUI

// Today's page on this device (docs/dev/today.md, "Inputs" and "Offline and speed"): core's page as it last
// sent it, kept on disk so Today draws at once and offline; and what you've done on it that core hasn't
// answered yet, shown at once on top and sent to core one at a time, in order. Core's answer takes the
// input's place: its section as it is now, or its reason for saying no (and then the page is as before
// the input, with the reason under the block). Inputs made offline wait, kept on disk too, and go once
// core answers again. `today.updated` names the sections that moved and just those are read again,
// while Today is on screen (else when it's back). Shared with the Mac.

/// Core's Today: the page and its inputs (API; a fake in tests).
@MainActor protocol TodayCore {
    func today(sections: [String]?, available: Bool) async throws -> TodayPage
    func todayInput(section: String, block: String, input: JSONValue) async throws -> TodayAnswer
}

extension API: TodayCore {}

/// An input waiting for core: what it was done to, and the page shown with it.
struct TodayInput: Codable, Equatable, Identifiable {
    var id = UUID()
    let section: String
    let block: String
    /// `{kind, …}` as it goes to core
    var input: JSONValue
}

/// What Today can be asked to do from elsewhere: a key, a menu.
enum TodayAsk: Equatable {
    case addTodo, history
}

/// Core's reason for refusing the last input that it refused, and where; `n` moves with each.
struct TodayRefusal: Equatable {
    let section: String
    let block: String
    let reason: String
    let n: Int
}

/// What's kept on disk: core's page and the inputs still to go.
struct KeptToday: Codable {
    var page: TodayPage
    var inputs: [TodayInput] = []
}

@MainActor @Observable
final class TodayStore {
    /// core's page as last read (or answered)
    private(set) var base: TodayPage?
    /// inputs core hasn't answered, oldest first
    private(set) var inputs: [TodayInput] = []
    /// read from core since launch (not only the kept page)
    private(set) var loaded = false
    private(set) var refusal: TodayRefusal?
    /// what a key or menu asked of Today (the Mac's Today menu): TodayView does it, and clears it
    var asked: TodayAsk?

    @ObservationIgnored private var refusals = 0
    @ObservationIgnored private var sending = false
    @ObservationIgnored private var kept = false
    /// sections `today.updated` named while Today wasn't on screen, or while a read was on its way
    @ObservationIgnored private var stale: Set<String> = []
    @ObservationIgnored private var staleAll = false
    @ObservationIgnored private var showing = 0
    @ObservationIgnored private var soon: Task<Void, Never>?
    /// a new todo's id here (`new:…`) and core's for it, once its add was answered
    @ObservationIgnored private var named: [String: String] = [:]
    @ObservationIgnored private var followed: Set<String> = []
    @ObservationIgnored private var slots: [String: UUID] = [:]
    /// where Today is read and inputs go: the board signed in to
    @ObservationIgnored var core: (AppModel) -> TodayCore? = { $0.api }
    /// the launch's answer (GET …/launch), which the first read takes Today from where it can
    @ObservationIgnored var launch: (AppModel) async -> API.Launch? = { await $0.launchAnswer() }

    /// The page as shown: core's, with each input not yet answered done to it, and on another day than
    /// the one it was read for, only what isn't that day's own.
    var shown: TodayPage? {
        guard let base else { return nil }
        let today = TodayDay.name(.now)
        let page = base.day == today ? base : TodayInputs.newDay(base, today: today)
        return inputs.reduce(page) { TodayInputs.apply($1, to: $0) }
    }

    // MARK: reading

    /// The kept page, once, at once (before core answers): Perf's "today" from the cache.
    func showKept(_ model: AppModel) {
        guard !kept else { return }
        kept = true
        guard base == nil, let k = model.disk?.today() else { return }
        base = k.page
        inputs = k.inputs
        Perf.shown("today", from: "cache")
        if !inputs.isEmpty { Task { await send(model) } }
    }

    /// Today from core: every section, or just `sections`. The first is the launch's (GET …/launch, on the
    /// iPhone and iPad), unless it couldn't make Today.
    func load(_ model: AppModel, sections: [String]? = nil) async {
        guard let api = core(model) else { return }
        showKept(model)
        if !loaded { Perf.start("today") }
        let first = !loaded && sections == nil
        if first, let launched = await launch(model), let page = launched.today, page.day == TodayDay.name(.now) {
            return take(page, model: model)
        }
        do {
            let page = try await api.today(sections: sections, available: false)
            if let sections, let base, base.day == page.day {
                var merged = base.with(page.sections, version: page.version)
                // a section core no longer has (an extension gone) goes
                merged.sections.removeAll { s in sections.contains(s.id) && !page.sections.contains { $0.id == s.id } }
                take(merged, model: model)
            } else {
                take(page, model: model)
            }
        } catch {
            if !loaded { Perf.end("today", "failed") }
        }
    }

    private func take(_ page: TodayPage, model: AppModel) {
        if page != base {
            withAnimation(loaded ? .default : nil) { base = page }
            keep(model)
        }
        if !loaded { Perf.end("today", "\(page.sections.count) sections") }
        loaded = true
        let order = (model.config ?? AppConfig()).todaySections
        followed = followed.intersection(order)
    }

    /// Core says these sections moved (`today.updated`): read just those again, soon (one read for a burst),
    /// if Today's on screen; else when it's back.
    func changed(_ sections: [String]?, version: Int? = nil, _ model: AppModel) {
        // the event's version is its own number: a page read since has it already (todaycore, [7990])
        if let version, let base, version <= base.version { return }
        if let sections { stale.formUnion(sections) } else { staleAll = true }
        guard showing > 0 else { return }
        soon?.cancel()
        soon = Task {
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled, showing > 0 else { return }
            await catchUp(model)
        }
    }

    private func catchUp(_ model: AppModel) async {
        guard staleAll || !stale.isEmpty else { return }
        let all = staleAll || base == nil, names = Array(stale).sorted()
        staleAll = false
        stale = []
        await load(model, sections: all ? nil : names)
    }

    /// Today is on screen (or isn't any more): what moved meanwhile is read again.
    func appeared(_ model: AppModel) {
        showing += 1
        Task { await catchUp(model) }
    }

    func disappeared() {
        showing = max(0, showing - 1)
        if showing == 0 { soon?.cancel() }
    }

    /// Your order names a section the page hasn't got (one just added in Edit Today): read Today again,
    /// once for each.
    func follow(order: [String], _ model: AppModel) {
        guard loaded, let base else { return }
        let missing = order.filter { id in !base.sections.contains { $0.id == id } && !followed.contains(id) }
        guard !missing.isEmpty else { return }
        followed.formUnion(missing)
        Task { await load(model) }
    }

    // MARK: inputs

    /// Something done on one of core's sections: shown at once, kept, and sent after those before it.
    func send(_ section: String, _ input: PaneInput, _ model: AppModel) {
        guard let block = input.block, case .object(var event) = input.event else { return }
        event["block"] = nil                                 // beside it in the request
        if case .add = input { event["temp"] = .string("new:\(UUID().uuidString)") }    // the new row's id until core names it
        withAnimation(.snappy(duration: 0.2)) { inputs.append(TodayInput(section: section, block: block, input: .object(event))) }
        // Done on a card is off Needs you's list too, as its own Done takes it, so Today's badge goes with the card (MB-575)
        if section == "needs_you", case .swipe(_, let item, "done") = input, let post = BoardV1.number(item),
           model.needsYouCache?.contains(where: { $0.id == post }) == true {
            model.needsYouCache?.removeAll { $0.id == post }
            model.needsYou = max(0, model.needsYou - 1)
        }
        keep(model)
        Task { await send(model) }
    }

    /// The inputs, oldest first, each once core has answered the one before. Offline, they wait and go
    /// once it's back.
    private func send(_ model: AppModel) async {
        guard !sending else { return }
        sending = true
        defer { sending = false }
        var wait: Duration = .seconds(2)
        while let next = inputs.first {
            guard let api = core(model) else { return }
            await model.untilBack()
            var body = next.input
            body = TodayInputs.naming(body, named)
            if case .object(var o) = body { o["temp"] = nil; body = .object(o) }
            do {
                let answer = try await api.todayInput(section: next.section, block: next.block, input: body)
                wait = .seconds(2)
                guard inputs.first?.id == next.id else { continue }
                switch answer {
                case .took(let section):
                    if let temp = next.input.object?["temp"]?.string, let base,
                       let id = TodayInputs.added(before: base.sections.first { $0.id == section.id }, after: section,
                                                  block: next.block, text: next.input.object?["text"]?.string) {
                        named[temp] = id
                    }
                    withAnimation(.snappy(duration: 0.2)) {
                        inputs.removeFirst()
                        base = base?.with([section])
                    }
                case .refused(let reason):
                    refusals += 1
                    withAnimation(.snappy(duration: 0.2)) {
                        inputs.removeFirst()
                        refusal = TodayRefusal(section: next.section, block: next.block, reason: reason, n: refusals)
                    }
                }
                keep(model)
            } catch {
                // not core's no: the network, or core away. It waits, kept, and goes again.
                try? await Task.sleep(for: wait)
                wait = min(wait * 2, .seconds(60))
            }
        }
    }

    private func keep(_ model: AppModel) {
        guard let base else { return }
        model.disk?.save(today: KeptToday(page: base, inputs: inputs))
    }

    /// Where an extension's section's pane is kept (PaneHub's slot), the same each time it's drawn.
    func slot(_ section: String) -> UUID {
        if let s = slots[section] { return s }
        let s = UUID()
        slots[section] = s
        return s
    }

    /// Signed out, or another board: nothing of the last one's.
    func reset() {
        base = nil
        inputs = []
        loaded = false
        kept = false
        refusal = nil
        named = [:]
        followed = []
        asked = nil
    }
}

/// What an input does to the page, as core will do it (today.md's table), so it shows before core answers.
enum TodayInputs {
    static func apply(_ input: TodayInput, to page: TodayPage) -> TodayPage {
        guard let i = page.sections.firstIndex(where: { $0.id == input.section }), let blocks = page.sections[i].blocks,
              case .object(let event) = input.input, let kind = event["kind"]?.string else { return page }
        var page = page
        page.sections[i].blocks = changing(blocks, block: input.block) { block in
            guard case .object(var b) = block, case .array(var items)? = b["items"] else { return block }
            let item = event["item"]?.string
            let at = item.flatMap { id in items.firstIndex { $0.object?["id"]?.string == id } }
            switch kind {
            case "check", "uncheck":
                guard let at, case .object(var o) = items[at] else { return block }
                o["done"] = .bool(kind == "check")
                items[at] = .object(o)
            case "add":
                guard let text = event["text"]?.string, let temp = event["temp"]?.string else { return block }
                let new = JSONValue.object(["id": .string(temp), "text": .string(text), "done": .bool(false)])
                if let after = event["after"]?.string, let j = items.firstIndex(where: { $0.object?["id"]?.string == after }) {
                    items.insert(new, at: j + 1)
                } else {                                     // after the open ones (one just ticked stays where it is)
                    items.insert(new, at: (items.lastIndex { $0.object?["done"]?.bool != true }).map { $0 + 1 } ?? 0)
                }
            case "edit":
                guard let at, let text = event["text"]?.string, case .object(var o) = items[at] else { return block }
                o["text"] = .string(text)
                items[at] = .object(o)
            case "move":
                guard let at else { return block }
                let moving = items.remove(at: at)
                if let before = event["before"]?.string, let j = items.firstIndex(where: { $0.object?["id"]?.string == before }) {
                    items.insert(moving, at: j)
                } else if let after = event["after"]?.string, let j = items.firstIndex(where: { $0.object?["id"]?.string == after }) {
                    items.insert(moving, at: j + 1)
                } else {
                    items.insert(moving, at: at)
                }
            case "delete", "swipe":
                guard let at else { return block }
                items.remove(at: at)
            default:
                return block
            }
            b["items"] = .array(items)
            return .object(b)
        }
        // Done on what's waiting on you moves the ring that counts it, as it always has
        if input.section == "needs_you", kind == "swipe" { page = needsRingDown(page) }
        return page
    }

    /// A block anywhere in `blocks` (inside stacks and tabs too), changed by `change`.
    static func changing(_ blocks: JSONValue, block id: String, _ change: (JSONValue) -> JSONValue) -> JSONValue {
        switch blocks {
        case .array(let list):
            return .array(list.map { changing($0, block: id, change) })
        case .object(var o):
            if o["id"]?.string == id { return change(blocks) }
            if let children = o["children"] { o["children"] = changing(children, block: id, change) }
            if case .array(let tabs)? = o["tabs"] {
                o["tabs"] = .array(tabs.map { tab in
                    guard case .object(var t) = tab, let children = t["children"] else { return tab }
                    t["children"] = changing(children, block: id, change)
                    return .object(t)
                })
            }
            return .object(o)
        default:
            return blocks
        }
    }

    /// The Needs you ring, one fewer: its count and fill, and its line when every one left is in the list.
    static func needsRingDown(_ page: TodayPage) -> TodayPage {
        guard let r = page.sections.firstIndex(where: { $0.id == "rings" }), let blocks = page.sections[r].blocks else { return page }
        let left: [String]? = page.sections.first { $0.id == "needs_you" }?.blocks.flatMap { blocks in
            if case .list(let items, _, _, _, _, _)? = PaneBlocks.decode(blocks).blocks.first?.kind { return items.compactMap(\.badge) }
            return nil
        }
        var page = page
        page.sections[r].blocks = changing(blocks, block: "ring.needs_you") { ring in
            guard case .object(var o) = ring, let n = o["value"]?.double else { return ring }
            let now = max(0, n - 1)
            o["value"] = .number(now)
            o["fill"] = .number(now == 0 ? 0 : min(1, now / 3))
            if let left, Double(left.count) == now { o["detail"] = .string(TodayText.needsDetail(left)) }
            return .object(o)
        }
        return page
    }

    /// A kept page on a later day: only what isn't the day's own, as Today always kept it (what needs you,
    /// the machines, the todos still open). No one's at work yet and nothing's done.
    static func newDay(_ page: TodayPage, today: String) -> TodayPage {
        var page = page
        page.day = today
        for i in page.sections.indices {
            guard let blocks = page.sections[i].blocks else { continue }
            switch page.sections[i].id {
            case "rings":
                page.sections[i].blocks = changing(blocks, block: "ring.working") { ring in
                    guard case .object(var o) = ring else { return ring }
                    o["value"] = .number(0)
                    o["of"] = nil
                    o["fill"] = .number(0)
                    o["detail"] = .string("none right now")
                    return .object(o)
                }
            case "done":
                page.sections[i].blocks = changing(blocks, block: "done") { list in
                    guard case .object(var o) = list else { return list }
                    o["items"] = .array([])
                    return .object(o)
                }
            case "todos":
                page.sections[i].blocks = changing(blocks, block: "todos") { list in
                    guard case .object(var o) = list, case .array(let items)? = o["items"] else { return list }
                    o["items"] = .array(items.filter { $0.object?["done"]?.bool != true })
                    return .object(o)
                }
            default:
                break
            }
        }
        return page
    }

    /// The id core gave a todo just added: the one in its answer that wasn't there before, with that text.
    static func added(before: TodaySection?, after: TodaySection, block: String, text: String?) -> String? {
        func ids(_ s: TodaySection?) -> [(String, String)] {
            guard let blocks = s?.blocks else { return [] }
            for b in PaneBlocks.decode(blocks).blocks {
                if b.id == block, case .checklist(let c) = b.kind { return c.items.map { ($0.id, $0.text) } }
            }
            return []
        }
        let had = Set(ids(before).map(\.0))
        return ids(after).first { !had.contains($0.0) && ($0.1 == text || text == nil) }?.0
    }

    /// An input's rows by core's ids, where a new one's had its temporary id.
    static func naming(_ input: JSONValue, _ named: [String: String]) -> JSONValue {
        guard case .object(var o) = input else { return input }
        for key in ["item", "before", "after"] {
            if let id = o[key]?.string, let real = named[id] { o[key] = .string(real) }
        }
        return .object(o)
    }
}
