import Network
import SwiftUI
import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// Your keys (thread 5827 [6735], [6746]): keys/keys.toml as the apps have it, its keys by default being the
/// ones the apps had before, keys read and shown, yours over the defaults, menus following a change, and a
/// change saved to a core here (core's message when it says no, as it is). Compiled into the Mac's tests too.
@MainActor
final class KeysTests: XCTestCase {
    override func setUp() async throws { Keys.shared.adopt(nil) }
    override func tearDown() async throws { Keys.shared.adopt(nil) }

    // MARK: keys.toml

    func testEveryActionLoads() {
        let keys = Keys.shared
        XCTAssertEqual(keys.problems, [])
        XCTAssertEqual(keys.actions.count, 84)
        XCTAssertEqual(Set(keys.actions.map(\.id)).count, keys.actions.count)
        for a in keys.actions {
            XCTAssertFalse(a.name.isEmpty, a.id)
            XCTAssertFalse(a.doc.isEmpty, a.id)
            XCTAssertFalse(a.on.isEmpty, a.id)
            XCTAssertTrue(a.on.isSubset(of: ["mac", "ipad"]), a.id)
            XCTAssertTrue(a.defaults.allSatisfy(a.takes), a.id)
        }
        XCTAssertEqual(keys.groups(on: "mac").map(\.name),
                       ["New", "Thread", "View", "Go", "Focus", "In the Thread List", "On a Selected Post", "A File Open Full Size", "Panels"])
        XCTAssertEqual(keys.groups(on: "ipad").map(\.name), ["Panels"])
    }

    /// The keys each action has by default are the ones the apps had hard-coded before keys.toml.
    func testDefaultsAreTheKeysTheAppsHad() {
        var today: [String: [String]] = [
            "new.thread": ["cmd+n"], "new.channel": ["opt+cmd+n"], "new.dm": ["shift+cmd+n"],
            "thread.reply": ["shift+cmd+r"], "thread.attach": ["cmd+u"], "thread.select_post": ["opt+cmd+up"],
            "thread.edit_last": [], "thread.jump_latest": ["cmd+j"], "thread.copy_link": ["shift+cmd+c"], "thread.rename": [],
            "thread.stop_agent": ["cmd+."], "thread.mark_channel_read": [],
            "view.refresh": ["cmd+r"], "view.terminal": ["opt+cmd+t"], "view.sidebar": ["ctrl+cmd+s"], "view.shortcuts": ["cmd+/"],
            "go.jump": ["cmd+k"], "go.inbox": ["cmd+0"], "go.next_unread": ["opt+down"], "go.previous_unread": ["opt+up"],
            "go.next_thread": ["ctrl+opt+down"], "go.previous_thread": ["ctrl+opt+up"],
            "go.next_channel": ["ctrl+opt+shift+down"], "go.previous_channel": ["ctrl+opt+shift+up"], "go.search": ["cmd+f"],
            "focus.sidebar": ["opt+cmd+1"], "focus.threads": ["opt+cmd+2"],
            "list.next": ["j"], "list.previous": ["k"], "list.reply": ["enter"], "list.select_post": ["right"], "list.done": ["e"],
            "list.shortcuts": ["shift+/"],
            "post.next": ["down", "j"], "post.previous": ["up", "k"], "post.react": ["r"], "post.edit": ["e"], "post.delete": ["delete"],
            "post.reply": ["enter"], "post.copy_link": ["l"], "post.copy_text": ["c"], "post.to_reply": ["escape"], "post.to_list": ["left"],
            "files.next": ["right"], "files.previous": ["left"],
            "panels.split_right": ["cmd+d"], "panels.split_down": ["shift+cmd+d"], "panels.close": ["cmd+w"],
            "panels.reopen": ["shift+cmd+t"], "panels.zoom": ["shift+cmd+enter"], "panels.even": ["ctrl+cmd+=", "opt+cmd+="],
            "panels.focus_previous": ["cmd+["], "panels.focus_next": ["cmd+]"], "panels.save_layout": ["shift+cmd+s"],
        ]
        for n in 1...9 {
            today["go.channel_\(n)"] = ["cmd+\(n)"]
            today["panels.layout_\(n)"] = ["ctrl+\(n)"]
        }
        for d in ["left", "right", "up", "down"] {
            today["panels.focus_\(d)"] = ["opt+cmd+\(d)"]
            today["panels.resize_\(d)"] = ["ctrl+cmd+\(d)", "opt+shift+cmd+\(d)"]   // Ghostty's, and the app's own from before
            today["panels.swap_\(d)"] = ["ctrl+shift+cmd+\(d)"]
        }
        XCTAssertEqual(Set(today.keys), Set(Keys.shared.actions.map(\.id)))
        for a in Keys.shared.actions { XCTAssertEqual(a.defaults.map(\.description), today[a.id], a.id) }

        // the panel keys that act only with several panels (the monitor took them only then), and the iPad's
        let arrows = ["focus", "resize", "swap"].flatMap { v in ["left", "right", "up", "down"].map { "panels.\(v)_\($0)" } }
        XCTAssertEqual(Set(Keys.shared.actions.filter(\.several).map(\.id)),
                       Set(["panels.close", "panels.zoom", "panels.even", "panels.focus_previous", "panels.focus_next",
                            "panels.save_layout"] + arrows))
        XCTAssertEqual(Set(Keys.shared.actions(on: "ipad").map(\.id)),
                       Set(["panels.split_right", "panels.split_down", "panels.close", "panels.reopen", "panels.even"] + arrows))
    }

