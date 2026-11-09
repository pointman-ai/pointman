//! VEL-66: a GetMe asked for answers the workspace too, so the calls after it don't each ask core for it again (three
//! lists at once each asked GetMe first, two of them on new TLS connections, on a board far away).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use pointman_client::Client;
use serde_json::{Value, json};

/// A stand-in core, a thread a connection: GetMe names workspace ws_7, anything else is `{}`; each request's first line kept.
fn stand_in() -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let kept = kept.clone();
            std::thread::spawn(move || {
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
                std::thread::sleep(std::time::Duration::from_millis(50));
                let out = if first.starts_with("GET /v1/me") {
                    json!({"me": {"id": "mem_1", "handle": "james", "workspaces": [{"id": "ws_7"}]}}).to_string()
                } else {
                    "{}".to_string()
                };
                kept.lock().unwrap().push(first.trim().to_string());
                let _ = write!(
                    conn,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                );
            });
        }
    });
    (url, seen)
}

fn call(c: &Client, method: &str, req: Value) -> Value {
    futures::executor::block_on(c.call::<Value, Value>(method, &req)).unwrap()
}

#[test]
fn a_getme_answers_the_workspace_and_three_calls_at_once_after_it_ask_core_for_nothing_more() {
    let (url, seen) = stand_in();
    let c = Client::new(&url, "tok");
    call(&c, "GetMe", json!({}));
    std::thread::scope(|s| {
        for channel in ["ch_1", "ch_2", "ch_3"] {
            let c = c.clone();
            s.spawn(move || call(&c, "ListThreads", json!({"channel": {"id": channel}})));
        }
    });
    let got = seen.lock().unwrap().clone();
    assert_eq!(got.iter().filter(|l| l.starts_with("GET /v1/me")).count(), 1, "one GetMe: {got:?}");
    assert_eq!(got.iter().filter(|l| l.contains("/v1/workspaces/ws_7/threads")).count(), 3, "{got:?}");
}
