//! What Next shows, kept on this Mac (MB-1125), so a thread paints at once at launch, before core answers: your channels
//! and who you are, each thread's newest posts (`MOST`) and the side threads opened, with what's around them, in the
//! app's folder (`places::folder()/cache/<board>`, only this user can read it). Nothing is kept for a board a launch
//! didn't name (a test's), and never a secret's value: those are read when shown and kept in memory only.
//!
//! **What's shown from it, and what follows.** At launch the kept posts are shown as they are, and the events stream
//! goes on from the last event the cache had seen, so core sends what happened since (posts, edits, deletions,
//! reactions) and they're applied as they'd be live. Core keeps 7 days of events; one further behind than it can send
//! answers with a gap, the threads kept are taken as stale (`State::cached` cleared), and the full load reads each again
//! back to its oldest post held. A cache with no event yet is stale from the start.
//!
//! **Written** by a thread of its own (`writer`), every `EVERY` while the board changes, never on the window's: each
//! thread's file only when its posts changed, then renamed into place. Only your channels' threads are written, and a
//! channel's file goes once it's no longer yours (you left it, a DM closed); sign-out and another key remove it all
//! (`forget`). A file that doesn't parse, or of another version, is dropped, never read as best it can be.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use next_board::{Channel, ListLoad, Post, PostActivity};
use serde::{Deserialize, Serialize};

use crate::{Shared, State, sides::Side};

/// The files' shape: one of another is dropped (no upgrade: the next load writes them again).
const VERSION: u32 = 1;
/// The newest posts kept of a thread or a side thread.
const MOST: usize = 300;
/// How often what changed is written.
const EVERY: Duration = if cfg!(test) { Duration::from_millis(100) } else { Duration::from_secs(3) };
/// A thread whose file hasn't changed for this long isn't kept.
const KEPT_FOR: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Serialize, Deserialize, Default)]
struct Index {
    v: u32,
    event: Option<String>,
    /// threads and side threads (by root) with a read asked for or running when it was written: an event may have
    /// asked for it, so they're read again at launch rather than taken as up to date (`Shared::reads`)
    #[serde(default)]
    unsure: Vec<String>,
    me: String,
    me_id: String,
    channels: Vec<Channel>,
    /// channel -> when you last opened it (epoch seconds), this last day: who's replied there is read ahead (warm.rs)
    #[serde(default)]
    opened: HashMap<String, i64>,
}

/// A thread's posts, or a side thread's (`root`), oldest first.
#[derive(Serialize, Deserialize)]
struct Kept {
    v: u32,
    thread: String,
    root: Option<String>,
    posts: Vec<Post>,
    activity: Vec<PostActivity>,
}

/// The folder a launched app keeps `address`'s board in; None for a board no launch named (tests, keys-smoke).
pub(crate) fn folder_for(address: &str) -> Option<PathBuf> {
    let name: String = address.trim().trim_end_matches('/').chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '_' }).collect();
    crate::places::named().then(|| crate::places::folder().join("cache").join(name))
}

