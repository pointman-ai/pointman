//! Side threads read before they're opened (MB-1125): the next click is most often a side thread you were told about,
//! and its first open was the one still read from core (956 of them since 25 Nov, p50 497 ms). Read ahead on the fill
//! lane, a side thread is held like an opened one: events keep it up to date (sides.rs `keep`), and its open shows it
//! at once. Nothing is marked read by it.
//!
//! **Which.** A: the side threads of the Inbox's and Needs you's items, as `attention` last read them. B: one someone
//! else just replied in, in a channel you opened in the last day (`opened`, kept with this Mac's copy). A first, B only
//! has what A leaves, except a B reply in a channel shown in the last 10 minutes: it goes before A. Newest first in each.
//!
//! **How much.** One read at a time, at most `PER_MINUTE` a minute and `PER_HOUR` an hour, none while a click's read is
//! running, or after one failed till core answers again. At most `MOST` held from warming: the oldest goes (its file with it) unless you've opened it, it has
//! something unread for you, or the Inbox still has it. A read that fails (offline: at once) isn't held, and is tried
//! again only under the same caps. Nothing runs on a timer: each event, Inbox read and read that lands takes a step.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant, SystemTime};

use next_board::Post;

use crate::{Shared, State, Want, sides};

pub(crate) const PER_MINUTE: usize = 6;
pub(crate) const PER_HOUR: usize = 30;
pub(crate) const MOST: usize = 40;
/// how long a channel counts as one you opened, for B
pub(crate) const OPENED_FOR: i64 = 24 * 3600;
/// a reply in a channel shown this lately goes before A: you're watching it (`opened` is set again each minute it's shown)
const WATCHED: i64 = 10 * 60;
const STUCK: Duration = Duration::from_secs(60);

/// How a thread or side thread came to be held, for the log line of its open (`open_timer::held`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Source {
    Warmed,
    Disk,
    Opened,
    /// a side thread's root with no replies yet, held in its channel's posts (`sides::alone`)
    Root,
}

impl Source {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Source::Warmed => "warmed",
            Source::Disk => "disk",
            Source::Opened => "opened",
            Source::Root => "root",
        }
    }
}

#[derive(Default)]
pub(crate) struct Warm {
    /// A: (thread, root) of the Inbox's and Needs you's side threads, in their order
    a: Vec<(String, String)>,
    /// B: (thread, root) replied in lately, newest first
    b: VecDeque<(String, String)>,
    /// the side thread being read now, since when (one whose loader restarted is given up after `STUCK`)
    inflight: Option<(String, Instant)>,
    /// when each warm read went, this last hour (a failed one isn't counted)
    sent: VecDeque<Instant>,
    /// a warm read failed: none more till a read lands or an event comes (core answers again), so a network break
    /// doesn't spend the hour's reads
    pub(crate) down: bool,
    /// roots held from warming and not opened since, oldest first
    held: VecDeque<String>,
    /// threads and roots read ahead (here, or by `warm` for threads): their open says `warmed`
    pub(crate) warmed: HashSet<String>,
    /// roots opened this launch: never dropped
    opened_sides: HashSet<String>,
    /// threads and roots shown this launch: only the first open of each is logged
    shown: HashSet<String>,
    /// when each thread or root held was last read (a file's: when it was written)
    pub(crate) read_at: HashMap<String, SystemTime>,
    /// channel -> when you last opened it, epoch seconds (B), kept with this Mac's copy
    pub(crate) opened: HashMap<String, i64>,
}

fn now_secs() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The side threads of the Inbox's and Needs you's items (A), from `attention`'s read.
pub(crate) fn notified<'a>(st: &mut State, posts: impl Iterator<Item = &'a Post>) {
    let mut a: Vec<(String, String)> = vec![];
    for p in posts {
        if let Some(root) = sides::root_of(p)
            && !a.iter().any(|(_, r)| r == root)
        {
            a.push((p.channel.id.clone(), root.to_string()));
        }
    }
    st.warm.a = a;
}

/// Someone else's reply in a side thread not held here, in a channel you opened in the last day (B).
pub(crate) fn replied(st: &mut State, post: &Post) {
    let Some(root) = sides::root_of(post) else { return };
    let thread = &post.channel.id;
    let mine = post.author.as_option().is_some_and(|a| a.id == st.me_id);
    let lately = st.warm.opened.get(thread).is_some_and(|at| now_secs() - at < OPENED_FOR);
    if mine || !lately || st.sides.contains_key(root) {
        return;
    }
    let b = &mut st.warm.b;
    b.retain(|(_, r)| r != root);
    b.push_front((thread.clone(), root.to_string()));
    b.truncate(MOST);
}

