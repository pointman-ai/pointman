//! MCP servers through the node (docs/dev/extensions.md, "MCP servers through the node"; MB-352): an
//! extension with `[mcp]` in its manifest (Spacesheep) runs here like any other, and the node does the
//! rest as the Python node's agent/integrations.py did, on the same wire, files and job kinds.
//!
//! - **Signing in:** core's `oauth_start` (from the apps) or a session's `sign_in` asks the extension
//!   for a link (`oauth.start`) and tells core its state. `oauth_code` takes the code from core, once,
//!   and hands it to the extension (`oauth.callback`). No message, result or log line has the code.
//! - **Tokens:** the extension's `oauth.load` and `oauth.save`, sealed to this machine's key in the
//!   vault, one item per person (`oauth.<extension>.<handle>`). Whose sign-ins this machine has used is
//!   kept in `integrations/people.json`, for node health (`health.check`'s `people`).
//! - **Sessions:** `mcp.sock` in the state folder, owner-only. A session's end (`pointman mcp --server
//!   <id>`, mcp_bridge.rs) sends `{"hello": {"token", "server"}}` once, and core says whose the token
//!   is. Then `{"id", "method", "params"}` lines (tools/list, tools/call, status, sign_in) are answered
//!   for that person. The extension only hears the person's handle, and a session never sees an OAuth
//!   token.
//! - **The docs:** core's `docs.publish`, through Spacesheep (docs_publish.rs).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use super::host::Host;
use super::manifest::Manifest;
use super::{read_json, write_json, BoxFuture, Extensions};
use crate::docs_publish;
use crate::jobs::Outcome;
use crate::proto::Command;

/// Core's jobs for these: signing in, and publishing the docs.
pub const KINDS: &[&str] = &["oauth_start", "oauth_code", docs_publish::KIND];

/// How long a session's person is remembered (WHO_SECONDS).
const WHO_FOR: Duration = Duration::from_secs(600);
/// A tool call's longest wait (CALL_SECONDS).
const CALL_WAIT: Duration = Duration::from_secs(660);
/// How long a call waits for its extension to be running (one starting again).
const START_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct Who {
    member: String,
    person: String,
}

/// What the node keeps for its MCP servers: where sessions connect, and whose each session is.
pub struct Mcp {
    socket: PathBuf,
    people: PathBuf,
    /// core's `/oauth/callback`, where a sign-in comes back to ([`Extensions::set_core_url`])
    redirect_uri: OnceLock<String>,
    who: Mutex<HashMap<String, (Instant, Who)>>,
    /// the socket is being served; else the last reason it couldn't be (said once)
    listening: Mutex<Result<(), String>>,
    people_lock: Mutex<()>,
}

impl Mcp {
    /// `state_dir` is the Python node's state folder (STATE_DIR), whose `mcp.sock` sessions' ends
    /// already connect to.
    pub fn new(state_dir: &Path) -> Mcp {
        Mcp {
            socket: state_dir.join("mcp.sock"),
            people: state_dir.join("integrations").join("people.json"),
            redirect_uri: OnceLock::new(),
            who: Mutex::new(HashMap::new()),
            listening: Mutex::new(Err(String::new())),
            people_lock: Mutex::new(()),
        }
    }
}

/// An extension's display name: its manifest's, else its id.
fn name_of(host: &Host) -> String {
    if host.manifest.extension.name.is_empty() {
        host.id.clone()
    } else {
        host.manifest.extension.name.clone()
    }
}

fn str_of<'a>(p: &'a Value, key: &str) -> &'a str {
    p.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Core's `detail` in an error answer, short.
fn detail(body: &Value) -> String {
    let d = body.get("detail").map(|d| d.as_str().map(str::to_string).unwrap_or_else(|| d.to_string()));
    d.unwrap_or_default().chars().take(200).collect()
}

fn done(message: String, result: Value) -> Outcome {
    Outcome { status: "done", message, result: Some(result) }
}

fn failed(message: String) -> Outcome {
    Outcome { status: "failed", message, result: None }
}

/// Spacesheep's tools, for the docs: called through its extension as the person the job names.
struct Through(Arc<Host>);

