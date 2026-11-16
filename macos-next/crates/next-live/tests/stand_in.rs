//! LiveBoard against a stand-in core: a plain HTTP server that answers the /v1 routes the board reads with a small
//! made-up workspace (ws_1: james, two channels, three threads, a project), and keeps what it was asked.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use next_board::Board;
use next_live::LiveBoard;
use serde_json::{Value, json};

type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

fn thread(id: &str, channel: &str, title: &str, unread: i32, mentions: i32, at: &str) -> Value {
    json!({"id": id, "channel": {"id": channel}, "title": title, "unread": unread, "mentions": mentions,
           "lastPostAt": at, "replies": 1, "startedBy": {"id": "mem_2", "name": "velocity"}})
}

fn post(id: &str, thread: &str, text: &str, at: &str) -> Value {
    json!({"id": id, "thread": {"id": thread}, "author": {"id": "mem_2", "name": "velocity"}, "createdAt": at,
           "blocks": [{"id": format!("block_{id}"), "text": {"markdown": text}}]})
}

fn answer(method: &str, path: &str, body: &str) -> Value {
    let route = path.split('?').next().unwrap();
    let query = path.split_once('?').map_or("", |(_, q)| q);
    if route == "/v1/me" {
        return json!({"me": {"id": "mem_1", "handle": "james", "name": "James", "workspaces": [{"id": "ws_1"}]}});
    }
    if method == "POST" && route.ends_with("/posts") {
        let req: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let text = req["blocks"][0]["text"]["markdown"].as_str().unwrap_or("");
        return json!({"post": post("post_900", "thr_1", text, "2026-11-07T09:00:00Z")});
    }
    if route.ends_with("/channels") {
        return json!({"channels": [
            {"id": "ch_1", "kind": "KIND_CHANNEL", "name": "general", "lastPostAt": "2026-11-05T10:00:00Z"},
            {"id": "ch_2", "kind": "KIND_CHANNEL", "name": "pm-velocity", "unread": 2, "mentions": 1,
             "lastPostAt": "2026-11-07T08:00:00Z"}]});
    }
    if route.ends_with("/threads") {
        return if query.contains("ch_2") {
            json!({"threads": [thread("thr_1", "ch_2", "Planning", 2, 1, "2026-11-07T08:00:00Z"),
                               thread("thr_2", "ch_2", "Updates", 0, 0, "2026-11-07T09:30:00Z")]})
        } else {
            json!({"threads": [thread("thr_3", "ch_1", "Welcome", 0, 0, "2026-11-05T10:00:00Z")]})
        };
    }
    if route.ends_with("/posts") {
        let mut posts = vec![post("post_1", "thr_1", "Start.", "2026-11-07T07:00:00Z"), post("post_2", "thr_1", "On it.", "2026-11-07T08:00:00Z")];
        // as core gives them: newest first when asked (a thread's main stream is read newest page first)
        if query.contains("ORDER_NEWEST") {
            posts.reverse();
        }
        return json!({"posts": posts});
    }
    if route.ends_with("/projects") {
        return json!({"projects": [{"id": "project_1", "key": "VEL", "work": {"title": "Velocity"}}]});
    }
    if route.ends_with("/tasks") {
        return json!({"tasks": [{"id": "task_1", "ref": "VEL-29", "work": {"title": "Rewrite on GPUI"}}]});
    }
    if route.ends_with("/panes") {
        return json!({"panes": [{"id": "pane_1", "open": "board", "title": "Linear"}]});
    }
    if route.ends_with("/inbox") {
        return json!({"items": [{"post": post("post_2", "thr_1", "On it.", "2026-11-07T08:00:00Z"), "unread": true}],
                      "unread": 1});
    }
    if route.ends_with("/needsYou") {
        return json!({"items": [{"post": post("post_2", "thr_1", "On it.", "2026-11-07T08:00:00Z")}]});
    }
    json!({})
}

