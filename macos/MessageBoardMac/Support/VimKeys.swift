import AppKit
import Observation
import SwiftUI

// Vim keys in the Mac's reply box (James, thread 649 [6925]: like Claude Code's, `app.compose.vim`, off
// by default). Insert mode is the box as it always was; Esc goes to normal mode, whose keys move, edit
// and select as Vim's do. VimKeys works on a model of the box's text and selection (UTF-16 offsets, as
// NSTextView has them), so every key is tested with no window (VimKeysTests); `.vimKeys` hands it the
// field editor's text with each key and puts back what comes out.

/// A key as the vim keys take it.
enum VimKey: Equatable {
    /// what was typed, shift included: "G", "$", "a"
    case char(Character)
    case escape
    case enter
    /// ⌃R
    case ctrl(Character)
}

/// What the box does with a key once the vim keys have had it.
enum VimOutcome: Equatable {
    /// the box takes it as it always has: typing in insert mode
    case pass
    /// done here: the text and selection given back are the box's now
    case handled
    /// Return outside insert mode: send, as Return does while typing
    case send
    /// Esc in normal mode with nothing pending: leave the box, as Esc does without vim keys
    case leave
}

/// The box's text and what's selected in it.
struct VimBuffer: Equatable {
    var text: String
    var selection: NSRange

    init(_ text: String, _ selection: NSRange? = nil) {
        self.text = text
        self.selection = selection ?? NSRange(location: (text as NSString).length, length: 0)
    }
}

@Observable
final class VimKeys {
    enum Mode: String {
        case insert = "INSERT", normal = "NORMAL", visual = "VISUAL", visualLine = "VISUAL LINE"
    }

    /// What y, d, c and x took: its own register, not the clipboard. `lines`: whole lines (yy, dd, V).
    struct Register: Equatable {
        var text: String
        var lines: Bool
    }

    private(set) var mode: Mode = .insert
    /// the keys of a command not done yet, as Vim shows them: "2d", "g", "di"
    private(set) var pending = ""
    @ObservationIgnored private(set) var register: Register?

    // a command being typed: [count] [operator [count]] [g | i/a | f/t/F/T | r] key
    @ObservationIgnored private var count: Int?
    @ObservationIgnored private var opCount: Int?
    @ObservationIgnored private var op: Character?
    @ObservationIgnored private var prefix: Character?

    @ObservationIgnored private var cursor = 0
    @ObservationIgnored private var anchor = 0
    /// the column j and k keep to across shorter lines
    @ObservationIgnored private var column: Int?
    /// the selection last given to the box: anything else there was a click or typing, so it's taken as is
    @ObservationIgnored private var placed: NSRange?

    private struct Snapshot { var text: String; var cursor: Int }
    @ObservationIgnored private var undos: [Snapshot] = []
    @ObservationIgnored private var redos: [Snapshot] = []
    /// the box as it was when typing began: an insert (with the change that began it, cw or o) is one undo
    @ObservationIgnored private var typingFrom: Snapshot?

    @ObservationIgnored private var s: NSString = ""
    private var n: Int { s.length }

    /// Typing again from the start, nothing pending or to undo: the box just took the focus, or sent.
    func reset() {
        mode = .insert
        clearPending()
        undos = []
        redos = []
        typingFrom = nil
        placed = nil
        column = nil
    }

    /// A key about to be typed in insert mode: the box as it was before it, for u.
    func typing(_ buffer: VimBuffer) {
        if mode == .insert, typingFrom == nil { typingFrom = Snapshot(text: buffer.text, cursor: buffer.selection.location) }
    }

    /// A key pressed in the box. `clipboard` is what p puts when nothing was yanked.
    func press(_ key: VimKey, _ buffer: inout VimBuffer, clipboard: () -> String? = { nil }) -> VimOutcome {
        s = buffer.text as NSString
        if mode == .insert {
            typing(buffer)
            guard key == .escape else { return .pass }
            if let from = typingFrom, from.text != buffer.text { remember(from) }
            typingFrom = nil
            mode = .normal
            let at = buffer.selection.location
            cursor = at > lineStart(at) ? before(at) : at        // back onto the last letter typed, as in Vim
            column = nil
            return done(&buffer)
        }
        adopt(buffer.selection)
        switch key {
        case .escape:
            if !pending.isEmpty {
                clearPending()
            } else if mode != .normal {
                mode = .normal
            } else {
                return .leave
            }
        case .enter:
            clearPending()
            return .send
        case .ctrl(let c):
            let times = count ?? 1
            clearPending()
            if c == "r" { for _ in 0..<times { redo() } }
        case .char(let c):
            if let outcome = type(c, clipboard: clipboard) { return outcome == .handled ? done(&buffer) : outcome }
        }
        return done(&buffer)
    }

    // MARK: - the box

    /// The text as it is now, and a selection that shows the mode: the cursor's letter in normal mode (which
    /// VimCursor draws as a block), the selected letters or lines in visual, a caret in insert.
    private func done(_ buffer: inout VimBuffer) -> VimOutcome {
        buffer.text = s as String
        if mode != .insert { clamp() }
        cursor = min(max(cursor, 0), n)
        switch mode {
        case .insert: buffer.selection = NSRange(location: cursor, length: 0)
        case .normal: buffer.selection = block(cursor)
        case .visual, .visualLine:
            let r = visualRange()
            buffer.selection = NSRange(location: r.lowerBound, length: r.count)
        }
        placed = buffer.selection
        return .handled
    }

