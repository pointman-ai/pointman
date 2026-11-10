//! VEL-84: a reply's file going up as the Mac app sends it (API.swift's `upload`), to a stand-in core on this machine
//! that records each request's line, whether it carried the token, and its bytes.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use pointman_client::{Client, Error, Writes};
use serde_json::{Value, json};

#[derive(Clone, Debug)]
struct Asked {
    line: String,
    token: bool,
    body: Vec<u8>,
}

type Answer = dyn Fn(&str, &[u8]) -> (u16, Value) + Send + Sync;
type AnswerAs = dyn Fn(&str, &[u8], &str) -> (u16, Value) + Send + Sync;

/// A stand-in core: `answer(line, body)` is the status and JSON for each request.
fn stand_in(answer: Arc<Answer>) -> (String, Arc<Mutex<Vec<Asked>>>) {
    serve(Arc::new(move |line, body, _| answer(line, body)))
}

/// `stand_in`, its answer also given the request's Authorization header ("Bearer …", or "" with none).
fn serve(answer: Arc<AnswerAs>) -> (String, Arc<Mutex<Vec<Asked>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<Asked>>> = Arc::default();
    let kept = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let mut r = BufReader::new(conn.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let (mut len, mut token, mut auth) = (0, false, String::new());
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                let lower = h.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
                token |= lower.starts_with("authorization: bearer tok");
                if lower.starts_with("authorization:") {
                    auth = h.split_once(':').map(|(_, v)| v.trim().to_string()).unwrap_or_default();
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let line = first.trim().to_string();
            let (status, out) = answer(&line, &body, &auth);
            kept.lock().unwrap().push(Asked { line, token, body });
            let out = out.to_string();
            let _ = write!(conn, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len());
        }
    });
    (url, seen)
}

const SHA: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn up(c: &Client, bytes: &[u8], thread: &str) -> (Result<pointman_client::Uploaded, Error>, Vec<u64>) {
    let heard = Mutex::new(vec![]);
    let got = c.upload(&bytes, SHA, "image/png", thread, &|n| heard.lock().unwrap().push(n), &AtomicBool::new(false));
    (got, heard.into_inner().unwrap())
}

fn json_of(a: &Asked) -> Value {
    serde_json::from_slice(&a.body).unwrap_or(Value::Null)
}

#[test]
fn a_small_file_goes_through_core_in_one_put_with_the_token() {
    let (url, seen) = stand_in(Arc::new(|line, body| {
        if line.starts_with("POST") && line.contains("/uploads") {
            (201, json!({"upload": {"id": "upl_1", "via": "VIA_CORE", "received": "0"}}))
        } else if line.starts_with("PUT") {
            (200, json!({"done": true, "received": body.len()}))
        } else {
            (200, json!({}))
        }
    }));
    let c = Client::new(&url, "tok").with_workspace("ws_1");
    let bytes: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
    let (got, heard) = up(&c, &bytes, "thr_9");
    assert_eq!(got.unwrap(), pointman_client::Uploaded { sha256: SHA.into(), size: 5000 });
    let asked = seen.lock().unwrap().clone();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].line.starts_with("POST /v1/workspaces/ws_1/uploads"), "{}", asked[0].line);
    let create = json_of(&asked[0]);
    assert_eq!((create["sha256"].as_str(), create["mime"].as_str()), (Some(SHA), Some("image/png")));
    assert_eq!(create["size"].as_str().map(str::to_string).or(create["size"].as_u64().map(|n| n.to_string())), Some("5000".into()));
    assert_eq!(asked[1].line, "PUT /v1/workspaces/ws_1/uploads/upl_1?offset=0 HTTP/1.1");
    assert!(asked[1].token, "core's PUT carries the token");
    assert_eq!(asked[1].body, bytes, "the bytes, all of them, in one request");
    assert_eq!(heard.last(), Some(&5000));
    assert!(heard.windows(2).all(|w| w[0] <= w[1]), "progress only goes up: {heard:?}");
}

#[test]
fn bytes_core_has_already_arent_sent_again() {
    let (url, seen) = stand_in(Arc::new(|line, _| {
        if line.starts_with("POST") {
            (201, json!({"upload": {"sha256": SHA, "done": true}}))
        } else {
            (500, json!({}))
        }
    }));
    let c = Client::new(&url, "tok").with_workspace("ws_1");
    let (got, heard) = up(&c, b"hello", "thr_9");
    assert!(got.is_ok());
    assert_eq!(seen.lock().unwrap().len(), 1, "CreateUpload alone");
    assert_eq!(heard, [5]);
}

