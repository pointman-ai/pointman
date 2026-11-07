//! Vim keys in the reply box (`compose.vim` in the settings, off unless turned on): a port of the Mac's `VimKeys`
//! (macos/MessageBoardMac/Support/VimKeys.swift), the part the box needs first: insert and normal mode, h j k l, w b e,
//! 0 $, x, dd, d with a motion, i a o (and I A O), counts, u. Insert mode is the box as it always was; Esc goes to
//! normal mode, on the last letter typed; Esc again (nothing pending) leaves the box; Return sends in either.
//!
//! It works on a model of the box's text and selection (byte offsets on grapheme boundaries, as `TextInput` keeps
//! them), so every key is tested with no window. Normal mode's cursor is its letter selected: a block.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Insert,
    Normal,
}

impl Mode {
    /// what the badge in the box says
    pub fn label(self) -> &'static str {
        match self {
            Mode::Insert => "INSERT",
            Mode::Normal => "NORMAL",
        }
    }
}

/// A key as the vim keys take it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// what was typed, shift included: "A", "$", "w"
    Char(char),
    Escape,
    Enter,
}

/// What the box does with a key once the vim keys have had it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// the box takes it as it always has: typing in insert mode
    Pass,
    /// done here: the text and selection given back are the box's now
    Handled,
    /// Return outside insert mode: send, as Return does while typing
    Send,
    /// Esc in normal mode with nothing pending: leave the box, as Esc does without vim keys
    Leave,
}

/// The box's text and what's selected in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Buffer {
    pub text: String,
    pub selection: Range<usize>,
}

impl Buffer {
    /// the text with the cursor at its end, as a box is when typing
    pub fn new(text: &str) -> Buffer {
        Buffer { text: text.into(), selection: text.len()..text.len() }
    }
}

/// What d and x took: its own register, not the clipboard. `lines`: whole lines (dd).
#[derive(Clone, Debug, PartialEq)]
pub struct Register {
    pub text: String,
    pub lines: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Exclusive,
    Inclusive,
    Lines,
}

#[derive(Clone, Copy, Debug)]
struct Motion {
    to: usize,
    kind: Kind,
    keeps_column: bool,
}

impl Motion {
    fn new(to: usize, kind: Kind) -> Motion {
        Motion { to, kind, keeps_column: false }
    }
}

#[derive(Clone, Debug)]
struct Snapshot {
    text: String,
    cursor: usize,
}

#[derive(Default)]
pub struct Vim {
    mode: Option<Mode>,
    /// the keys of a command not done yet, as Vim shows them: "2d"
    pending: String,
    register: Option<Register>,
    count: Option<usize>,
    op_count: Option<usize>,
    op: Option<char>,
    cursor: usize,
    /// the column (in letters) j and k keep to across shorter lines
    column: Option<usize>,
    /// the selection last given to the box: anything else there was a click or typing, so it's taken as is
    placed: Option<Range<usize>>,
    undos: Vec<Snapshot>,
    /// the box as it was when typing began: an insert (with the o that began it) is one undo
    typing_from: Option<Snapshot>,
    s: String,
}

impl Vim {
    pub fn mode(&self) -> Mode {
        self.mode.unwrap_or(Mode::Insert)
    }

    pub fn pending(&self) -> &str {
        &self.pending
    }

    pub fn register(&self) -> Option<&Register> {
        self.register.as_ref()
    }

    /// Typing again from the start, nothing pending or to undo: the box just took the focus, or sent.
    pub fn reset(&mut self) {
        self.mode = Some(Mode::Insert);
        self.clear_pending();
        self.undos.clear();
        self.typing_from = None;
        self.placed = None;
        self.column = None;
    }

    /// A key about to be typed in insert mode: the box as it was before it, for u.
    pub fn typing(&mut self, b: &Buffer) {
        if self.mode() == Mode::Insert && self.typing_from.is_none() {
            self.typing_from = Some(Snapshot { text: b.text.clone(), cursor: b.selection.start });
        }
    }

