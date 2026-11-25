//! The workspace's MCP servers, from core (James, thread 9927 [10559]; the plan in #pm-agents 10562): core keeps
//! them and is the only source of an agent's servers beyond the board, its project's own and the node's extensions.
//! Nothing comes from `~/.claude.json`'s user scope any more, and `mcp = "board"` sessions start with
//! `--strict-mcp-config` (wakes.rs).
//!
//! - **Records:** `agent.wake` (and a move) carries `mcp_records`, the servers that apply to the agent on this
//!   machine: `{name, transport, url, command, args, headers, env, auth, secrets}`. A header's or env's value is
//!   `secret:NAME`, never the value itself; `secrets` has each one sealed to this machine, or null until core has
//!   had it sealed here (an `mcp.changed` follows once it is).
//! - **Entries** in a session's MCP config: `http` as `{type: http, url, headers}` and `stdio` as `{type: stdio,
//!   command, args, env}`, each secret opened here from its seal; an `oauth` one through the node (`pointman-node
//!   mcp --server <name>`), whose extension the node makes up from the record (extensions/mcp.rs). A server whose
//!   secret is missing or won't open is left out, with a warning that names the server and the secret, never a
//!   value.
//! - **stdio** runs on every node it's added to: its command is the workspace's, as an extension's is (James,
//!   thread 649 [12181]).
//! - **Changes:** core's job `mcp.changed {agents}`. The node gets `GET /v1/node/agent/mcp-servers` again, keeps
//!   each agent's records with its session (wakes.json), rewrites its MCP file, and restarts it when it's next idle
//!   (restarts.rs). The same at the node's start, for any whose records changed while it was down.
//! - **Node health:** a part `mcp-server/<name>` for each server on this machine, saying why one is left out here.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};
use tracing::{info, warn};
use zeroize::Zeroizing;

use crate::health::common::Part;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::restarts::Restarts;
use crate::secrets::Vault;
use crate::stream::Stream;
use crate::types::pointman::v1::{mcp_record, mcp_server, McpChangedParams, McpChangedResult, McpRecord};
use crate::wakes::Waker;

/// Core's job for these.
pub const KINDS: [&str; 1] = ["mcp.changed"];

pub fn is_mcp_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// A value that names a secret: `secret:NAME`.
const SECRET: &str = "secret:";

fn null_as_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Option::<T>::deserialize(d).map(Option::unwrap_or_default)
}

/// A secret sealed to this machine: what opens it is this machine's key and the secret's id.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Sealed {
    pub secret_id: i64,
    pub sealed: String,
}

/// One of the workspace's MCP servers, as core sends it for this machine.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Record {
    pub name: String,
    /// `http` or `stdio`
    #[serde(default, deserialize_with = "null_as_default")]
    pub transport: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub args: Vec<String>,
    /// Each value `secret:NAME`
    #[serde(default, deserialize_with = "null_as_default")]
    pub headers: BTreeMap<String, String>,
    /// Each value `secret:NAME`
    #[serde(default, deserialize_with = "null_as_default")]
    pub env: BTreeMap<String, String>,
    /// `none`, `header` or `oauth`; left out, `header` if it has headers, else `none`
    #[serde(default, deserialize_with = "null_as_default")]
    pub auth: String,
    /// Each secret it names, sealed to this machine; null until core has had it sealed here
    #[serde(default, deserialize_with = "null_as_default")]
    pub secrets: BTreeMap<String, Option<Sealed>>,
}

/// A server's name: `^[a-z0-9][a-z0-9_-]{0,31}$`, and none of the board's own (core refuses those too).
pub fn valid_name(s: &str) -> bool {
    let mut c = s.chars();
    (1..=32).contains(&s.len())
        && c.next().is_some_and(|f| f.is_ascii_lowercase() || f.is_ascii_digit())
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_' || x == '-')
        && !crate::wakes::BOARD_NAMES.contains(&s)
        && !s.starts_with("pointman-")
}

