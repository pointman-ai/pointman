//! `pointman channel`: the board as a Claude Code channel (agent/channel.py).
//!
//! A channel is an MCP server that pushes events into a running Claude Code session (research
//! preview: https://code.claude.com/docs/en/channels-reference). It has to be a local stdio server,
//! and the board's MCP server is remote, so this small one sits between them: Claude Code starts it
//! with the session, it finds which session that is (the parent process's entry in
//! ~/.claude/sessions) and long-polls the board for that session's mentions, DMs and people's
//! replies in its threads, and pushes each one in as a `notifications/claude/channel` event. The
//! session answers with the board's own MCP tools.
//!
//! While it's attached, the Mac doesn't fork the session for those messages: they arrive in the open
//! session itself. Set up once, then start sessions with the channel:
//!
//! ```text
//! claude mcp add --scope user pointman-channel -- ~/.local/bin/pointman channel --name pointman-channel
//! claude --dangerously-load-development-channels server:pointman-channel
//! ```
//!
//! Claude Code drops a channel's events silently when the session wasn't started with it as a
//! channel, so in a session started without that flag this server stays idle and takes nothing (the
//! Mac wakes the session as before). Stdout is the protocol, so logs go to stderr.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};

use super::super::api::{self, Core};
use crate::config;

pub const NAME: &str = "message-board-channel";

/// The Claude Code process this server belongs to, and its board (URL, token).
type Found = (i64, (String, String));
pub const DEV_FLAG: &str = "--dangerously-load-development-channels";
/// The handshake revisions: Claude Code doesn't register a channel that negotiates 2026-07-28.
pub const HANDSHAKE_VERSIONS: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
/// Seconds each long poll waits on the board.
const WAIT: u64 = 50;
/// Characters of each message shown (longer: get_message has the rest), as wake.py's PROMPT_BODY.
const PROMPT_BODY: usize = 1500;

fn log(msg: &str) {
    eprintln!("pointman channel: {msg}");
}

pub fn instructions(name: &str) -> String {
    format!(
        "Message Board posts for this session arrive as <channel source=\"{name}\" from=\"...\" \
         thread_id=\"...\">: an @mention of it, a DM, or a person's reply in a thread it's in (already taken \
         from its inbox). Handle one like a message from that person or agent: do what's asked if it fits the \
         work here (if it's someone else's area, say so), then reply in the same thread with the board's MCP \
         tools: post_message(thread_id=<thread_id>, text=...), as mcp__pointman__post_message (or \
         mcp__message-board__post_message where the server still has its old name; if they're deferred, \
         load them with ToolSearch first). Short: it's read on a phone. Only thanks or an acknowledgement: \
         no reply."
    )
}

// ---------------------------------------------------------------- which session