/// The kept board, put in `st`; the event it had seen, to follow the stream from. A folder that isn't this version's,
/// or doesn't parse, is removed.
pub(crate) fn load(dir: &Path, st: &mut State) -> Option<String> {
    let index = std::fs::read(dir.join("index.json")).ok().and_then(|b| serde_json::from_slice::<Index>(&b).ok());
    let Some(index) = index.filter(|i| i.v == VERSION) else {
        let _ = std::fs::remove_dir_all(dir);
        return None;
    };
    (st.me, st.me_id, st.channels, st.warm.opened) = (index.me, index.me_id, index.channels, index.opened);
    let files: Vec<PathBuf> = std::fs::read_dir(dir.join("threads")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    // (with when it was written: how old an open shown from it is, warm.rs)
    let read = |file: &PathBuf| {
        let at = std::fs::metadata(file).and_then(|m| m.modified()).ok()?;
        let fresh = at.elapsed().is_ok_and(|e| e < KEPT_FOR);
        std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<Kept>(&b).ok()).filter(|k| fresh && k.v == VERSION).map(|k| (k, at))
    };
    // read on every core at once: it's before the window's first paint (150 threads of 300 posts: 67 ms on one)
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    // (each file with what was read of it: a part that panics loses only its own)
    let read: Vec<(&PathBuf, Option<(Kept, std::time::SystemTime)>)> = std::thread::scope(|s| {
        let parts: Vec<_> =
            files.chunks(files.len().div_ceil(cores).max(1)).map(|part| s.spawn(move || part.iter().map(|f| (f, read(f))).collect::<Vec<_>>())).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap_or_default()).collect()
    });
    for (file, kept) in read {
        let Some((k, at)) = kept else {
            let _ = std::fs::remove_file(file);
            continue;
        };
        // up to date as of its event, which the stream goes on from; with no event, or a read on its way when it was
        // written, it's read again by the first load
        let key = k.root.clone().unwrap_or_else(|| k.thread.clone());
        st.warm.read_at.insert(key.clone(), at);
        if index.event.is_some() && !index.unsure.contains(&key) {
            st.cached.insert(key);
        } else {
            // and stays unsure till a read of it succeeds, should the first load's fail
            st.failed_reads.insert(key);
        }
        match k.root {
            Some(root) => _ = st.sides.insert(root, Side { thread: k.thread, posts: Arc::new(k.posts), activity: k.activity }),
            None => {
                st.posts.insert(k.thread.clone(), Arc::new(k.posts));
                st.activity.insert(k.thread, k.activity);
            }
        }
    }
    index.event
}

/// What a thread's file was last written from: its posts (by their `Arc`) and its activity.
pub(crate) type Written = HashMap<String, (usize, Vec<PostActivity>)>;

/// What `load` put in `st`, as written already: a thread's file is written again only once it changes (and so goes
/// after `KEPT_FOR` unchanged).
pub(crate) fn seed(st: &State) -> Written {
    let threads = st.posts.iter().map(|(t, p)| (t.clone(), (Arc::as_ptr(p) as usize, st.activity.get(t).cloned().unwrap_or_default())));
    threads.chain(st.sides.iter().map(|(r, s)| (r.clone(), (Arc::as_ptr(&s.posts) as usize, s.activity.clone())))).collect()
}

/// Writes what changed every `EVERY`, until the board stops or the cache is forgotten.
pub(crate) fn writer(shared: &Shared, mut written: Written) {
    let mut seen = 0;
    while !shared.stopped.load(Ordering::Relaxed) {
        std::thread::sleep(EVERY);
        let version = shared.version.load(Ordering::Relaxed);
        if version == seen {
            continue;
        }
        seen = version;
        // held while it writes, so `forget` doesn't race a write
        let dir = shared.disk.lock().unwrap();
        let Some(dir) = dir.as_ref() else { return };
        let what = {
            // the reads under the board's lock too: one landing between them would be in neither
            let st = shared.state.lock().unwrap();
            let unsure = shared.reads.lock().unwrap().keys().chain(&st.failed_reads).cloned().collect();
            changed(&st, unsure, &mut written)
        };
        if let Err(e) = write(dir, what) {
            eprintln!("pointman-next: keeping the board on this Mac: {e}");
        }
    }
}

/// What to write, taken under the board's lock (its `Arc`s, cheap), so the files are written outside it.
struct Changed {
    index: Index,
    /// the threads changed since `written`, as their files
    files: Vec<(String, Kept)>,
    /// every file name that's yours, once core has said your channels: the rest go
    yours: Option<HashSet<String>>,
}

