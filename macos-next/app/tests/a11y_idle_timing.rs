//! Frame time while scrolling the Files list on a 5,000-file Mac folder, with no reader of the accessibility tree and
//! with one (not run with the rest):
//!
//!     cargo test -p pointman-next --release --test a11y_idle_timing -- --ignored --nocapture
//!
//! GPUI's test platform draws no frames, so each frame is done by hand, in the order a real one runs its parts: the
//! scroll (GPUI draws the window as the event's effects flush), then the send the draw put on the next frame
//! (`next_ui::a11y::flush`); then the executor's clock moves on a 60 Hz frame (16 ms), so the host's 20 ms poll runs as
//! it would. The host is on gpui-a11y's detached A11y: with no reader nothing is built while the scroll lasts, and the
//! whole tree once, `IDLE` after it stops, for a reader to come; once one asks, every frame builds the whole tree, as
//! every frame did before round 28 whether a reader was there or not.

use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, Entity, IntoElement, Modifiers, ParentElement, Pixels, Point, Render, ScrollDelta, ScrollWheelEvent,
    Styled, TestAppContext, TouchPhase, VisualTestContext, Window, div, point, px, size,
};
use gpui::AppContext as _;
use gpui_a11y::accesskit::Role;
use next_board::{Board, Channel, Counts, Folder, Group, Pane, Post, Project, Task, Thread};

const FILES: usize = 5_000;
const A_ROW: u64 = 2_000_000;

/// A board with one Mac folder, "big", of `FILES` files, and nothing else.
struct BigFolder(Folder);

impl BigFolder {
    fn new() -> Self {
        let entries: Vec<serde_json::Value> = (0..FILES)
            .map(|i| {
                serde_json::json!({"name": format!("render-{i:05}.mov"), "path": format!("big/render-{i:05}.mov"),
                    "size": (1_000 + i * 37).to_string(), "kind": "other", "modifiedAt": "2026-11-07T07:00:00Z"})
            })
            .collect();
        let folder = serde_json::json!({"root": "/Users/james/Pointman", "path": "big", "updatedAt": "2026-11-07T08:00:00Z",
            "entries": entries});
        BigFolder(serde_json::from_value(folder).expect("a folder the API's types read"))
    }
}

impl Board for BigFolder {
    fn me(&self) -> String {
        "james".into()
    }
    fn counts(&self) -> Counts {
        Counts::default()
    }
    fn projects(&self) -> Vec<Project> {
        vec![]
    }
    fn channels(&self) -> Vec<Channel> {
        vec![]
    }
    fn groups(&self) -> Vec<Group> {
        vec![]
    }
    fn threads(&self, _: &str) -> Vec<Thread> {
        vec![]
    }
    fn inbox(&self) -> Vec<Thread> {
        vec![]
    }
    fn needs_you(&self) -> Vec<Thread> {
        vec![]
    }
    fn tasks(&self, _: &str) -> Vec<Task> {
        vec![]
    }
    fn panes(&self) -> Vec<Pane> {
        vec![]
    }
    fn posts(&self, _: &str) -> Vec<Post> {
        vec![]
    }
    fn reply(&mut self, _: &str, _: &str) -> Option<Post> {
        None
    }
    fn read(&mut self, _: &str) {}
    fn folder(&self, path: &str) -> Option<Folder> {
        (path.trim_matches('/') == "big").then(|| self.0.clone())
    }
}

/// The window's root: Files, and the per-frame `request_if_changed` the app's root view makes.
struct Shell(Entity<next_files::FilesView>);

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        next_ui::a11y::request_if_changed(window, cx);
        next_ui::a11y::show_only(cx, window.window_handle().window_id(), &[self.0.entity_id()]);
        div().size_full().child(self.0.clone())
    }
}

fn pct(v: &[f64], q: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[((s.len() - 1) as f64 * q).round() as usize]
}

fn ms(a: Instant, b: Instant) -> f64 {
    (b - a).as_secs_f64() * 1000.0
}

const BUILD: &str = "a11y: tree build + send";

/// The tree builds between two times: how many, and the longest, in ms.
fn builds(from: Instant, to: Instant) -> (usize, f64) {
    let b: Vec<f64> = gpui::frame_stats::events_between(from, to).iter().filter(|e| e.name == BUILD).map(|e| ms(e.start, e.end)).collect();
    (b.len(), b.iter().copied().fold(0., f64::max))
}

/// `n` frames of a scroll step each, 16 ms apart by the executor's clock: (the whole frame, its a11y send), in ms; and
/// how many sends, or idle builds, built a tree.
fn frames(cx: &mut VisualTestContext, at: Point<Pixels>, n: usize) -> (Vec<f64>, Vec<f64>, usize) {
    let (mut frame, mut a11y) = (vec![], vec![]);
    let start = Instant::now();
    for _ in 0..n {
        let t0 = Instant::now();
        cx.simulate_event(ScrollWheelEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), px(-24.))),
            modifiers: Modifiers::none(),
            touch_phase: TouchPhase::Moved,
        });
        let t1 = Instant::now();
        cx.update(next_ui::a11y::flush);
        let t2 = Instant::now();
        frame.push(ms(t0, t2));
        a11y.push(ms(t1, t2));
        cx.executor().advance_clock(Duration::from_millis(16));
        cx.run_until_parked();
    }
    (frame, a11y, builds(start, Instant::now()).0)
}

