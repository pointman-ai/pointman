//! A stand-in core for a soak (VEL-87): Next pointed at it as a test board (`[test_board] url`) runs for hours while it
//! posts every few seconds. It answers the reads Next makes at launch (GetMe, ListChannels, ListThreads, ListPosts;
//! `{}` for the rest) from a small board of its own (3 channels, 3 threads each, 20 posts each to start), and on
//! `/v1/stream` speaks the app's stream (protocol 2): welcome, what an app missed after its `after`, then a
//! `postCreated` for each new post. Nothing is real: no token is checked, nothing is kept.
//!
//! `cargo run --release --example soak_core -- [--port 7781] [--every 3]`: prints its URL, then a line per post.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;

const CHANNELS: [(&str, &str); 3] = [("ch_1", "general"), ("ch_2", "pm-velocity"), ("ch_3", "random")];
const PEOPLE: [(&str, &str, &str); 4] =
    [("mem_1", "james", "KIND_PERSON"), ("mem_2", "velocity", "KIND_AGENT"), ("mem_3", "loupe", "KIND_AGENT"), ("mem_4", "airlane", "KIND_AGENT")];
const WORDS: [&str; 8] = [
    "Round **{n}** is on the Air now.",
    "Merged into term2-board; tests green.",
    "Looks right to me. One nit: the gap under the title is 2 pt too big.",
    "Holding builds for the clean.",
    "- first\n- second\n- `third`",
    "The soak is at {n} posts.",
    "Back in ~10 min with the stills.",
    "Can you check the side thread? It says *why* there.",
];

/// RFC 3339, UTC, to the millisecond.
fn stamp(t: SystemTime) -> String {
    let d = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let (secs, ms) = (d.as_secs() as i64, d.subsec_millis());
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // civil from days (Howard Hinnant's)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z", rem / 3600, rem / 60 % 60, rem % 60)
}

#[derive(Default)]
struct Board {
    /// thread id -> (its channel, its title, its posts oldest first)
    threads: Vec<(String, String, String)>,
    posts: HashMap<String, Vec<Value>>,
    /// every event, oldest first: (id, its frame)
    events: Vec<(String, String)>,
    made: usize,
}

impl Board {
    fn new() -> Board {
        let mut b = Board::default();
        for (c, (ch, _)) in CHANNELS.iter().enumerate() {
            for t in 1..=3 {
                let id = format!("thr_{}{}", c + 1, t);
                b.threads.push((id.clone(), ch.to_string(), format!("Soak thread {}.{t}", c + 1)));
                b.posts.insert(id, vec![]);
            }
        }
        let ids: Vec<String> = b.threads.iter().map(|t| t.0.clone()).collect();
        for id in &ids {
            for _ in 0..20 {
                b.post(id);
            }
        }
        b
    }

    fn channel_of(&self, thread: &str) -> String {
        self.threads.iter().find(|t| t.0 == thread).map(|t| t.1.clone()).unwrap_or_default()
    }

    /// One more post in `thread`: it, and its event's frame.
    fn post(&mut self, thread: &str) -> String {
        self.made += 1;
        let n = self.made;
        let author = PEOPLE[1 + n % 3].0;
        let text = WORDS[n % WORDS.len()].replace("{n}", &n.to_string());
        let now = stamp(SystemTime::now());
        let post = json!({"id": format!("post_{n}"), "thread": {"id": thread}, "author": {"id": author}, "createdAt": now,
                          "blocks": [{"id": format!("block_{n}"), "text": {"markdown": text}}]});
        self.posts.entry(thread.to_string()).or_default().push(post.clone());
        let evt = format!("evt_{n}");
        let frame = json!({"event": {"event": {"id": evt, "time": now, "workspace": {"id": "ws_1"}, "channel": {"id": self.channel_of(thread)},
                          "thread": {"id": thread}, "postCreated": {"post": post}, "activity": {"post": {"id": format!("post_{n}")}},
                          "counts": {"unread": 1}}}, "linked": {"members": members()}})
        .to_string();
        self.events.push((evt, frame.clone()));
        frame
    }

    fn threads_of(&self, channel: Option<&str>) -> Value {
        let list: Vec<Value> = self
            .threads
            .iter()
            .filter(|t| channel.is_none_or(|c| c == t.1))
            .map(|(id, ch, title)| {
                let last = self.posts[id].last().cloned().unwrap_or(Value::Null);
                json!({"id": id, "title": title, "channel": {"id": ch}, "lastPostAt": last["createdAt"], "lastPost": {"id": last["id"]},
                       "posts": self.posts[id].len()})
            })
            .collect();
        json!({"threads": list, "linked": {"members": members()}})
    }

    fn posts_page(&self, thread: &str, limit: usize, newest: bool, after: Option<&str>) -> Value {
        let all = self.posts.get(thread).cloned().unwrap_or_default();
        let mut list: Vec<Value> = if newest { all.into_iter().rev().collect() } else { all };
        if let Some(a) = after {
            if let Some(at) = list.iter().position(|p| p["id"] == a) {
                list.drain(..=at);
            }
        }
        let more = list.len() > limit;
        list.truncate(limit);
        let page = if more { json!({"next": list.last().map(|p| p["id"].clone())}) } else { json!({}) };
        json!({"posts": list, "page": page, "linked": {"members": members()}})
    }
}