fn valid_secret_name(s: &str) -> bool {
    (1..=64).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn valid_header(s: &str) -> bool {
    (1..=128).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

fn valid_env(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Record {
    /// Core's record (jobs.proto's McpRecord) as the node keeps it, in wakes.json too: its words as today's JSON
    /// has them, and each seal with its secret's number.
    pub fn of(r: &McpRecord) -> Result<Record, String> {
        let transport = match r.transport.and_then(|t| t.as_known()) {
            Some(mcp_server::Transport::TRANSPORT_HTTP) => "http",
            Some(mcp_server::Transport::TRANSPORT_STDIO) => "stdio",
            _ => "",
        };
        let auth = match r.auth.and_then(|a| a.as_known()) {
            Some(mcp_record::Auth::AUTH_NONE) => "none",
            Some(mcp_record::Auth::AUTH_HEADER) => "header",
            Some(mcp_record::Auth::AUTH_OAUTH) => "oauth",
            _ => "",
        };
        let mut secrets = BTreeMap::new();
        for (name, seal) in &r.secrets {
            let sealed = match (seal.secret_version.as_option(), &seal.sealed) {
                // not sealed to this machine yet
                (None, None) => None,
                (Some(id), Some(sealed)) => {
                    let secret_id = crate::jobs::id_number(&id.id)
                        .ok_or_else(|| format!("its secret {name}'s id {:?} isn't core's", id.id))?;
                    Some(Sealed { secret_id, sealed: sealed.clone() })
                }
                _ => return Err(format!("its secret {name}'s seal isn't whole")),
            };
            secrets.insert(name.clone(), sealed);
        }
        Ok(Record {
            name: r.name.clone(),
            transport: transport.into(),
            url: r.url.clone(),
            command: r.command.clone(),
            args: r.args.clone(),
            headers: r.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            env: r.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            auth: auth.into(),
            secrets,
        })
    }

    /// Its `auth`, as core reads one that's left out.
    pub fn auth(&self) -> &str {
        match self.auth.as_str() {
            "" if self.headers.is_empty() => "none",
            "" => "header",
            a => a,
        }
    }

    /// What's wrong with it as the node takes one, if anything.
    pub fn check(&self) -> Result<(), String> {
        if !valid_name(&self.name) {
            return Err(format!("{:?} isn't an MCP server's name", self.name));
        }
        let auth = self.auth();
        match self.transport.as_str() {
            "http" => {
                let url = self.url.as_deref().unwrap_or_default();
                if !(url.starts_with("https://") || url.starts_with("http://")) || url.chars().any(char::is_whitespace)
                {
                    return Err("an http server's url is http:// or https://".into());
                }
                if !self.env.is_empty() {
                    return Err("an http server has no env".into());
                }
            }
            "stdio" => {
                if self.command.as_deref().is_none_or(|c| c.trim().is_empty()) {
                    return Err("a stdio server has a command".into());
                }
                if !self.headers.is_empty() || auth != "none" {
                    return Err("a stdio server has no headers or sign-in".into());
                }
            }
            other => return Err(format!("transport {other:?}: http or stdio")),
        }
        match auth {
            "none" | "header" => {}
            "oauth" if self.headers.is_empty() => {}
            "oauth" => return Err("an OAuth server has no headers".into()),
            other => return Err(format!("auth {other:?}: none, header or oauth")),
        }
        if let Some(k) = self.headers.keys().find(|k| !valid_header(k)) {
            return Err(format!("{k:?} isn't a header's name"));
        }
        if let Some(k) = self.env.keys().find(|k| !valid_env(k)) {
            return Err(format!("{k:?} isn't an environment variable's name"));
        }
        for (k, v) in self.headers.iter().chain(&self.env) {
            if !v.strip_prefix(SECRET).is_some_and(valid_secret_name) {
                return Err(format!("{k}'s value isn't a secret:NAME"));
            }
        }
        Ok(())
    }
}

/// Records as they're read, each with its name: those that check, and why each other one was left out.
fn checked(items: impl IntoIterator<Item = (String, Result<Record, String>)>) -> (Vec<Record>, Vec<String>) {
    let (mut ok, mut problems) = (Vec::new(), Vec::new());
    for (name, got) in items {
        match got.and_then(|r| {
            r.check()?;
            Ok(r)
        }) {
            Ok(r) if ok.iter().any(|o: &Record| o.name == r.name) => {
                problems.push(format!("MCP server {name}: there's one already"))
            }
            Ok(r) => ok.push(r),
            Err(why) => problems.push(format!("MCP server {name}: {why}")),
        }
    }
    (ok, problems)
}

/// A record's name in what's said of it.
fn shown(name: &str) -> String {
    if name.is_empty() { "?" } else { name }.to_string()
}

/// Core's records for an agent, typed (an `agent.wake`'s or an `agents.move`'s `mcp_records`): those that check,
/// and why each other one was left out.
pub fn records(items: &[McpRecord]) -> (Vec<Record>, Vec<String>) {
    checked(items.iter().map(|r| (shown(&r.name), Record::of(r))))
}

/// Records in today's JSON, each read as an McpRecord (a socket's move, core's list): those that check, and why
/// each other one was left out. Anything but a list of objects (or null) is refused whole.
pub fn parse(v: Option<&Value>) -> Result<(Vec<Record>, Vec<String>), String> {
    let items = match v {
        None | Some(Value::Null) => return Ok((vec![], vec![])),
        Some(Value::Array(a)) => a,
        Some(_) => return Err("mcp_records: a list of MCP servers".into()),
    };
    Ok(checked(items.iter().map(|item| match jobparams::v1::<McpRecord>(item) {
        Ok(r) => (shown(&r.name), Record::of(&r)),
        // one that doesn't read: named as it's sent
        Err(e) => (item.get("name").and_then(Value::as_str).unwrap_or("?").to_string(), Err(e)),
    })))
}

// ------------------------------------------------------------------------------- entries

/// What a record's entry is made with here.
pub struct Here<'a> {
    /// This machine's vault, whose key opens the secrets
    pub vault: Option<&'a Vault>,
    pub machine: &'a str,
    /// This node's own program, for an OAuth server through it
    pub exe: &'a Path,
    /// `mcp.sock`, where the node serves OAuth servers to sessions; None without its extensions
    pub socket: Option<&'a Path>,
    /// The agent's board token, which says whose session it is
    pub token: &'a str,
}

/// A secret's value from what its seal opens to: a `.env`'s variable named `name` (else its only one), or a whole
/// file's text, trimmed. Its errors never hold a value.
pub fn value_of(name: &str, payload: &[u8]) -> Result<String, String> {
    let kind = serde_json::from_slice::<Value>(payload).ok().and_then(|p| p["kind"].as_str().map(str::to_string));
    let value = match kind.as_deref() {
        Some("env") => {
            let vars = pointman_vault::environment(payload).map_err(|e| e.to_string())?;
            let one = vars.iter().find(|(k, _)| k == name).or(if vars.len() == 1 { vars.first() } else { None });
            match one {
                Some((_, v)) => v.clone(),
                None => {
                    let has: Vec<&str> = vars.iter().map(|(k, _)| k.as_str()).collect();
                    return Err(format!("it sets no {name} (it sets {})", has.join(", ")));
                }
            }
        }
        Some("file") => {
            let (_, bytes) = pointman_vault::file_bytes(payload).map_err(|e| e.to_string())?;
            String::from_utf8(bytes).map_err(|_| "its file isn't text".to_string())?.trim().to_string()
        }
        _ => return Err("it isn't one this node can read".into()),
    };
    if value.is_empty() {
        return Err("it's empty".into());
    }
    if value.contains(['\n', '\r']) {
        return Err("it has a line break in it".into());
    }
    Ok(value)
}

/// The secret `name` a record names, opened here.
fn open(r: &Record, name: &str, here: &Here) -> Result<String, String> {
    let sealed = match r.secrets.get(name) {
        Some(Some(s)) => s,
        Some(None) => return Err(format!("its secret {name} isn't sealed to {} yet", here.machine)),
        None => return Err(format!("core didn't send its secret {name}")),
    };
    let vault = here.vault.ok_or_else(|| format!("its secret {name}: this node has no vault"))?;
    let key = vault.key().map_err(|e| format!("its secret {name}: this machine's key for secrets: {e}"))?;
    let payload = Zeroizing::new(
        pointman_vault::unseal(&sealed.sealed, &key, sealed.secret_id)
            .map_err(|e| format!("its secret {name} won't open on {}: {e}", here.machine))?,
    );
    value_of(name, &payload).map_err(|e| format!("its secret {name}: {e}"))
}

/// `{K: "secret:NAME"}` with each value opened.
fn opened(r: &Record, names: &BTreeMap<String, String>, here: &Here) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (k, v) in names {
        let name = v.strip_prefix(SECRET).unwrap_or(v);
        out.insert(k.clone(), Value::String(open(r, name, here)?));
    }
    Ok(out)
}

/// A record's entry in a session's MCP config, or why it's left out here.
pub fn entry(r: &Record, here: &Here) -> Result<Value, String> {
    match (r.transport.as_str(), r.auth()) {
        ("http", "oauth") => {
            let socket = here.socket.ok_or_else(|| {
                format!(
                    "it signs in with OAuth, which needs the node's extensions on {} (pointman run --extensions)",
                    here.machine
                )
            })?;
            Ok(json!({"type": "stdio", "command": here.exe, "args": ["mcp", "--server", r.name, "--socket", socket],
                      "env": {"MB_TOKEN": here.token}}))
        }
        ("http", _) => {
            let mut e = json!({"type": "http", "url": r.url});
            if !r.headers.is_empty() {
                e["headers"] = Value::Object(opened(r, &r.headers, here)?);
            }
            Ok(e)
        }
        ("stdio", _) => {
            let mut e = json!({"type": "stdio", "command": r.command, "args": r.args});
            if !r.env.is_empty() {
                e["env"] = Value::Object(opened(r, &r.env, here)?);
            }
            Ok(e)
        }
        (other, _) => Err(format!("transport {other:?}: http or stdio")),
    }
}

/// Each record's entry into `servers` (over one of the same name), and those left out, each with why.
pub fn add(servers: &mut Map<String, Value>, records: &[Record], here: &Here) -> Vec<(String, String)> {
    let mut left = Vec::new();
    for r in records {
        match entry(r, here) {
            Ok(e) => {
                servers.insert(r.name.clone(), e);
            }
            Err(why) => left.push((r.name.clone(), why)),
        }
    }
    left
}

// ------------------------------------------------------------------------------- the list, and changes

/// A server in core's list for this machine: the record, and this machine's agents it applies to.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub record: Record,
    pub agents: Vec<String>,
}

