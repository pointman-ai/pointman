//! VEL-87: signed out, as VoiceOver or an agent finds it. A stand-in core that takes only one token turns the
//! board's away (401 on calls, the stream's handshake refused as core refuses it) and the Keychain has no other: the
//! bar says "Signed out: sign in again" in the tree, its Sign In a button that presses and opens the pairing sheet.
//! The pairing keeps a token: the board takes it, the bar goes, and the stream's events reach the thread, with no
//! relaunch.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::TestAppContext;
use next_board::Board;
use next_ui::accesskit::{Action, ActionRequest, NodeId, Role, TreeId};
use pointman_next::root::signed_out::{A_SIGNED_OUT, A_SIGNED_OUT_SIGN_IN, SIGNED_IN_AGAIN, WORDS};
use serde_json::json;

use crate::harness;

/// A stand-in core that takes only `Bearer <takes>`: calls answered for a board of one channel and one thread (401
/// for another token), and `/v1/stream` as the app stream (a welcome, then each frame `post` sends), its handshake
/// refused with 403 for another token.
struct Core {
    url: String,
    streams: Arc<Mutex<Vec<Sender<String>>>>,
}

impl Core {
    fn start(takes: &'static str) -> Core {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let streams: Arc<Mutex<Vec<Sender<String>>>> = Arc::default();
        let s = streams.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { continue };
                let s = s.clone();
                std::thread::spawn(move || serve(conn, takes, s));
            }
        });
        Core { url, streams }
    }

    /// One frame to every stream connected.
    fn post(&self, frame: String) {
        for tx in self.streams.lock().unwrap().iter() {
            let _ = tx.send(frame.clone());
        }
    }
}

