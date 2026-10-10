import XCTest
@testable import Message_Board

/// Vim keys in the reply box (James, thread 649 [6925]): motions, operators, counts, visual mode, the
/// register and the clipboard, undo, and what Return and Esc do, on the model of the box's text and
/// selection, with no window. Texts are written with the cursor as "|" before its letter, and visual
/// mode's selection in [ ].
final class VimKeysTests: XCTestCase {
    // MARK: modes

    func testEscGoesToNormalOnTheLastLetterTypedAndShowsABlock() {
        let vim = VimKeys()
        var b = VimBuffer("")
        XCTAssertEqual(vim.mode, .insert, "typing, as the box always was")
        XCTAssertEqual(type("hello", vim, &b), .pass)
        XCTAssertEqual(b.text, "hello")
        XCTAssertEqual(type("<Esc>", vim, &b), .handled)
        XCTAssertEqual(vim.mode, .normal)
        XCTAssertEqual(shown(vim, b), "hell|o")
        XCTAssertEqual(b.selection.length, 1, "the cursor's letter selected: a block cursor")
    }

    func testReturnSendsEscLeavesAndEscFirstDropsWhatsPending() {
        var (vim, b) = normal("one |two")
        XCTAssertEqual(type("<CR>", vim, &b), .send, "Return in normal mode sends, as it does while typing")
        XCTAssertEqual(type("2d", vim, &b), .handled)
        XCTAssertEqual(vim.pending, "2d")
        XCTAssertEqual(type("<Esc>", vim, &b), .handled, "Esc drops 2d first")
        XCTAssertEqual(vim.pending, "")
        XCTAssertEqual(type("v<Esc>", vim, &b), .handled, "and leaves visual mode")
        XCTAssertEqual(vim.mode, .normal)
        XCTAssertEqual(type("<Esc>", vim, &b), .leave, "then Esc leaves the box, as it did before")
        XCTAssertEqual(shown(vim, b), "one |two", "nothing changed on the way")

        let typing = VimKeys()
        var t = VimBuffer("hi")
        XCTAssertEqual(typing.press(.enter, &t), .pass, "Return while typing is the box's own: it sends")
    }

    func testSentOrFocusedAgainStartsTyping() {
        var (vim, b) = normal("a |b")
        type("x", vim, &b)
        vim.reset()
        XCTAssertEqual(vim.mode, .insert)
        b = VimBuffer("")
        XCTAssertEqual(type("<Esc>u", vim, &b), .handled)
        XCTAssertEqual(b.text, "", "nothing from before to undo")
    }

    func testAClickMovesTheCursorAndADragSelects() {
        var (vim, b) = normal("one two |three")
        b.selection = NSRange(location: 1, length: 0)                  // a click
        type("x", vim, &b)
        XCTAssertEqual(shown(vim, b), "o|e two three")
        b.selection = NSRange(location: 3, length: 4)                  // a drag: visual, as in Vim
        type("d", vim, &b)
        XCTAssertEqual(shown(vim, b), "oe |three")
    }

    // MARK: motions

    func testHJKLKeepToTheLinesAndJKKeepTheColumn() {
        var (vim, b) = normal("abcdef|g\nab\nabcdefgh")
        type("j", vim, &b)
        XCTAssertEqual(shown(vim, b), "abcdefg\na|b\nabcdefgh", "on the shorter line's last letter")
        type("j", vim, &b)
        XCTAssertEqual(shown(vim, b), "abcdefg\nab\nabcdef|gh", "and back in its column on a long one")
        type("kk", vim, &b)
        XCTAssertEqual(shown(vim, b), "abcdef|g\nab\nabcdefgh")
        type("lll", vim, &b)
        XCTAssertEqual(shown(vim, b), "abcdef|g\nab\nabcdefgh", "l stops at the line's last letter")
        type("10h", vim, &b)
        XCTAssertEqual(shown(vim, b), "|abcdefg\nab\nabcdefgh", "h at its first")
        type("k", vim, &b)
        XCTAssertEqual(shown(vim, b), "|abcdefg\nab\nabcdefgh")
    }

