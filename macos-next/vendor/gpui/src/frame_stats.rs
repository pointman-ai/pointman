//! Local patch (VEL-56): frame timing and render counts for the latency bench. Not in upstream gpui.
//!
//! A frame, as the display link drives it: `start` (the tick reaches the window, before its `on_next_frame` callbacks
//! run), `draw_done` (layout, prepaint and paint are finished: `Window::draw`), `present_done` (the present call has
//! returned: the scene is handed to the GPU). The screen showing it is up to a vsync later, and isn't observable here.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Instant;

/// What the thread and process had used at a moment: cpu time of this thread, page faults, involuntary switches.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cpu {
    /// this thread's cpu time, ns
    pub thread_ns: u64,
    /// the process's minor page faults
    pub faults: i64,
    /// the process's involuntary context switches (it was descheduled)
    pub switches: i64,
}

/// reads the counters now
pub fn cpu_now() -> Cpu {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    Cpu { thread_ns: ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64, faults: ru.ru_minflt as i64, switches: ru.ru_nivcsw as i64 }
}

/// The newest frame that drew, with its marks.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameStats {
    /// frames drawn so far
    pub n: u64,
    /// the display link's tick reached the window
    pub start: Option<Instant>,
    /// layout, prepaint and paint finished
    pub draw_done: Option<Instant>,
    /// the present call returned
    pub present_done: Option<Instant>,
    /// counters at the tick
    pub cpu_start: Cpu,
    /// counters when the draw finished
    pub cpu_drawn: Cpu,
}

thread_local! {
    static LAST: Cell<FrameStats> = const { Cell::new(FrameStats { n: 0, start: None, draw_done: None, present_done: None, cpu_start: Cpu { thread_ns: 0, faults: 0, switches: 0 }, cpu_drawn: Cpu { thread_ns: 0, faults: 0, switches: 0 } }) };
    static TICK: Cell<Option<Instant>> = const { Cell::new(None) };
    static TICK_CPU: Cell<Cpu> = const { Cell::new(Cpu { thread_ns: 0, faults: 0, switches: 0 }) };
    static RENDERS: RefCell<HashMap<&'static str, u64>> = RefCell::new(HashMap::new());
}

/// the newest frame's marks
pub fn last() -> FrameStats {
    LAST.with(|l| l.get())
}

/// how many times each view type's `render` ran since the last call, most first
pub fn take_renders() -> Vec<(&'static str, u64)> {
    let mut v: Vec<_> = RENDERS.with(|r| r.borrow_mut().drain().collect());
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v
}

pub(crate) fn tick() {
    TICK.with(|t| t.set(Some(Instant::now())));
    TICK_CPU.with(|t| t.set(cpu_now()));
}

pub(crate) fn draw_done() {
    let now = Instant::now();
    let cpu = cpu_now();
    LAST.with(|l| {
        let mut s = l.get();
        s.cpu_start = TICK_CPU.with(|t| t.get());
        s.cpu_drawn = cpu;
        s.n += 1;
        s.start = TICK.with(|t| t.get());
        s.draw_done = Some(now);
        s.present_done = None;
        l.set(s);
    });
}

pub(crate) fn present_done() {
    let now = Instant::now();
    LAST.with(|l| {
        let mut s = l.get();
        s.present_done = Some(now);
        l.set(s);
    });
}

pub(crate) fn rendered(view: &'static str) {
    RENDERS.with(|r| *r.borrow_mut().entry(view).or_default() += 1);
}

/// counts one named event (a list item built, say) with the render counts; `take_renders` returns it too
pub fn count(name: &'static str) {
    rendered(name)
}

// ---- the event log (round 4): what ran, and when, so a slow frame can be matched to its cause

/// One thing that ran: a poll, a task, an a11y send, a glyph rasterized, a texture grown.
#[derive(Clone, Debug)]
pub struct Event {
    /// what ran
    pub name: &'static str,
    /// when it began
    pub start: Instant,
    /// when it ended
    pub end: Instant,
    /// on the app's main thread
    pub main: bool,
}

static LOG: std::sync::Mutex<Vec<Event>> = std::sync::Mutex::new(Vec::new());
const LOG_CAP: usize = 200_000;

/// a span that logs itself when dropped
pub struct Span {
    name: &'static str,
    start: Instant,
    min: std::time::Duration,
}

/// Logs `name` from now until the guard drops (always).
pub fn span(name: &'static str) -> Span {
    Span { name, start: Instant::now(), min: std::time::Duration::ZERO }
}

/// Logs `name` from now until the guard drops, only if it took at least `min`.
pub fn span_over(name: &'static str, min: std::time::Duration) -> Span {
    Span { name, start: Instant::now(), min }
}

impl Drop for Span {
    fn drop(&mut self) {
        let end = Instant::now();
        if end - self.start < self.min {
            return;
        }
        let main = std::thread::current().name() == Some("main");
        if let Ok(mut l) = LOG.lock() {
            if l.len() < LOG_CAP {
                l.push(Event { name: self.name, start: self.start, end, main });
            }
        }
    }
}

/// the events that overlap `[from, to]`, oldest first
pub fn events_between(from: Instant, to: Instant) -> Vec<Event> {
    let l = LOG.lock().unwrap();
    l.iter().filter(|e| e.end >= from && e.start <= to).cloned().collect()
}

/// forget events that ended before `t` (the bench calls it now and then)
pub fn forget_before(t: Instant) {
    LOG.lock().unwrap().retain(|e| e.end >= t);
}