    /// No key does two things, but for the two kinds of sharing the header allows.
    func testNoTwoActionsShareAKeyByDefault() {
        let mac = Keys.shared.actions(on: "mac")
        for (i, a) in mac.enumerated() {
            for b in mac[(i + 1)...] where !Set(a.defaults).isDisjoint(with: b.defaults) {
                let places = a.place != b.place
                XCTAssertTrue(a.several != b.several || places, "\(a.id) and \(b.id) share a key")
            }
        }
    }

    // MARK: keys

    func testKeysReadAsCoreWritesThem() throws {
        let k = try XCTUnwrap(KeyTrigger("opt+cmd+up"))
        XCTAssertEqual(k.modifiers, [.opt, .cmd])
        XCTAssertEqual(k.key, "up")
        XCTAssertEqual(KeyTrigger("CMD+OPT+Up")?.description, "opt+cmd+up")          // any order and case; written canonical
        XCTAssertEqual(KeyTrigger("cmd+shift+ctrl+opt+left")?.description, "ctrl+opt+shift+cmd+left")
        XCTAssertEqual(KeyTrigger("shift+/")?.description, "shift+/")
        XCTAssertEqual(KeyTrigger("j")?.description, "j")
        XCTAssertEqual(KeyTrigger("cmd+f12")?.key, "f12")
        for bad in ["", "cmd+", "cmd+cmd+d", "hyper+d", "cmd+é", "cmd+f13", "cmd++", "cmd+d+", "cmd+return", "cmd+ab"] {
            XCTAssertNil(KeyTrigger(bad), bad)
        }
        XCTAssertTrue(k.isCommand)
        XCTAssertFalse(try XCTUnwrap(KeyTrigger("shift+j")).isCommand)
    }