    /// A selection the box has that we didn't give it (a click, a drag, a send that emptied it).
    private func adopt(_ selection: NSRange) {
        let at = min(selection.location, n)
        guard selection != placed else {
            cursor = min(cursor, n)
            anchor = min(anchor, n)
            return
        }
        clearPending()
        column = nil
        if selection.length > 0, selection != block(at) {
            mode = .visual
            anchor = at
            cursor = before(min(selection.location + selection.length, n))
        } else {
            mode = .normal
            cursor = at
        }
    }

    private func block(_ at: Int) -> NSRange {
        guard at < n, char(at) != "\n" else { return NSRange(location: at, length: 0) }
        return s.rangeOfComposedCharacterSequence(at: at)
    }

    // MARK: - keys

    /// One typed key in normal or visual mode; nil when it only moved the cursor or changed the text.
    private func type(_ c: Character, clipboard: () -> String?) -> VimOutcome? {
        let visual = mode == .visual || mode == .visualLine
        if let p = prefix {
            prefix = nil
            switch p {
            case "g":
                if c == "g" { return go(Motion(to: firstNonBlank(lineStart(lineNumber(count ?? 1))), kind: .lines)) }
                if c == "e" { return go(repeated { self.endOfWord(back: $0) }.map { Motion(to: $0, kind: .inclusive) }) }
            case "r":
                replace(with: c)
            case "f", "t", "F", "T":
                return go(find(c, p))
            case "i", "a":
                if let r = object(c, around: p == "a") {
                    if visual {
                        anchor = r.lowerBound
                        cursor = before(r.upperBound)
                        mode = .visual
                    } else if let o = op {
                        operate(o, r, lines: false)
                    }
                }
            default: break
            }
            clearPending()
            return nil
        }
        if c.isNumber, let d = c.wholeNumberValue, d > 0 || (op == nil ? count : opCount) != nil {
            if op == nil { count = (count ?? 0) * 10 + d } else { opCount = (opCount ?? 0) * 10 + d }
            pending.append(c)
            return .handled
        }
        if let o = op {                                 // dd, cc, yy; d and a motion; di( and the like
            if c == o {
                let last = lineStart(lineNumber(lineIndex(cursor) + total))
                operate(o, lineStart(cursor)..<lineEnd(last), lines: true)
                clearPending()
                return nil
            }
            if c == "i" || c == "a" {
                prefix = c
                pending.append(c)
                return .handled
            }
        }
        if visual, c == "i" || c == "a" {
            prefix = c
            pending.append(c)
            return .handled
        }
        if op == nil, !visual, "dcy".contains(c) {
            op = c
            pending.append(c)
            return .handled
        }
        if "gfFtTr".contains(c), c != "r" || (op == nil && !visual) {
            prefix = c
            pending.append(c)
            return .handled
        }
        if let m = motion(c) { return go(m) }
        if op != nil {                                  // d and a key that isn't a motion: nothing
            clearPending()
            return nil
        }
        if visual { visualKey(c, clipboard: clipboard) } else { normalKey(c, clipboard: clipboard) }
        clearPending()
        return nil
    }

    /// A motion: moves the cursor, or is what a waiting operator works on.
    private func go(_ m: Motion?) -> VimOutcome? {
        defer { clearPending() }
        guard let m else { return nil }
        if let o = op {
            operate(o, m)
            return nil
        }
        if !m.keepsColumn { column = nil }
        cursor = m.to
        clamp()
        return nil
    }

    private func normalKey(_ c: Character, clipboard: () -> String?) {
        let times = count ?? 1
        switch c {
        case "i": insert(at: cursor)
        case "a": insert(at: lineEnd(cursor) > cursor ? after(cursor) : cursor)
        case "I": insert(at: indentEnd(lineStart(cursor)))
        case "A": insert(at: lineEnd(cursor))
        case "o", "O":
            let from = snapshot()
            let at = c == "o" ? lineEnd(cursor) : lineStart(cursor)
            edit(NSRange(location: at, length: 0), "\n", remember: false)
            insert(at: c == "o" ? at + 1 : at, from: from)
        case "x": operate("d", cursor..<min(lineEnd(cursor), forward(cursor, times)))
        case "X": operate("d", max(lineStart(cursor), backward(cursor, times))..<cursor)
        case "s": operate("c", cursor..<min(lineEnd(cursor), forward(cursor, times)))
        case "S": operate("c", lineStart(cursor)..<lineEnd(lineStart(lineNumber(lineIndex(cursor) + times))), lines: true)
        case "D", "C":
            let end = lineEnd(lineStart(lineNumber(lineIndex(cursor) + times)))
            operate(c == "D" ? "d" : "c", cursor..<end)
        case "Y":
            operate("y", lineStart(cursor)..<lineEnd(lineStart(lineNumber(lineIndex(cursor) + times))), lines: true)
        case "p", "P": put(after: c == "p", times: times, clipboard: clipboard)
        case "u": for _ in 0..<times { undo() }
        case "J": join(times)
        case "~": toggleCase(times)
        case "v", "V":
            mode = c == "v" ? .visual : .visualLine
            anchor = cursor
        default: break
        }
    }

