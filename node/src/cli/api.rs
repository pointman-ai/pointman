//! Core's /v1 for the CLI: one blocking call at a time, with a token, on the node's own TLS (rustls
//! with aws-lc-rs, the system's root certificates). Every path a command calls is in [`PATHS`], which
//! core's tests check against its routes (tests/test_rust_cli.py), so the two can't drift apart.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::ipc::blocking::UnixStream;
use crate::socketwire;
use crate::types::pointman::node::v1::{
    SocketPersonAskRequest, SocketPersonCallAnswer, SocketPersonCallRequest, SocketRoute,
};
use ureq::http::{Method, Request};
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};

/// Every (method, path) the CLI calls, with `{x}` for a part that varies, but for the methods' routes from the .proto
/// files, which their doors give (typed.rs).
pub const PATHS: &[(&str, &str)] = &[
    ("GET", "/v1/node/channels"),
    ("GET", "/v1/node/status"),
    ("GET", "/v1/node/devices"),
    ("POST", "/v1/node/devices"),
    ("POST", "/v1/node/devices/{device}/join"),
    ("POST", "/v1/node/dms"),
    ("POST", "/v1/node/channels/{channel_id}/messages"),
    ("POST", "/v1/node/agent/vault/redeem"),
    // `pointman spawn` opening an agent here: the workspace's MCP servers for it, as the node gets them (thread 10562),
    // and the profile it's spawned from (AP1, MB-399; thread 7431 [13122])
    ("GET", "/v1/node/agent/mcp-servers"),
    ("GET", "/v1/node/agents/{handle}"),
    // P3: board and files (board.rs; files.rs's uploads and publish, over HTTPS from the CLI)
    ("GET", "/v1/node/syncs"),
    ("POST", "/v1/node/syncs"),
    ("DELETE", "/v1/node/syncs/{id}"),
    ("GET", "/v1/node/messages/{id}"),
    // `push --to`: a file into another machine's inbox, and following it there (docs/dev/deliveries.md)
    ("POST", "/v1/node/deliveries"),
    ("GET", "/v1/node/deliveries/{id}"),
    ("POST", "/v1/node/uploads"),
    ("PUT", "/v1/node/uploads/{id}"),
    ("POST", "/v1/node/uploads/{id}/complete"),
    ("PUT", "/v1/node/blobs/{sha}"),
    ("POST", "/v1/node/publish"),
    ("GET", "/v1/node/channel/next"),
    ("DELETE", "/v1/node/channel/{session_id}"),
    // P1: extensions (extensions.rs): a package's bytes with the node's token (its catalogue is ListPackages), and
    // the node's own builds
    ("GET", "/v1/extensions/{ext}/package"),
    ("GET", "/v1/node/binary/{platform}"),
    // MB-382: what the node calls over its stream to keep ~/.config/pointman/themes/ in step (themes.rs),
    // here so core's test checks it serves them
    ("GET", "/v1/node/themes"),
    ("PUT", "/v1/node/themes/{id}"),
    ("DELETE", "/v1/node/themes/{id}"),
    // #board-eng [7940]: the node's `agents.register` job over its stream
    ("PUT", "/v1/node/agents/{handle}/registration"),
    // MB-366: your app settings (`pointman config`) with this machine's own token
    ("GET", "/v1/node/config"),
    ("PUT", "/v1/node/config"),
    // thread 10562 [11221]: what the node calls over its stream for a command that acts as you (approvals.rs), here
    // so core's test checks it serves them
    ("POST", "/v1/node/approvals"),
    ("GET", "/v1/node/approvals/{id}"),
    ("POST", "/v1/node/approvals/{id}/calls"),
    ("POST", "/v1/node/approvals/{id}/done"),
    // MB-1107: `sudo pointman approve`, the owner approving a card at the machine itself on a board `up` made
    ("POST", "/v1/node/approvals/{id}/approve"),
    // MB-1012: `sudo pointman pair`, a phone or machine pairing with a board `up` made, the Allow typed here
    ("POST", "/v1/node/pairings"),
    ("GET", "/v1/node/pairings/{id}"),
    ("POST", "/v1/node/pairings/{id}/allow"),
    ("POST", "/v1/node/pairings/{id}/deny"),
];

