//! MCP servers through the node (docs/dev/extensions.md, "MCP servers through the node"; MB-352): an
//! extension with `[mcp]` in its manifest runs here like any other, and the node does the
//! rest as the Python node's agent/integrations.py did, on the same wire, files and job kinds.
//!
//! - **Signing in:** core's `oauth_start` (from the apps) or a session's `sign_in` asks the extension
//!   for a link (`oauth.start`) and tells core its state. `oauth_code` takes the code from core, once,
//!   and hands it to the extension (`oauth.callback`). No message, result or log line has the code.
//! - **Tokens:** the extension's `oauth.load` and `oauth.save`, sealed to this machine's key in the
//!   vault, one item per person (`oauth.<extension>.<handle>`). Whose sign-ins this machine has used is
//!   kept in `integrations/people.json`, for node health (`health.check`'s `people`).
//! - **One refresher per token** (thread 10562 [10805]): core says which machine refreshes a person's tokens
//!   (`oauth.load`'s `refresh`) and reseals each new version to the others. Only a sign-in's save (its
//!   `state`) or the refresher's is taken; anyone else's is a 409 `not_refresher`, said and not tried again.
//!   `oauth.people` is whose this machine refreshes, so the extension refreshes them ahead of expiry.
//! - **Sessions:** `mcp.sock` in the state folder, owner-only. A session's end (`pointman mcp --server
//!   <id>`, mcp_bridge.rs) sends `{"hello": {"token", "server"}}` once, and core says whose the token
//!   is. Then `{"id", "method", "params"}` lines (tools/list, tools/call, status, sign_in) are answered
//!   for that person. The extension only hears the person's handle, and a session never sees an OAuth
//!   token.
//! - **The workspace's own** (mcp_records.rs): a server core keeps that signs in with OAuth runs here as an
//!   `[mcp]` extension the node makes up from its record ([`Extensions::set_record_servers`]): id the server's
//!   name, `[mcp] url` its URL, run by the SDK's `pointman_mcp_remote` on an environment of its own (pyenv.rs, from
//!   `record/uv.lock`). So core's sign-in jobs, the `oauth.<name>.<person>` vault items and `mcp.sock` work as for
//!   an installed one. Its tools answer only the agents core's list gives it; sign-ins are a person's, so those go
//!   through for anyone (mcpcore, thread 10562 [10594]). It isn't in every run, as an installed one is: only the
//!   agents it applies to get it, from their records.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use super::host::{Host, Launch, NodeMethods};
use super::manifest::Manifest;
use super::wire::{self, Call, Reply};
use super::{read_json, stop_and_wait, write_json, Extensions};
use crate::ipc::UnixStream;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::types::pointman::v1::{OauthCodeParams, OauthCodeResult, OauthStartParams, OauthStartResult};

/// Core's jobs for these: signing in.
pub const KINDS: &[&str] = &["oauth_start", "oauth_code"];

/// The server a session's hello names for the gateway (EXT-174, `pointman mcp --gateway`): each call then names its
/// server, any of the workspace's the session's agent is given, so one granted mid-turn is there at once.
pub const GATEWAY: &str = "*";

/// How long a session's person is remembered (WHO_SECONDS).
const WHO_FOR: Duration = Duration::from_secs(600);
/// A tool call's longest wait (CALL_SECONDS).
const CALL_WAIT: Duration = Duration::from_secs(660);
/// How long a call waits for its extension to be running (one starting again).
const START_WAIT: Duration = Duration::from_secs(30);

/// A workspace MCP server as the node runs it: its URL (http) or command and args (stdio), what it signs in with, and
/// the agents on this machine it answers tools for (EXT-174: every transport, so the gateway reaches each the same way).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RecordServer {
    pub url: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    /// http and stdio: the headers and env the node opened from its secrets, `{"headers": {…}, "env": {…}}`; None: it
    /// signs in with OAuth
    pub opened: Option<Opened>,
    pub agents: Vec<String>,
}

