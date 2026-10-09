import Foundation

// A TOML reader for what theme files and themes/schema.toml use (MB-380, docs/dev/themes.md): comments,
// tables and arrays of tables, dotted and quoted keys, strings (basic and literal, on one line or over
// several), integers (decimal, 0x, 0o, 0b), floats (inf and nan too), booleans, arrays and inline tables.
// Dates and times aren't in the format: they're a problem that says so. Every value keeps the line it's
// on, so a problem names it. Values nest at most 32 deep and keys have at most 32 parts, so no file can
// run it out of stack. Shared with the Mac.

/// A TOML value.
enum TOMLValue: Equatable {
    case string(String)
    case int(Int)
    case float(Double)
    case bool(Bool)
    case array([TOMLValue])
    case table(TOMLTable)

    var typeName: String {
        switch self {
        case .string: "a string"
        case .int: "an integer"
        case .float: "a number"
        case .bool: "true or false"
        case .array: "a list"
        case .table: "a table"
        }
    }
}

/// A table: its keys in the order they came, and the line of each.
struct TOMLTable: Equatable {
    var values: [String: TOMLValue] = [:]
    var order: [String] = []
    var lines: [String: Int] = [:]
    /// the line of its header, or of the inline table (0: the file's top)
    var line = 0
    /// made by a header or a dotted key, so a later header can't make it again; an inline table is closed
    fileprivate var defined = false
    fileprivate var closed = false
    /// an array of tables ([[x]]), which a header can add to
    fileprivate var arrayOfTables: Set<String> = []

    subscript(key: String) -> TOMLValue? { values[key] }

    func line(_ key: String) -> Int { lines[key] ?? line }

    fileprivate mutating func set(_ key: String, _ value: TOMLValue, line: Int) {
        if values[key] == nil { order.append(key) }
        values[key] = value
        lines[key] = line
    }

    static func == (a: TOMLTable, b: TOMLTable) -> Bool { a.values == b.values }
}

/// What's wrong with a file, and on which line.
struct TOMLError: Error, Equatable, CustomStringConvertible {
    let line: Int
    let message: String
    var description: String { "line \(line): \(message)" }
}

enum TOML {
    /// The file's top-level table, or the first problem in it.
    static func parse(_ text: String) throws -> TOMLTable {
        var reader = Reader(Array(text.unicodeScalars))
        return try reader.document()
    }
}

private struct Reader {
    /// how deep lists and inline tables nest, and how many parts a key has, at most
    static let deepest = 32

    let s: [Unicode.Scalar]
    var i = 0
    var line = 1
    var root = TOMLTable()
    /// where `key = value` lines go: the path of the last header
    var current: [String] = []
    /// lists and inline tables open around the value being read
    var depth = 0

    init(_ s: [Unicode.Scalar]) { self.s = s }

    var peek: Unicode.Scalar? { i < s.count ? s[i] : nil }

    func fail(_ message: String, line: Int? = nil) -> TOMLError { TOMLError(line: line ?? self.line, message: message) }

    mutating func advance() {
        if s[i] == "\n" { line += 1 }
        i += 1
    }

    /// Spaces and tabs (not newlines).
    mutating func spaces() {
        while let c = peek, c == " " || c == "\t" { i += 1 }
    }

    /// Spaces, newlines and comments, as between an array's items.
    mutating func blanks() {
        while let c = peek {
            if c == " " || c == "\t" || c == "\n" || c == "\r" { advance() } else if c == "#" { comment() } else { break }
        }
    }

    mutating func comment() {
        while let c = peek, c != "\n" { i += 1 }
    }

    /// The rest of a line: nothing, or a comment.
    mutating func endOfLine() throws {
        spaces()
        if peek == "#" { comment() }
        if peek == "\r" { i += 1 }
        guard let c = peek else { return }
        guard c == "\n" else { throw fail("expected the end of the line, found \"\(Character(c))\"") }
        advance()
    }

    mutating func document() throws -> TOMLTable {
        while true {
            blanks()
            guard let c = peek else { break }
            if c == "[" {
                try header()
            } else {
                let at = line
                let key = try keyPath()
                spaces()
                guard peek == "=" else { throw fail("expected = after \(key.joined(separator: "."))") }
                i += 1
                spaces()
                let value = try self.value()
                let path = current + key
                guard path.count <= Self.deepest else { throw fail("a key more than \(Self.deepest) parts deep", line: at) }
                try Reader.assign(&root, path[...], value, line: at)
                try endOfLine()
            }
        }
        return root
    }