/// The header a node's GET carries to read as its machine's owner, where core lets it: their Needs you and what
/// happened, DMs included, for `pm`'s view (PT-6; James, thread 4555 [28663]: "Machine reads them, no card").
pub const OWNER_READS: (&str, &str) = ("Pointman-Reads-As", "owner");

/// How many times a call is tried, and the wait before the second try (doubled each time).
const TRIES: u32 = 3;
const FIRST_WAIT: Duration = Duration::from_secs(2);

pub struct Core {
    server: String,
    token: String,
    agent: ureq::Agent,
    /// Its https trusts agent.toml's pin alone ([`crate::pinned`]).
    pinned: bool,
    /// As this machine's person: each call goes to the node, on the connection whose card they approved.
    person: Option<std::sync::Mutex<Person>>,
    /// The workspace, when it's known without asking core.
    ws: Option<String>,
    /// Sent with every call: [`OWNER_READS`], for a node reading as its machine's owner.
    headers: Vec<(&'static str, &'static str)>,
}

impl Core {
    pub fn new(server: &str, token: &str) -> Result<Core> {
        Core::with_timeout(server, token, Duration::from_secs(60))
    }

    /// A call may take up to `timeout` (a long poll waits on core for a while).
    pub fn with_timeout(server: &str, token: &str, timeout: Duration) -> Result<Core> {
        Core::with_pin(server, token, timeout, crate::pinned::Pin::here()?)
    }

    /// With a board on your Wi-Fi's pin (agent.toml's, from `pointman join`): its server trusts that key alone,
    /// never the system's roots.
    pub(crate) fn with_pin(server: &str, token: &str, timeout: Duration, pin: Option<crate::pinned::Pin>) -> Result<Core> {
        let server = server.trim().trim_end_matches('/').to_string();
        if !(server.starts_with("https://") || server.starts_with("http://")) {
            bail!("the server must be an http(s) URL, not {server:?}");
        }
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .user_agent(format!("pointman/{}", env!("CARGO_PKG_VERSION")));
        let pin = pin.filter(|p| p.covers(&server));
        let agent = match &pin {
            Some(p) => pointman_client::pin::agent_for(&p.pin, config.build()).map_err(|e| anyhow::anyhow!("{e}"))?,
            None if server.starts_with("https://") => config.tls_config(tls()?).build().new_agent(),
            None => config.build().new_agent(),
        };
        Ok(Core {
            server,
            token: token.to_string(),
            pinned: pin.is_some(),
            agent,
            person: None,
            ws: None,
            headers: vec![],
        })
    }

    /// This machine's node reading as its owner ([`OWNER_READS`]): core answers its Needs you and what happened as
    /// theirs, and refuses the header anywhere else. Only a node's token may: an agent's or an app's is refused.
    pub fn reading_as_owner(mut self) -> Core {
        self.headers.push(OWNER_READS);
        self
    }