    private func visualKey(_ c: Character, clipboard: () -> String?) {
        let lines = mode == .visualLine
        let a = min(anchor, cursor), b = max(anchor, cursor)
        let r = lines ? lineStart(a)..<lineEnd(b) : visualRange()
        switch c {
        case "d", "x", "X", "D":
            mode = .normal
            operate("d", r, lines: lines)
        case "y", "Y":
            mode = .normal
            operate("y", r, lines: lines)
        case "c", "s", "S", "C":
            mode = .normal
            operate("c", r, lines: lines)
        case "p", "P":
            mode = .normal
            let kept = register
            operate("d", r, lines: lines)
            register = kept
            put(after: false, times: 1, clipboard: clipboard, merged: true)
        case "o":
            swap(&anchor, &cursor)
        case "v":
            mode = mode == .visual ? .normal : .visual
        case "V":
            mode = mode == .visualLine ? .normal : .visualLine
        case "~":
            mode = .normal
            edit(NSRange(r), flipCase(s.substring(with: NSRange(r))))
            cursor = r.lowerBound
        default: break
        }
    }

    // MARK: - motions

    private struct Motion {
        enum Kind { case exclusive, inclusive, lines }
        var to: Int
        var kind: Kind
        var keepsColumn = false
    }

    /// The count a command was given: 2d3w is 6.
    private var total: Int { (count ?? 1) * (opCount ?? 1) }

    private func motion(_ c: Character) -> Motion? {
        let forOp = op != nil
        switch c {
        case "h":
            return Motion(to: max(lineStart(cursor), backward(cursor, total)), kind: .exclusive)
        case "l", " ":
            let end = forOp ? lineEnd(cursor) : lastLetter(cursor)
            return Motion(to: min(end, forward(cursor, total)), kind: .exclusive)
        case "j", "k":
            let line = lineIndex(cursor) + (c == "j" ? total : -total)
            guard line >= 0, line < lineCount else { return forOp ? nil : Motion(to: cursor, kind: .lines, keepsColumn: true) }
            let want = column ?? cursor - lineStart(cursor)
            column = want
            let start = lineStart(lineNumber(line + 1))
            var to = min(start + want, forOp ? lineEnd(start) : lastLetter(start))
            if to < n { to = s.rangeOfComposedCharacterSequence(at: to).location }
            return Motion(to: to, kind: .lines, keepsColumn: true)
        case "0": return Motion(to: lineStart(cursor), kind: .exclusive)
        case "^": return Motion(to: firstNonBlank(lineStart(cursor)), kind: .exclusive)
        case "$":
            return Motion(to: lastLetter(lineStart(lineNumber(lineIndex(cursor) + total))), kind: .inclusive)
        case "G":
            return Motion(to: firstNonBlank(lineStart(lineNumber(count ?? lineCount))), kind: .lines)
        case "w", "W":
            guard var to = repeated({ self.nextWord(from: $0, big: c == "W") }) else { return nil }
            if forOp {
                // dw on a line's last word stops at the line's end, not the next line's first word
                let lineAt = lineStart(to)
                if lineAt > cursor, s.substring(with: NSRange(location: lineAt, length: to - lineAt)).allSatisfy(\.isWhitespace),
                   lineAt - 1 > cursor {
                    to = lineAt - 1
                }
                if op == "c", !isBlank(cursor) {     // cw is ce: the word, not the space after it
                    var end = endOfWord(from: cursor, big: c == "W", here: true)
                    for _ in 1..<max(total, 1) { end = endOfWord(from: end, big: c == "W") }
                    return Motion(to: end, kind: .inclusive)
                }
            }
            return Motion(to: to, kind: .exclusive)
        case "b", "B":
            return repeated { self.wordStart(before: $0, big: c == "B") }.map { Motion(to: $0, kind: .exclusive) }
        case "e", "E":
            return repeated { self.endOfWord(from: $0, big: c == "E") }.map { Motion(to: $0, kind: .inclusive) }
        default: return nil
        }
    }

    /// A word motion `total` times over (where it stopped, if it ran out of words); nil in an empty box.
    private func repeated(_ step: (Int) -> Int) -> Int? {
        var at = cursor
        for _ in 0..<total {
            let next = step(at)
            if next == at { break }
            at = next
        }
        return at == cursor ? (n == 0 ? nil : at) : at
    }

    /// 0: blank (a newline too), 1: punctuation, 2: a word's letters (and _); WORDs are anything not blank.
    private func kind(_ i: Int, big: Bool = false) -> Int {
        guard i < n else { return 0 }
        let u = s.character(at: i)
        if let scalar = Unicode.Scalar(u) {
            if scalar.properties.isWhitespace { return 0 }
            if big { return 2 }
            return scalar.properties.isAlphabetic || scalar.properties.numericType != nil || u == 95 ? 2 : 1
        }
        return 2                                            // half of an emoji or other astral letter
    }