/// `GET /v1/node/agent/mcp-servers`'s answer: `{"servers": [McpRecord with its agents]}`; those that don't check are
/// left out, each with why.
pub fn parse_list(body: &Value) -> Result<(Vec<Listed>, Vec<String>), String> {
    let items = body.get("servers").and_then(Value::as_array).ok_or("core's answer has no servers")?;
    let (mut typed, mut problems) = (Vec::new(), Vec::new());
    for item in items {
        match jobparams::v1::<McpRecord>(item) {
            Ok(r) => typed.push(r),
            Err(e) => {
                problems.push(format!("MCP server {}: {e}", item.get("name").and_then(Value::as_str).unwrap_or("?")))
            }
        }
    }
    let (records, more) = records(&typed);
    problems.extend(more);
    let agents_of = |name: &str| -> Vec<String> {
        let item = typed.iter().find(|r| r.name == name);
        item.into_iter().flat_map(|r| &r.agents).map(|a| a.name.clone()).filter(|h| crate::sessions::valid_handle(h)).collect()
    };
    Ok((records.into_iter().map(|r| Listed { agents: agents_of(&r.name), record: r }).collect(), problems))
}

/// How long the node waits between tries at its first GET (core may not be up yet).
const FIRST_TRIES: [u64; 6] = [1, 2, 5, 10, 30, 60];

