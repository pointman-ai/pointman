//! Ghostty's view in a GPUI window: an NSView of ours that Ghostty draws into (its renderer puts its own layer on it)
//! and that feeds Ghostty its keys and mouse, inside a clipping view, both subviews of GPUI's view. GPUI's element
//! places them where it laid the pane out, every frame it paints (`Host::place`).
//!
//! What GPUI can't do for a native view, and how this does it:
//!   - focus: GPUI's focus is the truth. The pane's `FocusHandle` focused → this view is AppKit's first responder
//!     (`Host::take_keys`); it blurred → GPUI's view is again (`Host::give_back`). A click in the terminal makes the
//!     view first responder and says so (`Event::Focused`), and the pane focuses its handle.
//!   - ⌘ keys: AppKit asks the window's views for key equivalents before the first responder gets a key down, and
//!     GPUI's view answers for its keymap without asking its subviews: the app's ⌘ keys and menus act with the
//!     terminal focused, and a ⌘ key nobody binds comes back here (copy, paste, select all: Ghostty's keybinds).
//!   - overlays: a native view is above everything GPUI draws. A GPUI element over the terminal says where it is
//!     (`cover`), and the clipping view's layer is masked there, so what GPUI drew under shows through; clicks there
//!     pass through to GPUI too (`hitTest:`).
#![allow(unused_unsafe)]

use std::cell::{Cell, RefCell};
use std::ffi::{CString, c_char, c_void};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};

use futures::channel::mpsc::UnboundedSender;
use gpui::{Bounds, Pixels, px};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSEvent, NSEventModifierFlags, NSEventPhase, NSPasteboard, NSPasteboardTypeString, NSResponder, NSTextInputClient, NSView,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{NSArray, NSAttributedString, NSAttributedStringKey, NSNotFound, NSRange, NSString};
use objc2_quartz_core::{CAShapeLayer, kCAFillRuleEvenOdd};

use crate::engine;
use crate::ghostty as g;

/// What the terminal tells its pane, on the main thread.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// it became AppKit's first responder (a click), or stopped being it
    Focused(bool),
    Title(String),
    Pwd(String),
    /// one cell, in pixels
    Cell(u32, u32),
    /// the grid Ghostty reflowed to: columns, rows
    Grid(u16, u16),
    Bell,
    Url(String),
    /// the program on the other end has gone (its exit code)
    Exited(i32),
    /// a key went to Ghostty (for the self-test's count)
    Key { keycode: u16, text: String, mods: u32 },
    /// the node's word on who may read or type in it (the board's stream's, not Ghostty's)
    Driver(Option<next_board::TermDriver>),
}

/// Where Ghostty's bytes go and come from: a local pty here (pty.rs), the node's stream in the app.
pub trait Io: Send + Sync {
    /// what the terminal sends: keys, pastes, its answers to the program's queries (Ghostty's IO thread)
    fn write(&self, bytes: &[u8]);
    /// the grid it reflowed to (Ghostty's IO thread)
    fn resize(&self, cols: u16, rows: u16, width_px: u32, height_px: u32);
}

/// A surface's callbacks, its userdata: they outlive it (the `Host` frees the surface first).
pub struct Callbacks {
    tx: Mutex<UnboundedSender<Event>>,
    surface: Arc<AtomicPtr<c_void>>,
}

impl Callbacks {
    fn send(&self, e: Event) {
        let _ = self.tx.lock().unwrap().unbounded_send(e);
    }

    fn surface(&self) -> g::Surface {
        self.surface.load(Ordering::Acquire)
    }

    pub(crate) fn action(&self, a: &g::Action) -> bool {
        unsafe {
            match a.tag {
                g::ACTION_SET_TITLE => self.send(Event::Title(engine::cstr(a.union.set_title))),
                g::ACTION_PWD => self.send(Event::Pwd(engine::cstr(a.union.pwd))),
                g::ACTION_CELL_SIZE => self.send(Event::Cell(a.union.cell_size[0], a.union.cell_size[1])),
                g::ACTION_RING_BELL => self.send(Event::Bell),
                g::ACTION_OPEN_URL => {
                    let u = a.union.open_url;
                    let bytes = std::slice::from_raw_parts(u.url as *const u8, u.len);
                    self.send(Event::Url(String::from_utf8_lossy(bytes).into_owned()));
                }
                // the exit we told it (host-managed: the pty's end is the pane's word for it, Event::Exited)
                g::ACTION_SHOW_CHILD_EXITED | g::ACTION_RENDER | g::ACTION_MOUSE_SHAPE => {}
                _ => return false,
            }
        }
        true
    }
}

/// how often AppKit asked the terminal's view for a key equivalent (the self-test's)
pub static KEY_EQUIVALENTS_HERE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

thread_local! {
    /// every live surface, for a new look
    static SURFACES: RefCell<Vec<g::Surface>> = const { RefCell::new(vec![]) };
    /// every host, for the frame's sweep: one that wasn't placed in a frame is hidden
    static HOSTS: RefCell<Vec<std::rc::Weak<Host>>> = const { RefCell::new(vec![]) };
    /// the frame the window is drawing (`sweep` ends one)
    static FRAME: Cell<u64> = const { Cell::new(0) };
}

/// Ends a frame of `parent`'s window (GPUI's view): every terminal there that this frame didn't place is hidden, and
/// gives back the keys, as a pane that isn't drawn isn't there. The window's shell calls it once a frame, last.
pub fn sweep(parent: &NSView) {
    let frame = FRAME.with(|f| f.get());
    let hosts: Vec<std::rc::Rc<Host>> = HOSTS.with(|h| {
        let mut h = h.borrow_mut();
        h.retain(|w| w.strong_count() > 0);
        h.iter().filter_map(|w| w.upgrade()).collect()
    });
    for host in hosts {
        let here = host.gpui_view.borrow().as_ref().is_some_and(|v| std::ptr::eq(&**v as *const NSView, parent as *const NSView));
        if here && host.drawn.get() != frame {
            host.hide();
        }
    }
    keys_to_a_view(parent);
    FRAME.with(|f| f.set(frame + 1));
}

/// A window whose first responder is no view (the window itself, as AppKit leaves it when the view with the keys is
/// taken off it) gives them to GPUI's view: else no key reaches the app until it's reopened.
fn keys_to_a_view(parent: &NSView) {
    let Some(w) = parent.window() else { return };
    if w.firstResponder().is_none_or(|r| !responder_is_view(&r)) {
        w.makeFirstResponder(Some(parent));
    }
}

fn responder_is_view(r: &NSResponder) -> bool {
    let o: &AnyObject = r.as_ref();
    o.downcast_ref::<NSView>().is_some()
}

pub fn each_surface(mut f: impl FnMut(g::Surface)) {
    SURFACES.with(|s| s.borrow().iter().for_each(|s| f(*s)));
}

pub struct TermIvars {
    cb: RefCell<Option<Arc<Callbacks>>>,
    /// where GPUI draws over the terminal, in the clipping view's coordinates: clicks there are GPUI's
    holes: RefCell<Vec<CGRect>>,
    ime: Compose,
}

/// The input method's side of the keys. Plain Rust: AppKit calls it from the view, and it tells Ghostty through
/// `Ghostty`, so the key path is tested without a window.
#[derive(Default)]
struct Compose {
    /// the input method's text, not yet committed: a dead key's accent (⌥e), Japanese before it's converted. Ghostty
    /// draws it at the cursor (its preedit); nothing goes to the program until it's committed.
    marked: RefCell<String>,
    /// while a key down is in AppKit's input method: what it committed (`insertText:`), sent with that key after
    committed: RefCell<Option<Vec<String>>>,
}

