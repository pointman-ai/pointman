//! The terminal pane in a window with fixtures: `cargo run -p next-terminal --example demo-terminal`.
//!
//! Above it, a GPUI text box (to take the keys back to GPUI) and an Overlay button (a GPUI box drawn over the
//! terminal). ⌘K is a window key (Ping, as the app's ⌘K jump is), ⌃` focuses the terminal (the app's view.terminal),
//! and the Demo menu has both.
//!
//!   NEXT_TERMINAL_QUIET=1     opens the window without bringing the app forward (no one's typing lands in it)
//!   NEXT_TERMINAL_OVERLAY=1   starts with the overlay shown
//!   NEXT_TERMINAL_SELFTEST=1  runs the checks below with synthetic events, prints what it saw, and quits (quiet)
//!
//! The self-test never makes the app active (James may be typing on this Mac): it sends its events the way AppKit
//! does for a key window, through AppKit's own calls: a key goes to the window's key equivalents (GPUI's view
//! answers there for its keymap), then the main menu's, then the first responder's keyDown:; a click goes to the view
//! AppKit's hitTest: finds. Only NSApplication's sendEvent glue between them is the test's.

use gpui::{
    App, Application, Bounds, Context, Entity, FocusHandle, Focusable, KeyBinding, Menu, MenuItem, Pixels, Render,
    Window, WindowBounds, WindowOptions, actions, canvas, deferred, div, point, prelude::*, px, rems, size,
};
use next_terminal::{Phase, TerminalPane};
use next_ui::TextInput;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

actions!(terminal_demo, [Ping, FocusTerminal, ToggleOverlay, Quit]);

struct Root {
    pane: Entity<TerminalPane>,
    input: Entity<TextInput>,
    overlay: bool,
    pings: u32,
    overlay_clicks: u32,
    overlay_rect: Rc<RefCell<Option<Bounds<Pixels>>>>,
    focus: FocusHandle,
}

impl Render for Root {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = next_theme::palette(cx);
        let rect = self.overlay_rect.clone();
        let button = |id: &'static str, label: String| {
            div().id(id).px(rems(0.75)).py(rems(0.25)).rounded_md().border_1().border_color(p.edge).bg(p.surface).cursor_pointer().child(label)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context("Root")
            .on_action(cx.listener(|r, _: &Ping, _, cx| {
                r.pings += 1;
                cx.notify();
            }))
            .on_action(cx.listener(|r, _: &FocusTerminal, window, cx| {
                window.focus(&r.pane.focus_handle(cx));
            }))
            .on_action(cx.listener(|r, _: &ToggleOverlay, _, cx| {
                r.overlay = !r.overlay;
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(rems(0.75))
                    .p(rems(0.5))
                    .child(div().w(rems(18.)).child(self.input.clone()))
                    .child(button("toggle-overlay", "Overlay".into()).on_click(cx.listener(|r, _, _, cx| {
                        r.overlay = !r.overlay;
                        cx.notify();
                    })))
                    .child(div().text_xs().text_color(p.dim).child(format!("⌘K pings: {}", self.pings))),
            )
            .child(next_terminal::sweep())
            .child(div().flex_1().p(rems(0.5)).child(self.pane.clone()))
            .when(self.overlay, |d| {
                d.child(
                    deferred(
                        div()
                            .id("overlay")
                            .absolute()
                            .top(rems(6.))
                            .left(rems(4.))
                            .w(rems(22.))
                            .h(rems(9.))
                            .p(rems(1.))
                            .flex()
                            .flex_col()
                            .gap(rems(0.75))
                            .rounded_lg()
                            .bg(p.surface)
                            .border_1()
                            .border_color(p.accent)
                            .shadow_lg()
                            .child(next_terminal::cover())
                            .child(canvas(move |b, _, _| *rect.borrow_mut() = Some(b), |_, _, _, _| {}).absolute().inset_0())
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child("A GPUI overlay, over Ghostty"))
                            .child(div().text_xs().text_color(p.dim).child("The terminal is masked out under this box."))
                            .child(button("overlay-button", format!("Clicked {}", self.overlay_clicks)))
                            .on_click(cx.listener(|r, _, _, cx| {
                                r.overlay_clicks += 1;
                                cx.notify();
                            })),
                    )
                    .with_priority(1),
                )
            })
    }
}

