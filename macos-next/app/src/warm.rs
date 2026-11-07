//! Wakes the CPU a little before the work. After a second or two without input the cores the app runs on drop to a low
//! clock, and the first frame that does real work (a scroll through posts) draws 3-4 times slower than the same frame
//! mid-fling (VEL-56 round 6: idle scroll draw 12.7 ms, 2.8 ms with two threads spinning through the wait). A pointer
//! move or a wheel tick after a pause starts two threads that spin for a moment, which raises the cluster's clock while
//! the pointer is still on its way to what it will scroll or click. POINTMAN_NEXT_WARM=0 turns it off.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// no input for this long and the cores are taken to have slowed
const PAUSE: Duration = Duration::from_millis(250);
/// how long the threads spin
const BURST: Duration = Duration::from_millis(150);

static LAST: AtomicU64 = AtomicU64::new(0);
static SPINNING: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| !std::env::var("POINTMAN_NEXT_WARM").is_ok_and(|v| v == "0"))
}

/// An input arrived: after a pause, wakes the cores.
pub fn touch() {
    if !enabled() {
        return;
    }
    let now = now_ms();
    let last = LAST.swap(now, Ordering::Relaxed);
    if last != 0 && now - last < PAUSE.as_millis() as u64 {
        return;
    }
    if SPINNING.swap(true, Ordering::AcqRel) {
        return;
    }
    for i in 0..2 {
        std::thread::spawn(move || {
            let end = Instant::now() + BURST;
            let mut x = 1u64;
            while Instant::now() < end {
                for _ in 0..1000 {
                    x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
                }
            }
            if i == 0 {
                SPINNING.store(false, Ordering::Release);
            }
        });
    }
}
