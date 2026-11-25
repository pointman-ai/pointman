//! Where a click into the 1,000-post thread spends its frame (VEL-61), as the bench's click loop does it (bench.rs):
//! the main window on `bench_fixture(1000)`, channel grp_2, then the small thread and Planning (1,000 posts) in turn, and
//! the frame after each Planning click timed by its parts (frame_stats spans). Not run with the rest:
//!
//!     GPUI_TEST_TEXT=mac cargo test -p pointman-next --release --test thread_click_timing -- --ignored --nocapture
//!
//! `GPUI_TEST_TEXT=mac` shapes the words with Core Text as a real window does (vendored gpui's test platform; without
//! it nothing is shaped and the text costs nothing). `CLICKS` sets how many (60). The window is the app's 1280×800.
//! Two runs: no reader of the accessibility tree (round 28: nothing built per frame), and one that has asked (every
//! frame builds the tree, as every frame did before round 28).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use gpui::{AppContext as _, Bounds, TestAppContext, VisualTestContext, point, px, size};
use next_theme::settings::Settings;
use pointman_next::root::Root;
use pointman_next::sidebar::Place;

fn pct(v: &[f64], q: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[((s.len() - 1) as f64 * q).round() as usize]
}

fn ms(a: Instant, b: Instant) -> f64 {
    (b - a).as_secs_f64() * 1000.0
}

struct Run {
    /// the click's own frame (GPUI's test platform draws the window as the update's effects flush)
    frame: Vec<f64>,
    /// the frame after it, drawn by hand (in the app, only if something asks for one)
    next: Vec<f64>,
    /// from the click until a frame has drawn the new thread's posts
    shown: Vec<f64>,
    /// clicks whose own frame drew the new posts
    first_frame_shows: usize,
    /// mean ms per click of each span in the click's own frame, inclusive (spans nest)
    spans: BTreeMap<&'static str, (f64, u32)>,
    /// per click, in its own frame: render() calls and counted events (posts built)
    counts: BTreeMap<&'static str, f64>,
}