fn changed(st: &State, unsure: Vec<String>, written: &mut Written) -> Changed {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let opened = st.warm.opened.iter().filter(|(_, at)| now - **at < crate::warm::OPENED_FOR).map(|(c, at)| (c.clone(), *at)).collect();
    let index = Index { v: VERSION, event: st.event.clone(), unsure, me: st.me.clone(), me_id: st.me_id.clone(), channels: st.channels.clone(), opened };
    let channels: Option<HashSet<&str>> = (st.channels_load == Some(ListLoad::Loaded)).then(|| st.channels.iter().map(|c| c.id.as_str()).collect());
    let threads = st.posts.iter().map(|(t, p)| (t, t, None, p, st.activity.get(t).map(Vec::as_slice).unwrap_or_default()));
    let sides = st.sides.iter().map(|(r, s)| (r, &s.thread, Some(r), &s.posts, s.activity.as_slice()));
    let (mut files, mut yours) = (vec![], HashSet::new());
    for (key, thread, root, posts, activity) in threads.chain(sides) {
        if channels.as_ref().is_some_and(|c| !c.contains(thread.as_str())) {
            continue;
        }
        yours.insert(format!("{key}.json"));
        let now = (Arc::as_ptr(posts) as usize, activity.to_vec());
        if written.get(key) == Some(&now) {
            continue;
        }
        written.insert(key.clone(), now);
        let posts = posts[posts.len().saturating_sub(MOST)..].to_vec();
        let ids: HashSet<&str> = posts.iter().map(|p| p.id.as_str()).collect();
        let activity = activity.iter().filter(|a| a.post.as_option().is_some_and(|p| ids.contains(p.id.as_str()))).cloned().collect();
        files.push((format!("{key}.json"), Kept { v: VERSION, thread: thread.clone(), root: root.cloned(), posts, activity }));
    }
    Changed { index, files, yours: channels.map(|_| yours) }
}

/// `what` in `dir`, each file renamed into place once written; the files of threads that aren't yours any more removed.
fn write(dir: &Path, what: Changed) -> std::io::Result<()> {
    let into = |path: PathBuf, bytes: Vec<u8>| -> std::io::Result<()> {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(tmp, path)
    };
    std::fs::create_dir_all(dir.join("threads"))?;
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    for (name, file) in what.files {
        into(dir.join("threads").join(name), serde_json::to_vec(&file)?)?;
    }
    // last: its event is never ahead of the threads written
    into(dir.join("index.json"), serde_json::to_vec(&what.index)?)?;
    if let Some(yours) = what.yours {
        for file in std::fs::read_dir(dir.join("threads"))?.flatten() {
            if !yours.contains(file.file_name().to_string_lossy().as_ref()) {
                std::fs::remove_file(file.path())?;
            }
        }
    }
    Ok(())
}

