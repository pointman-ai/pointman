//! Pointman Next: the Mac app on GPUI, beside the SwiftUI one. This opens the window; the window itself is the library
//! (lib.rs): root.rs, the sidebar's rows sidebar.rs, the menu bar menus.rs. Keys come from keys/keys.toml (next-actions),
//! themes from themes/*.toml (next-theme).

use std::time::Duration;

use gpui::{App, Application, TitlebarOptions, WindowOptions, point, prelude::*, px};
use next_theme::settings::Settings;
use next_theme::tokens::Shell;

use pointman_next::{layout, menus, root::Root};

fn main() {
    // your files' places (settings, drafts, offline copies, the device mark, caches): named here, at launch, so a test
    // (never launched here) has none of yours (VEL-150)
    pointman_next::name_your_files();
    // a panic leaves its log, and stderr goes to next.log rather than nowhere (crashlog.rs)
    pointman_next::crashlog::install(&pointman_next::crashlog::dir());
    #[cfg(feature = "bench")]
    let started = std::time::Instant::now();
    // pointman:// links macOS opens in this app (VEL-94), kept until the window takes them: one that launched the app
    // comes before the window is up
    let outside = pointman_next::root::outside::Inbox::default();
    let app = Application::new();
    {
        let outside = outside.clone();
        app.on_open_urls(move |urls| outside.push(urls));
    }
    app.run(move |cx: &mut App| {
        let settings = Settings::load();
        // James's own board (VEL-44): every client in this process held to [board] writes (read-only unless it names a
        // thread) before any is made, and nothing can loosen it after
        let board_mode = settings.board_url.as_ref().map(|_| next_live::board::writes(settings.board_writes.as_deref()));
        if let Some(w) = &board_mode {
            let _ = next_live::board::lock_process(w.clone());
        }
        pointman_next::warm::set_enabled(settings.warm_up);
        let theme = std::env::var("POINTMAN_NEXT_THEME").unwrap_or_else(|_| settings.theme.clone());
        next_theme::install(cx, &theme);
        // a key after a pause wakes the cores before its frame (warm.rs)
        cx.intercept_keystrokes(|_, _, _| pointman_next::warm::touch()).detach();
        cx.on_action(|_: &menus::Quit, cx| cx.quit());
        // a clean quit was answering: pages it marked loading don't wait for Load next launch (next-panes' loads)
        cx.on_app_quit(|_| {
            next_panes::web::loads::quitting();
            async {}
        })
        .detach();
        cx.on_action(|_: &menus::About, _| {});
        #[cfg(feature = "bench")]
        let bench_out = pointman_next::bench::enabled();
        // where you left the window, on its screen, full screen if it was: the settings file's `[window]` (frame.rs,
        // VEL-78); none kept, centred at 1280×800. A bench run always opens at that first size and keeps none.
        let settings_file = next_theme::settings::path();
        #[cfg(feature = "bench")]
        let keeps_frame = bench_out.is_none();
        #[cfg(not(feature = "bench"))]
        let keeps_frame = true;
        let (bounds, display_id) = pointman_next::frame::open_at(keeps_frame.then_some(settings_file.as_path()), cx);
        // the board: `[board] url` signed in by pairing, else a test board when the settings file names one (VEL-44),
        // never the real one then
        #[cfg(feature = "bench")]
        let launch = if bench_out.is_some() {
            next_live::Launch { board: next_board::bench_fixture(1000), status: None, test_board: None, sign_in: None, add: false }
        } else {
            next_live::open_from_settings(settings.board_url.as_deref(), settings.board_writes.as_deref(), settings.test_board.as_deref())
        };
        #[cfg(not(feature = "bench"))]
        let launch = next_live::open_from_settings(settings.board_url.as_deref(), settings.board_writes.as_deref(), settings.test_board.as_deref());
        if let Some(row) = pointman_next::test_board_row(launch.test_board.as_ref()) {
            cx.set_global(row);
        }
        let (board, status, sign_in, add) = (launch.board, launch.status, launch.sign_in, launch.add);
        // POINTMAN_NEXT_CONFIG='{"app.panes.bar":"hidden"}': your settings on the fixture board, for a still or a smoke
        // run with them set (VEL-88); never on a real or a test board
        if settings.board_url.is_none()
            && settings.test_board.is_none()
            && let Some(values) = pointman_next::config_at_launch(std::env::var("POINTMAN_NEXT_CONFIG").ok().as_deref())
        {
            let _ = board.borrow_mut().set_config(values);
        }
        #[cfg(feature = "bench")]
        let keep = if bench_out.is_some() { pointman_next::kept::Store::None } else { pointman_next::kept::Store::for_launch() };
        #[cfg(not(feature = "bench"))]
        let keep = pointman_next::kept::Store::for_launch();
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(bounds),
                    display_id,
                    // the title bar see-through over the theme's sky, as the Mac app's window (MainWindow.swift:142):
                    // each column draws its own part of the toolbar (columns.rs); the traffic lights in the sidebar's
                    // card, in line with its buttons (Shell::LIGHTS)
                    titlebar: Some(TitlebarOptions {
                        title: Some(next_ui::APP_NAME.into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(Shell::LIGHTS.0), px(Shell::LIGHTS.1))),
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    next_ui::a11y::attach(window, cx, next_ui::APP_NAME);
                    pointman_next::backdrop::attach(window);
                    #[cfg(feature = "bench")]
                    // callbacks run at the top of a tick, before it draws: the second hop is after the first frame is presented
                    window.on_next_frame(move |w, _| {
                        w.on_next_frame(move |_, _| {
                            pointman_next::bench::LAUNCH_NS.store(started.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed)
                        })
                    });
                    let root = cx.new(|cx| {
                        let mut root = Root::new(board, settings, window, cx);
                        root.layouts = layout::Layouts::load_from(&layout::path());
                        // this Mac's name among your machines, as its node was set up (the sidebar's footer)
                        root.machine_here = pointman_next::sidebar::machine_here();
                        root.load_workspaces();
                        // which test board this is, or why the fixture's open in its place
                        if let Some(line) = status {
                            // the board's mode stays on the status line (VEL-44); a test board's line is said once
                            if board_mode.is_some() {
                                root.mode = Some(line);
                            } else {
                                root.status = line;
                            }
                        }
                        root.refresh_rows();
                        root
                    });
                    next_ui::a11y::add_screen(cx, &root);
                    root
                },
            )
            .unwrap();
        window
            .update(cx, |root, window, cx| {
                // the window's own light or dark (its buttons, AppKit's controls) the theme's, as the Mac app's `.lookScheme()`
                pointman_next::root::scheme::follow_theme(window, cx);
                // the panels as the last launch left them, kept from now on (the Mac app's place and shape); a bench run keeps none
                root.restore_panels(keep, window, cx);
                // its frame kept from now on, written once a move or resize settles
                if keeps_frame {
                    pointman_next::frame::keep(settings_file, window, cx);
                }
                root.install_menus(cx);
                // a newer Pointman Next looked for a minute from now, then every four hours (a bench run looks for none)
                #[cfg(feature = "bench")]
                if bench_out.is_none() {
                    root.start_updates(window, cx);
                }
                #[cfg(not(feature = "bench"))]
                root.start_updates(window, cx);
                window.focus(&root.focus);
                // `[board] url` with no token kept for it yet: the sign-in sheet, over the fixture (sheets.rs)
                if let Some(url) = sign_in {
                    root.open_sign_in(url, std::sync::Arc::new(next_live::sign_in::ThisMac), window, cx);
                }
                // no board set, as on a new Mac: Add a Workspace, alone in the window (MB-1230)
                else if add {
                    root.open_first_workspace(std::sync::Arc::new(next_live::sign_in::ThisMac), window, cx);
                }
                // POINTMAN_NEXT_OPEN=jump|refs|new-thread|new-channel|new-dm|shortcuts|update|settings|settings-general|files|
                // files-zoomed-more|settings-security|settings-vault-item|settings-pair|needs-you-card (lib.rs): that sheet
                // (or the Settings window, or a screen) up from the start, for a still taken without pressing keys in it
                // (read once, here)
                else if let Some(action) = pointman_next::opens_at_launch(std::env::var("POINTMAN_NEXT_OPEN").ok().as_deref()) {
                    pointman_next::open_at_launch(root, action, window, cx);
                }
                // POINTMAN_NEXT_OPEN=slash:<a command>: what it opens (a form, the picker), as Return in the reply box would
                else if let Some(text) = std::env::var("POINTMAN_NEXT_OPEN").ok().and_then(|v| v.trim().strip_prefix("slash:").map(String::from)) {
                    pointman_next::slash_at_launch(root, &text, window, cx);
                }
                // POINTMAN_NEXT_OPEN=link:<a board link>: that link opened as a tap would, for a still (MB-1153: a spawn's
                // post, its roster unfolded to its row's page)
                else if let Some(link) = std::env::var("POINTMAN_NEXT_OPEN").ok().and_then(|v| v.trim().strip_prefix("link:").map(String::from)) {
                    root.open_link(&link, cx);
                }
                // POINTMAN_NEXT_SEARCH=<words>: the sidebar's search with those words and their results, for a still
                if let Ok(words) = std::env::var("POINTMAN_NEXT_SEARCH") {
                    root.search_at_launch(&words, cx);
                }
                // (POINTMAN_NEXT_NO_ACTIVATE=1: a copy for a still stays behind the person's windows, taking no focus)
                if pointman_next::activates_at_launch(std::env::var("POINTMAN_NEXT_NO_ACTIVATE").ok().as_deref()) {
                    cx.activate(true);
                }
            })
            .unwrap();
        // POINTMAN_NEXT_STILLS=<dir>: each SIGUSR1 has every open window write a still of itself there and print its
        // path, with no Screen Recording and no focus taken (stills.rs); unset, a SIGUSR1 is dropped (VEL-93)
        pointman_next::stills::follow(std::env::var(pointman_next::stills::ENV).ok().as_deref(), cx);
        // live updates again at once when this Mac wakes (wake.rs)
        pointman_next::wake::follow(window, cx);
        // every key in this window goes to its key monitor first
        let handle = window;
        let root = window.entity(cx).unwrap();
        pointman_next::monitor_keys(root, window.window_id(), cx).detach();
        #[cfg(feature = "bench")]
        if let Some(out) = bench_out {
            let n = std::env::var("POINTMAN_NEXT_BENCH_N").ok().and_then(|s| s.parse().ok()).unwrap_or(50);
            cx.spawn(async move |cx| pointman_next::bench::run(cx, handle, out, n).await).detach();
        }
        // a live board changes by itself: look at its version twice a second, and at a post being written (MB-1206)
        // eight times, so its words come as they're said rather than in lumps
        cx.spawn(async move |cx| {
            let mut writing = false;
            loop {
                for left in (0..4).rev() {
                    cx.background_executor().timer(Duration::from_millis(125)).await;
                    if writing && left > 0 && handle.update(cx, |root, _, cx| root.sync_board(cx)).is_err() {
                        return;
                    }
                }
                // and what agents arranged on this Mac's screen (VEL-85: arranged.rs), with the window to open it in
                if handle.update(cx, |root, window, cx| {
                    root.sync_board(cx);
                    writing = root.board.borrow().writing();
                    root.sync_arranged(window, cx);
                    // a call this device started or joined, its panel forward once its node has it (VEL-109)
                    root.bring_calls_forward(window, cx);
                    // and links macOS opened in this app since the last look (outside.rs)
                    let urls = outside.take();
                    if !urls.is_empty() {
                        root.open_outside(urls, cx);
                    }
                })
                .is_err()
                {
                    return;
                }
            }
        })
        .detach();
        // banners for what's for you and the Dock's badge, on the same look (root/notify.rs): permission asked once, here
        pointman_next::root::notify::start(cx);
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                if handle.update(cx, |root, window, cx| root.sync_notify(window, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        // yours, from the settings file
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if handle.update(cx, |root, window, cx| root.check_settings(window, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    });
}