/// What the key path says to Ghostty: the view's surface (`ToSurface`), or a test's record.
trait Ghostty {
    /// the marked text, drawn at the cursor; none clears it
    fn preedit(&self, text: Option<&str>);
    /// what the input method commits outside a key (the character viewer, dictation)
    fn text(&self, text: &str);
    /// the key down itself, with what it types; `composing`: the input method still has it, so nothing is sent
    fn key(&self, text: Option<String>, composing: bool);
}

impl Compose {
    /// As Ghostty's own AppKit view does it: the key goes through AppKit's input method first (`interpret`, which
    /// calls `mark` and `insert` back), so a dead key or an IME can mark text and commit it; then Ghostty gets the key,
    /// with what was committed as its text, else its own (`own`), marked as composing while the input method has it.
    fn key_down(&self, g: &impl Ghostty, interpret: impl FnOnce(), own: impl FnOnce() -> Option<String>) {
        let marked_before = self.has_marked();
        *self.committed.borrow_mut() = Some(vec![]);
        interpret();
        let committed = self.committed.borrow_mut().take().unwrap_or_default();
        self.sync(g, marked_before);
        if committed.is_empty() {
            let composing = self.has_marked() || marked_before;
            g.key(own(), composing);
        } else {
            for text in committed {
                g.key(Some(text), false);
            }
        }
    }

    /// `setMarkedText:`
    fn mark(&self, g: &impl Ghostty, text: String) {
        *self.marked.borrow_mut() = text;
        // outside a key (picking from the candidate window): Ghostty's preedit follows now
        if self.committed.borrow().is_none() {
            self.sync(g, true);
        }
    }

    /// `insertText:`: inside a key, kept for it; outside one, typed text
    fn insert(&self, g: &impl Ghostty, text: String) {
        self.unmark(g);
        if let Some(acc) = self.committed.borrow_mut().as_mut() {
            acc.push(text);
            return;
        }
        if !text.is_empty() {
            g.text(&text);
        }
    }

    fn unmark(&self, g: &impl Ghostty) {
        if self.has_marked() {
            self.marked.borrow_mut().clear();
            self.sync(g, true);
        }
    }

    fn has_marked(&self) -> bool {
        !self.marked.borrow().is_empty()
    }

    /// Ghostty's preedit follows the marked text; cleared only when there was some (`clear`).
    fn sync(&self, g: &impl Ghostty, clear: bool) {
        let marked = self.marked.borrow().clone();
        if !marked.is_empty() {
            g.preedit(Some(&marked));
        } else if clear {
            g.preedit(None);
        }
    }
}

/// The view's surface, for the key path: the key down it's handling (none outside one, from the input method).
struct ToSurface<'a> {
    view: &'a TermView,
    s: g::Surface,
    key: Option<(&'a NSEvent, NSEventModifierFlags, u32)>,
}

impl Ghostty for ToSurface<'_> {
    fn preedit(&self, text: Option<&str>) {
        if self.s.is_null() {
            return;
        }
        match text {
            Some(t) => unsafe { g::ghostty_surface_preedit(self.s, t.as_ptr() as *const c_char, t.len()) },
            None => unsafe { g::ghostty_surface_preedit(self.s, std::ptr::null(), 0) },
        }
    }

    fn text(&self, text: &str) {
        if !self.s.is_null() {
            unsafe { g::ghostty_surface_text(self.s, text.as_ptr() as *const c_char, text.len()) };
        }
    }

    fn key(&self, text: Option<String>, composing: bool) {
        if let Some((event, tflags, action)) = self.key {
            self.view.key(event, tflags, action, text, composing);
        }
    }
}

define_class!(
    // SAFETY: NSView has no subclassing requirements; TermView has no Drop.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PointmanNextTerminalView"]
    #[ivars = TermIvars]
    pub struct TermView;

    impl TermView {
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            let ok: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if ok {
                self.set_focus(true);
            }
            ok
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            let ok: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if ok {
                self.set_focus(false);
            }
            ok
        }

        /// AppKit offers key equivalents down the view tree; GPUI's view answers them for its keymap first and never
        /// asks us, so this only counts (the self-test reads whether AppKit ever came here).
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, _event: &NSEvent) -> bool {
            KEY_EQUIVALENTS_HERE.fetch_add(1, Ordering::Relaxed);
            false
        }

        /// AppKit's input method has the key first (`interpretKeyEvents`), then Ghostty (`Compose::key_down`).
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            let s = self.surface();
            if s.is_null() {
                return;
            }
            let action = if unsafe { event.isARepeat() } { g::KEY_REPEAT } else { g::KEY_PRESS };
            let tflags = translation_flags(event, s);
            let translated = translation_event(event, tflags);
            let to = ToSurface { view: self, s, key: Some((event, tflags, action)) };
            self.ivars().ime.key_down(
                &to,
                || unsafe { self.interpretKeyEvents(&NSArray::from_retained_slice(std::slice::from_ref(&translated))) },
                || unsafe { event_text(&translated, tflags) },
            );
        }

        #[unsafe(method(keyUp:))]
        fn key_up(&self, event: &NSEvent) {
            let s = self.surface();
            if s.is_null() {
                return;
            }
            let tflags = translation_flags(event, s);
            self.key(event, tflags, g::KEY_RELEASE, None, false);
        }

        /// A modifier on its own (⇧, ⌃, ⌥, ⌘, caps lock), pressed or let go: Ghostty encodes it for programs that ask
        /// for every key (the kitty keyboard protocol). Its side counts: the right ⌥ let go with the left still down
        /// is a release.
        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            let s = self.surface();
            if s.is_null() || self.has_marked() {
                return;
            }
            let code = unsafe { event.keyCode() };
            let flags = unsafe { event.modifierFlags() };
            let Some(action) = modifier_action(code, flags) else { return };
            let key = g::InputKey {
                action,
                mods: mods_of(flags),
                consumed_mods: 0,
                keycode: code as u32,
                text: std::ptr::null(),
                unshifted_codepoint: 0,
                composing: false,
            };
            unsafe { g::ghostty_surface_key(s, key) };
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            if let Some(w) = self.window()
                && !is_responder(&w, self)
            {
                w.makeFirstResponder(Some(self));
            }
            self.mouse(event, Some((g::MOUSE_PRESS, g::MOUSE_LEFT)));
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.mouse(event, Some((g::MOUSE_RELEASE, g::MOUSE_LEFT)));
            // copy on select, as the SwiftUI app does (James, thread 649 [10047])
            let s = self.surface();
            if !s.is_null()
                && unsafe { g::ghostty_surface_has_selection(s) }
                && copies_on_select(read_selection(s).as_deref())
            {
                // SAFETY: the view's own surface, checked not null above
                unsafe { binding(s, "copy_to_clipboard") };
            }
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, event: &NSEvent) {
            self.mouse(event, None);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.mouse(event, Some((g::MOUSE_PRESS, g::MOUSE_RIGHT)));
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, event: &NSEvent) {
            self.mouse(event, Some((g::MOUSE_RELEASE, g::MOUSE_RIGHT)));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, event: &NSEvent) {
            let s = self.surface();
            if s.is_null() {
                return;
            }
            unsafe {
                let precise = event.hasPreciseScrollingDeltas();
                let (mut x, mut y) = (event.scrollingDeltaX(), event.scrollingDeltaY());
                if precise {
                    x *= 2.0;
                    y *= 2.0;
                }
                let phase = event.momentumPhase();
                let momentum = if phase.contains(NSEventPhase::Began) {
                    1
                } else if phase.contains(NSEventPhase::Stationary) {
                    2
                } else if phase.contains(NSEventPhase::Changed) {
                    3
                } else if phase.contains(NSEventPhase::Ended) {
                    4
                } else if phase.contains(NSEventPhase::Cancelled) {
                    5
                } else if phase.contains(NSEventPhase::MayBegin) {
                    6
                } else {
                    0
                };
                g::ghostty_surface_mouse_scroll(s, x, y, (precise as i32) | (momentum << 1));
            }
        }

        /// clicks where GPUI draws over the terminal are GPUI's
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: CGPoint) -> Option<Retained<NSView>> {
            if self.ivars().holes.borrow().iter().any(|r| contains(r, point)) {
                None
            } else {
                unsafe { msg_send![super(self), hitTest: point] }
            }
        }
    }

    unsafe impl NSObjectProtocol for TermView {}

    /// AppKit's input method talks to the view through this: what it commits, what it's still composing, and where
    /// to put its candidate window (at the cursor).
    unsafe impl NSTextInputClient for TermView {
        #[unsafe(method(insertText:replacementRange:))]
        unsafe fn insert_text(&self, string: &AnyObject, _replacement: NSRange) {
            self.ivars().ime.insert(&self.to_surface(), text_of(string));
        }

        #[unsafe(method(doCommandBySelector:))]
        unsafe fn do_command(&self, _selector: Sel) {
            // the key itself goes to Ghostty after (arrows, return, ⌃ keys): nothing here, and no beep
        }

        #[unsafe(method(setMarkedText:selectedRange:replacementRange:))]
        unsafe fn set_marked_text(&self, string: &AnyObject, _selected: NSRange, _replacement: NSRange) {
            self.ivars().ime.mark(&self.to_surface(), text_of(string));
        }

        #[unsafe(method(unmarkText))]
        fn unmark_text(&self) {
            self.ivars().ime.unmark(&self.to_surface());
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            NSRange::new(NSNotFound as usize, 0)
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            let n = self.ivars().ime.marked.borrow().encode_utf16().count();
            if n == 0 { NSRange::new(NSNotFound as usize, 0) } else { NSRange::new(0, n) }
        }

        #[unsafe(method(hasMarkedText))]
        fn has_marked_text(&self) -> bool {
            self.has_marked()
        }

        #[unsafe(method_id(attributedSubstringForProposedRange:actualRange:))]
        unsafe fn attributed_substring(&self, _range: NSRange, _actual: *mut NSRange) -> Option<Retained<NSAttributedString>> {
            None
        }

        #[unsafe(method_id(validAttributesForMarkedText))]
        fn valid_attributes(&self) -> Retained<NSArray<NSAttributedStringKey>> {
            NSArray::new()
        }

        #[unsafe(method(firstRectForCharacterRange:actualRange:))]
        unsafe fn first_rect(&self, _range: NSRange, _actual: *mut NSRange) -> CGRect {
            self.ime_rect()
        }

        #[unsafe(method(characterIndexForPoint:))]
        fn character_index(&self, _point: CGPoint) -> usize {
            0
        }
    }
);