/// A thread or side thread drawn: the first time this launch, one already held says so (ids, age and source only).
pub(crate) fn shown(st: &mut State, key: &str, thread: &str, root: Option<&str>, held: bool) {
    if root.is_none() {
        let now = now_secs();
        // (written again at most once a minute: it's asked on every draw)
        if st.warm.opened.get(thread).is_none_or(|at| now - at >= 60) {
            st.warm.opened.insert(thread.to_string(), now);
        }
    }
    // (once a launch: it's asked on every draw)
    if st.warm.shown.contains(key) {
        return;
    }
    st.warm.shown.insert(key.to_string());
    if root.is_some() {
        st.warm.opened_sides.insert(key.to_string());
        st.warm.held.retain(|r| r != key);
    }
    if !held {
        return;
    }
    let source = if root.is_some() && !st.sides.contains_key(key) {
        Source::Root
    } else if st.warm.warmed.contains(key) {
        Source::Warmed
    } else if st.cached.contains(key) {
        Source::Disk
    } else {
        Source::Opened
    };
    let age = st.warm.read_at.get(key).and_then(|t| t.elapsed().ok());
    eprintln!("pointman-next: {}", crate::open_timer::held_line(thread, root, age, source));
}

/// A thread's or side thread's read landed (any lane): when, and the warm read's end.
pub(crate) fn read(st: &mut State, w: &Want, ok: bool) {
    let key = match w {
        Want::Posts(t) => t,
        Want::Side(_, root) => root,
        _ => return,
    };
    if ok {
        st.warm.read_at.insert(key.clone(), SystemTime::now());
        st.warm.down = false;
    }
    if st.warm.inflight.as_ref().is_some_and(|(r, _)| r == key) {
        st.warm.inflight = None;
        if !ok {
            st.warm.sent.pop_back();
            st.warm.down = true;
        }
        // (a failed read isn't held: sides.rs puts it in `sides` only once it's read)
        if ok && st.sides.contains_key(key) && !st.warm.opened_sides.contains(key) {
            st.warm.warmed.insert(key.clone());
            st.warm.held.push_back(key.clone());
        }
    }
}

/// A full load: what warming held isn't read again (it would be up to 40 reads at every reconnect); it goes, and the
/// next steps read what's still wanted, under the caps.
pub(crate) fn drop_held(st: &mut State) {
    for root in std::mem::take(&mut st.warm.held) {
        st.sides.remove(&root);
    }
}

/// Something for this side thread's root is unread for you (its line's count).
fn unread(st: &State, thread: &str, root: &str) -> bool {
    st.activity.get(thread).into_iter().flatten().any(|a| {
        a.post.as_option().is_some_and(|p| p.id == root) && a.thread.as_option().is_some_and(|t| t.unread > 0)
    })
}

/// The next warm read, if one may go now.
pub(crate) fn step(shared: &Shared) {
    let picked = {
        let mut st = shared.state.lock().unwrap();
        let reads = shared.reads.lock().unwrap();
        next(&mut st, &reads, Instant::now())
    };
    let Some((want, dropped)) = picked else { return };
    if dropped {
        // (its file goes at the next write: disk.rs keeps only what's held)
        shared.changed();
    }
    shared.want(want);
}