pub fn main() {
    let selftest = std::env::var("NEXT_TERMINAL_SELFTEST").is_ok();
    let quiet = selftest || std::env::var("NEXT_TERMINAL_QUIET").is_ok();
    Application::new().run(move |cx: &mut App| {
        next_theme::install(cx, &std::env::var("POINTMAN_NEXT_THEME").unwrap_or_else(|_| "night".into()));
        next_ui::text_input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-k", Ping, None),
            KeyBinding::new("ctrl-`", FocusTerminal, None),
            KeyBinding::new("cmd-shift-o", ToggleOverlay, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![
            Menu { name: "Pointman Next".into(), items: vec![MenuItem::action("Quit", Quit)] },
            Menu {
                name: "Demo".into(),
                items: vec![
                    MenuItem::action("Ping", Ping),
                    MenuItem::action("Focus the Terminal", FocusTerminal),
                    MenuItem::action("Show or Hide the Overlay", ToggleOverlay),
                ],
            },
        ]);
        let bounds = Bounds::centered(None, size(px(1000.), px(700.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions { title: Some("Pointman Next: terminal".into()), ..Default::default() }),
                    focus: !quiet,
                    ..Default::default()
                },
                |window, cx| {
                    next_ui::a11y::attach(window, cx, "Pointman Next: terminal");
                    next_terminal::remember_window(window);
                    let pane = next_terminal::view(next_board::fixture(), cx);
                    next_ui::a11y::add_screen(cx, &pane);
                    let input = cx.new(|cx| TextInput::new(cx, "A GPUI text box"));
                    let overlay = std::env::var("NEXT_TERMINAL_OVERLAY").is_ok();
                    let root = cx.new(|cx| Root {
                        pane: pane.clone(),
                        input,
                        overlay,
                        pings: 0,
                        overlay_clicks: 0,
                        overlay_rect: Rc::default(),
                        focus: cx.focus_handle(),
                    });
                    window.focus(&pane.focus_handle(cx));
                    cx.new(|_| Frame { inner: root.into() })
                },
            )
            .unwrap();
        if !quiet {
            let _ = window.update(cx, |_, window, _| window.activate_window());
            cx.activate(true);
        }
        if selftest {
            cx.spawn(async move |cx| selftest::run(window, cx).await).detach();
        }
    });
}

/// the window's background and text, around the screen (as next_ui::demo's)
struct Frame {
    inner: gpui::AnyView,
}

impl Render for Frame {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = next_theme::palette(cx);
        div().size_full().bg(p.top).text_color(p.text).font_family(p.font.family()).text_size(rems(0.875)).child(self.inner.clone())
    }
}

