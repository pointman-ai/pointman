//! James's own board as the app (VEL-44): Next opens the settings file's `[board] url`, signed in as James with a
//! pairing link from his current app (sign_in.rs; Next's own Keychain item, never the SwiftUI app's), and writes
//! nothing unless `[board] writes` names a thread, and then only in that thread. Two locks hold it: the board refuses
//! a write before it's asked for (writes.rs and the rest say why on the status line), and the client refuses any call
//! that isn't a named read, on its own (pointman-client's guard), so a write the board forgot never leaves the Mac.

use std::cell::RefCell;
use std::rc::Rc;

pub use pointman_client::{Writes, lock_process};

use crate::{Launch, LiveBoard};

/// Next's own Keychain item for its app token on the board (account: the board's host). Never the SwiftUI app's.
pub const TOKEN_SERVICE: &str = "ai.aurelio.pointman.next.board";

/// What `[board] writes` allows: `"all"` every write, a thread's id that thread alone, and nothing when it's empty or
/// missing (read-only).
pub fn writes(setting: Option<&str>) -> Writes {
    match setting.map(str::trim) {
        Some("all") => Writes::All,
        Some(t) if !t.is_empty() => Writes::Thread(t.to_string()),
        _ => Writes::None,
    }
}

/// The status line's words for the board under `writes`: "Read-only: delta.pointman.network".
pub fn status(url: &str, writes: &Writes) -> String {
    let host = crate::test_board::host(url).unwrap_or_else(|| url.trim().to_string());
    match writes {
        Writes::None => format!("Read-only: {host}"),
        Writes::Thread(t) => format!("Writes only in {t}: {host}"),
        Writes::All => host,
    }
}

/// The board at `url`, signed in with `token`, under `writes`: the board alone. This Mac's device key goes to core
/// for the sign-in only from `sign_in::launch`, and only with every write allowed (VEL-140); read-only or writing to
/// one thread, none is sent (terminals need it, and they're writes).
pub fn open(url: &str, token: &str, writes: &Writes) -> Launch {
    open_with_refresh(url, token, writes, None)
}

/// [`open`], its token got again from `refresh` (the Keychain's item) when core refuses it (VEL-87).
pub fn open_with_refresh(url: &str, token: &str, writes: &Writes, refresh: Option<pointman_client::Refresh>) -> Launch {
    launch(live(url, token, writes, refresh, None), url, writes)
}

/// The board [`open_with_refresh`] opens, before the app has it (`sign_in::launch` sends this Mac's key with it first).
/// `pin`: a board on your Wi-Fi, its client trusting that key alone (sign_in.rs).
pub(crate) fn live(url: &str, token: &str, writes: &Writes, refresh: Option<pointman_client::Refresh>, pin: Option<&str>) -> LiveBoard {
    let mut board = match pin {
        Some(pin) => with_client(pointman_client::Client::pinned(url.trim(), token, pin), url, writes),
        None => open_board(url, token, writes),
    };
    if let Some(r) = refresh {
        board = board.with_refresh(r);
    }
    board
}

/// `board` as the app has it, with its status line.
pub(crate) fn launch(board: LiveBoard, url: &str, writes: &Writes) -> Launch {
    Launch { board: Rc::new(RefCell::new(board)), status: Some(status(url, writes)), test_board: None, sign_in: None, add: false }
}

/// The board itself: its client held to `writes` before it makes a single call, and the board to the same.
pub fn open_board(url: &str, token: &str, writes: &Writes) -> LiveBoard {
    with_client(pointman_client::Client::new(url.trim(), token), url, writes)
}

