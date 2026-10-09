import Foundation

// A TOML reader for what theme files and themes/schema.toml use (MB-380, docs/dev/themes.md): comments,
// tables and arrays of tables, dotted and quoted keys, strings, integers, floats, booleans, arrays (over
// several lines) and inline tables. Every value keeps the line it's on, so a problem names it. Shared
// with the Mac.

/// A TOML value, with the line it starts on.
indirect enum TOMLValue: Equatable {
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
    let s: [Unicode.Scalar]
    var i = 0
    var line = 1
    var root = TOMLTable()
    /// where `key = value` lines go: the path of the last header
    var current: [String] = []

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
                try assign(current + key, value, line: at)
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
        case "[":
            return try array()
        case "{":
            return try inlineTable()
        case "t", "f":
            if match("true") { return .bool(true) }
            if match("false") { return .bool(false) }
            throw fail("expected a value: true, false, a number, \"a string\", [a list] or {a table}")
        default:
            return try number()
        }
    }

    mutating func match(_ word: String) -> Bool {
        let w = Array(word.unicodeScalars)
        guard i + w.count <= s.count, Array(s[i..<i + w.count]) == w else { return false }
        if i + w.count < s.count, let next = Optional(s[i + w.count]), next.properties.isAlphabetic || next == "_" { return false }
        i += w.count
        return true
    }

    mutating func number() throws -> TOMLValue {
        var text = ""
        while let c = peek, ("0"..."9").contains(c) || c == "+" || c == "-" || c == "." || c == "_" || c == "e" || c == "E" {
            text.unicodeScalars.append(c)
            i += 1
        }
        guard !text.isEmpty else {
            throw fail("expected a value: true, false, a number, \"a string\", [a list] or {a table}, found \"\(Character(peek!))\"")
        }
        let clean = text.replacingOccurrences(of: "_", with: "")
        if !clean.contains(where: { $0 == "." || $0 == "e" || $0 == "E" }), let n = Int(clean) { return .int(n) }
        if clean.first != ".", clean.last != ".", !clean.contains(".e"), !clean.contains(".E"), let d = Double(clean), d.isFinite {
            return .float(d)
        }
        throw fail("\(text) isn't a number")
    }

    mutating func basicString() throws -> String {
        let at = line
        i += 1
        var out = ""
        while true {
            guard let c = peek, c != "\n" else { throw fail("a string that doesn't end: add its closing \"", line: at) }
            i += 1
            if c == "\"" { return out }
            guard c == "\\" else { out.unicodeScalars.append(c); continue }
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
    }

    mutating func literalString() throws -> String {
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
            try Reader.assign(&table, key, value, line: at)
            spaces()
            if peek == "," { i += 1; continue }
            guard peek == "}" else { throw fail("expected , or } in the table") }
            i += 1
            table.closed = true
            return .table(table)
        }
    }

    // MARK: putting values in place

    mutating func assign(_ path: [String], _ value: TOMLValue, line: Int) throws {
        try Reader.assign(&root, path, value, line: line)
    }

    /// `a.b.c = v` in `table`: a and b are tables (made if need be), c is new.
    static func assign(_ table: inout TOMLTable, _ path: [String], _ value: TOMLValue, line: Int) throws {
        let key = path[0]
        if path.count == 1 {
            guard table.values[key] == nil else { throw TOMLError(line: line, message: "\(key) is set twice") }
            table.set(key, value, line: line)
            return
        }
        var inner: TOMLTable
        switch table.values[key] {
        case nil:
            inner = TOMLTable()
            inner.line = line
            inner.defined = true
        case .table(let t) where !t.closed:
            inner = t
        case .array(let items) where table.arrayOfTables.contains(key):
            // into the last of an array of tables: `kind = …` under [[scene.layer]]
            guard case .table(var last) = items.last else { throw TOMLError(line: line, message: "\(key) isn't a table") }
            try assign(&last, Array(path.dropFirst()), value, line: line)
            table.values[key] = .array(items.dropLast() + [.table(last)])
            return
        default:
            throw TOMLError(line: line, message: "\(key) is already set to a value, so it can't hold keys")
        }
        try assign(&inner, Array(path.dropFirst()), value, line: line)
        table.set(key, .table(inner), line: table.lines[key] ?? line)
    }

    /// `[a.b]`: makes the table (and its parents), once.
    mutating func defineTable(_ path: [String], line: Int) throws {
        try Reader.walk(&root, path, line: line) { table, key in
            switch table.values[key] {
            case nil:
                var t = TOMLTable()
                t.line = line
                t.defined = true
                table.set(key, .table(t), line: line)
            case .table(var t) where !t.defined && !t.closed:
                t.defined = true
                t.line = line
                table.set(key, .table(t), line: line)
            default:
                throw TOMLError(line: line, message: "[\(path.joined(separator: "."))] is defined twice")
            }
        }
    }

    /// `[[a.b]]`: a new table at the end of the array a.b.
    mutating func appendTable(_ path: [String], line: Int) throws {
        try Reader.walk(&root, path, line: line) { table, key in
            var t = TOMLTable()
            t.line = line
            t.defined = true
            switch table.values[key] {
            case nil:
                table.arrayOfTables.insert(key)
                table.set(key, .array([.table(t)]), line: line)
            case .array(let items) where table.arrayOfTables.contains(key):
                table.values[key] = .array(items + [.table(t)])
            default:
                throw TOMLError(line: line, message: "[[\(path.joined(separator: "."))]]: \(key) is already something else")
            }
        }
    }

    /// Down `path` but its last key (making tables as it goes, into the last of an array of tables), then `last`.
    static func walk(_ table: inout TOMLTable, _ path: [String], line: Int,
                     _ last: (inout TOMLTable, String) throws -> Void) throws {
        let key = path[0]
        if path.count == 1 { return try last(&table, key) }
        switch table.values[key] {
        case nil:
            var inner = TOMLTable()
            inner.line = line
            try walk(&inner, Array(path.dropFirst()), line: line, last)
            table.set(key, .table(inner), line: line)
        case .table(var inner) where !inner.closed:
            try walk(&inner, Array(path.dropFirst()), line: line, last)
            table.values[key] = .table(inner)
        case .array(let items) where table.arrayOfTables.contains(key):
            guard case .table(var inner) = items.last else { throw TOMLError(line: line, message: "\(key) isn't a table") }
            try walk(&inner, Array(path.dropFirst()), line: line, last)
            table.values[key] = .array(items.dropLast() + [.table(inner)])
        default:
            throw TOMLError(line: line, message: "\(key) is already set to a value, so it can't hold a table")
        }
    }
}
