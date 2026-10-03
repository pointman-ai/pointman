//! `mb-node mcp`: the stdio MCP server for one Claude Code session. Every JSON-RPC line on stdin
//! goes to the node's socket (and from there up the stream to core's `/mcp`); every answer comes
//! back to stdout. The tools, their instructions and their answers are core's: this only carries
//! them, so it starts in a few milliseconds and holds almost nothing.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::unix::OwnedWriteHalf;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::{debug, warn};

use crate::proto::LocalReply;

/// The headers every request carries: the session's own token and names when its environment has
/// them (`MB_TOKEN`, `MB_SESSION`, `MB_MACHINE`), and what core's `/mcp` expects.
pub fn base_headers() -> BTreeMap<String, String> {
    let mut h = BTreeMap::new();
    h.insert("accept".into(), "application/json, text/event-stream".into());
    h.insert("content-type".into(), "application/json".into());
    if let Some(t) = env_nonempty("MB_TOKEN") {
        let t = t.trim();
        let v = if t.to_ascii_lowercase().starts_with("bearer ") { t.to_string() } else { format!("Bearer {t}") };
        h.insert("authorization".into(), v);
    }
    if let Some(s) = env_nonempty("MB_SESSION") {
        h.insert("x-mb-session".into(), s);
    }
    if let Some(m) = env_nonempty("MB_MACHINE") {
        h.insert("x-mb-machine".into(), m);
    }
    h
}

fn env_nonempty(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.trim().is_empty())
}

/// What's needed of a JSON-RPC message to relay it: its id and method.
#[derive(Deserialize)]
struct Peek {
    #[serde(default)]
    id: Option<Box<RawValue>>,
    #[serde(default)]
    method: Option<String>,
}

#[derive(Deserialize)]
struct HasJsonrpc {
    #[serde(default)]
    jsonrpc: Option<serde::de::IgnoredAny>,
}

/// A line sent to the node, waiting for its answer.
#[derive(Debug)]
pub struct Waiting {
    /// The JSON-RPC id, when it's a request (one that wants an answer).
    rpc_id: Option<Box<RawValue>>,
    method: Option<String>,
}

impl Waiting {
    fn wants_answer(&self) -> bool {
        self.rpc_id.is_some()
    }
}

#[derive(Serialize)]
struct Out<'a> {
    id: u64,
    headers: &'a BTreeMap<String, String>,
    body: &'a RawValue,
}