#[test]
fn an_upload_core_has_part_of_goes_on_from_there() {
    let (url, seen) = stand_in(Arc::new(|line, _| {
        if line.starts_with("POST") {
            (201, json!({"upload": {"id": "upl_2", "via": "VIA_CORE", "received": "4"}}))
        } else {
            (200, json!({"done": true, "received": 10}))
        }
    }));
    let c = Client::new(&url, "tok").with_workspace("ws_1");
    let (got, _) = up(&c, b"0123456789", "thr_9");
    assert!(got.is_ok());
    let asked = seen.lock().unwrap().clone();
    assert_eq!(asked[1].line, "PUT /v1/workspaces/ws_1/uploads/upl_2?offset=4 HTTP/1.1");
    assert_eq!(asked[1].body, b"456789");
}

#[test]
fn a_big_file_goes_through_core_in_pieces() {
    let size = 16 * 1024 * 1024 + 10;
    let (url, seen) = stand_in(Arc::new(move |line, body| {
        if line.starts_with("POST") {
            return (201, json!({"upload": {"id": "upl_3", "via": "VIA_CORE"}}));
        }
        let offset: usize = line.split("offset=").nth(1).and_then(|r| r.split(' ').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
        let received = offset + body.len();
        (200, json!({"done": received == size, "received": received}))
    }));
    let c = Client::new(&url, "tok").with_workspace("ws_1");
    let bytes = vec![7u8; size];
    let (got, heard) = up(&c, &bytes, "thr_9");
    assert!(got.is_ok(), "{got:?}");
    let asked = seen.lock().unwrap().clone();
    let puts: Vec<(String, usize)> = asked.iter().filter(|a| a.line.starts_with("PUT")).map(|a| (a.line.clone(), a.body.len())).collect();
    assert_eq!(puts.len(), 5, "4 MiB pieces: {:?}", puts.iter().map(|p| p.1).collect::<Vec<_>>());
    assert!(puts[1].0.contains(&format!("offset={}", 4 * 1024 * 1024)));
    assert_eq!(puts[4].1, 10);
    assert_eq!(heard.last(), Some(&(size as u64)));
}

#[test]
fn to_the_bucket_each_part_goes_to_its_url_without_the_token_then_its_completed() {
    let base = Arc::new(Mutex::new(String::new()));
    let b = base.clone();
    let (url, seen) = stand_in(Arc::new(move |line, _| {
        let at = b.lock().unwrap().clone();
        if line.starts_with("POST") && line.contains(":complete") {
            (200, json!({"upload": {"id": "upl_4", "done": true}}))
        } else if line.starts_with("POST") {
            (201, json!({"upload": {"id": "upl_4", "via": "VIA_BUCKET", "partSize": "4",
                "parts": [{"number": 1, "url": format!("{at}/bucket/1")}, {"number": 2, "url": format!("{at}/bucket/2")},
                          {"number": 3, "url": format!("{at}/bucket/3")}]}}))
        } else {
            (200, json!({}))
        }
    }));
    *base.lock().unwrap() = url.clone();
    let c = Client::new(&url, "tok").with_workspace("ws_1");
    let (got, heard) = up(&c, b"0123456789", "thr_9");
    assert!(got.is_ok(), "{got:?}");
    let asked = seen.lock().unwrap().clone();
    let lines: Vec<&str> = asked.iter().map(|a| a.line.as_str()).collect();
    assert_eq!(lines[1..4], ["PUT /bucket/1 HTTP/1.1", "PUT /bucket/2 HTTP/1.1", "PUT /bucket/3 HTTP/1.1"]);
    assert_eq!([&asked[1].body[..], &asked[2].body[..], &asked[3].body[..]], [&b"0123"[..], b"4567", b"89"]);
    assert!(asked[1..4].iter().all(|a| !a.token), "a signed URL carries its own auth");
    assert!(lines[4].starts_with("POST /v1/workspaces/ws_1/uploads/upl_4:complete"), "{}", lines[4]);
    assert_eq!(heard.last(), Some(&10));
}

#[test]
fn parts_that_never_arrived_are_asked_for_again() {
    let rounds = Arc::new(Mutex::new(0));
    let (r, base) = (rounds.clone(), Arc::new(Mutex::new(String::new())));
    let b = base.clone();
    let (url, seen) = stand_in(Arc::new(move |line, _| {
        let at = b.lock().unwrap().clone();
        if line.starts_with("POST") && line.contains(":complete") {
            let mut n = r.lock().unwrap();
            *n += 1;
            if *n == 1 { (409, json!({"error": {"code": "aborted", "message": "parts missing"}})) } else { (200, json!({})) }
        } else if line.starts_with("POST") {
            (201, json!({"upload": {"id": "upl_5", "via": "VIA_BUCKET", "partSize": "8", "parts": [{"number": 1, "url": format!("{at}/bucket/1")}]}}))
        } else {
            (200, json!({}))
        }
    }));
    *base.lock().unwrap() = url.clone();
    let c = Client::new(&url, "tok").with_workspace("ws_1");
    let (got, _) = up(&c, b"0123", "thr_9");
    assert!(got.is_ok(), "{got:?}");
    let creates = seen.lock().unwrap().iter().filter(|a| a.line.starts_with("POST /v1/workspaces/ws_1/uploads HTTP") || a.line.starts_with("POST /v1/workspaces/ws_1/uploads?")).count();
    assert_eq!(creates, 2, "a second round after the 409");
}

/// Held to one thread: a post's files go up for that thread only; read-only, never.
#[test]
fn a_thread_client_uploads_only_for_a_post_in_its_thread() {
    let (url, seen) = stand_in(Arc::new(|line, _| {
        if line.starts_with("POST") {
            (201, json!({"upload": {"id": "upl_6", "via": "VIA_CORE"}}))
        } else {
            (200, json!({"done": true}))
        }
    }));
    let c = Client::new(&url, "tok").with_workspace("ws_1").with_writes(Writes::Thread("thr_43983".into()));
    let (got, heard) = up(&c, b"abc", "thr_28818");
    assert!(matches!(got, Err(Error::Withheld(_))), "{got:?}");
    assert_eq!(got.unwrap_err().to_string(), "CreateUpload not sent: Next writes only in thr_43983");
    assert!(seen.lock().unwrap().is_empty() && heard.is_empty(), "nothing left the machine");
    let (got, _) = up(&c, b"abc", "thr_43983");
    assert!(got.is_ok(), "{got:?}");
    assert_eq!(seen.lock().unwrap().len(), 2);
    let ro = Client::new(&url, "tok").with_workspace("ws_1").with_writes(Writes::None);
    assert!(matches!(up(&ro, b"abc", "thr_43983").0, Err(Error::Withheld(_))));
    assert_eq!(seen.lock().unwrap().len(), 2);
}

/// CreateFile, the file made of a post's uploads, goes the same way: for that thread's post only.
#[test]
fn a_thread_clients_createfile_goes_for_its_thread_only() {
    let (url, seen) = stand_in(Arc::new(|_, _| (201, json!({"file": {"id": "file_1"}}))));
    let c = Client::new(&url, "tok").with_workspace("ws_1").with_writes(Writes::Thread("thr_43983".into()));
    let req = json!({"name": "a.png", "kind": "FILE_KIND_IMAGE", "renditions": [{"sha256": SHA, "name": "a.png", "role": "image"}]});
    let call = |what| futures::executor::block_on(c.call_for::<Value, Value>("CreateFile", &req, what));
    assert!(matches!(call(pointman_client::For::Nothing), Err(Error::Withheld(_))), "nothing said: withheld");
    assert!(matches!(call(pointman_client::For::Thread("thr_1".into())), Err(Error::Withheld(_))));
    assert!(seen.lock().unwrap().is_empty());
    assert!(call(pointman_client::For::Thread("thr_43983".into())).is_ok());
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// A piece core turns away for its token (401): the sign-in is asked once for another, and the piece goes again with
/// it; nothing is lost. A refresh that finds none: the upload says why, the piece not sent twice.
#[test]
fn a_piece_turned_away_for_its_token_goes_again_with_a_fresh_one() {
    let (url, seen) = serve(Arc::new(|line, body, auth| {
        if line.starts_with("POST") {
            (201, json!({"upload": {"id": "upl_7", "via": "VIA_CORE"}}))
        } else if auth == "Bearer new" {
            (200, json!({"done": true, "received": body.len()}))
        } else {
            (401, json!({"error": {"code": "unauthenticated", "message": "sign in again"}}))
        }
    }));
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n = asked.clone();
    let c = Client::new(&url, "old").with_workspace("ws_1").with_refresh(Arc::new(move || {
        n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some("new".to_string())
    }));
    let (got, _) = up(&c, b"0123456789", "thr_9");
    assert!(got.is_ok(), "{got:?}");
    let puts: Vec<Asked> = seen.lock().unwrap().iter().filter(|a| a.line.starts_with("PUT")).cloned().collect();
    assert_eq!(puts.len(), 2, "once refused, once with the new token");
    assert_eq!((puts[0].body.as_slice(), puts[1].body.as_slice()), (&b"0123456789"[..], &b"0123456789"[..]), "the same piece, whole");
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "the sign-in asked once");
    // no new token to be had: it fails saying so, with one PUT
    let (url, seen) = serve(Arc::new(|line, _, _| {
        if line.starts_with("POST") { (201, json!({"upload": {"id": "upl_8", "via": "VIA_CORE"}})) } else { (401, json!({"error": {"code": "unauthenticated", "message": "sign in again"}})) }
    }));
    let c = Client::new(&url, "old").with_workspace("ws_1").with_refresh(Arc::new(|| None));
    let (got, _) = up(&c, b"abc", "thr_9");
    assert!(matches!(got, Err(Error::Status { status: 401, .. })), "{got:?}");
    assert_eq!(seen.lock().unwrap().iter().filter(|a| a.line.starts_with("PUT")).count(), 1);
}