    func testKeysShowAndActAsMenusTakeThem() throws {
        XCTAssertEqual(KeyTrigger("opt+cmd+up")?.symbol, "⌥⌘↑")
        XCTAssertEqual(KeyTrigger("shift+cmd+enter")?.symbol, "⇧⌘↩")
        XCTAssertEqual(KeyTrigger("ctrl+opt+shift+cmd+d")?.symbol, "⌃⌥⇧⌘D")
        XCTAssertEqual(KeyTrigger("ctrl+cmd+=")?.symbol, "⌃⌘=")
        XCTAssertEqual(KeyTrigger("shift+/")?.symbol, "⇧/")
        XCTAssertEqual(KeyTrigger("cmd+f5")?.symbol, "⌘F5")

        let d = try XCTUnwrap(KeyTrigger("shift+cmd+d")).shortcut
        XCTAssertEqual(d.key, KeyEquivalent("d"))
        XCTAssertEqual(d.modifiers, [.shift, .command])
        XCTAssertEqual(KeyTrigger("opt+cmd+up")?.equivalent, .upArrow)
        XCTAssertEqual(KeyTrigger("ctrl+enter")?.equivalent, .return)
        XCTAssertEqual(KeyTrigger("cmd+delete")?.equivalent, .delete)
        XCTAssertEqual(KeyTrigger("cmd+f1")?.equivalent.character, Character(Unicode.Scalar(0xF704)!))   // NSF1FunctionKey
        XCTAssertEqual(KeyTrigger("ctrl+opt+shift+cmd+x")?.eventModifiers, [.control, .option, .shift, .command])
    }

    /// The Mac's key codes: named keys by code, the rest by the character the layout gives with no modifiers.
    func testMacKeyCodes() {
        XCTAssertEqual(KeyTrigger.key(code: 126, plain: "\u{F700}"), "up")
        XCTAssertEqual(KeyTrigger.key(code: 36, plain: "\r"), "enter")
        XCTAssertEqual(KeyTrigger.key(code: 76, plain: "\u{3}"), "enter")              // the keypad's
        XCTAssertEqual(KeyTrigger.key(code: 51, plain: "\u{7F}"), "delete")
        XCTAssertEqual(KeyTrigger.key(code: 122, plain: nil), "f1")
        XCTAssertEqual(KeyTrigger.key(code: 2, plain: "d"), "d")
        XCTAssertEqual(KeyTrigger.key(code: 2, plain: "D"), "d")
        XCTAssertEqual(KeyTrigger.key(code: 24, plain: "="), "=")
        XCTAssertNil(KeyTrigger.key(code: 10, plain: "§"))
        XCTAssertNil(KeyTrigger.key(code: 117, plain: "\u{F728}"))                     // forward delete: the format has no name for it
        XCTAssertNil(KeyTrigger.key(code: 0, plain: "up"))                             // a name is a key code's, not text's
    }

    // MARK: yours

    private func config(_ values: [String: JSONValue], version: Int = 1) -> AppConfig { AppConfig(version: version, values: values) }

    func testYoursLieOverTheDefaults() throws {
        let keys = Keys(text: try String(contentsOf: XCTUnwrap(Keys.folder).appending(path: "keys.toml"), encoding: .utf8))
        XCTAssertEqual(keys.symbols("panels.split_right"), "⌘D")
        XCTAssertTrue(keys.isDefault("panels.split_right"))

        keys.adopt(config(["app.keys.panels.split_right": .array([.string("cmd+e")]),
                           "app.keys.panels.even": .array([]),
                           "app.keys.new.thread": .array([.string("ctrl+n"), .string("bogus"), .string("n"), .string("ctrl+n")]),
                           "app.keys.list.next": .array([.string("n")]),
                           "app.keys.go.search": .string("cmd+g"),                              // not a list: its defaults
                           "app.keys.panels.reopen": .array([.string("shift+cmd+t")]),           // its defaults, as core fills them in
                           "app.panes.bar": .string("always")]))
        XCTAssertEqual(keys.keys("panels.split_right").map(\.description), ["cmd+e"])
        XCTAssertEqual(keys.shortcut("panels.split_right")?.key, KeyEquivalent("e"))
        XCTAssertFalse(keys.isDefault("panels.split_right"))
        XCTAssertEqual(keys.keys("panels.even"), [])                                   // none: nothing does it from the keyboard
        XCTAssertNil(keys.shortcut("panels.even"))
        XCTAssertEqual(keys.label("panels.even"), "")
        XCTAssertEqual(keys.keys("new.thread").map(\.description), ["ctrl+n"])         // a window's key needs ctrl, opt or cmd
        XCTAssertEqual(keys.keys("list.next").map(\.description), ["n"])               // a place's needn't
        XCTAssertEqual(keys.symbols("go.search"), "⌘F")
        XCTAssertTrue(keys.isDefault("panels.reopen"))

        keys.adopt(nil)
        XCTAssertEqual(keys.symbols("panels.split_right"), "⌘D")
        XCTAssertEqual(keys.symbols("panels.even"), "⌃⌘= ⌥⌘=")
    }

