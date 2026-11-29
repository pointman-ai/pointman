//! VEL-44: a client held to read-only sends nothing but named reads. A stand-in core on this machine records every
//! request that reaches it: a send, an edit, a delete and a take of the inbox never do; a read does.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use pointman_client::{Client, Error, Writes};
use serde_json::{Value, json};

/// A stand-in core: answers `{}` to anything, and keeps each request's first line.
fn stand_in() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let mut r = BufReader::new(conn.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut len = 0;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            kept.lock().unwrap().push(first.trim().to_string());
            let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        }
    });
    (url, seen)
}

fn call(c: &Client, method: &str, req: Value) -> Result<Value, Error> {
    futures::executor::block_on(c.call::<Value, Value>(method, &req))
}

#[test]
fn read_only_sends_reads_and_nothing_else() {
    let (url, seen) = stand_in();
    let c = Client::new(&url, "tok").with_writes(Writes::None);
    let ws = json!({"id": "ws_1"});
    let writes = [
        ("CreatePost", json!({"workspace": ws, "channel": {"id": "ch_1"}, "blocks": [{"text": {"markdown": "hi"}}]})),
        ("UpdatePost", json!({"workspace": ws, "post": {"id": "post_1"}, "blocks": [{"text": {"markdown": "edit"}}]})),
        ("DeletePost", json!({"workspace": ws, "post": {"id": "post_1"}})),
        ("TakeInbox", json!({"workspace": ws})),
        ("UpdateChannelReadState", json!({"workspace": ws, "channel": {"id": "ch_1"}})),
        ("UpdateThreadReadState", json!({"workspace": ws, "post": {"id": "post_1"}})),
    ];
    for (m, req) in writes {
        let e = call(&c, m, req).expect_err(m);
        assert!(matches!(e, Error::Withheld(_)), "{m}: {e:?}");
    }
    assert!(seen.lock().unwrap().is_empty(), "nothing reached core: {:?}", seen.lock().unwrap());
    call(&c, "ListPosts", json!({"workspace": ws, "channel": {"id": "ch_1"}})).expect("a read goes");
    let got = seen.lock().unwrap().clone();
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].starts_with("GET /v1/") && got[0].contains("ch_1"), "{got:?}");
    // nothing loosens it
    let c = c.with_writes(Writes::All);
    assert_eq!(c.writes(), Writes::None);
    assert!(matches!(call(&c, "DeletePost", json!({"workspace": ws, "post": {"id": "post_1"}})), Err(Error::Withheld(_))));
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[test]
fn a_thread_client_writes_there_and_nowhere_else() {
    let (url, seen) = stand_in();
    let c = Client::new(&url, "tok").with_writes(Writes::Thread("ch_9".into()));
    let ws = json!({"id": "ws_1"});
    let other = call(&c, "CreatePost", json!({"workspace": ws, "channel": {"id": "ch_1"}, "blocks": [{"text": {"markdown": "hi"}}]}));
    assert!(matches!(other, Err(Error::Withheld(_))));
    assert!(seen.lock().unwrap().is_empty());
    call(&c, "CreatePost", json!({"workspace": ws, "channel": {"id": "ch_9"}, "blocks": [{"text": {"markdown": "hi"}}]})).expect("its thread");
    let got = seen.lock().unwrap().clone();
    assert!(got.len() == 1 && got[0].starts_with("POST /v1/"), "only the send in its thread reached core: {got:?}");
}

#[test]
fn frames_go_up_only_from_a_client_that_writes_everything() {
    let (url, _) = stand_in();
    let c = Client::new(&url, "tok").with_writes(Writes::None);
    let (_events, up) = c.stream(None);
    assert!(!up.send(&json!({"term": {"id": "t1", "data": "bHM="}})), "a terminal's keys are withheld");
}
