//! This machine's node as a command that acts as you meets it (src/approvals.rs; thread 10562 [11215]), standing
//! in for the tests: on its socket under a HOME of the test's own, it takes each card (`person.ask`) and keeps
//! it, approves it at once (or denies it), and makes each call on it (`person.call`) to the stand-in core with
//! the person's token, as core does once a device approves: only a call whose route is on the card, and no more
//! calls than the card's limit.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

/// A HOME short enough for the node's socket under it (a socket's path has 104 bytes at most).
pub fn short_home() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let home = PathBuf::from("/tmp").join(format!("pm-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    home
}

pub struct Approver {
    cards: Arc<Mutex<Vec<Value>>>,
}

impl Approver {
    /// Approves every card, and makes its calls to `core` (a URL) as `person`.
    pub fn start(home: &Path, core: &str, person: &str) -> Approver {
        Approver::serve(home, Some((core.to_string(), person.to_string())))
    }

    /// Denies every card.
    pub fn denying(home: &Path) -> Approver {
        Approver::serve(home, None)
    }

    fn serve(home: &Path, calls_to: Option<(String, String)>) -> Approver {
        let dir = home.join(".local/state/message-board");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("node.sock");
        assert!(path.as_os_str().len() < 100, "{} is too long for a socket", path.display());
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let cards = Arc::new(Mutex::new(Vec::new()));
        let kept = cards.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(conn) = conn else { return };
                let (kept, calls_to) = (kept.clone(), calls_to.clone());
                std::thread::spawn(move || connection(conn, &kept, calls_to.as_ref()));
            }
        });
        Approver { cards }
    }

    /// Each card asked for: `{command, summary, routes, limit, calls: ["METHOD path", …]}`.
    pub fn cards(&self) -> Vec<Value> {
        self.cards.lock().unwrap().clone()
    }
}

fn connection(conn: std::os::unix::net::UnixStream, cards: &Mutex<Vec<Value>>, calls_to: Option<&(String, String)>) {
    let mut w = conn.try_clone().unwrap();
    let mut card: Option<usize> = None;
    for line in BufReader::new(conn).lines() {
        let Ok(line) = line else { return };
        let v: Value = serde_json::from_str(&line).unwrap();
        let mut out = match (v["op"].as_str().unwrap_or(""), calls_to) {
            ("person.ask", _) if card.is_some() => json!({"error": "this connection has asked already"}),
            ("person.ask", None) => json!({"error": "denied"}),
            ("person.ask", Some(_)) => {
                let mut cards = cards.lock().unwrap();
                cards.push(json!({"command": v["command"], "summary": v["summary"], "routes": v["routes"],
                                  "limit": v["limit"], "calls": []}));
                card = Some(cards.len() - 1);
                json!({"approval": "apr_1", "state": "approved"})
            }
            ("person.call", Some((core, person))) if card.is_some() => {
                let mut cards = cards.lock().unwrap();
                let c = &mut cards[card.unwrap()];
                let (method, path) = (v["method"].as_str().unwrap(), v["path"].as_str().unwrap());
                let on = c["routes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["method"] == method && matches(r["path"].as_str().unwrap(), path));
                let made = c["calls"].as_array().unwrap().len() as u64;
                if !on {
                    json!({"error": format!("not_on_card: {method} {path} isn't on the card")})
                } else if made >= c["limit"].as_u64().unwrap() {
                    json!({"error": "limit_reached: the card's calls are used up"})
                } else {
                    c["calls"].as_array_mut().unwrap().push(json!(format!("{method} {path}")));
                    drop(cards);
                    let (status, body) = http(core, person, method, path, &v["body"]);
                    json!({"status": status, "body": body})
                }
            }
            _ => json!({"error": "nothing approved on this connection: person.ask first"}),
        };
        out["id"] = v["id"].clone();
        if writeln!(w, "{out}").is_err() {
            return;
        }
    }
}

/// A route's pattern, each `{x}` or `*` one segment, the query aside.
fn matches(pattern: &str, path: &str) -> bool {
    let path = path.split('?').next().unwrap();
    let (want, got): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    want.len() == got.len()
        && want.iter().zip(&got).all(|(w, g)| w == g || ((w.starts_with('{') || *w == "*") && !g.is_empty()))
}

/// One call to the stand-in core (it answers once and closes): its status and JSON.
fn http(core: &str, token: &str, method: &str, path: &str, body: &Value) -> (u16, Value) {
    let addr = core.trim_start_matches("http://");
    let mut s = TcpStream::connect(addr).unwrap();
    let text = if body.is_null() { String::new() } else { body.to_string() };
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )
    .unwrap();
    let mut got = String::new();
    s.read_to_string(&mut got).unwrap();
    let status = got.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = got.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}