    /// A key pressed in the box.
    pub fn press(&mut self, key: Key, b: &mut Buffer) -> Outcome {
        self.s = b.text.clone();
        if self.mode() == Mode::Insert {
            self.typing(b);
            if key != Key::Escape {
                return Outcome::Pass;
            }
            if let Some(from) = self.typing_from.take()
                && from.text != b.text
            {
                self.remember(from);
            }
            self.mode = Some(Mode::Normal);
            let at = b.selection.start.min(self.n());
            // back onto the last letter typed, as in Vim
            self.cursor = if at > self.line_start(at) { self.before(at) } else { at };
            self.column = None;
            return self.done(b);
        }
        self.adopt(b.selection.clone());
        match key {
            Key::Escape => {
                if self.pending.is_empty() {
                    return Outcome::Leave;
                }
                self.clear_pending();
            }
            Key::Enter => {
                self.clear_pending();
                return Outcome::Send;
            }
            Key::Char(c) => self.typed(c),
        }
        self.done(b)
    }

    // the box

    fn done(&mut self, b: &mut Buffer) -> Outcome {
        b.text = self.s.clone();
        if self.mode() == Mode::Normal {
            self.clamp();
        }
        self.cursor = self.cursor.min(self.n());
        b.selection = match self.mode() {
            Mode::Insert => self.cursor..self.cursor,
            Mode::Normal => self.block(self.cursor),
        };
        self.placed = Some(b.selection.clone());
        Outcome::Handled
    }

    /// A selection the box has that we didn't give it (a click, a drag, a send that emptied it): the cursor goes there.
    fn adopt(&mut self, sel: Range<usize>) {
        let n = self.n();
        if Some(&sel) == self.placed.as_ref() {
            self.cursor = self.cursor.min(n);
            return;
        }
        self.clear_pending();
        self.column = None;
        self.mode = Some(Mode::Normal);
        self.cursor = self.boundary_at(sel.start.min(n));
    }

    fn block(&self, at: usize) -> Range<usize> {
        if at < self.n() && self.byte(at) != b'\n' { at..self.after(at) } else { at..at }
    }

    // keys

    fn typed(&mut self, c: char) {
        if let Some(d) = c.to_digit(10) {
            let so_far = if self.op.is_none() { self.count } else { self.op_count };
            if d > 0 || so_far.is_some() {
                let v = so_far.unwrap_or(0) * 10 + d as usize;
                if self.op.is_none() { self.count = Some(v) } else { self.op_count = Some(v) }
                self.pending.push(c);
                return;
            }
        }
        if let Some(o) = self.op
            && c == o
        {
            // dd: this line and count-1 more
            let last = self.line_start(self.line_number(self.line_index(self.cursor) + self.total()));
            let r = self.line_start(self.cursor)..self.line_end(last);
            self.operate_range(o, r, true);
            self.clear_pending();
            return;
        }
        if self.op.is_none() && c == 'd' {
            self.op = Some(c);
            self.pending.push(c);
            return;
        }
        if let Some(m) = self.motion(c) {
            self.go(m);
            return;
        }
        if self.op.is_none() {
            self.normal_key(c);
        }
        // d and a key that isn't a motion: nothing
        self.clear_pending();
    }

    fn go(&mut self, m: Motion) {
        if self.op.is_some() {
            self.operate(m);
        } else {
            if !m.keeps_column {
                self.column = None;
            }
            self.cursor = m.to;
            self.clamp();
        }
        self.clear_pending();
    }

    fn normal_key(&mut self, c: char) {
        let times = self.count.unwrap_or(1);
        let cur = self.cursor;
        match c {
            'i' => self.insert(cur, None),
            'a' => {
                let at = if self.line_end(cur) > cur { self.after(cur) } else { cur };
                self.insert(at, None)
            }
            'I' => self.insert(self.indent_end(self.line_start(cur)), None),
            'A' => self.insert(self.line_end(cur), None),
            'o' | 'O' => {
                let from = self.snapshot();
                let at = if c == 'o' { self.line_end(cur) } else { self.line_start(cur) };
                self.edit(at..at, "\n", false);
                self.insert(if c == 'o' { at + 1 } else { at }, Some(from));
            }
            'x' => {
                let end = self.line_end(cur).min(self.forward(cur, times));
                self.operate_range('d', cur..end, false);
            }
            'u' => {
                for _ in 0..times {
                    self.undo();
                }
            }
            _ => {}
        }
    }

