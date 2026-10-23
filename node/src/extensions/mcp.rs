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
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use super::host::{Host, Launch, NodeMethods};
use super::manifest::Manifest;
use super::{read_json, stop_and_wait, write_json, Extensions};
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::types::pointman::v1::{OauthCodeParams, OauthCodeResult, OauthStartParams, OauthStartResult};

/// Core's jobs for these: signing in.
pub const KINDS: &[&str] = &["oauth_start", "oauth_code"];

/// How long a session's person is remembered (WHO_SECONDS).
const WHO_FOR: Duration = Duration::from_secs(600);
/// A tool call's longest wait (CALL_SECONDS).
const CALL_WAIT: Duration = Duration::from_secs(660);
/// How long a call waits for its extension to be running (one starting again).
const START_WAIT: Duration = Duration::from_secs(30);

/// A workspace MCP server that signs in with OAuth, as the node runs it: its URL, and the agents on this machine
/// it answers tools for.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RecordServer {
    pub url: String,
    pub agents: Vec<String>,
}

/// What its made-up extension is written from: its packages, and the module it runs.
const RECORD_PYPROJECT: &str = include_str!("record/pyproject.toml");
const RECORD_LOCK: &str = include_str!("record/uv.lock");
const RECORD_MAIN: &str = "\"\"\"A workspace MCP server through the node: its extension, made up from core's record (node/src/extensions/mcp.rs).\"\"\"\n\nfrom pointman_mcp_remote import main\n\nmain()\n";
/// What every made-up one's manifest says of its version.
const RECORD_VERSION: &str = "1.0.0";

