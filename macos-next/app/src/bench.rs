//! The latency bench (VEL-56): `cargo run --release --features bench` with `POINTMAN_NEXT_BENCH=<out.json>` drives each
//! interaction through the real window, N times, and writes input-to-frame times, split in parts.
//!
//! From the vendored gpui's `frame_stats` marks, each sample is: `wait` (the input to the display link's tick that
//! draws it), `draw` (layout, prepaint and paint: `Window::draw`), `present` (the present call returning: the scene is
//! handed to the GPU) and `total` (their sum). The screen showing it is up to a vsync later and isn't observable.
//! (Round 1 stopped at the tick: GPUI runs `on_next_frame` callbacks before it draws, so it timed `wait` alone.)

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

#[derive(Clone, Copy, Default)]
struct Sample {
    wait: f64,
    draw: f64,
    present: f64,
    total: f64,
    t0: Option<Instant>,
    end: Option<Instant>,
    /// the draw's cpu time on the main thread (ms), and page faults / involuntary switches during it
    cpu: f64,
    faults: i64,
    switches: i64,
}

impl Sample {
    const LOST: Sample = Sample { wait: f64::NAN, draw: f64::NAN, present: f64::NAN, total: f64::NAN, t0: None, end: None, cpu: f64::NAN, faults: 0, switches: 0 };
}

fn ms(a: Instant, b: Instant) -> f64 {
    b.saturating_duration_since(a).as_secs_f64() * 1000.0
}

fn part(v: &[Sample], f: impl Fn(&Sample) -> f64) -> serde_json::Value {
    let x: Vec<f64> = v.iter().map(f).collect();
    serde_json::json!({"p50": pct(&x, 0.5), "p95": pct(&x, 0.95), "max": pct(&x, 1.0)})
}

fn row(name: &str, v: &[Sample]) -> serde_json::Value {
    let t: Vec<f64> = v.iter().map(|s| s.total).collect();
    serde_json::json!({"name": name, "n": v.len(), "p50": pct(&t, 0.5), "p95": pct(&t, 0.95), "max": pct(&t, 1.0),
        "over16": t.iter().filter(|x| **x > 16.0).count(), "over33": t.iter().filter(|x| **x > 33.0).count(), "lost": t.iter().filter(|x| !x.is_finite()).count(),
        "wait": part(v, |s| s.wait), "draw": part(v, |s| s.draw), "present": part(v, |s| s.present)})
}

/// Waits for the frame after `t0` (its `n` is past `n0`) to be drawn and presented, and splits its time.
async fn frame_after(cx: &mut AsyncApp, t0: Instant, n0: u64) -> Sample {
    for _ in 0..1500 {
        let s = gpui::frame_stats::last();
        if s.n > n0 {
            if let (Some(start), Some(drawn), Some(shown)) = (s.start, s.draw_done, s.present_done) {
                return Sample { wait: ms(t0, start), draw: ms(start, drawn), present: ms(drawn, shown), total: ms(t0, shown), t0: Some(t0), end: Some(shown),
                    cpu: (s.cpu_drawn.thread_ns.saturating_sub(s.cpu_start.thread_ns)) as f64 / 1e6,
                    faults: s.cpu_drawn.faults - s.cpu_start.faults, switches: s.cpu_drawn.switches - s.cpu_start.switches };
            }
        }
        cx.background_executor().timer(Duration::from_millis(1)).await;
    }
    Sample::LOST
}

/// The keystroke goes through the window's key monitor, which updates Root itself: so it can't run inside Root's own update.
async fn timed_key(cx: &mut AsyncApp, h: WindowHandle<Root>, key: &'static str) -> Sample {
    let any: gpui::AnyWindowHandle = h.into();
    let mark = cx.update_window(any, |_, w, cx| {
        let n0 = gpui::frame_stats::last().n;
        let t0 = Instant::now();
        crate::warm::touch(); // the app does this for every key (main.rs)
        w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
        (t0, n0)
    });
    match mark {
        Ok((t0, n0)) => frame_after(cx, t0, n0).await,
        Err(_) => Sample::LOST,
    }
}

/// Runs `act` in the window, and splits the time to the frame it caused.
async fn timed(cx: &mut AsyncApp, h: WindowHandle<Root>, act: impl FnOnce(&mut Root, &mut Window, &mut Context<Root>)) -> Sample {
    let mark = h.update(cx, |r, w, cx| {
        let n0 = gpui::frame_stats::last().n;
        let t0 = Instant::now();
        act(r, w, cx);
        cx.notify();
        (t0, n0)
    });
    match mark {
        Ok((t0, n0)) => frame_after(cx, t0, n0).await,
        Err(_) => Sample::LOST,
    }
}