fn open(cx: &mut TestAppContext) -> (gpui::Entity<Root>, &mut VisualTestContext) {
    let dir = std::env::temp_dir().join(format!("next-click-timing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // SAFETY: before anything reads it, one test per process
    unsafe { std::env::set_var("POINTMAN_NEXT_SETTINGS", dir.join("settings.toml")) };
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let board = next_board::bench_fixture(1000);
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(800.)));
    let options = gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
    let mut root = None;
    let window = cx
        .update(|cx| {
            cx.open_window(options, |window, cx| {
                next_ui::a11y::attach_detached(window, cx, "Pointman Next");
                let r = cx.new(|cx| {
                    let mut r = Root::new(board, Settings::default(), window, cx);
                    r.refresh_rows();
                    r
                });
                next_ui::a11y::add_screen(cx, &r);
                root = Some(r.clone());
                r
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    cx.run_until_parked();
    (root.unwrap(), cx)
}

/// Eight quiet frames: the window drawn, the tree's send if one is due, 16 ms on.
fn settle(cx: &mut VisualTestContext) {
    // SETTLE=1 for a profiler: fewer quiet frames between the clicks
    let n: usize = std::env::var("SETTLE").ok().and_then(|s| s.parse().ok()).unwrap_or(8);
    for _ in 0..n {
        cx.update(|window, cx| window.draw(cx).clear());
        cx.update(next_ui::a11y::flush);
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
    }
}

/// A click's frames: its own (the update's draw), then the next one by hand, and the tree's send if one is due. The new
/// posts are shown by the first of the two that built a post item.
fn timed(cx: &mut VisualTestContext, run: &mut Run, act: impl FnOnce(&mut VisualTestContext)) {
    let _ = gpui::frame_stats::take_renders();
    let t0 = Instant::now();
    act(cx);
    let t1 = Instant::now();
    let own = gpui::frame_stats::take_renders();
    cx.update(|window, cx| window.draw(cx).clear());
    cx.update(next_ui::a11y::flush);
    let t2 = Instant::now();
    let after = gpui::frame_stats::take_renders();
    let built = |r: &[(&'static str, u64)]| r.iter().any(|(n, c)| *n == "posts: item built" && *c > 0);
    // the click's frame ends with its first paint: what the update flushes after it (the reply box pointed at the
    // thread, deferred past the frame) is a frame of its own in the app
    let first_paint = gpui::frame_stats::events_between(t0, t1).iter().filter(|e| e.name == "gpui: paint").map(|e| e.end).min();
    let t1 = first_paint.unwrap_or(t1);
    run.frame.push(ms(t0, t1));
    run.next.push(ms(t1, t2));
    if built(&own) {
        run.first_frame_shows += 1;
        run.shown.push(ms(t0, t1));
    } else if built(&after) {
        run.shown.push(ms(t0, t2));
    } else {
        run.shown.push(f64::NAN);
    }
    // DUMP=1: one click's spans in order, to see which frame does what
    if std::env::var("DUMP").is_ok_and(|v| v == "1") && run.frame.len() == 3 {
        for e in gpui::frame_stats::events_between(t0, t2) {
            println!("  {:7.3} +{:6.3} ms  {}", ms(t0, e.start), ms(e.start, e.end), e.name);
        }
        println!("  own frame ends {:7.3}, next frame ends {:7.3}", ms(t0, t1), ms(t0, t2));
        println!("  built in its own frame: {own:?}\n  built in the next: {after:?}");
    }
    for e in gpui::frame_stats::events_between(t0, t1) {
        let x = run.spans.entry(e.name).or_default();
        x.0 += ms(e.start.max(t0), e.end.min(t1));
        x.1 += 1;
    }
    for (v, c) in own {
        *run.counts.entry(v).or_default() += c as f64;
    }
    gpui::frame_stats::forget_before(t2);
    cx.executor().advance_clock(Duration::from_millis(16));
    cx.run_until_parked();
    settle(cx);
}

fn done(mut run: Run) -> Run {
    let n = run.frame.len().max(1) as f64;
    for v in run.spans.values_mut() {
        v.0 /= n;
    }
    for v in run.counts.values_mut() {
        *v /= n;
    }
    run
}

fn new_run() -> Run {
    Run { frame: vec![], next: vec![], shown: vec![], first_frame_shows: 0, spans: Default::default(), counts: Default::default() }
}

/// Clicks into the small thread (untimed), then Planning (timed), `n` times: the bench's click loop.
fn clicks(cx: &mut VisualTestContext, root: &gpui::Entity<Root>, big: usize, small: usize, n: usize) -> Run {
    let mut run = new_run();
    for _ in 0..n {
        cx.update(|_, cx| root.update(cx, |r, cx| {
            r.open_item(small);
            cx.notify();
        }));
        settle(cx);
        timed(cx, &mut run, |cx| cx.update(|_, cx| root.update(cx, |r, cx| {
            r.open_item(big);
            cx.notify();
        })));
    }
    done(run)
}

/// The bench's channel switch (grp_3 and grp_1 in turn), timed the same way: on the Air it draws in 7.6 ms (VEL-56 r10),
/// so it says how far these numbers are from the Air's.
fn switches(cx: &mut VisualTestContext, root: &gpui::Entity<Root>, n: usize) -> Run {
    let mut run = new_run();
    for i in 0..n {
        let id = if i % 2 == 0 { "grp_3" } else { "grp_1" };
        timed(cx, &mut run, |cx| cx.update(|_, cx| root.update(cx, |r, cx| {
            r.open_place(Place::Channel(id.into()));
            cx.notify();
        })));
    }
    done(run)
}

fn report(name: &str, r: &Run) {
    let n = r.frame.len();
    println!("\n== {name}: {n} clicks");
    println!("own frame   p50 {:6.2}  p95 {:6.2}  max {:6.2} ms", pct(&r.frame, 0.5), pct(&r.frame, 0.95), pct(&r.frame, 1.0));
    println!("next frame  p50 {:6.2}  p95 {:6.2}  max {:6.2} ms", pct(&r.next, 0.5), pct(&r.next, 0.95), pct(&r.next, 1.0));
    let shown: Vec<f64> = r.shown.iter().copied().filter(|x| x.is_finite()).collect();
    if !shown.is_empty() {
        println!("to posts    p50 {:6.2}  p95 {:6.2}  max {:6.2} ms  (own frame shows them in {} of {n})", pct(&shown, 0.5), pct(&shown, 0.95), pct(&shown, 1.0), r.first_frame_shows);
    }
    let mut s: Vec<_> = r.spans.iter().collect();
    s.sort_by(|a, b| b.1.0.partial_cmp(&a.1.0).unwrap());
    for (name, (t, c)) in s {
        println!("  {t:7.3} ms/click  {:7.1}x  {name}", *c as f64 / n as f64);
    }
    for (name, c) in &r.counts {
        println!("  count {c:8.1}/click  {name}");
    }
}

#[gpui::test]
#[ignore]
fn timing_click_into_the_1000_post_thread(cx: &mut TestAppContext) {
    let n: usize = std::env::var("CLICKS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    println!("text system: {}", if std::env::var("GPUI_TEST_TEXT").is_ok_and(|v| v == "mac") { "Core Text" } else { "none (no shaping)" });
    let (root, cx) = open(cx);
    cx.update(|_, cx| root.update(cx, |r, _| r.open_place(Place::Channel("grp_2".into()))));
    settle(cx);
    let (big, small) = cx.read_entity(&root, |r, _| {
        let ix = |t: &str| r.items.iter().position(|i| i.thread.as_deref() == Some(t));
        (ix("ch_28818").expect("Planning in grp_2"), ix("ch_30001").expect("a small thread in grp_2"))
    });
    // warm: fonts loaded, caches filled
    clicks(cx, &root, big, small, 5);
    let none = clicks(cx, &root, big, small, n);
    report("no reader", &none);
    let posts = cx.read_entity(&root, |r, cx| r.posts_view().map(|v| v.read(cx).posts().len()));
    assert_eq!(posts, Some(1000), "Planning has 1,000 posts");

    // a reader asks: from now on every frame builds the tree, as before round 28
    let _ = cx.update(|window, cx| next_ui::a11y::ask(cx, window.window_handle().window_id()));
    settle(cx);
    let reader = clicks(cx, &root, big, small, n);
    report("a reader (every frame builds the tree, as before round 28)", &reader);
}

#[gpui::test]
#[ignore]
fn timing_channel_switch_for_scale(cx: &mut TestAppContext) {
    let n: usize = std::env::var("CLICKS").ok().and_then(|s| s.parse().ok()).unwrap_or(60);
    let (root, cx) = open(cx);
    switches(cx, &root, 10);
    let r = switches(cx, &root, n);
    report("channel switch (the Air: 7.6 ms)", &r);
}