mod selftest {
    use super::*;
    use gpui::{AnyWindowHandle, AsyncApp, WindowHandle};
    use next_terminal::host::KEY_EQUIVALENTS_HERE;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSView, NSWindow};
    use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID};
    use objc2_foundation::{NSPoint, NSString};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::atomic::Ordering;

    struct Checks {
        results: Vec<(String, bool, String)>,
    }

    impl Checks {
        fn check(&mut self, name: &str, ok: bool, saw: String) {
            println!("[{}] {name}: {saw}", if ok { "PASS" } else { "FAIL" });
            self.results.push((name.into(), ok, saw));
        }
    }

    /// GPUI's view and its window. Events go to them between GPUI's updates, never inside one (GPUI's handlers
    /// borrow the app, as they do for a real event).
    struct Ns {
        gv: Retained<NSView>,
        win: Retained<NSWindow>,
    }

    fn class_of(o: &objc2::runtime::AnyObject) -> String {
        o.class().name().to_string_lossy().into_owned()
    }

    impl Ns {
        fn of(w: &Window) -> Ns {
            let h = HasWindowHandle::window_handle(w).unwrap();
            let RawWindowHandle::AppKit(a) = h.as_raw() else { panic!("not AppKit") };
            let gv: Retained<NSView> = unsafe { Retained::retain(a.ns_view.as_ptr() as *mut NSView).unwrap() };
            let win = gv.window().unwrap();
            Ns { gv, win }
        }

        fn responder(&self) -> String {
            self.win.firstResponder().map(|r| class_of(&r)).unwrap_or_else(|| "none".into())
        }

        /// A click at a window point (top-left): to the view AppKit's hitTest: finds, as NSWindow sends it. Returns
        /// that view's class.
        fn click(&self, x: f32, y: f32) -> String {
            let h = self.gv.bounds().size.height;
            let loc = NSPoint::new(x as f64, h - y as f64);
            let Some(content) = self.win.contentView() else { return "none".into() };
            let at = unsafe { content.superview() }.map(|s| s.convertPoint_fromView(loc, None)).unwrap_or(loc);
            let Some(hit) = content.hitTest(at) else { return "nothing".into() };
            let name = class_of(&hit);
            for t in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
                let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                    t, loc, NSEventModifierFlags::empty(), 1.0, self.win.windowNumber(), None, 0, 1, 1.0,
                )
                .unwrap();
                if t == NSEventType::LeftMouseDown {
                    hit.mouseDown(&ev)
                } else {
                    hit.mouseUp(&ev)
                }
            }
            name
        }

        fn event(&self, t: NSEventType, chars: &str, plain: &str, code: u16, flags: NSEventModifierFlags) -> Retained<NSEvent> {
            NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                t, NSPoint::new(0., 0.), flags, 1.0, self.win.windowNumber(), None, &NSString::from_str(chars), &NSString::from_str(plain), false, code,
            )
            .unwrap()
        }

        /// A key, as NSApplication routes one for its key window: the window's key equivalents (GPUI's view answers
        /// for its keymap), then the main menu's, then the first responder's keyDown:. Returns who took it.
        fn key(&self, chars: &str, plain: &str, code: u16, flags: NSEventModifierFlags) -> &'static str {
            let who = self.route(&self.event(NSEventType::KeyDown, chars, plain, code, flags));
            self.win.sendEvent(&self.event(NSEventType::KeyUp, chars, plain, code, flags));
            who
        }

        /// A key as the keyboard makes it (a CGEvent, never posted): AppKit works its characters out from the layout,
        /// with a dead key before it, as for a real key. `key`'s are fixed: AppKit's input method sees no dead key in
        /// its ⌥e (it commits "", not ´), and its e after one stays e.
        fn real_key(&self, code: u16, flags: CGEventFlags) -> &'static str {
            let ev = |down: bool| {
                let source = CGEventSource::new(CGEventSourceStateID::Private);
                let e = CGEvent::new_keyboard_event(source.as_deref(), code, down).unwrap();
                CGEvent::set_flags(Some(&e), flags);
                NSEvent::eventWithCGEvent(&e).unwrap()
            };
            let who = self.route(&ev(true));
            self.win.sendEvent(&ev(false));
            who
        }

        fn route(&self, down: &NSEvent) -> &'static str {
            let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
            // the text input context AppKit activates for the key window (GPUI types through it)
            if let Some(ctx) = self.win.firstResponder().and_then(|r| r.downcast::<NSView>().ok()).and_then(|v| v.inputContext()) {
                ctx.activate();
            }
            if self.win.performKeyEquivalent(down) {
                "window's key equivalents"
            } else if app.mainMenu().is_some_and(|m| m.performKeyEquivalent(down)) {
                "main menu"
            } else {
                self.win.sendEvent(down);
                "first responder"
            }
        }

        /// the menu bar alone, as if the key went by the window
        fn menu_key(&self, chars: &str, code: u16, flags: NSEventModifierFlags) -> bool {
            let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
            let ev = self.event(NSEventType::KeyDown, chars, chars, code, flags);
            app.mainMenu().is_some_and(|m| m.performKeyEquivalent(&ev))
        }

        fn type_text(&self, text: &str) {
            for c in text.chars() {
                let s = c.to_string();
                self.key(&s, &s, code(c), NSEventModifierFlags::empty());
            }
        }
    }

    /// macOS's ANSI key codes for what the test types
    fn code(c: char) -> u16 {
        let s = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.";
        match c {
            '\r' => 36,
            ' ' => 49,
            _ => s.chars().position(|x| x == c).map(|p| p as u16).unwrap_or(0),
        }
    }

    fn on<R>(cx: &mut AsyncApp, any: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(any, |_, w, cx| f(w, cx)).unwrap()
    }

    pub async fn run(window: WindowHandle<super::Frame>, cx: &mut AsyncApp) {
        let ex = cx.background_executor().clone();
        let wait = |ms| ex.timer(Duration::from_millis(ms));
        let mut c = Checks { results: vec![] };
        let any: AnyWindowHandle = window.into();
        let root: Entity<Root> = cx.update_window(any, |v, _, cx| v.downcast::<super::Frame>().unwrap().read(cx).inner.clone().downcast::<Root>().unwrap()).unwrap();
        let _ = window;
        let pane = cx.update(|cx| root.read(cx).pane.clone()).unwrap();
        let input = cx.update(|cx| root.read(cx).input.clone()).unwrap();
        let ns = on(cx, any, |w, _| Ns::of(w));
        let written = |cx: &mut AsyncApp| cx.update(|cx| pane.read(cx).pty().map(|p| p.written.lock().unwrap().clone()).unwrap_or_default()).unwrap();
        let pings = |cx: &mut AsyncApp| cx.update(|cx| root.read(cx).pings).unwrap();
        let focused = |cx: &mut AsyncApp, which: u8| on(cx, any, |w, cx| if which == 0 { pane.focus_handle(cx).is_focused(w) } else { input.focus_handle(cx).is_focused(w) });
        wait(2500).await;

        // 0. the terminal is up: a shell, a surface, a size
        let (size, hidden, text) = cx.update(|cx| {
            let h = pane.read(cx).host().unwrap().clone();
            (h.size().unwrap_or_default(), h.is_hidden(), h.screen_text())
        }).unwrap();
        c.check(
            "Ghostty draws a shell in the pane",
            size.columns > 20 && !hidden && !text.trim().is_empty(),
            format!("grid {}x{}, cell {}x{} px, first line {:?}, first responder {}", size.columns, size.rows, size.cell_width_px, size.cell_height_px, text.lines().next().unwrap_or(""), ns.responder()),
        );

        // 1. a click on GPUI's text box: GPUI has the keys
        let b = cx.update(|cx| input.read(cx).bounds().unwrap()).unwrap();
        let hit = ns.click(f32::from(b.center().x), f32::from(b.center().y));
        wait(300).await;
        let typing = focused(cx, 1);
        // control: GPUI typing into its own text box here, before the terminal ever has the keys
        let who = ns.key("y", "y", 16, NSEventModifierFlags::empty());
        wait(200).await;
        let v = cx.update(|cx| input.read(cx).value().to_string()).unwrap();
        println!("[INFO] control: y typed into GPUI's text box with no terminal involved: taken by the {who}, text box {v:?}");
        cx.update(|cx| input.update(cx, |i, cx| i.set_text("", cx))).unwrap();
        c.check("a click on GPUI's text box: GPUI has the keys", typing && ns.responder().ends_with("GPUIView"), format!("hit {hit}, text box focused {typing}, first responder {}", ns.responder()));

        // 2. a click in the terminal takes the keys from GPUI
        let b = cx.update(|cx| pane.read(cx).tracked(next_terminal::A_SCREEN).unwrap()).unwrap();
        let hit = ns.click(f32::from(b.center().x), f32::from(b.center().y));
        wait(300).await;
        let pf = focused(cx, 0);
        let events = cx.update(|cx| pane.read(cx).stats.focus_events.clone()).unwrap();
        c.check(
            "a click in the terminal takes the keys",
            hit == "PointmanNextTerminalView" && ns.responder() == "PointmanNextTerminalView" && pf,
            format!("hit {hit}, first responder {}, pane focused in GPUI {pf}, focus events {events:?}", ns.responder()),
        );

        // 3. typing goes to the shell
        let w0 = written(cx).len();
        let mut whos = vec![];
        for ch in "echo hi-gpui\r".chars() {
            let s = ch.to_string();
            whos.push(ns.key(&s, &s, code(ch), NSEventModifierFlags::empty()));
        }
        wait(800).await;
        let got = String::from_utf8_lossy(&written(cx)[w0..]).into_owned();
        let text = cx.update(|cx| pane.read(cx).host().unwrap().screen_text()).unwrap();
        let n = text.matches("hi-gpui").count();
        whos.dedup();
        c.check("typing goes to the shell, and Ghostty draws its answer", got == "echo hi-gpui\r" && n >= 2, format!("taken by the {whos:?}, pty got {got:?}, screen shows hi-gpui {n}×"));

        // 4. ⌘K with the terminal focused: the window's key, not the shell's
        let eq0 = KEY_EQUIVALENTS_HERE.load(Ordering::Relaxed);
        let (p0, w0) = (pings(cx), written(cx).len());
        let who = ns.key("k", "k", 40, NSEventModifierFlags::Command);
        wait(200).await;
        let (p1, w1) = (pings(cx), written(cx).len());
        c.check(
            "⌘K with the terminal focused runs the app's action",
            p1 == p0 + 1 && w1 == w0 && ns.responder() == "PointmanNextTerminalView",
            format!("taken by the {who}, pings {p0}→{p1}, pty got {} bytes, first responder still {}, terminal's view asked for key equivalents {}×", w1 - w0, ns.responder(), KEY_EQUIVALENTS_HERE.load(Ordering::Relaxed) - eq0),
        );

        // 5. the menu bar's ⌘K item, with the terminal focused. GPUI runs a menu item's action in the active window
        // (App::dispatch_action), so this one needs the app active: the test only says what the menu did.
        let p0 = pings(cx);
        let took = ns.menu_key("k", 40, NSEventModifierFlags::Command);
        wait(200).await;
        let p1 = pings(cx);
        let active = NSApplication::sharedApplication(MainThreadMarker::new().unwrap()).isActive();
        if active {
            c.check("the menu's ⌘K item runs it too (the terminal focused)", took && p1 == p0 + 1, format!("menu took it {took}, pings {p0}→{p1}"));
        } else {
            println!("[SKIP] the menu's ⌘K item: the menu matched it ({took}); GPUI sends a menu item's action to the active window, and this test never activates the app (pings {p0}→{p1})");
        }

        // 6. ⌃C stays the shell's
        let (p0, w0) = (pings(cx), written(cx).len());
        let who = ns.key("\u{3}", "c", 8, NSEventModifierFlags::Control);
        wait(300).await;
        let got = written(cx)[w0..].to_vec();
        c.check("⌃C goes to the shell", got == b"\x03" && pings(cx) == p0, format!("taken by the {who}, pty got {got:?}"));

        // 6b. ⌥ is Meta unless you say (the SwiftUI app's): ⌥e is Esc e. With option_as_meta = "none" it composes
        // through the input method: ⌥e marks ´, then e commits é. (A US or ABC layout: ⌥e is its dead key.) Those two
        // are keys as the keyboard makes them, so the input method sees the dead key.
        let w0 = written(cx).len();
        let who = ns.key("", "e", 14, NSEventModifierFlags::Option);
        wait(300).await;
        let got = written(cx)[w0..].to_vec();
        c.check("⌥e is Esc e by default", got == b"\x1be", format!("taken by the {who}, pty got {got:?}"));
        let compose = next_theme::settings::Settings::parse("[terminal]\noption_as_meta = \"none\"\n");
        on(cx, any, |w, cx| {
            next_terminal::set_settings(&compose, cx);
            w.refresh();
        });
        wait(300).await;
        let w0 = written(cx).len();
        let who = ns.real_key(14, CGEventFlags::MaskAlternate);
        ns.real_key(14, CGEventFlags::empty());
        wait(300).await;
        let got = String::from_utf8_lossy(&written(cx)[w0..]).into_owned();
        c.check("with option_as_meta = \"none\", ⌥e e is é", got == "é", format!("taken by the {who}, pty got {got:?}"));
        on(cx, any, |w, cx| {
            next_terminal::set_settings(&next_theme::settings::Settings::default(), cx);
            w.refresh();
        });
        // the line the shell has now (Esc e, é) goes
        ns.key("\u{3}", "c", 8, NSEventModifierFlags::Control);
        wait(300).await;

        // 7. ⌘C, which GPUI doesn't bind here, comes back to Ghostty (its copy)
        let k0 = cx.update(|cx| pane.read(cx).stats.keys.len()).unwrap();
        let who = ns.key("c", "c", 8, NSEventModifierFlags::Command);
        wait(200).await;
        let got = cx.update(|cx| pane.read(cx).stats.keys[k0..].to_vec()).unwrap();
        c.check("⌘C nobody binds reaches Ghostty", got.iter().any(|k| k.0 == 8 && k.2 & 8 != 0), format!("taken by the {who}, Ghostty got {got:?}"));

        // 8. back to GPUI by a click: typing goes there; ⌃` (a GPUI key) gives the terminal the keys again
        let b = cx.update(|cx| input.read(cx).bounds().unwrap()).unwrap();
        let hit = ns.click(f32::from(b.center().x), f32::from(b.center().y));
        wait(200).await;
        let w0 = written(cx).len();
        let who = ns.key("x", "x", 7, NSEventModifierFlags::empty());
        wait(200).await;
        let v = cx.update(|cx| input.read(cx).value().to_string()).unwrap();
        let w1 = written(cx).len();
        // GPUI's text box takes no typing in a window that was never key (see the control above), so this checks where
        // the key went: to GPUI's view, not the shell
        c.check(
            "a click on GPUI gives the keys back: a key goes to GPUI, not the shell",
            who == "first responder" && w1 == w0 && ns.responder().ends_with("GPUIView") && focused(cx, 1),
            format!("hit {hit}, x taken by the {who} ({}), text box focused {}, its text {v:?}, pty got {} bytes", ns.responder(), focused(cx, 1), w1 - w0),
        );
        let who = ns.key("`", "`", 50, NSEventModifierFlags::Control);
        wait(200).await;
        let pf = focused(cx, 0);
        c.check("⌃` (GPUI's key) focuses the terminal: it has the keys", ns.responder() == "PointmanNextTerminalView" && pf, format!("taken by the {who}, first responder {}, pane focused {pf}", ns.responder()));

        // 9. a GPUI overlay over the terminal hides it there, and takes its clicks
        cx.update(|cx| root.update(cx, |r, cx| { r.overlay = true; cx.notify() })).unwrap();
        wait(300).await;
        let clicks0 = cx.update(|cx| root.read(cx).overlay_clicks).unwrap();
        let o = cx.update(|cx| *root.read(cx).overlay_rect.borrow()).unwrap().unwrap();
        let s = cx.update(|cx| pane.read(cx).tracked(next_terminal::A_SCREEN).unwrap()).unwrap();
        let in_overlay = ns.click(f32::from(o.origin.x) + 40., f32::from(o.bottom()) - 22.);
        let beside = ns.click(f32::from(s.right()) - 40., f32::from(s.bottom()) - 40.);
        wait(200).await;
        let (holes, visible) = cx.update(|cx| {
            let h = pane.read(cx).host().unwrap().clone();
            (h.holes_in_window(), h.visible().unwrap())
        }).unwrap();
        let clicks = cx.update(|cx| root.read(cx).overlay_clicks).unwrap();
        // where the hole should be, in window points: the overlay's part over the terminal. The overlay's rect is its
        // padding box, and the cover adds its 1-point border all round; the terminal is inset in its slot
        // (next_terminal::INSET), so an overlay over the slot's edge is cut there (the slot is GPUI's own).
        let cover = Bounds::from_corners(point(o.left() - px(1.), o.top() - px(1.)), point(o.right() + px(1.), o.bottom() + px(1.)));
        let want = cover.intersect(&visible);
        let near = |a: Bounds<Pixels>| {
            [a.origin.x - want.origin.x, a.origin.y - want.origin.y, a.size.width - want.size.width, a.size.height - want.size.height].iter().all(|d| f32::from(*d).abs() < 1.5)
        };
        let one = holes.len() == 1 && near(holes[0]);
        // GPUI's view is AccessKit's subclass of it once the window has an accessibility tree: AccessKitSubclassOfGPUIView
        c.check(
            "a GPUI overlay masks the terminal out under it, and takes its clicks",
            one && in_overlay.ends_with("GPUIView") && clicks == clicks0 + 1 && beside == "PointmanNextTerminalView",
            format!("holes {holes:?} (the overlay over the terminal is {want:?}, the terminal {visible:?}), click in overlay hit {in_overlay} (overlay clicks {clicks0}→{clicks}), click beside it hit {beside}"),
        );
        if std::env::var("NEXT_TERMINAL_HOLD").is_ok() {
            // in front for a still, without making the app active: the keyboard stays where it was
            ns.win.orderFrontRegardless();
            println!("[hold] overlay shown for 20 s");
            wait(20_000).await;
        }
        cx.update(|cx| root.update(cx, |r, cx| { r.overlay = false; cx.notify() })).unwrap();
        wait(300).await;
        let holes = cx.update(|cx| pane.read(cx).host().unwrap().holes()).unwrap();
        c.check("the overlay gone, the whole terminal shows", holes.is_empty(), format!("holes {holes:?}"));

        // 10. resize: Ghostty reflows, and the pty hears the new grid
        let grid = |cx: &mut AsyncApp| cx.update(|cx| {
            let p = pane.read(cx);
            (p.host().unwrap().size().unwrap(), p.pty().unwrap().winsize())
        }).unwrap();
        let (before, _) = grid(cx);
        on(cx, any, |w, _| w.resize(gpui::size(px(700.), px(480.))));
        wait(700).await;
        let (now, pty) = grid(cx);
        c.check(
            "a smaller window: Ghostty reflows and the shell hears its size",
            now.columns < before.columns && now.rows < before.rows && pty == (now.columns, now.rows),
            format!("grid {}x{} → {}x{}, pty says {}x{}", before.columns, before.rows, now.columns, now.rows, pty.0, pty.1),
        );
        on(cx, any, |w, _| w.resize(gpui::size(px(1000.), px(700.))));
        wait(700).await;
        let (now, pty) = grid(cx);
        c.check("back to 1000x700: the same grid as at first", now.columns == before.columns && now.rows == before.rows && pty == (now.columns, now.rows), format!("grid {}x{}, pty {}x{}", now.columns, now.rows, pty.0, pty.1));

        // 11. the shell exits: the pane says so over the terminal (an overlay of its own), and Open again starts one
        ns.type_text("exit\r");
        wait(1500).await;
        let (phase, holes) = cx.update(|cx| {
            let p = pane.read(cx);
            (p.phase().clone(), p.host().map(|h| h.holes()).unwrap_or_default())
        }).unwrap();
        // zsh's exit returns the last status: 130, from the ⌃C above
        let closed = matches!(phase, Phase::Closed(_));
        c.check("exit: the pane says the shell ended, over the terminal", closed && holes.len() == 1, format!("phase {phase:?}, holes {holes:?}"));
        if closed {
            wait(300).await;
            let b = cx.update(|cx| pane.read(cx).tracked(next_terminal::A_CLOSED_BUTTON0).unwrap()).unwrap();
            println!("[INFO] Open again at {b:?}");
            let hit = ns.click(f32::from(b.center().x), f32::from(b.center().y));
            wait(1500).await;
            let (phase, text) = cx.update(|cx| {
                let p = pane.read(cx);
                (p.phase().clone(), p.host().map(|h| h.screen_text()).unwrap_or_default())
            }).unwrap();
            c.check(
                "Open again: a new shell, with the keys",
                phase == Phase::Live && !text.trim().is_empty() && ns.responder() == "PointmanNextTerminalView",
                format!("hit {hit}, phase {phase:?}, first line {:?}, first responder {}", text.lines().next().unwrap_or(""), ns.responder()),
            );
        }

        // 11b. an agent's shell (MB-1235): Take back clicked: the agent's out and
        // the terminal has the keys, so what's typed next goes in it
        let local = {
            let board = next_board::fixture();
            let mut t = board.borrow().terminals().into_iter().find(|t| t.id == "term_11").unwrap();
            t.kind = next_board::pb::terminal::Kind::KIND_SHELL.into();
            let shell = cx.update(|cx| cx.new(|cx| TerminalPane::new(board, t, cx))).unwrap();
            let swapped = shell.clone();
            cx.update(|cx| root.update(cx, |r, cx| { cx.notify(); std::mem::replace(&mut r.pane, swapped) })).map(|old| (old, shell)).unwrap()
        };
        let (old, shell) = local;
        wait(500).await;
        on(cx, any, |w, cx| w.focus(&shell.focus_handle(cx)));
        cx.update(|cx| shell.update(cx, |p, cx| p.hand_to("@velocity", next_board::DriverMode::Type, cx))).unwrap();
        wait(500).await;
        let screen = |cx: &mut AsyncApp| cx.update(|cx| shell.read(cx).host().map(|h| h.screen_text()).unwrap_or_default()).unwrap();
        ns.type_text("qqone");
        wait(300).await;
        let (with_agent, keys0) = (screen(cx).contains("qqone"), ns.responder());
        let b = cx.update(|cx| shell.read(cx).tracked(next_terminal::A_TAKE_BACK)).unwrap().expect("the strip");
        let hit = ns.click(f32::from(b.center().x), f32::from(b.center().y));
        wait(500).await;
        let out = cx.update(|cx| shell.read(cx).driver().is_none()).unwrap();
        let keys1 = ns.responder();
        ns.type_text("qqtwo");
        wait(300).await;
        let after = screen(cx).contains("qqtwo");
        c.check(
            "you type in an agent's shell, and go on typing once Take back is clicked",
            with_agent && out && after,
            format!("typed with the agent in {with_agent} ({keys0}); Take back hit {hit}, taken back {out}; typed after {after} ({keys1})"),
        );
        cx.update(|cx| root.update(cx, |r, cx| { r.pane = old; cx.notify() })).unwrap();
        drop(shell);
        wait(300).await;
        on(cx, any, |w, cx| w.focus(&pane.focus_handle(cx)));
        wait(300).await;

        // 12. Done while the terminal has the keys: its view leaves the window, and GPUI's view has the keys again (AppKit
        // would leave them with the window itself, and no key would reach the app till it's reopened); a click on the
        // text box and a key go to GPUI
        let before = ns.responder();
        on(cx, any, |w, cx| pane.update(cx, |p, cx| p.run("terminal.done", w, cx)));
        wait(500).await;
        let after = ns.responder();
        let b = cx.update(|cx| input.read(cx).bounds().unwrap()).unwrap();
        let hit = ns.click(f32::from(b.center().x), f32::from(b.center().y));
        wait(200).await;
        let who = ns.key("x", "x", 7, NSEventModifierFlags::empty());
        wait(200).await;
        c.check(
            "Done with the keys: GPUI's view has them back, and a key after a click goes to GPUI",
            before == "PointmanNextTerminalView" && after.ends_with("GPUIView") && ns.responder().ends_with("GPUIView") && who == "first responder" && focused(cx, 1),
            format!("first responder {before} → {after} after Done, hit {hit}, x taken by the {who} ({}), text box focused {}", ns.responder(), focused(cx, 1)),
        );

        let failed: Vec<_> = c.results.iter().filter(|r| !r.1).map(|r| r.0.clone()).collect();
        println!("\nselftest: {} passed, {} failed{}", c.results.len() - failed.len(), failed.len(), if failed.is_empty() { String::new() } else { format!(": {}", failed.join("; ")) });
        let _ = point(px(0.), px(0.));
        cx.update(|cx| cx.quit()).ok();
    }
}