impl docs_publish::Tools for Through {
    fn call_tool<'a>(
        &'a self,
        person: &'a str,
        name: &'a str,
        arguments: Value,
    ) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            let p = json!({"person": person, "name": name, "arguments": arguments});
            self.0.call("mcp.call_tool", p, docs_publish::CALL_WAIT, START_WAIT).await.map_err(|e| e.message)
        })
    }
}

impl Extensions {
    /// Core's address: sign-in links send the browser back to its `/oauth/callback`.
    pub fn set_core_url(&self, server: &str) {
        let _ = self.mcp.redirect_uri.set(format!("{}/oauth/callback", server.trim_end_matches('/')));
    }

    /// An extension with `[mcp]` this node runs, by id (starting or running).
    fn mcp_host(&self, id: &str) -> Option<Arc<Host>> {
        self.hosts.lock().unwrap().get(id).filter(|h| h.manifest.mcp.is_some()).cloned()
    }

    fn mcp_ids(&self) -> Vec<String> {
        self.hosts.lock().unwrap().values().filter(|h| h.manifest.mcp.is_some()).map(|h| h.id.clone()).collect()
    }

    /// The MCP servers running here, and the socket sessions reach them on: a woken run granted one gets it
    /// through the node (MB-256, wakes.rs's granted_servers).
    pub fn mcp_served(&self) -> (Vec<String>, PathBuf) {
        let hosts = self.hosts.lock().unwrap();
        let running = hosts.values().filter(|h| h.manifest.mcp.is_some() && h.state() == "running");
        (running.map(|h| h.id.clone()).collect(), self.mcp.socket.clone())
    }

    /// What core may send for them: the sign-in kinds while one runs, and `docs.publish` while this node
    /// publishes the docs.
    pub(super) fn mcp_kinds(&self, running: &[Arc<Host>]) -> Vec<String> {
        if !running.iter().any(|h| h.manifest.mcp.is_some()) {
            return vec![];
        }
        let mut out = vec!["oauth_start".to_string(), "oauth_code".to_string()];
        if self.docs().is_some() {
            out.push(docs_publish::KIND.into());
        }
        out
    }

    /// The docs' publisher and Spacesheep's extension, when this node publishes them: agent.toml's
    /// `docs_repo` names a checkout (off unless set, since it runs the repo's build.py here), Spacesheep
    /// runs, and uv is installed.
    fn docs(&self) -> Option<(docs_publish::Publisher, Arc<Host>)> {
        let repo = self.agent_toml().get("docs_repo").and_then(|r| r.as_str()).map(str::to_string)?;
        if repo.trim().is_empty() {
            return None;
        }
        let host = self.mcp_host("spacesheep").filter(|h| h.state() == "running")?;
        let publisher = docs_publish::Publisher::new(super::expand(repo.trim()));
        publisher.available().then_some((publisher, host))
    }

    /// What `health.check` gets: an MCP server's people, whose sign-ins this machine has used, so it
    /// can say whose needs signing in again.
    pub(super) fn health_params(&self, host: &Host) -> Value {
        if host.manifest.mcp.is_some() {
            json!({"people": self.mcp_people(&host.id)})
        } else {
            json!({})
        }
    }

    // ------------------------------------------------------------ jobs from core

    /// `oauth_start`, `oauth_code` and `docs.publish`.
    pub(super) async fn perform_mcp(&self, cmd: &Command) -> Outcome {
        if cmd.kind == docs_publish::KIND {
            let Some((publisher, host)) = self.docs() else {
                return failed(format!(
                    "publishing the docs: {} doesn't publish them (docs_repo in agent.toml, Spacesheep running, uv)",
                    self.opts.machine
                ));
            };
            return match publisher.publish(&cmd.params, &Through(host)).await {
                Ok((message, result)) => done(message, result),
                Err(e) => failed(format!("publishing the docs: {e}")),
            };
        }
        let ext = str_of(&cmd.params, "extension");
        let Some(host) = self.mcp_host(ext) else {
            let what = if ext.is_empty() { "that extension" } else { ext };
            return failed(format!("{} doesn't have {what} on", self.opts.machine));
        };
        let name = name_of(&host);
        let out = if cmd.kind == "oauth_start" {
            self.oauth_start(&host, &name, &cmd.params).await
        } else {
            self.oauth_code(&host, &name, &cmd.params).await
        };
        // never the code: the errors say what failed, and the code isn't in them
        out.unwrap_or_else(|e| failed(format!("{name}: {e}")))
    }

