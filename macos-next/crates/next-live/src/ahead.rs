//! New posts' files fetched before anyone opens them (MB-1245): a post that comes in, or a post under a day old in a
//! channel or side thread read again, has its files read, its tiles' pictures fetched at the size they're drawn, and
//! the file itself when it's small (`MOST_BYTES`; a video or a sound only its picture). Older posts' files wait to be
//! opened. All of it goes in the capped cache (copies.rs), so nothing here grows the disk past its cap.
//!
//! One file at a time, newest first, and only while no screen's fetch is under way: a picture you're looking at never
//! waits for one you aren't. None starts while you're in a call. At most `MOST_WAITING` wait: the oldest go.

use std::collections::{HashSet, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar};
use std::time::{Duration, SystemTime};

use next_board::{Post, files, pb};
use pointman_client::Client;

use crate::locks::Mutex;
use crate::{Shared, Want, calls, media};

/// How old a post may be for its files to count as new.
const NEW: i64 = 24 * 3600;
const MOST_WAITING: usize = 60;
/// The largest file fetched whole: an opened picture is the original.
const MOST_BYTES: i64 = 10 * 1000 * 1000;
/// How often a wait looks again.
const LOOK: Duration = Duration::from_millis(50);

/// A file at the version its post attached, and the size its tile draws it.
type Ask = (String, Option<String>, u32);

#[derive(Default)]
pub(crate) struct Ahead {
    line: Mutex<Line>,
    more: Condvar,
}

#[derive(Default)]
struct Line {
    /// the newest first
    waiting: VecDeque<Ask>,
    /// asked for this launch: once each
    asked: HashSet<Ask>,
}

/// These posts' files, if the posts are new, put in line.
pub(crate) fn posts<'a>(shared: &Shared, posts: impl IntoIterator<Item = &'a Post>) {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut line = shared.ahead.line.lock().unwrap();
    for p in posts.into_iter().filter(|p| p.created_at.as_option().is_some_and(|t| now - t.seconds < NEW)) {
        let all: Vec<_> = files::attached(p).collect();
        let px = if all.len() == 1 { files::CARD_PX } else { files::TILE_PX };
        for (file, version) in all {
            let ask = (file, version, px);
            if line.asked.insert(ask.clone()) {
                line.waiting.push_front(ask);
            }
        }
    }
    line.waiting.truncate(MOST_WAITING);
    drop(line);
    shared.ahead.more.notify_one();
}