/// Every frame of a row that took over 33 ms: its parts, and what ran during it (the event log), summed by name.
fn stalls(row: &str, v: &[Sample], out: &mut Vec<serde_json::Value>) {
    for (i, s) in v.iter().enumerate() {
        if !(s.total > 33.0) {
            continue;
        }
        let (Some(t0), Some(end)) = (s.t0, s.end) else { continue };
        let mut by: std::collections::BTreeMap<(&'static str, bool), (u32, f64)> = Default::default();
        for e in gpui::frame_stats::events_between(t0, end) {
            let e_ms = ms(e.start.max(t0), e.end.min(end));
            let x = by.entry((e.name, e.main)).or_default();
            x.0 += 1;
            x.1 += e_ms;
        }
        let ran: Vec<serde_json::Value> = by.iter().map(|((n, main), (c, t))| serde_json::json!({"what": n, "main_thread": main, "times": c, "ms_inside_frame": t})).collect();
        out.push(serde_json::json!({"row": row, "sample": i, "total": s.total, "wait": s.wait, "draw": s.draw, "draw_cpu_ms": s.cpu, "page_faults": s.faults, "involuntary_switches": s.switches, "present": s.present, "ran": ran}));
    }
}

/// Where the time goes in a row's frames: the mean ms per frame of each logged span, from the event log.
fn breakdown(row: &str, v: &[Sample]) -> serde_json::Value {
    let mut by: std::collections::BTreeMap<&'static str, f64> = Default::default();
    let mut n: f64 = 0.0;
    for s in v {
        let (Some(t0), Some(end)) = (s.t0, s.end) else { continue };
        n += 1.0;
        for e in gpui::frame_stats::events_between(t0, end) {
            if e.main {
                *by.entry(e.name).or_default() += ms(e.start.max(t0), e.end.min(end));
            }
        }
    }
    serde_json::json!({"name": format!("{row}: mean ms per frame by span (main thread)"), "spans": by.iter().map(|(k, t)| (*k, t / n.max(1.0))).collect::<Vec<_>>()})
}

async fn settle(cx: &mut AsyncApp, ms: u64) {
    cx.background_executor().timer(Duration::from_millis(ms)).await;
}

pub async fn run(cx: &mut AsyncApp, h: WindowHandle<Root>, out: String, n: usize) {
    // POINTMAN_NEXT_BENCH_ONLY=hover: the hover loop alone, POINTMAN_NEXT_BENCH_HOVER_N times (for a profiler)
    let only_hover = std::env::var("POINTMAN_NEXT_BENCH_ONLY").is_ok_and(|v| v == "hover");
    let hover_n: usize = std::env::var("POINTMAN_NEXT_BENCH_HOVER_N").ok().and_then(|s| s.parse().ok()).unwrap_or(n);
    let n_other = if only_hover { 0 } else { n };
    let mut rows = vec![];
    let mut stall_log: Vec<serde_json::Value> = vec![];
    settle(cx, 1500).await;
    let launch = LAUNCH_NS.load(Ordering::Relaxed) as f64 / 1e6;
    rows.push(serde_json::json!({"name": "cold launch to first frame", "n": 1, "p50": launch, "p95": launch, "max": launch, "over16": 0, "lost": 0}));

    // the thread list positions: Planning (1,000 posts) and a small one, in channel grp_2
    let _ = h.update(cx, |r, _, _| r.open_place(Place::Channel("grp_2".into())));
    settle(cx, 500).await;
    let (big, small) = h
        .update(cx, |r, _, _| {
            let ix = |t: &str| r.items.iter().position(|i| i.thread.as_deref() == Some(t));
            (ix("ch_28818"), ix("ch_30001"))
        })
        .unwrap_or((None, None));
    let (big, small) = (big.expect("Planning in grp_2"), small.expect("a small thread in grp_2"));

    if let Some(secs) = std::env::var("POINTMAN_NEXT_BENCH_SESSION").ok().and_then(|s| s.parse::<u64>().ok()) {
        session(cx, h, out, secs, big, small).await;
        return;
    }

    // click a thread until the first frame of its posts
    let (mut t_small, mut t_big) = (vec![], vec![]);
    let mut click_renders: std::collections::BTreeMap<&'static str, u64> = Default::default();
    for _ in 0..n_other {
        t_small.push(timed(cx, h, move |r, _, _| r.open_item(small)).await);
        settle(cx, 120).await;
        let _ = gpui::frame_stats::take_renders();
        t_big.push(timed(cx, h, move |r, _, _| r.open_item(big)).await);
        for (v, c) in gpui::frame_stats::take_renders() {
            *click_renders.entry(v).or_default() += c;
        }
        settle(cx, 120).await;
    }
    rows.push(serde_json::json!({"name": "per click on the 1,000-post thread: render() calls and post items built", "per_click": click_renders.iter().map(|(v, c)| (*v, *c as f64 / n_other as f64)).collect::<Vec<_>>()}));
    rows.push(row("thread click, small thread", &t_small));
    stalls("thread click, small thread", &t_small, &mut stall_log);
    rows.push(row("thread click, 1,000-post thread", &t_big));
    stalls("thread click, 1,000-post thread", &t_big, &mut stall_log);
    rows.push(breakdown("thread click 1,000", &t_big));

    // channel / sidebar switch
    let mut sw = vec![];
    for i in 0..n_other {
        let id = if i % 2 == 0 { "grp_3" } else { "grp_1" };
        sw.push(timed(cx, h, move |r, _, _| r.open_place(Place::Channel(id.into()))).await);
        settle(cx, 120).await;
    }
    rows.push(row("channel switch", &sw));
    stalls("channel switch", &sw, &mut stall_log);
    rows.push(breakdown("channel switch", &sw));

    // hover over a post row (the 1,000-post thread open)
    let _ = h.update(cx, |r, _, _| r.open_place(Place::Channel("grp_2".into())));
    settle(cx, 300).await;
    let _ = h.update(cx, |r, _, _| r.open_item(big));
    settle(cx, 600).await;
    let mut hv = vec![];
    for i in 0..hover_n {
        let y = if i % 2 == 0 { 260.0 } else { 520.0 };
        hv.push(timed(cx, h, move |r, _, cx| r.bench_hover(y, cx)).await);
        settle(cx, 60).await;
    }
    rows.push(row("hover (pointer moves to another post row, 1,000-post thread)", &hv));
    stalls("hover (pointer moves to another post row, 1,000-post thread)", &hv, &mut stall_log);
    rows.push(breakdown("hover", &hv));
    // the old proxy: a whole-window refresh, which is what each hover change did before round 4
    let mut hv0 = vec![];
    for _ in 0..hover_n.min(100) {
        hv0.push(timed(cx, h, |_, w, _| w.refresh()).await);
        settle(cx, 60).await;
    }
    rows.push(row("hover, before round 4 (whole-window refresh)", &hv0));
    if only_hover {
        let _ = std::fs::write(&out, serde_json::to_string_pretty(&serde_json::json!({"n": n, "rows": rows, "stalls_over_33ms": stall_log})).unwrap());
        let _ = cx.update(|cx| cx.quit());
        return;
    }

    // keystroke to glyph in the reply box
    let _ = h.update(cx, |r, w, cx| {
        let f = r.reply.focus_handle(cx);
        w.focus(&f);
    });
    settle(cx, 300).await;
    let mut ks = vec![];
    let mut renders: std::collections::BTreeMap<&'static str, u64> = Default::default();
    let _ = gpui::frame_stats::take_renders();
    for i in 0..n {
        let key = ["a", "b", "c", "d", "e", "f", "g", "h"][i % 8];
        ks.push(timed_key(cx, h, key).await);
        for (view, count) in gpui::frame_stats::take_renders() {
            *renders.entry(view).or_default() += count;
        }
        settle(cx, 40).await;
    }
    rows.push(row("keystroke to glyph, reply box", &ks));
    stalls("keystroke to glyph, reply box", &ks, &mut stall_log);
    rows.push(breakdown("keystroke", &ks));
    let per_key: Vec<(&str, f64)> = renders.iter().map(|(v, c)| (*v, *c as f64 / n as f64)).collect();
    rows.push(serde_json::json!({"name": "render() calls per keystroke, by view", "per_keystroke": per_key}));

    // the same keystroke on a draft of a fixed length: 40 letters beside 300
    for len in [40usize, 300] {
        let mut v = vec![];
        for i in 0..n {
            let draft: String = "lorem ipsum dolor sit amet ".chars().cycle().take(len - 1).collect();
            let any: gpui::AnyWindowHandle = h.into();
            let _ = cx.update_window(any, |_, _, cx| {
                let input = h.read(cx).ok().map(|r| r.reply.read(cx).input().clone());
                if let Some(input) = input {
                    input.update(cx, |t, cx| t.set_text(&draft, cx));
                }
            });
            settle(cx, 60).await;
            let key = ["a", "b", "c", "d", "e", "f", "g", "h"][i % 8];
            v.push(timed_key(cx, h, key).await);
            settle(cx, 40).await;
        }
        let name = format!("keystroke to glyph, {len}-letter draft");
        rows.push(row(&name, &v));
        stalls(&name, &v, &mut stall_log);
    }

    // scroll fling on the 1,000-post thread: 60 wheel events, one per frame, decaying; each timed to its frame
    let _ = h.update(cx, |r, w, _| w.focus(&r.focus));
    let mut fr = vec![];
    let mut fr_info: Vec<(usize, usize, Vec<(&'static str, u64)>)> = vec![];
    let _ = gpui::frame_stats::take_renders();
    let flings: usize = std::env::var("POINTMAN_NEXT_BENCH_FLINGS").ok().and_then(|s| s.parse().ok()).unwrap_or(8);
    for f in 0..flings {
        let sign = if f % 2 == 0 { 1.0 } else { -1.0 };
        for k in 0..60 {
            let dy = sign * (140.0 * (1.0 - k as f32 / 60.0) + 4.0);
            fr.push(
                timed(cx, h, move |r, _, cx| r.bench_scroll(-dy, cx))
                .await,
            );
            fr_info.push((f, k, gpui::frame_stats::take_renders()));
        }
        settle(cx, 150).await;
    }
    {
        // the worst frames: which frame in which fling, and what ran in it
        let mut ix: Vec<usize> = (0..fr.len()).collect();
        ix.sort_by(|a, b| fr[*b].draw.partial_cmp(&fr[*a].draw).unwrap());
        let worst: Vec<serde_json::Value> = ix.iter().take(8).map(|i| {
            let (f, k, r) = &fr_info[*i];
            serde_json::json!({"fling": f, "frame": k, "draw_ms": fr[*i].draw, "wait_ms": fr[*i].wait, "total_ms": fr[*i].total, "ran": r})
        }).collect();
        rows.push(serde_json::json!({"name": "slowest scroll frames (draw), with what ran in them", "worst": worst}));
    }
    rows.push(row("scroll fling frames, 1,000 posts", &fr));
    stalls("scroll fling frames, 1,000 posts", &fr, &mut stall_log);
    let first_two: Vec<Sample> = fr.iter().enumerate().filter(|(i, _)| i % 60 < 2).map(|(_, x)| *x).collect();
    rows.push(row("scroll fling, first 2 frames (150 ms idle before)", &first_two));
    stalls("scroll fling, first 2 frames (150 ms idle before)", &first_two, &mut stall_log);
    // the display link stops a second after the last input: the first frame after that
    let mut idle = vec![];
    let mut idle_renders: std::collections::BTreeMap<&'static str, u64> = Default::default();
    // POINTMAN_NEXT_BENCH_WARM=1: a thread spins through the idle wait, to tell a cold CPU from a cold app
    let warm_stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    if std::env::var("POINTMAN_NEXT_BENCH_WARM").is_ok_and(|v| v == "1") {
        for _ in 0..2 {
            let stop = warm_stop.clone();
            std::thread::spawn(move || {
                let mut x = 1u64;
                while !stop.load(Ordering::Relaxed) {
                    x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
                }
            });
        }
    }
    let idle_ms: u64 = std::env::var("POINTMAN_NEXT_BENCH_IDLE_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(1500);
    for k in 0..(n / 2).max(10) {
        settle(cx, idle_ms).await;
        let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
        let _ = gpui::frame_stats::take_renders();
        idle.push(timed(cx, h, move |r, _, cx| r.bench_scroll(sign * 40.0, cx)).await);
        for (v, c) in gpui::frame_stats::take_renders() {
            *idle_renders.entry(v).or_default() += c;
        }
    }
    warm_stop.store(true, Ordering::Relaxed);
    // the same wait, the pointer moves (as it does before a scroll starts), 40 ms later the wheel turns
    let mut idle_pre = vec![];
    for k in 0..(n / 2).max(10) {
        settle(cx, idle_ms).await;
        let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
        let y = if k % 2 == 0 { 260.0 } else { 520.0 };
        let _ = h.update(cx, |r, _, cx| r.bench_hover(y, cx));
        settle(cx, 40).await;
        idle_pre.push(timed(cx, h, move |r, _, cx| r.bench_scroll(sign * 40.0, cx)).await);
    }
    rows.push(row("first scroll frame after 1.5 s idle, pointer moved 40 ms before", &idle_pre));
    stalls("first scroll frame after 1.5 s idle, pointer moved 40 ms before", &idle_pre, &mut stall_log);
    // the same wait, then the pointer moves to another row: is it the pause or the scroll that costs?
    let mut idle_hover = vec![];
    for k in 0..(n / 2).max(10) {
        settle(cx, 1500).await;
        let y = if k % 2 == 0 { 260.0 } else { 520.0 };
        idle_hover.push(timed(cx, h, move |r, _, cx| r.bench_hover(y, cx)).await);
    }
    rows.push(row("first frame after 1.5 s idle (pointer to another row)", &idle_hover));
    stalls("first frame after 1.5 s idle (pointer to another row)", &idle_hover, &mut stall_log);
    let nidle = (n / 2).max(10) as f64;
    rows.push(serde_json::json!({"name": "per first-frame-after-idle: render() calls and items built", "per_frame": idle_renders.iter().map(|(v, c)| (*v, *c as f64 / nidle)).collect::<Vec<_>>()}));
    rows.push(row("first frame after 1.5 s idle (scroll)", &idle));
    stalls("first frame after 1.5 s idle (scroll)", &idle, &mut stall_log);
    rows.push(breakdown("idle scroll", &idle));
    rows.push(breakdown("fling frame", &fr));
    let spikes: Vec<(usize, f64)> = fr.iter().enumerate().filter(|(_, x)| x.total > 16.0).map(|(i, x)| (i % 60, x.total)).collect();
    rows.push(serde_json::json!({"name": "scroll spikes (frame in fling, ms)", "spikes": spikes}));

    // term2's long trace (ch_47000: 5,000 rows over 10 pages): j-steps down, then k-steps up through the older pages
    let _ = h.update(cx, |r, _, cx| r.bench_open_trace("ch_47000", cx));
    settle(cx, 800).await;
    let mut tr = vec![];
    for k in 0..(n * 3).min(300) {
        let by: isize = if k < (n * 3).min(300) / 2 { 4 } else { -4 };
        tr.push(timed(cx, h, move |r, _, cx| r.bench_trace_step(by, cx)).await);
    }
    rows.push(row("trace ch_47000 scrolling (rows stepped per frame)", &tr));
    stalls("trace ch_47000 scrolling (rows stepped per frame)", &tr, &mut stall_log);

    let json = serde_json::json!({"n": n, "rows": rows, "stalls_over_33ms": stall_log, "build": if cfg!(debug_assertions) { "debug" } else { "release" }});
    let _ = std::fs::write(&out, serde_json::to_string_pretty(&json).unwrap());
    println!("{}", serde_json::to_string_pretty(&json).unwrap());
    let _ = cx.update(|cx| cx.quit());
}

// ---- the energy A/B (round 7) ----

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Default)]
struct RusageV4 {
    uuid: [u8; 16],
    user_time: u64,
    system_time: u64,
    pkg_idle_wkups: u64,
    interrupt_wkups: u64,
    pageins: u64,
    wired_size: u64,
    resident_size: u64,
    phys_footprint: u64,
    proc_start_abstime: u64,
    proc_exit_abstime: u64,
    child_user_time: u64,
    child_system_time: u64,
    child_pkg_idle_wkups: u64,
    child_interrupt_wkups: u64,
    child_pageins: u64,
    child_elapsed_abstime: u64,
    diskio_bytesread: u64,
    diskio_byteswritten: u64,
    cpu_time_qos: [u64; 6],
    billed_system_time: u64,
    serviced_system_time: u64,
    logical_writes: u64,
    lifetime_max_phys_footprint: u64,
    instructions: u64,
    cycles: u64,
    billed_energy: u64,
    serviced_energy: u64,
    interval_max_phys_footprint: u64,
    runnable_time: u64,
}

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_pid_rusage(pid: i32, flavor: i32, buffer: *mut RusageV4) -> i32;
    fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
}

/// the process's CPU time (ms), cycles, instructions and wakeups so far, every thread of it
#[cfg(target_os = "macos")]
fn usage() -> (f64, f64, f64, f64, f64) {
    let mut r = RusageV4::default();
    let mut tb = [0u32; 2];
    unsafe {
        proc_pid_rusage(std::process::id() as i32, 4, &mut r);
        mach_timebase_info(&mut tb);
    }
    let to_ms = |t: u64| t as f64 * tb[0] as f64 / tb[1].max(1) as f64 / 1e6;
    (to_ms(r.user_time), to_ms(r.system_time), r.cycles as f64, r.instructions as f64, r.interrupt_wkups as f64 + r.pkg_idle_wkups as f64)
}
#[cfg(not(target_os = "macos"))]
fn usage() -> (f64, f64, f64, f64, f64) {
    (0.0, 0.0, 0.0, 0.0, 0.0)
}

/// A scripted session of `secs` seconds: the pointer rests and moves over the posts, flings, thread clicks, and typing in
/// bursts with pauses, the same every run (a fixed seed), then the process's CPU use and the warm-up's bursts.
async fn session(cx: &mut AsyncApp, h: WindowHandle<Root>, out: String, secs: u64, big: usize, small: usize) {
    let mut seed = 0x9e3779b97f4a7c15u64;
    let mut rnd = move |lo: u64, hi: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        lo + seed % (hi - lo + 1)
    };
    let _ = h.update(cx, |r, _, _| r.open_item(big));
    settle(cx, 1000).await;
    let _ = h.update(cx, |r, w, cx| {
        let f = r.reply.focus_handle(cx);
        w.focus(&f);
    });
    let (u0, s0, c0, i0, w0) = usage();
    let t0 = Instant::now();
    let (mut moves, mut flings, mut clicks, mut keys) = (0u32, 0u32, 0u32, 0u32);
    let mut round = 0u32;
    while t0.elapsed() < Duration::from_secs(secs) {
        round += 1;
        // the pointer rests, then moves over a few rows, each after a rest
        for _ in 0..rnd(2, 4) {
            let y = rnd(150, 600) as f32;
            let _ = h.update(cx, |r, _, cx| r.bench_hover(y, cx));
            moves += 1;
            settle(cx, rnd(300, 2500)).await;
        }
        // a fling: 40 wheel ticks, one a frame, decaying
        if round % 2 == 0 {
            let sign = if round % 4 == 0 { 1.0 } else { -1.0 };
            for k in 0..40 {
                let dy = sign * (120.0 * (1.0 - k as f32 / 40.0) + 4.0);
                let _ = h.update(cx, |r, _, cx| r.bench_scroll(-dy, cx));
                settle(cx, 16).await;
            }
            flings += 1;
            settle(cx, rnd(500, 3000)).await;
        }
        // a thread click, there and back
        if round % 5 == 0 {
            let _ = h.update(cx, |r, _, _| r.open_item(small));
            settle(cx, rnd(1500, 4000)).await;
            let _ = h.update(cx, |r, _, _| r.open_item(big));
            clicks += 2;
            settle(cx, rnd(1000, 3000)).await;
        }
        // typing: a short burst at a person's pace, then a long pause
        if round % 3 == 0 {
            for k in 0..rnd(8, 20) {
                let key = ["a", "b", "c", "d", "e", "f", "g", "h"][k as usize % 8];
                let _ = timed_key(cx, h, key).await;
                keys += 1;
                settle(cx, rnd(80, 220)).await;
            }
            settle(cx, rnd(2000, 6000)).await;
        }
    }
    let wall = t0.elapsed().as_secs_f64();
    let (u1, s1, c1, i1, w1) = usage();
    let (bursts, lpm_skips) = crate::warm::stats();
    let json = serde_json::json!({
        "session_secs": wall, "warm": std::env::var("POINTMAN_NEXT_WARM").unwrap_or_default(),
        "bursts": bursts, "low_power_skips": lpm_skips,
        "actions": {"pointer_moves": moves, "flings": flings, "thread_clicks": clicks, "keys": keys},
        "cpu_ms_user": u1 - u0, "cpu_ms_system": s1 - s0, "cpu_ms_total": (u1 - u0) + (s1 - s0),
        "cycles_g": (c1 - c0) / 1e9, "instructions_g": (i1 - i0) / 1e9, "wakeups": w1 - w0,
    });
    let _ = std::fs::write(&out, serde_json::to_string_pretty(&json).unwrap());
    println!("{}", serde_json::to_string_pretty(&json).unwrap());
    let _ = cx.update(|cx| cx.quit());
}