fn serve(mut conn: TcpStream, takes: &str, streams: Arc<Mutex<Vec<Sender<String>>>>) {
    // the request's head, left in the socket for whichever reads it
    let mut peek = [0u8; 4096];
    let mut head = String::new();
    for _ in 0..200 {
        let n = conn.peek(&mut peek).unwrap_or(0);
        head = String::from_utf8_lossy(&peek[..n]).to_string();
        if n == 0 || head.contains("\r\n\r\n") || n == peek.len() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let lower = head.to_lowercase();
    let token = lower.lines().find_map(|l| l.strip_prefix("authorization: bearer ")).unwrap_or("").trim().to_string();
    let path = head.split(' ').nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
    let taken = token == takes;
    if lower.contains("upgrade: websocket") {
        if !taken {
            // core closes before accepting a token it doesn't know: the handshake's answer is 403
            let _ = conn.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let Ok(mut ws) = tungstenite::accept(conn) else { return };
        let _hello = ws.read();
        let welcome = json!({"appWelcome": {"protocol": 2, "core": "stand-in", "app": "Pointman Next", "cursor": {"id": "evt_0"}, "ping": "20s"}});
        if ws.send(tungstenite::Message::text(welcome.to_string())).is_err() {
            return;
        }
        let (tx, rx) = channel();
        streams.lock().unwrap().push(tx);
        let _ = ws.get_ref().set_read_timeout(Some(Duration::from_millis(50)));
        loop {
            match ws.read() {
                Ok(_) => {}
                Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => return,
            }
            while let Ok(f) = rx.try_recv() {
                if ws.send(tungstenite::Message::text(f)).is_err() {
                    return;
                }
            }
        }
    }
    // a call: its whole request read, then answered
    let mut buf = vec![];
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match conn.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let (status, body) = match (taken, path.as_str()) {
        (false, _) => (401, json!({"error": {"code": "unauthenticated", "message": "unknown token"}})),
        (true, "/v1/me") => (200, json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_1"}]}})),
        (true, "/v1/workspaces/ws_1/channels") => (200, json!({"channels": [{"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity"}]})),
        (true, "/v1/workspaces/ws_1/threads") => (200, json!({"threads": [{"id": "thr_8", "title": "Planning", "channel": {"id": "ch_2"}}]})),
        (true, "/v1/workspaces/ws_1/posts") => (
            200,
            json!({"posts": [{"id": "post_1", "thread": {"id": "thr_8"}, "author": {"id": "mem_1"}, "blocks": [{"text": {"markdown": "before"}}]}]}),
        ),
        (true, _) => (200, json!({})),
    };
    let body = body.to_string();
    let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
}

/// Waits, in real time, for what the board's own threads do.
fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// g_signed_out_bar: the bar in the tree while signed out, Sign In pressed from the tree, then signed in again with no
/// relaunch and the stream's events reaching the thread.
#[gpui::test]
fn g_signed_out_bar(cx: &mut TestAppContext) {
    let core = Core::start("new");
    let keychain: Arc<Mutex<Option<String>>> = Arc::default();
    let k = keychain.clone();
    let client = pointman_client::Client::new(&core.url, "old").with_refresh(Arc::new(move || k.lock().unwrap().clone()));
    let live = Rc::new(RefCell::new(next_live::LiveBoard::with_client(client).with_address(&core.url)));
    let board: next_board::SharedBoard = live.clone();
    let mut s = harness::open(cx);
    let url = core.url.clone();
    s.update(|r, cx| {
        r.board = board.clone();
        r.settings.board_url = Some(url);
        cx.notify();
    });

    // core turned the token away and the Keychain had no other: the bar, in the tree, with Sign In to press
    until("signed out", || live.borrow().signed_out());
    s.update(|r, cx| {
        r.sync_board(cx);
        cx.notify();
    });
    let nodes = s.nodes();
    let node = |id: u64| nodes.iter().find(|(i, _)| *i == id).map(|(_, n)| n.clone());
    let bar = node(A_SIGNED_OUT).expect("the Signed out bar in the tree");
    assert_eq!((bar.role(), bar.label()), (Role::Status, Some(WORDS)));
    assert_eq!(bar.children(), [NodeId(A_SIGNED_OUT_SIGN_IN)]);
    let sign_in = node(A_SIGNED_OUT_SIGN_IN).expect("its Sign In");
    assert_eq!((sign_in.role(), sign_in.label(), sign_in.author_id()), (Role::Button, Some("Sign In"), Some("signed-out-sign-in")));
    assert!(sign_in.supports_action(Action::Click), "pressable from outside the window");
    assert!(sign_in.bounds().is_some(), "where it's drawn");

    // Sign In from the tree: the pairing sheet for this board
    let press = ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: NodeId(A_SIGNED_OUT_SIGN_IN), data: None };
    s.cx.update(|window, cx| next_ui::a11y::perform(cx, window, press));
    s.draw();
    s.draw();
    let host = core.url.trim_start_matches("http://").split(':').next().unwrap().to_string();
    assert_eq!(s.read(|r| r.sheet_title()), format!("Sign in to {host}"));

    // the pairing kept a token (as the sheet's redeem does): the board takes it, the bar goes, no relaunch
    *keychain.lock().unwrap() = Some("new".into());
    s.update(|r, cx| r.signed_in(Ok(()), cx));
    assert_eq!(s.read(|r| r.status.clone()), SIGNED_IN_AGAIN);
    assert!(!live.borrow().signed_out());
    until("the thread's posts, read with the new token", || live.borrow().posts("thr_8").iter().any(|p| p.id == "post_1"));
    until("the stream connected with it", || live.borrow().connection().live);
    s.update(|r, cx| {
        r.sync_board(cx);
        cx.notify();
    });
    assert!(!s.nodes().iter().any(|(id, _)| *id == A_SIGNED_OUT), "the bar has gone");

    // and the events flow: core's new post reaches the thread
    core.post(
        json!({"event": {"event": {"id": "evt_1", "workspace": {"id": "ws_1"}, "channel": {"id": "ch_2"}, "thread": {"id": "thr_8"},
              "postCreated": {"post": {"id": "post_9", "thread": {"id": "thr_8"}, "author": {"id": "mem_1"},
                                       "blocks": [{"text": {"markdown": "after signing in"}}]}}}}})
        .to_string(),
    );
    until("core's new post in the thread", || live.borrow().posts("thr_8").iter().any(|p| p.id == "post_9"));
}