    mutating func header() throws {
        let at = line
        i += 1
        let array = peek == "["
        if array { i += 1 }
        spaces()
        let path = try keyPath()
        spaces()
        guard peek == "]" else { throw fail("expected ] to close [\(path.joined(separator: "."))") }
        i += 1
        if array {
            guard peek == "]" else { throw fail("expected ]] to close [[\(path.joined(separator: "."))") }
            i += 1
        }
        try endOfLine()
        if array { try appendTable(path, line: at) } else { try defineTable(path, line: at) }
        current = path
    }

    /// One or more keys with dots between: `keys.id`, `"a b".c`.
    mutating func keyPath() throws -> [String] {
        var parts = [try key()]
        while true {
            spaces()
            guard peek == "." else { break }
            i += 1
            spaces()
            parts.append(try key())
            guard parts.count <= Self.deepest else { throw fail("a key more than \(Self.deepest) parts deep") }
        }
        return parts
    }

    mutating func key() throws -> String {
        guard let c = peek else { throw fail("expected a key") }
        if c == "\"" { return try basicString() }
        if c == "'" { return try literalString() }
        var out = ""
        while let c = peek, ("a"..."z").contains(c) || ("A"..."Z").contains(c) || ("0"..."9").contains(c) || c == "_" || c == "-" {
            out.unicodeScalars.append(c)
            i += 1
        }
        guard !out.isEmpty else { throw fail("expected a key, found \"\(Character(c))\"") }
        return out
    }

    mutating func value() throws -> TOMLValue {
        guard let c = peek else { throw fail("expected a value") }
        switch c {
        case "\"":
            return .string(try basicString())
        case "'":
            return .string(try literalString())
        case "[", "{":
            guard depth < Self.deepest else { throw fail("lists and tables nested more than \(Self.deepest) deep") }
            depth += 1
            defer { depth -= 1 }
            return c == "[" ? try array() : try inlineTable()
        case "t", "f", "i", "n":
            if match("true") { return .bool(true) }
            if match("false") { return .bool(false) }
            if match("inf") { return .float(.infinity) }
            if match("nan") { return .float(.nan) }
            throw fail("expected a value: true, false, a number, \"a string\", [a list] or {a table}")
        default:
            return try number()
        }
    }

    /// `word` next (and not the start of a longer one): taken.
    mutating func match(_ word: String) -> Bool {
        let w = Array(word.unicodeScalars)
        guard i + w.count <= s.count, Array(s[i..<i + w.count]) == w else { return false }
        if i + w.count < s.count, s[i + w.count].properties.isAlphabetic || s[i + w.count] == "_" { return false }
        i += w.count
        return true
    }

    /// The next scalars are these (nothing taken).
    func ahead(_ text: String) -> Bool {
        let w = Array(text.unicodeScalars)
        return i + w.count <= s.count && Array(s[i..<i + w.count]) == w
    }

    mutating func number() throws -> TOMLValue {
        let start = i
        var negative = false
        if let c = peek, c == "+" || c == "-" {
            negative = c == "-"
            i += 1
            if match("inf") { return .float(negative ? -.infinity : .infinity) }
            if match("nan") { return .float(.nan) }
        }
        // 0x1F, 0o17, 0b101: unsigned, as TOML has them
        if i == start, peek == "0", i + 1 < s.count, let radix = ["x": 16, "o": 8, "b": 2][Character(s[i + 1])] {
            i += 2
            var digits = ""
            while let c = peek, c.properties.isASCIIHexDigit || c == "_" {
                digits.unicodeScalars.append(c)
                i += 1
            }
            guard !digits.hasPrefix("_"), !digits.hasSuffix("_"),
                  let n = Int(digits.replacingOccurrences(of: "_", with: ""), radix: radix) else {
                throw fail("0\(Character(s[start + 1]))\(digits) isn't a number")
            }
            return .int(n)
        }
        var text = negative ? "-" : ""
        while let c = peek, ("0"..."9").contains(c) || c == "+" || c == "-" || c == "." || c == "_" || c == "e" || c == "E" {
            text.unicodeScalars.append(c)
            i += 1
        }
        guard text.count > (negative ? 1 : 0) else {
            let found = peek.map { "\"\(Character($0))\"" } ?? "the end"
            throw fail("expected a value: true, false, a number, \"a string\", [a list] or {a table}, found \(found)")
        }
        let exponent = text.contains("e") || text.contains("E")
        if peek == ":" || peek == "T" || (!exponent && text.dropFirst().contains("-")) {
            throw fail("\(text)… looks like a date or a time, which theme files don't have")
        }
        let clean = text.replacingOccurrences(of: "_", with: "")
        if !clean.contains(where: { $0 == "." || $0 == "e" || $0 == "E" }), let n = Int(clean) { return .int(n) }
        if clean.first != ".", clean.last != ".", !clean.contains(".e"), !clean.contains(".E"), let d = Double(clean), d.isFinite {
            return .float(d)
        }
        throw fail("\(text) isn't a number")
    }

