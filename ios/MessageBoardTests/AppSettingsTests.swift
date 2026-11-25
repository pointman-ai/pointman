import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// settings/app.toml (James, channel 649 [7053]): every `app.*` setting with its type, default and range, in the
/// apps as a folder (as keys/ is), since core stores settings as they come and fills in no defaults. AppConfig
/// reads the same ones with the same defaults: each it reads is listed and each listed is read, a number keeps
/// to its min and max, and an enum takes its values and nothing else. Compiled into the Mac's tests too.
final class AppSettingsTests: XCTestCase {
    /// One `[[setting]]`.
    struct Setting {
        let key: String
        let type: String
        let value: JSONValue
        let values: [String]
        let min: Double?
        let max: Double?
    }

    static let types: Set<String> = ["enum", "bool", "number", "handles", "theme", "sections", "enums", "channel_groups"]

    private func load() throws -> [Setting] {
        let folder = try XCTUnwrap(Bundle.main.url(forResource: "settings", withExtension: nil), "no settings/ in the app")
        let root = try TOML.parse(String(contentsOf: folder.appending(path: "app.toml"), encoding: .utf8))
        XCTAssertEqual(root["format"], .int(1))
        guard case .array(let list)? = root["setting"] else { throw Missing(what: "no [[setting]]") }
        return try list.map { item in
            guard case .table(let t) = item, case .string(let key)? = t["key"], case .string(let type)? = t["type"],
                  let value = t["default"].flatMap(Self.json), case .string(let doc)? = t["doc"], !doc.isEmpty
            else { throw Missing(what: "a setting needs key, type, default and doc: \(item)") }
            let values: [String] = if case .array(let a)? = t["values"] { a.compactMap { if case .string(let s) = $0 { s } else { nil } } } else { [] }
            return Setting(key: key, type: type, value: value, values: values, min: t["min"].flatMap(Self.number),
                           max: t["max"].flatMap(Self.number))
        }
    }

    struct Missing: Error {
        let what: String
    }

    private static func json(_ v: TOMLValue) -> JSONValue? {
        switch v {
        case .string(let s): .string(s)
        case .int(let n): .number(Double(n))
        case .float(let n): .number(n)
        case .bool(let b): .bool(b)
        case .array(let a): .array(a.compactMap(json))
        case .table: nil
        }
    }

    private static func number(_ v: TOMLValue) -> Double? {
        switch v {
        case .int(let n): Double(n)
        case .float(let n): n
        default: nil
        }
    }

    private func read(_ key: String, _ value: JSONValue? = nil) throws -> JSONValue {
        let reads = try XCTUnwrap(AppConfig.reads[key], "AppConfig doesn't read \(key)")
        return reads(AppConfig(values: value.map { [key: $0] } ?? [:]))
    }

    func testTheFileComesWithTheApp() throws {
        let settings = try load()
        XCTAssertFalse(settings.isEmpty, "settings/app.toml comes with the app")
        XCTAssertEqual(Set(settings.map(\.key)).count, settings.count, "a setting twice")
        for s in settings {
            XCTAssertTrue(s.key.hasPrefix("app."), s.key)
            XCTAssertFalse(s.key.hasPrefix(Keys.prefix), "\(s.key): the keys' settings are keys.toml's")
            XCTAssertTrue(Self.types.contains(s.type), "\(s.key): \(s.type)")
            switch s.type {
            case "enum": XCTAssertTrue(s.value.string.map { s.values.contains($0) } ?? false, "\(s.key): its default is one of its values")
            case "number":
                let (lo, hi, d) = (try XCTUnwrap(s.min, s.key), try XCTUnwrap(s.max, s.key), try XCTUnwrap(s.value.double, s.key))
                XCTAssertTrue(lo <= d && d <= hi, "\(s.key): \(d) from \(lo) to \(hi)")
            case "bool": XCTAssertNotNil(s.value.bool, s.key)
            case "handles", "sections", "channel_groups": if case .array = s.value {} else { XCTFail("\(s.key): a list") }
            case "enums":
                guard case .array(let a) = s.value else { XCTFail("\(s.key): a list"); continue }
                XCTAssertTrue(a.allSatisfy { $0.string.map(s.values.contains) ?? false }, "\(s.key): each of its values")
            default: XCTAssertNotNil(s.value.string, s.key)
            }
        }
    }

