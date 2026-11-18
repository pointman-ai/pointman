//! `pointman-node mcp`: the stdio MCP server for one Claude Code session. Every JSON-RPC line on stdin
//! goes to the node's socket (and from there up the stream to core's `/mcp`); every answer comes
//! back to stdout. The tools, their instructions and their answers are core's: this only carries
//! them, so it starts in a few milliseconds and holds almost nothing.
//!
//! As `mb mcp` does, it keeps core's last tool list and instructions on disk (the same files:
//! `~/.cache/message-board/mcp-tools.json` and `mcp-instructions.json`). When the node isn't there,
//! or core hasn't answered `initialize` or `tools/list` within `--cache-after` seconds, the session
//! gets them from there, so it starts with its tools and its calls wait for core. `ping` is answered
//! here.
//!
//! A session the node started says which it is (`MB_SESSION`, as `X-MB-Session`); `/clear` and `/resume` move
//! Claude Code to another conversation in the same process, so the id sent is the one Claude Code's session
//! registry has for it now ([`Live`]), as the channel reads it (MB-418: core takes only sessions a node
//! started, by that id).

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::time::Instant;
use tracing::{debug, warn};

use crate::config;
use crate::ipc::{OwnedWriteHalf, UnixStream};
use crate::proto::VERSION;
use crate::socketwire;
use crate::types::pointman::node::v1::{SocketCallAnswer, SocketCallRequest};

/// The stdio revisions Claude Code negotiates, newest first (as `mb mcp`'s VERSIONS).
pub const VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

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

/// The conversation a session the node started is on now: Claude Code's session registry
/// (`~/.claude/sessions/<pid>.json`) for the Claude Code process this relay serves, looked at once a second
/// at most.
pub struct Live {
    registry: PathBuf,
    pid: i64,
    looked: Option<Instant>,
}

impl Live {
    /// For a session the node started (`MB_SESSION`): its Claude Code process, this relay's parent (Claude
    /// Code starts stdio servers itself; nothing further up, which could be another session). None for any other.
    #[cfg(unix)]
    pub fn find() -> Option<Live> {
        env_nonempty("MB_SESSION")?;
        let registry = config::home().join(".claude/sessions");
        let pid = i64::from(std::os::unix::process::parent_id());
        registry.join(format!("{pid}.json")).is_file().then_some(Live { registry, pid, looked: None })
    }

    /// Windows: a process's parent isn't read yet (MB-358), so no live session.
    #[cfg(windows)]
    pub fn find() -> Option<Live> {
        None
    }

    /// Its session id now, when it's time to look again.
    fn now(&mut self) -> Option<String> {
        if self.looked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return None;
        }
        self.looked = Some(Instant::now());
        crate::cli::board::channel::session(self.pid, &self.registry).map(|s| s.session_id)
    }
}

/// Core's last tool list and instructions, on disk, shared with `mb mcp` (same files, same format).
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    /// `$MB_CACHE`, else `~/.cache/message-board` (as `mb mcp`).
    pub fn from_env() -> Cache {
        let dir = std::env::var_os("MB_CACHE")
            .or_else(|| std::env::var_os("DAILIES_CACHE"))
            .map(|p| config::expand(Path::new(&p)))
            .unwrap_or_else(|| config::home().join(".cache/message-board"));
        Cache { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("mcp-{name}.json"))
    }

    pub fn load(&self, name: &str) -> Option<Value> {
        let v: Value = serde_json::from_slice(&std::fs::read(self.path(name)).ok()?).ok()?;
        (!v.is_null()).then_some(v)
    }

    /// Written whole and then renamed into place, so another session never reads half a file.
    pub fn save(&self, name: &str, value: &Value) {
        let path = self.path(name);
        let tmp = self.dir.join(format!(".mcp-{name}.{}.tmp", std::process::id()));
        let wrote = std::fs::create_dir_all(&self.dir)
            .and_then(|_| std::fs::write(&tmp, serde_json::to_vec(value).expect("always encodes")))
            .and_then(|_| std::fs::rename(&tmp, &path));
        if let Err(e) = wrote {
            let _ = std::fs::remove_file(&tmp);
            debug!("keeping {}: {e}", path.display());
        }
    }
}