impl TermView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(TermIvars {
            cb: RefCell::new(None),
            holes: RefCell::new(vec![]),
            ime: Compose::default(),
        });
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: rect(0., 0., 100., 100.)] };
        this
    }

    fn surface(&self) -> g::Surface {
        self.ivars().cb.borrow().as_ref().map(|c| c.surface()).unwrap_or(null_mut())
    }

    fn send(&self, e: Event) {
        if let Some(cb) = self.ivars().cb.borrow().as_ref() {
            cb.send(e);
        }
    }

    fn set_focus(&self, on: bool) {
        let s = self.surface();
        if !s.is_null() {
            unsafe { g::ghostty_surface_set_focus(s, on) };
        }
        self.send(Event::Focused(on));
    }

    /// One key to Ghostty: `text` is what it types (none for a release, a function key, or a control character,
    /// which Ghostty encodes itself); `composing`, the input method still has it.
    fn key(&self, event: &NSEvent, tflags: NSEventModifierFlags, action: u32, text: Option<String>, composing: bool) {
        let s = self.surface();
        if s.is_null() {
            return;
        }
        let input = unsafe { KeyInput::of(event, tflags, if action == g::KEY_RELEASE { None } else { text }) };
        let ctext = CString::new(input.text.clone().unwrap_or_default()).unwrap_or_default();
        let key = g::InputKey {
            action,
            mods: input.mods,
            consumed_mods: input.consumed,
            keycode: input.keycode as u32,
            text: if input.text.is_some() { ctext.as_ptr() } else { std::ptr::null() },
            unshifted_codepoint: input.unshifted,
            composing,
        };
        unsafe { g::ghostty_surface_key(s, key) };
        if action != g::KEY_RELEASE && !composing {
            self.send(Event::Key { keycode: input.keycode, text: input.text.unwrap_or_default(), mods: input.mods });
        }
    }

    fn has_marked(&self) -> bool {
        self.ivars().ime.has_marked()
    }

    /// the surface for the input method's calls outside a key down
    fn to_surface(&self) -> ToSurface<'_> {
        ToSurface { view: self, s: self.surface(), key: None }
    }

    /// The cursor's cell on screen, for the input method's candidate window.
    fn ime_rect(&self) -> CGRect {
        let s = self.surface();
        let (mut x, mut y, mut w, mut h) = (0.0, 0.0, 0.0, 0.0);
        if !s.is_null() {
            unsafe { g::ghostty_surface_ime_point(s, &mut x, &mut y, &mut w, &mut h) };
        }
        let height = self.frame().size.height;
        let in_view = rect(x, height - y, w, h);
        let in_window = self.convertRect_toView(in_view, None);
        match self.window() {
            Some(win) => win.convertRectToScreen(in_window),
            None => in_window,
        }
    }

    fn mouse(&self, event: &NSEvent, button: Option<(u32, u32)>) {
        let s = self.surface();
        if s.is_null() {
            return;
        }
        unsafe {
            let p = self.convertPoint_fromView(event.locationInWindow(), None);
            let h = self.frame().size.height;
            let mods = mods_of(event.modifierFlags());
            g::ghostty_surface_mouse_pos(s, p.x, h - p.y, mods);
            if let Some((state, b)) = button {
                g::ghostty_surface_mouse_button(s, state, b, mods);
            }
        }
    }
}

define_class!(
    // SAFETY: as TermView.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "PointmanNextTerminalClip"]
    pub struct ClipView;

    impl ClipView {
        /// the clip itself takes no clicks: only the terminal in it does
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: CGPoint) -> Option<Retained<NSView>> {
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            hit.filter(|v| !std::ptr::eq(&**v as *const NSView, &**self as *const NSView))
        }
    }
);

impl ClipView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        let this: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: rect(0., 0., 1., 1.)] };
        this
    }
}

/// A key as Ghostty takes it: as Ghostty's own AppKit view builds it (SurfaceView_AppKit, `ghosttyKeyEvent`).
#[derive(Debug, PartialEq)]
struct KeyInput {
    keycode: u16,
    mods: u32,
    consumed: u32,
    text: Option<String>,
    unshifted: u32,
}

impl KeyInput {
    /// `text`: what the key types (the input method's, or the event's own); a control character is left to Ghostty.
    unsafe fn of(event: &NSEvent, tflags: NSEventModifierFlags, text: Option<String>) -> KeyInput {
        unsafe {
            let mut consumed = tflags;
            consumed.remove(NSEventModifierFlags::Control);
            consumed.remove(NSEventModifierFlags::Command);
            let unshifted =
                event.charactersByApplyingModifiers(NSEventModifierFlags::empty()).and_then(|s| s.to_string().chars().next()).map(|c| c as u32).unwrap_or(0);
            let text = text.filter(|t| t.as_bytes().first().is_some_and(|b| *b >= 0x20));
            KeyInput { keycode: event.keyCode(), mods: mods_of(event.modifierFlags()), consumed: mods_of(consumed), text, unshifted }
        }
    }
}

