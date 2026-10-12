import XCTest
#if os(macOS)
@testable import Message_Board
#else
@testable import MessageBoard
#endif

/// settings/app.toml (James, thread 649 [7053]): every `app.*` setting with its type, default and range, in the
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

    static let types: Set<String> = ["enum", "bool", "number", "handles", "theme", "sections"]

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
            case "handles", "sections": if case .array = s.value {} else { XCTFail("\(s.key): a list") }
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
            default:
                XCTAssertEqual(try read(s.key, .string("miami")), .string("miami"), s.key)
            }
            let other: JSONValue = s.type == "bool" || s.type == "number" ? .string("someday") : .bool(true)
            XCTAssertEqual(try read(s.key, other), s.value, "\(s.key): not one of its values")
            if s.type == "enum" { XCTAssertEqual(try read(s.key, .string("someday")), s.value, s.key) }
        }
    }
}