    /// An escape in a basic string, after its backslash.
    mutating func escape(into out: inout String, opened at: Int) throws {
        guard let e = peek else { throw fail("a string that doesn't end", line: at) }
        i += 1
        switch e {
        case "\"": out += "\""
        case "\\": out += "\\"
        case "n": out += "\n"
        case "t": out += "\t"
        case "r": out += "\r"
        case "b": out += "\u{8}"
        case "f": out += "\u{C}"
        case "e": out += "\u{1B}"
        case "u", "U":
            let n = e == "u" ? 4 : 8
            guard i + n <= s.count, let v = UInt32(String(String.UnicodeScalarView(s[i..<i + n])), radix: 16),
                  let scalar = Unicode.Scalar(v) else { throw fail("a bad \\\(Character(e)) escape") }
            out.unicodeScalars.append(scalar)
            i += n
        default:
            throw fail("\\\(Character(e)) isn't an escape TOML has")
        }
    }

    mutating func basicString() throws -> String {
        if ahead("\"\"\"") { return try multiLine(quote: "\"", escapes: true) }
        let at = line
        i += 1
        var out = ""
        while true {
            guard let c = peek, c != "\n" else { throw fail("a string that doesn't end: add its closing \"", line: at) }
            i += 1
            if c == "\"" { return out }
            if c == "\\" { try escape(into: &out, opened: at) } else { out.unicodeScalars.append(c) }
        }
    }

    mutating func literalString() throws -> String {
        if ahead("'''") { return try multiLine(quote: "'", escapes: false) }
        let at = line
        i += 1
        var out = ""
        while true {
            guard let c = peek, c != "\n" else { throw fail("a string that doesn't end: add its closing '", line: at) }
            i += 1
            if c == "'" { return out }
            out.unicodeScalars.append(c)
        }
    }

    /// """…""" or '''…''', over lines: a line break straight after the opening is dropped; in a basic one, a
    /// backslash at the end of a line takes the break and the spaces after it.
    mutating func multiLine(quote: Unicode.Scalar, escapes: Bool) throws -> String {
        let at = line, closing = String(repeating: Character(quote), count: 3)
        i += 3
        if peek == "\r", i + 1 < s.count, s[i + 1] == "\n" { i += 1 }
        if peek == "\n" { advance() }
        var out = ""
        while true {
            guard let c = peek else { throw fail("a string that doesn't end: add its closing \(closing)", line: at) }
            if c == quote, ahead(closing) {
                var run = 0
                while i + run < s.count, s[i + run] == quote, run < 5 { run += 1 }
                out += String(repeating: Character(quote), count: run - 3)   // up to two quotes before the end are the string's
                i += run
                return out
            }
            if escapes, c == "\\" {
                i += 1
                var j = i
                while j < s.count, s[j] == " " || s[j] == "\t" { j += 1 }
                if j < s.count, s[j] == "\n" || s[j] == "\r" {           // a line-ending backslash
                    i = j
                    while let w = peek, w == " " || w == "\t" || w == "\n" || w == "\r" { advance() }
                    continue
                }
                try escape(into: &out, opened: at)
                continue
            }
            out.unicodeScalars.append(c)
            advance()
        }
    }

    mutating func array() throws -> TOMLValue {
        let at = line
        i += 1
        var items: [TOMLValue] = []
        while true {
            blanks()
            guard let c = peek else { throw fail("a list that doesn't end: add its closing ]", line: at) }
            if c == "]" { i += 1; return .array(items) }
            items.append(try value())
            blanks()
            if peek == "," { i += 1; continue }
            guard peek == "]" else { throw fail("expected , or ] in the list") }
        }
    }

