//! VEL-87: a board that keeps going. Core refusing the token: the Keychain's new one taken, or Signed out until the
//! person signs in again, with no relaunch; the events going on after a refusal; a panic with a lock held taking
//! nothing down after it.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use next_board::Board;
use pointman_client::{Client, Error, Heard};
use serde_json::json;

use crate::LiveBoard;

fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// A stand-in core with one channel and one thread that takes only `Bearer new` (401 else, as core's "unknown
/// token"). Each request's token and path are kept: "new /v1/me".
fn core() -> (String, Arc<StdMutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(StdMutex::new(vec![]));
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let mut buf = vec![];
            let mut chunk = [0u8; 4096];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = conn.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&buf).to_string();
            let path = head.split(' ').nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
            let token = head
                .lines()
                .find_map(|l| l.to_lowercase().strip_prefix("authorization: bearer ").map(|t| t.trim().to_string()))
                .unwrap_or_default();
            log.lock().unwrap().push(format!("{token} {path}"));
            let (status, body) = match (token == "new", path.as_str()) {
                (false, _) => (401, json!({"error": {"code": "unauthenticated", "message": "unknown token"}})),
                (true, "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                (true, "/v1/workspaces/ws_1/channels") => {
                    (200, json!({"channels": [{"id": "ch_8", "kind": "KIND_CHANNEL", "name": "Planning"}]}))
                }
                (true, _) => (200, json!({})),
            };
            let body = body.to_string();
            let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, seen)
}

fn has_planning(b: &LiveBoard) -> bool {
    b.channels().iter().any(|t| t.id == "ch_8")
}

#[test]
fn a_refused_token_is_swapped_for_the_keychain_s_new_one_and_the_board_loads() {
    let (url, seen) = core();
    let b = LiveBoard::with_client(Client::new(&url, "old")).with_refresh(Arc::new(|| Some("new".into())));
    wait_for("the threads, with the new token", || has_planning(&b));
    assert!(!b.signed_out());
    assert!(seen.lock().unwrap().iter().any(|t| t.starts_with("old ")), "it was turned away first");
}

#[test]
fn a_refusal_before_the_refresh_is_set_still_takes_the_keychain_s_new_one() {
    // VEL-123: the board's stream (and calls' start) go out from with_client, before the app sets its refresh; one
    // turned away first used to leave it Signed out with the Keychain's new token never read
    let (url, seen) = core();
    let b = LiveBoard::with_client(Client::new(&url, "old"));
    wait_for("a refusal before the refresh is set", || b.signed_out());
    let b = b.with_refresh(Arc::new(|| Some("new".into())));
    wait_for("the threads, with the new token", || has_planning(&b));
    assert!(!b.signed_out());
    assert!(seen.lock().unwrap().iter().any(|t| t.starts_with("new ")));
}

#[test]
fn with_no_new_token_it_is_signed_out_and_signing_in_again_carries_on_without_a_relaunch() {
    let (url, _seen) = core();
    let keychain = Arc::new(StdMutex::new(None::<String>));
    let k = keychain.clone();
    let mut b = LiveBoard::with_client(Client::new(&url, "old")).with_refresh(Arc::new(move || k.lock().unwrap().clone()));
    wait_for("Signed out", || b.signed_out());
    assert!(!has_planning(&b));
    assert!(b.error().is_some(), "the refusal said");
    assert!(!b.sign_in_again(), "nothing new in the Keychain yet");
    // the person pairs again: the sign-in sheet keeps a new token, and the board takes it
    *keychain.lock().unwrap() = Some("new".into());
    assert!(b.sign_in_again());
    assert!(!b.signed_out());
    wait_for("everything loaded again", || has_planning(&b));
}

#[test]
fn the_events_go_on_after_core_refuses_the_stream() {
    // a stream that's refused, then signed in again: before VEL-87 the events stopped at the refusal
    let b = LiveBoard::with_client(Client::new("http://127.0.0.1:9", "tok"));
    let (items, events) = futures::channel::mpsc::unbounded::<Result<Heard, Error>>();
    let taken = Arc::new(AtomicUsize::new(0));
    let t = taken.clone();
    let events = events.inspect(move |_| {
        t.fetch_add(1, Ordering::SeqCst);
    });
    let shared = b.shared.clone();
    let following = std::thread::spawn(move || crate::follow_events(shared, events));
    items.unbounded_send(Err(Error::Refused("core refused the stream: HTTP 403".into()))).unwrap();
    // (the error line isn't checked here: this board's own loads, at no core, say theirs too)
    wait_for("signed out: nothing goes up it", || b.shared.stream_gone.load(Ordering::Relaxed));
    // signed in again: core is heard, and the events go on
    items.unbounded_send(Ok(Heard::Event(Default::default()))).unwrap();
    items.unbounded_send(Ok(Heard::Event(Default::default()))).unwrap();
    wait_for("every item after the refusal taken too", || taken.load(Ordering::SeqCst) == 3);
    wait_for("back once core is heard again: panes' input goes up it", || !b.shared.stream_gone.load(Ordering::Relaxed));
    assert!(!following.is_finished(), "still following");
    drop(items);
    following.join().unwrap();
}