    /// Core as this machine's person, once they approve `command` on their device (James, thread 10562 [11200];
    /// option 1, [11215]). The node at `socket` asks core with its own token, core shows the person the card
    /// (the command line and `card`), and the node waits for a device of theirs to approve it. Calls then go
    /// through the node on this one connection, for the 2 minutes core gives or until this command ends. No
    /// token of theirs is kept here, nor ever seen.
    pub fn as_person(server: &str, socket: &Path, ws: &str, command: &str, card: Card) -> Result<Core> {
        not_in_a_run(command)?;
        let card = card.in_workspace(ws);
        let conn = UnixStream::connect(socket).with_context(|| {
            format!(
                "this acts as you: this machine's node asks your device first, and it isn't running (nothing on {})",
                socket.display()
            )
        })?;
        conn.set_read_timeout(Some(DECIDE_WAIT))?;
        let routes = card
            .routes
            .iter()
            .map(|(m, p)| SocketRoute { method: m.to_string(), path: p.to_string(), ..Default::default() })
            .collect();
        let here = approve_here(server);
        let ask = socketwire::request(
            Some("person.ask"),
            Some(&json!(0)),
            &SocketPersonAskRequest {
                command: command.to_string(),
                summary: card.summary.to_string(),
                routes,
                limit: Some(card.limit as i32),
                tell_pending: here.then_some(true),
                ..Default::default()
            },
        )
        .to_value();
        let mut person = Person { conn: BufReader::new(conn), card, n: 0 };
        eprintln!("This acts as you: approve it on your device (waiting up to 10 minutes)");
        let mut got = person.line(&ask).context("this acts as you: asking this machine's node")?;
        if here && got["state"] == "pending" {
            offer_here(got["approval"].as_str().unwrap_or_default());
            got = person.read().context("this acts as you: waiting on this machine's node")?;
        }
        match got["error"].as_str() {
            None => {}
            Some("denied") => bail!("this acts as you, and it was denied on your device"),
            Some("expired") => bail!("this acts as you, and no device of yours approved it within 10 minutes"),
            Some(e) => bail!("this acts as you, and your device couldn't be asked: {e}"),
        }
        person.conn.get_ref().set_read_timeout(Some(CALL_WAIT))?;
        let mut core = Core::new(server, "")?;
        core.person = Some(std::sync::Mutex::new(person));
        core.ws = Some(ws.to_string());
        Ok(core)
    }

    pub fn get(&self, path: &str) -> Result<Value> {
        self.call("GET", path, None)
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value> {
        self.call("POST", path, Some(body))
    }

    /// One call, its JSON answer (null when there's none). A call that couldn't connect is tried
    /// again; a GET also after a 5xx. Anything else that was sent is never sent twice by itself, so
    /// a post can't land twice.
    pub fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let (status, text) = self.send(method, path, body, &[])?;
        if status >= 400 {
            bail!("{method} {path}: {status} {}", error_message(&text));
        }
        json_answer(method, path, &text)
    }

    /// [`Core::call`] with headers, giving core's status and its JSON whatever the status: for an
    /// error, /v1's `error` object (`{"code", "message", …}`), else `{"message": …}`.
    pub fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        headers: &[(&str, &str)],
    ) -> Result<(u16, Value)> {
        let (status, text) = self.send(method, path, body, headers)?;
        if status < 400 {
            return Ok((status, json_answer(method, path, &text)?));
        }
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let err = match &v["error"] {
            Value::Object(_) => v["error"].clone(),
            _ => serde_json::json!({"message": error_message(&text)}),
        };
        Ok((status, err))
    }

    fn send(&self, method: &str, path: &str, body: Option<&Value>, headers: &[(&str, &str)]) -> Result<(u16, String)> {
        debug_assert!(listed(method, path), "{method} {path} isn't in api::PATHS");
        if let Some(p) = &self.person {
            if !headers.is_empty() {
                bail!("{method} {path}: a call approved on your device carries no headers");
            }
            return p.lock().unwrap_or_else(|e| e.into_inner()).call(method, path, body);
        }
        let url = format!("{}{path}", self.server);
        let method = Method::from_bytes(method.as_bytes())?;
        let bytes = body.map(serde_json::to_vec).transpose()?.unwrap_or_default();
        let mut wait = FIRST_WAIT;
        for attempt in 1..=TRIES {
            let mut req = Request::builder()
                .method(method.clone())
                .uri(&url)
                .header("Authorization", format!("Bearer {}", self.token));
            if body.is_some() {
                req = req.header("Content-Type", "application/json");
            }
            for (k, v) in self.headers.iter().chain(headers) {
                req = req.header(*k, *v);
            }
            let last = attempt == TRIES;
            match self.agent.run(req.body(bytes.clone())?) {
                Ok(mut r) => {
                    let status = r.status().as_u16();
                    let text = r.body_mut().with_config().limit(64 << 20).read_to_string().unwrap_or_default();
                    if status >= 500 && method == Method::GET && !last {
                        std::thread::sleep(wait);
                        wait *= 2;
                        continue;
                    }
                    return Ok((status, text));
                }
                Err(e) if self.pinned && e.to_string().contains("ApplicationVerificationFailure") => {
                    bail!("{} {}: nothing was sent. Join it again (`pointman join`)", self.server, crate::pinned::KEY_CHANGED)
                }
                Err(e) if !last && (method == Method::GET || not_sent(&e)) => {
                    std::thread::sleep(wait);
                    wait *= 2;
                }
                Err(e) => bail!("can't reach {}: {e}", self.server),
            }
        }
        unreachable!("the last try returns")
    }
}

