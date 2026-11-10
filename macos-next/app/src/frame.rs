//! The main window's frame, kept from launch to launch in the settings file's `[window]` (VEL-78), as a Mac app reopens
//! its window where and how big you left it (the Mac app's WindowGroup does). A move, a resize or full screen is
//! written once it settles; the next launch opens there, on the same screen, full screen if it was. A frame whose
//! screen is gone, or that runs off a smaller one, is pulled back whole onto a screen. None kept: centred at 1280×800,
//! as it always opened.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Bounds, Context, DisplayId, Task, Window, WindowBounds, point, px, size};
use next_theme::settings::WindowFrame;

/// the window's size with no frame kept
pub const FIRST: (f32, f32) = (1280., 800.);
/// the least a kept frame opens at, so a hand-written `width = 1` still gives a window you can use
pub const LEAST: (f32, f32) = (400., 300.);
/// room left above a window pulled back onto a screen, for its menu bar (a notched MacBook's is 37 pt; every screen has
/// one while Displays have separate Spaces, the Mac's default)
pub const MENU_BAR: f32 = 38.;
/// a move or resize settles this long before it's written: a drag is one write, not one a frame
pub const SETTLE: Duration = Duration::from_millis(500);

/// A screen as placing sees it: its display's UUID and its size in points (gpui's display bounds start at 0,0)
#[derive(Clone, Debug)]
pub struct Screen {
    pub uuid: Option<String>,
    pub width: f32,
    pub height: f32,
}

/// Where the window opens: on `screens[screen]`, `x`, `y` points from its top left, `width` × `height`, and whether
/// full screen (the frame is then the one it goes back to)
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub screen: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub full_screen: bool,
}

/// Where the window opens, from the frame `kept` (None: first launch) and the screens there are now, `main` the one
/// with the menu bar. Kept and whole on its own screen: exactly there. Its screen gone (or none said): on the main
/// screen, centred, at its size. Running off its screen (a smaller display, a lower resolution): pulled back whole,
/// no bigger than the screen below its menu bar.
pub fn place(kept: Option<&WindowFrame>, screens: &[Screen], main: usize) -> Place {
    let found = kept
        .and_then(|k| k.screen.as_deref())
        .and_then(|u| screens.iter().position(|s| s.uuid.as_deref().is_some_and(|v| v.eq_ignore_ascii_case(u))));
    let ix = found.unwrap_or(main.min(screens.len().saturating_sub(1)));
    let Some(s) = screens.get(ix) else {
        // no screen to place it on (none reported): the frame as it is, else the first size at the corner, as gpui does
        let (x, y, width, height) = kept.map_or((0., 0., FIRST.0, FIRST.1), |k| (k.x.unwrap_or(0.), k.y.unwrap_or(0.), k.width, k.height));
        return Place { screen: 0, x, y, width, height, full_screen: kept.is_some_and(|k| k.full_screen) };
    };
    let Some(k) = kept else {
        let (w, h) = (FIRST.0.min(s.width), FIRST.1.min(s.height));
        // centred on whole points: a half point there and AppKit opens the window a point taller than asked
        return Place { screen: ix, x: ((s.width - w) / 2.).floor(), y: ((s.height - h) / 2.).floor(), width: w, height: h, full_screen: false };
    };
    let full_screen = k.full_screen;
    let (w, h) = (k.width.max(LEAST.0), k.height.max(LEAST.1));
    // its place counts only on its own screen (or with no screen said: the main one)
    let at = if found.is_some() || k.screen.is_none() { k.x.zip(k.y) } else { None };
    if let Some((x, y)) = at
        && x >= 0.
        && y >= 0.
        && x + w <= s.width
        && y + h <= s.height
    {
        return Place { screen: ix, x, y, width: w, height: h, full_screen };
    }
    let (w, h) = (w.min(s.width), h.min((s.height - MENU_BAR).max(0.)));
    // (min then max, never f32::clamp: a screen smaller than its menu bar's room mustn't panic)
    let (x, y) = match at {
        Some((x, y)) => (x.min(s.width - w).max(0.), y.min(s.height - h).max(MENU_BAR.min(s.height - h))),
        None => (((s.width - w) / 2.).floor(), ((s.height - h) / 2.).floor().max(MENU_BAR.min(s.height - h))),
    };
    Place { screen: ix, x, y, width: w, height: h, full_screen }
}

