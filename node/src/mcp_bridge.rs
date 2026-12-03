//! `pointman mcp --server <id>`: an MCP server this machine's node runs for one of its extensions,
//! served to one session over the node's `mcp.sock` (extensions/mcp.rs). The Python
//! `mb mcp --server` (agent/mcp_bridge.py), moved (MB-352). The session never sees an OAuth token,
//! and the extension never sees the session's board token: the node checks whose the session is and
//! calls upstream for that person.
//!
//! ```text
//! claude mcp add --scope user <id> -- pointman mcp --server <id>
//! ```
//!
//! Until the person has signed in, the only tool is `<id>_sign_in`, which gives a link to open; once
//! they have, the server's own tools appear (the session is told the list changed).
//!
//! `pointman mcp --gateway` (EXT-174) is every workspace server the session's agent is given, through two tools:
//! `list_tools(server?)`, each tool's name and the first line of what it does, and `call_tool(server, tool,
//! arguments)`. The node reads the agent's servers at each call, so one an owner grants mid-turn works at once,
//! with no new config and no restart.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};
use tracing::warn;

use crate::ipc::UnixStream;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

/// One open connection to the node, after its hello.
#[derive(Clone)]
struct Conn {
    tx: mpsc::UnboundedSender<String>,
    pending: Pending,
    alive: Arc<AtomicBool>,
}

pub struct Bridge {
    server: String,
    token: String,
    socket: PathBuf,
    out: mpsc::UnboundedSender<Value>,
    conn: tokio::sync::Mutex<Option<Conn>>,
    /// the node's hello: the person, the machine, the server's name and instructions
    info: Mutex<Value>,
    ids: AtomicU64,
    /// (reached the node, signed in), as last listed
    state: Mutex<Option<(bool, bool)>>,
}

/// `mcp.sock` in the node's state folder, unless named: `$POINTMAN_NODE_SOCKET` (as `mb mcp`), else
/// the Python node's state folder's, where the node serves it.
pub fn default_socket() -> PathBuf {
    match crate::config::env("NODE_SOCKET") {
        Some(p) => crate::config::expand(Path::new(&p)),
        None => crate::extensions::default_state_dir().join("mcp.sock"),
    }
}

/// The session's board token, which says who's calling: a woken run's entry names its agent's
/// (`MB_TOKEN`, or `POINTMAN_BOARD_TOKEN` as `mb mcp` had it), else the board's entry in Claude Code's
/// config for this folder.
pub fn session_token() -> Option<String> {
    let given = ["MB_TOKEN", "POINTMAN_BOARD_TOKEN", "MB_BOARD_TOKEN"]
        .iter()
        .find_map(|k| std::env::var(k).ok())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    given.or_else(|| {
        let cwd = std::env::current_dir().ok()?;
        crate::wakes::Board::default_sources().find("", &[cwd.as_path()]).0
    })
}

impl Bridge {
    pub fn new(server: String, token: String, socket: PathBuf, out: mpsc::UnboundedSender<Value>) -> Arc<Bridge> {
        Arc::new(Bridge {
            server,
            token,
            socket,
            out,
            conn: tokio::sync::Mutex::new(None),
            info: Mutex::new(json!({})),
            ids: AtomicU64::new(1),
            state: Mutex::new(None),
        })
    }

    // ------------------------------------------------------------ the node