/// The modifiers that make a key's text: ⌥ is Meta when Ghostty's macos-option-as-alt says so for that side, and then
/// it doesn't compose (⌥e is Esc e, not a dead key).
fn translation_flags(event: &NSEvent, s: g::Surface) -> NSEventModifierFlags {
    let flags = unsafe { event.modifierFlags() };
    let tmods = unsafe { g::ghostty_surface_key_translation_mods(s, mods_of(flags)) };
    translated_flags(flags, tmods)
}

/// `flags` with the four modifiers Ghostty's translation (`tmods`) says; the others, the side bits among them (a dead
/// key needs them), as they were.
fn translated_flags(flags: NSEventModifierFlags, tmods: u32) -> NSEventModifierFlags {
    let mut tflags = flags;
    for (bit, f) in [
        (g::MODS_SHIFT, NSEventModifierFlags::Shift),
        (g::MODS_CTRL, NSEventModifierFlags::Control),
        (g::MODS_ALT, NSEventModifierFlags::Option),
        (g::MODS_SUPER, NSEventModifierFlags::Command),
    ] {
        if tmods & bit != 0 {
            tflags.insert(f)
        } else {
            tflags.remove(f)
        }
    }
    tflags
}

/// The event the input method sees: the same one when nothing changed (Korean input needs the very event), else one
/// with the translation's modifiers and characters.
fn translation_event(event: &NSEvent, tflags: NSEventModifierFlags) -> Retained<NSEvent> {
    unsafe {
        if tflags == event.modifierFlags() {
            return Retained::retain(event as *const NSEvent as *mut NSEvent).unwrap();
        }
        let chars = event.charactersByApplyingModifiers(tflags).unwrap_or_default();
        let plain = event.charactersIgnoringModifiers().unwrap_or_default();
        NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            event.r#type(),
            event.locationInWindow(),
            tflags,
            event.timestamp(),
            event.windowNumber(),
            None,
            &chars,
            &plain,
            event.isARepeat(),
            event.keyCode(),
        )
        .unwrap_or_else(|| Retained::retain(event as *const NSEvent as *mut NSEvent).unwrap())
    }
}

/// A key's own text, with no input method's (Ghostty's `ghosttyCharacters`).
unsafe fn event_text(event: &NSEvent, tflags: NSEventModifierFlags) -> Option<String> {
    unsafe {
        filter_text(event.characters().map(|s| s.to_string()), || {
            let mut f = tflags;
            f.remove(NSEventModifierFlags::Control);
            event.charactersByApplyingModifiers(f).map(|s| s.to_string())
        })
    }
}

/// An NSString or NSAttributedString, as the input method sends either.
fn text_of(string: &AnyObject) -> String {
    if let Some(a) = string.downcast_ref::<NSAttributedString>() {
        return a.string().to_string();
    }
    string.downcast_ref::<NSString>().map(|s| s.to_string()).unwrap_or_default()
}

/// A modifier key's press or release from `flagsChanged:` (none for a key that isn't one): pressed when its own bit is
/// on and it's this side that's down.
fn modifier_action(keycode: u16, flags: NSEventModifierFlags) -> Option<u32> {
    let raw = flags.0;
    let (bit, side_down) = match keycode {
        0x39 => (g::MODS_CAPS, true),
        0x38 => (g::MODS_SHIFT, raw & NX_DEVICELSHIFTKEYMASK != 0),
        0x3C => (g::MODS_SHIFT, raw & NX_DEVICERSHIFTKEYMASK != 0),
        0x3B => (g::MODS_CTRL, raw & NX_DEVICELCTLKEYMASK != 0),
        0x3E => (g::MODS_CTRL, raw & NX_DEVICERCTLKEYMASK != 0),
        0x3A => (g::MODS_ALT, raw & NX_DEVICELALTKEYMASK != 0),
        0x3D => (g::MODS_ALT, raw & NX_DEVICERALTKEYMASK != 0),
        0x37 => (g::MODS_SUPER, raw & NX_DEVICELCMDKEYMASK != 0),
        0x36 => (g::MODS_SUPER, raw & NX_DEVICERCMDKEYMASK != 0),
        _ => return None,
    };
    Some(if mods_of(flags) & bit != 0 && side_down { g::KEY_PRESS } else { g::KEY_RELEASE })
}

// IOKit's device-dependent modifier bits (IOLLEvent.h): which side's key is down
const NX_DEVICELCTLKEYMASK: usize = 0x0000_0001;
const NX_DEVICELSHIFTKEYMASK: usize = 0x0000_0002;
const NX_DEVICERSHIFTKEYMASK: usize = 0x0000_0004;
const NX_DEVICELCMDKEYMASK: usize = 0x0000_0008;
const NX_DEVICERCMDKEYMASK: usize = 0x0000_0010;
const NX_DEVICELALTKEYMASK: usize = 0x0000_0020;
const NX_DEVICERALTKEYMASK: usize = 0x0000_0040;
const NX_DEVICERCTLKEYMASK: usize = 0x0000_2000;

/// The text a key sends: none for the function keys (macOS gives them private-use characters); a control character
/// is made printable again (from the key without ctrl) so Ghostty maps the physical key itself.
fn filter_text(text: Option<String>, without_ctrl: impl FnOnce() -> Option<String>) -> Option<String> {
    let t = text?;
    let mut it = t.chars();
    let (Some(c), None) = (it.next(), it.next()) else { return if t.is_empty() { None } else { Some(t) } };
    if ('\u{F700}'..='\u{F8FF}').contains(&c) {
        return None;
    }
    if (c as u32) < 0x20 {
        return without_ctrl().filter(|t| !t.chars().any(|c| ('\u{F700}'..='\u{F8FF}').contains(&c)));
    }
    Some(t)
}

pub fn mods_of(f: NSEventModifierFlags) -> u32 {
    let mut m = 0;
    if f.contains(NSEventModifierFlags::Shift) {
        m |= g::MODS_SHIFT;
    }
    if f.contains(NSEventModifierFlags::Control) {
        m |= g::MODS_CTRL;
    }
    if f.contains(NSEventModifierFlags::Option) {
        m |= g::MODS_ALT;
    }
    if f.contains(NSEventModifierFlags::Command) {
        m |= g::MODS_SUPER;
    }
    if f.contains(NSEventModifierFlags::CapsLock) {
        m |= g::MODS_CAPS;
    }
    // the side: Ghostty's macos-option-as-alt = left or right reads it
    let raw = f.0;
    for (mask, bit) in [
        (NX_DEVICERSHIFTKEYMASK, g::MODS_SHIFT_RIGHT),
        (NX_DEVICERCTLKEYMASK, g::MODS_CTRL_RIGHT),
        (NX_DEVICERALTKEYMASK, g::MODS_ALT_RIGHT),
        (NX_DEVICERCMDKEYMASK, g::MODS_SUPER_RIGHT),
    ] {
        if raw & mask != 0 {
            m |= bit;
        }
    }
    m
}

fn is_responder(w: &objc2_app_kit::NSWindow, v: &NSView) -> bool {
    w.firstResponder().is_some_and(|r| std::ptr::eq(&*r as *const NSResponder as *const AnyObject, v as *const NSView as *const AnyObject))
}