/// Sign-out, another key: the board kept here removed, and nothing written after.
pub(crate) fn forget(shared: &Shared) {
    if let Some(dir) = shared.disk.lock().unwrap().take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use next_board::Board;
    use pointman_client::{Client, Error, Heard};
    use serde_json::json;

    use super::*;
    use crate::LiveBoard;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(30);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("next-disk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A core with ch_1, whose posts are post_1 and post_2 until `deleted`, then post_2 alone; what was asked, by path.
    fn core(deleted: Arc<AtomicBool>) -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(move |method, path, _| {
            let post = |i: u32| json!({"id": format!("post_{i}"), "channel": {"id": "ch_1"}, "blocks": [{"text": {"markdown": format!("post {i}")}}]});
            match (method, path.split('?').next().unwrap()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_1", "kind": "KIND_CHANNEL", "name": "one"}]})),
                ("GET", "/v1/workspaces/ws_1/posts") if deleted.load(Ordering::Relaxed) => (200, json!({"posts": [post(2)]})),
                ("GET", "/v1/workspaces/ws_1/posts") => (200, json!({"posts": [post(2), post(1)]})),
                _ => (200, json!({})),
            }
        })
    }

    fn posts_asked(seen: &next_device::stand_in::Seen) -> usize {
        seen.lock().unwrap().iter().filter(|(_, p, _)| p.starts_with("/v1/workspaces/ws_1/posts")).count()
    }

    fn ids(b: &LiveBoard) -> Vec<String> {
        b.posts("ch_1").iter().map(|p| p.id.clone()).collect()
    }

    /// A board kept with `event` as the last it applied, ch_1 read and written.
    fn kept(dir: &Path, url: &str, event: Option<&str>) {
        let b = LiveBoard::kept_in(Client::new(url, "tok"), Some(dir.to_path_buf()));
        wait_for("the first load", || b.loaded());
        wait_for("ch_1's posts", || ids(&b).len() == 2);
        b.shared.state.lock().unwrap().event = event.map(str::to_string);
        b.shared.changed();
        let file = dir.join("threads/ch_1.json");
        wait_for("written", || std::fs::read(dir.join("index.json")).ok().and_then(|i| serde_json::from_slice::<Index>(&i).ok()).is_some_and(|i| i.event.as_deref() == event) && file.exists());
    }

    /// The thread is shown from the copy before core is asked for anything, and the stream goes on from the event the
    /// copy had seen; the full load doesn't read a kept thread again (the stream brings what changed).
    #[test]
    fn a_kept_thread_shows_at_once_and_the_stream_goes_on_from_its_event() {
        let dir = scratch("resume");
        let (url, seen) = core(Arc::default());
        kept(&dir, &url, Some("evt_41"));
        let before = posts_asked(&seen);
        let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
        assert_eq!(ids(&b), ["post_1", "post_2"], "at once, from this Mac");
        // (the stream was asked for from it: pointman-client's hello says `after`, its tests check that)
        assert_eq!(b.shared.state.lock().unwrap().event.as_deref(), Some("evt_41"));
        wait_for("the first load", || b.loaded());
        assert_eq!(posts_asked(&seen), before, "not read again");
    }

    /// Core can't send what happened since (a gap: the copy is too far behind), so the kept thread is read again and a
    /// post deleted meanwhile goes. A copy that had seen no event is read again from the start the same way.
    #[test]
    fn a_gap_reads_the_kept_threads_again_and_a_deleted_post_goes() {
        let dir = scratch("gap");
        let deleted = Arc::new(AtomicBool::new(false));
        let (url, _seen) = core(deleted.clone());
        kept(&dir, &url, Some("evt_41"));
        deleted.store(true, Ordering::Relaxed);
        let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
        assert_eq!(ids(&b), ["post_1", "post_2"], "shown from this Mac");
        let (items, events) = futures::channel::mpsc::unbounded::<Result<Heard, Error>>();
        let shared = b.shared.clone();
        let following = std::thread::spawn(move || crate::follow_events(shared, events));
        items.unbounded_send(Err(Error::Gap("evt_41".into()))).unwrap();
        wait_for("read again: post_1 gone", || ids(&b) == ["post_2"]);
        drop(items);
        following.join().unwrap();
        // no event seen: stale from the start
        let dir = scratch("no-event");
        deleted.store(false, Ordering::Relaxed);
        kept(&dir, &url, None);
        deleted.store(true, Ordering::Relaxed);
        let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir));
        wait_for("read again by the first load", || ids(&b) == ["post_2"]);
    }

    /// An event applied while a read it asked for hasn't landed: the copy written then has the event, but not what
    /// the read brings. That thread is written as unsure, and the next launch reads it again, so the post is there.
    #[test]
    fn a_thread_with_a_read_on_its_way_when_written_is_read_again_at_launch() {
        let dir = scratch("unsure");
        let (hold, newer) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (h2, n2) = (hold.clone(), newer.clone());
        let (url, _seen) = next_device::stand_in::core_parallel(move |method, path, _| {
            let post = |i: u32| json!({"id": format!("post_{i}"), "channel": {"id": "ch_1"}});
            match (method, path.split('?').next().unwrap()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_1", "kind": "KIND_CHANNEL", "name": "one"}]})),
                ("GET", "/v1/workspaces/ws_1/posts") => {
                    while h2.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    let posts = if n2.load(Ordering::Relaxed) { vec![post(3), post(2), post(1)] } else { vec![post(2), post(1)] };
                    (200, json!({"posts": posts}))
                }
                _ => (200, json!({})),
            }
        });
        kept(&dir, &url, Some("evt_41"));
        let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
        assert_eq!(ids(&b), ["post_1", "post_2"]);
        // core has post_3 now; an event asks for ch_1 again, and its read is held back
        (hold.store(true, Ordering::Relaxed), newer.store(true, Ordering::Relaxed));
        b.shared.want(crate::Want::Posts("ch_1".into()));
        let (items, events) = futures::channel::mpsc::unbounded::<Result<Heard, Error>>();
        let shared = b.shared.clone();
        let following = std::thread::spawn(move || crate::follow_events(shared, events));
        items.unbounded_send(Ok(Heard::Event(serde_json::from_value(json!({"id": "evt_42", "channel": {"id": "ch_1"}})).unwrap()))).unwrap();
        let index = || std::fs::read(dir.join("index.json")).ok().and_then(|i| serde_json::from_slice::<Index>(&i).ok()).unwrap_or_default();
        wait_for("written with evt_42, ch_1 unsure", || index().event.as_deref() == Some("evt_42") && index().unsure == ["ch_1"]);
        // quit before the read lands
        drop(items);
        drop(b);
        following.join().unwrap();
        hold.store(false, Ordering::Relaxed);
        let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
        assert_eq!(ids(&b), ["post_1", "post_2"], "shown from the copy at once");
        assert!(!b.shared.state.lock().unwrap().cached.contains("ch_1"), "not taken as up to date");
        wait_for("read again by the first load", || ids(&b) == ["post_1", "post_2", "post_3"]);
    }

    /// How long `load` takes on a copy of James's size, 150 threads of 300 posts (ignored: a timing, run in release:
    /// `test --release -p next-live --lib load_time -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn load_time() {
        let dir = scratch("load-time");
        std::fs::create_dir_all(dir.join("threads")).unwrap();
        let words = "A post of the length agents write here, with a table and a diff now and then. ".repeat(20);
        for t in 0..150 {
            let posts: Vec<Post> = (0..300)
                .map(|i| serde_json::from_value(json!({"id": format!("post_{}", t * 1000 + i), "channel": {"id": format!("ch_{t}")},
                    "author": {"id": "mem_5", "handle": "shipwright", "name": "shipwright"}, "createdAt": "2026-12-15T15:44:07.579Z",
                    "blocks": [{"text": {"markdown": words}}, {"text": {"markdown": "**Next:** a line"}}]}))
                .unwrap())
                .collect();
            let file = Kept { v: VERSION, thread: format!("ch_{t}"), root: None, posts, activity: vec![] };
            std::fs::write(dir.join(format!("threads/ch_{t}.json")), serde_json::to_vec(&file).unwrap()).unwrap();
        }
        std::fs::write(dir.join("index.json"), serde_json::to_vec(&Index { v: VERSION, event: Some("evt_1".into()), ..Default::default() }).unwrap()).unwrap();
        let bytes: u64 = std::fs::read_dir(dir.join("threads")).unwrap().flatten().map(|e| e.metadata().unwrap().len()).sum();
        let started = Instant::now();
        let mut st = State::default();
        load(&dir, &mut st);
        println!("load_time: {} threads, {} MB, {} ms", st.posts.len(), bytes / 1_000_000, started.elapsed().as_millis());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A read that fails (a network blip) is no read: the thread stays unsure in the copy, and the next launch reads it
    /// again, so what it would have brought is there.
    #[test]
    fn a_thread_whose_read_failed_is_read_again_at_launch() {
        let dir = scratch("failed");
        let (fail, newer) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (f2, n2) = (fail.clone(), newer.clone());
        let (url, _seen) = next_device::stand_in::core_parallel(move |method, path, _| {
            let post = |i: u32| json!({"id": format!("post_{i}"), "channel": {"id": "ch_1"}});
            match (method, path.split('?').next().unwrap()) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_1", "kind": "KIND_CHANNEL", "name": "one"}]})),
                ("GET", "/v1/workspaces/ws_1/posts") if f2.load(Ordering::Relaxed) => (500, json!({"error": {"code": "internal", "message": "blip"}})),
                ("GET", "/v1/workspaces/ws_1/posts") if n2.load(Ordering::Relaxed) => (200, json!({"posts": [post(3), post(2), post(1)]})),
                ("GET", "/v1/workspaces/ws_1/posts") => (200, json!({"posts": [post(2), post(1)]})),
                _ => (200, json!({})),
            }
        });
        kept(&dir, &url, Some("evt_41"));
        let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
        (fail.store(true, Ordering::Relaxed), newer.store(true, Ordering::Relaxed));
        b.shared.want(crate::Want::Posts("ch_1".into()));
        let (items, events) = futures::channel::mpsc::unbounded::<Result<Heard, Error>>();
        let shared = b.shared.clone();
        let following = std::thread::spawn(move || crate::follow_events(shared, events));
        items.unbounded_send(Ok(Heard::Event(serde_json::from_value(json!({"id": "evt_42", "channel": {"id": "ch_1"}})).unwrap()))).unwrap();
        wait_for("the read failed", || b.shared.reads.lock().unwrap().is_empty() && b.shared.state.lock().unwrap().failed_reads.contains("ch_1"));
        let index = || std::fs::read(dir.join("index.json")).ok().and_then(|i| serde_json::from_slice::<Index>(&i).ok()).unwrap_or_default();
        wait_for("written with evt_42, ch_1 unsure", || index().event.as_deref() == Some("evt_42") && index().unsure == ["ch_1"]);
        drop(items);
        drop(b);
        following.join().unwrap();
        fail.store(false, Ordering::Relaxed);
        let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
        assert!(!b.shared.state.lock().unwrap().cached.contains("ch_1"), "not taken as up to date");
        wait_for("read again by the first load", || ids(&b) == ["post_1", "post_2", "post_3"]);
        wait_for("sure again once read", || !b.shared.state.lock().unwrap().failed_reads.contains("ch_1"));
    }

    /// A channel you're no longer in (left, a DM closed, removed): its thread's file goes once core's list says so.
    #[test]
    fn a_channel_no_longer_yours_is_no_longer_kept() {
        let dir = scratch("left");
        let left = Arc::new(AtomicBool::new(false));
        let l2 = left.clone();
        let (url, _seen) = next_device::stand_in::core(move |method, path, _| match (method, path.split('?').next().unwrap()) {
            ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
            ("GET", "/v1/workspaces/ws_1/channels") if l2.load(Ordering::Relaxed) => (200, json!({"channels": []})),
            ("GET", "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_1", "kind": "KIND_CHANNEL", "name": "one"}]})),
            ("GET", "/v1/workspaces/ws_1/posts") => (200, json!({"posts": [{"id": "post_1", "channel": {"id": "ch_1"}}]})),
            _ => (200, json!({})),
        });
        let mut b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
        wait_for("ch_1's posts", || ids(&b).len() == 1);
        wait_for("written", || dir.join("threads/ch_1.json").exists());
        left.store(true, Ordering::Relaxed);
        b.refresh();
        wait_for("its file gone", || !dir.join("threads/ch_1.json").exists());
        assert!(dir.join("index.json").exists(), "the rest kept");
    }

    /// A copy of another version, or one that doesn't parse, is dropped: nothing shown from it, and it's gone.
    #[test]
    fn a_copy_of_another_version_or_that_doesnt_parse_is_dropped() {
        let dir = scratch("bad");
        std::fs::create_dir_all(dir.join("threads")).unwrap();
        std::fs::write(dir.join("index.json"), json!({"v": VERSION + 1, "event": "evt_1", "me": "", "me_id": "", "channels": []}).to_string()).unwrap();
        let mut st = State::default();
        assert_eq!(load(&dir, &mut st), None);
        assert!(!dir.exists(), "another version's copy removed");
        std::fs::create_dir_all(dir.join("threads")).unwrap();
        std::fs::write(dir.join("index.json"), serde_json::to_vec(&Index { v: VERSION, event: Some("evt_1".into()), ..Default::default() }).unwrap()).unwrap();
        std::fs::write(dir.join("threads/ch_1.json"), b"{\"v\": 1, \"thread\": ").unwrap();
        std::fs::write(dir.join("threads/ch_2.json"), json!({"v": VERSION + 1, "thread": "ch_2", "root": null, "posts": [], "activity": []}).to_string()).unwrap();
        assert_eq!(load(&dir, &mut st).as_deref(), Some("evt_1"));
        assert!(st.posts.is_empty() && st.cached.is_empty(), "nothing shown from them");
        assert_eq!(std::fs::read_dir(dir.join("threads")).unwrap().count(), 0, "both removed");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Signing out of this Mac removes what it kept of the board (approvals.rs's `sign_out_here`), and nothing is
    /// written after; another key does the same (`follow`'s KeyChanged).
    #[test]
    fn signing_out_removes_the_copy_and_nothing_is_written_after() {
        let dir = scratch("signout");
        let (url, _seen) = core(Arc::default());
        let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
        wait_for("ch_1's posts", || ids(&b).len() == 2);
        wait_for("written", || dir.join("threads/ch_1.json").exists());
        let mut b = b.with_token_forgetter(|| Ok(()));
        b.sign_out_here().unwrap();
        assert!(!dir.exists(), "removed");
        b.shared.changed();
        std::thread::sleep(EVERY * 3);
        assert!(!dir.exists(), "not written again");
    }
}