    // motions

    /// the count a command was given: 2d3w is 6
    fn total(&self) -> usize {
        self.count.unwrap_or(1) * self.op_count.unwrap_or(1)
    }

    fn motion(&mut self, c: char) -> Option<Motion> {
        let for_op = self.op.is_some();
        let cur = self.cursor;
        let total = self.total();
        match c {
            'h' => Some(Motion::new(self.line_start(cur).max(self.backward(cur, total)), Kind::Exclusive)),
            'l' | ' ' => {
                let end = if for_op { self.line_end(cur) } else { self.last_letter(cur) };
                Some(Motion::new(end.min(self.forward(cur, total)), Kind::Exclusive))
            }
            'j' | 'k' => {
                let line = self.line_index(cur) as isize + if c == 'j' { total as isize } else { -(total as isize) };
                if line < 0 || line as usize >= self.line_count() {
                    return (!for_op).then_some(Motion { to: cur, kind: Kind::Lines, keeps_column: true });
                }
                let want = self.column.unwrap_or_else(|| self.letters(self.line_start(cur), cur));
                self.column = Some(want);
                let start = self.line_start(self.line_number(line as usize + 1));
                let limit = if for_op { self.line_end(start) } else { self.last_letter(start) };
                let to = self.forward(start, want).min(limit);
                Some(Motion { to, kind: Kind::Lines, keeps_column: true })
            }
            '0' => Some(Motion::new(self.line_start(cur), Kind::Exclusive)),
            '$' => {
                let line = self.line_start(self.line_number(self.line_index(cur) + total));
                Some(Motion::new(self.last_letter(line), Kind::Inclusive))
            }
            'w' => {
                let mut to = self.repeated(|v, p| v.next_word(p))?;
                if for_op {
                    // dw on a line's last word stops at the line's end, not the next line's first word
                    let line_at = self.line_start(to);
                    if line_at > cur && self.s[line_at..to].chars().all(char::is_whitespace) && line_at - 1 > cur {
                        to = line_at - 1;
                    }
                }
                Some(Motion::new(to, Kind::Exclusive))
            }
            'b' => self.repeated(|v, p| v.word_start(p)).map(|to| Motion::new(to, Kind::Exclusive)),
            'e' => self.repeated(|v, p| v.end_of_word(p)).map(|to| Motion::new(to, Kind::Inclusive)),
            _ => None,
        }
    }

    /// a word motion `total` times over (where it stopped, if it ran out of words); None in an empty box
    fn repeated(&self, step: impl Fn(&Vim, usize) -> usize) -> Option<usize> {
        let mut at = self.cursor;
        for _ in 0..self.total() {
            let next = step(self, at);
            if next == at {
                break;
            }
            at = next;
        }
        if at == self.cursor && self.n() == 0 { None } else { Some(at) }
    }

    /// 0: blank (a newline too), 1: punctuation, 2: a word's letters (and _)
    fn kind(&self, i: usize) -> u8 {
        let Some(c) = self.s.get(i..).and_then(|t| t.chars().next()) else { return 0 };
        if c.is_whitespace() {
            0
        } else if c.is_alphanumeric() || c == '_' || c as u32 > 0xFFFF {
            2 // an emoji or other astral letter is one, as the Mac's UTF-16 halves are
        } else {
            1
        }
    }

    /// a line with nothing on it, which Vim's word motions stop at
    fn is_empty_line(&self, i: usize) -> bool {
        i < self.n() && self.byte(i) == b'\n' && (i == 0 || self.byte(i - 1) == b'\n')
    }

    fn next_word(&self, p: usize) -> usize {
        let n = self.n();
        let mut i = p;
        let k = self.kind(i);
        if k != 0 {
            while i < n && self.kind(i) == k {
                i = self.after(i);
            }
        }
        while i < n && self.kind(i) == 0 {
            if i != p && self.is_empty_line(i) {
                return i;
            }
            i = self.after(i);
        }
        i
    }