/// How long a card may wait for the person's device (core gives it 10 minutes), and a call through it.
const DECIDE_WAIT: Duration = Duration::from_secs(11 * 60);
const CALL_WAIT: Duration = Duration::from_secs(150);

/// What a command that acts as you puts on the card your device shows (thread 10562 [11215], [11221]): what it
/// does, in a line; each route it may call, a method and a path whose `{x}` or `*` stands for one segment, its
/// query aside; and how many calls it makes at most, 1 to 100. Core refuses any call that isn't on it.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub summary: String,
    pub routes: Vec<(String, String)>,
    pub limit: u32,
    /// The command line it shows, when it isn't quite as typed (a secret's value left out).
    pub command: Option<String>,
}

impl Card {
    pub fn new(summary: impl Into<String>, limit: u32) -> Card {
        Card { summary: summary.into(), routes: Vec::new(), limit: limit.clamp(1, 100), command: None }
    }

    pub fn command(mut self, line: String) -> Card {
        self.command = Some(line);
        self
    }

    /// One more route, as [`PATHS`] has it.
    pub fn route(mut self, method: &str, pattern: &str) -> Card {
        debug_assert!(listed(method, pattern), "{method} {pattern} isn't in api::PATHS");
        self.routes.push((method.to_string(), pattern.to_string()));
        self
    }

    /// Its routes in workspace `ws`, never another.
    fn in_workspace(mut self, ws: &str) -> Card {
        for (_, p) in &mut self.routes {
            *p = p.replace("{ws}", ws);
        }
        self
    }

    pub fn allows(&self, method: &str, path: &str) -> bool {
        self.routes.iter().any(|(m, p)| m == method && matches(p, path))
    }
}

/// Refuses in an agent's run (MB_RUN_ID; TYPES-24, shipwright thread 4555 [22089]): a run never acts as this machine's
/// person, so it puts no card on their device. `what` is the command, for the words.
pub fn not_in_a_run(what: &str) -> Result<()> {
    if crate::config::env("RUN_ID").is_some() {
        bail!("{what}: this would act as this machine's person, which an agent's run never does");
    }
    Ok(())
}

/// Why a call approved on your device wasn't made: its 2 minutes are up, or its calls are used up (core's
/// `expired`, `limit_reached`). What it was doing may still be going on.
#[derive(Debug)]
pub struct CardOver(pub String);

impl std::fmt::Display for CardOver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CardOver {}

/// One connection to this machine's node, the one whose card the person approved.
/// Whether a card here may be approved at the machine (MB-1107): a board `pointman up` made, and a person at a
/// terminal to type the password.
#[cfg(unix)]
fn approve_here(server: &str) -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && super::up::is_local_board(server)
}

#[cfg(not(unix))]
fn approve_here(_server: &str) -> bool {
    false
}