/// What's needed of a JSON-RPC message to relay it: its id and method (and, for `initialize`, the
/// protocol version asked for).
#[derive(Deserialize)]
struct Peek {
    #[serde(default)]
    id: Option<Box<RawValue>>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    params: Option<PeekParams>,
}

#[derive(Deserialize)]
struct PeekParams {
    #[serde(default, rename = "protocolVersion")]
    protocol_version: Option<String>,
}

#[derive(Deserialize)]
struct HasJsonrpc {
    #[serde(default)]
    jsonrpc: Option<serde::de::IgnoredAny>,
}

/// A line sent to the node, waiting for its answer.
#[derive(Debug, Default)]
pub struct Waiting {
    /// The JSON-RPC id, when it's a request (one that wants an answer).
    rpc_id: Option<Box<RawValue>>,
    method: Option<String>,
    /// For `initialize`: the protocol version the session asked for.
    asked: Option<String>,
    /// Already answered from the cache: core's late answer only refreshes it.
    answered: bool,
}

impl Waiting {
    fn wants_answer(&self) -> bool {
        self.rpc_id.is_some()
    }

    fn is(&self, method: &str) -> bool {
        self.method.as_deref() == Some(method)
    }

    fn id_value(&self) -> Value {
        self.rpc_id.as_deref().and_then(|i| serde_json::from_str(i.get()).ok()).unwrap_or(Value::Null)
    }
}