/// A JSON-RPC error for a request core never answered.
fn rpc_error(id: Option<&RawValue>, code: i64, message: &str) -> String {
    let id: Value = id.and_then(|i| serde_json::from_str(i.get()).ok()).unwrap_or(Value::Null);
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

/// What to write to stdout for a node's answer: core's JSON-RPC answer as it is; for a request with
/// no JSON-RPC answer (core down, a refusal), an error; for a notification, nothing.
pub fn stdout_line(w: &Waiting, status: u16, body: Option<&RawValue>, error: Option<&str>) -> Option<String> {
    if let Some(b) = body {
        let s = b.get().trim_start();
        let rpc = s.starts_with('[')
            || (s.starts_with('{') && serde_json::from_str::<HasJsonrpc>(s).is_ok_and(|h| h.jsonrpc.is_some()));
        if rpc {
            return Some(b.get().to_string());
        }
    }
    if !w.wants_answer() {
        return None;
    }
    let message = match (error, body) {
        (Some(e), _) => e.to_string(),
        (None, Some(b)) => {
            let text = match serde_json::from_str::<Value>(b.get()) {
                Ok(Value::String(s)) => s,
                Ok(Value::Object(o)) if o.get("detail").is_some_and(Value::is_string) => {
                    o["detail"].as_str().unwrap_or_default().to_string()
                }
                _ => b.get().to_string(),
            };
            format!("the board answered {status}: {}", truncate(&text, 300))
        }
        (None, None) => format!("the board answered {status} with nothing"),
    };
    Some(rpc_error(w.rpc_id.as_deref(), -32000, &message))
}

fn truncate(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// The negotiated protocol version, from core's answer to `initialize`.
fn negotiated(body: &RawValue) -> Option<String> {
    #[derive(Deserialize)]
    struct R {
        result: Option<Res>,
    }
    #[derive(Deserialize)]
    struct Res {
        #[serde(rename = "protocolVersion")]
        protocol_version: Option<String>,
    }
    serde_json::from_str::<R>(body.get()).ok()?.result?.protocol_version
}

enum FromNode {
    Line(String),
    Closed,
}

struct Conn {
    w: OwnedWriteHalf,
    generation: u64,
}

/// Connects, trying again for up to `wait` (the node may be starting).
async fn connect(path: &Path, wait: Duration) -> std::io::Result<UnixStream> {
    let deadline = Instant::now() + wait;
    let mut delay = Duration::from_millis(50);
    loop {
        match UnixStream::connect(path).await {
            Ok(s) => return Ok(s),
            Err(e) if Instant::now() + delay > deadline => return Err(e),
            Err(_) => {
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(1));
            }
        }
    }
}

pub async fn run(socket: PathBuf, wait: Duration) -> Result<()> {
    let mut headers = base_headers();
    let (from_node_tx, mut from_node) = mpsc::unbounded_channel::<(u64, FromNode)>();
    let mut conn: Option<Conn> = None;
    let mut generation = 0u64;
    let mut waiting: HashMap<u64, (u64, Waiting)> = HashMap::new();
    let mut next = 0u64;
    let mut stdin = BufReader::new(tokio::io::stdin()).lines();
    let mut stdin_open = true;
    let mut stdout = std::io::stdout();
    // when the node was last waited for in vain: until `wait` has passed, requests don't wait again
    // (each would hold the ones behind it), they try once and answer at once
    let mut gave_up: Option<Instant> = None;

    let attach = |s: UnixStream, generation: u64, tx: mpsc::UnboundedSender<(u64, FromNode)>| -> Conn {
        let (r, w) = s.into_split();
        tokio::spawn(async move {
            let mut lines = BufReader::new(r).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send((generation, FromNode::Line(line))).is_err() {
                    return;
                }
            }
            let _ = tx.send((generation, FromNode::Closed));
        });
        Conn { w, generation }
    };

    // connect at once, so the first request doesn't pay for it (a node that isn't up yet is
    // waited for when the first request comes)
    if let Ok(s) = UnixStream::connect(&socket).await {
        generation += 1;
        conn = Some(attach(s, generation, from_node_tx.clone()));
    }

    loop {
        if !stdin_open && waiting.is_empty() {
            break;
        }
        tokio::select! {
            line = stdin.next_line(), if stdin_open => {
                let line = match line {
                    Ok(Some(l)) => l,
                    Ok(None) | Err(_) => { stdin_open = false; continue; }
                };
                let text = line.trim();
                if text.is_empty() {
                    continue;
                }
                let body: Box<RawValue> = match serde_json::from_str(text) {
                    Ok(b) => b,
                    Err(e) => {
                        write_line(&mut stdout, &rpc_error(None, -32700, &format!("parse error: {e}")));
                        continue;
                    }
                };
                let w = if text.starts_with('{') {
                    match serde_json::from_str::<Peek>(text) {
                        Ok(p) => Waiting { rpc_id: if p.method.is_some() { p.id } else { None }, method: p.method },
                        Err(_) => Waiting { rpc_id: None, method: None },
                    }
                } else {
                    Waiting { rpc_id: None, method: None }   // a batch: its answer, if any, goes out as is
                };
                next += 1;
                let id = next;
                let out = serde_json::to_string(&Out { id, headers: &headers, body: &body })? + "\n";
                // to the node, connecting (or reconnecting once) as needed
                let mut sent = false;
                for _ in 0..2 {
                    if conn.is_none() {
                        let patience = if gave_up.is_some_and(|t| t.elapsed() < wait) { Duration::ZERO } else { wait };
                        match connect(&socket, patience).await {
                            Ok(s) => {
                                generation += 1;
                                gave_up = None;
                                conn = Some(attach(s, generation, from_node_tx.clone()));
                            }
                            Err(e) => {
                                warn!("can't reach the node at {}: {e}", socket.display());
                                gave_up = Some(Instant::now());
                                break;
                            }
                        }
                    }
                    let c = conn.as_mut().expect("connected above");
                    if c.w.write_all(out.as_bytes()).await.is_ok() {
                        sent = true;
                        break;
                    }
                    conn = None;
                }
                if !sent {
                    if w.wants_answer() {
                        let msg = format!("The node isn't running (nothing on {}). Start it with `mb-node run`.",
                                          socket.display());
                        write_line(&mut stdout, &rpc_error(w.rpc_id.as_deref(), -32000, &msg));
                    }
                    continue;
                }
                debug!("-> {} ({})", id, w.method.as_deref().unwrap_or("-"));
                waiting.insert(id, (generation, w));
            }
            Some((gen, msg)) = from_node.recv() => match msg {
                FromNode::Line(line) => {
                    let reply: LocalReply<Option<u64>, Box<RawValue>> = match serde_json::from_str(&line) {
                        Ok(r) => r,
                        Err(e) => { warn!("a line from the node that isn't an answer ({e})"); continue; }
                    };
                    let Some((_, w)) = reply.id.and_then(|id| waiting.remove(&id)) else { continue };
                    // the version core and the session agreed on goes with every request after it
                    if w.method.as_deref() == Some("initialize") {
                        if let Some(v) = reply.body.as_deref().and_then(negotiated) {
                            headers.insert("mcp-protocol-version".into(), v);
                        }
                    }
                    if let Some(out) = stdout_line(&w, reply.status, reply.body.as_deref(), reply.error.as_deref()) {
                        write_line(&mut stdout, &out);
                    }
                }
                FromNode::Closed => {
                    // the node went away: what was waiting on that connection gets no answer from it
                    if conn.as_ref().is_some_and(|c| c.generation == gen) {
                        conn = None;
                    }
                    let lost: Vec<u64> = waiting.iter().filter(|(_, (g, _))| *g == gen).map(|(k, _)| *k).collect();
                    for k in lost {
                        let (_, w) = waiting.remove(&k).expect("listed above");
                        if w.wants_answer() {
                            let msg = "The node stopped before the answer came. It may or may not have been done: \
                                       check before trying again.";
                            write_line(&mut stdout, &rpc_error(w.rpc_id.as_deref(), -32000, msg));
                        }
                    }
                }
            },
        }
    }
    Ok(())
}