    /// One of the `several` ones may share a key with one that isn't: the monitor gives it to the panels
    /// while several are open, else to the other one, whose menu item alone shows it.
    func testAKeyTheSeveralPanelsShare() throws {
        let keys = Keys.shared
        let up = try XCTUnwrap(KeyTrigger("opt+cmd+up"))
        XCTAssertEqual(keys.action(for: up, several: true, on: "mac")?.id, "panels.focus_up")
        XCTAssertEqual(keys.action(for: up, several: false, on: "mac")?.id, "thread.select_post")
        XCTAssertNil(keys.action(for: up, several: false, on: "ipad"))                  // the iPad selects no posts

        keys.adopt(config(["app.keys.panels.zoom": .array([.string("opt+cmd+n")])]))   // New Channel's
        XCTAssertNil(keys.shortcut("panels.zoom"), "the menu leaves it to New Channel's item")
        XCTAssertNotNil(keys.shortcut("new.channel"))
        XCTAssertEqual(keys.action(for: try XCTUnwrap(KeyTrigger("opt+cmd+n")), several: true, on: "mac")?.id, "panels.zoom")
    }

    func testAPlacesKeysAreItsOwn() throws {
        let e = try XCTUnwrap(KeyTrigger("e"))
        XCTAssertEqual(Keys.shared.action(for: e, in: "list", on: "mac")?.id, "list.done")
        XCTAssertEqual(Keys.shared.action(for: e, in: "post", on: "mac")?.id, "post.edit")
        XCTAssertNil(Keys.shared.action(for: e, in: "files", on: "mac"))
        XCTAssertNil(Keys.shared.action(for: e, several: false, on: "mac"), "a place's keys aren't the window's")
        XCTAssertNil(Keys.shared.shortcut("list.done"), "nor a menu's")
        let right = try XCTUnwrap(KeyTrigger("right"))
        XCTAssertEqual(Keys.shared.action(for: right, in: "files", on: "mac")?.id, "files.next")
        XCTAssertEqual(Keys.shared.action(for: right, in: "list", on: "mac")?.id, "list.select_post")
    }

    // MARK: lines to show