    fn word_start(&self, p: usize) -> usize {
        if p == 0 {
            return 0;
        }
        let mut i = self.before(p);
        while i > 0 && self.kind(i) == 0 && !self.is_empty_line(i) {
            i = self.before(i);
        }
        let k = self.kind(i);
        if k != 0 {
            while i > 0 && self.kind(self.before(i)) == k {
                i = self.before(i);
            }
        }
        i
    }

    fn end_of_word(&self, p: usize) -> usize {
        let n = self.n();
        if n == 0 {
            return 0;
        }
        let mut i = self.after(p);
        while i < n && self.kind(i) == 0 {
            i = self.after(i);
        }
        if i >= n {
            return self.before(n);
        }
        let k = self.kind(i);
        while self.after(i) < n && self.kind(self.after(i)) == k {
            i = self.after(i);
        }
        i
    }

    // changes

    fn operate(&mut self, m: Motion) {
        let o = self.op.unwrap_or('d');
        let (a, b) = (self.cursor.min(m.to), self.cursor.max(m.to));
        match m.kind {
            Kind::Exclusive => self.operate_range(o, a..b, false),
            Kind::Inclusive => {
                let end = if b < self.n() && self.byte(b) != b'\n' { self.after(b) } else { b };
                self.operate_range(o, a..end, false)
            }
            Kind::Lines => {
                let r = self.line_start(a)..self.line_end(b);
                self.operate_range(o, r, true)
            }
        }
    }

    /// d over a range; `lines`: whole lines, from the first's start to the last's end (its newline not in the range)
    fn operate_range(&mut self, _o: char, r: Range<usize>, lines: bool) {
        if !lines && r.is_empty() {
            return;
        }
        let taken = self.s[r.clone()].to_string();
        if lines || !taken.is_empty() {
            self.register = Some(Register { text: taken, lines });
        }
        if lines {
            // a line goes with its newline: the one after it, or before it for the last line
            let mut cut = r.clone();
            if r.end < self.n() {
                cut.end += 1;
            } else if r.start > 0 {
                cut.start -= 1;
            }
            self.edit(cut.clone(), "", true);
            self.cursor = self.first_non_blank(self.line_start(cut.start.min(self.n())));
        } else {
            self.edit(r.clone(), "", true);
            self.cursor = r.start;
        }
    }

    fn insert(&mut self, at: usize, from: Option<Snapshot>) {
        self.typing_from = Some(from.unwrap_or_else(|| self.snapshot()));
        self.mode = Some(Mode::Insert);
        self.cursor = at;
        self.column = None;
    }