/// The screens there are now, and which one has the menu bar.
pub fn screens(cx: &App) -> (Vec<Screen>, Vec<DisplayId>, usize) {
    let displays = cx.displays();
    let main = cx.primary_display().and_then(|p| displays.iter().position(|d| d.id() == p.id())).unwrap_or(0);
    let screens = displays
        .iter()
        .map(|d| {
            let b = d.bounds();
            Screen { uuid: d.uuid().ok().map(|u| u.to_string()), width: f32::from(b.size.width), height: f32::from(b.size.height) }
        })
        .collect();
    (screens, displays.iter().map(|d| d.id()).collect(), main)
}

/// Where the main window opens, from the frame kept in the settings file `file` (None: as at first launch, for a bench
/// run): its bounds, full screen if it was, and its screen.
pub fn open_at(file: Option<&Path>, cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let (screens, ids, main) = screens(cx);
    let kept = file.and_then(WindowFrame::load_from);
    let p = place(kept.as_ref(), &screens, main);
    let bounds = Bounds::new(point(px(p.x), px(p.y)), size(px(p.width), px(p.height)));
    (if p.full_screen { WindowBounds::Fullscreen(bounds) } else { WindowBounds::Windowed(bounds) }, ids.get(p.screen).copied())
}

/// The window's frame as it would be kept: where it is on its screen (full screen: the frame it goes back to).
pub fn frame_of(window: &Window, cx: &App) -> WindowFrame {
    let b = window.window_bounds().get_bounds();
    WindowFrame {
        x: Some(f32::from(b.origin.x)),
        y: Some(f32::from(b.origin.y)),
        width: f32::from(b.size.width),
        height: f32::from(b.size.height),
        screen: window.display(cx).and_then(|d| d.uuid().ok()).map(|u| u.to_string()),
        full_screen: window.is_fullscreen(),
    }
}

