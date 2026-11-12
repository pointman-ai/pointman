//! Traces and telemetry for Pointman Next (VEL-29): the SwiftUI app's trace navigator, a thread's trace (agents, runs,
//! model and tool calls as bars on one time axis), and the telemetry board, ported to GPUI.
//!
//! What it gives the app:
//!   - `view(board, cx)`: the trace navigator (running traces, then the week by day; a search and chips narrow it),
//!     with the picked thread's trace on its right.
//!   - `trace_view(board, thread, cx)`: one thread's trace alone (a thread's "Trace" opens this).
//!   - `telemetry_view(board, cx)`: the telemetry board: its panels as charts, a period and a breakdown.
//!   - `actions()`: the telemetry board's own actions (the trace's keys are keys.toml's `trace.*`).
//!
//! Data comes from `Board::trace`, `traces` and `telemetry`. Sizes are rems, colours `palette(cx)`'s. Accessibility
//! nodes are 160000–169999: the navigator 160000s, the trace 161000–164999, telemetry 165000–169899, the demo's tabs
//! 169900s.

pub mod chart;
pub mod model;
pub mod navigator;
pub mod summaries;
pub mod telemetry;
pub mod trace;

use gpui::{App, Entity, Hsla, Rgba};
use next_actions::Action;
use next_board::SharedBoard;

pub use navigator::{NavigatorEvent, NavigatorView};
pub use telemetry::TelemetryView;
pub use trace::TraceView;

/// The trace navigator, with the picked trace on its right.
pub fn view(board: SharedBoard, cx: &mut App) -> Entity<NavigatorView> {
    navigator::new(board, cx)
}

/// One thread's trace (`thr_…`) alone.
pub fn trace_view(board: SharedBoard, thread: &str, cx: &mut App) -> Entity<TraceView> {
    trace::new(board, Some(thread.to_string()), cx)
}

/// The telemetry board.
pub fn telemetry_view(board: SharedBoard, cx: &mut App) -> Entity<TelemetryView> {
    telemetry::new(board, cx)
}

/// The screens' own actions, beyond keys.toml's `trace.*`: the telemetry board's period and reload.
pub fn actions() -> Vec<Action> {
    vec![
        Action::custom("telemetry.today", "Telemetry for Today", &[]),
        Action::custom("telemetry.week", "Telemetry for 7 Days", &[]),
        Action::custom("telemetry.month", "Telemetry for 30 Days", &[]),
        Action::custom("telemetry.reload", "Reload Telemetry", &[]),
    ]
}

/// `c` at `a` of its alpha
pub(crate) fn tint(c: Rgba, a: f32) -> Hsla {
    let mut h = Hsla::from(c);
    h.a *= a;
    h
}

/// now, unix ms
pub(crate) fn unix_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.).unwrap_or(0.)
}

/// This Mac's offset from UTC at `secs`, in seconds east.
pub(crate) fn tz_offset(secs: i64) -> i64 {
    // SAFETY: localtime_r writes only into the `tm` it's given
    unsafe {
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

/// The keys keys.toml gives, with yours from core over them (the board's `your_keys`, VEL-108).
pub(crate) fn keys(board: &SharedBoard) -> next_actions::Keys {
    let mut k = next_actions::Keys::builtin();
    k.adopt(&board.borrow().your_keys());
    k
}

#[cfg(test)]
mod tests {
    #[test]
    fn its_actions_are_named() {
        let a = super::actions();
        assert!(a.iter().all(|a| a.id.starts_with("telemetry.")));
        assert_eq!(a.len(), 4);
    }
}
