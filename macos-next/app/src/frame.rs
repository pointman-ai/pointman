//! The main window's frame, kept from launch to launch in the settings file's `[window]` (VEL-78), as a Mac app reopens
//! its window where and how big you left it (the Mac app's WindowGroup does). A move, a resize or full screen is
//! written once it settles; the next launch opens there, on the same screen, full screen if it was. A frame whose
//! screen is gone, or that runs off a smaller one, is pulled back whole into the part of a screen the menu bar and the
//! Dock leave. None kept: 1280×800 (or as much as fits there), centred there.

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
/// room left for the menu bar on a screen whose visible area AppKit didn't give (a notched MacBook's is 37 pt; every
/// screen has one while Displays have separate Spaces, the Mac's default)
pub const MENU_BAR: f32 = 38.;
/// a move or resize settles this long before it's written: a drag is one write, not one a frame
pub const SETTLE: Duration = Duration::from_millis(500);

/// A screen as placing sees it: its display's UUID, its size in points (gpui's display bounds start at 0,0), and its
/// visible area: the part a window can use without going under the menu bar or the Dock (AppKit's `visibleFrame`)
#[derive(Clone, Debug)]
pub struct Screen {
    pub uuid: Option<String>,
    pub width: f32,
    pub height: f32,
    pub visible: Area,
}

/// A rectangle in points from a screen's top left
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Screen {
    /// A screen `width` × `height` whose visible area is `visible`, else (None: AppKit didn't say) all of it below a
    /// menu bar's room (MENU_BAR).
    pub fn new(uuid: Option<String>, width: f32, height: f32, visible: Option<Area>) -> Self {
        let below_bar = Area { x: 0., y: MENU_BAR.min(height), width, height: (height - MENU_BAR).max(0.) };
        Screen { uuid, width, height, visible: visible.unwrap_or(below_bar) }
    }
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
/// with the menu bar. Kept and whole on its own screen: exactly there (even with its foot under the Dock, if that's
/// where it was left). Its screen gone (or none said): on the main screen, centred in its visible area, at its size.
/// Running off its screen (a smaller display, a lower resolution): pulled back whole into its visible area. The first
/// launch: centred in the main screen's visible area, as big as FIRST or as much of it as fits there.
///
/// AppKit fits a window taller than the visible area to it, and moves one whose top is under the menu bar, as gpui
/// first puts it on screen (mac/window.rs `open`: `orderFront` before `setFrameTopLeftPoint`). So "exactly there" also
/// needs the top in the visible area and the height no more than it: else the window opens somewhere it wasn't asked.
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
    let v = s.visible;
    // centred on whole points: a half point there and AppKit opens the window a point taller than asked
    let centred = |w: f32, h: f32| (v.x + ((v.width - w) / 2.).floor(), v.y + ((v.height - h) / 2.).floor());
    let Some(k) = kept else {
        let (w, h) = (FIRST.0.min(v.width), FIRST.1.min(v.height));
        let (x, y) = centred(w, h);
        return Place { screen: ix, x, y, width: w, height: h, full_screen: false };
    };
    let full_screen = k.full_screen;
    let (w, h) = (k.width.max(LEAST.0), k.height.max(LEAST.1));
    // its place counts only on its own screen (or with no screen said: the main one)
    let at = if found.is_some() || k.screen.is_none() { k.x.zip(k.y) } else { None };
    if let Some((x, y)) = at
        && x >= 0.
        && y >= v.y
        && x + w <= s.width
        && y + h <= s.height
        && h <= v.height
    {
        return Place { screen: ix, x, y, width: w, height: h, full_screen };
    }
    let (w, h) = (w.min(v.width), h.min(v.height));
    // (min then max, never f32::clamp: a visible area smaller than the least size mustn't panic)
    let (x, y) = match at {
        Some((x, y)) => (x.min(v.x + v.width - w).max(v.x), y.min(v.y + v.height - h).max(v.y)),
        None => centred(w, h),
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
            let (width, height) = (f32::from(b.size.width), f32::from(b.size.height));
            Screen::new(d.uuid().ok().map(|u| u.to_string()), width, height, visible_area(u32::from(d.id()), width, height))
        })
        .collect();
    (screens, displays.iter().map(|d| d.id()).collect(), main)
}