    private func isBlank(_ i: Int) -> Bool { kind(i) == 0 }
    /// a line with nothing on it, which Vim's word motions stop at
    private func isEmptyLine(_ i: Int) -> Bool { i < n && char(i) == "\n" && (i == 0 || char(i - 1) == "\n") }

    private func nextWord(from p: Int, big: Bool) -> Int {
        var i = p
        let k = kind(i, big: big)
        if k != 0 { while i < n, kind(i, big: big) == k { i = after(i) } }
        while i < n, kind(i, big: big) == 0 {
            if i != p, isEmptyLine(i) { return i }
            i = after(i)
        }
        return i
    }

    private func wordStart(before p: Int, big: Bool) -> Int {
        guard p > 0 else { return 0 }
        var i = before(p)
        while i > 0, kind(i, big: big) == 0, !isEmptyLine(i) { i = before(i) }
        let k = kind(i, big: big)
        if k != 0 { while i > 0, kind(before(i), big: big) == k { i = before(i) } }
        return i
    }

    /// e: the next end of a word (`here`: this word's end, if the cursor's in one, for cw)
    private func endOfWord(from p: Int, big: Bool, here: Bool = false) -> Int {
        guard n > 0 else { return 0 }
        var i = p
        if here, kind(i, big: big) != 0 {
            let k = kind(i, big: big)
            while after(i) < n, kind(after(i), big: big) == k { i = after(i) }
            return i
        }
        i = after(i)
        while i < n, kind(i, big: big) == 0 { i = after(i) }
        guard i < n else { return before(n) }
        let k = kind(i, big: big)
        while after(i) < n, kind(after(i), big: big) == k { i = after(i) }
        return i
    }

    /// ge: the end of the word before
    private func endOfWord(back p: Int) -> Int {
        guard p > 0 else { return 0 }
        var i = p
        let k = kind(i)
        if k != 0 { while i > 0, kind(before(i)) == k { i = before(i) } }
        guard i > 0 else { return 0 }
        i = before(i)
        while i > 0, kind(i) == 0, !isEmptyLine(i) { i = before(i) }
        return i
    }

    /// f, t, F, T and a letter, on the cursor's line
    private func find(_ c: Character, _ how: Character) -> Motion? {
        let target = String(c) as NSString
        var at = cursor
        for _ in 0..<total {
            var i = at
            var found: Int?
            if how == "f" || how == "t" {
                i = after(i)
                while i < lineEnd(cursor) {
                    if s.substring(with: s.rangeOfComposedCharacterSequence(at: i)) == target as String { found = i; break }
                    i = after(i)
                }
            } else {
                while i > lineStart(cursor) {
                    i = before(i)
                    if s.substring(with: s.rangeOfComposedCharacterSequence(at: i)) == target as String { found = i; break }
                }
            }
            guard let f = found else { return nil }
            at = f
        }
        switch how {
        case "f": return Motion(to: at, kind: .inclusive)
        case "t": return Motion(to: before(at), kind: .inclusive)
        case "F": return Motion(to: at, kind: .exclusive)
        default: return Motion(to: after(at), kind: .exclusive)
        }
    }

    /// iw aw iW aW, i" a" i' a' i` a`, i( a( ib, i[ a[, i{ a{ iB, i< a<
    private func object(_ c: Character, around: Bool) -> Range<Int>? {
        switch c {
        case "w", "W":
            let start = lineStart(cursor), end = lineEnd(cursor)
            guard cursor < end else { return nil }
            let big = c == "W", k = kind(cursor, big: big)
            var a = cursor, b = after(cursor)
            while a > start, kind(before(a), big: big) == k { a = before(a) }
            while b < end, kind(b, big: big) == k { b = after(b) }
            guard around else { return a..<b }
            if k == 0 {                                 // aw on blanks: them and the word after
                let next = kind(b, big: big)
                while b < end, kind(b, big: big) == next { b = after(b) }
                return a..<b
            }
            var e = b                                   // the word and the blanks after it, else before it
            while e < end, isBlank(e) { e = after(e) }
            if e > b { return a..<e }
            while a > start, isBlank(before(a)) { a = before(a) }
            return a..<b
        case "\"", "'", "`":
            let q = c.utf16.first!
            let start = lineStart(cursor), end = lineEnd(cursor)
            let quotes = (start..<end).filter { s.character(at: $0) == q && ($0 == start || s.character(at: $0 - 1) != 92) }
            let pairs = stride(from: 0, to: quotes.count - 1, by: 2).map { (quotes[$0], quotes[$0 + 1]) }
            guard let (a, b) = pairs.first(where: { $0.0 <= cursor && cursor <= $0.1 }) ?? pairs.first(where: { $0.0 > cursor })
            else { return nil }
            guard around else { return (a + 1)..<b }
            var x = a, y = b + 1                        // a": the blanks after it too, else those before it
            while y < end, isBlank(y) { y += 1 }
            if y == b + 1 { while x > start, isBlank(x - 1) { x -= 1 } }
            return x..<y
        case "(", ")", "b", "[", "]", "{", "}", "B", "<", ">":
            let pairs: [Character: (UInt16, UInt16)] = ["(": (40, 41), ")": (40, 41), "b": (40, 41), "[": (91, 93), "]": (91, 93),
                                                       "{": (123, 125), "}": (123, 125), "B": (123, 125), "<": (60, 62), ">": (60, 62)]
            let (open, close) = pairs[c]!
            guard n > 0 else { return nil }
            // back to the open one around the cursor (on a close one: its own open one)
            var depth = 0, a: Int?
            var i = min(cursor, n - 1)
            if s.character(at: i) == close { i -= 1 }
            while i >= 0 {
                let u = s.character(at: i)
                if u == open {
                    if depth == 0 { a = i; break }
                    depth -= 1
                } else if u == close {
                    depth += 1
                }
                i -= 1
            }
            guard let a else { return nil }
            depth = 0
            var j = a + 1
            while j < n {
                let u = s.character(at: j)
                if u == open { depth += 1 }
                if u == close {
                    if depth == 0 { return around ? a..<(j + 1) : (a + 1)..<j }
                    depth -= 1
                }
                j += 1
            }
            return nil
        default:
            return nil
        }
    }