/// What `step` reads next, under the caps, and whether a held one was dropped to make room; noted as sent.
fn next(st: &mut State, reads: &HashMap<String, usize>, now: Instant) -> Option<(Want, bool)> {
    // a click's read on the open lane goes first
    let clicking = st.asked.iter().any(|w| matches!(w, Want::Posts(_) | Want::Side(..) | Want::OlderPosts(..)));
    let busy = st.warm.inflight.as_ref().is_some_and(|(_, at)| now.duration_since(*at) < STUCK);
    if !st.loaded || clicking || busy || st.warm.down {
        return None;
    }
    let w = &mut st.warm;
    while w.sent.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(3600)) {
        w.sent.pop_front();
    }
    let last_minute = w.sent.iter().filter(|t| now.duration_since(**t) < Duration::from_secs(60)).count();
    if last_minute >= PER_MINUTE || w.sent.len() >= PER_HOUR {
        return None;
    }
    // a reply in a channel shown in the last WATCHED first (the thread you're watching), then A, then the rest of B
    let fresh = |t: &String| w.opened.get(t).is_some_and(|at| now_secs() - at < WATCHED);
    let watched = w.b.iter().filter(|(t, _)| fresh(t));
    let waiting: Vec<&(String, String)> = watched.chain(&w.a).chain(&w.b).filter(|(_, r)| !st.sides.contains_key(r) && !reads.contains_key(r)).collect();
    let (thread, root) = (*waiting.first()?).clone();
    let which = if w.b.iter().any(|(t, r)| *r == root && fresh(t)) {
        "B, watched"
    } else if w.a.iter().any(|(_, r)| *r == root) {
        "A"
    } else {
        "B"
    };
    let queued = waiting.iter().map(|(_, r)| r).collect::<HashSet<_>>().len() - 1;
    // room for it: the oldest held that's neither unread for you nor one you were told about (opened ones aren't held)
    let mut dropped = false;
    if st.warm.held.len() >= MOST {
        let told: HashSet<&String> = st.warm.a.iter().map(|(_, r)| r).collect();
        let i = st.warm.held.iter().position(|r| {
            let t = st.sides.get(r).map(|s| s.thread.as_str()).unwrap_or_default();
            !told.contains(r) && !unread(st, t, r)
        })?;
        let gone = st.warm.held.remove(i).unwrap_or_default();
        st.sides.remove(&gone);
        dropped = true;
    }
    let w = &mut st.warm;
    w.b.retain(|(_, r)| *r != root);
    w.inflight = Some((root.clone(), now));
    w.sent.push_back(now);
    eprintln!("pointman-next: {}", sent_line(&thread, &root, which, queued));
    Some((Want::Side(thread, root), dropped))
}

