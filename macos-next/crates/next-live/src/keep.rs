//! A long-lived thread that comes back after a panic (VEL-87). The board's loaders and its event follower each live
//! as long as the board; before this, one panic on any of them ended it for good, and the window showed what it had
//! until a relaunch. [`kept`] runs a thread's body again after it panics, waiting 1 s, then 2, 4… up to a minute
//! between (back to 1 s once a run has lasted a minute), until it returns or the board stops. The panic's log is the
//! app's panic hook's (crashlog.rs), written before the unwinding gets here; a lock it held is taken back (locks.rs).
//! What the body was asked for and hadn't done is asked for again: the loaders' "asked once" marks are cleared.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use crate::Shared;

pub(crate) const FIRST: Duration = Duration::from_secs(1);
pub(crate) const MOST: Duration = Duration::from_secs(60);

/// `body` on this thread, run again after each panic, until it returns or `shared` stops.
pub(crate) fn kept(shared: &Shared, name: &str, body: impl FnMut()) {
    kept_with(name, FIRST, MOST, &|| shared.stopped.load(Ordering::Relaxed), &|| forget_asked(shared), body);
}

/// The loaders' "asked once, not yet loaded" marks: what the panicking run held is asked for again.
fn forget_asked(shared: &Shared) {
    let mut st = shared.state.lock().unwrap();
    st.asked.clear();
    st.filling.clear();
    drop(st);
    shared.traces.lock().unwrap().asked.clear();
    shared.telemetry.lock().unwrap().asked.clear();
    shared.changed();
}

/// [`kept`] with its waits and checks given (tests).
pub(crate) fn kept_with(
    name: &str,
    first: Duration,
    most: Duration,
    stopped: &dyn Fn() -> bool,
    restarted: &dyn Fn(),
    mut body: impl FnMut(),
) {
    let mut wait = first;
    loop {
        let began = Instant::now();
        if catch_unwind(AssertUnwindSafe(&mut body)).is_ok() {
            return;
        }
        // a run that lasted a while starts the waits over
        if began.elapsed() >= most {
            wait = first;
        }
        eprintln!("pointman-next: {name} panicked (its log: ~/Library/Logs/Pointman Next); it starts again in {wait:?}");
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if stopped() {
                return;
            }
            std::thread::sleep((until - Instant::now()).min(Duration::from_millis(50)));
        }
        if stopped() {
            return;
        }
        restarted();
        wait = (wait * 2).min(most);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn a_body_that_panics_runs_again_after_a_growing_wait_until_it_returns() {
        let runs = Cell::new(0);
        let restarts = Cell::new(0);
        let started = Instant::now();
        let mut at = vec![];
        kept_with("test", Duration::from_millis(100), Duration::from_millis(250), &|| false, &|| restarts.set(restarts.get() + 1), || {
            at.push(started.elapsed());
            runs.set(runs.get() + 1);
            if runs.get() < 5 {
                panic!("run {} panics", runs.get());
            }
        });
        assert_eq!((runs.get(), restarts.get()), (5, 4));
        // waits of 100, 200, then 250 ms (the most) twice: the last would be 800 without the most, so under 700 leaves
        // a busy machine 450 ms over the wait (the Air's run had a 250 ms wait come 400 ms after)
        let gaps: Vec<u128> = at.windows(2).map(|w| (w[1] - w[0]).as_millis()).collect();
        assert!(gaps[0] >= 100 && gaps[1] >= 200 && gaps[2] >= 250 && gaps[3] >= 250 && gaps[3] < 700, "{gaps:?}");
    }

    #[test]
    fn a_stopped_board_s_thread_isn_t_started_again() {
        let runs = Cell::new(0);
        let stop = Cell::new(false);
        kept_with("test", Duration::from_millis(200), Duration::from_secs(1), &|| stop.get(), &|| {}, || {
            runs.set(runs.get() + 1);
            stop.set(true);
            panic!("the last one");
        });
        assert_eq!(runs.get(), 1);
    }
}