impl RecordServer {
    /// Whether `other` runs as the same process: anything but its agents the same.
    fn same_run(&self, other: &RecordServer) -> bool {
        (&self.url, &self.command, &self.args, &self.opened) == (&other.url, &other.command, &other.args, &other.opened)
    }
}

/// Secrets' values, opened: given to the server's process only, never shown (its Debug says so and no more).
#[derive(Clone, PartialEq, Default)]
pub struct Opened(pub zeroize::Zeroizing<String>);

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Opened(…)")
    }
}

/// What its made-up extension is written from: its packages, and the module it runs.
const RECORD_PYPROJECT: &str = include_str!("record/pyproject.toml");
const RECORD_LOCK: &str = include_str!("record/uv.lock");
const RECORD_MAIN: &str = "\"\"\"A workspace MCP server through the node: its extension, made up from core's record (node/src/extensions/mcp.rs).\"\"\"\n\nfrom pointman_mcp_remote import main\n\nmain()\n";
/// One with a key or none (EXT-174): the SDK's client, given what the node opened
const RECORD_CLIENT_MAIN: &str = "\"\"\"A workspace MCP server through the node: its extension, made up from core's record (node/src/extensions/mcp.rs).\"\"\"\n\nfrom pointman_mcp_client import main\n\nmain()\n";
/// What every made-up one's manifest says of its version.
const RECORD_VERSION: &str = "1.0.0";