    /// Each setting AppConfig reads is listed, and each listed is read.
    func testAppConfigReadsTheSettingsListed() throws {
        let listed = Set(try load().map(\.key)), read = Set(AppConfig.reads.keys)
        XCTAssertEqual(read.subtracting(listed), [], "read but not in settings/app.toml")
        XCTAssertEqual(listed.subtracting(read), [], "in settings/app.toml but AppConfig doesn't read it")
    }

    /// With nothing set (core sends only the keys you've set), each reads as its default in the file.
    func testTheDefaultsAreTheFiles() throws {
        for s in try load() {
            XCTAssertEqual(try read(s.key), s.value, s.key)
        }
    }

    /// A value of its type reads as it is, kept to its range; one that isn't reads as its default.
    func testValuesReadAsTheFileSays() throws {
        for s in try load() {
            switch s.type {
            case "enum":
                for v in s.values { XCTAssertEqual(try read(s.key, .string(v)), .string(v), s.key) }
            case "number":
                let (lo, hi) = (try XCTUnwrap(s.min), try XCTUnwrap(s.max))
                for v in [lo, hi, (lo + hi) / 2] { XCTAssertEqual(try read(s.key, .number(v)), .number(v), s.key) }
                XCTAssertEqual(try read(s.key, .number(lo - 1)), .number(lo), "\(s.key): its min at least")
                XCTAssertEqual(try read(s.key, .number(hi + 1)), .number(hi), "\(s.key): its max at most")
            case "bool":
                for b in [true, false] { XCTAssertEqual(try read(s.key, .bool(b)), .bool(b), s.key) }
            case "handles":
                XCTAssertEqual(try read(s.key, .array([.string("scene"), .string("cairn")])), .array([.string("scene"), .string("cairn")]))
            case "sections":
                // in the order written, never sorted; each once
                XCTAssertEqual(try read(s.key, .array([.string("todos"), .string("ext:github/reviews"), .string("rings"), .string("todos")])),
                               .array([.string("todos"), .string("ext:github/reviews"), .string("rings")]), s.key)
                XCTAssertEqual(try read(s.key, .array([])), .array([]), "\(s.key): none shown is a choice")
            case "enums":
                // each once, and one that isn't of its values left out: in the order written where the order is the
                // point (the sidebar's items, channel 9921 [12920]), else in the file's (folded sections, a set)
                let all = s.values.map(JSONValue.string)
                let ordered = s.key == SidebarLayout.itemsKey ? Array(all.reversed()) : all
                XCTAssertEqual(try read(s.key, .array(all.reversed() + [.string("someday")] + all)), .array(ordered), s.key)
                XCTAssertEqual(try read(s.key, .array([])), .array([]), s.key)
            case "channel_groups":
                // as written; a group left without `folded` is unfolded, and one with no name isn't a group
                let spark: JSONValue = .object(["name": .string("Spark"), "channels": .array([.number(12), .number(40)]), "folded": .bool(true)])
                let ops: JSONValue = .object(["name": .string("Ops"), "channels": .array([.number(3)])])
                XCTAssertEqual(try read(s.key, .array([spark, ops, .object(["channels": .array([.number(5)])])])),
                               .array([spark, .object(["name": .string("Ops"), "channels": .array([.number(3)]), "folded": .bool(false)])]), s.key)
            default:
                XCTAssertEqual(try read(s.key, .string("miami")), .string("miami"), s.key)
            }
            let other: JSONValue = s.type == "bool" || s.type == "number" ? .string("someday") : .bool(true)
            XCTAssertEqual(try read(s.key, other), s.value, "\(s.key): not one of its values")
            if s.type == "enum" { XCTAssertEqual(try read(s.key, .string("someday")), s.value, s.key) }
        }
    }

    // MARK: per device and per group (docs/dev/config.md)