    func testWordMotions() {
        var (vim, b) = normal("|foo bar.baz  qux\nnext")
        type("w", vim, &b); XCTAssertEqual(shown(vim, b), "foo |bar.baz  qux\nnext")
        type("w", vim, &b); XCTAssertEqual(shown(vim, b), "foo bar|.baz  qux\nnext", "punctuation is a word of its own")
        type("w", vim, &b); XCTAssertEqual(shown(vim, b), "foo bar.|baz  qux\nnext")
        type("w", vim, &b); XCTAssertEqual(shown(vim, b), "foo bar.baz  |qux\nnext")
        type("w", vim, &b); XCTAssertEqual(shown(vim, b), "foo bar.baz  qux\n|next", "on to the next line")
        type("b", vim, &b); XCTAssertEqual(shown(vim, b), "foo bar.baz  |qux\nnext")
        type("3b", vim, &b); XCTAssertEqual(shown(vim, b), "foo |bar.baz  qux\nnext")
        type("e", vim, &b); XCTAssertEqual(shown(vim, b), "foo ba|r.baz  qux\nnext")
        type("e", vim, &b); XCTAssertEqual(shown(vim, b), "foo bar|.baz  qux\nnext")
        type("0W", vim, &b); XCTAssertEqual(shown(vim, b), "foo |bar.baz  qux\nnext", "W: anything but blanks")
        type("E", vim, &b); XCTAssertEqual(shown(vim, b), "foo bar.ba|z  qux\nnext")
        type("B", vim, &b); XCTAssertEqual(shown(vim, b), "foo |bar.baz  qux\nnext")
        type("ge", vim, &b); XCTAssertEqual(shown(vim, b), "fo|o bar.baz  qux\nnext")
    }