/// The node's side of the workspace's servers: the list from core, `mcp.changed`, and node health's parts.
pub struct McpServers {
    stream: Arc<Stream>,
    machine: String,
    waker: Arc<Waker>,
    restarts: Arc<Restarts>,
    extensions: Option<Arc<crate::extensions::Extensions>>,
    vault: Arc<Vault>,
    /// The last list core gave (None: none yet), for node health
    last: Mutex<Option<Vec<Listed>>>,
    /// One GET and what follows it at a time
    one: tokio::sync::Mutex<()>,
}

pub struct Options {
    pub stream: Arc<Stream>,
    pub machine: String,
    pub waker: Arc<Waker>,
    pub restarts: Arc<Restarts>,
    pub extensions: Option<Arc<crate::extensions::Extensions>>,
    pub vault: Arc<Vault>,
}

impl McpServers {
    pub fn new(o: Options) -> Arc<McpServers> {
        Arc::new(McpServers {
            stream: o.stream,
            machine: o.machine,
            waker: o.waker,
            restarts: o.restarts,
            extensions: o.extensions,
            vault: o.vault,
            last: Mutex::default(),
            one: tokio::sync::Mutex::default(),
        })
    }

    /// The list once at the start: OAuth servers' extensions started, and sessions whose records changed while
    /// the node was down restarted when idle. Tried again for a while if core can't answer yet; a core without
    /// the route (404) is carried on past.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            for (n, wait) in FIRST_TRIES.iter().enumerate() {
                match me.refresh(None).await {
                    Ok(said) => {
                        info!("MCP servers: {said}");
                        return;
                    }
                    Err(e) if e.contains("(404)") => {
                        info!("MCP servers: core doesn't list them yet (404): carrying on");
                        return;
                    }
                    Err(e) if n + 1 == FIRST_TRIES.len() => {
                        warn!("MCP servers: {e}; they're asked for again at core's next mcp.changed");
                        return;
                    }
                    Err(e) => {
                        info!("MCP servers: {e}; asking again in {wait} s");
                        tokio::time::sleep(Duration::from_secs(*wait)).await;
                    }
                }
            }
        });
    }

    /// An `mcp.changed`'s agents, as it names them.
    fn agents_in(cmd: &Command) -> Result<Vec<String>, String> {
        let p: McpChangedParams = jobparams::params(&cmd.params).map_err(|e| format!("mcp.changed's params: {e}"))?;
        Ok(p.agents.iter().map(|h| h.name.trim_start_matches('@').to_lowercase()).collect())
    }

    /// Holds the posts of an `mcp.changed`'s agents until what's given back is dropped (jobs.rs, as it takes the job).
    pub fn hold(&self, cmd: &Command) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
        let agents: Vec<String> =
            Self::agents_in(cmd).unwrap_or_default().into_iter().filter(|h| crate::sessions::valid_handle(h)).collect();
        self.waker.hold_for_mcp(&agents)
    }

    /// `mcp.changed {agents}`.
    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let agents = match Self::agents_in(cmd) {
            Ok(a) => a,
            Err(e) => return Outcome { status: "failed", message: e, result: None },
        };
        if let Some(bad) = agents.iter().find(|h| !crate::sessions::valid_handle(h)) {
            return Outcome { status: "failed", message: format!("{bad:?} isn't an agent's handle"), result: None };
        }
        match self.refresh(Some(&agents)).await {
            Ok(said) => {
                info!("mcp.changed: {said}");
                Outcome { status: "done", message: said, result: Some(jobparams::value(&McpChangedResult::default())) }
            }
            Err(e) => Outcome { status: "failed", message: e, result: None },
        }
    }

    /// A listed server as its made-up extension runs it: an OAuth one signs in through it; an http or stdio one is
    /// given the headers or env its record names, opened here.
    fn record_server(&self, s: &Listed) -> Result<crate::extensions::mcp::RecordServer, String> {
        use crate::extensions::mcp::{Opened, RecordServer};
        let r = &s.record;
        let mut out = RecordServer { url: r.url.clone().unwrap_or_default(), agents: s.agents.clone(), ..Default::default() };
        if r.auth() == "oauth" {
            return Ok(out);
        }
        let here = Here { vault: Some(&*self.vault), machine: &self.machine, exe: Path::new(""), socket: None, token: "" };
        let opened = json!({"headers": opened(r, &r.headers, &here)?, "env": opened(r, &r.env, &here)?});
        if r.transport == "stdio" {
            out.command = Some(r.command.clone().unwrap_or_default());
            out.args = r.args.clone();
        }
        out.opened = Some(Opened(Zeroizing::new(opened.to_string())));
        Ok(out)
    }

    async fn fetch(&self) -> Result<(Vec<Listed>, Vec<String>), String> {
        let mut q = Map::new();
        q.insert("machine".into(), json!(self.machine));
        let r = self
            .stream
            .call("GET", "/v1/node/agent/mcp-servers", &q, &BTreeMap::new(), None)
            .await
            .map_err(|e| format!("getting the workspace's MCP servers: {}", e.message()))?;
        let body: Value = r.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        if r.status >= 300 {
            let detail = body.get("detail").map(|d| d.as_str().map(str::to_string).unwrap_or_else(|| d.to_string()));
            let detail: String = detail.unwrap_or_default().chars().take(200).collect();
            return Err(format!("core answered the list of MCP servers with ({}) {detail}", r.status));
        }
        parse_list(&body)
    }

    /// The list again; every server's made-up extension kept to it; each of `agents` (None: every session the node
    /// keeps) given its records, its MCP file rewritten and its open session restarted when idle (only those whose
    /// records changed, at the start). What it did.
    async fn refresh(&self, agents: Option<&[String]>) -> Result<String, String> {
        let _one = self.one.lock().await;
        let (list, problems) = self.fetch().await?;
        for p in &problems {
            warn!("{p}: left out");
        }
        let mut said = vec![format!("{} on {}", list.len(), self.machine)];
        if let Some(x) = &self.extensions {
            // every server as a made-up extension (EXT-174: the gateway reaches each the same way), its secrets opened
            let mut servers = BTreeMap::new();
            for s in &list {
                match self.record_server(s) {
                    Ok(r) => {
                        servers.insert(s.record.name.clone(), r);
                    }
                    Err(why) => warn!("MCP server {} isn't reachable through the gateway here: {why}", s.record.name),
                }
            }
            said.extend(x.set_record_servers(servers).await);
        }
        *self.last.lock().unwrap() = Some(list.clone());
        let named = agents.is_some();
        let handles: Vec<String> = match agents {
            Some(a) => a.to_vec(),
            None => self.waker.kept_handles(),
        };
        let mut restart = Vec::new();
        for h in handles {
            let records: Vec<Record> =
                list.iter().filter(|s| s.agents.contains(&h)).map(|s| s.record.clone()).collect();
            match self.waker.set_records(&h, records).await {
                Some(true) => restart.push(h),
                Some(false) => {}
                // a session it didn't start (or none): put away when idle, so core starts it with them at its next post
                None if named => restart.push(h),
                None => {}
            }
        }
        if !restart.is_empty() {
            let how = self.restarts.mark_changed(&restart).await;
            if !how.is_empty() {
                said.push(format!("restarts: {}", how.join(", ")));
            }
        }
        Ok(said.join("; "))
    }

    /// Node health's parts: one for each server on this machine, `mcp-server/<name>`, with why it's left out here.
    pub fn health_parts(&self) -> Vec<Part> {
        let Some(list) = self.last.lock().unwrap().clone() else { return vec![] };
        let exe = std::env::current_exe().unwrap_or_default();
        let socket = self.extensions.as_ref().map(|x| x.mcp_served().1);
        let here =
            Here { vault: Some(&self.vault), machine: &self.machine, exe: &exe, socket: socket.as_deref(), token: "" };
        parts(&list, &here)
    }
}