/// a GPUI length as AppKit's
fn pt(p: Pixels) -> f64 {
    f32::from(p) as f64
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> CGRect {
    CGRect::new(CGPoint::new(x, y), CGSize::new(w, h))
}

fn contains(r: &CGRect, p: CGPoint) -> bool {
    p.x >= r.origin.x && p.x < r.origin.x + r.size.width && p.y >= r.origin.y && p.y < r.origin.y + r.size.height
}

/// Does one of Ghostty's binding actions on the surface (`copy_to_clipboard`…).
///
/// # Safety
/// `s` is a live surface: not null, and not yet freed.
pub unsafe fn binding(s: g::Surface, action: &str) -> bool {
    unsafe { g::ghostty_surface_binding_action(s, action.as_ptr() as *const c_char, action.len()) }
}

/// Copy on select's rule (keys-smoke's TermCopy, MB-861): what the mouse selected goes on the clipboard as the button
/// comes up (a drag's text, a double-click's word), unless it's only blank cells; nothing selected (a click) copies
/// nothing. A selection made by keys (⌘A) has no mouse-up, so it never copies.
fn copies_on_select(selection: Option<&str>) -> bool {
    selection.is_some_and(|t| t.chars().any(|c| !c.is_whitespace()))
}

fn read_selection(s: g::Surface) -> Option<String> {
    unsafe {
        let mut t: g::Text = std::mem::zeroed();
        if !g::ghostty_surface_read_selection(s, &mut t) {
            return None;
        }
        let out = String::from_utf8_lossy(std::slice::from_raw_parts(t.text as *const u8, t.text_len)).into_owned();
        g::ghostty_surface_free_text(s, &mut t);
        Some(out)
    }
}

/// Where a pane was last put, so an unchanged frame changes nothing in AppKit.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Placed {
    bounds: Bounds<Pixels>,
    clip: Bounds<Pixels>,
    parent_h: f64,
    scale: f64,
}

impl Placed {
    /// where the terminal shows: its bounds in the pane's clip (window points, top-left)
    fn visible(&self) -> Bounds<Pixels> {
        self.bounds.intersect(&self.clip)
    }

    // GPUI's coordinates are top-left; AppKit's are bottom-left unless the view is flipped

    /// the clipping view's frame in GPUI's view: the part of the terminal that shows
    fn clip_frame(&self, flipped: bool) -> CGRect {
        let v = self.visible();
        let y = if flipped { pt(v.origin.y) } else { self.parent_h - pt(v.bottom()) };
        rect(pt(v.origin.x), y, pt(v.size.width), pt(v.size.height))
    }

    /// A rect in window points in the clipping view's coordinates: the terminal's view's frame, a hole, a point where
    /// AppKit's `hitTest:` on the terminal's view sees it.
    fn in_clip(&self, r: Bounds<Pixels>, flipped: bool) -> CGRect {
        let v = self.visible();
        let y = if flipped { pt(r.origin.y) - pt(v.origin.y) } else { pt(v.bottom()) - pt(r.bottom()) };
        rect(pt(r.origin.x) - pt(v.origin.x), y, pt(r.size.width), pt(r.size.height))
    }

    /// and back: a rect in the clipping view, in window points
    fn in_window(&self, r: CGRect, flipped: bool) -> Bounds<Pixels> {
        let v = self.visible();
        let y = if flipped { r.origin.y + pt(v.origin.y) } else { pt(v.bottom()) - r.origin.y - r.size.height };
        let p = |x: f64| px(x as f32);
        Bounds::new(gpui::point(p(r.origin.x + pt(v.origin.x)), p(y)), gpui::size(p(r.size.width), p(r.size.height)))
    }

    /// What GPUI drew over the terminal (`covers`, window points) as holes in the clipping view: each one's part
    /// over the terminal, none for one beside it.
    fn holes(&self, covers: &[Bounds<Pixels>], flipped: bool) -> Vec<CGRect> {
        let visible = self.visible();
        covers
            .iter()
            .map(|c| c.intersect(&visible))
            .filter(|i| i.size.width > px(0.) && i.size.height > px(0.))
            .map(|i| self.in_clip(i, flipped))
            .collect()
    }
}

/// One terminal's native views and Ghostty surface. Main thread only; dropping it frees the surface.
pub struct Host {
    clip: Retained<ClipView>,
    view: Retained<TermView>,
    gpui_view: RefCell<Option<Retained<NSView>>>,
    cb: Arc<Callbacks>,
    io: *mut Arc<dyn Io>,
    font_size: f32,
    placed: Cell<Option<Placed>>,
    /// the radii its corners are cut to now, top and foot (`round`)
    rounded: Cell<Option<(f64, f64)>>,
    holes: RefCell<Vec<CGRect>>,
    hidden: Cell<bool>,
    /// the frame it was last placed in (`sweep`)
    drawn: Cell<u64>,
    /// the program's bytes that came before the surface was made: written into it when it is
    pending: Arc<Mutex<Vec<u8>>>,
    gone: Arc<std::sync::atomic::AtomicBool>,
}