/// The visible area of the display `id` (a CGDirectDisplayID) that's `width` × `height` points, from AppKit: its
/// NSScreen's `visibleFrame`, from the screen's top left, on whole points inside it. None off the main thread, with no
/// such screen, or in this crate's tests (the test platform's display is id 1, as a real built-in screen often is).
#[cfg(all(target_os = "macos", not(test)))]
fn visible_area(id: u32, width: f32, height: f32) -> Option<Area> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;
    use objc2_foundation::{NSNumber, NSString};
    let mtm = MainThreadMarker::new()?;
    let key = NSString::from_str("NSScreenNumber");
    let screen = NSScreen::screens(mtm).iter().find(|s| {
        s.deviceDescription().objectForKey(&key).and_then(|n| n.downcast::<NSNumber>().ok()).is_some_and(|n| n.unsignedIntValue() == id)
    })?;
    let (frame, visible) = (screen.frame(), screen.visibleFrame());
    // the same screen as gpui's display, or nothing
    if (frame.size.width as f32 - width).abs() > 0.5 || (frame.size.height as f32 - height).abs() > 0.5 {
        return None;
    }
    // AppKit's y goes up from the bottom of the main screen: from this screen's top, the visible area starts below the
    // gap between the two tops
    let left = visible.origin.x - frame.origin.x;
    let top = (frame.origin.y + frame.size.height) - (visible.origin.y + visible.size.height);
    let (x0, y0) = (left.ceil() as f32, top.ceil() as f32);
    let (x1, y1) = (((left + visible.size.width).floor() as f32).min(width), ((top + visible.size.height).floor() as f32).min(height));
    Some(Area { x: x0, y: y0, width: (x1 - x0).max(0.), height: (y1 - y0).max(0.) })
}