fn members() -> Vec<Value> {
    PEOPLE.iter().map(|(id, handle, kind)| json!({"id": id, "handle": handle, "name": handle, "kind": kind})).collect()
}

fn query(path: &str) -> HashMap<String, String> {
    path.split_once('?')
        .map(|(_, q)| q.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect())
        .unwrap_or_default()
}

fn answer(board: &Mutex<Board>, method: &str, path: &str) -> Value {
    let route = path.split('?').next().unwrap_or("");
    let q = query(path);
    let find = |want: &str| q.iter().find(|(k, _)| k.contains(want)).map(|(_, v)| v.clone());
    let b = board.lock().unwrap();
    match (method, route) {
        ("GET", "/v1/me") => json!({"me": {"id": "mem_1", "handle": "james", "name": "James", "kind": "KIND_PERSON", "workspaces": [{"id": "ws_1", "name": "Soak"}]}}),
        ("GET", "/v1/workspaces/ws_1/channels") => {
            json!({"channels": CHANNELS.iter().map(|(id, name)| json!({"id": id, "kind": "KIND_CHANNEL", "name": name})).collect::<Vec<_>>()})
        }
        ("GET", "/v1/workspaces/ws_1/members") => json!({"members": members()}),
        ("GET", "/v1/workspaces/ws_1/threads") => b.threads_of(find("channel").as_deref()),
        ("GET", "/v1/workspaces/ws_1/posts") => {
            let thread = q.values().find(|v| v.starts_with("thr_")).cloned().unwrap_or_default();
            let limit = find("limit").and_then(|l| l.parse().ok()).unwrap_or(50);
            let newest = find("order").is_some_and(|o| o == "ORDER_NEWEST");
            b.posts_page(&thread, limit, newest, find("after").as_deref())
        }
        _ => json!({}),
    }
}

async fn http(mut sock: TcpStream, board: Arc<Mutex<Board>>) {
    let mut buf = vec![];
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        let Ok(n) = sock.read(&mut chunk).await else { return };
        if n == 0 {
            return;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let want: usize =
        head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())).unwrap_or(0);
    while buf.len() < head_end + want {
        match sock.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let mut line = head.lines().next().unwrap_or("").split(' ');
    let (method, path) = (line.next().unwrap_or(""), line.next().unwrap_or(""));
    let body = answer(&board, method, path).to_string();
    let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = sock.write_all(reply.as_bytes()).await;
}

async fn stream(sock: TcpStream, board: Arc<Mutex<Board>>, news: broadcast::Sender<String>) {
    let Ok(mut ws) = tokio_tungstenite::accept_async(sock).await else { return };
    let Some(Ok(Message::Text(t))) = ws.next().await else { return };
    let hello: Value = serde_json::from_str(t.as_str()).unwrap_or_default();
    let after = hello["appHello"]["after"]["id"].as_str().map(str::to_string);
    let (first, mut live) = {
        let b = board.lock().unwrap();
        let newest = b.events.last().map(|e| e.0.clone()).unwrap_or_default();
        let mut first = vec![json!({"appWelcome": {"protocol": 2, "core": "soak", "app": "Pointman Next", "cursor": {"id": newest}, "ping": "20s"}}).to_string()];
        if let Some(a) = after {
            match b.events.iter().position(|e| e.0 == a) {
                Some(at) => first.extend(b.events[at + 1..].iter().map(|e| e.1.clone())),
                None => first.push(json!({"gap": {"cursor": {"id": newest}}}).to_string()),
            }
        }
        (first, news.subscribe())
    };
    for f in first {
        if ws.send(Message::text(f)).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            m = ws.next() => match m {
                Some(Ok(_)) => {}
                _ => return,
            },
            e = live.recv() => match e {
                Ok(f) => if ws.send(Message::text(f)).await.is_err() { return },
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => return,
            },
        }
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    let port: u16 = arg("--port").and_then(|p| p.parse().ok()).unwrap_or(0);
    let every = Duration::from_secs_f64(arg("--every").and_then(|e| e.parse().ok()).unwrap_or(3.0));
    let listener = TcpListener::bind(("127.0.0.1", port)).await.expect("its port");
    println!("soak core: http://{}", listener.local_addr().unwrap());
    let board = Arc::new(Mutex::new(Board::new()));
    let news = broadcast::channel(1024).0;
    {
        let (board, news) = (board.clone(), news.clone());
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            tick.tick().await;
            let mut i = 0usize;
            loop {
                tick.tick().await;
                let frame = {
                    let mut b = board.lock().unwrap();
                    let thread = b.threads[i % b.threads.len()].0.clone();
                    i += 1;
                    let f = b.post(&thread);
                    println!("{} post {} in {thread}", stamp(SystemTime::now()), b.made);
                    f
                };
                let _ = news.send(frame);
            }
        });
    }
    loop {
        let Ok((sock, _)) = listener.accept().await else { continue };
        let (board, news) = (board.clone(), news.clone());
        tokio::spawn(async move {
            // the request's head, left in the socket for whichever reads it
            let mut peek = [0u8; 4096];
            let mut head = String::new();
            for _ in 0..200 {
                let n = sock.peek(&mut peek).await.unwrap_or(0);
                head = String::from_utf8_lossy(&peek[..n]).to_lowercase();
                if n == 0 || head.contains("\r\n\r\n") || n == peek.len() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            if head.contains("upgrade: websocket") {
                stream(sock, board, news).await;
            } else {
                http(sock, board).await;
            }
        });
    }
}