    // MARK: - changes

    /// d, c or y over a motion from the cursor.
    private func operate(_ o: Character, _ m: Motion) {
        let a = min(cursor, m.to), b = max(cursor, m.to)
        switch m.kind {
        case .exclusive: operate(o, a..<b)
        case .inclusive: operate(o, a..<(b < n && char(b) != "\n" ? after(b) : b))
        case .lines:
            operate(o, lineStart(a)..<lineEnd(b), lines: true)
            if o == "y", m.to < cursor { cursor = lineStart(m.to) + min(cursor - lineStart(cursor), lineEnd(m.to) - lineStart(m.to)) }
        }
    }

    /// d, c or y over a range; `lines`: whole lines, from the first's start to the last's end (its newline
    /// not in the range).
    private func operate(_ o: Character, _ r: Range<Int>, lines: Bool = false) {
        if !lines, r.isEmpty, o != "c" { return }
        let taken = s.substring(with: NSRange(r))
        if lines || !taken.isEmpty { register = Register(text: taken, lines: lines) }
        switch o {
        case "y":
            cursor = lines ? cursor : r.lowerBound
        case "d":
            if lines {
                // a line goes with its newline: the one after it, or before it for the last line
                var cut = NSRange(location: r.lowerBound, length: r.count)
                if r.upperBound < n { cut.length += 1 } else if r.lowerBound > 0 { cut.location -= 1; cut.length += 1 }
                edit(cut, "")
                cursor = firstNonBlank(lineStart(min(cut.location, n)))
            } else {
                edit(NSRange(r), "")
                cursor = r.lowerBound
            }
        default:                                        // c: the text goes (cc: the lines' text), and typing starts there
            let from = snapshot()
            edit(NSRange(r), "", remember: false)
            insert(at: r.lowerBound, from: from)
        }
    }

    /// p and P: the register (or the clipboard when nothing was yanked) after or before the cursor.
    private func put(after: Bool, times: Int, clipboard: () -> String?, merged: Bool = false) {
        var r = register
        if r == nil, var text = clipboard(), !text.isEmpty {
            let lines = text.hasSuffix("\n")
            if lines { text.removeLast() }
            r = Register(text: text, lines: lines)
        }
        guard let r else { return }
        let from = snapshot()
        let text = Array(repeating: r.text, count: max(times, 1)).joined(separator: r.lines ? "\n" : "")
        if r.lines {
            if after {
                let at = lineEnd(cursor)
                edit(NSRange(location: at, length: 0), "\n" + text, remember: false)
                cursor = firstNonBlank(at + 1)
            } else {
                let at = lineStart(cursor)
                edit(NSRange(location: at, length: 0), text + "\n", remember: false)
                cursor = firstNonBlank(at)
            }
        } else {
            let at = after && lineEnd(cursor) > cursor ? self.after(cursor) : cursor
            edit(NSRange(location: at, length: 0), text, remember: false)
            cursor = max(at, before(at + (text as NSString).length))
        }
        if !merged { remember(from) }
    }

    private func replace(with c: Character) {
        let times = count ?? 1
        var end = cursor
        for _ in 0..<times {
            guard end < lineEnd(cursor) else { return }        // not enough letters on the line: nothing, as in Vim
            end = after(end)
        }
        edit(NSRange(location: cursor, length: end - cursor), String(repeating: String(c), count: times))
        cursor = before(cursor + times * (String(c) as NSString).length)
    }

    private func join(_ times: Int) {
        let from = snapshot()
        var changed = false
        for _ in 0..<max(times - 1, 1) {
            let end = lineEnd(cursor)
            guard end < n else { break }
            var next = end + 1
            while next < n, char(next) == " " || char(next) == "\t" { next += 1 }
            let space = next < n && char(next) != "\n" && end > lineStart(cursor) && char(end - 1) != " " ? " " : ""
            edit(NSRange(location: end, length: next - end), space, remember: false)
            cursor = end
            changed = true
        }
        if changed { remember(from) }
    }

