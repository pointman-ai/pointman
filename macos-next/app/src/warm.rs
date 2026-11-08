//! Wakes the CPU a little before the work. After a second or two without input the cores the app runs on drop to a low
//! clock, and the first frame that does real work (a scroll through posts) draws 3-4 times slower than the same frame
//! mid-fling (VEL-56 round 6: idle scroll draw 12.7 ms, 2.8 ms with two threads spinning through the wait). A pointer
//! move or a wheel tick after a pause starts two threads that spin for a moment, which raises the cluster's clock while
//! the pointer is still on its way to what it will scroll or click. It spends battery for speed, so: it is skipped in
//! Low Power Mode (NSProcessInfo.isLowPowerModeEnabled, read at most every 5 s), and POINTMAN_NEXT_WARM picks how
//! much of it runs: `0` off, `wheelkey` only a wheel tick or key starts a burst, anything else (the default) a pointer
//! move over the posts too. Off unless the settings file says `[performance] warm_up = true` (or the variable is set):
//! round 7 measured +270% CPU for it over a scripted session. Every burst is counted (`stats`) for the energy A/B.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// no input for this long and the cores are taken to have slowed (POINTMAN_NEXT_WARM_PAUSE, ms)
fn pause_ms() -> u64 {
    static P: OnceLock<u64> = OnceLock::new();
    *P.get_or_init(|| std::env::var("POINTMAN_NEXT_WARM_PAUSE").ok().and_then(|s| s.parse().ok()).unwrap_or(250))
}
/// how long the threads spin, and how many (POINTMAN_NEXT_WARM_MS / POINTMAN_NEXT_WARM_THREADS, for the energy A/B)
fn burst() -> (Duration, usize) {
    static B: OnceLock<(Duration, usize)> = OnceLock::new();
    *B.get_or_init(|| {
        let n = |k: &str, d: u64| std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d);
        (Duration::from_millis(n("POINTMAN_NEXT_WARM_MS", 150)), n("POINTMAN_NEXT_WARM_THREADS", 2) as usize)
    })
}

static LAST: AtomicU64 = AtomicU64::new(0);
static SPINNING: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Off,
    WheelKey,
    All,
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("POINTMAN_NEXT_WARM").as_deref() {
        Ok("0") | Ok("off") => Mode::Off,
        Ok("wheelkey") => Mode::WheelKey,
        Ok(_) => Mode::All,
        Err(_) if SETTING.load(Ordering::Relaxed) => Mode::All,
        Err(_) => Mode::Off,
    })
}

/// `[performance] warm_up` from the settings file, set at launch before the first input
static SETTING: AtomicBool = AtomicBool::new(false);

pub fn set_enabled(on: bool) {
    SETTING.store(on, Ordering::Relaxed);
}

static BURSTS: AtomicU64 = AtomicU64::new(0);
static LOW_POWER_SKIPS: AtomicU64 = AtomicU64::new(0);
/// when Low Power Mode was last read (ms on `now_ms`'s clock), and what it said
static LPM_AT: AtomicU64 = AtomicU64::new(0);
static LPM: AtomicBool = AtomicBool::new(false);

/// bursts started, and bursts a Low Power Mode skipped
pub fn stats() -> (u64, u64) {
    (BURSTS.load(Ordering::Relaxed), LOW_POWER_SKIPS.load(Ordering::Relaxed))
}

#[cfg(target_os = "macos")]
fn read_low_power() -> bool {
    objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled()
}
#[cfg(not(target_os = "macos"))]
fn read_low_power() -> bool {
    false
}

/// Low Power Mode is on (POINTMAN_NEXT_LOW_POWER=1 says so for a test), read at most every 5 s
fn low_power(now: u64) -> bool {
    if std::env::var("POINTMAN_NEXT_LOW_POWER").is_ok_and(|v| v == "1") {
        return true;
    }
    let at = LPM_AT.load(Ordering::Relaxed);
    if at == 0 || now - at >= 5000 {
        LPM.store(read_low_power(), Ordering::Relaxed);
        LPM_AT.store(now, Ordering::Relaxed);
    }
    LPM.load(Ordering::Relaxed)
}

/// A wheel tick or a key arrived: after a pause, wakes the cores.
pub fn touch() {
    touch_as(false)
}

/// The pointer moved over the posts: the same, unless POINTMAN_NEXT_WARM=wheelkey.
pub fn touch_pointer() {
    touch_as(true)
}

fn touch_as(pointer: bool) {
    let m = mode();
    if m == Mode::Off {
        return;
    }
    let now = now_ms();
    if pointer && m == Mode::WheelKey {
        return;
    }
    let last = LAST.swap(now, Ordering::Relaxed);
    if last != 0 && now - last < pause_ms() {
        return;
    }
    if low_power(now) {
        LOW_POWER_SKIPS.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if SPINNING.swap(true, Ordering::AcqRel) {
        return;
    }
    BURSTS.fetch_add(1, Ordering::Relaxed);
    let (len, threads) = burst();
    for i in 0..threads.max(1) {
        std::thread::spawn(move || {
            let end = Instant::now() + len;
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