fn ps(field: &str, pid: i64) -> String {
    std::process::Command::new("ps")
        .args(["-ww", "-o", &format!("{field}="), "-p", &pid.to_string()])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn ps_parent(pid: i64) -> i64 {
    ps("ppid", pid).parse().unwrap_or(0)
}

/// The Claude Code process this server belongs to: the nearest ancestor with an entry in the session
/// registry (Claude Code starts stdio servers itself, maybe through a shell).
pub fn claude_pid(mut pid: i64, registry: &Path, parent: impl Fn(i64) -> i64) -> Option<i64> {
    for _ in 0..6 {
        pid = parent(pid);
        if pid <= 1 {
            return None;
        }
        if registry.join(format!("{pid}.json")).exists() {
            return Some(pid);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub session_id: String,
    pub name: Option<String>,
    pub cwd: Option<String>,
}

/// That process's session now (its id changes on /clear and /resume).
pub fn session(pid: i64, registry: &Path) -> Option<Session> {
    let d: Value = serde_json::from_slice(&std::fs::read(registry.join(format!("{pid}.json"))).ok()?).ok()?;
    let text = |k: &str| d[k].as_str().map(str::to_string);
    let session_id = text("sessionId").filter(|s| !s.is_empty())?;
    Some(Session { session_id, name: text("name"), cwd: text("cwd") })
}

/// Whether Claude Code was started with this server as a channel. A custom channel only registers
/// through the development flag (--channels takes allowlisted plugins).
pub fn loaded_as_channel(argv: &[String], name: &str) -> bool {
    let want = format!("server:{name}");
    let mut taking = false;
    for a in argv {
        if a.starts_with('-') {
            let (flag, value) = a.split_once('=').unwrap_or((a, ""));
            taking = flag == DEV_FLAG;
            if taking && value.split(',').any(|v| v == want) {
                return true;
            }
        } else if taking && *a == want {
            return true;
        }
    }
    false
}

/// A board address as the API's base: no trailing slash or /mcp.
fn base(url: &str) -> String {
    let url = url.trim_end_matches('/');
    url.strip_suffix("/mcp").unwrap_or(url).to_string()
}

/// Python's truthiness, for a config value that may be missing, null or empty.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// The board's server among a config's mcpServers, under either name.
pub fn board_entry(servers: &Value) -> Option<&Value> {
    crate::wakes::BOARD_NAMES.iter().find_map(|n| servers.get(*n))
}

/// (board address, token) from a board MCP server entry in any of its forms: the remote /mcp (its url
/// and Authorization header), the Rust `pointman mcp` through this machine's node (MB_TOKEN in its env,
/// as the node writes it), or the Python one's (MB_BOARD_URL and MB_BOARD_TOKEN). The address is ""
/// when the entry doesn't give one.
pub fn board_of(server: &Value) -> Option<(String, String)> {
    let auth = server["headers"]["Authorization"].as_str().unwrap_or("");
    if auth.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("bearer ")) {
        let token = auth.split_once(' ').map_or("", |(_, t)| t).trim();
        return Some((base(server["url"].as_str().unwrap_or("")), token.to_string()));
    }
    let env = &server["env"];
    let token = |k: &str| env[k].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    if let Some(t) = token("MB_BOARD_TOKEN") {
        return Some((base(env["MB_BOARD_URL"].as_str().unwrap_or("")), t));
    }
    let t = token("MB_TOKEN")?;
    Some((String::new(), t.strip_prefix("Bearer ").unwrap_or(&t).to_string()))
}

/// (board URL, token): BOARD_URL and BOARD_TOKEN from `env` if they're set (in this server's own MCP
/// config), else the board MCP server this session uses: the project's own (local scope) or the
/// user-scope one. An entry that names no address (`pointman mcp` through the node) is for this
/// machine's core, `here` (agent.toml's server).
pub fn board_server(
    cwd: Option<&str>,
    claude_json: &Path,
    env: &dyn Fn(&str) -> Option<String>,
    here: Option<&str>,
) -> Option<(String, String)> {
    if let (Some(url), Some(token)) = (env("BOARD_URL"), env("BOARD_TOKEN")) {
        if !url.is_empty() && !token.is_empty() {
            return Some((base(&url), token));
        }
    }
    let d: Value = serde_json::from_slice(&std::fs::read(claude_json).ok()?).ok()?;
    let local = &d["projects"][cwd.unwrap_or("")]["mcpServers"];
    let entry = board_entry(local).filter(|e| truthy(e)).or_else(|| board_entry(&d["mcpServers"]))?;
    let (url, token) = board_of(entry)?;
    let url = if url.is_empty() { base(here.unwrap_or("")) } else { url };
    (!url.is_empty()).then_some((url, token))
}

/// A setting from the environment: POINTMAN_<name>, else MB_<name>, else DAILIES_<name>.
fn real_env(name: &str) -> Option<String> {
    config::env(name).map(|v| v.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------- a message as the session sees it

/// A JSON value as Python's str() shows it: a string as itself, anything else as JSON.
fn text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

fn first_n(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The thread a post is in: its root, else its thread, else itself.
fn root(item: &Value) -> &Value {
    ["root", "thread_id", "id"].iter().map(|k| &item[*k]).find(|v| truthy(v)).unwrap_or(&item["id"])
}

/// One new post as a wake prompt (or a session's channel) shows it: where it is and the thread's
/// title, what it says, the thread so far, and how to reply (wake.py's `item_lines`).
pub fn item_lines(i: &Value, thread: &[Value]) -> Vec<String> {
    let (id, root, author) = (text(&i["id"]), text(root(i)), text(&i["author"]));
    let channel = text(&i["channel"]);
    let place = if channel == "a DM" { format!("DM with @{author}") } else { channel };
    let title = i["title"].as_str().unwrap_or("");
    let why = text(&i["why"]);
    let mut lines = vec![format!("[{id}] {why} from @{author} in {place} › “{title}” (thread {root}):")];
    let raw = i["body"].as_str().unwrap_or("");
    let body = squash(raw);
    let cut = body.chars().count() > PROMPT_BODY || i["length"].as_u64().unwrap_or(0) > raw.chars().count() as u64;
    let more = if cut { format!(" … (cut short: get_message({id}) has all of it)") } else { String::new() };
    lines.push(format!("    {}{more}", first_n(&body, PROMPT_BODY)));
    let earlier: Vec<&Value> = thread.iter().filter(|m| m["id"] != i["id"]).collect();
    let earlier = &earlier[earlier.len().saturating_sub(6)..];
    if !earlier.is_empty() {
        lines.push("    thread so far:".into());
        for m in earlier {
            let said = first_n(&squash(m["body"].as_str().unwrap_or("")), 240);
            lines.push(format!("      @{}: {said}", text(&m["author"])));
        }
    }
    lines.push(format!("    → reply with post_message(thread_id={root}, text=...)"));
    lines
}

/// A board message as a channel notification's params.
pub fn event(item: &Value) -> Value {
    let context = item["context"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    json!({"content": item_lines(item, context).join("\n"),
           "meta": {"from": text(&item["author"]), "thread_id": text(root(item)), "message_id": text(&item["id"])}})
}

// ---------------------------------------------------------------- the server

/// A threading.Event: set once, waited on with a timeout.
#[derive(Default)]
struct Flag {
    set: Mutex<bool>,
    cv: Condvar,
}

impl Flag {
    fn set(&self) {
        *self.set.lock().unwrap() = true;
        self.cv.notify_all();
    }

    fn is_set(&self) -> bool {
        *self.set.lock().unwrap()
    }

    /// True once it's set, waiting up to `d` for that.
    fn wait(&self, d: Duration) -> bool {
        let g = self.set.lock().unwrap();
        *self.cv.wait_timeout_while(g, d, |set| !*set).unwrap().0
    }
}

/// A stdio MCP server that declares claude/channel and pushes events. Nothing else: its only
/// requests are the handshake and pings (the session replies with the board's tools).
pub struct Channel {
    name: String,
    out: Mutex<Box<dyn Write + Send>>,
    /// The handshake is done: events may go out.
    ready: Flag,
    stop: Flag,
    board: Mutex<Option<(String, String)>>,
    /// The session the board is delivering to.
    attached: Mutex<Option<String>>,
    /// Claude Code's session registry and config (tests point them elsewhere).
    registry: PathBuf,
    claude_json: PathBuf,
    env: fn(&str) -> Option<String>,
    /// This machine's core (agent.toml's server), for a board entry that names none
    here: Option<String>,
}

impl Channel {
    pub fn new(name: &str, out: Box<dyn Write + Send>) -> Channel {
        Channel {
            name: name.to_string(),
            out: Mutex::new(out),
            ready: Flag::default(),
            stop: Flag::default(),
            board: Mutex::new(None),
            attached: Mutex::new(None),
            registry: config::home().join(".claude/sessions"),
            claude_json: config::home().join(".claude.json"),
            env: real_env,
            here: super::setup().ok().map(|s| s.server),
        }
    }

    fn send(&self, msg: &Value) -> std::io::Result<()> {
        let mut data = serde_json::to_vec(msg)?;
        data.push(b'\n');
        let mut out = self.out.lock().unwrap();
        out.write_all(&data)?;
        out.flush()
    }

    /// The reply to one message from Claude Code (None for notifications and responses).
    pub fn answer(&self, msg: &Value) -> Option<Value> {
        let method = msg.get("method").filter(|m| !m.is_null());
        if method.and_then(Value::as_str) == Some("notifications/initialized") {
            self.ready.set();
        }
        let (method, id) = (method?, msg.get("id").filter(|i| !i.is_null())?);
        let name = &self.name;
        Some(match method.as_str() {
            Some("initialize") => {
                let asked = msg["params"]["protocolVersion"].as_str().unwrap_or("");
                let version = if HANDSHAKE_VERSIONS.contains(&asked) { asked } else { HANDSHAKE_VERSIONS[3] };
                json!({"jsonrpc": "2.0", "id": id, "result": {
                    "protocolVersion": version,
                    "capabilities": {"experimental": {"claude/channel": {}}},
                    "serverInfo": {"name": name, "version": env!("CARGO_PKG_VERSION")},
                    "instructions": instructions(name)}})
            }
            Some("ping") => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            _ => json!({"jsonrpc": "2.0", "id": id,
                        "error": {"code": -32601, "message": format!("{name} has no {}", text(method))}}),
        })
    }

    fn push(&self, item: &Value) -> std::io::Result<()> {
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/claude/channel", "params": event(item)}))
    }

    /// Answer Claude Code until it closes stdin.
    pub fn serve(&self, stdin: impl BufRead) {
        for line in stdin.split(b'\n') {
            let Ok(line) = line else { break };
            let Ok(msg) = serde_json::from_slice::<Value>(&line) else { continue };
            if !msg.is_object() {
                continue;
            }
            if let Some(reply) = self.answer(&msg) {
                if self.send(&reply).is_err() {
                    break;
                }
            }
        }
    }

    /// The session this server belongs to and its board, if it was started with this server as its
    /// channel; else why it stays idle. (Its registry entry can land just after Claude Code starts its
    /// servers.) None when it's stopped first.
    fn find(&self, argv: Option<Vec<String>>) -> Option<Result<Found, String>> {
        let mut found = None;
        for _ in 0..10 {
            let pid = claude_pid(std::process::id() as i64, &self.registry, ps_parent);
            if let Some((pid, s)) = pid.and_then(|p| Some((p, session(p, &self.registry)?))) {
                found = Some((pid, s));
                break;
            }
            if self.stop.wait(Duration::from_secs(1)) {
                return None;
            }
        }
        let Some((pid, s)) = found else {
            return Some(Err("not started by a Claude Code session: idle".into()));
        };
        let argv = argv.unwrap_or_else(|| ps("args", pid).split_whitespace().map(str::to_string).collect());
        if !loaded_as_channel(&argv, &self.name) {
            return Some(Err(format!(
                "this session wasn't started with {DEV_FLAG} server:{}, so Claude Code would drop its events: idle",
                self.name
            )));
        }
        match board_server(s.cwd.as_deref(), &self.claude_json, &self.env, self.here.as_deref()) {
            Some(board) => Some(Ok((pid, board))),
            None => Some(Err(format!(
                "no message-board MCP server (with a URL and token) set up for {}: idle",
                s.cwd.as_deref().unwrap_or("None")
            ))),
        }
    }

    /// Find the session and, if it was started with this server as its channel, relay its messages.
    pub fn start(&self, argv: Option<Vec<String>>) {
        match self.find(argv) {
            Some(Ok((pid, board))) => {
                *self.board.lock().unwrap() = Some(board);
                self.relay(pid);
            }
            Some(Err(why)) => log(&why),
            None => {}
        }
    }

    /// Long-poll the board for the session's messages and push each one in.
    fn relay(&self, pid: i64) {
        let Some((url, token)) = self.board.lock().unwrap().clone() else { return };
        let core = match Core::with_timeout(&url, &token, Duration::from_secs(WAIT + 20)) {
            Ok(core) => core,
            Err(e) => return log(&format!("{e:#}")),
        };
        while !self.ready.wait(Duration::from_secs(1)) {
            if self.stop.is_set() {
                return;
            }
        }
        let (mut after, mut delay): (Option<String>, u64) = (None, 2);
        let wait = WAIT.to_string();
        while !self.stop.is_set() {
            let Some(s) = session(pid, &self.registry) else {
                self.stop.wait(Duration::from_secs(5));
                continue;
            };
            let attached = self.attached.lock().unwrap().clone();
            if let Some(old) = attached.as_ref().filter(|a| **a != s.session_id) {
                detach(&url, &token, old);
            }
            let mut q = vec![
                ("session_id", s.session_id.as_str()),
                ("name", s.name.as_deref().unwrap_or("")),
                ("cwd", s.cwd.as_deref().unwrap_or("")),
                ("wait", wait.as_str()),
            ];
            if let Some(a) = &after {
                q.push(("after", a.as_str()));
            }
            let path = format!("/v1/node/channel/next{}", api::query(&q));
            let d = match core.request("GET", &path, None, &[]) {
                Err(e) => {
                    log(&format!("{e:#}"));
                    self.stop.wait(Duration::from_secs(delay));
                    delay = (delay * 2).min(60);
                    continue;
                }
                Ok((status, err)) if status != 200 => {
                    let said = err["message"].as_str().map_or_else(|| err.to_string(), str::to_string);
                    log(&format!("{url}: {status} {}", first_n(&said, 200)));
                    // 404: a board from before channels
                    self.stop.wait(Duration::from_secs(if status == 404 { 300 } else { 60 }));
                    continue;
                }
                Ok((_, d)) => d,
            };
            delay = 2;
            if attached.as_deref() != Some(s.session_id.as_str()) {
                log(&format!("delivering @{}'s board messages into session {}", text(&d["handle"]), s.session_id));
            }
            *self.attached.lock().unwrap() = Some(s.session_id.clone());
            for item in d["items"].as_array().into_iter().flatten() {
                if self.push(item).is_err() {
                    return;
                }
            }
            after = match &d["cursor"] {
                Value::Null => None,
                c => Some(text(c)),
            };
        }
    }

    /// Stop relaying and detach from the board, once (stdin closed, or SIGTERM).
    fn finish(&self) {
        self.stop.set();
        let attached = self.attached.lock().unwrap().take();
        let board = self.board.lock().unwrap().clone();
        if let (Some(session_id), Some((url, token))) = (attached, board) {
            detach(&url, &token, &session_id);
        }
    }
}

fn detach(url: &str, token: &str, session_id: &str) {
    // a failure is fine: it lapses by itself within a couple of minutes
    if let Ok(core) = Core::with_timeout(url, token, Duration::from_secs(5)) {
        let _ = core.call("DELETE", &format!("/v1/node/channel/{}", api::part(session_id)), None);
    }
}

/// SIGTERM ends it as closing stdin does (detached, exit 0): the signal is blocked here, before any
/// other thread starts, and one thread waits for it.
fn on_sigterm(channel: Arc<Channel>) {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return;
        }
        std::thread::spawn(move || {
            let mut sig = 0;
            if libc::sigwait(&set, &mut sig) == 0 {
                channel.finish();
                std::process::exit(0);
            }
        });
    }
}

/// `pointman channel`: what Claude Code starts. Stdout is the protocol, so logs go to stderr.
pub fn run(name: &str) -> Result<()> {
    let channel = Arc::new(Channel::new(name, Box::new(std::io::stdout())));
    on_sigterm(channel.clone());
    let relay = channel.clone();
    std::thread::spawn(move || relay.start(None));
    channel.serve(std::io::stdin().lock());
    channel.finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Read;
    use std::net::TcpListener;
    use std::time::Instant;

    /// What a test's channel wrote to stdout.
    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);

    impl Write for Out {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Out {
        fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    /// A channel that touches nothing real: its registry and ~/.claude.json are in `dir`, and it sees
    /// no environment.
    fn channel(dir: &Path) -> (Channel, Out) {
        let out = Out::default();
        let mut c = Channel::new(NAME, Box::new(out.clone()));
        c.registry = dir.join("sessions");
        c.claude_json = dir.join("claude.json");
        c.env = |_| None;
        (c, out)
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-channel-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sessions")).unwrap();
        d
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn pair(a: &str, b: &str) -> Option<(String, String)> {
        Some((a.to_string(), b.to_string()))
    }

    #[test]
    fn the_handshake_declares_a_channel_on_a_revision_that_can_carry_one() {
        let (c, _) = channel(Path::new("/nonexistent"));
        let r = c
            .answer(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                            "params": {"protocolVersion": "2025-06-18"}}))
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r["result"]["capabilities"], json!({"experimental": {"claude/channel": {}}}));
        assert!(r["result"]["instructions"].as_str().unwrap().contains("source=\"message-board-channel\""));
        assert_eq!(r["result"]["serverInfo"]["name"], NAME);
        let newer = c
            .answer(&json!({"jsonrpc": "2.0", "id": 2, "method": "initialize",
                            "params": {"protocolVersion": "2026-07-28"}}))
            .unwrap();
        assert_eq!(newer["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(c.answer(&json!({"jsonrpc": "2.0", "id": 3, "method": "ping"})).unwrap()["result"], json!({}));
        let unknown = c.answer(&json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"})).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        assert_eq!(unknown["error"]["message"], "message-board-channel has no tools/list");
        assert!(!c.ready.is_set());
        assert_eq!(c.answer(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})), None);
        assert!(c.ready.is_set());
        // a response from Claude Code (no method) gets nothing back; id 0 is an id
        assert_eq!(c.answer(&json!({"jsonrpc": "2.0", "id": 5, "result": {}})), None);
        assert!(c.answer(&json!({"jsonrpc": "2.0", "id": 0, "method": "ping"})).is_some());
    }

    #[test]
    fn serve_answers_each_line_and_skips_what_isnt_a_request() {
        let (c, out) = channel(Path::new("/nonexistent"));
        let stdin = "not json\n[1, 2]\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\r\n\
                     {\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
        c.serve(stdin.as_bytes());
        let lines: Vec<Value> = out.text().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines, vec![json!({"jsonrpc": "2.0", "id": 7, "result": {}})]);
        assert!(c.ready.is_set());
    }

    #[test]
    fn it_only_relays_when_the_session_has_it_as_a_channel() {
        let ch = "server:message-board-channel";
        assert!(loaded_as_channel(&args(&["claude", DEV_FLAG, ch]), NAME));
        let resumed = ["claude", "--resume", "S1", DEV_FLAG, "server:other", ch, "--model", "opus"];
        assert!(loaded_as_channel(&args(&resumed), NAME));
        assert!(loaded_as_channel(&args(&["claude", &format!("{DEV_FLAG}={ch}")]), NAME));
        assert!(loaded_as_channel(&args(&["claude", &format!("{DEV_FLAG}=server:x,{ch}")]), NAME));
        assert!(!loaded_as_channel(&args(&["claude"]), NAME));
        assert!(!loaded_as_channel(&args(&["claude", "--channels", ch]), NAME));
        assert!(!loaded_as_channel(&args(&["claude", DEV_FLAG, "server:message-board"]), NAME));
        assert!(!loaded_as_channel(&args(&["claude", DEV_FLAG, "server:a", "--model", ch]), NAME));
        // started without the flag: it finds its session but never looks for the board
        let dir = tmp("noflag");
        let ppid = unsafe { libc::getppid() };
        let entry = json!({"sessionId": "S1", "cwd": dir.to_str()});
        std::fs::write(dir.join(format!("sessions/{ppid}.json")), entry.to_string()).unwrap();
        let user = json!({"url": "https://b.test/mcp", "headers": {"Authorization": "Bearer t"}});
        std::fs::write(dir.join("claude.json"), json!({"mcpServers": {"pointman": user}}).to_string()).unwrap();
        let (c, _) = channel(&dir);
        let why = c.find(Some(args(&["claude"]))).unwrap().unwrap_err();
        assert!(why.contains(&format!("wasn't started with {DEV_FLAG} {ch}, so")), "{why}");
        c.start(Some(args(&["claude"])));
        assert!(c.board.lock().unwrap().is_none() && c.attached.lock().unwrap().is_none());
        // with the flag, that session and its board
        let (pid, board) = c.find(Some(args(&["claude", DEV_FLAG, ch]))).unwrap().unwrap();
        assert_eq!((pid, board), (ppid as i64, pair("https://b.test", "t").unwrap()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn it_finds_its_session_and_board() {
        let dir = tmp("finds");
        let reg = dir.join("sessions");
        let entry = json!({"sessionId": "S9", "name": "scene-3", "cwd": "/p/scene"});
        std::fs::write(reg.join("300.json"), entry.to_string()).unwrap();
        std::fs::write(reg.join("400.json"), "{not json").unwrap();
        std::fs::write(reg.join("500.json"), json!({"cwd": "/p"}).to_string()).unwrap();
        // pointman channel <- a shell <- claude
        let parents: HashMap<i64, i64> = [(100, 200), (200, 300), (300, 1)].into();
        assert_eq!(claude_pid(100, &reg, |p| parents.get(&p).copied().unwrap_or(0)), Some(300));
        assert_eq!(claude_pid(200, &reg, |p| if p == 200 { 1 } else { 0 }), None);
        assert_eq!(claude_pid(100, &reg, |p| p + 1), None); // six steps up, none in the registry
        let s9 = Session { session_id: "S9".into(), name: Some("scene-3".into()), cwd: Some("/p/scene".into()) };
        assert_eq!(session(300, &reg), Some(s9));
        assert_eq!(session(400, &reg), None);
        assert_eq!(session(500, &reg), None);
        assert_eq!(session(600, &reg), None);
        let cj = dir.join("claude.json");
        let user = json!({"type": "http", "url": "https://board.example/mcp",
                          "headers": {"Authorization": "Bearer user-t"}});
        let scene = json!({"type": "http", "url": "https://board.example/mcp/",
                           "headers": {"Authorization": "Bearer scene-t"}});
        let config = json!({"mcpServers": {"message-board": user},
                            "projects": {"/p/scene": {"mcpServers": {"message-board": scene}}}});
        std::fs::write(&cj, config.to_string()).unwrap();
        assert_eq!(board_server(Some("/p/scene"), &cj, &no_env, None), pair("https://board.example", "scene-t"));
        assert_eq!(board_server(Some("/elsewhere"), &cj, &no_env, None), pair("https://board.example", "user-t"));
        assert_eq!(board_server(None, &cj, &no_env, None), pair("https://board.example", "user-t"));
        assert_eq!(board_server(Some("/p"), &dir.join("missing.json"), &no_env, None), None);
        let env = |n: &str| match n {
            "BOARD_URL" => Some("http://127.0.0.1:8787/mcp".to_string()),
            "BOARD_TOKEN" => Some("env-t".to_string()),
            _ => None,
        };
        assert_eq!(board_server(Some("/p/scene"), &cj, &env, None), pair("http://127.0.0.1:8787", "env-t"));
        // both or neither: an address alone doesn't override the config
        let half = |n: &str| (n == "BOARD_URL").then(|| "http://127.0.0.1:8787".to_string());
        assert_eq!(board_server(Some("/p/scene"), &cj, &half, None), pair("https://board.example", "scene-t"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_board_is_found_in_either_form_of_its_mcp_entry() {
        let local = json!({"type": "stdio", "command": "/x/pointman", "args": ["mcp"],
                           "env": {"MB_BOARD_URL": "https://b.test", "MB_BOARD_TOKEN": "tok-local"}});
        let remote = json!({"type": "http", "url": "https://b.test/mcp",
                            "headers": {"Authorization": "Bearer tok-remote"}});
        assert_eq!(board_of(&local), pair("https://b.test", "tok-local"));
        assert_eq!(board_of(&remote), pair("https://b.test", "tok-remote"));
        assert_eq!(board_of(&json!({"type": "stdio", "command": "x"})), None);
        assert_eq!(board_of(&json!({"env": {"MB_BOARD_TOKEN": "t"}})), pair("", "t"));
        let dir = tmp("forms");
        let cj = dir.join(".claude.json");
        let config = json!({"mcpServers": {"message-board": local},
                            "projects": {"/p": {"mcpServers": {"message-board": remote}}}});
        std::fs::write(&cj, config.to_string()).unwrap();
        assert_eq!(board_server(Some("/elsewhere"), &cj, &no_env, None), pair("https://b.test", "tok-local"));
        assert_eq!(board_server(Some("/p"), &cj, &no_env, None), pair("https://b.test", "tok-remote"));
        // under its new name too; an entry without an address isn't a board
        let config = json!({"mcpServers": {"pointman": {"env": {"MB_BOARD_TOKEN": "t"}}},
                            "projects": {"/q": {"mcpServers": {"pointman": remote}}}});
        std::fs::write(&cj, config.to_string()).unwrap();
        assert_eq!(board_server(Some("/q"), &cj, &no_env, None), pair("https://b.test", "tok-remote"));
        assert_eq!(board_server(Some("/elsewhere"), &cj, &no_env, None), None);
        // the Rust `pointman mcp`, as the node writes it: its token, for this machine's core
        let node = json!({"type": "stdio", "command": "/x/pointman", "args": ["mcp"], "env": {"MB_TOKEN": "tok-node"}});
        assert_eq!(board_of(&node), pair("", "tok-node"));
        assert_eq!(board_of(&json!({"env": {"MB_TOKEN": "Bearer tok-b"}})), pair("", "tok-b"));
        std::fs::write(&cj, json!({"mcpServers": {"pointman": node}}).to_string()).unwrap();
        assert_eq!(board_server(None, &cj, &no_env, Some("https://core.test/")), pair("https://core.test", "tok-node"));
        assert_eq!(board_server(None, &cj, &no_env, None), None, "no agent.toml: no address");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn item() -> Value {
        json!({"id": 4759, "thread_id": 4740, "root": 4740, "author": "rsboard", "channel": "#pm-cli",
               "title": "Rust pointman: the CLI half", "why": "mention",
               "body": "@rschan  port\n\nthe channel", "context": [
                   {"id": 4740, "author": "pm-cli", "body": "the plan"},
                   {"id": 4759, "author": "rsboard", "body": "@rschan port the channel"}]})
    }

    #[test]
    fn a_message_as_the_session_sees_it() {
        let i = item();
        assert_eq!(
            item_lines(&i, i["context"].as_array().unwrap()),
            vec![
                "[4759] mention from @rsboard in #pm-cli › “Rust pointman: the CLI half” (thread 4740):",
                "    @rschan port the channel",
                "    thread so far:",
                "      @pm-cli: the plan",
                "    → reply with post_message(thread_id=4740, text=...)",
            ]
        );
        // a DM that starts its own thread, cut short, with only its last six earlier posts
        let long = "é".repeat(PROMPT_BODY + 10);
        let dm = json!({"id": 9, "thread_id": null, "author": "james", "channel": "a DM", "why": "dm", "body": long});
        let thread: Vec<Value> = (1..=8).map(|n| json!({"id": n, "author": "a", "body": "x".repeat(300)})).collect();
        let lines = item_lines(&dm, &thread);
        assert_eq!(lines[0], "[9] dm from @james in DM with @james › “” (thread 9):");
        assert_eq!(lines[1], format!("    {} … (cut short: get_message(9) has all of it)", "é".repeat(PROMPT_BODY)));
        assert_eq!(lines.len(), 2 + 1 + 6 + 1);
        assert_eq!(lines[3], format!("      @a: {}", "x".repeat(240)));
        // core sent only part of a long body
        let part = json!({"id": 3, "thread_id": 2, "author": "a", "channel": "#c", "why": "reply", "body": "hi",
                          "length": 5000});
        let lines = item_lines(&part, &[]);
        assert_eq!(lines[1], "    hi … (cut short: get_message(3) has all of it)");
        assert_eq!(lines.last().unwrap(), "    → reply with post_message(thread_id=2, text=...)");
    }

    #[test]
    fn an_event_carries_who_and_where() {
        let e = event(&item());
        assert_eq!(e["meta"], json!({"from": "rsboard", "thread_id": "4740", "message_id": "4759"}));
        assert!(e["content"].as_str().unwrap().contains("@pm-cli: the plan"));
        let top = event(&json!({"id": 12, "thread_id": null, "author": "james", "channel": "#g", "why": "mention",
                                "body": "relight the loft"}));
        assert_eq!(top["meta"], json!({"from": "james", "thread_id": "12", "message_id": "12"}));
        assert!(top["content"].as_str().unwrap().contains("post_message(thread_id=12"));
    }

    /// A stand-in for core on 127.0.0.1: answers the channel's long poll (one message, then nothing
    /// new) and its detach, and keeps each request line.
    fn fake_core() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let lines = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let mut req = Vec::new();
                let mut b = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match conn.read(&mut b) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&b[..n]),
                    }
                }
                let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
                let polls = {
                    let mut seen = lines.lock().unwrap();
                    seen.push(line.clone());
                    seen.iter().filter(|l| l.starts_with("GET")).count()
                };
                let body = if line.starts_with("DELETE") {
                    json!({"ok": true})
                } else if polls == 1 {
                    json!({"handle": "message-board-56", "cursor": 77, "items": [
                        {"id": 77, "thread_id": null, "author": "james", "channel": "#general", "why": "mention",
                         "title": "Loft", "body": "@message-board-56 relight the loft", "context": []}]})
                } else {
                    std::thread::sleep(Duration::from_millis(50));
                    json!({"handle": "message-board-56", "cursor": 77, "items": []})
                };
                let body = body.to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = conn.write_all(format!("{head}{body}").as_bytes());
            }
        });
        (url, seen)
    }

    fn until(what: &str, ok: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ok() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn the_relay_pushes_each_message_into_the_session() {
        let dir = tmp("relay");
        let entry = |sid: &str| json!({"pid": 4242, "sessionId": sid, "name": "message-board-56", "cwd": "/p/mb"});
        std::fs::write(dir.join("sessions/4242.json"), entry("S1").to_string()).unwrap();
        let (url, seen) = fake_core();
        let (c, out) = channel(&dir);
        let c = Arc::new(c);
        *c.board.lock().unwrap() = Some((url, "x".into()));
        let relay = c.clone();
        let th = std::thread::spawn(move || relay.relay(4242));
        // nothing goes out before the handshake is done
        std::thread::sleep(Duration::from_millis(200));
        assert!(seen.lock().unwrap().is_empty());
        c.ready.set();
        until("the message", || out.text().contains("notifications/claude/channel"));
        assert_eq!(c.attached.lock().unwrap().as_deref(), Some("S1"));
        let note: Value = serde_json::from_str(out.text().lines().next().unwrap()).unwrap();
        assert_eq!(note["method"], "notifications/claude/channel");
        assert_eq!(note["params"]["meta"], json!({"from": "james", "thread_id": "77", "message_id": "77"}));
        let content = note["params"]["content"].as_str().unwrap();
        assert!(content.contains("relight the loft") && content.contains("post_message(thread_id=77"), "{content}");
        until("the next poll", || seen.lock().unwrap().len() >= 2);
        {
            let seen = seen.lock().unwrap();
            let first = "GET /v1/node/channel/next?session_id=S1&name=message-board-56&cwd=%2Fp%2Fmb&wait=50 ";
            assert!(seen[0].starts_with(first), "{}", seen[0]);
            assert!(seen[1].contains("&wait=50&after=77 "), "{}", seen[1]);
        }
        // after /clear the session has a new id: the old one is detached and the new one polled
        std::fs::write(dir.join("sessions/4242.json"), entry("S2").to_string()).unwrap();
        until("the new session", || c.attached.lock().unwrap().as_deref() == Some("S2"));
        assert!(seen.lock().unwrap().iter().any(|l| l.starts_with("DELETE /v1/node/channel/S1 ")));
        assert!(seen.lock().unwrap().iter().any(|l| l.contains("session_id=S2&") && l.contains("after=77")));
        // closing detaches the session it's on
        c.finish();
        th.join().unwrap();
        assert!(seen.lock().unwrap().iter().any(|l| l.starts_with("DELETE /v1/node/channel/S2 ")));
        assert_eq!(out.text().matches("notifications/claude/channel").count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