    /// Core's answer as this device ends up with it: its name, each key's file and your groups in their order;
    /// from a `config.updated` (the generated client's type) the same; and one kept from before, with none of
    /// them, still reads.
    func testThisDevicesSettingsAndWhereEachComesFrom() throws {
        let json = #"""
        {"version": 7, "device": "iphone", "values": {"app.panes.bar": "hidden", "app.vignette": 0.4},
         "from": {"app.panes.bar": "app.mobile.toml", "app.vignette": "app.toml"},
         "groups": [{"name": "work", "devices": ["macbook-pro-3", "nixos"]}, {"name": "studio", "devices": ["iphone"]}],
         "set": ["app.panes.bar", "app.vignette"], "updated_at": null, "updated_by": "james"}
        """#
        let c = try JSONDecoder().decode(AppConfig.self, from: Data(json.utf8))
        XCTAssertEqual(c.device, "iphone")
        XCTAssertEqual(c.panesBar, .hidden)
        XCTAssertEqual(c.groups.map(\.name), ["work", "studio"], "in [groups]' order")
        XCTAssertEqual(c.groups.first?.devices, ["macbook-pro-3", "nixos"])
        let typed = try BoardV1.decode(Components.Schemas.GetConfigResponse.self, from: Data(#"""
        {"config": {"version": 7, "device": {"id": "dev_4", "name": "iphone"}, "values": {"app.panes.bar": "hidden", "app.vignette": 0.4},
                    "sources": {"app.panes.bar": "app.mobile.toml", "app.vignette": "app.toml"},
                    "groups": [{"name": "work", "devices": [{"name": "macbook-pro-3"}, {"name": "nixos"}]}, {"name": "studio", "devices": [{"name": "iphone"}]}],
                    "updatedBy": {"id": "mem_1"}},
         "linked": {"members": [{"id": "mem_1", "handle": "james", "name": "James", "kind": "KIND_PERSON"}]}}
        """#.utf8))
        XCTAssertEqual(AppConfig(try XCTUnwrap(typed.config), linked: Linked(typed.linked)), c, "GetConfig and config.updated keep them")

        let kept = try JSONDecoder().decode(AppConfig.self, from: Data(#"{"version": 3, "values": {"app.panes.bar": "always"}}"#.utf8))
        XCTAssertEqual(kept, AppConfig(version: 3, values: [AppConfig.barKey: .string("always")]))
        XCTAssertEqual(try JSONDecoder().decode(AppConfig.self, from: JSONEncoder().encode(c)), c, "kept on this device as read")
    }

    /// The layer a change goes on is the file its value comes from; app.toml's and a default's is every device's.
    /// Settings names the file only when it's a group's or a device's.
    func testAChangeGoesToItsFile() {
        let c = AppConfig(values: [AppConfig.barKey: .string("hidden"), AppConfig.opacityKey: .number(0.5),
                                   AppConfig.agentsKey: .bool(false), AppConfig.vimKey: .bool(true)],
                          device: "macbook-pro-3",
                          from: [AppConfig.barKey: "app.desktop.toml", AppConfig.opacityKey: "app.work.toml",
                                 AppConfig.agentsKey: "app.macbook-pro-3.toml", AppConfig.vimKey: "app.toml"])
        XCTAssertEqual(c.layer(AppConfig.barKey), "desktop")
        XCTAssertEqual(c.layer(AppConfig.opacityKey), "work")
        XCTAssertEqual(c.layer(AppConfig.agentsKey), "macbook-pro-3")
        XCTAssertNil(c.layer(AppConfig.vimKey), "app.toml's: every device")
        XCTAssertNil(c.layer(AppConfig.linksKey), "at its default: every device")
        XCTAssertEqual(c.file(AppConfig.barKey), "app.desktop.toml")
        XCTAssertEqual(c.file(AppConfig.agentsKey), "app.macbook-pro-3.toml")
        XCTAssertNil(c.file(AppConfig.vimKey), "app.toml's says nothing")
        XCTAssertNil(c.file(AppConfig.linksKey))
        for odd in ["app.toml", "app..toml", "pointman.toml", "app.a.b.toml", "app.mobile"] {
            XCTAssertNil(AppConfig.layer(of: odd), odd)
        }
        XCTAssertEqual(SettingFrom.text("app.desktop.toml"), "from app.desktop.toml")
        XCTAssertEqual(SettingFrom.unless("macbook-pro-3"),
                       "unless a group's or a device's file there sets one (this device's is app.macbook-pro-3.toml)")
        XCTAssertEqual(SettingFrom.unless(nil), "unless a group's or a device's file there sets one")
    }
}
