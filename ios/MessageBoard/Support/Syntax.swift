import SwiftUI

// Code blocks in colour (James, thread 649 [2994]; MB-208): a small highlighter for the languages
// posts carry most (shell, Python, Swift, Rust, TypeScript and JavaScript, Go, JSON, TOML, YAML, SQL,
// diff), from the fence's language or a guess, coloured by the theme's syntax palette. Each theme has
// one beside its Hues (Looks.swift); a few common ones come with it to take as they are. Shared with
// the Mac.

/// The colours a theme gives code: one per kind of token.
struct SyntaxPalette: Equatable {
    var plain: Color
    var keyword: Color
    var string: Color
    var number: Color
    var comment: Color
    var type: Color
    var function: Color
    /// a key in JSON, TOML or YAML; a diff's hunk header
    var key: Color
    var added: Color
    var removed: Color

    func color(_ kind: Syntax.Kind) -> Color {
        switch kind {
        case .plain: plain
        case .keyword: keyword
        case .string: string
        case .number: number
        case .comment: comment
        case .type: type
        case .function: function
        case .key: key
        case .added: added
        case .removed: removed
        }
    }

    private static let c = Sky.hex

    /// GitHub's, by day (Primer's light syntax colours).
    static let githubLight = SyntaxPalette(plain: c(0x1F2328), keyword: c(0xCF222E), string: c(0x0A3069), number: c(0x0550AE),
                                           comment: c(0x6E7781), type: c(0x953800), function: c(0x8250DF), key: c(0x0550AE),
                                           added: c(0x116329), removed: c(0x82071E))
    /// GitHub's, by night.
    static let githubDark = SyntaxPalette(plain: c(0xE6EDF3), keyword: c(0xFF7B72), string: c(0xA5D6FF), number: c(0x79C0FF),
                                          comment: c(0x8B949E), type: c(0xFFA657), function: c(0xD2A8FF), key: c(0x79C0FF),
                                          added: c(0x7EE787), removed: c(0xFFA198))
    /// Atom's One Dark.
    static let oneDark = SyntaxPalette(plain: c(0xABB2BF), keyword: c(0xC678DD), string: c(0x98C379), number: c(0xD19A66),
                                       comment: c(0x7F848E), type: c(0xE5C07B), function: c(0x61AFEF), key: c(0xE06C75),
                                       added: c(0x98C379), removed: c(0xE06C75))
    /// Catppuccin's own, in a flavour (its style guide's roles).
    static func catppuccin(_ flavour: Catppuccin) -> SyntaxPalette {
        let p = flavour.palette
        return SyntaxPalette(plain: p.text, keyword: p.mauve, string: p.green, number: p.peach, comment: p.overlay,
                             type: p.yellow, function: p.blue, key: p.lavender, added: p.green, removed: p.red)
    }
    /// The defaults a theme can take, by name.
    static let defaults: [(name: String, palette: SyntaxPalette)] = [("GitHub light", githubLight), ("GitHub dark", githubDark),
                                                                     ("One Dark", oneDark), ("Catppuccin Mocha", catppuccin(.mocha))]

    /// One palette in light and another in dark (Automatic's day and night themes).
    static func adaptive(light: SyntaxPalette, dark: SyntaxPalette) -> SyntaxPalette {
        let a = Color.adaptive
        return SyntaxPalette(plain: a(light.plain, dark.plain), keyword: a(light.keyword, dark.keyword),
                             string: a(light.string, dark.string), number: a(light.number, dark.number),
                             comment: a(light.comment, dark.comment), type: a(light.type, dark.type),
                             function: a(light.function, dark.function), key: a(light.key, dark.key),
                             added: a(light.added, dark.added), removed: a(light.removed, dark.removed))
    }
}

enum Syntax {
    enum Kind: Equatable { case plain, keyword, string, number, comment, type, function, key, added, removed }

    /// The languages it knows, by family: what comments, strings and keywords look like.
    enum Language: String, CaseIterable {
        case shell, python, swift, rust, typescript, go, json, toml, yaml, sql, diff
    }