    async fn connect(&self) -> Result<Conn, String> {
        let mut slot = self.conn.lock().await;
        if let Some(c) = slot.as_ref().filter(|c| c.alive.load(Ordering::SeqCst)) {
            return Ok(c.clone());
        }
        let s = UnixStream::connect(&self.socket).await.map_err(|e| {
            format!(
                "this machine's node isn't running {} ({e}): add \"{}\" to extensions in agent.toml",
                self.server, self.server
            )
        })?;
        let (r, mut w) = s.into_split();
        let hello = json!({"hello": {"token": self.token, "server": self.server}});
        w.write_all(format!("{hello}\n").as_bytes()).await.map_err(|e| format!("lost the node: {e}"))?;
        let mut lines = BufReader::new(r).lines();
        let reply = match tokio::time::timeout(Duration::from_secs(30), lines.next_line()).await {
            Ok(Ok(Some(line))) => serde_json::from_str::<Value>(&line).unwrap_or(Value::Null),
            Ok(_) => Value::Null,
            Err(_) => return Err("the node didn't answer hello in 30 s".into()),
        };
        if reply.get("ok") != Some(&Value::Bool(true)) {
            return Err(reply.get("error").and_then(Value::as_str).unwrap_or("the node said no").to_string());
        }
        *self.info.lock().unwrap() = reply;
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = rx.recv().await {
                if w.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        let conn = Conn { tx, pending: Pending::default(), alive: Arc::new(AtomicBool::new(true)) };
        let (pending, alive) = (conn.pending.clone(), conn.alive.clone());
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                let waiter = msg.get("id").and_then(Value::as_u64).and_then(|id| pending.lock().unwrap().remove(&id));
                if let Some(w) = waiter {
                    let _ = w.send(msg);
                }
            }
            // the node went away: what waits hears it, and the next call connects again
            alive.store(false, Ordering::SeqCst);
            pending.lock().unwrap().clear();
        });
        *slot = Some(conn.clone());
        Ok(conn)
    }

    async fn node(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let c = self.connect().await?;
        let id = self.ids.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        c.pending.lock().unwrap().insert(id, tx);
        let line = format!("{}\n", json!({"id": id, "method": method, "params": params}));
        if !c.alive.load(Ordering::SeqCst) || c.tx.send(line).is_err() {
            c.pending.lock().unwrap().remove(&id);
            return Err("lost the node".into());
        }
        let msg = match tokio::time::timeout(timeout, rx).await {
            Err(_) => {
                c.pending.lock().unwrap().remove(&id);
                return Err(format!("the node didn't answer {method} in {} s", timeout.as_secs()));
            }
            Ok(Err(_)) => return Err("the node went away before answering".into()),
            Ok(Ok(msg)) => msg,
        };
        match msg.get("error") {
            Some(e) => Err(e.as_str().map(str::to_string).unwrap_or_else(|| e.to_string())),
            None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
        }
    }

    fn info(&self, key: &str) -> Option<String> {
        self.info.lock().unwrap().get(key).and_then(Value::as_str).map(str::to_string)
    }

    // ------------------------------------------------------------ the session

    fn gateway(&self) -> bool {
        self.server == crate::extensions::mcp::GATEWAY
    }

    /// Its two tools, `list_tools` and `call_tool`, from McpGatewayService (node_tools.proto) as the node's own are.
    fn gateway_tools() -> Value {
        let tools = crate::cli::doors::service_tools(crate::types::pool(), "McpGatewayService");
        Value::Array(tools.iter().map(crate::node_tools::definition).collect())
    }

    /// The gateway's `list_tools`: each server's tools (the one named, else every one given), one line each. A server
    /// that doesn't answer is said, in its place, so the rest still come.
    async fn gateway_list(&self, only: Option<&str>) -> Result<Value, String> {
        let servers: Vec<String> = match only {
            Some(s) => vec![s.to_string()],
            None => serde_json::from_value(self.node("servers", json!({}), Duration::from_secs(30)).await?)
                .map_err(|e| format!("the node's list of servers: {e}"))?,
        };
        let mut out = vec![];
        for server in servers {
            match self.node("tools/list", json!({"server": server}), Duration::from_secs(120)).await {
                Ok(got) => {
                    for t in got.get("tools").and_then(Value::as_array).into_iter().flatten() {
                        let line = t.get("description").and_then(Value::as_str).unwrap_or("").lines().next().unwrap_or("");
                        out.push(json!({"server": server, "tool": t.get("name"), "summary": line}));
                    }
                }
                Err(e) => out.push(json!({"server": server, "error": e})),
            }
        }
        Ok(json!(out))
    }

    async fn gateway_call(&self, params: &Value) -> Value {
        let args = params.get("arguments").filter(|a| !a.is_null()).cloned().unwrap_or_else(|| json!({}));
        let got = match params.get("name").and_then(Value::as_str).unwrap_or("") {
            "list_tools" => self
                .gateway_list(args.get("server").and_then(Value::as_str))
                .await
                .map(|list| json!({"content": [{"type": "text", "text": list.to_string()}], "structuredContent": {"tools": list}})),
            "describe_tool" => {
                let (server, tool) = (str_arg(&args, "server"), str_arg(&args, "tool"));
                self.gateway_tool(server, tool, false).await.map(|t| json!({"content": [{"type": "text", "text": t.to_string()}]}))
            }
            "call_tool" => {
                let (server, tool) = (str_arg(&args, "server"), str_arg(&args, "tool"));
                let ask = json!({"server": server, "name": tool,
                                 "arguments": args.get("arguments").filter(|a| !a.is_null()).cloned().unwrap_or_else(|| json!({}))});
                let got = self.node("tools/call", ask, Duration::from_secs(700)).await;
                let failed = got.as_ref().map_or(true, |r| r.get("isError") == Some(&Value::Bool(true)));
                if failed {
                    // its inputs may have changed since the agent read them: say what they are now, read fresh, once
                    let now = self.gateway_tool(server, tool, true).await.ok().and_then(|t| t.get("inputSchema").cloned());
                    let said = |e: String| match &now {
                        Some(schema) => format!("{e}\n\n{tool}'s inputs now: {schema}"),
                        None => e,
                    };
                    match got {
                        Err(e) => Err(said(e)),
                        Ok(mut r) => {
                            if let (Some(text), Some(schema)) = (r.pointer_mut("/content/0/text"), &now) {
                                *text = json!(format!("{}\n\n{tool}'s inputs now: {schema}", text.as_str().unwrap_or("")));
                            }
                            Ok(r)
                        }
                    }
                } else {
                    got.map(|r| kept_short(server, tool, r))
                }
            }
            other => Err(format!("no tool {other}: list_tools, describe_tool or call_tool")),
        };
        got.unwrap_or_else(|e| json!({"content": [{"type": "text", "text": e}], "isError": true}))
    }

    /// One tool of a server, as its server lists it (`fresh`: asked again, not its last answer).
    async fn gateway_tool(&self, server: &str, tool: &str, fresh: bool) -> Result<Value, String> {
        let got = self.node("tools/list", json!({"server": server, "fresh": fresh}), Duration::from_secs(120)).await?;
        let tools = got.get("tools").and_then(Value::as_array).cloned().unwrap_or_default();
        tools.iter().find(|t| t.get("name").and_then(Value::as_str) == Some(tool)).cloned().ok_or_else(|| {
            let names: Vec<&str> = tools.iter().filter_map(|t| t.get("name").and_then(Value::as_str)).collect();
            format!("{server} has no tool {tool:?} (it has: {})", names.join(", "))
        })
    }

    fn name(&self) -> String {
        self.info("name").unwrap_or_else(|| {
            let mut c = self.server.chars();
            c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
        })
    }

    fn sign_in_tool(&self) -> Value {
        let name = self.name();
        json!({"name": format!("{}_sign_in", self.server), "description": format!(
            "{name} isn't signed in for your person yet. Call this for a sign-in link, and post it to them \
             (only they should open it). Once they've signed in, {name}'s own tools appear here."),
            "inputSchema": {"type": "object", "properties": {}}})
    }

    async fn list_tools(&self) -> Value {
        if self.gateway() {
            return Self::gateway_tools();
        }
        match self.node("tools/list", json!({}), Duration::from_secs(120)).await {
            Err(e) => {
                warn!("tools/list: {e}");
                *self.state.lock().unwrap() = Some((false, false));
                json!([])
            }
            Ok(got) => {
                let signed_in = got.get("signed_in").and_then(Value::as_bool).unwrap_or(false);
                *self.state.lock().unwrap() = Some((true, signed_in));
                if signed_in {
                    got.get("tools").cloned().filter(|t| t.is_array()).unwrap_or_else(|| json!([]))
                } else {
                    json!([self.sign_in_tool()])
                }
            }
        }
    }

    async fn call_tool(&self, params: &Value) -> Value {
        if self.gateway() {
            return self.gateway_call(params).await;
        }
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let got = if name == format!("{}_sign_in", self.server) {
            self.node("sign_in", json!({}), Duration::from_secs(120)).await.map(|got| {
                let text = match got.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                    None => "Already signed in: the tools are listed now.".to_string(),
                    Some(url) => format!(
                        "Post this link to @{person} (only they should open it) to sign in to {} on {}; it works for {} \
                         minutes, so post it with needs=[\"{person}\"] (it waits in their Needs You) and, in a thread, \
                         also_in_channel=true:\n{url}",
                        self.name(),
                        self.info("machine").unwrap_or_default(),
                        got.get("expires_in").and_then(Value::as_u64).unwrap_or(900) / 60,
                        person = self.info("person").unwrap_or_default(),
                    ),
                };
                json!({"content": [{"type": "text", "text": text}]})
            })
        } else {
            let arguments = params.get("arguments").filter(|a| !a.is_null()).cloned().unwrap_or_else(|| json!({}));
            self.node("tools/call", json!({"name": name, "arguments": arguments}), Duration::from_secs(700)).await
        };
        got.unwrap_or_else(|e| json!({"content": [{"type": "text", "text": e}], "isError": true}))
    }

    /// Tells the session when the list changes: the node came up, or the person signed in.
    async fn watch(self: Arc<Self>, every: Duration) {
        if self.gateway() {
            return; // its two tools never change; what they reach is read at each call
        }
        loop {
            tokio::time::sleep(every).await;
            let before = *self.state.lock().unwrap();
            if before == Some((true, true)) {
                continue;
            }
            let now = match self.node("status", json!({}), Duration::from_secs(30)).await {
                Ok(got) => (true, got.get("signed_in").and_then(Value::as_bool).unwrap_or(false)),
                Err(_) => (false, false),
            };
            if before.is_some_and(|b| b != now) {
                *self.state.lock().unwrap() = Some(now);
                let _ = self.out.send(json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}));
            }
        }
    }

    /// One JSON-RPC message from the session: its answer, or None for a notification.
    pub async fn answer(&self, msg: &Value) -> Option<Value> {
        let id = msg.get("id").filter(|i| !i.is_null())?.clone();
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let result = match method {
            "initialize" => {
                if let Err(e) = self.connect().await {
                    warn!("{e}");
                }
                let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
                let version =
                    crate::relay::VERSIONS.iter().find(|v| **v == asked).unwrap_or(&crate::relay::VERSIONS[0]);
                let mut r = json!({"protocolVersion": version, "capabilities": {"tools": {"listChanged": true}},
                                   "serverInfo": {"name": if self.gateway() { "pointman-tools" } else { &self.server },
                                                  "version": crate::proto::VERSION}});
                if let Some(text) = self.info("instructions").filter(|t| !t.is_empty()) {
                    r["instructions"] = json!(text);
                }
                r
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools": self.list_tools().await}),
            "tools/call" => self.call_tool(&params).await,
            other => {
                return Some(json!({"jsonrpc": "2.0", "id": id,
                                   "error": {"code": -32601, "message": format!("no method {other}")}}))
            }
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }
}

/// A tool's argument as text, "" when it isn't one.
fn str_arg<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key).and_then(Value::as_str).unwrap_or("")
}