/// Offers to approve card `id` here: `sudo -k <this binary> approve <id>`, so the password is asked every time and
/// a warm sudo is never enough, and only for a binary that only root or you can change (approve.rs), by a sudo of
/// root's at a fixed place, never PATH's ([`super::approve::SUDO`]). Whatever it says, the wait goes on: a device may
/// still approve, deny, or let it expire.
#[cfg(unix)]
fn offer_here(id: &str) {
    // SAFETY: getuid has no preconditions
    let uid = unsafe { libc::getuid() };
    let exe = std::env::current_exe().map_err(|e| e.to_string());
    let exe = exe.and_then(|e| super::approve::sudo_binary(&e, uid));
    let sudo = super::approve::system_sudo(&super::approve::SUDO);
    // sudo drops POINTMAN_AGENT_CONFIG and XDG_CONFIG_HOME, so this command's own config goes with it
    let config = crate::config::default_config_path();
    let (sudo, exe, line) = match offered(sudo, exe, id, &config) {
        Ok(offer) => offer,
        Err(why) => return eprintln!("Not offering to approve it here ({why}): approve it on your device"),
    };
    eprintln!("Or approve it here with your password. Runs: {line}");
    let _ = std::process::Command::new(&sudo)
        .arg("-k")
        .arg(&exe)
        .args(["approve", id, "--config"])
        .arg(&config)
        .status();
}

/// The sudo and binary the offer runs, and the line it shows with both in full; or why there's no offer.
#[cfg(unix)]
fn offered(
    sudo: std::result::Result<std::path::PathBuf, String>,
    exe: std::result::Result<std::path::PathBuf, String>,
    id: &str,
    config: &Path,
) -> std::result::Result<(std::path::PathBuf, std::path::PathBuf, String), String> {
    let (sudo, exe) = (sudo?, exe?);
    let line = format!("{} -k {} approve {id} --config {}", sudo.display(), exe.display(), config.display());
    Ok((sudo, exe, line))
}

#[cfg(not(unix))]
fn offer_here(_id: &str) {}

struct Person {
    conn: BufReader<UnixStream>,
    card: Card,
    n: u64,
}

impl Person {
    fn line(&mut self, v: &Value) -> Result<Value> {
        writeln!(self.conn.get_mut(), "{v}")?;
        self.read()
    }

    /// The node's next line.
    fn read(&mut self) -> Result<Value> {
        let mut got = String::new();
        self.conn.read_line(&mut got)?;
        if got.is_empty() {
            bail!("the node closed the connection");
        }
        serde_json::from_str(&got).context("the node's answer")
    }

    fn call(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, String)> {
        if !self.card.allows(method, path) {
            bail!("{method} {path} isn't on this command's card, so it wasn't asked (a bug in pointman)");
        }
        self.n += 1;
        let line = socketwire::request(
            Some("person.call"),
            Some(&json!(self.n)),
            &SocketPersonCallRequest {
                method: method.to_string(),
                path: path.to_string(),
                body: body.map(|b| b.to_string()),
                ..Default::default()
            },
        )
        .to_value();
        let got = self.line(&line).with_context(|| format!("{method} {path} through this machine's node"))?;
        if let Some(e) = got["error"].as_str() {
            if e.starts_with("expired") || e.starts_with("limit_reached") {
                return Err(CardOver(format!("{method} {path}: {e}")).into());
            }
            bail!("{method} {path}: {e}");
        }
        let said: SocketPersonCallAnswer =
            socketwire::read(&got.to_string()).map_err(|e| anyhow::anyhow!("the node's answer: {e}"))?;
        let status = said.status.and_then(|s| u16::try_from(s).ok()).context("the node said no status")?;
        let body = said.body.filter(|b| b != "null");
        Ok((status, body.unwrap_or_default()))
    }
}

fn json_answer(method: &str, path: &str, text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        Ok(Value::Null)
    } else {
        serde_json::from_str(text).with_context(|| format!("{method} {path}: core's answer isn't JSON"))
    }
}

pub use pointman_client::route::{part, query};

/// True when `PATHS` has this call, or it's a method's route from the .proto files (typed.rs): the same method, and
/// each part of the path (without its query) the same or a `{…}`.
fn listed(method: &str, path: &str) -> bool {
    PATHS.iter().any(|(m, p)| *m == method && matches(p, path)) || super::typed::routed(method, path)
}

