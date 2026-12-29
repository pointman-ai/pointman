use std::ops::Range;

use gpui::{
    App, Bounds, rems, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, Image, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill,
    point, prelude::*, px, relative, size,
};
use unicode_segmentation::*;

actions!(
    text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        SelectLeft,
        SelectRight,
        SelectAll,
        Home,
        End,
        ShowCharacterPalette,
        Paste,
        Cut,
        Copy,
        Submit,
        Newline,
        Up,
        Down,
        SelectUp,
        SelectDown,
        Tab,
        Escape,
    ]
);

/// The text input's own keys (editing, Enter to send): call once at start.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("cmd-a", SelectAll, Some("TextInput")),
        KeyBinding::new("cmd-v", Paste, Some("TextInput")),
        KeyBinding::new("cmd-c", Copy, Some("TextInput")),
        KeyBinding::new("cmd-x", Cut, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
        KeyBinding::new("ctrl-cmd-space", ShowCharacterPalette, Some("TextInput")),
        KeyBinding::new("enter", Submit, Some("TextInput")),
        KeyBinding::new("shift-enter", Newline, Some("TextInput")),
        KeyBinding::new("alt-enter", Newline, Some("TextInput")),
        KeyBinding::new("up", Up, Some("TextInput")),
        KeyBinding::new("down", Down, Some("TextInput")),
        KeyBinding::new("shift-up", SelectUp, Some("TextInput")),
        KeyBinding::new("shift-down", SelectDown, Some("TextInput")),
        KeyBinding::new("tab", Tab, Some("TextInput")),
        KeyBinding::new("escape", Escape, Some("TextInput")),
    ]);
}

pub struct TextInput {
    focus_handle: FocusHandle,
    pub(crate) content: SharedString,
    pub(crate) placeholder: SharedString,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    /// the logical lines as last laid out, with the byte offset each starts at
    layout: Vec<(usize, WrappedLine)>,
    line_height: Pixels,
    pub(crate) last_bounds: Option<Bounds<Pixels>>,
    /// the part of the window it could be seen in when last drawn: what its scrolling and clipping parents leave
    last_clip: Option<Bounds<Pixels>>,
    is_selecting: bool,
    /// more than one line: Return still sends, ⇧↩ and ⌥↩ break the line
    multiline: bool,
    /// the box grows to this many lines, then scrolls
    max_lines: usize,
    scroll_y: Pixels,
    /// the x ↑ and ↓ keep while they cross shorter lines
    goal_x: Option<Pixels>,
    /// a list of suggestions is open: ↑ ↓ Tab Return Esc go to it (as `MenuKey`) instead of the text
    menu_open: bool,
    /// ⌫ ⌦ ← → ↑ ↓ don't edit or move here: they go on as key presses (the reply box's vim keys, outside insert mode)
    pass_keys: bool,
    /// where ⌘V looks for files first (`pasteboard::file_paths`), for a box that takes them
    file_paste: Option<fn() -> Vec<std::path::PathBuf>>,
    /// the most characters ⌘V may leave here: a paste past it goes to the box's owner whole (`PastedLong`)
    paste_limit: Option<usize>,
    /// no box of its own (`plain`)
    plain: bool,
    /// the prompt's colour, where it isn't the theme's tertiary (`prompt`)
    prompt: Option<fn(&next_theme::Palette) -> gpui::Rgba>,
    /// dd-files: a secret's value (Swift's SecureField, `masked`): drawn as a dot a character, never copied, cut or
    /// handed to the input method
    masked: bool,
    /// where in the code it was made (`new`'s caller), so the typing sweep can say which input a key leaked from
    born: &'static std::panic::Location<'static>,
}

/// dd-tasks (VEL-149): every text input made, held weakly. The app's typing sweep (typing_sweep.rs) reaches each input
/// from here and checks each place in the code that makes one was swept, so an input added later is in the sweep
/// without anyone listing it.
#[derive(Default)]
struct Made(Vec<gpui::WeakEntity<TextInput>>);
impl gpui::Global for Made {}

/// The text inputs alive now, oldest first.
pub fn made(cx: &App) -> Vec<Entity<TextInput>> {
    cx.try_global::<Made>().map(|m| m.0.iter().filter_map(|w| w.upgrade()).collect()).unwrap_or_default()
}

/// what a masked field draws for each character
const DOT: char = '•';

/// What a key meant for the open suggestion list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Accept,
    Cancel,
}
/// The text changed (typed, pasted, set by `replace_range`; not `set_text`).
pub struct Changed;
/// Esc with no list open.
pub struct Escaped;
/// An image on the clipboard where ⌘V found no text.
pub struct PastedImage(pub Image);
/// Files ⌘V found (copied in Finder), in a box that takes them (`set_file_paste`): nothing was typed.
pub struct PastedFiles(pub Vec<std::path::PathBuf>);
/// Text ⌘V found that would take the box past its `set_paste_limit`: nothing was typed.
pub struct PastedLong(pub String);
impl gpui::EventEmitter<MenuKey> for TextInput {}
impl gpui::EventEmitter<Changed> for TextInput {}
impl gpui::EventEmitter<Escaped> for TextInput {}
impl gpui::EventEmitter<PastedImage> for TextInput {}
impl gpui::EventEmitter<PastedFiles> for TextInput {}
impl gpui::EventEmitter<PastedLong> for TextInput {}