    func testRunsShowAsOneLineWhileTheyCan() throws {
        let keys = Keys.shared
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["panels.focus_left"])), "⌥⌘ and an arrow")
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["panels.resize_left"])), "⌃⌘ or ⌥⇧⌘ and an arrow")
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["go.channel_1"])), "⌘1–9")
        XCTAssertEqual(keys.label(try XCTUnwrap(Keys.runs["panels.layout_1"])), "⌃1–9")
        let panels = keys.lines("panels", on: "mac")
        XCTAssertEqual(panels.first { $0.id == "panels.focus_left" }?.keys, "⌥⌘ and an arrow")
        XCTAssertNil(panels.first { $0.id == "panels.focus_up" }, "in the run's line")

        keys.adopt(config(["app.keys.panels.focus_up": .array([.string("ctrl+up")]), "app.keys.go.channel_3": .array([])]))
        XCTAssertNil(keys.label(try XCTUnwrap(Keys.runs["panels.focus_left"])))
        let now = keys.lines("panels", on: "mac")
        XCTAssertEqual(now.first { $0.id == "panels.focus_up" }?.keys, "⌃↑")
        XCTAssertEqual(now.first { $0.id == "panels.focus_left" }?.what, "Focus Left")
        let go = keys.lines("go", on: "mac")
        XCTAssertNil(go.first { $0.id == "go.channel_3" }, "no key: not shown")
        XCTAssertEqual(go.first { $0.id == "go.channel_4" }?.keys, "⌘4")
    }

    // MARK: Settings › Keys' recording

    func testRecordingAKey() throws {
        let thread = try XCTUnwrap(Keys.shared.action("new.thread")), next = try XCTUnwrap(Keys.shared.action("list.next"))
        let cmdE = try XCTUnwrap(KeyTrigger("cmd+e")), j = try XCTUnwrap(KeyTrigger("j"))
        XCTAssertEqual(KeyRecord.pressed(KeyTrigger("escape"), for: thread, keys: thread.defaults, adding: false), .stop)
        XCTAssertEqual(KeyRecord.pressed(KeyTrigger("cmd+escape"), for: thread, keys: [], adding: false),
                       .save([try XCTUnwrap(KeyTrigger("cmd+escape"))]))
        XCTAssertEqual(KeyRecord.pressed(cmdE, for: thread, keys: thread.defaults, adding: false), .save([cmdE]))
        XCTAssertEqual(KeyRecord.pressed(cmdE, for: thread, keys: thread.defaults, adding: true), .save(thread.defaults + [cmdE]))
        XCTAssertEqual(KeyRecord.pressed(cmdE, for: thread, keys: [cmdE], adding: true), .save([cmdE]))
        guard case .keep = KeyRecord.pressed(j, for: thread, keys: [], adding: false) else { return XCTFail("a window's key needs ⌘, ⌥ or ⌃") }
        XCTAssertEqual(KeyRecord.pressed(j, for: next, keys: next.defaults, adding: false), .save([j]))
        guard case .keep = KeyRecord.pressed(nil, for: thread, keys: [], adding: false) else { return XCTFail("not a key") }
        let four = ["ctrl+a", "ctrl+b", "ctrl+c", "ctrl+d"].compactMap(KeyTrigger.init)
        guard case .keep = KeyRecord.pressed(cmdE, for: thread, keys: four, adding: true) else { return XCTFail("four at most") }
    }

    // MARK: following your settings

    /// A menu item's key is read from Keys.shared, which follows the app's settings as they come in.
    func testAMenuKeyFollowsAConfigChange() throws {
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:9")!, token: ""))
        XCTAssertEqual(Keys.shared.shortcut("panels.split_right")?.key, KeyEquivalent("d"))
        model.adoptConfig(config(["app.keys.panels.split_right": .array([.string("ctrl+cmd+e")])], version: 7))
        let changed = try XCTUnwrap(Keys.shared.shortcut("panels.split_right"))
        XCTAssertEqual(changed.key, KeyEquivalent("e"))
        XCTAssertEqual(changed.modifiers, [.control, .command])
        // config.updated from another device: back to the default
        model.adoptConfig(config(["app.keys.panels.split_right": .array([.string("cmd+d")])], version: 8))
        XCTAssertEqual(Keys.shared.shortcut("panels.split_right")?.key, KeyEquivalent("d"))
        XCTAssertTrue(Keys.shared.isDefault("panels.split_right"))
        #if os(iOS)
        XCTAssertEqual(TileKeys.extra(Keys.shared).filter { $0.id == "panels.even" }.map(\.key.description), ["opt+cmd+="])
        XCTAssertEqual(TileKeys.extra(Keys.shared).filter { $0.id == "panels.resize_left" }.map(\.key.description), ["opt+shift+cmd+left"])
        model.adoptConfig(config(["app.keys.panels.even": .array([.string("opt+cmd+=")])], version: 9))
        XCTAssertFalse(TileKeys.extra(Keys.shared).contains { $0.id == "panels.even" }, "one key: the menu's")
        XCTAssertEqual(Keys.shared.shortcut("panels.even")?.modifiers, [.option, .command])
        #endif
    }

    /// Settings › Keys saves through PUT /v1/me/config; a clash is core's 400, and its message comes back as
    /// it is, with the keys as they were.
    func testSavingAndCoresClashMessage() async throws {
        let core = try await ConfigCore.start()
        defer { core.stop() }
        let model = AppModel(api: API(baseURL: URL(string: "http://127.0.0.1:\(core.port)")!, token: "t"))
        model.config = config([:], version: 3)

        let said = await model.setKeys("panels.split_right", [try XCTUnwrap(KeyTrigger("cmd+e"))])
        XCTAssertNil(said)
        XCTAssertEqual(core.sent.last?["values"] as? [String: [String]], ["app.keys.panels.split_right": ["cmd+e"]])
        XCTAssertEqual(core.sent.last?["version"] as? Int, 3)
        XCTAssertEqual(Keys.shared.symbols("panels.split_right"), "⌘E")

        let clash = await model.setKeys("new.thread", [try XCTUnwrap(KeyTrigger("cmd+e"))])
        XCTAssertEqual(clash, ConfigCore.clash)
        XCTAssertEqual(Keys.shared.symbols("new.thread"), "⌘N", "put back")
        XCTAssertNil(model.notice, "Settings › Keys shows it under the action")

        let back = await model.setKeys("panels.split_right", nil)
        XCTAssertNil(back)
        XCTAssertTrue((core.sent.last?["values"] as? [String: Any])?["app.keys.panels.split_right"] is NSNull)
        XCTAssertEqual(Keys.shared.symbols("panels.split_right"), "⌘D")
    }
}