impl Host {
    pub fn new(io: Arc<dyn Io>, tx: UnboundedSender<Event>, font_size: f32) -> std::rc::Rc<Host> {
        let mtm = MainThreadMarker::new().expect("a terminal is made on the main thread");
        let view = TermView::new(mtm);
        let clip = ClipView::new(mtm);
        unsafe {
            clip.setWantsLayer(true);
            clip.setClipsToBounds(true);
            clip.addSubview(&view);
            clip.setHidden(true);
        }
        let cb = Arc::new(Callbacks { tx: Mutex::new(tx), surface: Arc::new(AtomicPtr::new(null_mut())) });
        *view.ivars().cb.borrow_mut() = Some(cb.clone());
        let host = std::rc::Rc::new(Host {
            clip,
            view,
            gpui_view: RefCell::new(None),
            cb,
            io: Box::into_raw(Box::new(io)),
            font_size,
            placed: Cell::new(None),
            rounded: Cell::new(None),
            holes: RefCell::new(vec![]),
            hidden: Cell::new(true),
            drawn: Cell::new(u64::MAX),
            pending: Arc::new(Mutex::new(vec![])),
            gone: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        HOSTS.with(|h| h.borrow_mut().push(std::rc::Rc::downgrade(&host)));
        host
    }

    pub fn surface(&self) -> g::Surface {
        self.cb.surface()
    }

    /// The surface's cell, for feeding it bytes from any thread (`feed`).
    pub fn feeder(&self) -> Feeder {
        Feeder { surface: self.cb.surface.clone(), pending: self.pending.clone(), gone: self.gone.clone() }
    }

    /// Puts the terminal at `bounds` (window points, top-left), clipped to `clip`, over `gpui_view`. Called from the
    /// pane's paint each frame; the surface is made the first time.
    pub fn place(&self, gpui_view: &NSView, bounds: Bounds<Pixels>, clip: Bounds<Pixels>) {
        if self.gpui_view.borrow().is_none() {
            unsafe { gpui_view.addSubview(&self.clip) };
            *self.gpui_view.borrow_mut() = Some(unsafe { Retained::retain(gpui_view as *const NSView as *mut NSView).unwrap() });
        }
        self.drawn.set(FRAME.with(|f| f.get()));
        let parent_h = gpui_view.bounds().size.height;
        let scale = gpui_view.window().map(|w| w.backingScaleFactor()).unwrap_or(2.0);
        let now = Placed { bounds, clip, parent_h, scale };
        let inter = bounds.intersect(&clip);
        if inter.size.width <= px(0.) || inter.size.height <= px(0.) {
            self.hide();
            return;
        }
        if self.placed.get() != Some(now) || self.hidden.get() {
            self.placed.set(Some(now));
            let (bw, bh) = (pt(bounds.size.width), pt(bounds.size.height));
            let flipped = gpui_view.isFlipped();
            unsafe {
                self.clip.setFrame(now.clip_frame(flipped));
                let old = self.view.frame().size;
                self.view.setFrame(now.in_clip(bounds, flipped));
                self.clip.setHidden(false);
                self.hidden.set(false);
                let s = self.ensure_surface(scale);
                if !s.is_null() {
                    if old.width != bw || old.height != bh {
                        g::ghostty_surface_set_size(s, (bw * scale) as u32, (bh * scale) as u32);
                    }
                    g::ghostty_surface_set_content_scale(s, scale, scale);
                    g::ghostty_surface_set_occlusion(s, true);
                }
            }
        }
    }

    /// Cuts the terminal round its slot's rounded corners (VEL-206): `top` and `foot` are the radii, in points, of the
    /// slot's top and bottom corners (0: square). The clip isn't flipped, so its layer's bottom is min y.
    pub fn round(&self, top: f64, foot: f64) {
        if self.rounded.get() == Some((top, foot)) {
            return;
        }
        self.rounded.set(Some((top, foot)));
        let Some(layer) = (unsafe { self.clip.layer() }) else { return };
        let mut corners = objc2_quartz_core::CACornerMask::empty();
        if foot > 0. {
            corners |= objc2_quartz_core::CACornerMask::LayerMinXMinYCorner | objc2_quartz_core::CACornerMask::LayerMaxXMinYCorner;
        }
        if top > 0. {
            corners |= objc2_quartz_core::CACornerMask::LayerMinXMaxYCorner | objc2_quartz_core::CACornerMask::LayerMaxXMaxYCorner;
        }
        unsafe {
            layer.setCornerRadius(top.max(foot));
            layer.setMaskedCorners(corners);
        }
    }

    /// Takes the terminal off the window: it stops drawing, and if it had the keys, GPUI's view has them again (a
    /// hidden first responder would still get them).
    pub fn hide(&self) {
        if !self.hidden.get() {
            self.give_back();
            unsafe { self.clip.setHidden(true) };
            self.hidden.set(true);
            let s = self.surface();
            if !s.is_null() {
                unsafe { g::ghostty_surface_set_occlusion(s, false) };
            }
        }
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden.get()
    }

    fn ensure_surface(&self, scale: f64) -> g::Surface {
        let s = self.surface();
        if !s.is_null() || self.view.window().is_none() {
            return s;
        }
        let app = engine::app();
        unsafe {
            let mut c = g::ghostty_surface_config_new();
            c.platform_tag = g::PLATFORM_MACOS;
            c.nsview = Retained::as_ptr(&self.view) as *mut c_void;
            c.userdata = Arc::as_ptr(&self.cb) as *mut c_void;
            c.backend = g::BACKEND_HOST_MANAGED;
            c.receive_userdata = self.io as *mut c_void;
            c.receive_buffer = Some(receive_buffer);
            c.receive_resize = Some(receive_resize);
            c.scale_factor = scale;
            c.font_size = self.font_size;
            c.context = g::CONTEXT_WINDOW;
            let s = g::ghostty_surface_new(app, &c);
            assert!(!s.is_null(), "ghostty_surface_new failed");
            self.cb.surface.store(s, Ordering::Release);
            SURFACES.with(|v| v.borrow_mut().push(s));
            let size = self.view.frame().size;
            g::ghostty_surface_set_content_scale(s, scale, scale);
            g::ghostty_surface_set_size(s, (size.width * scale) as u32, (size.height * scale) as u32);
            let focused = self.view.window().is_some_and(|w| is_responder(&w, &self.view));
            g::ghostty_surface_set_focus(s, focused);
            // what the program said before there was a surface to say it in
            let early = std::mem::take(&mut *self.pending.lock().unwrap());
            if !early.is_empty() {
                g::ghostty_surface_write_buffer(s, early.as_ptr(), early.len());
            }
            s
        }
    }

    /// GPUI drew these over the terminal this frame (window points, top-left): masked out of the terminal, and its
    /// clicks there are GPUI's.
    pub fn set_covers(&self, covers: &[Bounds<Pixels>]) {
        let Some(p) = self.placed.get() else { return };
        let frame = self.clip.frame();
        let holes = p.holes(covers, self.flipped());
        if *self.holes.borrow() == holes {
            return;
        }
        *self.view.ivars().holes.borrow_mut() = holes.clone();
        let Some(layer) = (unsafe { self.clip.layer() }) else { return };
        unsafe {
            if holes.is_empty() {
                layer.setMask(None);
            } else {
                let path = CGMutablePath::new();
                let bounds = rect(0., 0., frame.size.width, frame.size.height);
                CGMutablePath::add_rect(Some(&path), std::ptr::null(), bounds);
                for h in &holes {
                    CGMutablePath::add_rect(Some(&path), std::ptr::null(), *h);
                }
                let mask = CAShapeLayer::new();
                mask.setFrame(bounds);
                mask.setPath(Some(&path));
                mask.setFillRule(kCAFillRuleEvenOdd);
                layer.setMask(Some(&mask));
            }
        }
        *self.holes.borrow_mut() = holes;
    }

    /// what's masked out now, in the clipping view's coordinates (for the self-test)
    pub fn holes(&self) -> Vec<(f64, f64, f64, f64)> {
        self.holes.borrow().iter().map(|r| (r.origin.x, r.origin.y, r.size.width, r.size.height)).collect()
    }

    /// what's masked out now, in window points as GPUI lays out (for the self-test): each overlay's part over the
    /// terminal
    pub fn holes_in_window(&self) -> Vec<Bounds<Pixels>> {
        let Some(p) = self.placed.get() else { return vec![] };
        let flipped = self.flipped();
        self.holes.borrow().iter().map(|r| p.in_window(*r, flipped)).collect()
    }

    /// where the terminal shows, in window points: inside its slot's inset, cut to the pane (for the self-test)
    pub fn visible(&self) -> Option<Bounds<Pixels>> {
        self.placed.get().map(|p| p.visible())
    }

    fn flipped(&self) -> bool {
        self.gpui_view.borrow().as_ref().is_some_and(|v| v.isFlipped())
    }

    /// The terminal takes the keys: AppKit's first responder (GPUI focused the pane).
    pub fn take_keys(&self) {
        if let Some(w) = self.view.window()
            && !is_responder(&w, &self.view)
        {
            w.makeFirstResponder(Some(&self.view));
        }
    }

    /// GPUI's view takes the keys back, if the terminal has them (GPUI focused something else).
    pub fn give_back(&self) {
        let Some(gv) = self.gpui_view.borrow().clone() else { return };
        if let Some(w) = self.view.window()
            && is_responder(&w, &self.view)
        {
            w.makeFirstResponder(Some(&gv));
        }
    }

    pub fn has_keys(&self) -> bool {
        self.view.window().is_some_and(|w| is_responder(&w, &self.view))
    }

    /// A Ghostty binding action ("copy_to_clipboard", "increase_font_size:1").
    pub fn binding(&self, action: &str) -> bool {
        let s = self.surface();
        // SAFETY: the view's own surface, not null
        !s.is_null() && unsafe { binding(s, action) }
    }

    pub fn size(&self) -> Option<g::SurfaceSize> {
        let s = self.surface();
        (!s.is_null()).then(|| unsafe { g::ghostty_surface_size(s) })
    }

    /// The screen's text, top to bottom (for the self-test and the accessibility tree).
    pub fn screen_text(&self) -> String {
        let s = self.surface();
        if s.is_null() {
            return String::new();
        }
        let Some(size) = self.size() else { return String::new() };
        unsafe {
            let sel = g::Selection {
                top_left: g::Point { tag: g::POINT_VIEWPORT, coord: g::COORD_TOP_LEFT, x: 0, y: 0 },
                bottom_right: g::Point {
                    tag: g::POINT_VIEWPORT,
                    coord: g::COORD_BOTTOM_RIGHT,
                    x: size.columns.saturating_sub(1) as u32,
                    y: size.rows.saturating_sub(1) as u32,
                },
                rectangle: false,
            };
            let mut t: g::Text = std::mem::zeroed();
            if !g::ghostty_surface_read_text(s, sel, &mut t) {
                return String::new();
            }
            let out = String::from_utf8_lossy(std::slice::from_raw_parts(t.text as *const u8, t.text_len)).into_owned();
            g::ghostty_surface_free_text(s, &mut t);
            out
        }
    }

    /// the native views, for the self-test's synthetic events
    pub fn ns_view(&self) -> &NSView {
        &self.view
    }

    /// The program on the other end is gone.
    pub fn exited(&self, code: u32, runtime_ms: u64) {
        let s = self.surface();
        if !s.is_null() {
            unsafe { g::ghostty_surface_process_exit(s, code, runtime_ms) };
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Release);
        let s = self.cb.surface.swap(null_mut(), Ordering::AcqRel);
        // a terminal let go with the keys (Done, its shell's exit, Open again) gives them back first: AppKit makes the
        // window itself the first responder when that view leaves it, and GPUI's view never takes them back on a click
        // (it isn't a first responder by clicks), so no key would reach the app again until it's reopened
        self.give_back();
        unsafe {
            self.clip.removeFromSuperview();
            if !s.is_null() {
                SURFACES.with(|v| v.borrow_mut().retain(|x| *x != s));
                g::ghostty_surface_free(s);
            }
            *self.view.ivars().cb.borrow_mut() = None;
            drop(Box::from_raw(self.io));
        }
    }
}

/// Feeds a surface the program's bytes from any thread: they're written on the main thread, in order; kept until
/// the surface is made (the pane's first paint), and dropped once its host is gone.
#[derive(Clone)]
pub struct Feeder {
    surface: Arc<AtomicPtr<c_void>>,
    pending: Arc<Mutex<Vec<u8>>>,
    gone: Arc<std::sync::atomic::AtomicBool>,
}

impl Feeder {
    pub fn feed(&self, bytes: Vec<u8>) {
        let (s, pending, gone) = (self.surface.clone(), self.pending.clone(), self.gone.clone());
        engine::on_main(move || {
            if gone.load(Ordering::Acquire) {
                return;
            }
            let p = s.load(Ordering::Acquire);
            if p.is_null() {
                pending.lock().unwrap().extend_from_slice(&bytes);
            } else {
                unsafe { g::ghostty_surface_write_buffer(p, bytes.as_ptr(), bytes.len()) };
            }
        });
    }

    /// its terminal has closed: nothing more to feed
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::Acquire)
    }
}