impl TextInput {
    #[track_caller]
    pub fn new(cx: &mut Context<Self>, placeholder: &str) -> Self {
        let born = std::panic::Location::caller();
        let me = cx.weak_entity();
        let made = cx.default_global::<Made>();
        made.0.retain(|w| w.upgrade().is_some());
        made.0.push(me);
        TextInput {
            focus_handle: cx.focus_handle(), content: "".into(), placeholder: placeholder.to_string().into(),
            selected_range: 0..0, selection_reversed: false, marked_range: None,
            layout: vec![], line_height: px(0.), last_bounds: None, last_clip: None, is_selecting: false,
            multiline: false, max_lines: 1, scroll_y: px(0.), goal_x: None, menu_open: false, pass_keys: false,
            file_paste: None, paste_limit: None, plain: false, prompt: None, masked: false, born,
        }
    }

    /// What it shows while empty.
    pub fn placeholder(&self) -> &str {
        &self.placeholder
    }

    /// Where in the code it was made: `new`'s or `multiline`'s caller.
    pub fn born(&self) -> &'static std::panic::Location<'static> {
        self.born
    }

    /// dd-files: a secret's value: a dot for each character, and its words stay in it (no copy, no cut, nothing for
    /// the input method to read). One line.
    pub fn masked(mut self) -> Self {
        self.masked = true;
        self
    }

    pub fn is_masked(&self) -> bool {
        self.masked
    }

    /// EXT-197: an open form's value shown as it's typed, or hidden again.
    pub fn set_masked(&mut self, on: bool, cx: &mut Context<Self>) {
        self.masked = on;
        cx.notify();
    }

    /// What it draws: its words, or a masked field's dots.
    pub fn shown(&self) -> SharedString {
        if self.masked { DOT.to_string().repeat(self.content.chars().count()).into() } else { self.content.clone() }
    }

    /// An offset in its words, in what it draws.
    fn to_shown(&self, offset: usize) -> usize {
        if !self.masked {
            return offset;
        }
        self.content[..offset.min(self.content.len())].chars().count() * DOT.len_utf8()
    }

    /// An offset in what it draws, in its words.
    fn from_shown(&self, offset: usize) -> usize {
        if !self.masked {
            return offset;
        }
        self.content.char_indices().nth(offset / DOT.len_utf8()).map_or(self.content.len(), |(i, _)| i)
    }

    /// Drawn plain, as a SwiftUI `.plain` field: no box of its own, the text in its parent's size, for a parent that
    /// draws the box (the reply box's panel, a sheet's rounded-border field).
    pub fn plain(self) -> Self {
        TextInput { plain: true, ..self }
    }

    /// Its prompt in `color`'s colour for the theme rather than the theme's tertiary: a one-line SwiftUI TextField on a
    /// sheet draws its prompt darker than a text editor's overlaid one (Jump To's, New Thread's Title).
    pub fn prompt(self, color: fn(&next_theme::Palette) -> gpui::Rgba) -> Self {
        TextInput { prompt: Some(color), ..self }
    }

    /// A box that wraps and breaks lines, growing to `max_lines` before it scrolls. Submit doesn't clear it: the
    /// owner does, once it has sent.
    #[track_caller]
    pub fn multiline(cx: &mut Context<Self>, placeholder: &str, max_lines: usize) -> Self {
        TextInput { multiline: true, max_lines: max_lines.max(1), ..Self::new(cx, placeholder) }
    }

    pub fn set_placeholder(&mut self, text: &str, cx: &mut Context<Self>) {
        self.placeholder = text.to_string().into();
        cx.notify();
    }

    /// MB-1225: a paste that would leave more than `limit` characters here is its owner's to take (`PastedLong`).
    pub fn set_paste_limit(&mut self, limit: usize) {
        self.paste_limit = Some(limit);
    }

    /// While a list of suggestions shows, ↑ ↓ Tab Return and Esc go to it (as `MenuKey` events).
    pub fn set_menu_open(&mut self, open: bool) {
        self.menu_open = open;
    }

    /// While on, ⌫ ⌦ ← → ↑ ↓ don't edit or move the cursor: they go on to the key listeners above, as key presses (a
    /// list's ↑ ↓ still go to it). GPUI runs a key's binding before any key listener, so the reply box's vim keys turn
    /// this on in normal and visual mode to have them.
    pub fn set_pass_keys(&mut self, on: bool) {
        self.pass_keys = on;
    }

    /// ⌘V asks `read` for files first (`pasteboard::file_paths`: those copied in Finder, which also puts their names
    /// there as text) and says `PastedFiles` when it finds some, typing nothing. None: ⌘V is text and images only.
    pub fn set_file_paste(&mut self, read: Option<fn() -> Vec<std::path::PathBuf>>) {
        self.file_paste = read;
    }

    pub fn cursor(&self) -> usize {
        self.cursor_offset()
    }

    pub fn selection(&self) -> Range<usize> {
        self.selected_range.clone()
    }