fn serve() -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen: Seen = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut conn) = conn else { continue };
            let log = log.clone();
            std::thread::spawn(move || {
                let mut buf = vec![];
                let mut chunk = [0u8; 4096];
                let (head, mut body) = loop {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (String::from_utf8_lossy(&buf[..i]).to_string(), buf[i + 4..].to_vec());
                    }
                };
                let want: usize = head
                    .lines()
                    .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                    .unwrap_or(0);
                while body.len() < want {
                    let n = conn.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                let mut line = head.lines().next().unwrap_or("").split(' ');
                let (method, path) = (line.next().unwrap_or("").to_string(), line.next().unwrap_or("").to_string());
                let body = String::from_utf8_lossy(&body).to_string();
                log.lock().unwrap().push((method.clone(), path.clone(), body.clone()));
                let out = if path.starts_with("/v1/stream") {
                    String::new()
                } else {
                    answer(&method, &path, &body).to_string()
                };
                let status = if path.starts_with("/v1/stream") { "404 Not Found" } else { "200 OK" };
                let _ = write!(
                    conn,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}",
                    out.len()
                );
            });
        }
    });
    (url, seen)
}

fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ok() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn it_reads_a_board_and_sends_a_reply() {
    let (url, seen) = serve();
    let mut board = LiveBoard::open(&url, "tok");
    until("the first load", || board.loaded());
    assert_eq!(board.error(), None);
    assert_eq!(board.me(), "james");
    // newest activity first
    let channels = board.channels();
    assert_eq!(channels.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["ch_2", "ch_1"]);
    // a channel's threads, newest first
    let threads = board.threads("ch_2");
    assert_eq!(threads.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Updates", "Planning"]);
    assert_eq!(board.threads("ch_1")[0].id, "thr_3");
    assert_eq!(board.projects()[0].key, "VEL");
    assert_eq!(board.panes()[0].title.as_deref(), Some("Linear"));
    // the inbox and Needs you are threads the board knows
    assert_eq!(board.inbox()[0].id, "thr_1");
    assert_eq!(board.needs_you()[0].id, "thr_1");
    let counts = board.counts();
    assert_eq!((counts.needs_you, counts.inbox_unread), (1, 2));
    // posts and tasks come when asked: empty first, then there
    assert!(board.posts("thr_1").is_empty());
    until("the posts", || board.posts("thr_1").len() == 2);
    assert_eq!(next_board::post_text(&board.posts("thr_1")[1]), "On it.");
    until("the tasks", || !board.tasks("VEL").is_empty());
    assert_eq!(board.tasks("VEL")[0].r#ref, "VEL-29");
    // a reply goes to core and joins the thread
    let before = board.version();
    let sent = board.reply("thr_1", "Thanks.").expect("core took it");
    assert_eq!(sent.id, "post_900");
    assert_eq!(board.posts("thr_1").len(), 3);
    assert!(board.version() > before);
    let posted = seen.lock().unwrap().iter().find(|(m, p, _)| m == "POST" && p.ends_with("/posts")).cloned().unwrap();
    let body: Value = serde_json::from_str(&posted.2).unwrap();
    assert_eq!(body["blocks"][0]["text"]["markdown"], "Thanks.");
    assert_eq!(body["thread"]["id"], "thr_1");
    assert_eq!(posted.1, "/v1/workspaces/ws_1/posts");
    // reading zeroes its counts here at once and tells core; what's waiting on you stays, as core keeps it (VEL-160)
    board.read("thr_1");
    assert_eq!(board.counts().needs_you, 1);
    assert_eq!(board.needs_you()[0].id, "thr_1");
    assert_eq!(board.threads("ch_2").iter().find(|t| t.id == "thr_1").unwrap().unread, 0);
    assert_eq!(board.channels().iter().find(|c| c.id == "ch_2").unwrap().mentions, 0);
    until("core hearing it", || seen.lock().unwrap().iter().any(|(m, p, _)| m != "GET" && p.contains("thr_1") && p != "/v1/workspaces/ws_1/posts"));
}

#[test]
fn an_unreachable_board_says_so_and_keeps_empty() {
    let board = LiveBoard::open("http://127.0.0.1:1", "tok");
    until("an error", || board.error().is_some());
    assert!(!board.loaded());
    assert!(board.channels().is_empty());
    assert_eq!(board.me(), "");
}