/// True when `path` (its query aside) is `pattern`, each `{x}` or `*` in it one segment that isn't empty.
pub fn matches(pattern: &str, path: &str) -> bool {
    let path = path.split('?').next().unwrap_or("");
    let (want, got): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    want.len() == got.len()
        && want.iter().zip(&got).all(|(w, g)| w == g || ((w.starts_with('{') || *w == "*") && !g.is_empty()))
}

/// True when the request never left this machine, so trying again can't do anything twice.
fn not_sent(e: &ureq::Error) -> bool {
    matches!(e, ureq::Error::ConnectionFailed | ureq::Error::HostNotFound)
}

/// What core said went wrong: /v1's `{"error": {"message"}}`, else FastAPI's `detail`, else the text.
pub fn error_message(text: &str) -> String {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    if let Some(m) = v["error"]["message"].as_str() {
        return m.to_string();
    }
    match &v["detail"] {
        Value::String(s) => s.clone(),
        Value::Null => text.chars().take(300).collect(),
        d => d.to_string(),
    }
}

pub(crate) fn tls() -> Result<TlsConfig> {
    let found = rustls_native_certs::load_native_certs();
    if found.certs.is_empty() {
        bail!("no trusted root certificates on this machine");
    }
    let roots: Vec<Certificate<'static>> =
        found.certs.iter().map(|c| Certificate::from_der(c.as_ref()).to_owned()).collect();
    Ok(TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::Specific(Arc::new(roots)))
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .build())
}