unsafe extern "C" fn receive_buffer(io: *mut c_void, bytes: *const u8, len: usize) {
    if io.is_null() || bytes.is_null() {
        return;
    }
    let io = unsafe { &*(io as *const Arc<dyn Io>) };
    io.write(unsafe { std::slice::from_raw_parts(bytes, len) });
}

unsafe extern "C" fn receive_resize(io: *mut c_void, cols: u16, rows: u16, w: u32, h: u32) {
    if io.is_null() {
        return;
    }
    let io = unsafe { &*(io as *const Arc<dyn Io>) };
    io.resize(cols, rows, w, h);
}

// The clipboard: plain text, both ways.

pub(crate) unsafe extern "C" fn read_clipboard(
    userdata: *mut c_void,
    _kind: u32,
    state: *mut c_void,
    _mimes: *const *const c_char,
    _n: usize,
    _list_only: bool,
) -> u32 {
    let cb = userdata as *const Callbacks;
    if cb.is_null() || state.is_null() {
        return g::CLIPBOARD_READ_UNSUPPORTED;
    }
    let s = unsafe { (*cb).surface() };
    if s.is_null() {
        return g::CLIPBOARD_READ_UNSUPPORTED;
    }
    let text = unsafe { NSPasteboard::generalPasteboard().stringForType(NSPasteboardTypeString) }.map(|s| s.to_string());
    let mime = c"text/plain";
    let plain: *const c_char = mime.as_ptr();
    let data = text.unwrap_or_default();
    let content = g::ClipboardContent { mime: plain, data: data.as_ptr() as *const c_char, len: data.len() };
    let available = [plain];
    let complete = g::ClipboardComplete {
        contents: &content,
        contents_len: if data.is_empty() { 0 } else { 1 },
        available: available.as_ptr(),
        available_len: if data.is_empty() { 0 } else { 1 },
        confirmed: false,
        remember: false,
    };
    unsafe { g::ghostty_surface_complete_clipboard_request(s, &complete, state) };
    g::CLIPBOARD_READ_STARTED
}

pub(crate) unsafe extern "C" fn confirm_read_clipboard(userdata: *mut c_void, _c: *const g::ClipboardConfirm, state: *mut c_void, _req: u32) {
    // a program asking to read the clipboard (OSC 52): no, until the pane has a prompt for it
    let cb = userdata as *const Callbacks;
    if cb.is_null() || state.is_null() {
        return;
    }
    let s = unsafe { (*cb).surface() };
    if !s.is_null() {
        unsafe { g::ghostty_surface_deny_clipboard_request(s, state) };
    }
}

pub(crate) unsafe extern "C" fn write_clipboard(_userdata: *mut c_void, _kind: u32, contents: *const g::ClipboardContent, n: usize, _confirm: bool) {
    if contents.is_null() || n == 0 {
        return;
    }
    let items = unsafe { std::slice::from_raw_parts(contents, n) };
    let text = items.iter().find(|c| {
        // SAFETY: Ghostty's contents, alive for this call
        let mime = unsafe { engine::cstr(c.mime) };
        mime.is_empty() || mime.starts_with("text/plain")
    });
    let Some(c) = text else { return };
    let s = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(c.data as *const u8, c.len) }).into_owned();
    unsafe {
        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        pb.setString_forType(&NSString::from_str(&s), NSPasteboardTypeString);
    }
}

pub(crate) unsafe extern "C" fn close_surface(userdata: *mut c_void, _alive: bool) {
    let cb = userdata as *const Callbacks;
    if !cb.is_null() {
        unsafe { (*cb).send(Event::Exited(0)) };
    }
}