    fn edit(&mut self, r: Range<usize>, with: &str, keep: bool) {
        if keep {
            let s = self.snapshot();
            self.remember(s);
        }
        self.s.replace_range(r, with);
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.s.clone(), cursor: self.cursor }
    }

    fn remember(&mut self, before: Snapshot) {
        self.undos.push(before);
        if self.undos.len() > 200 {
            self.undos.remove(0);
        }
    }

    fn undo(&mut self) {
        if let Some(s) = self.undos.pop() {
            self.s = s.text;
            self.cursor = s.cursor;
        }
    }

    // the text

    fn clear_pending(&mut self) {
        self.count = None;
        self.op_count = None;
        self.op = None;
        self.pending.clear();
    }

    fn n(&self) -> usize {
        self.s.len()
    }

    fn byte(&self, i: usize) -> u8 {
        self.s.as_bytes()[i]
    }

    /// the grapheme boundary at or before `i`
    fn boundary_at(&self, i: usize) -> usize {
        if i >= self.n() { self.n() } else if self.after(self.before(i)) == i { i } else { self.before(i) }
    }

    fn after(&self, i: usize) -> usize {
        if i >= self.n() {
            return self.n();
        }
        self.s.grapheme_indices(true).map(|(at, _)| at).find(|&at| at > i).unwrap_or(self.n())
    }

    fn before(&self, i: usize) -> usize {
        if i == 0 {
            return 0;
        }
        self.s.grapheme_indices(true).map(|(at, _)| at).take_while(|&at| at < i).last().unwrap_or(0)
    }

    fn forward(&self, i: usize, times: usize) -> usize {
        (0..times).fold(i, |at, _| self.after(at))
    }

    fn backward(&self, i: usize, times: usize) -> usize {
        (0..times).fold(i, |at, _| self.before(at))
    }

    /// letters between two offsets
    fn letters(&self, a: usize, b: usize) -> usize {
        self.s[a..b].graphemes(true).count()
    }

    fn line_start(&self, i: usize) -> usize {
        let i = i.min(self.n());
        self.s[..i].rfind('\n').map(|j| j + 1).unwrap_or(0)
    }

    /// where the line ends: its newline, or the end of the text
    fn line_end(&self, i: usize) -> usize {
        let i = i.min(self.n());
        self.s[i..].find('\n').map(|j| i + j).unwrap_or(self.n())
    }

    /// the line's last letter, where normal mode's cursor stops (its start, if it's empty)
    fn last_letter(&self, i: usize) -> usize {
        let (start, end) = (self.line_start(i), self.line_end(i));
        if end > start { self.before(end) } else { start }
    }

    /// past the blanks a line starts with
    fn indent_end(&self, start: usize) -> usize {
        let mut j = start;
        while j < self.n() && matches!(self.byte(j), b' ' | b'\t') {
            j += 1;
        }
        j
    }

    /// the line's first letter that isn't blank (its last, if they all are)
    fn first_non_blank(&self, start: usize) -> usize {
        let j = self.indent_end(start);
        if j < self.line_end(start) { j } else { self.last_letter(start) }
    }

    fn line_count(&self) -> usize {
        self.s.matches('\n').count() + 1
    }

    /// 0-based line of an offset
    fn line_index(&self, i: usize) -> usize {
        self.s[..i.min(self.n())].matches('\n').count()
    }

    /// the offset of a 1-based line (past the last: the last)
    fn line_number(&self, line: usize) -> usize {
        let mut left = line.clamp(1, self.line_count()) - 1;
        let mut j = 0;
        while left > 0 && j < self.n() {
            if self.byte(j) == b'\n' {
                left -= 1;
            }
            j += 1;
        }
        j
    }

    fn clamp(&mut self) {
        self.cursor = self.cursor.min(self.n());
        if self.cursor == self.n() || self.byte(self.cursor) == b'\n' {
            self.cursor = self.last_letter(self.cursor);
        }
    }
}

#[cfg(test)]
mod tests {
    //! The Mac's VimKeysTests for these keys: texts are written with the cursor as "|" before its letter.
    use super::*;

    /// Keys as Vim writes them (<Esc>, <CR>); while typing, the letters go in as the box puts them.
    fn press(keys: &str, vim: &mut Vim, b: &mut Buffer) -> Outcome {
        let mut last = Outcome::Handled;
        let mut rest = keys;
        while let Some(c) = rest.chars().next() {
            let (key, len) = if rest.starts_with("<Esc>") {
                (Key::Escape, 5)
            } else if rest.starts_with("<CR>") {
                (Key::Enter, 4)
            } else {
                (Key::Char(c), c.len_utf8())
            };
            rest = &rest[len..];
            last = vim.press(key, b);
            if let (Outcome::Pass, Key::Char(c)) = (last, key) {
                b.text.replace_range(b.selection.clone(), &c.to_string());
                let at = b.selection.start + c.len_utf8();
                b.selection = at..at;
            }
        }
        last
    }

    fn shown(b: &Buffer) -> String {
        let mut t = b.text.clone();
        t.insert(b.selection.start, '|');
        t
    }

    fn normal(marked: &str) -> (Vim, Buffer) {
        let at = marked.find('|').unwrap();
        let mut vim = Vim::default();
        let mut b = Buffer::new(&marked.replace('|', ""));
        vim.press(Key::Escape, &mut b);
        b.selection = at..at; // a click there
        vim.press(Key::Char('\u{1}'), &mut b); // a key with nothing to do takes it
        (vim, b)
    }

    #[test]
    fn esc_goes_to_normal_on_the_last_letter_typed_and_shows_a_block() {
        let mut vim = Vim::default();
        let mut b = Buffer::new("");
        assert_eq!(vim.mode(), Mode::Insert, "typing, as the box always was");
        assert_eq!(press("hello", &mut vim, &mut b), Outcome::Pass);
        assert_eq!(b.text, "hello");
        assert_eq!(press("<Esc>", &mut vim, &mut b), Outcome::Handled);
        assert_eq!(vim.mode(), Mode::Normal);
        assert_eq!(shown(&b), "hell|o");
        assert_eq!(b.selection.len(), 1, "the cursor's letter selected: a block cursor");
    }