    async fn oauth_start(&self, host: &Arc<Host>, name: &str, p: &Value) -> Result<Outcome, String> {
        let person = str_of(p, "person");
        if person.is_empty() {
            return Err("who's signing in? (no person)".into());
        }
        let out = self.start_sign_in(host, person, p.get("started_by").and_then(Value::as_str)).await?;
        Ok(match out.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
            Some(url) => done(format!("Open the link to sign in to {name}"), json!({"url": url})),
            None => done(format!("Already signed in to {name}"), json!({"signed_in": true})),
        })
    }

    async fn oauth_code(&self, host: &Arc<Host>, name: &str, p: &Value) -> Result<Outcome, String> {
        let state = str_of(p, "state");
        if state.is_empty() {
            return Err("which sign-in? (no state)".into());
        }
        let ask = json!({"state": state, "machine": self.opts.machine});
        let (status, got) = self.core("POST", "/v1/node/agent/oauth/code", Map::new(), Some(ask)).await?;
        if status >= 300 {
            return Err(format!("core has no code for that sign-in ({status}): {}", detail(&got)));
        }
        let code = str_of(&got, "code");
        if code.is_empty() {
            return Err("core gave no code for that sign-in".into());
        }
        let back = json!({"state": state, "code": code, "iss": got.get("iss").cloned().unwrap_or(Value::Null)});
        let out =
            host.call("oauth.callback", back, Duration::from_secs(120), START_WAIT).await.map_err(|e| e.message)?;
        let person = out.get("person").cloned().unwrap_or(Value::Null);
        let shown = person.as_str().unwrap_or("?");
        Ok(done(format!("Signed in to {name} for @{shown}"), json!({"person": person, "tools": out.get("tools")})))
    }

    /// The extension's sign-in link for `person`, and core told its state (so the code comes back to
    /// this machine). An answer without a link: they're signed in already.
    async fn start_sign_in(&self, host: &Arc<Host>, person: &str, started_by: Option<&str>) -> Result<Value, String> {
        let redirect = self.mcp.redirect_uri.get().ok_or("this node doesn't know core's address")?;
        let ask = json!({"person": person, "redirect_uri": redirect});
        let out = host.call("oauth.start", ask, Duration::from_secs(90), START_WAIT).await.map_err(|e| e.message)?;
        if out.get("url").and_then(Value::as_str).is_some_and(|u| !u.is_empty()) {
            let body = json!({"state": out.get("state"), "extension": host.id, "person": person,
                              "machine": self.opts.machine, "started_by": started_by});
            let (status, got) = self.core("POST", "/v1/node/agent/oauth/states", Map::new(), Some(body)).await?;
            if status >= 300 {
                return Err(format!("core didn't take the sign-in ({status}): {}", detail(&got)));
            }
        }
        Ok(out)
    }

    /// Node health's `auth` fix for a person's part of an MCP server (`extension/<ext>/<own>`, health.py's
    /// _fix_extension): a sign-in link for them. Core only lets a sign-in be asked for by its person; it's
    /// checked again here, since the link signs in whoever opens it as them. `asker` is the person asking
    /// (None from the Python node's socket); the sign-in is started by them, else by `started_by`.
    pub async fn fix_sign_in(
        &self,
        ext: &str,
        own: &str,
        asker: Option<&str>,
        started_by: Option<&str>,
    ) -> Result<Value, String> {
        if !(1..=64).contains(&own.len()) || !own.chars().all(|c| c.is_alphanumeric() || "_.@+-".contains(c)) {
            return Err(format!("no part {own:?} under {ext}"));
        }
        let asker = asker.filter(|a| !a.is_empty());
        if asker.is_some_and(|a| a != own) {
            return Err(format!("only @{own} can sign in as @{own}"));
        }
        let host = self.mcp_host(ext).ok_or_else(|| format!("{ext} isn't running on {}", self.opts.machine))?;
        let name = name_of(&host);
        let out = self.start_sign_in(&host, own, asker.or(started_by)).await?;
        Ok(match out.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
            Some(url) => {
                json!({"ok": true, "message": format!("Open the link to sign in to {name} as @{own}"), "url": url})
            }
            None => json!({"ok": true, "message": format!("@{own} is signed in to {name} already"), "signed_in": true}),
        })
    }

    // ------------------------------------------------------------ the person's tokens, in the vault

    /// The extension's `oauth.load` and `oauth.save`: its person's tokens, sealed to this machine's key.
    pub(super) async fn oauth(&self, manifest: &Manifest, method: &str, p: Value) -> Result<Value, String> {
        let (ext, machine) = (manifest.id(), self.opts.machine.as_str());
        let person = str_of(&p, "person");
        if person.is_empty() {
            return Err(format!("{method}: whose? (no person)"));
        }
        let key = self.vault.key().map_err(|e| {
            format!("{machine}'s key for secrets isn't set up yet (approve it in Settings › Machines): {e}")
        })?;
        if method == "oauth.load" {
            let mut q = Map::new();
            q.insert("extension".into(), json!(ext));
            q.insert("person".into(), json!(person));
            q.insert("machine".into(), json!(machine));
            let (status, got) = self.core("GET", "/v1/node/agent/oauth/tokens", q, None).await?;
            if status == 404 {
                return Ok(json!({"data": null})); // not signed in here
            }
            if status >= 300 {
                return Err(format!("core answered {status} for @{person}'s {ext} sign-in: {}", detail(&got)));
            }
            let sid = got.get("secret_id").and_then(Value::as_i64).ok_or("core didn't say which secret it is")?;
            let sealed = got.get("sealed").and_then(Value::as_str).ok_or("core gave no seal")?;
            let bytes = pointman_vault::unseal(sealed, &key, sid)
                .map_err(|e| format!("couldn't open @{person}'s {ext} sign-in: {e}"))?;
            let data: Value =
                serde_json::from_slice(&bytes).map_err(|_| format!("@{person}'s {ext} sign-in isn't JSON"))?;
            self.mcp_seen(ext, person);
            return Ok(json!({"data": data}));
        }
        let ask = json!({"extension": ext, "person": person, "machine": machine});
        let (status, got) = self.core("POST", "/v1/node/agent/oauth/tokens", Map::new(), Some(ask)).await?;
        if status >= 300 {
            return Err(format!(
                "core didn't make a new version of @{person}'s {ext} sign-in ({status}): {}",
                detail(&got)
            ));
        }
        let sid = got.get("secret_id").and_then(Value::as_i64).ok_or("core didn't say which secret it is")?;
        let Some(k) = got.get("keys").and_then(|k| k.get(machine)).filter(|k| k.get("key").is_some()) else {
            return Err(format!("{machine}'s key for secrets isn't approved yet (Settings › Machines)"));
        };
        let age = k.get("opens").and_then(Value::as_array).is_some_and(|o| o.iter().any(|x| x == "age"));
        let data = p.get("data").filter(|d| !d.is_null()).cloned().unwrap_or_else(|| json!({}));
        let payload = serde_json::to_vec(&data).expect("JSON always encodes");
        let sealed = pointman_vault::seal(&payload, str_of(k, "key"), sid, age)
            .map_err(|e| format!("sealing @{person}'s {ext} sign-in: {e}"))?;
        let body =
            json!({"seals": {machine: sealed}, "info": {"kind": "oauth", "name": format!("oauth.{ext}.{person}")}});
        let (status, got) = self.core("PUT", &format!("/v1/node/agent/secrets/{sid}"), Map::new(), Some(body)).await?;
        if status >= 300 {
            return Err(format!("core didn't keep @{person}'s {ext} sign-in ({status}): {}", detail(&got)));
        }
        self.mcp_seen(ext, person);
        Ok(json!({}))
    }

    /// The people whose sign-in this machine has used for an extension.
    pub(super) fn mcp_people(&self, ext: &str) -> Vec<String> {
        let mut out = super::strings(read_json(&self.mcp.people).get(ext));
        out.sort();
        out
    }

    fn mcp_seen(&self, ext: &str, person: &str) {
        let _one = self.mcp.people_lock.lock().unwrap();
        let mut all = read_json(&self.mcp.people).as_object().cloned().unwrap_or_default();
        let mut people = super::strings(all.get(ext));
        if people.iter().any(|p| p == person) {
            return;
        }
        people.push(person.to_string());
        people.sort();
        all.insert(ext.to_string(), json!(people));
        write_json(&self.mcp.people, &Value::Object(all));
    }

    // ------------------------------------------------------------ sessions, over the socket

    /// Serves `mcp.sock` once an MCP server's extension is on (each time round `follow`). One the
    /// Python node still listens on is left to it, and tried again next time.
    pub(super) fn mcp_listen(self: &Arc<Self>) {
        if self.mcp_ids().is_empty() {
            return;
        }
        let mut listening = self.mcp.listening.lock().unwrap();
        if listening.is_ok() {
            return;
        }
        match crate::socket::bind(&self.mcp.socket) {
            Ok(listener) => {
                *listening = Ok(());
                info!("MCP servers for sessions: {} on {}", self.mcp_ids().join(", "), self.mcp.socket.display());
                let me = self.clone();
                tokio::spawn(async move {
                    loop {
                        match listener.accept().await {
                            Ok((conn, _)) => {
                                tokio::spawn(me.clone().mcp_session(conn));
                            }
                            Err(e) => {
                                warn!("accepting on {}: {e}", me.mcp.socket.display());
                                tokio::time::sleep(Duration::from_millis(100)).await;
                            }
                        }
                    }
                });
            }
            Err(e) => {
                let why = format!("{e:#}");
                if listening.as_ref().err() != Some(&why) {
                    warn!("MCP servers for sessions can't listen yet: {why}");
                }
                *listening = Err(why);
            }
        }
    }

    /// The node is stopping: sessions' ends see the socket gone and say so.
    pub(super) fn mcp_close(&self) {
        if self.mcp.listening.lock().unwrap().is_ok() {
            let _ = std::fs::remove_file(&self.mcp.socket);
        }
    }

    async fn mcp_session(self: Arc<Self>, conn: UnixStream) {
        let (r, mut w) = conn.into_split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        let writer = tokio::spawn(async move {
            while let Some(v) = rx.recv().await {
                if w.write_all(format!("{v}\n").as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        let mut lines = BufReader::new(r).lines();
        let next = |line: String| serde_json::from_str::<Value>(&line).ok();
        let hello = loop {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    if let Some(v) = next(line) {
                        break Some(v);
                    }
                }
                _ => break None,
            }
        };
        if let Some(hello) = hello {
            match self.mcp_hello(&hello).await {
                Err(e) => {
                    let _ = tx.send(json!({"error": e}));
                }
                Ok((server, who, info)) => {
                    let mut ok =
                        json!({"ok": true, "member": who.member, "person": who.person, "machine": self.opts.machine});
                    for (k, v) in info.as_object().into_iter().flatten() {
                        ok[k] = v.clone();
                    }
                    let _ = tx.send(ok);
                    let mut n = 0u64;
                    while let Ok(Some(line)) = lines.next_line().await {
                        let Some(msg) = next(line) else { continue };
                        n += 1;
                        let (me, tx, server, who) = (self.clone(), tx.clone(), server.clone(), who.clone());
                        tokio::spawn(async move {
                            let id = msg.get("id").cloned().unwrap_or(Value::Null);
                            let out = match me.mcp_answer(&server, &who, &msg).await {
                                Ok(result) => json!({"id": id, "result": result}),
                                Err(e) => {
                                    json!({"id": id, "error": e.strip_prefix(&format!("{server}: ")).unwrap_or(&e)})
                                }
                            };
                            let _ = tx.send(out);
                        });
                    }
                    debug!("an MCP session for @{} ({server}) closed after {n} call(s)", who.member);
                }
            }
        }
        // answers still in flight are written if the session is still reading
        drop(tx);
        let _ = writer.await;
    }

    /// A session's hello: the server it wants, whose it is (from its own board token), and the
    /// server's name and instructions.
    async fn mcp_hello(&self, hello: &Value) -> Result<(String, Who, Value), String> {
        let h = hello.get("hello").cloned().unwrap_or(Value::Null);
        let server = str_of(&h, "server").to_string();
        let Some(host) = self.mcp_host(&server) else {
            let ids = self.mcp_ids();
            return Err(format!(
                "{} has no MCP server {server:?} on (it has: {})",
                self.opts.machine,
                if ids.is_empty() { "none".to_string() } else { ids.join(", ") }
            ));
        };
        let who = self.whose(str_of(&h, "token")).await?;
        let info =
            host.call("mcp.info", json!({}), Duration::from_secs(10), START_WAIT).await.map_err(|e| e.message)?;
        Ok((server, who, info))
    }

    /// Whose a session is, from its own board token (core's `oauth/person`), remembered ten minutes by
    /// the token's hash. The token is never kept or logged.
    async fn whose(&self, token: &str) -> Result<Who, String> {
        if token.trim().is_empty() {
            return Err("no board token: it says whose session this is".into());
        }
        let hash = format!("{:x}", Sha256::digest(token.as_bytes()));
        if let Some((at, who)) = self.mcp.who.lock().unwrap().get(&hash) {
            if at.elapsed() < WHO_FOR {
                return Ok(who.clone());
            }
        }
        let body = json!({"token": token});
        let (status, got) = self.core("POST", "/v1/node/agent/oauth/person", Map::new(), Some(body)).await?;
        if status == 404 {
            return Err("core doesn't know this session's board token".into());
        }
        if status >= 300 {
            return Err(format!("core answered {status} asking whose this session is: {}", detail(&got)));
        }
        let (member, person) = (str_of(&got, "member"), str_of(&got, "person"));
        if member.is_empty() || person.is_empty() {
            return Err("core didn't say whose this session is".into());
        }
        let who = Who { member: member.to_string(), person: person.to_string() };
        let mut all = self.mcp.who.lock().unwrap();
        all.retain(|_, (at, _)| at.elapsed() < WHO_FOR);
        all.insert(hash, (Instant::now(), who.clone()));
        Ok(who)
    }

    /// One call from a session, for its person. The extension is looked up each time, so a session
    /// carries on after it starts again or moves to a newer version.
    async fn mcp_answer(&self, server: &str, who: &Who, msg: &Value) -> Result<Value, String> {
        let host =
            self.mcp_host(server).ok_or_else(|| format!("{} doesn't have {server} on any more", self.opts.machine))?;
        let p = msg.get("params").cloned().unwrap_or(Value::Null);
        let person = who.person.as_str();
        let call = |method: &'static str, params: Value, wait: Duration| {
            let host = host.clone();
            async move { host.call(method, params, wait, START_WAIT).await.map_err(|e| e.message) }
        };
        match str_of(msg, "method") {
            "tools/list" => {
                let fresh = p.get("fresh").and_then(Value::as_bool).unwrap_or(false);
                call("mcp.list_tools", json!({"person": person, "fresh": fresh}), Duration::from_secs(120)).await
            }
            "tools/call" => {
                let arguments = p.get("arguments").filter(|a| !a.is_null()).cloned().unwrap_or_else(|| json!({}));
                call(
                    "mcp.call_tool",
                    json!({"person": person, "name": p.get("name"), "arguments": arguments}),
                    CALL_WAIT,
                )
                .await
            }
            "status" => call("mcp.status", json!({"person": person}), Duration::from_secs(60)).await,
            "sign_in" => self.start_sign_in(&host, person, Some(&who.member)).await,
            other => Err(format!("no method {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extensions::Options;
    use crate::secrets::Vault;
    use crate::stream::Stream;

    #[tokio::test]
    async fn only_its_person_signs_in_from_node_health() {
        let dir = std::env::temp_dir().join(format!("mbn-fix-sign-in-{}", std::process::id()));
        let x = Extensions::new(
            Options {
                extensions_dir: dir.join("ext"),
                state_dir: dir.join("state"),
                agent_config: dir.join("agent.toml"),
                allow_file: dir.join("allow.toml"),
                config_dir: dir.join("config"),
                node: "studio".into(),
                machine: "studio".into(),
                base_kinds: vec![],
                python: None,
                sdk: None,
                uv: None,
            },
            Stream::with_wait(Duration::from_millis(50), Default::default()),
            Vault::new(dir.join("k"), "studio".into(), dir.clone()),
        );
        // asked for by someone else: refused before anything starts, since the link signs in whoever opens it
        let no = x.fix_sign_in("spacesheep", "james", Some("ana"), Some("james")).await;
        assert_eq!(no.unwrap_err(), "only @james can sign in as @james");
        // by its person, or from the socket (no asker): on to the extension, which isn't running here
        for asker in [Some("james"), Some(""), None] {
            let no = x.fix_sign_in("spacesheep", "james", asker, None).await;
            assert_eq!(no.unwrap_err(), "spacesheep isn't running on studio");
        }
        let no = x.fix_sign_in("spacesheep", "../james", Some("../james"), None).await;
        assert_eq!(no.unwrap_err(), "no part \"../james\" under spacesheep");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