#[test]
fn a_loader_that_panics_comes_back_after_its_wait_and_serves_the_next_read() {
    let (url, seen) = core();
    let b = LiveBoard::with_client(Client::new(&url, "new"));
    wait_for("the first load", || has_planning(&b));
    // reads, not the stream's tries to connect (this core has no stream)
    let reads = || seen.lock().unwrap().iter().filter(|r| !r.ends_with("/v1/stream")).count();
    b.shared.panic_once.store(true, Ordering::SeqCst);
    b.shared.want(crate::Want::Lists);
    wait_for("the loader's panic", || !b.shared.panic_once.load(Ordering::SeqCst));
    let panicked = Instant::now();
    let before = reads();
    b.shared.want(crate::Want::Lists);
    wait_for("the next read, served by the loader come back", || reads() > before);
    assert!(panicked.elapsed() >= Duration::from_millis(900), "after its first wait (1 s): {:?}", panicked.elapsed());
    assert!(has_planning(&b), "and what it had is still there");
}

#[test]
fn a_panic_with_the_board_s_locks_held_takes_nothing_down_after_it() {
    let mut b = LiveBoard::with_client(Client::new("http://127.0.0.1:9", "tok"));
    let shared = b.shared.clone();
    let _ = std::thread::Builder::new()
        .name("live-loader".into())
        .spawn(move || {
            let _st = shared.state.lock().unwrap();
            let _w = shared.writer.lock().unwrap();
            panic!("a loader's panic, the board's locks held");
        })
        .unwrap()
        .join();
    assert!(b.shared.state.is_poisoned());
    // reads and writes after it work as before
    assert!(!b.loaded());
    let _ = b.channels();
    let _ = b.reply("ch_1", "hi");
    drop(b);
}

use futures::StreamExt as _;

#[test]
fn back_after_a_break_or_a_sign_in_is_live_at_once_with_no_event_from_core() {
    let b = LiveBoard::with_client(Client::new("http://127.0.0.1:9", "tok"));
    let (items, events) = futures::channel::mpsc::unbounded::<Result<Heard, Error>>();
    let shared = b.shared.clone();
    let following = std::thread::spawn(move || crate::follow_events(shared, events));
    let down = |b: &LiveBoard| b.shared.stream_down.load(Ordering::Relaxed);
    let gone = |b: &LiveBoard| b.shared.stream_gone.load(Ordering::Relaxed);
    // an ordinary drop, then core welcomes it again and says nothing new
    items.unbounded_send(Err(Error::Stream("core closed the connection".into()))).unwrap();
    wait_for("the break said", || down(&b));
    items.unbounded_send(Ok(Heard::Back)).unwrap();
    wait_for("live again, with no event", || !down(&b));
    // signed out, then signed in again on a silent core: pane input goes up it at once
    items.unbounded_send(Err(Error::Refused("core refused the stream: HTTP 403".into()))).unwrap();
    wait_for("signed out: nothing goes up it", || down(&b) && gone(&b));
    items.unbounded_send(Ok(Heard::Back)).unwrap();
    wait_for("back: input taken at once", || !down(&b) && !gone(&b));
    drop(items);
    following.join().unwrap();
}