fn write_line(out: &mut std::io::Stdout, line: &str) {
    let mut lock = out.lock();
    let _ = lock.write_all(line.as_bytes());
    let _ = lock.write_all(b"\n");
    let _ = lock.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(s: &str) -> Box<RawValue> {
        RawValue::from_string(s.to_string()).unwrap()
    }

    fn request(id: &str) -> Waiting {
        Waiting { rpc_id: Some(raw(id)), method: Some("tools/call".into()) }
    }

    #[test]
    fn core_answers_pass_through() {
        let b = raw(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#);
        assert_eq!(stdout_line(&request("3"), 200, Some(&b), None).unwrap(), b.get());
        // core's JSON-RPC errors too, whatever the status
        let b = raw(r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32601,"message":"x"}}"#);
        assert_eq!(stdout_line(&request("3"), 400, Some(&b), None).unwrap(), b.get());
    }

    #[test]
    fn notifications_get_nothing() {
        let n = Waiting { rpc_id: None, method: Some("notifications/initialized".into()) };
        assert_eq!(stdout_line(&n, 202, Some(&raw(r#""""#)), None), None);
        assert_eq!(stdout_line(&n, 202, None, None), None);
        assert_eq!(stdout_line(&n, 503, None, Some("down")), None);
    }

    #[test]
    fn failures_become_json_rpc_errors() {
        let v: Value =
            serde_json::from_str(&stdout_line(&request(r#""a""#), 502, None, Some("lost")).unwrap()).unwrap();
        assert_eq!(v, json!({"jsonrpc": "2.0", "id": "a", "error": {"code": -32000, "message": "lost"}}));
        let b = raw(r#"{"detail":"Not authenticated"}"#);
        let v: Value = serde_json::from_str(&stdout_line(&request("9"), 401, Some(&b), None).unwrap()).unwrap();
        assert_eq!(v["id"], 9);
        assert_eq!(v["error"]["message"], "the board answered 401: Not authenticated");
    }

    #[test]
    fn learns_the_protocol_version() {
        let b = raw(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","capabilities":{}}}"#);
        assert_eq!(negotiated(&b).as_deref(), Some("2025-06-18"));
        assert_eq!(negotiated(&raw(r#"{"jsonrpc":"2.0","id":1,"error":{}}"#)), None);
    }
}