    private func toggleCase(_ times: Int) {
        let end = min(lineEnd(cursor), forward(cursor, times))
        guard end > cursor else { return }
        let t = s.substring(with: NSRange(location: cursor, length: end - cursor))
        edit(NSRange(location: cursor, length: end - cursor), flipCase(t))
        cursor = end
    }

    private func flipCase(_ t: String) -> String {
        String(t.map { ch in ch.isUppercase ? Character(ch.lowercased()) : Character(ch.uppercased()) })
    }

    private func insert(at i: Int, from: Snapshot? = nil) {
        typingFrom = from ?? snapshot()
        mode = .insert
        cursor = i
        column = nil
    }

    private func edit(_ r: NSRange, _ with: String, remember keep: Bool = true) {
        if keep { remember(snapshot()) }
        let m = NSMutableString(string: s)
        m.replaceCharacters(in: r, with: with)
        s = m
    }

    // MARK: - undo

    private func snapshot() -> Snapshot { Snapshot(text: s as String, cursor: cursor) }

    private func remember(_ before: Snapshot) {
        undos.append(before)
        if undos.count > 200 { undos.removeFirst() }
        redos = []
    }

    private func undo() {
        guard let last = undos.popLast() else { return }
        redos.append(snapshot())
        s = last.text as NSString
        cursor = last.cursor
    }

    private func redo() {
        guard let next = redos.popLast() else { return }
        undos.append(snapshot())
        s = next.text as NSString
        cursor = next.cursor
    }

    // MARK: - the text

    private func clearPending() {
        count = nil
        opCount = nil
        op = nil
        prefix = nil
        pending = ""
    }

    private func char(_ i: Int) -> Character {
        Character(s.substring(with: s.rangeOfComposedCharacterSequence(at: i)))
    }

    private func after(_ i: Int) -> Int { i >= n ? n : NSMaxRange(s.rangeOfComposedCharacterSequence(at: i)) }
    private func before(_ i: Int) -> Int { i <= 0 ? 0 : s.rangeOfComposedCharacterSequence(at: i - 1).location }
    private func forward(_ i: Int, _ times: Int) -> Int { (0..<times).reduce(i) { at, _ in after(at) } }
    private func backward(_ i: Int, _ times: Int) -> Int { (0..<times).reduce(i) { at, _ in before(at) } }

    private func lineStart(_ i: Int) -> Int {
        var j = min(i, n)
        while j > 0, s.character(at: j - 1) != 10 { j -= 1 }
        return j
    }

    /// where the line ends: its newline, or the end of the text
    private func lineEnd(_ i: Int) -> Int {
        var j = min(i, n)
        while j < n, s.character(at: j) != 10 { j += 1 }
        return j
    }

    /// the line's last letter, where normal mode's cursor stops (its start, if it's empty)
    private func lastLetter(_ i: Int) -> Int {
        let start = lineStart(i), end = lineEnd(i)
        return end > start ? before(end) : start
    }

    /// past the blanks a line starts with
    private func indentEnd(_ start: Int) -> Int {
        var j = start
        while j < n, s.character(at: j) == 32 || s.character(at: j) == 9 { j += 1 }
        return j
    }

    /// the line's first letter that isn't blank (its last, if they all are)
    private func firstNonBlank(_ start: Int) -> Int {
        let j = indentEnd(start)
        return j < lineEnd(start) ? j : lastLetter(start)
    }

    private var lineCount: Int { (s as String).reduce(1) { $1 == "\n" ? $0 + 1 : $0 } }

    /// 0-based line of an offset
    private func lineIndex(_ i: Int) -> Int {
        var line = 0
        for j in 0..<min(i, n) where s.character(at: j) == 10 { line += 1 }
        return line
    }

    /// the offset of a 1-based line (past the last: the last)
    private func lineNumber(_ line: Int) -> Int {
        var left = min(max(line, 1), lineCount) - 1, j = 0
        while left > 0, j < n {
            if s.character(at: j) == 10 { left -= 1 }
            j += 1
        }
        return j
    }

    private func clamp() {
        cursor = min(max(cursor, 0), n)
        if cursor == n || char(cursor) == "\n" { cursor = lastLetter(cursor) }
    }

    private func visualRange() -> Range<Int> {
        let a = min(anchor, cursor), b = max(anchor, cursor)
        if mode == .visualLine {
            let end = lineEnd(b)
            return lineStart(a)..<(end < n ? end + 1 : end)
        }
        return a..<min(after(b), n)
    }
}

// MARK: - the reply box

extension VimKey {
    /// A key press as the vim keys take it in normal and visual mode; nil for those they leave to the box
    /// (⌘ keys, Tab, ↑ in an empty box: Slack's edit-your-last).
    init?(_ press: KeyPress, empty: Bool) {
        if press.modifiers.contains(.command) { return nil }
        switch press.key {
        case .escape: self = .escape
        case .return: self = .enter
        case .tab, KeyEquivalent("\u{19}"): return nil
        case .upArrow: if empty { return nil } else { self = .char("k") }
        case .downArrow: self = .char("j")
        case .leftArrow, .delete: self = .char("h")
        case .rightArrow: self = .char("l")
        case .deleteForward: self = .char("x")
        case .home: self = .char("0")
        case .end: self = .char("$")
        default:
            if press.modifiers.contains(.control) {
                guard press.key.character == "r" else { return nil }
                self = .ctrl("r")
                return
            }
            guard press.characters.count == 1, let c = press.characters.first else { return nil }
            self = .char(c)
        }
    }
}