    mutating func inlineTable() throws -> TOMLValue {
        var table = TOMLTable()
        table.line = line
        i += 1
        spaces()
        if peek == "}" { i += 1; table.closed = true; return .table(table) }
        while true {
            spaces()
            let at = line
            let key = try keyPath()
            spaces()
            guard peek == "=" else { throw fail("expected = after \(key.joined(separator: "."))") }
            i += 1
            spaces()
            let value = try self.value()
            try Reader.assign(&table, key[...], value, line: at)
            spaces()
            if peek == "," { i += 1; continue }
            guard peek == "}" else { throw fail("expected , or } in the table") }
            i += 1
            table.closed = true
            return .table(table)
        }
    }

    // MARK: putting values in place

    /// `body` on the table under `key` (made if it's missing; the last of an array of tables). It's taken out
    /// of `table` while `body` runs, so changing it copies nothing.
    static func within(_ table: inout TOMLTable, _ key: String, line: Int, _ body: (inout TOMLTable) throws -> Void) throws {
        guard var taken = table.values.removeValue(forKey: key) else {
            var inner = TOMLTable()
            inner.line = line
            try body(&inner)
            table.set(key, .table(inner), line: line)
            return
        }
        if case .table(var inner) = taken, !inner.closed {
            taken = .bool(false)                              // the one copy let go, so `inner` is changed in place
            try body(&inner)
            table.values[key] = .table(inner)
        } else if case .array(var items) = taken, table.arrayOfTables.contains(key) {
            taken = .bool(false)
            guard case .table(var last)? = items.popLast() else { throw TOMLError(line: line, message: "\(key) isn't a table") }
            try body(&last)
            items.append(.table(last))
            table.values[key] = .array(items)
        } else {
            table.values[key] = taken
            throw TOMLError(line: line, message: "\(key) is already set to a value, so it can't hold keys")
        }
    }

    /// `a.b.c = v` in `table`: a and b are tables (made if need be), c is new.
    static func assign(_ table: inout TOMLTable, _ path: ArraySlice<String>, _ value: TOMLValue, line: Int) throws {
        let key = path[path.startIndex]
        if path.count == 1 {
            guard table.values[key] == nil else { throw TOMLError(line: line, message: "\(key) is set twice") }
            table.set(key, value, line: line)
            return
        }
        let made = table.values[key] == nil
        try within(&table, key, line: line) { inner in
            if made { inner.defined = true }
            try assign(&inner, path.dropFirst(), value, line: line)
        }
    }

    /// `[a.b]`: makes the table (and its parents), once.
    mutating func defineTable(_ path: [String], line: Int) throws {
        try Reader.walk(&root, path[...], line: line) { table, key in
            switch table.values[key] {
            case nil:
                var t = TOMLTable()
                t.line = line
                t.defined = true
                table.set(key, .table(t), line: line)
            case .table(let t)? where !t.defined && !t.closed:
                try Reader.within(&table, key, line: line) { inner in
                    inner.defined = true
                    inner.line = line
                }
                table.lines[key] = line
            default:
                throw TOMLError(line: line, message: "[\(path.joined(separator: "."))] is defined twice")
            }
        }
    }

    /// `[[a.b]]`: a new table at the end of the array a.b.
    mutating func appendTable(_ path: [String], line: Int) throws {
        try Reader.walk(&root, path[...], line: line) { table, key in
            var t = TOMLTable()
            t.line = line
            t.defined = true
            switch table.values.removeValue(forKey: key) {
            case nil:
                table.arrayOfTables.insert(key)
                table.set(key, .array([.table(t)]), line: line)
            case .array(var items)? where table.arrayOfTables.contains(key):
                items.append(.table(t))
                table.values[key] = .array(items)
            case let other?:
                table.values[key] = other
                throw TOMLError(line: line, message: "[[\(path.joined(separator: "."))]]: \(key) is already something else")
            }
        }
    }

    /// Down `path` but its last key (making tables as it goes, into the last of an array of tables), then `last`.
    static func walk(_ table: inout TOMLTable, _ path: ArraySlice<String>, line: Int,
                     _ last: (inout TOMLTable, String) throws -> Void) throws {
        let key = path[path.startIndex]
        if path.count == 1 { return try last(&table, key) }
        try within(&table, key, line: line) { inner in try walk(&inner, path.dropFirst(), line: line, last) }
    }
}