/// A warm read's log line: ids, which rule it came from, and how many more wait (no words of posts).
fn sent_line(thread: &str, root: &str, which: &str, queued: usize) -> String {
    format!("warm read {root} in {thread} ({which}), {queued} queued")
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::{Board, PostActivity, pb};
    use serde_json::{Value, json};

    use super::*;
    use crate::{LiveBoard, apply, sides::Side};

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn post(id: &str, by: &str, root: Option<&str>) -> Value {
        let mut p = json!({"id": id, "channel": {"id": "ch_1"}, "author": {"id": by, "name": by}, "createdAt": "2026-12-16T07:00:00Z",
                           "blocks": [{"id": format!("block_{id}"), "text": {"markdown": "words"}}]});
        if let Some(r) = root {
            p["inThread"] = json!({"id": r});
        }
        p
    }

    fn side(thread: &str) -> Side {
        Side { thread: thread.into(), ..Default::default() }
    }

    fn pair(t: &str, r: &str) -> (String, String) {
        (t.to_string(), r.to_string())
    }

    fn loaded() -> State {
        State { loaded: true, ..Default::default() }
    }

    /// `next` as `step` takes it, with the read it starts landing at once (`ok`): the root read, or None.
    fn go(st: &mut State, now: Instant, ok: bool) -> Option<String> {
        let (want, _) = next(st, &HashMap::new(), now)?;
        let Want::Side(t, root) = &want else { panic!("{want:?}") };
        if ok {
            st.sides.insert(root.clone(), side(t));
        }
        read(st, &want, ok);
        Some(root.clone())
    }

    #[test]
    fn the_inbox_goes_before_replies_and_each_once() {
        let mut st = loaded();
        let now = Instant::now();
        st.warm.b = [pair("ch_2", "post_20")].into();
        notified(&mut st, [serde_json::from_value::<Post>(post("post_11", "mem_2", Some("post_10"))).unwrap()].iter());
        assert_eq!(go(&mut st, now, true).as_deref(), Some("post_10"), "A first");
        assert_eq!(go(&mut st, now, true).as_deref(), Some("post_20"), "then B");
        assert_eq!(go(&mut st, now, true), None, "both held: nothing more");
        assert_eq!(sent_line("ch_2", "post_20", "B", 3), "warm read post_20 in ch_2 (B), 3 queued");
        assert!(st.warm.held.contains(&"post_10".to_string()) && st.warm.warmed.contains("post_20"));
    }

    #[test]
    fn a_reply_in_a_channel_shown_in_the_last_ten_minutes_goes_before_the_inbox() {
        let mut st = loaded();
        let now = Instant::now();
        st.warm.a = vec![pair("ch_1", "post_10")];
        st.warm.b = [pair("ch_3", "post_30"), pair("ch_2", "post_20")].into();
        st.warm.opened.insert("ch_2".into(), now_secs() - 60);
        st.warm.opened.insert("ch_3".into(), now_secs() - WATCHED - 60);
        assert_eq!(go(&mut st, now, true).as_deref(), Some("post_20"), "watched: before A");
        assert_eq!(go(&mut st, now, true).as_deref(), Some("post_10"), "then A");
        assert_eq!(go(&mut st, now, true).as_deref(), Some("post_30"), "shown 11 min ago: after A, as before");
    }

    #[test]
    fn six_a_minute_thirty_an_hour_one_at_a_time_and_never_beside_a_click() {
        let mut st = loaded();
        st.warm.a = (0..60).map(|i| pair("ch_1", &format!("post_{}", 100 + i))).collect();
        let t0 = Instant::now();
        for _ in 0..PER_MINUTE {
            assert!(go(&mut st, t0, true).is_some());
        }
        assert_eq!(go(&mut st, t0, true), None, "the seventh in a minute waits");
        let mut t = t0;
        while st.warm.sent.len() < PER_HOUR {
            t += Duration::from_secs(61);
            assert!(go(&mut st, t, true).is_some());
        }
        assert_eq!(go(&mut st, t + Duration::from_secs(61), true), None, "thirty in the hour: none more");
        assert!(go(&mut st, t0 + Duration::from_secs(3601), true).is_some(), "the first hour's gone by");
        // one in flight: the next waits for it (or for STUCK, a loader that restarted)
        let later = t0 + Duration::from_secs(7300);
        assert!(next(&mut st, &HashMap::new(), later).is_some());
        assert!(next(&mut st, &HashMap::new(), later).is_none(), "one at a time");
        assert!(next(&mut st, &HashMap::new(), later + STUCK).is_some(), "given up after STUCK");
        // a click's read on the open lane
        st.warm.inflight = None;
        st.asked.insert(Want::Posts("ch_9".into()));
        assert!(next(&mut st, &HashMap::new(), later + 2 * STUCK).is_none(), "a click goes first");
    }

    #[test]
    fn a_failed_read_isnt_held_and_an_opened_one_is_never_dropped() {
        let mut st = loaded();
        let now = Instant::now();
        st.warm.a = vec![pair("ch_1", "post_1"), pair("ch_1", "post_2")];
        assert_eq!(go(&mut st, now, false).as_deref(), Some("post_1"));
        assert!(st.warm.inflight.is_none() && st.warm.held.is_empty() && !st.sides.contains_key("post_1"), "failed: not held");
        // tried again once core answers (any read that lands), under the caps
        read(&mut st, &Want::Posts("ch_9".into()), true);
        assert_eq!(go(&mut st, now, true).as_deref(), Some("post_1"));
        shown(&mut st, "post_1", "ch_1", Some("post_1"), true);
        assert!(st.warm.held.is_empty(), "opened: never dropped");
    }

    #[test]
    fn ten_failed_warms_in_a_row_send_one_read_and_spend_none_of_the_hour() {
        let mut st = loaded();
        st.warm.a = (0..10).map(|i| pair("ch_1", &format!("post_{}", 100 + i))).collect();
        let now = Instant::now();
        let sent = (0..10).filter(|_| go(&mut st, now, false).is_some()).count();
        assert_eq!((sent, st.warm.sent.len()), (1, 0), "one read, none of the hour's");
        // an event says core answers again
        st.warm.down = false;
        assert!(go(&mut st, now, true).is_some());
    }

    #[test]
    fn at_forty_the_oldest_goes_but_never_one_unread_for_you_or_one_youre_told_about() {
        let mut st = loaded();
        for i in 0..MOST {
            let r = format!("post_{}", 100 + i);
            st.sides.insert(r.clone(), side("ch_1"));
            st.warm.held.push_back(r);
        }
        let line: PostActivity = serde_json::from_value(json!({"post": {"id": "post_100"}, "thread": {"post": {"id": "post_100"}, "unread": 1}})).unwrap();
        st.activity.insert("ch_1".into(), vec![line]);
        st.warm.a = vec![pair("ch_1", "post_101"), pair("ch_1", "post_900")];
        let (want, dropped) = next(&mut st, &HashMap::new(), Instant::now()).unwrap();
        assert_eq!(want, Want::Side("ch_1".into(), "post_900".into()));
        assert!(dropped);
        assert!(!st.sides.contains_key("post_102"), "the oldest that may go, went");
        assert!(st.sides.contains_key("post_100") && st.sides.contains_key("post_101"), "unread, told: kept");
        // none may go: nothing more is read
        let mut st2 = loaded();
        st2.warm.a = (0..=MOST).map(|i| pair("ch_1", &format!("post_{}", 100 + i))).collect();
        for (_, r) in st2.warm.a.clone().into_iter().take(MOST) {
            st2.sides.insert(r.clone(), side("ch_1"));
            st2.warm.held.push_back(r);
        }
        assert!(next(&mut st2, &HashMap::new(), Instant::now()).is_none(), "all told about: kept, and no room");
    }

    #[test]
    fn a_reply_counts_from_someone_else_in_a_channel_you_opened_today() {
        let mut st = loaded();
        st.me_id = "mem_1".into();
        let p = |by: &str, r: &str| serde_json::from_value::<Post>(post("post_9", by, Some(r))).unwrap();
        replied(&mut st, &p("mem_2", "post_1"));
        assert!(st.warm.b.is_empty(), "a channel not opened");
        shown(&mut st, "ch_1", "ch_1", None, true);
        replied(&mut st, &p("mem_1", "post_1"));
        assert!(st.warm.b.is_empty(), "your own reply");
        replied(&mut st, &p("mem_2", "post_1"));
        replied(&mut st, &p("mem_2", "post_2"));
        replied(&mut st, &p("mem_3", "post_1"));
        assert_eq!(st.warm.b, [pair("ch_1", "post_1"), pair("ch_1", "post_2")], "newest first, once each");
        st.warm.opened.insert("ch_1".into(), now_secs() - OPENED_FOR - 1);
        replied(&mut st, &p("mem_2", "post_3"));
        assert_eq!(st.warm.b.len(), 2, "opened over a day ago");
    }

    /// The Inbox's side thread is read before it's opened, opens with no read, takes a reply from the stream with no
    /// read, and nothing is marked read by it.
    #[test]
    fn an_inbox_side_thread_is_held_before_its_opened_and_kept_up_by_the_stream() {
        let (url, seen) = next_device::stand_in::core_parallel(|method, path, _| {
            let (route, query) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_1", "kind": "KIND_CHANNEL", "name": "One"}]})),
                ("GET", r) if r.contains("inbox") => (200, json!({"items": [{"post": post("post_5", "mem_2", Some("post_1"))}]})),
                ("GET", r) if r.ends_with("/posts") && query.contains("in_thread=post_1") => {
                    (200, json!({"posts": [post("post_1", "mem_2", None), post("post_5", "mem_2", Some("post_1"))], "page": {}}))
                }
                ("GET", r) if r.ends_with("/posts") => (200, json!({"posts": [post("post_1", "mem_2", None)],
                    "activity": [{"post": {"id": "post_1"}, "thread": {"post": {"id": "post_1"}, "replies": 1, "unread": 1}}], "page": {}})),
                _ => (200, json!({})),
            }
        });
        let b = LiveBoard::open(&url, "tok");
        let side_reads = || seen.lock().unwrap().iter().filter(|(_, p, _)| p.contains("in_thread=post_1")).count();
        until("the side thread read ahead", || b.shared.state.lock().unwrap().warm.held.contains(&"post_1".to_string()));
        until("ch_1 read ahead", || b.shared.state.lock().unwrap().activity.contains_key("ch_1"));
        apply(&b.shared, serde_json::from_value::<pb::Event>(json!({"channel": {"id": "ch_1"}, "postCreated": {"post": post("post_7", "mem_3", Some("post_1"))}})).unwrap());
        let got: Vec<String> = b.side_posts("ch_1", "post_1").iter().map(|p| p.id.clone()).collect();
        assert_eq!(got, ["post_1", "post_5", "post_7"], "at once, the reply with it");
        assert_eq!(side_reads(), 1, "read once, ahead");
        let unread = b.activity("ch_1").iter().filter_map(|a| a.thread.as_option().map(|t| t.unread)).max();
        assert_eq!(unread, Some(2), "still unread for you, one more with the reply");
        // (a read mark's path says "read"; "thread" isn't one)
        let marks: Vec<String> = seen.lock().unwrap().iter().filter(|(m, p, _)| m != "GET" && p.to_lowercase().replace("thread", "").contains("read")).map(|(m, p, _)| format!("{m} {p}")).collect();
        assert!(marks.is_empty(), "nothing marked read: {marks:?}");
    }
}