/// VEL-170: a first load that fails before core says who you are (core answering 500, as during the night of 17 Nov,
/// MB-933) is asked for again until it gets through: the board learns your handle and member id with no relaunch
/// and no event. Before, a failed load was logged and never asked again, and every decision stayed someone else's.
#[test]
fn a_first_load_that_fails_before_core_says_who_you_are_is_asked_again_until_it_does() {
    const REFUSED: usize = 5;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let me_asks = asked.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let mut buf = vec![];
            let mut chunk = [0u8; 4096];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = conn.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&buf).to_string();
            let path = head.split(' ').nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
            // the event stream connects and hears nothing, as a real core's does between events: no gap, so nothing
            // there asks for a full load again (the stream's own reload is VEL-87's, not this test's)
            if path == "/v1/stream" {
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(60));
                    drop(conn);
                });
                continue;
            }
            let (status, body) = match path.as_str() {
                // the first five: core's 500, as its full disk gave it (the client tries a read 3 times itself: whole
                // loads fail, not one try)
                "/v1/me" if me_asks.fetch_add(1, Ordering::SeqCst) < REFUSED => (500, json!({"error": {"code": "internal", "message": "Internal Server Error"}})),
                "/v1/me" => (200, json!({"me": {"id": "mem_2", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
                _ => (200, json!({})),
            };
            let body = body.to_string();
            let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let b = LiveBoard::with_client(Client::new(&url, "tok"));
    wait_for("who you are, after the refusals", || b.me() == "james");
    assert_eq!(b.me_id(), "mem_2", "your member id with it: a decision names who decides by it");
    assert_eq!(asked.load(Ordering::SeqCst), REFUSED + 1, "asked again after each failed load, until it got through");
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(asked.load(Ordering::SeqCst), REFUSED + 1, "known: not asked again");
}

/// A stand-in core with one group, whose `path` answers 500 while `down`.
fn grouped(path: &'static str, down: Arc<AtomicBool>) -> (String, next_device::stand_in::Seen) {
    next_device::stand_in::core(move |_, asked, _| match asked.split('?').next().unwrap() {
        p if p == path && down.load(Ordering::SeqCst) => (500, json!({"error": {"code": "internal", "message": "core is down"}})),
        "/v1/me" => (200, json!({"me": {"id": "mem_2", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
        "/v1/workspaces/ws_1/groups" => (200, json!({"groups": [{"id": "grp_1", "name": "Work"}]})),
        _ => (200, json!({})),
    })
}

/// The load's own failure, not the stream's (this core has none), which `error` says too.
fn load_failed(b: &LiveBoard) -> bool {
    b.error().is_some_and(|e| e.contains("core is down"))
}

/// MB-1200: a full load that fails after core said who you are is asked for again too, and your groups fill.
#[test]
fn a_load_that_fails_after_core_says_who_you_are_is_asked_again_and_the_groups_fill() {
    let down = Arc::new(AtomicBool::new(true));
    let (url, seen) = grouped("/v1/workspaces/ws_1/channels", down.clone());
    let b = LiveBoard::with_client(Client::new(&url, "tok"));
    wait_for("the load's failure", || load_failed(&b));
    assert_eq!((b.me().as_str(), b.groups().len()), ("james", 0), "who you are is known, your groups aren't");
    down.store(false, Ordering::SeqCst);
    wait_for("your groups", || b.groups().len() == 1);
    wait_for("the load's end", || b.loaded());
    let loads = || seen.lock().unwrap().iter().filter(|(_, p, _)| p == "/v1/me").count();
    let before = loads();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(loads(), before, "through: not asked again");
}

/// MB-1200: this Mac's kept copy says who you are before core does, so a first load with no network yet (James's Mac
/// after a restart, 23 Dec) fails with it known: asked for again all the same.
#[test]
fn a_first_load_that_fails_with_who_you_are_kept_on_this_mac_is_asked_again() {
    let dir = std::env::temp_dir().join(format!("next-kept-me-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let down = Arc::new(AtomicBool::new(false));
    let (url, _seen) = grouped("/v1/me", down.clone());
    let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir.clone()));
    wait_for("the copy", || std::fs::read_to_string(dir.join("index.json")).is_ok_and(|i| i.contains("james")));
    drop(b);
    down.store(true, Ordering::SeqCst);
    let b = LiveBoard::kept_in(Client::new(&url, "tok"), Some(dir));
    assert_eq!(b.me(), "james", "from this Mac");
    wait_for("the load's failure", || load_failed(&b));
    down.store(false, Ordering::SeqCst);
    wait_for("your groups", || b.groups().len() == 1);
}

/// MB-1200: core back after a failed load: asked for then, not at the end of a wait that may be a minute.
#[test]
fn core_back_after_a_failed_load_asks_for_it_at_once() {
    let down = Arc::new(AtomicBool::new(true));
    let (url, _seen) = grouped("/v1/workspaces/ws_1/channels", down.clone());
    let b = LiveBoard::with_client(Client::new(&url, "tok"));
    wait_for("the load's failure", || load_failed(&b));
    // as after many failures: the next wait is longer than this test's
    b.shared.load_tries.store(10, Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1500));
    down.store(false, Ordering::SeqCst);
    let (items, events) = futures::channel::mpsc::unbounded::<Result<Heard, Error>>();
    let shared = b.shared.clone();
    let following = std::thread::spawn(move || crate::follow_events(shared, events));
    items.unbounded_send(Ok(Heard::Back)).unwrap();
    wait_for("your groups", || b.groups().len() == 1);
    drop(items);
    following.join().unwrap();
}