    /// Selects a byte range (clamped to the text, on char boundaries), the cursor at its end: the reply box's vim keys
    /// put normal mode's block here.
    pub fn select(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let fit = |i: usize| {
            let mut i = i.min(self.content.len());
            while !self.content.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        let (a, b) = (fit(range.start), fit(range.end));
        self.selected_range = a.min(b)..a.max(b);
        self.selection_reversed = false;
        self.goal_x = None;
        cx.notify();
    }

    pub fn is_composing(&self) -> bool {
        self.marked_range.is_some()
    }

    /// Replaces a byte range (the @word being completed), the cursor after it. Says it changed.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        let range = range.start.min(self.content.len())..range.end.min(self.content.len());
        self.content = (self.content[..range.start].to_owned() + text + &self.content[range.end..]).into();
        let at = range.start + text.len();
        self.selected_range = at..at;
        self.selection_reversed = false;
        self.marked_range = None;
        self.goal_x = None;
        cx.emit(Changed);
        cx.notify();
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        if self.multiline && self.marked_range.is_none() {
            self.replace_text_in_range(None, "\n", window, cx);
        }
    }

    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu_open {
            cx.emit(MenuKey::Accept);
        } else {
            cx.propagate();
        }
    }

    fn escape(&mut self, _: &Escape, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return; // Esc belongs to the IME's candidate window
        }
        if self.menu_open {
            cx.emit(MenuKey::Cancel);
        } else {
            cx.emit(Escaped);
        }
    }

    fn position_of(&self, offset: usize) -> Option<Point<Pixels>> {
        position_in(&self.layout, self.line_height, self.to_shown(offset))
    }

    fn offset_at(&self, p: Point<Pixels>) -> usize {
        self.from_shown(offset_in(&self.layout, self.line_height, p))
    }

    fn vertical(&mut self, dir: f32, extend: bool, cx: &mut Context<Self>) {
        let Some(pos) = self.position_of(self.cursor_offset()) else { return };
        let x = *self.goal_x.get_or_insert(pos.x);
        let target = point(x, pos.y + self.line_height * dir + self.line_height * 0.5);
        let to = if target.y < px(0.) { 0 } else { self.offset_at(target) };
        let keep = self.goal_x;
        if extend { self.select_to(to, cx) } else { self.move_to(to, cx) }
        self.goal_x = keep;
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu_open { cx.emit(MenuKey::Up); } else if self.multiline && !self.pass_keys { self.vertical(-1., false, cx) } else { cx.propagate() }
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.menu_open { cx.emit(MenuKey::Down); } else if self.multiline && !self.pass_keys { self.vertical(1., false, cx) } else { cx.propagate() }
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline { self.vertical(-1., true, cx) }
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        if self.multiline { self.vertical(1., true, cx) }
    }

    /// the start and end of the line the cursor is on (a logical line: between newlines)
    fn line_bounds(&self, offset: usize) -> Range<usize> {
        let start = self.content[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let end = self.content[offset..].find('\n').map(|i| offset + i).unwrap_or(self.content.len());
        start..end
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.pass_keys {
            return cx.propagate();
        }
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), cx);
        } else {
            self.move_to(self.selected_range.start, cx)
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.pass_keys {
            return cx.propagate();
        }
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), cx);
        } else {
            self.move_to(self.selected_range.end, cx)
        }
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, cx);
        self.select_to(self.content.len(), cx)
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_bounds(self.cursor_offset()).start, cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_bounds(self.cursor_offset()).end, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.pass_keys {
            return cx.propagate();
        }
        if self.selected_range.is_empty() {
            self.select_to(self.previous_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.pass_keys {
            return cx.propagate();
        }
        if self.selected_range.is_empty() {
            self.select_to(self.next_boundary(self.cursor_offset()), cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.focus(&self.focus_handle);

        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), cx);
        }
    }

    /// what Return does (the send key), for callers that aren't a key press
    pub fn dispatch_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit(&Submit, window, cx)
    }

    fn submit(&mut self, _: &Submit, _: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_some() {
            return; // Return confirms the IME's candidate: it must not send
        }
        if self.menu_open {
            cx.emit(MenuKey::Accept);
            return;
        }
        if self.multiline {
            cx.emit(Submitted(self.content.to_string()));
            return;
        }
        if self.content.is_empty() { return; }
        let t = self.content.to_string();
        self.reset();
        cx.emit(Submitted(t));
        cx.notify();
    }

    fn show_character_palette(
        &mut self,
        _: &ShowCharacterPalette,
        window: &mut Window,
        _: &mut Context<Self>,
    ) {
        window.show_character_palette();
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(read) = self.file_paste {
            let files = read();
            if !files.is_empty() {
                cx.emit(PastedFiles(files));
                return;
            }
        }
        let Some(item) = cx.read_from_clipboard() else { return };
        if let Some(text) = item.text() {
            let text = if self.multiline { text.replace("\r\n", "\n").replace('\r', "\n") } else { text.replace("\r\n", " ").replace(['\r', '\n'], " ") };
            let stays = self.content.chars().count() - self.content[self.selected_range.clone()].chars().count();
            if self.paste_limit.is_some_and(|most| stays + text.chars().count() > most) {
                cx.emit(PastedLong(text));
                return;
            }
            self.replace_text_in_range(None, &text, window, cx);
        } else if self.multiline {
            for e in item.entries() {
                if let ClipboardEntry::Image(img) = e {
                    cx.emit(PastedImage(img.clone()));
                }
            }
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }
    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() && !self.masked {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        self.goal_x = None;
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds.as_ref() else { return 0 };
        self.offset_at(point(position.x - bounds.left(), position.y - bounds.top() + self.scroll_y))
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset
        } else {
            self.selected_range.end = offset
        };
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.goal_x = None;
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;

        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }

        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;

        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }

        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }

    pub fn value(&self) -> &str {
        &self.content
    }

    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_bounds
    }

    /// Where it could be seen when last drawn: the area its scrolling parents (a pane's body, a sheet's page) leave it.
    /// A box scrolled out of that area is still drawn, at `bounds`, but can't be seen or clicked there.
    pub fn shown_in(&self) -> Option<Bounds<Pixels>> {
        self.last_clip
    }

    /// Forgets where it was last drawn, so `bounds` says only where a frame after this draws it (none if none does): a
    /// test's way to tell the inputs on screen now from those drawn once and since covered or put away.
    pub fn forget_bounds(&mut self) {
        self.last_bounds = None;
        self.last_clip = None;
    }

    pub fn set_text(&mut self, text: &str, cx: &mut Context<Self>) {
        self.content = text.to_string().into();
        self.selected_range = self.content.len()..self.content.len();
        self.marked_range = None;
        self.goal_x = None;
        cx.notify();
    }

    fn reset(&mut self) {
        self.content = "".into();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.layout.clear();
        self.scroll_y = px(0.);
        self.last_bounds = None;
        self.last_clip = None;
        self.is_selecting = false;
    }
}