    #[test]
    fn return_sends_esc_leaves_and_esc_first_drops_whats_pending() {
        let (mut vim, mut b) = normal("one |two");
        assert_eq!(press("<CR>", &mut vim, &mut b), Outcome::Send, "Return in normal mode sends, as it does while typing");
        assert_eq!(press("2d", &mut vim, &mut b), Outcome::Handled);
        assert_eq!(vim.pending(), "2d");
        assert_eq!(press("<Esc>", &mut vim, &mut b), Outcome::Handled, "Esc drops 2d first");
        assert_eq!(vim.pending(), "");
        assert_eq!(press("<Esc>", &mut vim, &mut b), Outcome::Leave, "then Esc leaves the box, as it did before");
        assert_eq!(shown(&b), "one |two", "nothing changed on the way");
        let mut typing = Vim::default();
        assert_eq!(typing.press(Key::Enter, &mut Buffer::new("hi")), Outcome::Pass, "Return while typing is the box's own");
    }

    #[test]
    fn sent_or_focused_again_starts_typing() {
        let (mut vim, mut b) = normal("a |b");
        press("x", &mut vim, &mut b);
        vim.reset();
        assert_eq!(vim.mode(), Mode::Insert);
        let mut b = Buffer::new("");
        assert_eq!(press("<Esc>u", &mut vim, &mut b), Outcome::Handled);
        assert_eq!(b.text, "", "nothing from before to undo");
    }

    #[test]
    fn a_click_moves_the_cursor() {
        let (mut vim, mut b) = normal("one two |three");
        b.selection = 1..1;
        press("x", &mut vim, &mut b);
        assert_eq!(shown(&b), "o|e two three");
    }

    #[test]
    fn hjkl_keep_to_the_lines_and_jk_keep_the_column() {
        let (mut vim, mut b) = normal("abcdef|g\nab\nabcdefgh");
        press("j", &mut vim, &mut b);
        assert_eq!(shown(&b), "abcdefg\na|b\nabcdefgh", "on the shorter line's last letter");
        press("j", &mut vim, &mut b);
        assert_eq!(shown(&b), "abcdefg\nab\nabcdef|gh", "and back in its column on a long one");
        press("kk", &mut vim, &mut b);
        assert_eq!(shown(&b), "abcdef|g\nab\nabcdefgh");
        press("lll", &mut vim, &mut b);
        assert_eq!(shown(&b), "abcdef|g\nab\nabcdefgh", "l stops at the line's last letter");
        press("10h", &mut vim, &mut b);
        assert_eq!(shown(&b), "|abcdefg\nab\nabcdefgh", "h at its first");
        press("k", &mut vim, &mut b);
        assert_eq!(shown(&b), "|abcdefg\nab\nabcdefgh");
    }

    #[test]
    fn word_motions() {
        let (mut vim, mut b) = normal("|foo bar.baz  qux\nnext");
        let mut step = |k: &str, want: &str| {
            press(k, &mut vim, &mut b);
            assert_eq!(shown(&b), want, "after {k}");
        };
        step("w", "foo |bar.baz  qux\nnext");
        step("w", "foo bar|.baz  qux\nnext"); // punctuation is a word of its own
        step("w", "foo bar.|baz  qux\nnext");
        step("w", "foo bar.baz  |qux\nnext");
        step("w", "foo bar.baz  qux\n|next"); // on to the next line
        step("b", "foo bar.baz  |qux\nnext");
        step("3b", "foo |bar.baz  qux\nnext");
        step("e", "foo ba|r.baz  qux\nnext");
        step("e", "foo bar|.baz  qux\nnext");
    }

    #[test]
    fn an_empty_line_is_a_word() {
        let (mut vim, mut b) = normal("|one\n\ntwo");
        press("w", &mut vim, &mut b);
        assert_eq!(shown(&b), "one\n|\ntwo");
        press("w", &mut vim, &mut b);
        assert_eq!(shown(&b), "one\n\n|two");
        press("b", &mut vim, &mut b);
        assert_eq!(shown(&b), "one\n|\ntwo");
    }