#[allow(dead_code)]
fn _assert_main_thread_types(_: &NSObject) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_copies_as_the_mouse_comes_up_unless_its_blank() {
        assert!(copies_on_select(Some("hello copy")), "a drag across a line");
        assert!(copies_on_select(Some("copy")), "a double-click's word");
        assert!(copies_on_select(Some("  x\n")));
        assert!(!copies_on_select(None), "a click: nothing selected");
        assert!(!copies_on_select(Some("")));
        assert!(!copies_on_select(Some("   \n  \t")), "a drag over blank cells");
    }

    #[test]
    fn function_keys_send_no_text_and_control_keys_their_letter() {
        assert_eq!(filter_text(Some("\u{F700}".into()), || None), None);
        assert_eq!(filter_text(Some("\u{3}".into()), || Some("c".into())), Some("c".into()));
        assert_eq!(filter_text(Some("a".into()), || None), Some("a".into()));
        assert_eq!(filter_text(Some("".into()), || None), None);
        assert_eq!(filter_text(Some("é".into()), || None), Some("é".into()));
    }

    #[test]
    fn modifiers_map_to_ghosttys() {
        let f = NSEventModifierFlags::Command | NSEventModifierFlags::Shift;
        assert_eq!(mods_of(f), g::MODS_SUPER | g::MODS_SHIFT);
        assert_eq!(mods_of(NSEventModifierFlags::empty()), 0);
        // the right ⌥ down: Ghostty hears which side (macos-option-as-alt = left/right)
        let right_opt = NSEventModifierFlags(NSEventModifierFlags::Option.0 | NX_DEVICERALTKEYMASK);
        assert_eq!(mods_of(right_opt), g::MODS_ALT | g::MODS_ALT_RIGHT);
    }

    #[test]
    fn a_modifier_on_its_own_is_a_press_then_a_release() {
        let left_shift = NSEventModifierFlags(NSEventModifierFlags::Shift.0 | NX_DEVICELSHIFTKEYMASK);
        assert_eq!(modifier_action(0x38, left_shift), Some(g::KEY_PRESS));
        assert_eq!(modifier_action(0x38, NSEventModifierFlags::empty()), Some(g::KEY_RELEASE));
        // the right ⇧ let go while the left is still down: the right one's release
        assert_eq!(modifier_action(0x3C, left_shift), Some(g::KEY_RELEASE));
        let both_opt = NSEventModifierFlags(NSEventModifierFlags::Option.0 | NX_DEVICELALTKEYMASK | NX_DEVICERALTKEYMASK);
        assert_eq!(modifier_action(0x3D, both_opt), Some(g::KEY_PRESS));
        let cmd = NSEventModifierFlags(NSEventModifierFlags::Command.0 | NX_DEVICELCMDKEYMASK);
        assert_eq!(modifier_action(0x37, cmd), Some(g::KEY_PRESS));
        assert_eq!(modifier_action(0x39, NSEventModifierFlags::CapsLock), Some(g::KEY_PRESS));
        assert_eq!(modifier_action(0x00, NSEventModifierFlags::Shift), None, "a, not a modifier");
    }

    /// Registering the class checks its methods against AppKit's (objc2 verifies the encodings in debug builds), with
    /// no window: the view is an input-method client, and takes modifier-only keys.
    #[test]
    fn the_view_is_an_input_method_client() {
        use objc2::{ClassType, sel};
        let cls = TermView::class();
        let proto = objc2::runtime::AnyProtocol::get(c"NSTextInputClient").expect("AppKit's protocol");
        assert!(cls.conforms_to(proto), "AppKit gives the view an input context only if it conforms");
        for s in [
            sel!(insertText:replacementRange:),
            sel!(setMarkedText:selectedRange:replacementRange:),
            sel!(unmarkText),
            sel!(hasMarkedText),
            sel!(markedRange),
            sel!(firstRectForCharacterRange:actualRange:),
            sel!(validAttributesForMarkedText),
            sel!(doCommandBySelector:),
            sel!(flagsChanged:),
            sel!(keyDown:),
        ] {
            assert!(cls.instance_method(s).is_some(), "{s:?}");
        }
    }

    /// What Ghostty heard from the key path.
    #[derive(Default)]
    struct Heard(RefCell<Vec<Said>>);

    #[derive(Debug, PartialEq)]
    enum Said {
        Preedit(Option<String>),
        Text(String),
        Key(Option<String>, bool),
    }

    impl Ghostty for Heard {
        fn preedit(&self, text: Option<&str>) {
            self.0.borrow_mut().push(Said::Preedit(text.map(str::to_string)));
        }

        fn text(&self, text: &str) {
            self.0.borrow_mut().push(Said::Text(text.into()));
        }

        fn key(&self, text: Option<String>, composing: bool) {
            self.0.borrow_mut().push(Said::Key(text, composing));
        }
    }

    /// ⌥e then e with option_as_meta = "none", answered as AppKit's input method answers keys from the keyboard
    /// (ABC layout): ⌥e marks ´, e commits é. Ghostty draws ´ at the cursor while the input method has it, then gets é
    /// as the key's text, and never a bare e.
    #[test]
    fn option_e_then_e_composes_e_acute_through_the_input_method() {
        let left_opt = NSEventModifierFlags(NSEventModifierFlags::Option.0 | NX_DEVICELALTKEYMASK);
        // "none": Ghostty's translation keeps ⌥, so the input method gets ⌥e itself (the very event: it composes)
        assert_eq!(translated_flags(left_opt, g::MODS_ALT), left_opt);
        // "both": ⌥ is Meta, out of the translation (⌥e types e, and Ghostty sends it with ⌥: Esc e)
        assert_eq!(translated_flags(left_opt, 0), NSEventModifierFlags(NX_DEVICELALTKEYMASK));

        let ime = Compose::default();
        let heard = Heard::default();
        // ⌥e: a dead key has no characters of its own; the input method marks ´
        ime.key_down(&heard, || ime.mark(&heard, "´".into()), || None);
        // e: it commits é
        ime.key_down(&heard, || ime.insert(&heard, "é".into()), || Some("e".into()));
        assert_eq!(
            heard.0.take(),
            vec![
                Said::Preedit(Some("´".into())),
                Said::Key(None, true),
                // cleared as it commits, and after the key, as Ghostty's own view does
                Said::Preedit(None),
                Said::Preedit(None),
                Said::Key(Some("é".into()), false),
            ]
        );
        assert!(!ime.has_marked());

        // the character viewer, outside a key: typed text, not a key
        ime.insert(&heard, "ü".into());
        assert_eq!(heard.0.take(), vec![Said::Text("ü".into())]);
    }

    /// The Air's self-test, in numbers: a 1000×700 window, the terminal inset 8 points in its slot (17,103 966×580).
    /// A hole is the overlay's part over the terminal, in the clipping view's coordinates (bottom-left), where AppKit's
    /// `hitTest:` on the terminal's view looks.
    #[test]
    fn an_overlays_hole_is_where_the_overlay_is_over_the_terminal() {
        let b = |x: f32, y: f32, w: f32, h: f32| Bounds::new(gpui::point(px(x), px(y)), gpui::size(px(w), px(h)));
        let p = Placed { bounds: b(17., 103., 966., 580.), clip: b(0., 0., 1000., 700.), parent_h: 700., scale: 2. };
        assert_eq!(p.clip_frame(false), rect(17., 17., 966., 580.));
        assert_eq!(p.in_clip(p.bounds, false), rect(0., 0., 966., 580.), "the terminal fills its clip");
        let at = |x: f32, y: f32| p.in_clip(b(x, y, 0., 0.), false).origin;

        // an overlay on the terminal: the hole is the overlay
        let overlay = b(64., 200., 352., 144.);
        let holes = p.holes(&[overlay], false);
        assert_eq!(holes.len(), 1);
        assert_eq!(p.in_window(holes[0], false), overlay);
        // a click just inside its bottom-right is the overlay's; just past it, the terminal's
        assert!(contains(&holes[0], at(415.5, 343.5)));
        assert!(!contains(&holes[0], at(416.5, 343.5)) && !contains(&holes[0], at(415.5, 344.5)));

        // the Air's overlay, (64,96) 352×144, starts above the terminal (over the slot round it, which is GPUI's own):
        // its hole is (47,443) 352×137, the 7 points over the terminal's top edge cut
        let holes = p.holes(&[b(64., 96., 352., 144.)], false);
        assert_eq!(holes, vec![rect(47., 443., 352., 137.)]);
        assert_eq!(p.in_window(holes[0], false), b(64., 103., 352., 137.));
        // just inside its bottom-right, and where the self-test clicks (40 in, 22 up from its padding box's bottom)
        assert!(contains(&holes[0], at(415.5, 239.5)) && contains(&holes[0], at(105., 217.)));

        // beside the terminal: no hole
        assert!(p.holes(&[b(0., 0., 16., 50.)], false).is_empty());
    }

    #[test]
    fn the_input_methods_text_comes_as_a_string_or_an_attributed_one() {
        let plain = NSString::from_str("é");
        assert_eq!(text_of(&plain), "é");
        let attributed = NSAttributedString::from_nsstring(&NSString::from_str("日本"));
        assert_eq!(text_of(&attributed), "日本");
    }
}