/// How much of an answer goes into the session's context; a longer one goes to a file (EXT-175).
const KEEP_CHARS: usize = 20_000;
/// How much of a longer one is shown, after where it is.
const SHOW_CHARS: usize = 2_000;

/// A tool's answer as the session gets it: as it is, unless its text runs past KEEP_CHARS. Then the whole answer is
/// saved to a file in this machine's temp folder and the session gets where it is, its size and its start.
fn kept_short(server: &str, tool: &str, r: Value) -> Value {
    let text: String = r.get("content").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|c| c.get("text").and_then(Value::as_str)).collect::<Vec<_>>().join("\n");
    if text.chars().count() <= KEEP_CHARS {
        return r;
    }
    let dir = std::env::temp_dir().join("pointman-tools");
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect::<String>();
    let path = dir.join(format!("{}-{}-{at}.json", clean(server), clean(tool)));
    let saved = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, r.to_string()));
    if saved.is_err() {
        return r;   // a full answer beats none
    }
    let start: String = text.chars().take(SHOW_CHARS).collect();
    json!({"content": [{"type": "text", "text": format!(
        "{tool}'s answer is {} characters, saved whole to {} (read it there). Its start:\n\n{start}",
        text.chars().count(), path.display())}]})
}

/// Serves the session on stdin and stdout until stdin ends.
pub async fn run(server: String, socket: PathBuf, watch_every: Duration) -> Result<()> {
    let Some(token) = session_token() else {
        bail!("pointman mcp --server {server}: no board token for this session (it says who's calling)");
    };
    serve(server, socket, token, watch_every).await
}