/// A record's package in `dir`, each file written only when it isn't already as it should be, and its manifest.
fn record_package(dir: &Path, name: &str, url: &str) -> Result<Manifest, String> {
    let manifest = json!({
        "extension": {"id": name, "name": name, "version": RECORD_VERSION, "publisher": "pointman",
                      "summary": format!("The workspace's MCP server {name}, through the node")},
        "run": {"command": ["python", "-m", "pointman_mcp_record"], "runtime": "python3.12"},
        "permissions": {"network": true},
        "mcp": {"url": url},
    });
    let text = toml::Value::try_from(&manifest).and_then(|v| toml::to_string(&v)).map_err(|e| e.to_string())?;
    let files: [(&str, &str); 5] = [
        ("extension.toml", &text),
        ("pyproject.toml", RECORD_PYPROJECT),
        ("uv.lock", RECORD_LOCK),
        ("pointman_mcp_record/__init__.py", ""),
        ("pointman_mcp_record/__main__.py", RECORD_MAIN),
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

/// `oauth_code`'s result: whom it signed in, and the tools they have, as the extension says them (null if it
/// doesn't).
fn signed_in(out: &Value) -> OauthCodeResult {
    let free = |k: &str| -> Option<buffa_types::google::protobuf::Value> {
        serde_json::from_value(out.get(k).cloned().unwrap_or(Value::Null)).ok()
    };
    OauthCodeResult { person: free("person").into(), tools: free("tools").into(), ..Default::default() }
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
    fn record_host(self: &Arc<Self>, root: PathBuf, manifest: Manifest) -> Arc<Host> {
        let launch = Launch {
            node: self.opts.node.clone(),
            machine: self.opts.machine.clone(),
            settings: json!({}),
            config_dir: self.opts.config_dir.join(manifest.id()),
            roots: vec![],
            env: vec![],
            python: self.opts.python.clone(),
            sdk: self.opts.sdk.clone(),
            uv: self.opts.uv.clone(),
        };
        let methods: Arc<dyn NodeMethods> = self.clone();
        let events = self.events.lock().unwrap().clone();
        Host::new(root, manifest, &self.ext_state(), launch, methods, events)
    }

    /// The workspace's OAuth servers on this machine (core's list, mcp_records.rs), each run as a made-up `[mcp]`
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
            if running && had.get(id).is_some_and(|h| h.url == server.url) {
                continue;
            }
            let dir = self.records_dir().join(id);
            let (d, i, u) = (dir.clone(), id.clone(), server.url.clone());
            let manifest = match tokio::task::spawn_blocking(move || record_package(&d, &i, &u)).await {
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
            let host = self.record_host(dir, manifest);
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
        let (d, i, u) = (dir.clone(), id.to_string(), server.url.clone());
        let manifest = match tokio::task::spawn_blocking(move || record_package(&d, &i, &u)).await {
            Ok(Ok(m)) => m,
            Ok(Err(e)) => return vec![format!("MCP server {id} can't start: {e}")],
            Err(e) => return vec![format!("MCP server {id} can't start: {e}")],
        };
        let old = self.hosts.lock().unwrap().remove(id);
        if let Some(old) = old {
            stop_and_wait(&old).await;
        }
        let host = self.record_host(dir, manifest);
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
    pub(super) fn health_params(&self, host: &Host) -> Value {
        if host.manifest.mcp.is_some() {
            json!({"people": self.mcp_people(&host.id)})
        } else {
            json!({})
        }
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
            OauthJob::Start(p) => p.extension.as_str(),
            OauthJob::Code(p) => p.extension.as_str(),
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
        let person = p.person.as_str();
        if person.is_empty() {
            return Err("who's signing in? (no person)".into());
        }
        let out = self.start_sign_in(host, person, p.started_by.as_deref()).await?;
        Ok(match out.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()) {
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
        let back = json!({"state": state, "code": code, "iss": got.get("iss").cloned().unwrap_or(Value::Null)});
        let out =
            host.call("oauth.callback", back, Duration::from_secs(120), START_WAIT).await.map_err(|e| e.message)?;
        let shown = out.get("person").and_then(Value::as_str).unwrap_or("?");
        Ok(done(format!("Signed in to {name} for @{shown}"), jobparams::value(&signed_in(&out))))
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

    /// The extension's `oauth.load` and `oauth.save`: its person's tokens, sealed to this machine's key, and
    /// whether this machine refreshes them. And `oauth.people`: whose this machine refreshes.
    pub(super) async fn oauth(&self, manifest: &Manifest, method: &str, p: Value) -> Result<Value, String> {
        let (ext, machine) = (manifest.id(), self.opts.machine.as_str());
        if method == "oauth.people" {
            return self.refreshes(ext).await.map(|people| json!({"people": people}));
        }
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
            // a core from before one refresher per token doesn't say: every machine refreshes its own
            let refresh = got.get("refresh").and_then(Value::as_bool).unwrap_or(true);
            return Ok(json!({"data": data, "refresh": refresh}));
        }
        // a sign-in's first save says which sign-in it is (the state whose code this machine took), so core
        // takes it from any machine; any other save is a refresh, which only the refresher may make
        let mut ask = json!({"extension": ext, "person": person, "machine": machine});
        if let Some(state) = p.get("state").and_then(Value::as_str).filter(|s| !s.is_empty()) {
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
        // the workspace's own answer tools only for the agents core gives them to
        let method = str_of(msg, "method");
        if matches!(method, "tools/list" | "tools/call") {
            let refused = self.mcp.records.lock().unwrap().get(server).is_some_and(|s| !s.agents.contains(&who.member));
            if refused {
                return Err(format!("@{} isn't given the MCP server {server} in the workspace's settings", who.member));
            }
        }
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
                params: job["params"].clone(),
                machine: None,
                created_by: None,
            };
            let out = x.perform_mcp(&cmd).await;
            assert_eq!((out.status, out.message.as_str()), ("failed", "studio doesn't have linear on"), "{kind}");
            let bad = Command { params: json!({"extension": "linear", "person": 7, "state": 7}), ..cmd };
            let out = x.perform_mcp(&bad).await;
            assert_eq!(out.message, "person: 7 isn't text", "{kind}");
            if *kind == "oauth_code" {
                let said = json!({"person": "james@example.com", "tools": [{"name": "list_issues"}, {"name": "create_issue"}]});
                assert_eq!(jobparams::value(&signed_in(&said)), job["result"]);
                assert_eq!(jobparams::value(&signed_in(&json!({"ok": true}))), json!({"person": null, "tools": null}));
            } else {
                let r =
                    OauthStartResult { url: job["result"]["url"].as_str().map(str::to_string), ..Default::default() };
                assert_eq!(jobparams::value(&r), job["result"]);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