    /// A fence's word for its language ("sh", "py", "ts", "yml"…), or nil when it's none of these.
    static func language(_ fence: String?) -> Language? {
        guard let word = fence?.lowercased().trimmingCharacters(in: .whitespaces), !word.isEmpty else { return nil }
        switch word {
        case "sh", "bash", "zsh", "shell", "console", "fish": return .shell
        case "py", "python", "python3": return .python
        case "swift": return .swift
        case "rs", "rust": return .rust
        case "ts", "tsx", "typescript", "js", "jsx", "javascript", "mjs": return .typescript
        case "go", "golang": return .go
        case "json", "jsonc", "json5": return .json
        case "toml": return .toml
        case "yaml", "yml": return .yaml
        case "sql", "postgres", "postgresql", "sqlite": return .sql
        case "diff", "patch": return .diff
        default: return nil
        }
    }

    /// A guess from the code itself, for a fence with no language.
    static func guess(_ code: String) -> Language? {
        let t = code.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return nil }
        let lines = t.split(separator: "\n", omittingEmptySubsequences: true).map { $0.trimmingCharacters(in: .whitespaces) }
        func any<Output>(_ pattern: Regex<Output>) -> Bool { lines.contains { $0.contains(pattern) } }
        if t.hasPrefix("diff --git") || lines.contains(where: { $0.hasPrefix("@@ ") }) { return .diff }
        if (t.hasPrefix("{") || t.hasPrefix("[")) && t.contains(#"":"#) || t.hasPrefix("{\n") && t.contains(#"": "#) { return .json }
        if any(#/^(SELECT|INSERT|UPDATE|DELETE|CREATE|ALTER|WITH)\b/#.ignoresCase()) && t.uppercased().contains(" FROM ")
            || any(#/^CREATE (TABLE|INDEX)/#.ignoresCase()) { return .sql }
        if any(#/^fn |^let mut |^impl |^use [a-z_]+::|^pub (fn|struct|enum) /#) { return .rust }
        if any(#/^package [a-z]+$/#) { return .go }
        if any(#/^func |^(let|var) [a-zA-Z_]+(: [A-Z][A-Za-z]*)? = |^import (SwiftUI|Foundation|UIKit)|^(struct|enum|class) [A-Z].*[:{]$/#) {
            return .swift
        }
        if any(#/^(def|class) [A-Za-z_]+.*:$|^(from [a-z_.]+ )?import [a-z_]+|^if __name__/#) { return .python }
        if any(#/^(const|let|export|import) .*(=|from)|=> \{|^function /#) { return .typescript }
        if any(#/^\[[A-Za-z0-9_.\-]+\]$/#) && any(#/^[A-Za-z0-9_\-]+ = /#) { return .toml }
        if lines.first.map({ $0.hasPrefix("$ ") || $0.hasPrefix("% ") }) == true
            || any(#/^(cd|git|uv|npm|pip|brew|curl|xcrun|mb|pointman|export|sudo|docker|ls|cat|echo) /#) { return .shell }
        if lines.count >= 2 && lines.allSatisfy({ $0.isEmpty || $0.hasPrefix("#") || $0.hasPrefix("- ") || $0.contains(#/^[A-Za-z0-9_\-]+:( |$)/#) }) {
            return .yaml
        }
        return nil
    }

    private static let keywords: [Language: Set<String>] = [
        .shell: ["if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "case", "esac", "function", "return",
                 "export", "local", "set", "unset", "source", "exit", "until"],
        .python: ["def", "class", "return", "if", "elif", "else", "for", "while", "in", "not", "and", "or", "is", "import",
                  "from", "as", "with", "try", "except", "finally", "raise", "lambda", "yield", "async", "await", "pass",
                  "break", "continue", "None", "True", "False", "global", "nonlocal", "assert", "del", "match", "case"],
        .swift: ["func", "let", "var", "if", "else", "guard", "return", "struct", "class", "enum", "protocol", "extension",
                 "import", "for", "in", "while", "switch", "case", "default", "break", "continue", "throw", "throws", "try",
                 "catch", "do", "async", "await", "private", "public", "internal", "fileprivate", "static", "self", "Self",
                 "nil", "true", "false", "some", "any", "init", "where", "defer", "inout", "mutating", "override", "final",
                 "weak", "lazy", "repeat", "is", "as", "@MainActor", "@State", "@Observable", "@Binding", "@Environment"],
        .rust: ["fn", "let", "mut", "if", "else", "match", "return", "struct", "enum", "impl", "trait", "use", "mod", "pub",
                "for", "in", "while", "loop", "break", "continue", "as", "ref", "self", "Self", "crate", "super", "where",
                "async", "await", "move", "const", "static", "unsafe", "dyn", "type", "true", "false", "Some", "None", "Ok", "Err"],
        .typescript: ["const", "let", "var", "function", "return", "if", "else", "for", "while", "of", "in", "new", "class",
                      "extends", "import", "export", "from", "default", "async", "await", "try", "catch", "finally", "throw",
                      "typeof", "instanceof", "interface", "type", "enum", "implements", "public", "private", "readonly",
                      "null", "undefined", "true", "false", "this", "switch", "case", "break", "continue", "as", "void"],
        .go: ["func", "package", "import", "var", "const", "type", "struct", "interface", "return", "if", "else", "for",
              "range", "switch", "case", "default", "go", "defer", "chan", "map", "select", "break", "continue", "nil",
              "true", "false", "err"],
        .json: ["true", "false", "null"],
        .toml: ["true", "false"],
        .yaml: ["true", "false", "null", "yes", "no", "on", "off"],
        .sql: ["select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create", "table", "index",
               "alter", "drop", "join", "left", "right", "inner", "outer", "on", "as", "and", "or", "not", "null", "is", "in",
               "group", "by", "order", "limit", "offset", "having", "with", "returning", "primary", "key", "references",
               "default", "unique", "distinct", "case", "when", "then", "else", "end", "asc", "desc", "union", "all", "exists",
               "begin", "commit", "true", "false", "if"],
        .diff: [],
    ]

    /// The code as runs of one kind each, in order; together they're the code exactly.
    static func tokens(_ code: String, _ language: Language) -> [(String, Kind)] {
        if language == .diff { return diff(code) }
        var out: [(String, Kind)] = []
        func add(_ s: Substring, _ k: Kind) {
            guard !s.isEmpty else { return }
            if let last = out.last, last.1 == k { out[out.count - 1].0 += s } else { out.append((String(s), k)) }
        }
        let words = keywords[language] ?? []
        let lineComment: [String] = switch language {
        case .shell, .python, .toml, .yaml: ["#"]
        case .sql: ["--"]
        case .json: []
        default: ["//"]
        }
        let blockComments = ([.swift, .rust, .typescript, .go, .sql] as [Language]).contains(language)
        let s = code
        var i = s.startIndex
        var lineStart = true
        while i < s.endIndex {
            let rest = s[i...]
            let ch = s[i]
            // comments
            if let mark = lineComment.first(where: { rest.hasPrefix($0) }),
               mark != "#" || lineStart || s[s.index(before: i)].isWhitespace {
                let end = rest.firstIndex(of: "\n") ?? s.endIndex
                add(s[i..<end], .comment); i = end; continue
            }
            if blockComments, rest.hasPrefix("/*") {
                let end = rest.range(of: "*/").map(\.upperBound) ?? s.endIndex
                add(s[i..<end], .comment); i = end; continue
            }
            // strings
            if ch == "\"" || ch == "'" || (ch == "`" && language != .sql) {
                if language == .python || language == .swift, rest.hasPrefix(String(repeating: ch, count: 3)) {
                    let fence = String(repeating: ch, count: 3)
                    let after = s.index(i, offsetBy: 3)
                    let end = s[after...].range(of: fence).map(\.upperBound) ?? s.endIndex
                    add(s[i..<end], .string); i = end; continue
                }
                if ch == "'" && (language == .rust || language == .swift) {     // a lifetime or a char, either way short
                    if let close = s[s.index(after: i)...].prefix(3).firstIndex(of: "'") {
                        let end = s.index(after: close)
                        add(s[i..<end], .string); i = end; continue
                    }
                    add(s[i...i], .plain); i = s.index(after: i); continue
                }
                var j = s.index(after: i)
                while j < s.endIndex, s[j] != ch, s[j] != "\n" || ch == "`" {
                    if s[j] == "\\" { j = s.index(after: j); if j == s.endIndex { break } }
                    j = s.index(after: j)
                }
                let end = j < s.endIndex ? s.index(after: j) : s.endIndex
                // a key: a JSON string before a colon
                var kind = Kind.string
                if language == .json, let colon = s[end...].first(where: { !$0.isWhitespace }), colon == ":" { kind = .key }
                add(s[i..<end], kind); i = end; lineStart = false; continue
            }
            // numbers
            if ch.isNumber, i == s.startIndex || !(s[s.index(before: i)].isLetter || s[s.index(before: i)] == "_") {
                var j = i
                while j < s.endIndex, s[j].isHexDigit || s[j] == "." || s[j] == "_" || s[j] == "x" || s[j] == "e" { j = s.index(after: j) }
                add(s[i..<j], .number); i = j; lineStart = false; continue
            }
            // words: keywords, types, calls, keys
            if ch.isLetter || ch == "_" || ch == "@" || (ch == "$" && language == .shell) {
                var j = s.index(after: i)
                while j < s.endIndex, s[j].isLetter || s[j].isNumber || s[j] == "_" || (language == .yaml || language == .toml) && s[j] == "-" {
                    j = s.index(after: j)
                }
                let word = s[i..<j]
                let next = s[j...].first(where: { $0 != " " })
                let kind: Kind
                if (language == .toml || language == .yaml) && lineStart && (next == "=" || next == ":") {
                    kind = .key
                } else if ch == "$" {
                    kind = .key
                } else if words.contains(language == .sql ? word.lowercased() : String(word)) {
                    kind = .keyword
                } else if s[j...].first == "(" && language != .sql && language != .shell {
                    kind = .function
                } else if word.first?.isUppercase == true && ([.swift, .rust, .typescript, .go, .python] as [Language]).contains(language) {
                    kind = .type
                } else {
                    kind = .plain
                }
                add(word, kind); i = j; lineStart = false; continue
            }
            // a TOML table header: [section]
            if language == .toml, lineStart, ch == "[" {
                let end = rest.firstIndex(of: "\n") ?? s.endIndex
                add(s[i..<end], .type); i = end; continue
            }
            add(s[i...i], .plain)
            if ch == "\n" { lineStart = true } else if !ch.isWhitespace { lineStart = false }
            i = s.index(after: i)
        }
        return out
    }

    /// A diff: added and removed lines, its hunk headers and file lines.
    private static func diff(_ code: String) -> [(String, Kind)] {
        var out: [(String, Kind)] = []
        let lines = code.split(separator: "\n", omittingEmptySubsequences: false)
        for (n, line) in lines.enumerated() {
            let kind: Kind = line.hasPrefix("+++") || line.hasPrefix("---") || line.hasPrefix("diff ") || line.hasPrefix("index ")
                ? .comment : line.hasPrefix("@@") ? .key : line.hasPrefix("+") ? .added : line.hasPrefix("-") ? .removed : .plain
            out.append((String(line) + (n < lines.count - 1 ? "\n" : ""), kind))
        }
        return out
    }

    /// The code coloured by a palette, or nil when its language isn't one it knows.
    static func attributed(_ code: String, fence: String?, palette: SyntaxPalette) -> AttributedString? {
        guard let language = language(fence) ?? (fence == nil ? guess(code) : nil) else { return nil }
        var out = AttributedString()
        for (text, kind) in tokens(code, language) {
            var run = AttributedString(text)
            run.foregroundColor = palette.color(kind)
            out += run
        }
        return out
    }
}