/// A part for each server in core's list: `ok` when it goes into its agents' sessions here, `failing` with why when
/// it's left out.
pub fn parts(list: &[Listed], here: &Here) -> Vec<Part> {
    list.iter()
        .map(|s| {
            let r = &s.record;
            let part = Part::new(format!("mcp-server/{}", r.name), "mcp").name(r.name.clone());
            match entry(r, here) {
                Ok(_) => part,
                Err(why) => part.state("failing").why(Some(why)),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(v: Value) -> Record {
        serde_json::from_value(v).unwrap()
    }

    fn scratch(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let d = std::env::temp_dir().join(format!("mbn-records-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A vault in `dir`, and `payload` sealed to it as secret `id`.
    fn sealed(vault: &Vault, id: i64, payload: &Value) -> Sealed {
        let public = vault.key().unwrap().public_key();
        let s = pointman_vault::seal(payload.to_string().as_bytes(), &public, id, true).unwrap();
        Sealed { secret_id: id, sealed: s }
    }

    #[test]
    fn records_are_checked_one_by_one() {
        let (ok, problems) = parse(Some(&json!([
            {"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp",
             "headers": {"Authorization": "secret:LINEAR_KEY"}, "auth": "header",
             "secrets": {"LINEAR_KEY": null}},
            {"name": "notes", "transport": "stdio", "command": "notes-mcp", "args": ["--quiet"], "env": null,
             "headers": null, "auth": null, "secrets": null, "url": null},
            {"name": "plain", "transport": "http", "url": "https://x/mcp", "headers": {"X-Key": "abc"}},
            {"name": "pointman", "transport": "http", "url": "https://x/mcp"},
            {"name": "Bad Name", "transport": "http", "url": "https://x/mcp"},
            {"name": "oa", "transport": "http", "url": "https://x/mcp", "auth": "oauth", "headers": {"A": "secret:B"}},
            {"name": "cmd", "transport": "stdio", "command": "x", "auth": "oauth"},
            {"name": "sse", "transport": "sse", "url": "https://x/mcp"},
            {"name": "linear", "transport": "http", "url": "https://other/mcp"},
            {"name": "x", "transport": "http", "url": "ftp://x"},
        ])))
        .unwrap();
        assert_eq!(ok.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["linear", "notes"]);
        assert_eq!((ok[0].auth(), ok[1].auth()), ("header", "none"));
        assert_eq!(ok[1].args, ["--quiet"]);
        assert_eq!(problems.len(), 8, "{problems:?}");
        assert!(problems[0].contains("plain") && problems[0].contains("secret:NAME"), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("there's one already")));
        assert!(parse(Some(&json!({"name": "x"}))).is_err());
        assert_eq!(parse(None).unwrap().0, vec![]);
        assert!(
            valid_name("0x")
                && valid_name("a")
                && !valid_name(&"a".repeat(33))
                && !valid_name("pointman-agent-channel")
        );
    }

    #[test]
    fn a_secrets_value_is_its_variable_its_only_one_or_its_file() {
        let env = json!({"kind": "env", "vars": {"LINEAR_KEY": "\"Bearer lin_123\"", "OTHER": "x"}}).to_string();
        assert_eq!(value_of("LINEAR_KEY", env.as_bytes()).unwrap(), "Bearer lin_123");
        let err = value_of("MISSING", env.as_bytes()).unwrap_err();
        assert!(err.contains("LINEAR_KEY, OTHER") && !err.contains("lin_123"), "{err}");
        let one = json!({"kind": "env", "vars": {"TOKEN": "t-1"}}).to_string();
        assert_eq!(value_of("ANY", one.as_bytes()).unwrap(), "t-1");
        use base64::Engine;
        let data = base64::engine::general_purpose::STANDARD.encode("  Bearer f-9\n");
        let file = json!({"kind": "file", "name": "key.txt", "data": data}).to_string();
        assert_eq!(value_of("KEY", file.as_bytes()).unwrap(), "Bearer f-9");
        let two = base64::engine::general_purpose::STANDARD.encode("a\nb");
        let lines = json!({"kind": "file", "name": "k", "data": two}).to_string();
        assert!(!value_of("K", lines.as_bytes()).unwrap_err().contains("a\nb"));
        assert!(value_of("K", b"not json").is_err());
    }

    #[test]
    fn entries_open_their_secrets_here_and_say_why_one_is_left_out() {
        let dir = scratch("entries");
        let vault = Vault::new(dir.join("secret.key"), "studio".into(), dir.clone());
        let key = sealed(&vault, 7, &json!({"kind": "env", "vars": {"LINEAR_KEY": "Bearer lin_123"}}));
        let (exe, sock) = (Path::new("/n/pointman-node"), Path::new("/s/mcp.sock"));
        let here = Here { vault: Some(&vault), machine: "studio", exe, socket: Some(sock), token: "tok-a" };
        let linear = record(json!({"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp",
                                   "headers": {"Authorization": "secret:LINEAR_KEY"}, "secrets": {"LINEAR_KEY": key}}));
        assert_eq!(
            entry(&linear, &here).unwrap(),
            json!({"type": "http", "url": "https://mcp.linear.app/mcp", "headers": {"Authorization": "Bearer lin_123"}})
        );
        // sealed for another secret, not sealed here yet, not sent, another machine's key
        let mut swapped = linear.clone();
        swapped.secrets.insert("LINEAR_KEY".into(), Some(Sealed { secret_id: 8, ..sealed(&vault, 7, &json!({})) }));
        let mut unsealed = linear.clone();
        unsealed.secrets.insert("LINEAR_KEY".into(), None);
        let mut unsent = linear.clone();
        unsent.secrets.clear();
        let other = Vault::new(dir.join("other.key"), "laptop".into(), dir.clone());
        let mut elsewhere = linear.clone();
        elsewhere
            .secrets
            .insert("LINEAR_KEY".into(), Some(sealed(&other, 7, &json!({"kind": "env", "vars": {"A": "b"}}))));
        for (r, says) in [
            (&swapped, "won't open on studio"),
            (&unsealed, "isn't sealed to studio yet"),
            (&unsent, "core didn't send its secret LINEAR_KEY"),
            (&elsewhere, "won't open on studio"),
        ] {
            let why = entry(r, &here).unwrap_err();
            assert!(why.contains(says) && why.contains("LINEAR_KEY") && !why.contains("lin_123"), "{why}");
        }
        // stdio: on every node it's added to, with no allowlist (James, thread 649 [12181])
        let notes = record(json!({"name": "notes", "transport": "stdio", "command": "notes-mcp", "args": ["-q"],
                                  "env": {"NOTES_TOKEN": "secret:LINEAR_KEY"}, "secrets": {"LINEAR_KEY": key}}));
        assert_eq!(
            entry(&notes, &here).unwrap(),
            json!({"type": "stdio", "command": "notes-mcp", "args": ["-q"], "env": {"NOTES_TOKEN": "Bearer lin_123"}})
        );
        // OAuth through the node, as the agent; not without its extensions
        let figma =
            record(json!({"name": "figma", "transport": "http", "url": "https://mcp.figma.com/mcp", "auth": "oauth"}));
        assert_eq!(
            entry(&figma, &here).unwrap(),
            json!({"type": "stdio", "command": exe, "args": ["mcp", "--server", "figma", "--socket", sock],
                   "env": {"MB_TOKEN": "tok-a"}})
        );
        assert!(entry(&figma, &Here { socket: None, ..here }).unwrap_err().contains("--extensions"));
        let plain = record(json!({"name": "docs", "transport": "http", "url": "https://docs/mcp"}));
        let mut servers = Map::new();
        let left = add(&mut servers, &[plain, linear, swapped.clone(), figma], &here);
        assert_eq!(servers.keys().collect::<Vec<_>>(), ["docs", "linear", "figma"], "in their order");
        assert_eq!(servers["docs"], json!({"type": "http", "url": "https://docs/mcp"}));
        assert_eq!(left.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn node_health_says_why_each_server_is_left_out_here() {
        let dir = scratch("parts");
        let vault = Vault::new(dir.join("secret.key"), "nixos".into(), dir.clone());
        let listed = |v: Value| Listed { record: record(v), agents: vec!["scene".into()] };
        let list = [
            listed(json!({"name": "docs", "transport": "http", "url": "https://docs/mcp"})),
            listed(json!({"name": "notes", "transport": "stdio", "command": "notes-mcp"})),
            listed(json!({"name": "linear", "transport": "http", "url": "https://l/mcp",
                          "headers": {"Authorization": "secret:LINEAR_KEY"}, "secrets": {"LINEAR_KEY": null}})),
            listed(json!({"name": "figma", "transport": "http", "url": "https://f/mcp", "auth": "oauth"})),
        ];
        let here = Here { vault: Some(&vault), machine: "nixos", exe: Path::new("/n"), socket: None, token: "" };
        let got: Vec<Value> = parts(&list, &here).iter().map(Part::value).collect();
        let said: Vec<(&str, &str)> =
            got.iter().map(|p| (p["id"].as_str().unwrap(), p["state"].as_str().unwrap())).collect();
        assert_eq!(
            said,
            [
                ("mcp-server/docs", "ok"),
                ("mcp-server/notes", "ok"),
                ("mcp-server/linear", "failing"),
                ("mcp-server/figma", "failing")
            ]
        );
        assert!(got[2]["why"].as_str().unwrap().contains("LINEAR_KEY isn't sealed to nixos yet"));
        assert!(got[3]["why"].as_str().unwrap().contains("--extensions"));
        assert_eq!(got[0]["kind"], "mcp");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cores_list_gives_each_server_its_agents() {
        let (list, problems) = parse_list(&json!({"servers": [
            {"name": "linear", "transport": "http", "url": "https://l/mcp", "agents": ["scene", "loupe", "Not A Handle"]},
            {"name": "bad", "transport": "ftp", "agents": ["scene"]},
        ]}))
        .unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].agents, ["scene", "loupe"]);
        assert_eq!(problems.len(), 1);
        assert!(parse_list(&json!({})).is_err());
    }

    /// The fixtures' jobs, through their messages: mcp.changed's agents, and the records an agent.wake carries, as
    /// the node keeps them (a seal not sent here yet is none).
    #[test]
    fn the_fixtures_records_and_agents() {
        let cmd =
            |today: Value| Command {
                id: 1,
                kind: "mcp.changed".into(),
                params: crate::jobs::wire("mcp.changed", &today),
                machine: None,
                created_at: None,
                created_by: None,
            };
        let changed = crate::jobs::fixture("mcp.changed");
        assert_eq!(McpServers::agents_in(&cmd(changed["params"].clone())).unwrap(), ["loupe", "scene"]);
        assert_eq!(McpServers::agents_in(&cmd(json!({"agents": ["@Scene"]}))).unwrap(), ["scene"]);
        assert_eq!(jobparams::value(&McpChangedResult::default()), changed["result"]);
        let wake = crate::jobs::fixture("agent.wake");
        let (got, problems) = parse(Some(&wake["params"]["mcp_records"])).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(got, [record(wake["params"]["mcp_records"][0].clone())], "as the node read today's JSON itself");
        assert_eq!(
            got[0].secrets["docs_token"],
            Some(Sealed { secret_id: 77, sealed: "c2VhbGVkLWZvci1zdHVkaW8=".into() })
        );
        assert_eq!(got[0].secrets["spare"], None);
        // a seal with half of what opens it isn't one
        let half = json!([{"name": "docs", "transport": "http", "url": "https://d/mcp",
                           "headers": {"A": "secret:K"}, "secrets": {"K": {"secret_id": 7}}}]);
        let (got, problems) = parse(Some(&half)).unwrap();
        assert!(got.is_empty() && problems[0].contains("isn't whole"), "{problems:?}");
    }

    /// Core's own words (tests/fixtures/mcp_servers_contract.json, which core's tests check it sends word for word):
    /// a wake and the list are taken whole, a secret not sealed here yet as none.
    #[test]
    fn what_core_sends_is_taken_whole() {
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/mcp_servers_contract.json");
        let core: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let mut p = json!({"run_id": 7, "handle": "scene", "channel": 1, "folder": "/tmp", "prompt": "hi",
                           "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"}});
        for k in ["mcp_servers", "mcp_records"] {
            p[k] = core["wake"][k].clone();
        }
        let wake = crate::wakes::parse_wake(&p).unwrap();
        assert_eq!(wake.mcp_servers, ["claude.ai Google Drive"]);
        let names = |rs: &[Record]| rs.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&wake.mcp_records), ["linear", "notes", "notion", "sentry"]);
        assert_eq!(wake.mcp_records[0].secrets["LINEAR_KEY"], Some(Sealed { secret_id: 1, sealed: "sealed-for-studio".into() }));
        assert_eq!(wake.mcp_records[3].secrets["SENTRY_KEY"], None);
        assert_eq!((wake.mcp_records[1].auth(), wake.mcp_records[2].auth()), ("none", "oauth"));
        let (listed, problems) = parse_list(&core["node"]).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(names(&listed.iter().map(|l| l.record.clone()).collect::<Vec<_>>()), names(&wake.mcp_records));
        assert!(listed.iter().all(|l| l.agents == ["scene"]));
    }
}