/// A core on 127.0.0.1 for PUT /v1/me/config: it keeps each request's body, says no with a clash to ⌘E for
/// New Thread once Split Right has it, and otherwise saves.
final class ConfigCore: @unchecked Sendable {
    static let clash = "cmd+e is Split Right's (app.keys.panels.split_right): a key does one thing"
    private let listener: NWListener
    private let lock = NSLock()
    private var bodies: [[String: Any]] = []
    private var values: [String: Any] = [:]
    private var version = 3

    var port: UInt16 { listener.port?.rawValue ?? 0 }
    var sent: [[String: Any]] { lock.withLock { bodies } }

    private init() throws { listener = try NWListener(using: .tcp, on: .any) }

    static func start() async throws -> ConfigCore {
        let core = try ConfigCore()
        core.listener.newConnectionHandler = { [core] c in
            c.start(queue: .global())
            core.read(c, Data())
        }
        let ready = AsyncStream<Void> { go in
            core.listener.stateUpdateHandler = { state in
                if case .ready = state { go.yield(); go.finish() }
            }
        }
        core.listener.start(queue: .global())
        for await _ in ready { break }
        return core
    }

    func stop() { listener.cancel() }

    private func read(_ c: NWConnection, _ got: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { [self] data, _, finished, error in
            let all = got + (data ?? Data())
            guard let head = all.range(of: Data("\r\n\r\n".utf8)) else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let headers = String(decoding: all[..<head.lowerBound], as: UTF8.self).lowercased()
            let length = headers.split(separator: "\r\n").first { $0.hasPrefix("content-length:") }
                .flatMap { Int($0.dropFirst("content-length:".count).trimmingCharacters(in: .whitespaces)) } ?? 0
            let body = all[head.upperBound...]
            guard body.count >= length else {
                if !finished, error == nil { read(c, all) }
                return
            }
            let (status, answer) = answer(Data(body.prefix(length)))
            let json = (try? JSONSerialization.data(withJSONObject: answer)) ?? Data()
            var reply = Data(("HTTP/1.1 \(status) \(status == 200 ? "OK" : "Bad Request")\r\nContent-Type: application/json\r\n"
                              + "Content-Length: \(json.count)\r\nConnection: close\r\n\r\n").utf8)
            reply.append(json)
            c.send(content: reply, completion: .contentProcessed { _ in c.cancel() })
        }
    }

    private func answer(_ body: Data) -> (Int, Any) {
        lock.withLock {
            let request = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any] ?? [:]
            bodies.append(request)
            let change = request["values"] as? [String: Any] ?? [:]
            if let keys = change["app.keys.new.thread"] as? [String], keys.contains("cmd+e"),
               (values["app.keys.panels.split_right"] as? [String])?.contains("cmd+e") == true {
                return (400, ["error": ["code": "bad_request", "message": Self.clash]])
            }
            for (k, v) in change { values[k] = v is NSNull ? nil : v }
            version += 1
            return (200, ["version": version, "values": values])
        }
    }
}