/// The tool list core gave, as the cache keeps it: without the node's own (node_tools.rs: a call's `look`, this
/// session's alone while it's in one; VOICE-33). And whether it differs from `cached`, the list the cache had (by
/// their names, in order).
fn keep_tools(tools: &[Value], cached: Option<&Value>) -> (Value, bool) {
    let names = |t: &[Value]| t.iter().map(|t| t["name"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>();
    let cached = cached.and_then(Value::as_array).map(|c| names(c));
    let ours = |t: &Value| {
        t["name"].as_str().is_some_and(crate::node_tools::is_node_tool) || crate::agent_tools::is_served(t)
    };
    let kept: Vec<Value> = tools.iter().filter(|t| !ours(t)).cloned().collect();
    (Value::Array(kept), cached != Some(names(tools)))
}

/// A JSON-RPC error for a request core never answered.
fn rpc_error(id: Option<&RawValue>, code: i64, message: &str) -> String {
    let id: Value = id.and_then(|i| serde_json::from_str(i.get()).ok()).unwrap_or(Value::Null);
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

/// True when the body is a JSON-RPC answer (a result or core's own error), not a failure to reach it.
fn is_rpc(body: Option<&RawValue>) -> bool {
    let Some(b) = body else { return false };
    let s = b.get().trim_start();
    s.starts_with('[')
        || (s.starts_with('{') && serde_json::from_str::<HasJsonrpc>(s).is_ok_and(|h| h.jsonrpc.is_some()))
}

/// What to write to stdout for a node's answer: core's JSON-RPC answer as it is; for a request with
/// no JSON-RPC answer (core down, a refusal), an error; for a notification, nothing.
pub fn stdout_line(w: &Waiting, status: u16, body: Option<&RawValue>, error: Option<&str>) -> Option<String> {
    if is_rpc(body) {
        return body.map(|b| b.get().to_string());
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

/// The `result` of a JSON-RPC answer, when it has one.
fn rpc_result(body: Option<&RawValue>) -> Option<Value> {
    let v: Value = serde_json::from_str(body?.get()).ok()?;
    v.get("result").cloned()
}

/// `initialize` answered here: the version asked for if it's one Claude Code speaks over stdio
/// (else the newest), and core's last instructions.
pub fn local_initialize(w: &Waiting, instructions: Option<Value>) -> (String, String) {
    let version = w.asked.as_deref().filter(|v| VERSIONS.contains(v)).unwrap_or(VERSIONS[0]).to_string();
    let mut result = json!({"protocolVersion": version, "capabilities": {"tools": {"listChanged": true}},
                            "serverInfo": {"name": "message-board", "version": VERSION}});
    if let Some(Value::String(text)) = instructions {
        result["instructions"] = Value::String(text);
    }
    (json!({"jsonrpc": "2.0", "id": w.id_value(), "result": result}).to_string(), version)
}

enum FromNode {
    Line(String),
    Closed,
    /// Core hasn't answered this request in `--cache-after`.
    Late(u64),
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

struct Relay {
    socket: PathBuf,
    wait: Duration,
    cache_after: Duration,
    cache: Cache,
    headers: BTreeMap<String, String>,
    /// The session's conversation now, for `X-MB-Session` (a session the node started).
    live: Option<Live>,
    tx: mpsc::UnboundedSender<(u64, FromNode)>,
    conn: Option<Conn>,
    generation: u64,
    waiting: HashMap<u64, (u64, Waiting)>,
    next: u64,
    /// When the node was last waited for in vain: until `wait` has passed, requests don't wait again
    /// (each would hold the ones behind it), they try once and answer at once.
    gave_up: Option<Instant>,
    stdout: std::io::Stdout,
}

impl Relay {
    fn write(&mut self, line: &str) {
        let mut lock = self.stdout.lock();
        let _ = lock.write_all(line.as_bytes());
        let _ = lock.write_all(b"\n");
        let _ = lock.flush();
    }

    fn attach(&mut self, s: UnixStream) {
        self.generation += 1;
        let generation = self.generation;
        let (r, w) = s.into_split();
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(r).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send((generation, FromNode::Line(line))).is_err() {
                    return;
                }
            }
            let _ = tx.send((generation, FromNode::Closed));
        });
        self.conn = Some(Conn { w, generation });
    }

    /// An answer from the cache, for what can have one: `initialize` always, `tools/list` when core
    /// has given a list before.
    fn cached_answer(&mut self, w: &Waiting) -> Option<String> {
        if w.is("initialize") && w.wants_answer() {
            let (line, version) = local_initialize(w, self.cache.load("instructions"));
            self.headers.insert("mcp-protocol-version".into(), version);
            warn!("core didn't answer initialize: answered from the cache");
            return Some(line);
        }
        if w.is("tools/list") && w.wants_answer() {
            let tools = self.cache.load("tools").filter(Value::is_array)?;
            warn!("core didn't answer tools/list: the last list, from the cache");
            return Some(json!({"jsonrpc": "2.0", "id": w.id_value(), "result": {"tools": tools}}).to_string());
        }
        None
    }

    async fn on_stdin(&mut self, text: &str) -> Result<()> {
        let body: Box<RawValue> = match serde_json::from_str(text) {
            Ok(b) => b,
            Err(e) => {
                self.write(&rpc_error(None, -32700, &format!("parse error: {e}")));
                return Ok(());
            }
        };
        let w = match text.starts_with('{').then(|| serde_json::from_str::<Peek>(text).ok()).flatten() {
            Some(p) => Waiting {
                rpc_id: if p.method.is_some() { p.id } else { None },
                asked: p.params.and_then(|p| p.protocol_version),
                method: p.method,
                answered: false,
            },
            None => Waiting::default(), // a batch (or a response): its answer, if any, goes out as is
        };
        if w.is("ping") && w.wants_answer() {
            self.write(&json!({"jsonrpc": "2.0", "id": w.id_value(), "result": {}}).to_string());
            return Ok(());
        }
        if let Some(now) = self.live.as_mut().and_then(Live::now) {
            if self.headers.get("x-mb-session") != Some(&now) {
                debug!("the session is on conversation {now} now (/clear or /resume)");
                self.headers.insert("x-mb-session".into(), now);
            }
        }
        self.next += 1;
        let id = self.next;
        let call = SocketCallRequest {
            id: Some(socketwire::pb_value(&Value::from(id))).into(),
            headers: self.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            body: Some(body.get().to_string()),
            ..Default::default()
        };
        let out = socketwire::request(None, None, &call).to_json() + "\n";
        if self.conn.is_none() {
            match UnixStream::connect(&self.socket).await {
                Ok(s) => self.attach(s),
                Err(_) => {
                    // no node: what the cache can answer, it answers now rather than wait for one
                    if let Some(line) = self.cached_answer(&w) {
                        self.write(&line);
                        return Ok(());
                    }
                }
            }
        }
        // to the node, connecting (or reconnecting once) as needed
        let mut sent = false;
        for _ in 0..2 {
            if self.conn.is_none() {
                let patience =
                    if self.gave_up.is_some_and(|t| t.elapsed() < self.wait) { Duration::ZERO } else { self.wait };
                match connect(&self.socket, patience).await {
                    Ok(s) => {
                        self.gave_up = None;
                        self.attach(s);
                    }
                    Err(e) => {
                        warn!("can't reach the node at {}: {e}", self.socket.display());
                        self.gave_up = Some(Instant::now());
                        break;
                    }
                }
            }
            let c = self.conn.as_mut().expect("connected above");
            if c.w.write_all(out.as_bytes()).await.is_ok() {
                sent = true;
                break;
            }
            self.conn = None;
        }
        if !sent {
            if w.wants_answer() {
                let line = self.cached_answer(&w).unwrap_or_else(|| {
                    let msg = format!(
                        "The node isn't running (nothing on {}). Start it with `pointman-node run`.",
                        self.socket.display()
                    );
                    rpc_error(w.rpc_id.as_deref(), -32000, &msg)
                });
                self.write(&line);
            }
            return Ok(());
        }
        debug!("-> {} ({})", id, w.method.as_deref().unwrap_or("-"));
        if (w.is("initialize") || w.is("tools/list")) && w.wants_answer() {
            let (tx, after) = (self.tx.clone(), self.cache_after);
            tokio::spawn(async move {
                tokio::time::sleep(after).await;
                let _ = tx.send((0, FromNode::Late(id)));
            });
        }
        let generation = self.conn.as_ref().map_or(0, |c| c.generation);
        self.waiting.insert(id, (generation, w));
        Ok(())
    }

    fn on_node(&mut self, gen: u64, msg: FromNode) {
        match msg {
            FromNode::Line(line) => {
                let reply: SocketCallAnswer = match socketwire::read(&line) {
                    Ok(r) => r,
                    Err(e) => {
                        warn!("a line from the node that isn't an answer ({e})");
                        return;
                    }
                };
                let id = reply.id.as_option().map(socketwire::json_of).and_then(|id| id.as_u64());
                let Some((_, w)) = id.and_then(|id| self.waiting.remove(&id)) else { return };
                let raw = reply
                    .body
                    .as_deref()
                    .filter(|b| *b != "null")
                    .and_then(|b| RawValue::from_string(b.to_string()).ok());
                let body = raw.as_deref();
                if let Some(result) = rpc_result(body) {
                    // core's answer: kept for a session that starts when core can't be reached
                    if w.is("initialize") {
                        if let Some(text) = result.get("instructions").filter(|t| t.is_string()) {
                            self.cache.save("instructions", text);
                        }
                        // the version core and the session agreed on goes with every request after it
                        if let (false, Some(v)) = (w.answered, result["protocolVersion"].as_str()) {
                            self.headers.insert("mcp-protocol-version".into(), v.to_string());
                        }
                    } else if w.is("tools/list") {
                        if let Some(tools) = result.get("tools").and_then(Value::as_array) {
                            let (kept, differs) = keep_tools(tools, self.cache.load("tools").as_ref());
                            self.cache.save("tools", &kept);
                            // answered from the cache before core's came: the session asks again when they differ
                            if w.answered && differs {
                                self.write(&json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}).to_string());
                            }
                        }
                    }
                }
                if w.answered {
                    return;
                }
                let line = if is_rpc(body) { None } else { self.cached_answer(&w) };
                if let Some(out) = line.or_else(|| stdout_line(&w, reply.status as u16, body, reply.error.as_deref())) {
                    self.write(&out);
                }
            }
            FromNode::Closed => {
                // the node went away: what was waiting on that connection gets no answer from it
                if self.conn.as_ref().is_some_and(|c| c.generation == gen) {
                    self.conn = None;
                }
                let lost: Vec<u64> = self.waiting.iter().filter(|(_, (g, _))| *g == gen).map(|(k, _)| *k).collect();
                for k in lost {
                    let (_, w) = self.waiting.remove(&k).expect("listed above");
                    if w.answered || !w.wants_answer() {
                        continue;
                    }
                    let line = self.cached_answer(&w).unwrap_or_else(|| {
                        let msg = "The node stopped before the answer came. It may or may not have been done: \
                                   check before trying again.";
                        rpc_error(w.rpc_id.as_deref(), -32000, msg)
                    });
                    self.write(&line);
                }
            }
            FromNode::Late(id) => {
                let Some((g, w)) = self.waiting.remove(&id) else { return };
                let mut w = w;
                if !w.answered {
                    if let Some(line) = self.cached_answer(&w) {
                        self.write(&line);
                        w.answered = true;
                    }
                }
                self.waiting.insert(id, (g, w));
            }
        }
    }

    /// Done once stdin has closed and nothing is still owed an answer.
    fn owes_nothing(&self) -> bool {
        self.waiting.values().all(|(_, w)| w.answered)
    }
}

pub async fn run(socket: PathBuf, wait: Duration, cache_after: Duration) -> Result<()> {
    let (tx, mut from_node) = mpsc::unbounded_channel::<(u64, FromNode)>();
    let mut relay = Relay {
        socket,
        wait,
        cache_after,
        cache: Cache::from_env(),
        headers: base_headers(),
        live: Live::find(),
        tx,
        conn: None,
        generation: 0,
        waiting: HashMap::new(),
        next: 0,
        gave_up: None,
        stdout: std::io::stdout(),
    };
    // connect at once, so the first request doesn't pay for it (a node that isn't up yet is
    // waited for when the first request comes)
    if let Ok(s) = UnixStream::connect(&relay.socket).await {
        relay.attach(s);
    }
    let mut stdin = BufReader::new(tokio::io::stdin()).lines();
    let mut stdin_open = true;
    loop {
        if !stdin_open && relay.owes_nothing() {
            break;
        }
        tokio::select! {
            line = stdin.next_line(), if stdin_open => match line {
                Ok(Some(l)) if l.trim().is_empty() => {}
                Ok(Some(l)) => relay.on_stdin(l.trim()).await?,
                Ok(None) | Err(_) => stdin_open = false,
            },
            Some((gen, msg)) = from_node.recv() => relay.on_node(gen, msg),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(s: &str) -> Box<RawValue> {
        RawValue::from_string(s.to_string()).unwrap()
    }

    fn request(id: &str) -> Waiting {
        Waiting { rpc_id: Some(raw(id)), method: Some("tools/call".into()), ..Waiting::default() }
    }

    #[tokio::test]
    async fn the_session_id_follows_the_conversation_claude_code_is_on() {
        let d = std::env::temp_dir().join(format!("mbn-relay-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let mut live = Live { registry: d.clone(), pid: 4242, looked: None };
        assert_eq!(live.now(), None, "no registry entry: the id it was started with stays");
        let entry =
            |id: &str| std::fs::write(d.join("4242.json"), format!(r#"{{"pid":4242,"sessionId":"{id}"}}"#)).unwrap();
        entry("old-id");
        assert_eq!(live.now(), None, "looked a moment ago");
        live.looked = None;
        assert_eq!(live.now().as_deref(), Some("old-id"));
        // after /clear: another conversation in the same process
        entry("new-id");
        live.looked = Some(Instant::now() - Duration::from_secs(2));
        assert_eq!(live.now().as_deref(), Some("new-id"));
        std::fs::remove_dir_all(&d).ok();
    }

    /// A session in a call lists the node's `look` after core's tools; the cache never keeps it, and a session answered
    /// from the cache first is told the list changed when core's comes.
    #[test]
    fn the_cache_never_keeps_a_call_s_look() {
        let tools = [json!({"name": "create_post"}), json!({"name": "look"})];
        let (kept, differs) = keep_tools(&tools, Some(&json!([{"name": "create_post"}])));
        assert_eq!((kept, differs), (json!([{"name": "create_post"}]), true));
        let (kept, differs) = keep_tools(&tools[..1], Some(&json!([{"name": "create_post"}])));
        assert_eq!((kept, differs), (json!([{"name": "create_post"}]), false));
        assert!(keep_tools(&tools[..1], None).1, "nothing cached: differs");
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
        let n = Waiting { method: Some("notifications/initialized".into()), ..Waiting::default() };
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
    fn results_are_found() {
        let b = raw(r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-06-18","instructions":"hi"}}"#);
        assert_eq!(rpc_result(Some(&b)).unwrap()["instructions"], "hi");
        assert_eq!(rpc_result(Some(&raw(r#"{"jsonrpc":"2.0","id":1,"error":{}}"#))), None);
        assert_eq!(rpc_result(None), None);
    }

    #[test]
    fn initialize_answered_here() {
        let w = Waiting {
            rpc_id: Some(raw("0")),
            method: Some("initialize".into()),
            asked: Some("2025-06-18".into()),
            answered: false,
        };
        let (line, v) = local_initialize(&w, Some(json!("Use the board.")));
        let got: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v, "2025-06-18");
        assert_eq!(got["id"], 0);
        assert_eq!(got["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(got["result"]["instructions"], "Use the board.");
        assert_eq!(got["result"]["serverInfo"]["name"], "message-board");
        // a version Claude Code doesn't speak over stdio gets the newest; no cache, no instructions
        let w = Waiting { asked: Some("2099-01-01".into()), ..w };
        let (line, v) = local_initialize(&w, None);
        assert_eq!(v, VERSIONS[0]);
        assert!(serde_json::from_str::<Value>(&line).unwrap()["result"].get("instructions").is_none());
    }

    #[test]
    fn the_cache_keeps_mb_mcps_files() {
        let dir = std::env::temp_dir().join(format!("pointman-node-cache-{}", std::process::id()));
        let c = Cache { dir: dir.join("sub") };
        assert_eq!(c.load("tools"), None);
        c.save("tools", &json!([{"name": "create_post"}]));
        c.save("instructions", &json!("Use the board."));
        assert_eq!(c.load("tools"), Some(json!([{"name": "create_post"}])));
        // the same files and format as mb mcp's: mcp-<name>.json holding the JSON value
        assert_eq!(std::fs::read_to_string(dir.join("sub/mcp-instructions.json")).unwrap(), r#""Use the board.""#);
        let leftovers: Vec<_> = std::fs::read_dir(dir.join("sub")).unwrap().filter_map(|e| e.ok()).collect();
        assert_eq!(leftovers.len(), 2, "no temporary files left");
        std::fs::remove_dir_all(dir).ok();
    }
}
