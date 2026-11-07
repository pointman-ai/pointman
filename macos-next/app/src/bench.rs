//! The latency bench (VEL-56): `cargo run --release --features bench` with `POINTMAN_NEXT_BENCH=<out.json>` drives each
//! interaction through the real window, N times, and writes input-to-frame times.
//!
//! What a time is: from the moment the input is handed to the window (or the action runs) to the end of the frame that
//! shows it, i.e. `Window::on_next_frame`, which GPUI runs straight after the frame is drawn and its present call is
//! made. GPUI 0.2.2 has no callback for the display actually showing it (that is up to one more vsync on top), so a
//! number here is "to present submitted". The same measure for every interaction, so rounds compare.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui::{AppContext as _,
    AsyncApp, Context, Focusable, Keystroke, Window, WindowHandle,
};
use crate::sidebar::Place;

use crate::root::Root;

/// the process's first moment (main), and the first frame's, in ns since it
pub static LAUNCH_NS: AtomicU64 = AtomicU64::new(0);

pub fn enabled() -> Option<String> {
    std::env::var("POINTMAN_NEXT_BENCH").ok().filter(|s| !s.is_empty())
}

fn pct(v: &[f64], q: f64) -> f64 {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    if s.is_empty() {
        return f64::NAN;
    }
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[(((s.len() - 1) as f64) * q).round() as usize]
}

fn row(name: &str, v: &[f64]) -> serde_json::Value {
    let over16 = v.iter().filter(|x| **x > 16.0).count();
    let lost = v.iter().filter(|x| !x.is_finite()).count();
    serde_json::json!({"name": name, "n": v.len(), "p50": pct(v, 0.5), "p95": pct(v, 0.95), "max": pct(v, 1.0),
        "over16": over16, "lost": lost})
}

/// The keystroke goes through the window's key monitor, which updates Root itself: so it can't run inside Root's own update.
async fn timed_key(cx: &mut AsyncApp, h: WindowHandle<Root>, key: &'static str) -> f64 {
    let slot: Rc<Cell<Option<Duration>>> = Rc::new(Cell::new(None));
    let s2 = slot.clone();
    let any: gpui::AnyWindowHandle = h.into();
    let _ = cx.update_window(any, |_, w, cx| {
        let t0 = Instant::now();
        w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
        w.on_next_frame(move |_, _| s2.set(Some(t0.elapsed())));
    });
    for _ in 0..1500 {
        if let Some(d) = slot.get() {
            return d.as_secs_f64() * 1000.0;
        }
        cx.background_executor().timer(Duration::from_millis(1)).await;
    }
    f64::NAN
}

/// Runs `act` in the window, and answers the ms until the frame it caused is drawn and presented.
async fn timed(cx: &mut AsyncApp, h: WindowHandle<Root>, act: impl FnOnce(&mut Root, &mut Window, &mut Context<Root>)) -> f64 {
    let slot: Rc<Cell<Option<Duration>>> = Rc::new(Cell::new(None));
    let s2 = slot.clone();
    let _ = h.update(cx, |r, w, cx| {
        let t0 = Instant::now();
        act(r, w, cx);
        cx.notify();
        w.on_next_frame(move |_, _| s2.set(Some(t0.elapsed())));
    });
    for _ in 0..1500 {
        if let Some(d) = slot.get() {
            return d.as_secs_f64() * 1000.0;
        }
        cx.background_executor().timer(Duration::from_millis(1)).await;
    }
    f64::NAN
}

async fn settle(cx: &mut AsyncApp, ms: u64) {
    cx.background_executor().timer(Duration::from_millis(ms)).await;
}