    func testAnEmptyLineIsAWord() {
        var (vim, b) = normal("|one\n\ntwo")
        type("w", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n|\ntwo")
        type("w", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n\n|two")
        type("b", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n|\ntwo")
    }

    func testLineStartFirstLetterAndEnd() {
        var (vim, b) = normal("  inde|nted line\nnext")
        type("0", vim, &b); XCTAssertEqual(shown(vim, b), "|  indented line\nnext")
        type("^", vim, &b); XCTAssertEqual(shown(vim, b), "  |indented line\nnext")
        type("$", vim, &b); XCTAssertEqual(shown(vim, b), "  indented lin|e\nnext")
        type("0", vim, &b)
        type("2$", vim, &b); XCTAssertEqual(shown(vim, b), "  indented line\nnex|t", "2$: the end of the next line")
    }

    func testGgAndGAndTheirCounts() {
        var (vim, b) = normal("a\n b\nc|c\nd")
        type("G", vim, &b); XCTAssertEqual(shown(vim, b), "a\n b\ncc\n|d")
        type("gg", vim, &b); XCTAssertEqual(shown(vim, b), "|a\n b\ncc\nd")
        type("3G", vim, &b); XCTAssertEqual(shown(vim, b), "a\n b\n|cc\nd")
        type("2gg", vim, &b); XCTAssertEqual(shown(vim, b), "a\n |b\ncc\nd", "on the line's first letter")
    }

    func testFindOnTheLine() {
        var (vim, b) = normal("|a,b,c,d")
        type("f,", vim, &b); XCTAssertEqual(shown(vim, b), "a|,b,c,d")
        type("2f,", vim, &b); XCTAssertEqual(shown(vim, b), "a,b,c|,d")
        type("F,", vim, &b); XCTAssertEqual(shown(vim, b), "a,b|,c,d")
        type("tc", vim, &b); XCTAssertEqual(shown(vim, b), "a,b|,c,d", "t stops before it")
        type("0tc", vim, &b); XCTAssertEqual(shown(vim, b), "a,b|,c,d")
        type("$Tb", vim, &b); XCTAssertEqual(shown(vim, b), "a,b|,c,d")
        type("fz", vim, &b); XCTAssertEqual(shown(vim, b), "a,b|,c,d", "not on the line: nothing")
        type("0dt,", vim, &b); XCTAssertEqual(shown(vim, b), "|,b,c,d")
    }

    func testCounts() {
        var (vim, b) = normal("|one two three four five")
        type("3w", vim, &b)
        XCTAssertEqual(shown(vim, b), "one two three |four five")
        type("0d2w", vim, &b)
        XCTAssertEqual(shown(vim, b), "|three four five")
        type("2d1w", vim, &b)
        XCTAssertEqual(shown(vim, b), "|five", "a count before and after the operator multiply")
        type("3x", vim, &b)
        XCTAssertEqual(shown(vim, b), "|e")
    }

    // MARK: operators

    func testDeleteAndChangeWithAMotion() {
        var (vim, b) = normal("one |two three")
        type("dw", vim, &b)
        XCTAssertEqual(shown(vim, b), "one |three")
        XCTAssertEqual(vim.register, .init(text: "two ", lines: false))
        type("d$", vim, &b)
        XCTAssertEqual(shown(vim, b), "one| ", "the cursor back on the line's last letter")

        (vim, b) = normal("one |two three")
        type("cw", vim, &b)
        XCTAssertEqual(vim.mode, .insert)
        XCTAssertEqual(shown(vim, b), "one | three", "cw is ce: the space after the word stays")
        type("2<Esc>", vim, &b)
        XCTAssertEqual(shown(vim, b), "one |2 three")

        (vim, b) = normal("one |two three")
        type("de", vim, &b)
        XCTAssertEqual(shown(vim, b), "one | three")
        type("db", vim, &b)
        XCTAssertEqual(shown(vim, b), "| three")
    }

    func testDwOnALinesLastWordLeavesTheNewline() {
        var (vim, b) = normal("one |two\nthree")
        type("dw", vim, &b)
        XCTAssertEqual(shown(vim, b), "one| \nthree")
    }

    func testLinesDdCcYyAndTheirCounts() {
        var (vim, b) = normal("one\nt|wo\nthree\nfour")
        type("dd", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n|three\nfour")
        XCTAssertEqual(vim.register, .init(text: "two", lines: true))
        type("2dd", vim, &b)
        XCTAssertEqual(shown(vim, b), "|one", "the last line goes with the newline before it")
        type("p", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n|three\nfour", "pasted below, as lines")

        (vim, b) = normal("one\nt|wo\nthree")
        type("cc", vim, &b)
        XCTAssertEqual(vim.mode, .insert)
        XCTAssertEqual(shown(vim, b), "one\n|\nthree")

        (vim, b) = normal("one\nt|wo\nthree")
        type("yyP", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n|two\ntwo\nthree")
        type("Yjp", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\ntwo\ntwo\n|two\nthree")

        (vim, b) = normal("one\nt|wo\nthree\nfour")
        type("dj", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n|four", "dj: this line and the next")
        type("dk", vim, &b)
        XCTAssertEqual(shown(vim, b), "|")
    }

    func testDGAndDgg() {
        var (vim, b) = normal("one\nt|wo\nthree")
        type("dG", vim, &b)
        XCTAssertEqual(shown(vim, b), "|one")
        (vim, b) = normal("one\nt|wo\nthree")
        type("dgg", vim, &b)
        XCTAssertEqual(shown(vim, b), "|three")
    }

    func testXDCAndTheirLetters() {
        var (vim, b) = normal("ab|cdef")
        type("x", vim, &b); XCTAssertEqual(shown(vim, b), "ab|def")
        type("X", vim, &b); XCTAssertEqual(shown(vim, b), "a|def")
        type("D", vim, &b); XCTAssertEqual(shown(vim, b), "|a")
        (vim, b) = normal("ab|cdef\nnext")
        type("C", vim, &b)
        XCTAssertEqual(vim.mode, .insert)
        XCTAssertEqual(shown(vim, b), "ab|\nnext")
        (vim, b) = normal("ab|cdef")
        type("sZ<Esc>", vim, &b)
        XCTAssertEqual(shown(vim, b), "ab|Zdef")
    }

    func testTextObjects() {
        var (vim, b) = normal("say he|llo there")
        type("yiw", vim, &b)
        XCTAssertEqual(vim.register, .init(text: "hello", lines: false))
        XCTAssertEqual(shown(vim, b), "say |hello there", "y leaves the cursor at what it took")
        type("daw", vim, &b)
        XCTAssertEqual(shown(vim, b), "say |there", "aw: the word and the space after it")
        (vim, b) = normal("call(a, (b|), c)")
        type("di(", vim, &b)
        XCTAssertEqual(shown(vim, b), "call(a, (|), c)")
        type("da)", vim, &b)
        XCTAssertEqual(shown(vim, b), "call(a, |, c)")
        type("ci(x<Esc>", vim, &b)
        XCTAssertEqual(shown(vim, b), "call(|x)")
        (vim, b) = normal(#"say "he|llo" and 'bye'"#)
        type(#"ci"hi<Esc>"#, vim, &b)
        XCTAssertEqual(shown(vim, b), #"say "h|i" and 'bye'"#)
        type("0da'", vim, &b)
        XCTAssertEqual(shown(vim, b), #"say "hi" an|d"#, "the first pair after the cursor, and the blank before it")
    }

    // MARK: insert keys

    func testInsertKeys() {
        var (vim, b) = normal("  ab|c\nnext")
        type("i1<Esc>", vim, &b); XCTAssertEqual(shown(vim, b), "  ab|1c\nnext")
        type("a2<Esc>", vim, &b); XCTAssertEqual(shown(vim, b), "  ab1|2c\nnext")
        type("I3<Esc>", vim, &b); XCTAssertEqual(shown(vim, b), "  |3ab12c\nnext")
        type("A4<Esc>", vim, &b); XCTAssertEqual(shown(vim, b), "  3ab12c|4\nnext")
        type("o5<Esc>", vim, &b); XCTAssertEqual(shown(vim, b), "  3ab12c4\n|5\nnext")
        type("O6<Esc>", vim, &b); XCTAssertEqual(shown(vim, b), "  3ab12c4\n|6\n5\nnext")
        (vim, b) = normal("  |  \nx")
        type("I7<Esc>", vim, &b); XCTAssertEqual(shown(vim, b), "    |7\nx", "I on a blank line: after its blanks")
    }

    // MARK: visual

    func testVisualDeleteYankChange() {
        var (vim, b) = normal("one |two three")
        type("v", vim, &b)
        XCTAssertEqual(vim.mode, .visual)
        XCTAssertEqual(shown(vim, b), "one [t]wo three")
        type("e", vim, &b)
        XCTAssertEqual(shown(vim, b), "one [two] three")
        type("y", vim, &b)
        XCTAssertEqual(vim.mode, .normal)
        XCTAssertEqual(vim.register, .init(text: "two", lines: false))
        type("$p", vim, &b)
        XCTAssertEqual(shown(vim, b), "one two threetw|o")
        type("vbd", vim, &b)
        XCTAssertEqual(shown(vim, b), "one two| ")
        (vim, b) = normal("one |two three")
        type("vec2<Esc>", vim, &b)
        XCTAssertEqual(shown(vim, b), "one |2 three")
        (vim, b) = normal("one |two three")
        type("viw", vim, &b)
        XCTAssertEqual(shown(vim, b), "one [two] three")
        type("o", vim, &b)
        type("h", vim, &b)
        XCTAssertEqual(shown(vim, b), "one[ two] three", "o: the other end moves")
    }

    func testVisualLines() {
        var (vim, b) = normal("one\nt|wo\nthree\nfour")
        type("V", vim, &b)
        XCTAssertEqual(vim.mode, .visualLine)
        XCTAssertEqual(shown(vim, b), "one\n[two\n]three\nfour")
        type("j", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n[two\nthree\n]four")
        type("d", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n|four")
        XCTAssertEqual(vim.register, .init(text: "two\nthree", lines: true))
        type("P", vim, &b)
        XCTAssertEqual(shown(vim, b), "one\n|two\nthree\nfour")
        type("Vc", vim, &b)
        XCTAssertEqual(vim.mode, .insert)
        XCTAssertEqual(shown(vim, b), "one\n|\nthree\nfour")
    }

    // MARK: the register and the clipboard

    func testPutsTheClipboardUntilSomethingsYanked() {
        var (vim, b) = normal("a|b")
        type("p", vim, &b, clipboard: "XY")
        XCTAssertEqual(shown(vim, b), "abX|Y", "nothing yanked: the clipboard")
        type("0yl", vim, &b)
        type("$p", vim, &b, clipboard: "XY")
        XCTAssertEqual(shown(vim, b), "abXY|a", "yanked: its own register, not the clipboard")
        (vim, b) = normal("o|ne\ntwo")
        type("p", vim, &b, clipboard: "line\n")
        XCTAssertEqual(shown(vim, b), "one\n|line\ntwo", "a copied line goes in as a line")
        type("3P", vim, &b, clipboard: "line\n")
        XCTAssertEqual(shown(vim, b), "one\n|line\nline\nline\nline\ntwo")
    }

    func testPasteOverAVisualSelectionKeepsTheRegister() {
        var (vim, b) = normal("|one two")
        type("yiwwviwp", vim, &b)
        XCTAssertEqual(shown(vim, b), "one on|e")
        XCTAssertEqual(vim.register, .init(text: "one", lines: false))
        type("u", vim, &b)
        XCTAssertEqual(b.text, "one two", "one undo for the swap")
    }

    // MARK: undo

    func testUndoAndRedo() {
        var (vim, b) = normal("|abc")
        type("xx", vim, &b)
        XCTAssertEqual(b.text, "c")
        type("u", vim, &b)
        XCTAssertEqual(shown(vim, b), "|bc")
        type("u", vim, &b)
        XCTAssertEqual(shown(vim, b), "|abc")
        type("u", vim, &b)
        XCTAssertEqual(b.text, "abc", "nothing more to undo")
        type("<C-r>", vim, &b)
        XCTAssertEqual(b.text, "bc")
        type("2<C-r>", vim, &b)
        XCTAssertEqual(b.text, "c")
    }

    func testWhatsTypedIsOneUndoWithTheKeyThatStartedIt() {
        var (vim, b) = normal("one |two")
        type("cwthree four<Esc>", vim, &b)
        XCTAssertEqual(b.text, "one three four")
        type("u", vim, &b)
        XCTAssertEqual(shown(vim, b), "one |two")
        type("<C-r>", vim, &b)
        XCTAssertEqual(b.text, "one three four")

        let typing = VimKeys()
        var t = VimBuffer("")
        type("hello there<Esc>", typing, &t)
        type("u", typing, &t)
        XCTAssertEqual(t.text, "", "what was typed before the first Esc is one change too")
    }

    // MARK: the rest

    func testReplaceJoinAndCase() {
        var (vim, b) = normal("|abc")
        type("rX", vim, &b); XCTAssertEqual(shown(vim, b), "|Xbc")
        type("2rY", vim, &b); XCTAssertEqual(shown(vim, b), "Y|Yc")
        type("5rZ", vim, &b); XCTAssertEqual(shown(vim, b), "Y|Yc", "not enough letters: nothing")
        type("0~~", vim, &b); XCTAssertEqual(shown(vim, b), "yy|c")
        (vim, b) = normal("o|ne\n   two\nthree")
        type("J", vim, &b); XCTAssertEqual(shown(vim, b), "one| two\nthree")
        type("J", vim, &b); XCTAssertEqual(shown(vim, b), "one two| three")
    }

    func testNormalModeNeverTypes() {
        var (vim, b) = normal("ab|c")
        for c in "zqQ!@#%&*-=+[]{}\\;:,<>/?" { type(String(c), vim, &b) ; type("<Esc>", vim, &b) }
        XCTAssertEqual(shown(vim, b), "ab|c")
    }

    func testEmptyBox() {
        var (vim, b) = normal("|")
        type("xddwbeGgg0$jkhlDyyp", vim, &b)
        XCTAssertEqual(b.text, "\n", "yy of the empty line, p below it")
        type("u", vim, &b)
        XCTAssertEqual(b.text, "")
    }

    func testEmoji() {
        var (vim, b) = normal("a|👍🏽b")
        type("l", vim, &b)
        XCTAssertEqual(shown(vim, b), "a👍🏽|b")
        type("hx", vim, &b)
        XCTAssertEqual(shown(vim, b), "a|b")
    }

    // MARK: helpers

    /// In normal mode with the cursor at "|".
    private func normal(_ marked: String) -> (VimKeys, VimBuffer) {
        let at = (marked as NSString).range(of: "|").location
        let vim = VimKeys()
        var b = VimBuffer(marked.replacingOccurrences(of: "|", with: ""))
        _ = vim.press(.escape, &b)
        b.selection = NSRange(location: at, length: 0)          // a click there
        _ = vim.press(.char("\u{1}"), &b)                       // a key with nothing to do takes it
        return (vim, b)
    }

    /// Keys as Vim writes them (<Esc>, <CR>, <C-r>); while typing, the letters go in as the box puts them.
    @discardableResult
    private func type(_ keys: String, _ vim: VimKeys, _ b: inout VimBuffer, clipboard: String? = nil) -> VimOutcome {
        var last = VimOutcome.handled
        var rest = Substring(keys)
        while let c = rest.first {
            var key = VimKey.char(c)
            rest = rest.dropFirst()
            for (name, named) in [("Esc>", VimKey.escape), ("CR>", .enter), ("C-r>", .ctrl("r"))] where c == "<" && rest.hasPrefix(name) {
                key = named
                rest = rest.dropFirst(name.count)
            }
            last = vim.press(key, &b, clipboard: { clipboard })
            if last == .pass, case .char(let typed) = key {
                let text = NSMutableString(string: b.text)
                text.replaceCharacters(in: b.selection, with: String(typed))
                b = VimBuffer(text as String, NSRange(location: b.selection.location + String(typed).utf16.count, length: 0))
            }
        }
        return last
    }

    private func shown(_ vim: VimKeys, _ b: VimBuffer) -> String {
        let text = NSMutableString(string: b.text)
        if vim.mode == .visual || vim.mode == .visualLine {
            text.insert("]", at: NSMaxRange(b.selection))
            text.insert("[", at: b.selection.location)
        } else {
            text.insert("|", at: b.selection.location)
        }
        return text as String
    }
}
