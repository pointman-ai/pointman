//! A stand-in herdr for the unit tests: a Unix socket that answers each connection as told,
//! and the frames recorded from a real herdr 0.9.0 (tests/fixtures/recorded.jsonl, recorded in
//! the isolated `pointman-herdr-test` session).

#![allow(dead_code)]

pub mod live;

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use pointman_herdr::{Client, ClientOptions, SocketTarget};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;

/// What the stand-in does with one connection.
pub enum Reply {
    /// Write these lines (with the request's id put in, see `rewrite_id`), then close.
    Lines(Vec<String>),
    /// Write these lines, then keep the connection open for a while.
    LinesThenHold(Vec<String>, Duration),
    /// Wait, then do the rest.
    After(Duration, Box<Reply>),
    /// Close without answering.
    Close,
}

pub struct Mock {
    pub path: PathBuf,
    dir: PathBuf,
    pub connections: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

impl Mock {
    /// Serve with `handler(request, n)`, where `n` counts connections from 0.
    pub fn start<F>(handler: F) -> Mock
    where
        F: Fn(&Value, usize) -> Reply + Send + Sync + 'static,
    {
        let dir = std::env::temp_dir().join(format!(
            "pointman-herdr-mock-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("h.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let handler = Arc::new(handler);
        let connections = Arc::new(AtomicUsize::new(0));
        let count = connections.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { return };
                let n = count.fetch_add(1, Ordering::SeqCst);
                let handler = handler.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut lines = BufReader::new(read).lines();
                    let Ok(Some(line)) = lines.next_line().await else { return };
                    let request: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
                    let id = request["id"].as_str().unwrap_or_default().to_string();
                    let mut reply = handler(&request, n);
                    loop {
                        match reply {
                            Reply::After(d, next) => {
                                tokio::time::sleep(d).await;
                                reply = *next;
                            }
                            Reply::Lines(out) => {
                                write_lines(&mut write, &out, &id).await;
                                return;
                            }
                            Reply::LinesThenHold(out, d) => {
                                write_lines(&mut write, &out, &id).await;
                                tokio::time::sleep(d).await;
                                return;
                            }
                            Reply::Close => return,
                        }
                    }
                });
            }
        });
        Mock { path, dir, connections, task }
    }

    /// Answer every request with one recorded exchange's frames.
    pub fn replay(name: &str) -> Mock {
        let frames = recorded(name).frames;
        Mock::start(move |_, _| Reply::Lines(frames.clone()))
    }

    pub fn target(&self) -> SocketTarget {
        SocketTarget::Path(self.path.clone())
    }

    /// A client that skips the connect-time ping.
    pub fn client(&self) -> Client {
        Client::unchecked(self.target(), ClientOptions::default()).unwrap()
    }

    pub fn client_with(&self, options: ClientOptions) -> Client {
        Client::unchecked(self.target(), options).unwrap()
    }
}

impl Drop for Mock {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn write_lines(write: &mut tokio::net::unix::OwnedWriteHalf, lines: &[String], id: &str) {
    for line in lines {
        let line = rewrite_id(line, id);
        if write.write_all(line.as_bytes()).await.is_err() || write.write_all(b"\n").await.is_err() {
            return;
        }
    }
}

/// Put the request's id into an answer in place of a recorded id (`rec-<name>`) or `{id}`. Any
/// other id (herdr's `""` for an unreadable request, a deliberately wrong one) stays.
fn rewrite_id(line: &str, id: &str) -> String {
    let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(line) else { return line.replace("{id}", id) };
    if let Some(Value::String(old)) = obj.get("id") {
        if old.starts_with("rec-") || old == "{id}" {
            obj.insert("id".into(), json!(id));
        }
    }
    serde_json::to_string(&obj).unwrap()
}

pub struct Recorded {
    pub name: String,
    pub request: Value,
    pub frames: Vec<String>,
}

pub fn all_recorded() -> Vec<Recorded> {
    include_str!("../fixtures/recorded.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            Recorded {
                name: v["name"].as_str().unwrap().to_string(),
                request: v["request"].clone(),
                frames: v["frames"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_string()).collect(),
            }
        })
        .collect()
}

pub fn recorded(name: &str) -> Recorded {
    all_recorded().into_iter().find(|r| r.name == name).unwrap_or_else(|| panic!("no recorded exchange {name}"))
}

/// The recorded request's params, as the typed helpers should send them.
pub fn params(name: &str) -> Value {
    recorded(name).request["params"].clone()
}

pub fn schema() -> Value {
    serde_json::from_str(include_str!("../fixtures/schema-params.json")).unwrap()
}