/// `/v1/workspaces/{ws}/…` paths: the token's person's first workspace (as `mb`'s RemoteAdmin).
pub fn workspace(core: &Core) -> Result<String> {
    if let Some(ws) = &core.ws {
        return Ok(ws.clone());
    }
    // MeService.GetMe, its route as the paths below have it (typed.rs's `call` needs the workspace this finds)
    let me = core.get(&format!("{}/v1/me", super::typed::BASE))?;
    match me["me"]["workspaces"].get(0).and_then(|w| w["id"].as_str()) {
        Some(id) => Ok(id.to_string()),
        None => bail!("this token's person isn't in a workspace"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Approving at the machine (MB-1107) is offered with sudo at its fixed place, in full in the line shown; with no
    /// sudo of root's there, or a binary others can change, there's no offer, and it says why.
    #[cfg(unix)]
    #[test]
    fn approving_here_is_offered_with_sudo_at_its_place_or_not_at_all() {
        let (exe, config) =
            (Path::new("/home/ada/.local/bin/pointman-node"), Path::new("/home/ada/.config/pointman/agent.toml"));
        let (sudo, ran, line) = offered(Ok("/run/wrappers/bin/sudo".into()), Ok(exe.into()), "apr_2", config).unwrap();
        assert_eq!((sudo.to_str(), ran.as_path()), (Some("/run/wrappers/bin/sudo"), exe));
        assert_eq!(
            line,
            "/run/wrappers/bin/sudo -k /home/ada/.local/bin/pointman-node approve apr_2 --config /home/ada/.config/pointman/agent.toml"
        );
        let none = super::super::approve::system_sudo(&["/no/such/sudo"]);
        assert_eq!(offered(none, Ok(exe.into()), "apr_2", config).unwrap_err(), "no sudo of root's at /no/such/sudo");
        let theirs = Err("/home/ada/.local/bin can be changed by other users".to_string());
        assert!(offered(Ok("/usr/bin/sudo".into()), theirs, "apr_2", config).unwrap_err().contains("other users"));
    }

    /// A `sudo` earlier on PATH (an agent running as you can put one there) is never the one offered.
    #[cfg(unix)]
    #[test]
    fn a_sudo_on_path_is_never_offered() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pm-path-sudo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("sudo");
        std::fs::write(&fake, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs = vec![dir.clone()];
        dirs.extend(std::env::split_paths(&path));
        std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
        let got = super::super::approve::system_sudo(&super::super::approve::SUDO);
        std::env::set_var("PATH", path);
        std::fs::remove_dir_all(&dir).unwrap();
        match got {
            Ok(sudo) => assert!(super::super::approve::SUDO.contains(&sudo.to_str().unwrap()), "{sudo:?}"),
            Err(why) => assert!(why.starts_with("no sudo of root's at /usr/bin/sudo"), "{why}"),
        }
    }

    /// A board on your Wi-Fi (MB-1012): with agent.toml's pin, the CLI's calls go to that key alone, and another
    /// key is refused with nothing sent; no pin, or a pin for another server, and it's the system's roots as before.
    #[test]
    fn with_a_pin_the_cli_calls_that_key_alone() {
        use crate::pinned::tests::{board, KEY_A, KEY_B, OTHER, PIN, PINNED};
        use crate::pinned::{Pin, KEY_CHANGED};
        let core = |url: &str, pin: Option<&str>| {
            let pin = pin.and_then(|p| Pin::new(url, Some(p)).unwrap());
            Core::with_pin(url, "t", Duration::from_secs(5), pin).unwrap()
        };
        let ours = board(PINNED, KEY_A);
        assert_eq!(core(&ours, Some(PIN)).get("/v1/me").unwrap()["ok"], true);
        let e = core(&board(OTHER, KEY_B), Some(PIN)).get("/v1/me").unwrap_err().to_string();
        assert!(e.contains(KEY_CHANGED) && e.contains("nothing was sent"), "{e}");
        let e = core(&ours, None).get("/v1/me").unwrap_err().to_string();
        assert!(!e.contains(KEY_CHANGED), "{e}");
        let elsewhere = Pin::new("https://192.168.1.20:8443", Some(PIN)).unwrap();
        let e = Core::with_pin(&ours, "t", Duration::from_secs(5), elsewhere).unwrap().get("/v1/me").unwrap_err();
        assert!(!e.to_string().contains(KEY_CHANGED), "{e}");
    }

    #[test]
    fn says_what_core_said() {
        assert_eq!(error_message(r#"{"error": {"code": "not_found", "message": "no such thread"}}"#), "no such thread");
        assert_eq!(error_message(r#"{"detail": "agents use MCP"}"#), "agents use MCP");
        assert_eq!(error_message("<html>Bad Gateway</html>"), "<html>Bad Gateway</html>");
    }

    #[test]
    fn calls_must_be_listed() {
        assert!(listed("GET", "/v1/workspaces/ws_1/health?all=true"));
        assert!(listed("POST", "/v1/node/channels/12/messages"));
        assert!(!listed("GET", "/v1/node/channels/12/messages"));
        assert!(!listed("POST", "/v1/node/channels//messages"));
        assert!(!listed("GET", "/v1/workspaces/ws_1/health/extra"));
    }

    #[test]
    fn queries_are_encoded() {
        assert_eq!(query(&[]), "");
        assert_eq!(query(&[("q", "MB-28 thread paging"), ("limit", "20")]), "?q=MB-28%20thread%20paging&limit=20");
        assert_eq!(part("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn only_http_servers() {
        assert!(Core::new("board.example", "t").is_err());
        assert!(Core::new("http://127.0.0.1:9/", "t").is_ok());
    }

    /// A node reading as its machine's owner asks core for it on every call, and only then (PT-6).
    #[test]
    fn reading_as_owner_sends_its_header() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let heard = std::thread::spawn(move || {
            let mut got = vec![];
            for _ in 0..2 {
                let (mut c, _) = listener.accept().unwrap();
                let mut buf = [0u8; 8192];
                let n = c.read(&mut buf).unwrap();
                got.push(String::from_utf8_lossy(&buf[..n]).to_lowercase());
                let answer = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}";
                c.write_all(answer.as_bytes()).unwrap();
            }
            got
        });
        Core::new(&server, "t").unwrap().get("/v1/workspaces/ws_1/events").unwrap();
        Core::new(&server, "t").unwrap().reading_as_owner().get("/v1/workspaces/ws_1/events").unwrap();
        let got = heard.join().unwrap();
        assert!(!got[0].contains("pointman-reads-as"), "{}", got[0]);
        assert!(got[1].contains("\r\npointman-reads-as: owner\r\n"), "{}", got[1]);
    }
}