pub struct Submitted(pub String);
impl gpui::EventEmitter<Submitted> for TextInput {}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        // a secret's words aren't the input method's to read
        if self.masked {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {
        self.marked_range = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.goal_x = None;
        self.marked_range.take();
        cx.emit(Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        self.selected_range = new_selected_range_utf16
            .as_ref()
            .map(|range_utf16| self.range_from_utf16(range_utf16))
            .map(|new_range| new_range.start + range.start..new_range.end + range.end)
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.goal_x = None;
        cx.emit(Changed);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        // where the IME puts its candidate window: under the range's first line
        let range = self.range_from_utf16(&range_utf16);
        let a = self.position_of(range.start)?;
        let b = self.position_of(range.end)?;
        let top = bounds.top() + a.y - self.scroll_y;
        let right = if b.y == a.y { b.x } else { a.x + px(1.) };
        Some(Bounds::from_corners(
            point(bounds.left() + a.x, top),
            point(bounds.left() + right.max(a.x), top + self.line_height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let bounds = self.last_bounds?;
        let local = bounds.localize(&point)?;
        let utf8_index = self.offset_at(gpui::point(local.x, local.y + self.scroll_y));
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    lines: Vec<(usize, WrappedLine)>,
    placeholder: Vec<(usize, WrappedLine)>,
    cursor: Option<PaintQuad>,
    selection: Vec<PaintQuad>,
    scroll_y: Pixels,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

type Laid = Vec<(usize, WrappedLine)>;

/// Shapes `text` (newlines break lines, a width wraps them) and says where each logical line starts.
fn shape(window: &Window, text: SharedString, runs: &[TextRun], size: Pixels, wrap: Option<Pixels>) -> Laid {
    let lines = window.text_system().shape_text(text, size, runs, wrap, None).unwrap_or_default();
    let mut start = 0;
    lines
        .into_iter()
        .map(|l| {
            let at = start;
            start += l.len() + 1;
            (at, l)
        })
        .collect()
}

fn runs_for(text: &str, marked: Option<&Range<usize>>, style: &gpui::TextStyle, color: gpui::Hsla) -> Vec<TextRun> {
    let run = TextRun { len: text.len(), font: style.font(), color, background_color: None, underline: None, strikethrough: None };
    match marked {
        Some(m) if m.end <= text.len() => vec![
            TextRun { len: m.start, ..run.clone() },
            TextRun {
                len: m.end - m.start,
                underline: Some(UnderlineStyle { color: Some(run.color), thickness: px(1.0), wavy: false }),
                ..run.clone()
            },
            TextRun { len: text.len() - m.end, ..run },
        ]
        .into_iter()
        .filter(|r| r.len > 0)
        .collect(),
        _ => vec![run],
    }
}

fn height_of(lines: &Laid, lh: Pixels) -> Pixels {
    lines.iter().fold(px(0.), |h, (_, l)| h + l.size(lh).height)
}

/// where an offset sits in a layout, relative to its top-left
fn position_in(lines: &Laid, lh: Pixels, offset: usize) -> Option<Point<Pixels>> {
    let mut y = px(0.);
    for (start, line) in lines {
        if offset >= *start && offset <= start + line.len() {
            let p = line.position_for_index(offset - start, lh)?;
            return Some(point(p.x, y + p.y));
        }
        y += line.size(lh).height;
    }
    None
}

/// the offset nearest a point relative to a layout's top-left (past the end: the end)
fn offset_in(lines: &Laid, lh: Pixels, p: Point<Pixels>) -> usize {
    let mut y = px(0.);
    let mut end = 0;
    for (start, line) in lines {
        let h = line.size(lh).height;
        end = start + line.len();
        if p.y < y + h {
            let i = line.closest_index_for_position(point(p.x, (p.y - y).max(px(0.))), lh);
            return start + i.unwrap_or_else(|e| e);
        }
        y += h;
    }
    end
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let input = self.input.read(cx);
        let lh = window.line_height();
        let (multiline, max_lines) = (input.multiline, input.max_lines);
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        if !multiline {
            style.size.height = lh.into();
            return (window.request_layout(style, [], cx), ());
        }
        // the height is the lines it wraps to at the width it's given, up to max_lines
        let text = input.content.clone();
        let marked = input.marked_range.clone();
        let ts = window.text_style();
        let font_size = ts.font_size.to_pixels(window.rem_size());
        let id = window.request_measured_layout(style, move |known, available, window, _| {
            let width = known.width.or(match available.width {
                gpui::AvailableSpace::Definite(w) => Some(w),
                _ => None,
            });
            let runs = runs_for(&text, marked.as_ref(), &ts, ts.color);
            let lines = shape(window, text.clone(), &runs, font_size, width);
            let rows = lines.iter().map(|(_, l)| l.wrap_boundaries().len() + 1).sum::<usize>().max(1).min(max_lines);
            gpui::Size { width: width.unwrap_or(px(0.)), height: lh * rows as f32 }
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let p = next_theme::palette(cx);
        // a masked field lays out its dots, its offsets in them (dd-files)
        let content = input.shown();
        let selected = input.to_shown(input.selected_range.start)..input.to_shown(input.selected_range.end);
        let cursor = input.to_shown(input.cursor_offset());
        let marked = input.marked_range.clone().map(|r| input.to_shown(r.start)..input.to_shown(r.end));
        let multiline = input.multiline;
        let scroll_before = input.scroll_y;
        let placeholder_text = input.placeholder.clone();
        let style = window.text_style();
        let lh = window.line_height();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let wrap = multiline.then_some(bounds.size.width);

        let runs = runs_for(&content, marked.as_ref(), &style, style.color);
        let lines = shape(window, content.clone(), &runs, font_size, wrap);
        let placeholder = if content.is_empty() {
            // placeholderTextColor: the theme's tertiary text, as a Swift field's prompt
            let runs = runs_for(&placeholder_text, None, &style, gpui::Hsla::from(input.prompt.map_or(p.faint, |f| f(p))));
            shape(window, placeholder_text, &runs, font_size, wrap)
        } else {
            vec![]
        };

        // keep the cursor in view when there are more lines than the box shows
        let total = height_of(&lines, lh);
        let mut scroll_y = scroll_before;
        if let Some(c) = position_in(&lines, lh, cursor) {
            if c.y < scroll_y {
                scroll_y = c.y;
            } else if c.y + lh > scroll_y + bounds.size.height {
                scroll_y = c.y + lh - bounds.size.height;
            }
        }
        scroll_y = scroll_y.min((total - bounds.size.height).max(px(0.))).max(px(0.));
        let top = bounds.top() - scroll_y;

        let hi = gpui::Hsla::from(p.highlight);
        let mut selection = vec![];
        let cursor_quad = if selected.is_empty() {
            position_in(&lines, lh, cursor).map(|c| {
                fill(Bounds::new(point(bounds.left() + c.x, top + c.y), size(px(2.), lh)), hi)
            })
        } else {
            let tint = gpui::Rgba { a: 0.3, ..p.highlight };
            let mut y = px(0.);
            for (start, line) in &lines {
                let len = line.len();
                let rows = line.wrap_boundaries().len() + 1;
                let un = &line.unwrapped_layout;
                for r in 0..rows {
                    let mid = lh * r as f32 + lh * 0.5;
                    let row_start = if r == 0 { 0 } else { line.closest_index_for_position(point(px(0.), mid), lh).unwrap_or_else(|e| e) };
                    let row_end = if r + 1 == rows { len } else { line.closest_index_for_position(point(px(1e6), mid), lh).unwrap_or_else(|e| e) };
                    let s = selected.start.saturating_sub(*start).clamp(row_start, row_end);
                    let e = selected.end.saturating_sub(*start).clamp(row_start, row_end);
                    // a selection that runs on past this line's end takes its newline too: a stub after the text
                    let newline = r + 1 == rows && selected.start <= start + len && selected.end > start + len;
                    if s < e || newline {
                        let x0 = un.x_for_index(s) - un.x_for_index(row_start);
                        let x1 = un.x_for_index(e) - un.x_for_index(row_start) + if newline { px(5.) } else { px(0.) };
                        let ry = y + lh * r as f32;
                        selection.push(fill(
                            Bounds::from_corners(point(bounds.left() + x0, top + ry), point(bounds.left() + x1, top + ry + lh)),
                            tint,
                        ));
                    }
                }
                y += line.size(lh).height;
            }
            None
        };
        PrepaintState { lines, placeholder, cursor: cursor_quad, selection, scroll_y }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx);
        let lh = window.line_height();
        let focused = focus_handle.is_focused(window);
        let cursor = prepaint.cursor.take();
        let selection = std::mem::take(&mut prepaint.selection);
        let scroll_y = prepaint.scroll_y;
        let clip = window.content_mask().bounds;
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for q in selection {
                window.paint_quad(q);
            }
            let shown = if prepaint.placeholder.is_empty() { &prepaint.lines } else { &prepaint.placeholder };
            let mut y = bounds.top() - scroll_y;
            for (_, line) in shown {
                let _ = line.paint(point(bounds.left(), y), lh, TextAlign::Left, Some(bounds), window, cx);
                y += line.size(lh).height;
            }
            // no caret in a window that isn't key, as AppKit's fields (Mail, Finder): the keys come back with the window
            if focused && window.is_window_active() && let Some(c) = cursor {
                window.paint_quad(c);
            }
        });
        let lines = std::mem::take(&mut prepaint.lines);
        self.input.update(cx, |input, _cx| {
            input.layout = lines;
            input.line_height = lh;
            input.scroll_y = scroll_y;
            input.last_bounds = Some(bounds);
            input.last_clip = Some(clip);
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .w_full()
            .key_context("TextInput")
            .track_focus(&self.focus_handle(cx))
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::show_character_palette))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .when(!self.plain, |d| d.line_height(rems(1.5)).text_size(rems(0.9)))
            .child(
                div()
                    .w_full()
                    .when(!self.plain, |d| {
                        d.px_2()
                            .py(rems(0.25))
                            .rounded_md()
                            .border_1()
                            .border_color(next_theme::palette(cx).edge)
                            .bg(next_theme::palette(cx).surface)
                    })
                    .child(TextElement { input: cx.entity() }),
            )
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    fn input(cx: &mut TestAppContext) -> (gpui::WindowHandle<TextInput>, Entity<TextInput>) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let w = cx.add_window(|_, cx| TextInput::new(cx, "Reply..."));
        let e = w.root(cx).unwrap();
        (w, e)
    }

    /// dd-files: a masked field (a secret's value) draws a dot a character, its offsets kept apart from the dots'; its
    /// words aren't copied, cut or read by the input method, and its value is still its words.
    #[gpui::test]
    fn a_masked_field_draws_dots_and_keeps_its_words_to_itself(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let w = cx.add_window(|_, cx| TextInput::new(cx, "Value").masked());
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "ab日", win, cx);
            assert_eq!((t.value(), t.shown().as_ref()), ("ab日", "•••"));
            // a, b and 日 at 0, 1 and 2..5; their dots at 0, 3 and 6..9
            assert_eq!((t.to_shown(2), t.to_shown(5)), (6, 9));
            assert_eq!((t.from_shown(6), t.from_shown(9), t.from_shown(4)), (2, 5, 1));
            assert_eq!(t.text_for_range(0..3, &mut None, win, cx), None, "nothing for the input method to read");
            cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
            t.selected_range = 0..5;
            t.copy(&Copy, win, cx);
            t.cut(&Cut, win, cx);
            assert_eq!(t.value(), "ab日", "not cut");
        })
        .unwrap();
        let clip = cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
        assert_eq!(clip.as_deref(), Some("before"), "not copied");
    }

    #[gpui::test]
    fn ime_japanese_marked_then_commit(cx: &mut TestAppContext) {
        let (w, e) = input(cx);
        w.update(cx, |t, win, cx| {
            // typing "nihon": the IME marks the kana as it goes, then converts, then commits
            t.replace_and_mark_text_in_range(None, "に", Some(1..1), win, cx);
            assert_eq!(t.marked_text_range(win, cx), Some(0..1));
            t.replace_and_mark_text_in_range(None, "にほん", Some(3..3), win, cx);
            assert_eq!(t.marked_text_range(win, cx), Some(0..3));
            t.replace_and_mark_text_in_range(None, "日本", Some(2..2), win, cx);
            assert_eq!(t.content, "日本");
            assert_eq!(t.marked_text_range(win, cx), Some(0..2));
            t.replace_text_in_range(None, "日本", win, cx); // commit
            assert_eq!(t.marked_text_range(win, cx), None);
            assert_eq!(t.content, "日本");
            assert_eq!(t.selected_range, 6..6); // utf-8 bytes
            assert_eq!(t.selected_text_range(false, win, cx).unwrap().range, 2..2); // utf-16 units
        }).unwrap();
        e.read_with(cx, |t, _| assert_eq!(t.content, "日本"));
    }

    #[gpui::test]
    fn ime_chinese_pinyin_candidate_commit_after_text(cx: &mut TestAppContext) {
        let (w, _) = input(cx);
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "abc ", win, cx);
            t.replace_and_mark_text_in_range(None, "ni", Some(2..2), win, cx);
            assert_eq!(t.marked_text_range(win, cx), Some(4..6));
            t.replace_and_mark_text_in_range(None, "nihao", Some(5..5), win, cx);
            t.replace_text_in_range(None, "你好", win, cx);
            assert_eq!(t.content, "abc 你好");
            assert_eq!(t.marked_text_range(win, cx), None);
            // composing, then cancelled (empty marked text) removes the composition
            t.replace_and_mark_text_in_range(None, "wo", Some(2..2), win, cx);
            t.replace_and_mark_text_in_range(None, "", None, win, cx);
            assert_eq!(t.content, "abc 你好");
            assert_eq!(t.marked_text_range(win, cx), None);
        }).unwrap();
    }

    #[gpui::test]
    fn ime_replace_range_in_utf16(cx: &mut TestAppContext) {
        let (w, _) = input(cx);
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "a日本b", win, cx);
            // UTF-16 range 1..3 is the two kanji
            assert_eq!(t.text_for_range(1..3, &mut None, win, cx).as_deref(), Some("日本"));
            t.replace_text_in_range(Some(1..3), "語", win, cx);
            assert_eq!(t.content, "a語b");
        }).unwrap();
    }

    #[gpui::test]
    fn selection_and_copy(cx: &mut TestAppContext) {
        let (w, _) = input(cx);
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "hello 日本語", win, cx);
            t.select_all(&SelectAll, win, cx);
            assert_eq!(t.selected_range, 0..t.content.len());
            t.copy(&Copy, win, cx);
            assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("hello 日本語"));
            t.home(&Home, win, cx);
            t.select_right(&SelectRight, win, cx);
            t.select_right(&SelectRight, win, cx);
            assert_eq!(t.selected_range, 0..2);
            t.copy(&Copy, win, cx);
            assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("he"));
            // selection across a multi-byte character moves by whole characters
            t.end(&End, win, cx);
            t.select_left(&SelectLeft, win, cx);
            assert_eq!(&t.content[t.selected_range.clone()], "語");
            t.cut(&Cut, win, cx);
            assert_eq!(t.content, "hello 日本");
            t.paste(&Paste, win, cx);
            assert_eq!(t.content, "hello 日本語");
        }).unwrap();
    }

    #[gpui::test]
    fn submit_ignored_while_composing(cx: &mut TestAppContext) {
        let (w, e) = input(cx);
        w.update(cx, |t, win, cx| {
            t.replace_and_mark_text_in_range(None, "にほん", Some(3..3), win, cx);
            t.submit(&Submit, win, cx);
            assert_eq!(t.content, "にほん"); // Enter confirms the IME candidate, it must not send
            t.replace_text_in_range(None, "日本", win, cx);
            t.submit(&Submit, win, cx);
            assert_eq!(t.content, "");
        }).unwrap();
        let _ = e;
    }

    fn multi(cx: &mut TestAppContext) -> (gpui::WindowHandle<TextInput>, Entity<TextInput>) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let w = cx.add_window(|_, cx| TextInput::multiline(cx, "Reply", 10));
        let e = w.root(cx).unwrap();
        (w, e)
    }

    #[gpui::test]
    fn newline_breaks_the_line_where_the_caret_is(cx: &mut TestAppContext) {
        let (w, _) = multi(cx);
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "onetwo", win, cx);
            t.left(&Left, win, cx);
            t.left(&Left, win, cx);
            t.left(&Left, win, cx);
            t.newline(&Newline, win, cx);
            assert_eq!(t.content, "one\ntwo");
            assert_eq!(t.selected_range, 4..4);
            // Home and End are the line's, not the text's
            t.end(&End, win, cx);
            assert_eq!(t.selected_range, 7..7);
            t.home(&Home, win, cx);
            assert_eq!(t.selected_range, 4..4);
            t.left(&Left, win, cx);
            t.home(&Home, win, cx);
            assert_eq!(t.selected_range, 0..0);
        })
        .unwrap();
    }

    #[gpui::test]
    fn a_single_line_input_ignores_newline_and_sends_and_clears(cx: &mut TestAppContext) {
        let (w, _) = input(cx);
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "hi", win, cx);
            t.newline(&Newline, win, cx);
            assert_eq!(t.content, "hi");
        })
        .unwrap();
    }

    #[gpui::test]
    fn multiline_submit_keeps_the_text_for_its_owner_to_clear(cx: &mut TestAppContext) {
        let (w, e) = multi(cx);
        let sent = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let s2 = sent.clone();
        let _sub = cx.update(|cx| cx.subscribe(&e, move |_, ev: &Submitted, _| s2.borrow_mut().push(ev.0.clone())));
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "a\nb", win, cx);
            t.submit(&Submit, win, cx);
            assert_eq!(t.content, "a\nb");
        })
        .unwrap();
        assert_eq!(*sent.borrow(), ["a\nb"]);
    }

    #[gpui::test]
    fn the_open_menu_takes_the_keys(cx: &mut TestAppContext) {
        let (w, e) = multi(cx);
        let keys = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
        let k2 = keys.clone();
        let _sub = cx.update(|cx| cx.subscribe(&e, move |_, ev: &MenuKey, _| k2.borrow_mut().push(*ev)));
        let sent = std::rc::Rc::new(std::cell::RefCell::new(0));
        let s2 = sent.clone();
        let _sub2 = cx.update(|cx| cx.subscribe(&e, move |_, _: &Submitted, _| *s2.borrow_mut() += 1));
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "@s", win, cx);
            t.set_menu_open(true);
            t.up(&Up, win, cx);
            t.down(&Down, win, cx);
            t.tab(&Tab, win, cx);
            t.submit(&Submit, win, cx);
            t.escape(&Escape, win, cx);
            t.set_menu_open(false);
            t.submit(&Submit, win, cx);
        })
        .unwrap();
        assert_eq!(*keys.borrow(), [MenuKey::Up, MenuKey::Down, MenuKey::Accept, MenuKey::Accept, MenuKey::Cancel]);
        assert_eq!(*sent.borrow(), 1, "Return sends once the list is closed");
    }

    #[gpui::test]
    fn escape_belongs_to_the_ime_while_composing(cx: &mut TestAppContext) {
        let (w, e) = multi(cx);
        let n = std::rc::Rc::new(std::cell::RefCell::new(0));
        let n2 = n.clone();
        let _sub = cx.update(|cx| cx.subscribe(&e, move |_, _: &Escaped, _| *n2.borrow_mut() += 1));
        w.update(cx, |t, win, cx| {
            t.replace_and_mark_text_in_range(None, "に", Some(1..1), win, cx);
            t.escape(&Escape, win, cx);
        })
        .unwrap();
        assert_eq!(*n.borrow(), 0);
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "に", win, cx);
            t.escape(&Escape, win, cx);
        })
        .unwrap();
        assert_eq!(*n.borrow(), 1);
    }

    #[gpui::test]
    fn paste_keeps_newlines_in_a_multiline_box_and_flattens_them_in_a_single_line_one(cx: &mut TestAppContext) {
        let (w, _) = multi(cx);
        cx.write_to_clipboard(ClipboardItem::new_string("a\r\nb\nc".into()));
        w.update(cx, |t, win, cx| {
            t.paste(&Paste, win, cx);
            assert_eq!(t.content, "a\nb\nc");
        })
        .unwrap();
        let (w, _) = input(cx);
        w.update(cx, |t, win, cx| {
            t.paste(&Paste, win, cx);
            assert_eq!(t.content, "a b c");
        })
        .unwrap();
    }

    #[gpui::test]
    fn an_image_on_the_clipboard_is_announced_not_typed(cx: &mut TestAppContext) {
        let (w, e) = multi(cx);
        let got = std::rc::Rc::new(std::cell::RefCell::new(0));
        let g2 = got.clone();
        let _sub = cx.update(|cx| cx.subscribe(&e, move |_, ev: &PastedImage, _| *g2.borrow_mut() += ev.0.bytes.len()));
        cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(gpui::ImageFormat::Png, vec![9; 7])));
        w.update(cx, |t, win, cx| {
            t.paste(&Paste, win, cx);
            assert_eq!(t.content, "");
        })
        .unwrap();
        assert_eq!(*got.borrow(), 7);
    }

    #[gpui::test]
    fn ime_marked_text_works_on_a_second_line(cx: &mut TestAppContext) {
        let (w, _) = multi(cx);
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "abc\n", win, cx);
            t.replace_and_mark_text_in_range(None, "ni", Some(2..2), win, cx);
            assert_eq!(t.marked_text_range(win, cx), Some(4..6));
            t.replace_text_in_range(None, "你", win, cx);
            assert_eq!(t.content, "abc\n你");
            assert_eq!(t.marked_text_range(win, cx), None);
        })
        .unwrap();
    }

    #[gpui::test]
    fn replace_range_completes_a_word_and_says_it_changed(cx: &mut TestAppContext) {
        let (w, e) = multi(cx);
        let n = std::rc::Rc::new(std::cell::RefCell::new(0));
        let n2 = n.clone();
        let _sub = cx.update(|cx| cx.subscribe(&e, move |_, _: &Changed, _| *n2.borrow_mut() += 1));
        w.update(cx, |t, win, cx| {
            t.replace_text_in_range(None, "hi @s", win, cx);
            t.replace_range(3..5, "@scene ", cx);
            assert_eq!(t.content, "hi @scene ");
            assert_eq!(t.selected_range, 10..10);
        })
        .unwrap();
        assert_eq!(*n.borrow(), 2);
    }

    #[gpui::test]
    fn arrow_keys_move_between_wrapped_and_broken_lines(cx: &mut TestAppContext) {
        cx.update(|cx| next_theme::install(cx, "night"));
        let (e, vcx) = cx.add_window_view(|_, cx| TextInput::multiline(cx, "Reply", 10));
        e.update_in(vcx, |t, win, cx| t.replace_text_in_range(None, "first line\nsecond\nthird one", win, cx));
        vcx.draw(point(px(0.), px(0.)), size(px(400.), px(300.)), |_, _| div().w(px(400.)).child(e.clone()));
        e.update_in(vcx, |t, win, cx| {
            assert!(t.layout.len() == 3, "three logical lines laid out");
            t.end(&End, win, cx); // end of "third one"
            t.up(&Up, win, cx);
            let (start, end) = (t.line_bounds(t.cursor_offset()).start, t.line_bounds(t.cursor_offset()).end);
            assert_eq!(&t.content[start..end], "second", "↑ went to the line above");
            t.up(&Up, win, cx);
            assert_eq!(t.line_bounds(t.cursor_offset()).start, 0, "and again to the first");
            t.up(&Up, win, cx);
            assert_eq!(t.cursor_offset(), 0, "↑ on the first line goes to the start");
            t.down(&Down, win, cx);
            t.down(&Down, win, cx);
            t.down(&Down, win, cx);
            assert_eq!(t.cursor_offset(), t.content.len(), "↓ on the last goes to the end");
            // shift-↑ selects up to the same x on the line above
            t.select_up(&SelectUp, win, cx);
            assert!(!t.selected_range.is_empty() && t.selected_range.end == t.content.len());
        });
    }
}