    #[test]
    fn counts() {
        let (mut vim, mut b) = normal("|one two three four five");
        press("3w", &mut vim, &mut b);
        assert_eq!(shown(&b), "one two three |four five");
        press("0d2w", &mut vim, &mut b);
        assert_eq!(shown(&b), "|three four five");
        press("2d1w", &mut vim, &mut b);
        assert_eq!(shown(&b), "|five", "a count before and after the operator multiply");
        press("3x", &mut vim, &mut b);
        assert_eq!(shown(&b), "|e");
    }

    #[test]
    fn delete_with_a_motion() {
        let (mut vim, mut b) = normal("one |two three");
        press("dw", &mut vim, &mut b);
        assert_eq!(shown(&b), "one |three");
        assert_eq!(vim.register(), Some(&Register { text: "two ".into(), lines: false }));
        press("d$", &mut vim, &mut b);
        assert_eq!(shown(&b), "one| ", "the cursor back on the line's last letter");
        let (mut vim, mut b) = normal("one |two\nthree");
        press("dw", &mut vim, &mut b);
        assert_eq!(shown(&b), "one| \nthree", "dw on a line's last word leaves the newline");
    }

    #[test]
    fn dd_and_its_count() {
        let (mut vim, mut b) = normal("one\nt|wo\nthree\nfour");
        press("dd", &mut vim, &mut b);
        assert_eq!(shown(&b), "one\n|three\nfour");
        assert_eq!(vim.register(), Some(&Register { text: "two".into(), lines: true }));
        press("2dd", &mut vim, &mut b);
        assert_eq!(shown(&b), "|one", "the last line goes with the newline before it");
        let (mut vim, mut b) = normal("one\nt|wo\nthree\nfour");
        press("dj", &mut vim, &mut b);
        assert_eq!(shown(&b), "one\n|four", "dj: this line and the next");
    }

    #[test]
    fn insert_keys() {
        let (mut vim, mut b) = normal("  ab|c\nnext");
        let mut step = |k: &str, want: &str| {
            press(k, &mut vim, &mut b);
            assert_eq!(shown(&b), want, "after {k}");
        };
        step("i1<Esc>", "  ab|1c\nnext");
        step("a2<Esc>", "  ab1|2c\nnext");
        step("I3<Esc>", "  |3ab12c\nnext");
        step("A4<Esc>", "  3ab12c|4\nnext");
        step("o5<Esc>", "  3ab12c4\n|5\nnext");
        step("O6<Esc>", "  3ab12c4\n|6\n5\nnext");
    }

    #[test]
    fn x_and_undo() {
        let (mut vim, mut b) = normal("|abc");
        press("xx", &mut vim, &mut b);
        assert_eq!(b.text, "c");
        press("u", &mut vim, &mut b);
        assert_eq!(shown(&b), "|bc");
        press("u", &mut vim, &mut b);
        assert_eq!(shown(&b), "|abc");
        press("u", &mut vim, &mut b);
        assert_eq!(b.text, "abc", "nothing more to undo");
        // an insert is one undo, with the o that began it
        press("ofour<Esc>", &mut vim, &mut b);
        assert_eq!(b.text, "abc\nfour");
        press("u", &mut vim, &mut b);
        assert_eq!(b.text, "abc");
    }

    #[test]
    fn letters_not_bytes() {
        let (mut vim, mut b) = normal("h|é 日本 👍🏽 x");
        press("x", &mut vim, &mut b);
        assert_eq!(shown(&b), "h| 日本 👍🏽 x");
        press("w", &mut vim, &mut b);
        assert_eq!(shown(&b), "h |日本 👍🏽 x");
        press("l", &mut vim, &mut b);
        assert_eq!(shown(&b), "h 日|本 👍🏽 x");
        press("w", &mut vim, &mut b);
        assert_eq!(shown(&b), "h 日本 |👍🏽 x");
        press("x", &mut vim, &mut b);
        assert_eq!(shown(&b), "h 日本 | x", "the emoji and its skin tone are one letter");
    }
}