pub async fn run(cx: &mut AsyncApp, h: WindowHandle<Root>, out: String, n: usize) {
    let mut rows = vec![];
    settle(cx, 1500).await;
    let launch = LAUNCH_NS.load(Ordering::Relaxed) as f64 / 1e6;
    rows.push(serde_json::json!({"name": "cold launch to first frame", "n": 1, "p50": launch, "p95": launch, "max": launch, "over16": 0, "lost": 0}));

    // the thread list positions: Planning (1,000 posts) and a small one, in channel ch_2
    let _ = h.update(cx, |r, _, _| r.open_place(Place::Channel("ch_2".into())));
    settle(cx, 500).await;
    let (big, small) = h
        .update(cx, |r, _, _| {
            let ix = |t: &str| r.items.iter().position(|i| i.thread.as_deref() == Some(t));
            (ix("thr_28818"), ix("thr_30001"))
        })
        .unwrap_or((None, None));
    let (big, small) = (big.expect("Planning in ch_2"), small.expect("a small thread in ch_2"));

    // click a thread until the first frame of its posts
    let (mut t_small, mut t_big) = (vec![], vec![]);
    for _ in 0..n {
        t_small.push(timed(cx, h, move |r, _, _| r.open_item(small)).await);
        settle(cx, 120).await;
        t_big.push(timed(cx, h, move |r, _, _| r.open_item(big)).await);
        settle(cx, 120).await;
    }
    rows.push(row("thread click, small thread", &t_small));
    rows.push(row("thread click, 1,000-post thread", &t_big));

    // channel / sidebar switch
    let mut sw = vec![];
    for i in 0..n {
        let id = if i % 2 == 0 { "ch_3" } else { "ch_1" };
        sw.push(timed(cx, h, move |r, _, _| r.open_place(Place::Channel(id.into()))).await);
        settle(cx, 120).await;
    }
    rows.push(row("channel switch", &sw));

    // hover over a post row (the 1,000-post thread open)
    let _ = h.update(cx, |r, _, _| r.open_place(Place::Channel("ch_2".into())));
    settle(cx, 300).await;
    let _ = h.update(cx, |r, _, _| r.open_item(big));
    settle(cx, 600).await;
    let mut hv = vec![];
    for i in 0..n {
        let y = if i % 2 == 0 { 260.0 } else { 520.0 };
        hv.push(
            timed(cx, h, move |_, w, _| {
                // GPUI's dispatch_event is private: a hover change makes the window refresh, so time that
                let _ = y;
                w.refresh();
            })
            .await,
        );
        settle(cx, 60).await;
    }
    rows.push(row("hover (full-window redraw, 1,000-post thread)", &hv));

    // keystroke to glyph in the reply box
    let _ = h.update(cx, |r, w, cx| {
        let f = r.reply.focus_handle(cx);
        w.focus(&f);
    });
    settle(cx, 300).await;
    let mut ks = vec![];
    for i in 0..n {
        let key = ["a", "b", "c", "d", "e", "f", "g", "h"][i % 8];
        ks.push(timed_key(cx, h, key).await);
        settle(cx, 40).await;
    }
    rows.push(row("keystroke to glyph, reply box", &ks));

    // scroll fling on the 1,000-post thread: 60 wheel events, one per frame, decaying; each timed to its frame
    let _ = h.update(cx, |r, w, _| w.focus(&r.focus));
    let mut fr = vec![];
    let flings: usize = std::env::var("POINTMAN_NEXT_BENCH_FLINGS").ok().and_then(|s| s.parse().ok()).unwrap_or(8);
    for f in 0..flings {
        let sign = if f % 2 == 0 { 1.0 } else { -1.0 };
        for k in 0..60 {
            let dy = sign * (140.0 * (1.0 - k as f32 / 60.0) + 4.0);
            fr.push(
                timed(cx, h, move |r, _, cx| r.bench_scroll(-dy, cx))
                .await,
            );
        }
        settle(cx, 150).await;
    }
    rows.push(row("scroll fling frames, 1,000 posts", &fr));
    let spikes: Vec<(usize, f64)> = fr.iter().enumerate().filter(|(_, x)| **x > 16.0).map(|(i, x)| (i % 60, *x)).collect();
    rows.push(serde_json::json!({"name": "scroll spikes (frame in fling, ms)", "spikes": spikes}));

    let json = serde_json::json!({"n": n, "rows": rows, "build": if cfg!(debug_assertions) { "debug" } else { "release" }});
    let _ = std::fs::write(&out, serde_json::to_string_pretty(&json).unwrap());
    println!("{}", serde_json::to_string_pretty(&json).unwrap());
    let _ = cx.update(|cx| cx.quit());
}