/// Fetches what's in line, one file at a time, until the board stops (`live-ahead`).
pub(crate) fn run(shared: &Arc<Shared>, client: &Client, address: &str) {
    while !shared.stopped.load(Ordering::Relaxed) {
        let next = {
            let mut line = shared.ahead.line.lock().unwrap();
            if line.waiting.is_empty() {
                line = shared.ahead.more.wait_timeout(line, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
            }
            line.waiting.pop_front()
        };
        if let Some((file, version, px)) = next
            && quiet(shared)
        {
            fetch(shared, client, address, &file, version.as_deref(), px);
        }
    }
}

/// Waits till no fetch is under way and you're in no call; false once the board stops.
fn quiet(shared: &Shared) -> bool {
    while shared.media.busy() || calls::in_call(shared) {
        if shared.stopped.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(LOOK);
    }
    true
}

fn fetch(shared: &Arc<Shared>, client: &Client, address: &str, file: &str, version: Option<&str>, px: u32) {
    // (read again when a full load let go of it meanwhile: files.rs `reload`)
    let want = Want::File(file.to_string());
    let read = loop {
        let ours = {
            let mut st = shared.state.lock().unwrap();
            if let Some(read) = st.files.get(file).cloned() {
                break read;
            }
            st.asked.insert(want.clone())
        };
        // a screen's read of it is on its way (`want_once`), as a screen waits for ours: one read, not two
        if !ours {
            if shared.stopped.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(LOOK);
            continue;
        }
        let read = crate::files::file_of(shared, client, file);
        shared.state.lock().unwrap().asked.remove(&want);
        // core not answering: in line again the next time its post is read
        if read.is_err() {
            shared.ahead.line.lock().unwrap().asked.retain(|(f, ..)| f != file);
            return;
        }
        shared.changed();
    };
    let Some(f) = read.file else { return };
    let Some(v) = files::version(&f, version) else { return };
    if let Some(picture) = files::picture_of(&v.renditions) {
        media::media_sized(shared, address, picture, px);
    }
    if quiet(shared)
        && let Some(whole) = files::main(v).filter(|r| small(r))
    {
        media::ahead(shared, address, whole);
        quiet(shared);
    }
}

/// Small enough to fetch whole, and not one that plays from its address.
fn small(r: &pb::Rendition) -> bool {
    let plays = |k: &str| r.role == k || r.mime.starts_with(k);
    (1..=MOST_BYTES).contains(&r.size) && !plays("video") && !plays("audio")
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use next_board::Board;
    use serde_json::json;

    use super::*;
    use crate::LiveBoard;

    /// A post `age` seconds old with `file` attached.
    fn post(file: &str, age: i64) -> Post {
        let mut p: Post = serde_json::from_value(json!({"id": "post_1", "blocks": [{"files": {"files": [{"file": {"id": file}}]}}]})).unwrap();
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64;
        p.created_at = buffa_types::google::protobuf::Timestamp { seconds: now - age, ..Default::default() }.into();
        p
    }

    fn whole(id: &str, role: &str) -> serde_json::Value {
        json!({"role": role, "size": 12, "url": format!("/media/{id}"), "sha256": "ab".repeat(32), "name": "a.pdf"})
    }

    /// A board on a core whose files are documents, `file_3` a video, keeping what it fetches under `name`'s folder.
    fn board(name: &str) -> (LiveBoard, next_device::stand_in::Seen, std::path::PathBuf) {
        let (url, seen) = next_device::stand_in::core(|_, path, _| {
            if path == "/v1/me" {
                return (200, json!({"me": {"id": "mem_1", "workspaces": [{"id": "ws_1"}]}}));
            }
            let Some(id) = path.split_once("/files/").map(|(_, id)| id).filter(|id| !id.contains('/')) else {
                return (200, json!({}));
            };
            let role = if id == "file_3" { "video" } else { "document" };
            let whole = whole(id, role);
            (200, json!({"file": {"id": id, "versions": [{"id": "ver_1", "number": 1, "renditions": [whole]}]}}))
        });
        let dir = std::env::temp_dir().join(format!("next-live-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let b = LiveBoard::open(&url, "tok").with_media_dir(dir.join("offline"));
        b.shared.media.copies.set_dir(dir.join("images"));
        (b, seen, dir)
    }

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(LOOK);
        }
    }

    #[test]
    fn nothing_is_fetched_ahead_during_a_call_and_it_goes_on_after() {
        let (b, seen, dir) = board("ahead-call");
        until("the first load", || b.loaded());
        let call = |state: &str| serde_json::from_value(json!({"id": "call_1", "channel": {"id": "ch_9"}, "state": state,
            "members": [{"member": {"id": "mem_1"}}]})).unwrap();
        calls::heard(&b.shared, Some(call("STATE_LIVE")));
        posts(&b.shared, [&post("file_1", 60)]);
        std::thread::sleep(LOOK * 10);
        assert!(!seen.lock().unwrap().iter().any(|(_, p, _)| p.contains("file_1")), "you're in a call");
        calls::heard(&b.shared, Some(call("STATE_ENDED")));
        until("the file, once the call ends", || b.shared.media.copies.counted().0 == 1);
        let reads = seen.lock().unwrap().iter().filter(|(_, p, _)| p.ends_with("/files/file_1")).count();
        assert_eq!(reads, 1, "read once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_posts_file_is_here_before_its_asked_for_and_an_old_ones_or_a_videos_isnt() {
        let (b, seen, dir) = board("ahead");
        // the newest first: file_1 is fetched last, so once it's here the others have had their turn
        posts(&b.shared, [&post("file_1", 60), &post("file_2", NEW + 60), &post("file_3", 60)]);
        until("the new post's file", || b.shared.media.copies.counted().0 > 0);
        let whole: pb::Rendition = serde_json::from_value(whole("file_1", "document")).unwrap();
        assert!(b.media(&whole).is_some_and(|p| p.starts_with(dir.join("images"))), "here at the first ask, in the capped cache");
        let asked: Vec<String> = seen.lock().unwrap().iter().filter(|(_, p, _)| p.starts_with("/media/")).map(|(_, p, _)| p.clone()).collect();
        assert_eq!(asked, ["/media/file_1"], "once, and neither the old post's nor the video");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