pub async fn serve(server: String, socket: PathBuf, token: String, watch_every: Duration) -> Result<()> {
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Value>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(v) = out_rx.recv().await {
            if stdout.write_all(format!("{v}\n").as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });
    let bridge = Bridge::new(server, token, socket, out_tx.clone());
    let watching = tokio::spawn(bridge.clone().watch(watch_every));
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut answering = tokio::task::JoinSet::new();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let (b, out) = (bridge.clone(), out_tx.clone());
        answering.spawn(async move {
            if let Some(answer) = b.answer(&msg).await {
                let _ = out.send(answer);
            }
        });
    }
    // the session is going: what's answered in the next few seconds still goes out
    let _ =
        tokio::time::timeout(Duration::from_secs(5), async { while answering.join_next().await.is_some() {} }).await;
    watching.abort();
    drop(bridge);
    drop(out_tx);
    let _ = tokio::time::timeout(Duration::from_secs(1), writer).await;
    Ok(())
}

#[cfg(test)]
mod gateway_tests {
    use super::*;

    /// A session lists the gateway's tools from their .proto: each has its inputs, call_tool's `arguments` as any object.
    #[test]
    fn its_tools_list_with_their_inputs() {
        let tools = Bridge::gateway_tools();
        let names: Vec<_> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["list_tools", "describe_tool", "call_tool"]);
        let arguments = &tools[2]["inputSchema"]["properties"]["arguments"];
        assert!(arguments.to_string().contains(r#""type":"object""#), "{arguments}");
    }

    #[test]
    fn a_long_answer_goes_to_a_file_and_a_short_one_stays() {
        let short = json!({"content": [{"type": "text", "text": "filed: Oven"}]});
        assert_eq!(kept_short("tickets", "file_ticket", short.clone()), short);
        let long = json!({"content": [{"type": "text", "text": "x".repeat(KEEP_CHARS + 5)}], "structuredContent": {"n": 1}});
        let got = kept_short("tickets", "list/all", long.clone());
        let text = got["content"][0]["text"].as_str().unwrap();
        assert!(text.starts_with(&format!("list/all's answer is {} characters, saved whole to ", KEEP_CHARS + 5)), "{text}");
        let path = text.split("saved whole to ").nth(1).unwrap().split(" (read it there)").next().unwrap();
        assert!(path.contains("pointman-tools") && path.contains("tickets-list_all-"), "{path}");
        assert_eq!(std::fs::read_to_string(path).unwrap(), long.to_string(), "the whole answer, as the server gave it");
        assert!(text.chars().count() < SHOW_CHARS + 300, "only its start in the session");
        let _ = std::fs::remove_file(path);
    }
}