/// The vim keys on a reply box (`app.compose.vim`): each key goes to them first (the outermost of the box's
/// `onKeyPress`, which SwiftUI asks first) and what they make of the text and selection goes into the field
/// editor, so the TextField's binding, its undo and its draft follow.
private struct VimField: ViewModifier {
    let on: Bool
    let vim: VimKeys
    /// the box's own Esc while typing, done first: true when it took it (the @ list closed)
    let escape: () -> Bool
    let send: () -> Void
    @State private var home = Home()

    /// the box's window, whose field editor is the box's while it has the keys, and normal mode's block in it
    final class Home {
        weak var window: NSWindow?
        let cursor = VimCursor()
    }

    func body(content: Content) -> some View {
        content.background(WindowProbe { home.window = $0 }).onKeyPress(phases: [.down, .repeat]) { press in
            guard on, let editor = home.window?.firstResponder as? NSTextView, editor.isFieldEditor else { return .ignored }
            defer { home.cursor.show(vim.mode == .normal, in: editor) }
            var buffer = VimBuffer(editor.string, editor.selectedRange())
            if vim.mode == .insert {
                guard press.key == .escape else {
                    vim.typing(buffer)
                    return .ignored
                }
                if escape() { return .handled }
            }
            if press.modifiers.contains(.command), vim.mode == .normal, buffer.selection.length > 0 {
                // ⌘V and the like as in a box with a caret, not over the cursor's letter
                editor.setSelectedRange(NSRange(location: buffer.selection.location, length: 0))
            }
            guard let key = VimKey(press, empty: buffer.text.isEmpty) else { return .ignored }
            if key == .enter, press.modifiers.contains(.shift) || press.modifiers.contains(.option) { return .handled }
            switch vim.press(key, &buffer, clipboard: { NSPasteboard.general.string(forType: .string) }) {
            case .pass, .leave:
                return .ignored
            case .send:
                send()
                vim.reset()
                return .handled
            case .handled:
                Self.put(buffer, into: editor)
                return .handled
            }
        }
        // a line again for typing and visual mode, vim keys off, or the box gone (the box losing the keys: VimCursor)
        .onChange(of: vim.mode) { _, mode in if mode != .normal { home.cursor.hide() } }
        .onChange(of: on) { _, on in if !on { home.cursor.hide() } }
        .onDisappear { home.cursor.hide() }
    }

    /// The text and selection into the field editor: only what changed, as typing would, so the field
    /// tells its binding and the change can be undone with ⌘Z too.
    @MainActor static func put(_ b: VimBuffer, into editor: NSTextView) {
        let old = editor.string as NSString, new = b.text as NSString
        if !old.isEqual(to: b.text) {
            let shorter = min(old.length, new.length)
            var head = 0
            while head < shorter, old.character(at: head) == new.character(at: head) { head += 1 }
            var tail = 0
            while tail < shorter - head, old.character(at: old.length - 1 - tail) == new.character(at: new.length - 1 - tail) { tail += 1 }
            let range = NSRange(location: head, length: old.length - head - tail)
            let with = new.substring(with: NSRange(location: head, length: new.length - head - tail))
            if editor.shouldChangeText(in: range, replacementString: with) {
                editor.replaceCharacters(in: range, with: with)
                editor.didChangeText()
            }
        }
        let length = (editor.string as NSString).length
        let at = min(b.selection.location, length)
        editor.setSelectedRange(NSRange(location: at, length: min(b.selection.length, length - at)))
    }
}

/// Normal mode's cursor in the box: a block on its letter, the letter over it in the box's colour, as Vim draws it
/// (James, thread 649 [14590]: the letter's selection tint didn't read as a cursor). Only the look changes: the
/// selection is still the letter (`done`), so the text, the draft and ⌘Z never see it. The window has one field
/// editor, the box's only while the box has the keys, so what the block takes from it (the selection's tint and the
/// caret) goes back with insert or visual mode, vim keys off, and the box losing the keys.
final class VimCursor {
    private weak var editor: NSTextView?
    private var block: VimBlock?
    /// the editor's own selection look and caret colour, while the block stands in for them
    private var kept: (selected: [NSAttributedString.Key: Any], caret: NSColor)?
    private var watching: [NSObjectProtocol] = []