#[cfg(not(all(target_os = "macos", not(test))))]
fn visible_area(_id: u32, _width: f32, _height: f32) -> Option<Area> {
    None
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

    /// a screen `width` × `height` with a menu bar `bar` high and a Dock `dock` high along its foot
    fn screen(uuid: &str, width: f32, height: f32, bar: f32, dock: f32) -> Screen {
        Screen::new(Some(uuid.into()), width, height, Some(Area { x: 0., y: bar, width, height: height - bar - dock }))
    }

    /// a 13" Air's notched screen (1470×956 pt, 37 pt menu bar, a 70 pt Dock) and a 2560×1440 one beside it
    fn two() -> Vec<Screen> {
        vec![screen("AIR-0001", 1470., 956., 37., 70.), screen("BIG-0002", 2560., 1440., 25., 0.)]
    }

    /// the Air airlane checks on (46470): 1440×900 pt, 25 pt menu bar, and a Dock 88 pt high, so 787 pt between them
    fn air_900() -> Vec<Screen> {
        vec![screen("AIR-0900", 1440., 900., 25., 88.)]
    }

    #[test]
    fn first_launch_is_centred_in_what_the_menu_bar_and_dock_leave() {
        // 1280×800 doesn't fit above that Dock: AppKit cut it to 787 and its foot went under the Dock (top at 50)
        assert_eq!(place(None, &air_900(), 0), Place { screen: 0, x: 80., y: 25., width: 1280., height: 787., full_screen: false });
        let low_dock = vec![screen("AIR-0900", 1440., 900., 25., 25.)];
        assert_eq!(place(None, &low_dock, 0), Place { screen: 0, x: 80., y: 50., width: 1280., height: 800., full_screen: false }, "a 25 pt Dock: 1280×800 fits, centred between bar and Dock");
        let left_dock = vec![Screen::new(None, 1440., 900., Some(Area { x: 70., y: 25., width: 1370., height: 875. }))];
        assert_eq!((place(None, &left_dock, 0).x, place(None, &left_dock, 0).y), (115., 62.), "the Dock on the left: centred right of it");
        assert_eq!(place(None, &two(), 1).screen, 1, "on the screen with the menu bar");
        let unknown = vec![Screen::new(None, 1470., 956., None)];
        assert_eq!(place(None, &unknown, 0), Place { screen: 0, x: 95., y: 97., width: 1280., height: 800., full_screen: false }, "no visible area from AppKit: below a menu bar's room");
        let m4 = vec![Screen::new(None, 2056., 1329., Some(Area { x: 0., y: 25., width: 2056., height: 1229. }))];
        assert_eq!((place(None, &m4, 0).x, place(None, &m4, 0).y), (388., 239.), "whole points: at a half point AppKit opened it 801 high");
    }

    #[test]
    fn a_kept_frame_comes_back_where_it_was_on_its_own_screen() {
        let k = frame(300., 120., 1600., 1000., Some("BIG-0002"));
        assert_eq!(place(Some(&k), &two(), 0), Place { screen: 1, x: 300., y: 120., width: 1600., height: 1000., full_screen: false });
        let k = frame(10., 25., 1200., 787., Some("air-0900"));
        assert_eq!(place(Some(&k), &air_900(), 0), Place { screen: 0, x: 10., y: 25., width: 1200., height: 787., full_screen: false }, "the UUID in any case; just under the menu bar, as tall as it can be");
        let k = frame(80., 50., 1280., 787., Some("AIR-0900"));
        assert_eq!(place(Some(&k), &air_900(), 0).y, 50., "its foot under the Dock is where it was left: left there");
        let full = WindowFrame { full_screen: true, ..frame(300., 120., 1600., 1000., Some("BIG-0002")) };
        assert_eq!(place(Some(&full), &two(), 0), Place { screen: 1, x: 300., y: 120., width: 1600., height: 1000., full_screen: true }, "full screen, on its screen, with the frame it goes back to");
    }

    #[test]
    fn a_frame_appkit_would_move_or_cut_is_placed_where_it_will_open() {
        // whole on the screen, but its top under the menu bar: AppKit would move it down, so it's placed there
        let k = frame(200., 10., 900., 600., Some("AIR-0900"));
        assert_eq!(place(Some(&k), &air_900(), 0), Place { screen: 0, x: 200., y: 25., width: 900., height: 600., full_screen: false });
        // whole on the screen, but taller than bar to Dock: AppKit would cut it, so it's cut to bar to Dock here
        let k = frame(0., 30., 1280., 850., Some("AIR-0900"));
        assert_eq!(place(Some(&k), &air_900(), 0), Place { screen: 0, x: 0., y: 25., width: 1280., height: 787., full_screen: false });
    }

    #[test]
    fn a_frame_whose_screen_is_gone_comes_back_whole_on_the_main_screen() {
        // it was on the big screen, far right; that's unplugged now
        let k = frame(1900., 300., 1600., 1000., Some("BIG-0002"));
        let air = &two()[..1];
        assert_eq!(place(Some(&k), air, 0), Place { screen: 0, x: 0., y: 37., width: 1470., height: 849., full_screen: false }, "no bigger than the Air between its menu bar and Dock");
        let k = frame(1900., 300., 1000., 700., Some("BIG-0002"));
        assert_eq!(place(Some(&k), air, 0), Place { screen: 0, x: 235., y: 111., width: 1000., height: 700., full_screen: false }, "its size kept, centred: the old place was another screen's");
        let full = WindowFrame { full_screen: true, ..k };
        assert!(place(Some(&full), air, 0).full_screen, "full screen still, on the screen there is");
    }

    #[test]
    fn a_frame_that_runs_off_its_screen_is_pulled_back_onto_it() {
        // the same screen at a lower resolution: what was whole on it now runs off the right and the bottom
        let small = vec![Screen::new(Some("BIG-0002".into()), 1280., 720., None)];
        let k = frame(700., 400., 1000., 600., Some("BIG-0002"));
        assert_eq!(place(Some(&k), &small, 0), Place { screen: 0, x: 280., y: 120., width: 1000., height: 600., full_screen: false });
        let k = frame(-500., -40., 3000., 2000., Some("BIG-0002"));
        assert_eq!(place(Some(&k), &small, 0), Place { screen: 0, x: 0., y: MENU_BAR, width: 1280., height: 720. - MENU_BAR, full_screen: false });
        let k = frame(700., 400., 1000., 600., Some("AIR-0900"));
        assert_eq!(place(Some(&k), &air_900(), 0), Place { screen: 0, x: 440., y: 212., width: 1000., height: 600., full_screen: false }, "pulled back above the Dock, not just onto the screen");
    }

    #[test]
    fn a_scratch_files_size_alone_opens_centred_at_that_size() {
        // the 820 pt still (VEL-75's fold): `[window] width = 820, height = 600`, nothing else
        let k = WindowFrame { x: None, y: None, width: 820., height: 600., screen: None, full_screen: false };
        assert_eq!(place(Some(&k), &two(), 0), Place { screen: 0, x: 325., y: 161., width: 820., height: 600., full_screen: false });
        let tiny = WindowFrame { width: 1., height: 1., ..k };
        assert_eq!((place(Some(&tiny), &two(), 0).width, place(Some(&tiny), &two(), 0).height), LEAST, "a window you can use");
        let k = frame(40., 60., 900., 600., None);
        assert_eq!((place(Some(&k), &two(), 1).screen, place(Some(&k), &two(), 1).x), (1, 40.), "a place with no screen said: on the main one");
    }

    #[test]
    fn no_screens_and_a_screen_smaller_than_its_menu_bar_still_place_it() {
        assert_eq!(place(None, &[], 0), Place { screen: 0, x: 0., y: 0., width: 1280., height: 800., full_screen: false });
        let odd = vec![Screen::new(None, 300., 20., None)];
        let p = place(Some(&frame(500., 500., 900., 600., None)), &odd, 0);
        assert_eq!((p.x, p.y, p.width, p.height), (0., 20., 300., 0.), "no panic");
        assert_eq!(place(None, &odd, 0).height, 0., "no panic at first launch either");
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
            // the test platform's one screen is 1920×1080, and gives no visible area: below a menu bar's room
            assert_eq!(window.bounds(), Bounds::new(point(px(460.), px(209.)), size(px(1000.), px(700.))), "whole on this screen, centred");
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