fn row_top(cx: &mut VisualTestContext) -> f64 {
    cx.update(|window, cx| {
        let nodes = next_ui::a11y::nodes(cx, window.window_handle().window_id());
        nodes.iter().find(|(id, _)| id.0 == A_ROW).and_then(|(_, n)| n.bounds()).map(|b| b.y0).unwrap_or(f64::NAN)
    })
}

#[gpui::test]
#[ignore]
fn timing_files_scroll_5000_with_and_without_a_reader(cx: &mut TestAppContext) {
    let board: next_board::SharedBoard = std::rc::Rc::new(std::cell::RefCell::new(BigFolder::new()));
    cx.update(|cx| {
        next_theme::install(cx, "night");
        next_ui::text_input::bind_keys(cx);
    });
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(1000.), px(600.)));
    let options = gpui::WindowOptions { window_bounds: Some(gpui::WindowBounds::Windowed(bounds)), ..Default::default() };
    let window = cx
        .update(|cx| {
            cx.open_window(options, |window, cx| {
                next_ui::a11y::attach_detached(window, cx, "Pointman Next");
                let files = next_files::view(board, "", cx);
                files.update(cx, |v, cx| v.open_folder("big", cx));
                next_ui::a11y::add_screen(cx, &files);
                cx.new(|_| Shell(files))
            })
        })
        .unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx).into_mut();
    cx.run_until_parked();

    // the list has every file, and where to scroll it
    let (rows, list) = cx.update(|window, cx| {
        let nodes = next_ui::a11y::nodes(cx, window.window_handle().window_id());
        let rows = nodes.iter().filter(|(id, _)| (A_ROW..A_ROW + 1_000_000).contains(&id.0)).count();
        let list = nodes
            .iter()
            .find(|(_, n)| n.role() == Role::List && n.children().len() == FILES)
            .and_then(|(_, n)| n.bounds())
            .expect("the list, with every row");
        (rows, list)
    });
    assert_eq!(rows, FILES, "every file's row in the tree");
    let at = point(px(((list.x0 + list.x1) / 2.) as f32), px(((list.y0 + list.y1) / 2.) as f32));

    let top = row_top(cx);
    frames(cx, at, 30); // warm
    let (none, none_a11y, none_built) = frames(cx, at, 300);
    let moved = top - row_top(cx);
    assert!(moved > 1000., "the list scrolled ({moved} pt)");

    // the scroll stops: the tree is built once, at idle, and kept
    let stopped = Instant::now();
    cx.executor().advance_clock(next_ui::a11y::IDLE + Duration::from_millis(50));
    cx.run_until_parked();
    let (idle_built, idle_ms) = builds(stopped, Instant::now());

    // a reader asks: its first query gets the tree kept at idle, whole; a fresh one goes from the next poll, then every
    // frame builds it
    let first = cx.update(|window, cx| next_ui::a11y::ask(cx, window.window_handle().window_id()));
    let first_rows = first.map(|t| t.nodes.iter().filter(|(id, _)| (A_ROW..A_ROW + 1_000_000).contains(&id.0)).count());
    cx.executor().advance_clock(Duration::from_millis(25));
    cx.run_until_parked();
    frames(cx, at, 30); // warm
    let (read, read_a11y, read_built) = frames(cx, at, 300);

    eprintln!("TIMING {FILES} files, 300 scroll frames each, ms (p50 / p95 / max):");
    for (name, f, a, b) in [("no reader", &none, &none_a11y, none_built), ("a reader (= every frame before)", &read, &read_a11y, read_built)] {
        eprintln!(
            "TIMING {name}: frame {:.2} / {:.2} / {:.2} · a11y send {:.3} / {:.3} / {:.3} · sends that built the tree {b}",
            pct(f, 0.5),
            pct(f, 0.95),
            pct(f, 1.0),
            pct(a, 0.5),
            pct(a, 0.95),
            pct(a, 1.0)
        );
    }
    eprintln!("TIMING no reader, after the scroll stops: {idle_built} build(s) at idle, {idle_ms:.2} ms; a reader's first query got {first_rows:?} rows");
    assert_eq!(none_built, 0, "no reader: nothing built while the scroll lasts");
    assert_eq!(idle_built, 1, "no reader: built once the scroll stops");
    assert_eq!(first_rows, Some(FILES), "a reader's first query: the whole tree, every file's row");
    assert!(read_built >= 290, "a reader: built on (nearly) every frame ({read_built})");
}