    /// The block in `editor` while `on` (normal mode in the box); off, the editor as it was.
    @MainActor func show(_ on: Bool, in editor: NSTextView) {
        if !on || editor !== self.editor { hide() }
        guard on else { return }
        if self.editor == nil {
            self.editor = editor
            let center = NotificationCenter.default
            watching = [NSTextView.didChangeSelectionNotification, NSText.didChangeNotification, NSView.frameDidChangeNotification].map {
                center.addObserver(forName: $0, object: editor, queue: .main) { [weak self] _ in MainActor.assumeIsolated { self?.place() } }
            }
            watching.append(center.addObserver(forName: NSText.didEndEditingNotification, object: editor, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.hide() }
            })
        }
        place()
    }

    @MainActor func hide() {
        for watch in watching { NotificationCenter.default.removeObserver(watch) }
        watching = []
        block?.removeFromSuperview()
        look(own: true)
        editor = nil
    }

    /// The editor's own look back, or its selection's tint and its caret hidden under the block.
    @MainActor private func look(own: Bool) {
        guard let editor else { return }
        if own {
            guard let kept else { return }
            editor.selectedTextAttributes = kept.selected
            editor.insertionPointColor = kept.caret
            self.kept = nil
        } else if kept == nil {
            kept = (editor.selectedTextAttributes, editor.insertionPointColor)
            editor.selectedTextAttributes = [.backgroundColor: NSColor.clear]
            editor.insertionPointColor = .clear
        }
    }

    /// The block where the cursor is: on the selected letter (normal mode's selection), on the letter after a click's
    /// caret, or on the line's last letter for a caret past it (where the next key puts the cursor); one letter wide on
    /// an empty line. A wider selection (a drag, visual mode at the next key) shows as it always has.
    @MainActor private func place() {
        guard let editor else { return }
        let s = editor.string as NSString, n = s.length, selected = editor.selectedRange(), at = min(selected.location, n)
        func letter(_ i: Int) -> NSRange? { i >= 0 && i < n && s.character(at: i) != 10 ? s.rangeOfComposedCharacterSequence(at: i) : nil }
        let on = letter(at) ?? (selected.length == 0 ? letter(at - 1) : nil)
        guard selected.length == 0 || selected == on else {
            block?.removeFromSuperview()
            look(own: true)
            return
        }
        guard var rect = Self.frame(of: on ?? NSRange(location: at, length: 0), in: editor) else { return }
        look(own: false)
        if on == nil { rect.size.width = ("0" as NSString).size(withAttributes: [.font: editor.font ?? .systemFont(ofSize: 13)]).width }
        let block = self.block ?? VimBlock()
        self.block = block
        block.frame = rect
        block.letter = on.flatMap { editor.textStorage?.attributedSubstring(from: $0) }
        if editor.subviews.last !== block { editor.addSubview(block, positioned: .above, relativeTo: nil) }
        block.needsDisplay = true
    }

    /// Where a range is drawn in the editor (a caret's 0 wide), its whole line even when the box has scrolled part of
    /// it out of sight: firstRect gives only the part in sight, and the letter would be drawn off its line.
    @MainActor private static func frame(of r: NSRange, in editor: NSTextView) -> NSRect? {
        guard let layout = editor.textLayoutManager, let content = layout.textContentManager else {   // TextKit 1
            guard let window = editor.window else { return nil }
            return editor.convert(window.convertFromScreen(editor.firstRect(forCharacterRange: r, actualRange: nil)), from: nil)
        }
        guard let start = content.location(content.documentRange.location, offsetBy: r.location),
              let end = content.location(start, offsetBy: r.length), let range = NSTextRange(location: start, end: end) else { return nil }
        layout.ensureLayout(for: range)
        var found: NSRect?
        layout.enumerateTextSegments(in: range, type: .standard, options: .rangeNotRequired) { _, frame, _, _ in
            found = frame
            return false
        }
        return found?.offsetBy(dx: editor.textContainerOrigin.x, dy: editor.textContainerOrigin.y)
    }
}

/// The block itself: the text's colour, and the letter it's on drawn over it in the text's background colour (both
/// as the appearance has them when it's drawn: the themes keep the system's text colours).
private final class VimBlock: NSView {
    var letter: NSAttributedString?

    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.zPosition = 1                        // over the text, whatever order the editor adds its own layers in
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) { nil }

    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }      // a click goes to the text under it
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.textColor.setFill()
        bounds.fill()
        guard let letter else { return }
        let shown = NSMutableAttributedString(attributedString: letter)
        shown.addAttribute(.foregroundColor, value: NSColor.textBackgroundColor, range: NSRange(location: 0, length: shown.length))
        shown.draw(at: .zero)
    }
}

/// The mode's label in the box: NORMAL, INSERT, VISUAL, and what's typed of a command not done yet.
struct VimModeLabel: View {
    let vim: VimKeys

    var body: some View {
        HStack(spacing: 4) {
            if !vim.pending.isEmpty { Text(vim.pending).foregroundStyle(.secondary) }
            Text(vim.mode.rawValue)
                .foregroundStyle(vim.mode == .insert ? Color.secondary : Color.accentColor)
        }
        .font(.system(size: 9.5, weight: .semibold, design: .monospaced))
        .padding(.bottom, 8)
        .accessibilityLabel("Vim mode: \(vim.mode.rawValue.lowercased())")
        .accessibilityIdentifier("vim-mode")
    }
}

extension View {
    /// Vim keys in a reply box while `on`; off, the box is as it always was. Put it after the box's other
    /// `onKeyPress`es, so it has the keys first.
    func vimKeys(_ on: Bool, _ vim: VimKeys, escape: @escaping () -> Bool = { false }, send: @escaping () -> Void) -> some View {
        modifier(VimField(on: on, vim: vim, escape: escape, send: send))
    }
}
