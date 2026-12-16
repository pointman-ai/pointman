//! How long a thread's or a side thread's first open waited for its posts (VEL-176): from the draw that first asked for
//! them to the posts being here to draw, split into the wait for the loader and the read from core. One line in the
//! log per open, ids only, so a day of real use gives the median and the slowest. A reload of posts already shown
//! isn't an open and says nothing: only `want_once` starts the clock.

use std::collections::BTreeMap;
use std::time::Instant;

use crate::locks::Mutex;
use crate::{Shared, Want};

pub(crate) type AskedAt = Mutex<BTreeMap<Want, Instant>>;

/// A thread's posts or a side thread asked for, for the first time while it's pending.
pub(crate) fn asked(shared: &Shared, want: &Want) {
    if matches!(want, Want::Posts(_) | Want::Side(..)) {
        shared.asked_at.lock().unwrap().insert(want.clone(), Instant::now());
    }
}

/// Its posts are here to draw: says how long that took, once (the entry goes with the first call).
pub(crate) fn shown(shared: &Shared, want: &Want, read_from: Instant, posts: usize) {
    let Some(asked) = shared.asked_at.lock().unwrap().remove(want) else { return };
    eprintln!("pointman-next: {}", line(want, asked, read_from, Instant::now(), posts));
}

/// A thread's whole stream has come: every page of a first open, or a reload of one already shown (an event's, or a
/// stream gap's read of everything again), with the calls it took. A first open of one page said it all in `shown`.
pub(crate) fn read(thread: &str, first: bool, read_from: Instant, posts: usize, calls: usize) {
    if first && calls == 1 {
        return;
    }
    eprintln!("pointman-next: {}", read_line(thread, first, read_from.elapsed().as_millis(), posts, calls));
}

fn read_line(thread: &str, first: bool, ms: u128, posts: usize, calls: usize) -> String {
    let what = if first { "all of thread" } else { "reload of thread" };
    format!("{what} {thread}: {posts} posts in {calls} calls, {ms} ms reading from core")
}

/// The stream fell behind or reconnected: everything is read again, the posts of every thread held here too.
pub(crate) fn gap(threads: usize) {
    eprintln!("pointman-next: stream gap: everything is read again, {threads} threads' posts with it");
}

/// MB-1125: an open shown from what was held (read ahead, this Mac's copy, or an earlier read), which `shown` never
/// says: its ids, how long ago what it shows was read, and how it came to be held. Never the posts' words.
pub(crate) fn held_line(thread: &str, root: Option<&str>, age: Option<std::time::Duration>, source: crate::warm::Source) -> String {
    let what = match root {
        Some(root) => format!("side thread {root} in {thread}"),
        None => format!("thread {thread}"),
    };
    let age = age.map_or("at an unknown time".to_string(), |a| format!("{} s before", a.as_secs()));
    format!("open {what}: held, read {age} ({})", source.word())
}

fn line(want: &Want, asked: Instant, read_from: Instant, now: Instant, posts: usize) -> String {
    let ms = |from: Instant, to: Instant| to.saturating_duration_since(from).as_millis();
    let what = match want {
        Want::Side(thread, root) => format!("side thread {root} in {thread}"),
        Want::Posts(thread) => format!("thread {thread}"),
        other => format!("{other:?}"),
    };
    format!(
        "open {what}: {posts} posts after {} ms ({} ms waiting for the loader, {} ms reading from core)",
        ms(asked, now),
        ms(asked, read_from),
        ms(read_from, now)
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn an_opens_line_splits_the_wait_from_the_read_and_names_ids_only() {
        let asked = Instant::now();
        let (read_from, now) = (asked + Duration::from_millis(150), asked + Duration::from_millis(1_050));
        assert_eq!(
            line(&Want::Posts("ch_7".into()), asked, read_from, now, 50),
            "open thread ch_7: 50 posts after 1050 ms (150 ms waiting for the loader, 900 ms reading from core)"
        );
        assert_eq!(
            line(&Want::Side("ch_7".into(), "post_9".into()), asked, read_from, now, 3),
            "open side thread post_9 in ch_7: 3 posts after 1050 ms (150 ms waiting for the loader, 900 ms reading from core)"
        );
    }

    #[test]
    fn a_held_opens_line_says_its_age_and_source_and_ids_only() {
        use crate::warm::Source;
        let age = Some(Duration::from_millis(42_700));
        assert_eq!(held_line("ch_7", Some("post_9"), age, Source::Warmed), "open side thread post_9 in ch_7: held, read 42 s before (warmed)");
        assert_eq!(held_line("ch_7", None, age, Source::Disk), "open thread ch_7: held, read 42 s before (disk)");
        assert_eq!(held_line("ch_7", None, None, Source::Opened), "open thread ch_7: held, read at an unknown time (opened)");
        assert_eq!(held_line("ch_7", Some("post_9"), None, Source::Root), "open side thread post_9 in ch_7: held, read at an unknown time (root)");
    }

    #[test]
    fn a_whole_streams_line_says_first_open_from_reload_with_its_calls() {
        assert_eq!(read_line("ch_7", true, 2_400, 450, 3), "all of thread ch_7: 450 posts in 3 calls, 2400 ms reading from core");
        assert_eq!(read_line("ch_7", false, 900, 450, 3), "reload of thread ch_7: 450 posts in 3 calls, 900 ms reading from core");
    }
}