fn with_client(client: pointman_client::Client, url: &str, writes: &Writes) -> LiveBoard {
    LiveBoard::kept_in(client.with_writes(writes.clone()), crate::disk::folder_for(url)).with_address(url).with_writes(writes.clone())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use next_board::{Board, Outgoing};
    use serde_json::{Value, json};

    use super::*;

    fn until(what: &str, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok() {
            assert!(Instant::now() < end, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// A stand-in core with one channel and two threads (ch_9 and ch_8), that takes any write; every request it
    /// gets is kept.
    fn core() -> (String, next_device::stand_in::Seen) {
        next_device::stand_in::core(|method, path, req| {
            let (route, _) = path.split_once('?').unwrap_or((path, ""));
            match (method, route) {
                ("GET", "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                ("GET", "/v1/workspaces/ws_1/channels") => (
                    200,
                    json!({"channels": [{"id": "ch_9", "kind": "KIND_CHANNEL", "name": "Scratch", "unread": 2},
                                       {"id": "ch_8", "kind": "KIND_CHANNEL", "name": "Planning", "unread": 1}]}),
                ),
                ("GET", "/v1/workspaces/ws_1/posts") => (
                    200,
                    json!({"posts": [{"id": "post_1", "channel": {"id": "ch_9"}, "author": {"id": "mem_5", "name": "velocity"},
                                      "blocks": [{"text": {"markdown": "first"}}]}]}),
                ),
                ("POST", "/v1/workspaces/ws_1/posts") => (
                    201,
                    json!({"post": {"id": "post_3", "channel": req["channel"], "author": {"id": "mem_1", "name": "james"}, "blocks": req["blocks"]}}),
                ),
                _ => (200, json!({})),
            }
        })
    }

    fn heard(seen: &next_device::stand_in::Seen) -> Vec<(String, String, Value)> {
        seen.lock().unwrap().iter().filter(|(m, _, _)| m != "GET").cloned().collect()
    }

    fn loaded(writes_: &Writes) -> (LiveBoard, next_device::stand_in::Seen) {
        let (url, seen) = core();
        let b = open_board(&url, "tok", writes_);
        until("the first load", || b.loaded());
        until("your channels", || b.channels().len() == 2);
        b.posts("ch_9");
        until("the thread's posts", || b.posts("ch_9").len() == 1);
        (b, seen)
    }

    /// VEL-44's lock: read-only on by default. A send, an edit (a task's move, a setting) and a delete are each refused
    /// by the board before anything changes, saying so on the status line, and none reaches core; marking a thread read
    /// zeroes it here and tells core nothing. Reads still load.
    #[test]
    fn read_only_refuses_a_send_an_edit_and_a_delete_and_core_hears_none() {
        let (mut b, seen) = loaded(&writes(None));
        assert_eq!(b.writes(), &Writes::None);
        let before = b.posts("ch_9");
        let sent = b.send("ch_9", Outgoing { text: "hi".into(), ..Default::default() });
        assert_eq!(sent.unwrap_err().0, "Not sent: Next is read-only (your post)");
        assert!(b.reply("ch_9", "hi").is_none());
        assert_eq!(b.posts("ch_9"), before, "nothing shown as sent");
        assert!(b.move_task("VEL-44", "Done").is_none(), "an edit");
        assert!(b.set_config(vec![("app.theme".into(), json!("night"))]).unwrap_err().contains("read-only"), "an edit");
        assert!(b.delete_file("file_7").unwrap_err().contains("read-only"), "a delete");
        assert!(b.share_file("file_7", None, "ch_9", "look").is_err());
        assert!(b.create_channel_with("New", None, &Outgoing { text: "words".into(), ..Default::default() }, &[]).is_err());
        assert!(b.run_command("spawn", "x claude", Some("ch_9")).is_err());
        b.read("ch_9");
        assert_eq!(b.channel("ch_9").unwrap().unread, 0, "read here");
        let said = b.take_refused();
        assert_eq!(said.len(), 8, "{said:?}");
        assert!(said.iter().all(|l| l.starts_with("Not sent: Next is read-only (")), "{said:?}");
        std::thread::sleep(Duration::from_millis(300));
        assert!(heard(&seen).is_empty(), "core heard no write: {:?}", heard(&seen));
        b.refresh();
        until("a read after", || seen.lock().unwrap().len() > 4);
        assert!(heard(&seen).is_empty());
    }

    /// Each lock holds without the other: the board's alone, and the client's alone, each keeps every write (and a read
    /// mark) from core.
    #[test]
    fn each_lock_alone_keeps_every_write_from_core() {
        for which in ["board", "client"] {
            let (url, seen) = core();
            let mut b = match which {
                "board" => LiveBoard::with_client(pointman_client::Client::new(&url, "tok")).with_board_lock_only(Writes::None),
                _ => LiveBoard::with_client(pointman_client::Client::new(&url, "tok").with_writes(Writes::None)),
            };
            until("the first load", || b.loaded());
            until("your channels", || b.channels().len() == 2);
            let _ = b.send("ch_9", Outgoing { text: "hi".into(), ..Default::default() });
            let _ = b.move_task("VEL-44", "Done");
            let _ = b.set_config(vec![("app.theme".into(), json!("night"))]);
            let _ = b.delete_file("file_7");
            let _ = b.pin_post("post_1", false);
            b.read("ch_9");
            std::thread::sleep(Duration::from_millis(500));
            assert!(heard(&seen).is_empty(), "{which}'s lock alone: core heard {:?}", heard(&seen));
        }
    }

    /// With [board] writes naming a thread: a send there reaches core and shows; a send anywhere else, and every write
    /// that isn't in a thread, is refused; a read mark goes only for that thread.
    #[test]
    fn a_writes_thread_lets_through_its_own_sends_and_nothing_else() {
        let (mut b, seen) = loaded(&writes(Some("ch_9")));
        assert!(b.send("ch_8", Outgoing { text: "hi".into(), ..Default::default() }).is_err(), "another thread");
        assert!(b.delete_file("file_7").is_err(), "not in a thread");
        assert!(b.move_task("VEL-44", "Done").is_none());
        let said = b.take_refused();
        assert!(said.iter().all(|l| l.starts_with("Not sent: Next writes only in ch_9 (")) && said.len() == 3, "{said:?}");
        b.read("ch_8");
        let post = b.send("ch_9", Outgoing { text: "hello".into(), ..Default::default() }).expect("its own thread");
        assert_eq!(post.id, "post_3");
        b.read("ch_9");
        until("the read mark", || heard(&seen).len() == 2);
        std::thread::sleep(Duration::from_millis(200));
        let w = heard(&seen);
        assert_eq!(w.len(), 2, "{w:?}");
        assert_eq!((w[0].0.as_str(), w[0].1.as_str(), &w[0].2["channel"]["id"]), ("POST", "/v1/workspaces/ws_1/posts", &json!("ch_9")));
        assert!(w[1].1.contains("ch_9"), "the read mark is ch_9's: {w:?}");
    }

    /// The three modes side by side, the same writes tried in each: read-only lets none reach core, a writes thread only
    /// its own thread's send and read mark, and "all" every one.
    #[test]
    fn read_only_one_thread_and_all_let_through_exactly_their_writes() {
        let tried = |w: &Writes| {
            let (mut b, seen) = loaded(w);
            let here = b.send("ch_9", Outgoing { text: "hello".into(), ..Default::default() }).is_ok();
            let there = b.send("ch_8", Outgoing { text: "hi".into(), ..Default::default() }).is_ok();
            b.read("ch_8");
            b.read("ch_9");
            std::thread::sleep(Duration::from_millis(400));
            let mut heard: Vec<String> = heard(&seen)
                .iter()
                .map(|(m, p, r)| format!("{m} {}", r["channel"]["id"].as_str().map_or_else(|| p.clone(), |t| format!("post in {t}"))))
                .collect();
            heard.sort();
            (here, there, heard)
        };
        let (here, there, heard) = tried(&writes(None));
        assert_eq!((here, there, heard.len()), (false, false, 0), "read-only: {heard:?}");
        let (here, there, heard) = tried(&writes(Some("ch_9")));
        assert_eq!((here, there), (true, false), "one thread");
        assert!(heard.len() == 2 && heard.iter().any(|h| h == "POST post in ch_9") && heard.iter().all(|h| !h.contains("ch_8")), "{heard:?}");
        let (here, there, heard) = tried(&writes(Some("all")));
        assert_eq!((here, there), (true, true), "all");
        assert!(heard.iter().any(|h| h == "POST post in ch_8") && heard.iter().any(|h| h.contains("ch_8") && !h.starts_with("POST post")), "every write, ch_8's read mark too: {heard:?}");
    }

    #[test]
    fn writes_are_off_unless_a_thread_is_named() {
        assert_eq!(writes(None), Writes::None);
        assert_eq!(writes(Some("  ")), Writes::None);
        assert_eq!(writes(Some(" ch_42 ")), Writes::Thread("ch_42".into()));
        assert_eq!(writes(Some(" all ")), Writes::All, "every write");
        assert_eq!(status("https://delta.pointman.network", &Writes::None), "Read-only: delta.pointman.network");
        assert_eq!(status("https://delta.pointman.network/", &Writes::Thread("ch_42".into())), "Writes only in ch_42: delta.pointman.network");
    }
}