/// A record's package in `dir`, each file written only when it isn't already as it should be, and its manifest.
fn record_package(dir: &Path, name: &str, server: &RecordServer) -> Result<Manifest, String> {
    let mcp = match &server.command {
        Some(command) => json!({"command": command, "args": server.args}),
        None => json!({"url": server.url}),
    };
    let main = if server.opened.is_some() { RECORD_CLIENT_MAIN } else { RECORD_MAIN };
    let manifest = json!({
        "extension": {"id": name, "name": name, "version": RECORD_VERSION, "publisher": "pointman",
                      "summary": format!("The workspace's MCP server {name}, through the node")},
        "run": {"command": ["python", "-m", "pointman_mcp_record"], "runtime": "python3.12"},
        "permissions": {"network": true},
        "mcp": mcp,
    });
    let text = toml::Value::try_from(&manifest).and_then(|v| toml::to_string(&v)).map_err(|e| e.to_string())?;
    let files: [(&str, &str); 5] = [
        ("extension.toml", &text),
        ("pyproject.toml", RECORD_PYPROJECT),
        ("uv.lock", RECORD_LOCK),
        ("pointman_mcp_record/__init__.py", ""),
        ("pointman_mcp_record/__main__.py", main),
    ];
    for (file, body) in files {
        let path = dir.join(file);
        if std::fs::read_to_string(&path).is_ok_and(|t| t == body) {
            continue;
        }
        std::fs::create_dir_all(path.parent().unwrap_or(dir)).map_err(|e| format!("{}: {e}", path.display()))?;
        std::fs::write(&path, body).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    // core's names aren't extension ids (a `-`, a digit first): read as a record's, not with Manifest::load's check
    let m: Manifest = toml::from_str(&text).map_err(|e| format!("its manifest: {e}"))?;
    if !crate::mcp_records::valid_name(m.id()) {
        return Err(format!("{name:?} isn't an MCP server's name"));
    }
    Ok(m)
}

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
    /// the workspace's OAuth servers this node runs as made-up extensions, by name
    records: Mutex<BTreeMap<String, RecordServer>>,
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
            records: Mutex::default(),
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

/// Core's reason in an error answer (/v1's `error.message`, else `detail`), short.
fn detail(body: &Value) -> String {
    let d = body.pointer("/error/message").or_else(|| body.get("detail"));
    let d = d.map(|d| d.as_str().map(str::to_string).unwrap_or_else(|| d.to_string()));
    d.unwrap_or_default().chars().take(200).collect()
}

fn done(message: String, result: Value) -> Outcome {
    Outcome { status: "done", message, result: Some(result) }
}

fn failed(message: String) -> Outcome {
    Outcome { status: "failed", message, result: None }
}

/// One of [`KINDS`]' params, read through its message.
enum OauthJob {
    Start(OauthStartParams),
    Code(OauthCodeParams),
}

/// `oauth_code`'s result: whom the extension signed in (a handle, null if it didn't say), and how many tools they
/// have now.
fn signed_in(person: Option<&str>, tools: i32) -> OauthCodeResult {
    let free = |v: Value| serde_json::from_value::<buffa_types::google::protobuf::Value>(v).ok();
    OauthCodeResult { person: free(json!(person)).into(), tools: free(json!(tools)).into(), ..Default::default() }
}

impl Extensions {
    /// Core's address: sign-in links send the browser back to its `/oauth/callback`.
    pub fn set_core_url(&self, server: &str) {
        let _ = self.mcp.redirect_uri.set(format!("{}/oauth/callback", server.trim_end_matches('/')));
    }

    /// Core's `/oauth/callback`: an account's sign-in link that comes back by redirect sends the browser there too
    /// (`credentials.sign_in`, MB-816). A sign-in is refused before core's address is known, rather than sent an empty
    /// one (MB-820).
    pub(super) fn redirect_or_refuse(&self) -> Result<String, String> {
        self.mcp.redirect_uri.get().cloned().ok_or_else(|| {
            format!("{} doesn't know the board's address yet: try again in a minute", self.opts.machine)
        })
    }

    /// The link people get for a sign-in that comes back by redirect (MB-820): core's `/oauth/go/<sha256 of state>`, on
    /// the same address as its `/oauth/callback`. Core 302s it to the provider's link, which it holds in memory, and
    /// the apps open only these in their sign-in window, so a finish token can't be slipped into one.
    pub(super) fn go_link(&self, state: &str) -> Result<String, String> {
        let back = self.redirect_or_refuse()?;
        let server = back.strip_suffix("/oauth/callback").unwrap_or(&back);
        Ok(format!("{server}/oauth/go/{:x}", Sha256::digest(state.as_bytes())))
    }

    /// An extension with `[mcp]` this node runs, by id (starting or running).
    fn mcp_host(&self, id: &str) -> Option<Arc<Host>> {
        self.hosts.lock().unwrap().get(id).filter(|h| h.manifest.mcp.is_some()).cloned()
    }

    fn mcp_ids(&self) -> Vec<String> {
        self.hosts.lock().unwrap().values().filter(|h| h.manifest.mcp.is_some()).map(|h| h.id.clone()).collect()
    }

    /// The installed MCP servers running here, which every woken run gets through the node (MB-256, wakes.rs's
    /// served_servers), and the socket sessions reach them on. The workspace's own aren't among them: only their
    /// agents get those, from their records.
    pub fn mcp_served(&self) -> (Vec<String>, PathBuf) {
        let records = self.mcp.records.lock().unwrap();
        let hosts = self.hosts.lock().unwrap();
        let running = hosts
            .values()
            .filter(|h| h.manifest.mcp.is_some() && h.state() == "running" && !records.contains_key(&h.id));
        (running.map(|h| h.id.clone()).collect(), self.mcp.socket.clone())
    }

    /// Whether `id` is one of the workspace's servers this node runs as a made-up extension.
    pub fn is_record(&self, id: &str) -> bool {
        self.mcp.records.lock().unwrap().contains_key(id)
    }

    fn records_dir(&self) -> PathBuf {
        self.opts.state_dir.join("mcp-servers")
    }

    /// A made-up extension's host, from its package in `root`.
    fn record_host(self: &Arc<Self>, root: PathBuf, manifest: Manifest, server: &RecordServer) -> Arc<Host> {
        // what it signs in with, opened, in its environment only (pointman_mcp_client reads it once and drops it)
        let env = server.opened.iter().map(|o| ("POINTMAN_MCP_SECRETS".to_string(), o.0.to_string())).collect();
        let launch = Launch {
            node: self.opts.node.clone(),
            machine: self.opts.machine.clone(),
            settings: json!({}),
            config_dir: self.opts.config_dir.join(manifest.id()),
            roots: vec![],
            env,
            python: self.opts.python.clone(),
            sdk: self.opts.sdk.clone(),
            uv: self.opts.uv.clone(),
        };
        let methods: Arc<dyn NodeMethods> = self.clone();
        let events = self.events.lock().unwrap().clone();
        Host::new(root, manifest, &self.ext_state(), launch, methods, events)
    }

    /// The workspace's servers on this machine (core's list, mcp_records.rs), each run as a made-up `[mcp]`
    /// extension: one new or with a new URL started (its package written first), one gone stopped and its package
    /// and environment removed, one whose agents changed only told. One with an installed extension's id is left to
    /// that (core refuses those names). What it did.
    pub async fn set_record_servers(self: &Arc<Self>, want: BTreeMap<String, RecordServer>) -> Vec<String> {
        let _moving = self.moving.lock().await;
        let installed = self.wanted();
        let had = self.mcp.records.lock().unwrap().clone();
        let mut done = vec![];
        for id in had.keys().filter(|id| !want.contains_key(*id)) {
            self.mcp.records.lock().unwrap().remove(id);
            let host = self.hosts.lock().unwrap().remove(id);
            if let Some(h) = host {
                stop_and_wait(&h).await;
            }
            let (package, env) = (self.records_dir().join(id), self.ext_state().join(id).join("venv"));
            let _ = tokio::task::spawn_blocking(move || {
                let _ = std::fs::remove_dir_all(package);
                let _ = std::fs::remove_dir_all(env);
            })
            .await;
            done.push(format!("stopped MCP server {id}"));
        }
        for (id, server) in &want {
            if installed.contains(id) {
                warn!("MCP server {id} is left to the extension {id} installed here");
                self.mcp.records.lock().unwrap().remove(id);
                continue;
            }
            let running = self.hosts.lock().unwrap().contains_key(id);
            self.mcp.records.lock().unwrap().insert(id.clone(), server.clone());
            if running && had.get(id).is_some_and(|h| h.same_run(server)) {
                continue;
            }
            let dir = self.records_dir().join(id);
            let (d, i, w) = (dir.clone(), id.clone(), server.clone());
            let manifest = match tokio::task::spawn_blocking(move || record_package(&d, &i, &w)).await {
                Ok(Ok(m)) => m,
                Ok(Err(e)) => {
                    warn!("MCP server {id} can't start: {e}");
                    continue;
                }
                Err(e) => {
                    warn!("MCP server {id} can't start: {e}");
                    continue;
                }
            };
            let old = self.hosts.lock().unwrap().remove(id);
            if let Some(old) = old {
                stop_and_wait(&old).await;
            }
            let host = self.record_host(dir, manifest, server);
            host.start();
            self.hosts.lock().unwrap().insert(id.clone(), host);
            done.push(format!("started MCP server {id}"));
        }
        if !done.is_empty() {
            self.offer();
            self.changed.notify_one();
        }
        self.mcp_listen();
        done
    }

    /// One of the workspace's servers started again (node health's restart fix).
    pub(super) async fn restart_record(self: &Arc<Self>, id: &str) -> Vec<String> {
        let _moving = self.moving.lock().await;
        let Some(server) = self.mcp.records.lock().unwrap().get(id).cloned() else { return vec![] };
        let dir = self.records_dir().join(id);
        let (d, i, w) = (dir.clone(), id.to_string(), server.clone());
        let manifest = match tokio::task::spawn_blocking(move || record_package(&d, &i, &w)).await {
            Ok(Ok(m)) => m,
            Ok(Err(e)) => return vec![format!("MCP server {id} can't start: {e}")],
            Err(e) => return vec![format!("MCP server {id} can't start: {e}")],
        };
        let old = self.hosts.lock().unwrap().remove(id);
        if let Some(old) = old {
            stop_and_wait(&old).await;
        }
        let host = self.record_host(dir, manifest, &server);
        host.start();
        self.hosts.lock().unwrap().insert(id.to_string(), host);
        self.offer();
        vec![format!("started MCP server {id} again")]
    }

    /// What core may send for them: the sign-in kinds while one runs.
    pub(super) fn mcp_kinds(&self, running: &[Arc<Host>]) -> Vec<String> {
        if !running.iter().any(|h| h.manifest.mcp.is_some()) {
            return vec![];
        }
        KINDS.iter().map(|k| k.to_string()).collect()
    }

    /// What `health.check` gets: an MCP server's people, whose sign-ins this machine has used, so it
    /// can say whose needs signing in again.
    pub(super) fn health_params(&self, host: &Host) -> wire::HealthCheckRequest {
        let people = if host.manifest.mcp.is_some() {
            self.mcp_people(&host.id).iter().map(|p| wire::member(p)).collect()
        } else {
            vec![]
        };
        wire::HealthCheckRequest { people, ..Default::default() }
    }

    // ------------------------------------------------------------ jobs from core

    /// `oauth_start` and `oauth_code`.
    pub(super) async fn perform_mcp(&self, cmd: &Command) -> Outcome {
        let job = if cmd.kind == "oauth_start" {
            jobparams::params(&cmd.params).map(OauthJob::Start)
        } else {
            jobparams::params(&cmd.params).map(OauthJob::Code)
        };
        let job = match job {
            Ok(job) => job,
            Err(e) => return failed(e),
        };
        let ext = match &job {
            OauthJob::Start(p) => p.extension.id.as_str(),
            OauthJob::Code(p) => p.extension.id.as_str(),
        };
        let Some(host) = self.mcp_host(ext) else {
            let what = if ext.is_empty() { "that extension" } else { ext };
            return failed(format!("{} doesn't have {what} on", self.opts.machine));
        };
        let name = name_of(&host);
        let out = match &job {
            OauthJob::Start(p) => self.oauth_start(&host, &name, p).await,
            OauthJob::Code(p) => self.oauth_code(&host, &name, p).await,
        };
        // never the code: the errors say what failed, and the code isn't in them
        out.unwrap_or_else(|e| failed(format!("{name}: {e}")))
    }

    async fn oauth_start(&self, host: &Arc<Host>, name: &str, p: &OauthStartParams) -> Result<Outcome, String> {
        let person = p.person.name.as_str();
        if person.is_empty() {
            return Err("who's signing in? (no person)".into());
        }
        let started_by = Some(p.started_by.name.as_str()).filter(|n| !n.is_empty());
        let out = self.start_sign_in(host, person, started_by).await?;
        Ok(match out.url.as_deref().filter(|u| !u.is_empty()) {
            Some(url) => {
                let r = OauthStartResult { url: Some(url.into()), ..Default::default() };
                done(format!("Open the link to sign in to {name}"), jobparams::value(&r))
            }
            None => {
                let r = OauthStartResult { signed_in: Some(true), ..Default::default() };
                done(format!("Already signed in to {name}"), jobparams::value(&r))
            }
        })
    }

    async fn oauth_code(&self, host: &Arc<Host>, name: &str, p: &OauthCodeParams) -> Result<Outcome, String> {
        let state = p.state.as_str();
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
        let back = wire::OauthCallbackRequest {
            state: state.to_string(),
            code: code.to_string(),
            iss: got.get("iss").and_then(Value::as_str).map(str::to_string),
            ..Default::default()
        };
        let out = host.call(&back, Duration::from_secs(120), START_WAIT).await.map_err(|e| e.message)?;
        let person = wire::handle_of(&out.person).map(str::to_string);
        let shown = person.as_deref().unwrap_or("?");
        Ok(done(format!("Signed in to {name} for @{shown}"), jobparams::value(&signed_in(person.as_deref(), out.tools))))
    }

    /// The extension's sign-in link for `person`, and core told its state (so the code comes back to
    /// this machine). An answer without a link: they're signed in already.
    async fn start_sign_in(
        &self,
        host: &Arc<Host>,
        person: &str,
        started_by: Option<&str>,
    ) -> Result<wire::OauthStartResponse, String> {
        let redirect = self.mcp.redirect_uri.get().ok_or("this node doesn't know core's address")?;
        let ask = wire::OauthStartRequest {
            person: wire::member(person).into(),
            redirect_uri: redirect.to_string(),
            ..Default::default()
        };
        let mut out = host.call(&ask, Duration::from_secs(90), START_WAIT).await.map_err(|e| e.message)?;
        if let Some(page) = out.url.clone().filter(|u| !u.is_empty()) {
            let state = out.state.clone().filter(|s| !s.is_empty()).ok_or("the extension's sign-in link has no state")?;
            // core keeps the provider's link (with its state) in memory, and everyone gets core's go link instead,
            // which only the apps' sign-in window opens (MB-820)
            let body = json!({"state": state, "extension": host.id, "person": person, "url": page,
                              "machine": self.opts.machine, "started_by": started_by});
            let (status, got) = self.core("POST", "/v1/node/agent/oauth/states", Map::new(), Some(body)).await?;
            if status >= 300 {
                return Err(format!("core didn't take the sign-in ({status}): {}", detail(&got)));
            }
            out.url = Some(self.go_link(&state)?);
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
        Ok(match out.url.as_deref().filter(|u| !u.is_empty()) {
            Some(url) => {
                json!({"ok": true, "message": format!("Open the link to sign in to {name} as @{own}"), "url": url})
            }
            None => json!({"ok": true, "message": format!("@{own} is signed in to {name} already"), "signed_in": true}),
        })
    }

    // ------------------------------------------------------------ the person's tokens, in the vault

    /// The extension's `oauth.load` and `oauth.save`: its person's tokens, sealed to this machine's key, and
    /// whether this machine refreshes them. And `oauth.people`: whose this machine refreshes.
    pub(super) async fn oauth(&self, manifest: &Manifest, call: Call) -> Result<Reply, String> {
        let (ext, machine) = (manifest.id(), self.opts.machine.as_str());
        let method = call.method();
        let (person, save) = match call {
            Call::OauthPeople(_) => {
                return self.refreshes(ext).await.map(|people| {
                    Reply::OauthPeople(wire::OauthPeopleResponse {
                        people: people.iter().map(|p| wire::member(p)).collect(),
                        ..Default::default()
                    })
                });
            }
            Call::OauthLoad(r) => (r.person, None),
            Call::OauthSave(r) => (r.person.clone(), Some(r)),
            other => return Err(format!("no method {}", other.method())),
        };
        let person = wire::handle_of(&person).unwrap_or("").to_string();
        let person = person.as_str();
        if person.is_empty() {
            return Err(format!("{method}: whose? (no person)"));
        }
        let key = self.vault.key().map_err(|e| {
            format!("{machine}'s key for secrets isn't set up yet (approve it in Settings › Machines): {e}")
        })?;
        let Some(save) = save else {
            let mut q = Map::new();
            q.insert("extension".into(), json!(ext));
            q.insert("person".into(), json!(person));
            q.insert("machine".into(), json!(machine));
            let (status, got) = self.core("GET", "/v1/node/agent/oauth/tokens", q, None).await?;
            if status == 404 {
                return Ok(Reply::OauthLoad(Default::default())); // not signed in here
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
            // a core from before one refresher per token doesn't say: every machine refreshes its own
            let refresh = got.get("refresh").and_then(Value::as_bool).unwrap_or(true);
            return Ok(Reply::OauthLoad(wire::OauthLoadResponse {
                data: Some(wire::to_struct(&data)).into(),
                refresh,
                ..Default::default()
            }));
        };
        // a sign-in's first save says which sign-in it is (the state whose code this machine took), so core
        // takes it from any machine; any other save is a refresh, which only the refresher may make
        let mut ask = json!({"extension": ext, "person": person, "machine": machine});
        if let Some(state) = save.state.as_deref().filter(|s| !s.is_empty()) {
            ask["state"] = json!(state);
        }
        let (status, got) = self.core("POST", "/v1/node/agent/oauth/tokens", Map::new(), Some(ask)).await?;
        if status == 409 && got.pointer("/error/code").and_then(Value::as_str) == Some("not_refresher") {
            let why = format!(
                "{machine} doesn't refresh @{person}'s {ext} sign-in (another machine does), so core didn't take \
                 this version: {}",
                detail(&got)
            );
            warn!("{why}");
            return Err(why);
        }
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
        let data = save.data.as_option().map(wire::from_struct).unwrap_or_else(|| json!({}));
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
        Ok(Reply::OauthSave(Default::default()))
    }

    /// The people whose tokens for an extension this machine refreshes, from core
    /// (`GET …/oauth/refreshes`). A core from before that lets every machine refresh its own: the
    /// people whose sign-ins this machine has used.
    async fn refreshes(&self, ext: &str) -> Result<Vec<String>, String> {
        let mut q = Map::new();
        q.insert("machine".into(), json!(self.opts.machine));
        let (status, got) = self.core("GET", "/v1/node/agent/oauth/refreshes", q, None).await?;
        if status == 404 {
            return Ok(self.mcp_people(ext));
        }
        if status >= 300 {
            return Err(format!(
                "core answered {status} asking whose sign-ins {} refreshes: {}",
                self.opts.machine,
                detail(&got)
            ));
        }
        let mut people: Vec<String> = got
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| str_of(r, "extension") == ext)
            .map(|r| str_of(r, "person").to_string())
            .filter(|p| !p.is_empty())
            .collect();
        people.sort();
        people.dedup();
        Ok(people)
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
                    ok["name"] = json!(info.name);
                    if let Some(instructions) = &info.instructions {
                        ok["instructions"] = json!(instructions);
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
    async fn mcp_hello(&self, hello: &Value) -> Result<(String, Who, wire::McpInfoResponse), String> {
        let h = hello.get("hello").cloned().unwrap_or(Value::Null);
        let server = str_of(&h, "server").to_string();
        if server == GATEWAY {
            let who = self.whose(str_of(&h, "token")).await?;
            let info = wire::McpInfoResponse {
                name: "Pointman tools".into(),
                instructions: Some("The workspace's MCP servers you're given, by name: list_tools, then call_tool. \
                                    One an owner gives you while you work is here at once."
                    .into()),
                ..Default::default()
            };
            return Ok((server, who, info));
        }
        let Some(host) = self.mcp_host(&server) else {
            let ids = self.mcp_ids();
            return Err(format!(
                "{} has no MCP server {server:?} on (it has: {})",
                self.opts.machine,
                if ids.is_empty() { "none".to_string() } else { ids.join(", ") }
            ));
        };
        let who = self.whose(str_of(&h, "token")).await?;
        let info = host.call(&wire::McpInfoRequest::default(), Duration::from_secs(10), START_WAIT).await;
        Ok((server, who, info.map_err(|e| e.message)?))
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
        if server == GATEWAY {
            return self.gateway_answer(who, msg).await;
        }
        let host =
            self.mcp_host(server).ok_or_else(|| format!("{} doesn't have {server} on any more", self.opts.machine))?;
        let p = msg.get("params").cloned().unwrap_or(Value::Null);
        let person = who.person.as_str();
        // the workspace's own answer tools only for the agents core gives them to
        let method = str_of(msg, "method");
        if matches!(method, "tools/list" | "tools/call") {
            let refused = self.mcp.records.lock().unwrap().get(server).is_some_and(|s| !s.agents.contains(&who.member));
            if refused {
                return Err(format!("@{} isn't given the MCP server {server} in the workspace's settings", who.member));
            }
        }
        // the session's own protocol (mcp.sock, mcp_bridge.rs) keeps its shape; the extension's answers are read
        // into their messages and written out as it has them
        let (person_ref, wait) = (wire::member(person), START_WAIT);
        match str_of(msg, "method") {
            "tools/list" => {
                let ask = wire::McpListToolsRequest {
                    person: person_ref.into(),
                    fresh: p.get("fresh").and_then(Value::as_bool).unwrap_or(false),
                    ..Default::default()
                };
                let got = host.call(&ask, Duration::from_secs(120), wait).await.map_err(|e| e.message)?;
                let tools: Vec<Value> = got.tools.iter().map(wire::from_struct).collect();
                Ok(json!({"signed_in": got.signed_in, "tools": tools}))
            }
            "tools/call" => {
                let ask = wire::McpCallToolRequest {
                    person: person_ref.into(),
                    name: p.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                    arguments: wire::to_struct(p.get("arguments").unwrap_or(&Value::Null)).into(),
                    ..Default::default()
                };
                let got = host.call(&ask, CALL_WAIT, wait).await.map_err(|e| e.message)?;
                Ok(got.result.as_option().map(wire::from_struct).unwrap_or_else(|| json!({})))
            }
            "status" => {
                let ask = wire::McpStatusRequest { person: person_ref.into(), ..Default::default() };
                let got = host.call(&ask, Duration::from_secs(60), wait).await.map_err(|e| e.message)?;
                Ok(json!({"signed_in": got.signed_in, "url": got.url}))
            }
            "sign_in" => {
                let got = self.start_sign_in(&host, person, Some(&who.member)).await?;
                Ok(json!({"signed_in": got.signed_in, "url": got.url, "state": got.state, "expires_in": got.expires_in}))
            }
            other => Err(format!("no method {other}")),
        }
    }

    /// A gateway session's call (EXT-174): `servers`, the workspace's ones its agent is given here, as they are now;
    /// else `tools/list` or `tools/call` for the server its params name, as that server's own session would ask.
    async fn gateway_answer(&self, who: &Who, msg: &Value) -> Result<Value, String> {
        let p = msg.get("params").cloned().unwrap_or(Value::Null);
        match str_of(msg, "method") {
            "servers" => {
                let records = self.mcp.records.lock().unwrap();
                let mine = records.iter().filter(|(_, s)| s.agents.contains(&who.member)).map(|(id, _)| id.clone());
                Ok(json!(mine.collect::<Vec<_>>()))
            }
            method @ ("tools/list" | "tools/call") => {
                let server = str_of(&p, "server").to_string();
                // only the workspace's own, which core gives agents one by one: not another gateway, not an installed one
                if server == GATEWAY || !self.mcp.records.lock().unwrap().contains_key(&server) {
                    return Err(format!("@{} has no MCP server {server:?} here: list_tools says which", who.member));
                }
                Box::pin(self.mcp_answer(&server, who, &json!({"method": method, "params": p}))).await
            }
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
                config_dir: dir.join("config"),
                node: "studio".into(),
                machine: "studio".into(),
                base_kinds: vec![],
                python: None,
                sdk: None,
                uv: crate::uv::Uv::none("none in tests"),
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

        // core's jobs, as the fixtures have them: read through their messages to the extension they name
        for kind in KINDS {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../proto/fixtures/jobs/{kind}.json"));
            let job: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            let cmd = Command {
                id: 1,
                kind: kind.to_string(),
                params: crate::jobs::fixture_params(kind),
                machine: None,
                created_at: None,
                created_by: None,
            };
            let out = x.perform_mcp(&cmd).await;
            assert_eq!((out.status, out.message.as_str()), ("failed", "studio doesn't have linear on"), "{kind}");
            let bad = Command { params: json!({"extension": "linear", "person": 7, "state": 7}), ..cmd };
            let out = x.perform_mcp(&bad).await;
            assert!(out.message.starts_with("Oauth") && out.message.contains("Params: "), "{kind}: {}", out.message);
            if *kind == "oauth_code" {
                // the extension's answer (TYPES-9): whom it signed in, by handle, and how many tools they have
                assert_eq!(jobparams::value(&signed_in(Some("james"), 2)), job["result"]);
                assert_eq!(jobparams::value(&signed_in(None, 0)), json!({"person": null, "tools": 0}));
            } else {
                let r =
                    OauthStartResult { url: job["result"]["url"].as_str().map(str::to_string), ..Default::default() };
                assert_eq!(jobparams::value(&r), job["result"]);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