/// Keeps `window`'s frame in the settings file `file`: written once a move, a resize or full screen has settled
/// (SETTLE), and at quit if one hadn't yet. Only what changed is written (`WindowFrame::save_to`).
pub fn keep<T: 'static>(file: PathBuf, window: &mut Window, cx: &mut Context<T>) {
    let waiting: Rc<RefCell<Option<WindowFrame>>> = Rc::default();
    let mut settling: Option<Task<()>> = None;
    let (w, f) = (waiting.clone(), file.clone());
    cx.observe_window_bounds(window, move |_, window, cx| {
        *w.borrow_mut() = Some(frame_of(window, cx));
        let (w, f) = (w.clone(), f.clone());
        // the last one's timer goes with it (a dropped task is cancelled)
        drop(settling.replace(cx.spawn(async move |_, cx| {
            cx.background_executor().timer(SETTLE).await;
            if let Some(frame) = w.borrow_mut().take() {
                let _ = frame.save_to(&f);
            }
        })));
    })
    .detach();
    cx.on_app_quit(move |_, _| {
        if let Some(frame) = waiting.borrow_mut().take() {
            let _ = frame.save_to(&file);
        }
        async {}
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext, TestAppContext, VisualTestContext, WindowOptions};

    fn frame(x: f32, y: f32, width: f32, height: f32, screen: Option<&str>) -> WindowFrame {
        WindowFrame { x: Some(x), y: Some(y), width, height, screen: screen.map(str::to_string), full_screen: false }
    }

    /// the Air's built-in screen (1470×956 pt) and a 2560×1440 one beside it
    fn two() -> Vec<Screen> {
        vec![
            Screen { uuid: Some("AIR-0001".into()), width: 1470., height: 956. },
            Screen { uuid: Some("BIG-0002".into()), width: 2560., height: 1440. },
        ]
    }

    #[test]
    fn first_launch_is_centred_at_1280_by_800_as_before() {
        assert_eq!(place(None, &two(), 0), Place { screen: 0, x: 95., y: 78., width: 1280., height: 800., full_screen: false });
        assert_eq!(place(None, &two(), 1).screen, 1, "on the screen with the menu bar");
        let m4 = vec![Screen { uuid: None, width: 2056., height: 1329. }];
        assert_eq!((place(None, &m4, 0).x, place(None, &m4, 0).y), (388., 264.), "whole points: at 264.5 AppKit opened it 801 high");
    }

    #[test]
    fn a_kept_frame_comes_back_where_it_was_on_its_own_screen() {
        let k = frame(300., 120., 1600., 1000., Some("BIG-0002"));
        assert_eq!(place(Some(&k), &two(), 0), Place { screen: 1, x: 300., y: 120., width: 1600., height: 1000., full_screen: false });
        let k = frame(10., 25., 1200., 900., Some("air-0001"));
        assert_eq!(place(Some(&k), &two(), 1), Place { screen: 0, x: 10., y: 25., width: 1200., height: 900., full_screen: false }, "the UUID in any case; just under a 24 pt menu bar is where you left it");
        let full = WindowFrame { full_screen: true, ..frame(300., 120., 1600., 1000., Some("BIG-0002")) };
        assert_eq!(place(Some(&full), &two(), 0), Place { screen: 1, x: 300., y: 120., width: 1600., height: 1000., full_screen: true }, "full screen, on its screen, with the frame it goes back to");
    }

    #[test]
    fn a_frame_whose_screen_is_gone_comes_back_whole_on_the_main_screen() {
        // it was on the big screen, far right; that's unplugged now
        let k = frame(1900., 300., 1600., 1000., Some("BIG-0002"));
        let air = &two()[..1];
        assert_eq!(place(Some(&k), air, 0), Place { screen: 0, x: 0., y: MENU_BAR, width: 1470., height: 956. - MENU_BAR, full_screen: false }, "no bigger than the Air below its menu bar");
        let k = frame(1900., 300., 1000., 700., Some("BIG-0002"));
        assert_eq!(place(Some(&k), air, 0), Place { screen: 0, x: 235., y: 128., width: 1000., height: 700., full_screen: false }, "its size kept, centred: the old place was another screen's");
        let full = WindowFrame { full_screen: true, ..k };
        assert!(place(Some(&full), air, 0).full_screen, "full screen still, on the screen there is");
    }

    #[test]
    fn a_frame_that_runs_off_its_screen_is_pulled_back_onto_it() {
        // the same screen at a lower resolution: what was whole on it now runs off the right and the bottom
        let small = vec![Screen { uuid: Some("BIG-0002".into()), width: 1280., height: 720. }];
        let k = frame(700., 400., 1000., 600., Some("BIG-0002"));
        assert_eq!(place(Some(&k), &small, 0), Place { screen: 0, x: 280., y: 120., width: 1000., height: 600., full_screen: false });
        let k = frame(-500., -40., 3000., 2000., Some("BIG-0002"));
        assert_eq!(place(Some(&k), &small, 0), Place { screen: 0, x: 0., y: MENU_BAR, width: 1280., height: 720. - MENU_BAR, full_screen: false });
    }

    #[test]
    fn a_scratch_files_size_alone_opens_centred_at_that_size() {
        // the 820 pt still (VEL-75's fold): `[window] width = 820, height = 600`, nothing else
        let k = WindowFrame { x: None, y: None, width: 820., height: 600., screen: None, full_screen: false };
        assert_eq!(place(Some(&k), &two(), 0), Place { screen: 0, x: 325., y: 178., width: 820., height: 600., full_screen: false });
        let tiny = WindowFrame { width: 1., height: 1., ..k };
        assert_eq!((place(Some(&tiny), &two(), 0).width, place(Some(&tiny), &two(), 0).height), LEAST, "a window you can use");
        let k = frame(40., 60., 900., 600., None);
        assert_eq!((place(Some(&k), &two(), 1).screen, place(Some(&k), &two(), 1).x), (1, 40.), "a place with no screen said: on the main one");
    }

    #[test]
    fn no_screens_and_a_screen_smaller_than_its_menu_bar_still_place_it() {
        assert_eq!(place(None, &[], 0), Place { screen: 0, x: 0., y: 0., width: 1280., height: 800., full_screen: false });
        let odd = vec![Screen { uuid: None, width: 300., height: 20. }];
        let p = place(Some(&frame(500., 500., 900., 600., None)), &odd, 0);
        assert_eq!((p.x, p.y, p.width, p.height), (0., 20., 300., 0.), "no panic");
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("next-frame-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("settings.toml")
    }

    fn open(file: &Path, cx: &mut TestAppContext) -> VisualTestContext {
        let handle = cx.update(|cx| {
            let (bounds, display_id) = open_at(Some(file), cx);
            cx.open_window(WindowOptions { window_bounds: Some(bounds), display_id, ..Default::default() }, |_, cx| cx.new(|_| gpui::Empty))
                .unwrap()
        });
        let file = file.to_path_buf();
        handle.update(cx, |_, window, cx| keep(file, window, cx)).unwrap();
        VisualTestContext::from_window(handle.into(), cx)
    }

    /// The window opens at the kept frame on its screen; a resize is written once it settles, with the rest of the file
    /// kept; the next launch opens there.
    #[gpui::test]
    fn a_resize_is_kept_and_the_next_launch_opens_there(cx: &mut TestAppContext) {
        let file = scratch("resize");
        let uuid = cx.update(|cx| cx.displays()[0].uuid().unwrap().to_string());
        std::fs::write(&file, format!("theme = \"day\"\n[window]\nx = 100\ny = 60\nwidth = 900\nheight = 640\nscreen = \"{uuid}\"\n")).unwrap();
        let mut w = open(&file, cx);
        w.update(|window, _| assert_eq!(window.bounds(), Bounds::new(point(px(100.), px(60.)), size(px(900.), px(640.)))));
        w.simulate_resize(size(px(1000.), px(700.)));
        w.run_until_parked();
        assert_eq!(WindowFrame::load_from(&file).map(|f| f.width), Some(900.), "not before it settles");
        cx.executor().advance_clock(SETTLE);
        w.run_until_parked();
        assert_eq!(WindowFrame::load_from(&file), Some(frame(100., 60., 1000., 700., Some(&uuid))));
        assert_eq!(next_theme::settings::Settings::load_from(&file).theme, "day", "the rest of the file kept");
        let mut again = open(&file, cx);
        again.update(|window, _| assert_eq!(window.bounds().size, size(px(1000.), px(700.)), "the next launch"));
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    /// Full screen comes back full screen; a frame on a screen that's gone opens whole on the one there is.
    #[gpui::test]
    fn full_screen_comes_back_and_a_gone_screens_frame_opens_on_this_one(cx: &mut TestAppContext) {
        let file = scratch("full");
        std::fs::write(&file, "[window]\nx = 3000\ny = 200\nwidth = 1000\nheight = 700\nscreen = \"GONE-SCREEN\"\nfull_screen = true\n").unwrap();
        let mut w = open(&file, cx);
        w.update(|window, _| {
            assert!(window.is_fullscreen(), "full screen, as it was left");
            // the test platform's one screen is 1920×1080
            assert_eq!(window.bounds(), Bounds::new(point(px(460.), px(190.)), size(px(1000.), px(700.))), "whole on this screen, centred");
        });
        // the first move or resize writes it as it is now: this screen's, still full screen
        w.simulate_resize(size(px(1000.), px(700.)));
        cx.executor().advance_clock(SETTLE);
        w.run_until_parked();
        let kept = WindowFrame::load_from(&file).unwrap();
        let uuid = cx.update(|cx| cx.displays()[0].uuid().unwrap().to_string());
        assert_eq!((kept.x, kept.screen.as_deref(), kept.full_screen), (Some(460.), Some(uuid.as_str()), true));
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }
}
