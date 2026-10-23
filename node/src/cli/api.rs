//! Core's /v1 for the CLI: one blocking call at a time, with a token, on the node's own TLS (rustls
//! with ring, the system's root certificates). Every path a command calls is in [`PATHS`], which
//! core's tests check against its routes (tests/test_rust_cli.py), so the two can't drift apart.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use crate::socketwire;
use crate::types::pointman::node::v1::{
    SocketPersonAskRequest, SocketPersonCallAnswer, SocketPersonCallRequest, SocketRoute,
};
use ureq::http::{Method, Request};
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};

/// Every (method, path) the CLI calls, with `{x}` for a part that varies.
pub const PATHS: &[(&str, &str)] = &[
    // TYPES-4: posts' routes from posts_service.proto, under /next until the switch (cli/typed.rs; a test there
    // checks each of its routes is here)
    ("POST", "/next/v1/workspaces/{ws}/posts"),
    ("GET", "/next/v1/workspaces/{ws}/posts"),
    ("GET", "/next/v1/workspaces/{ws}/posts/{post}"),
    ("PATCH", "/next/v1/workspaces/{ws}/posts/{post}"),
    ("DELETE", "/next/v1/workspaces/{ws}/posts/{post}"),
    ("POST", "/next/v1/workspaces/{ws}/posts:search"),
    ("POST", "/next/v1/workspaces/{ws}/posts/{post}:pin"),
    ("POST", "/next/v1/workspaces/{ws}/posts/{post}:unpin"),
    ("GET", "/v1/me"),
    ("GET", "/v1/node/channels"),
    ("GET", "/v1/node/status"),
    ("GET", "/v1/node/devices"),
    ("POST", "/v1/node/devices"),
    ("POST", "/v1/node/devices/{device}/join"),
    ("POST", "/v1/node/dms"),
    ("POST", "/v1/node/channels/{channel_id}/messages"),
    ("POST", "/v1/node/agent/vault/redeem"),
    ("GET", "/v1/workspaces/{ws}/health"),
    ("GET", "/v1/workspaces/{ws}/nodes"),
    ("GET", "/v1/workspaces/{ws}/extensions"),
    ("GET", "/v1/workspaces/{ws}/machines"),
    ("POST", "/v1/workspaces/{ws}/machines/{machine}/approve"),
    ("POST", "/v1/workspaces/{ws}/machines/{machine}/reject"),
    ("POST", "/v1/workspaces/{ws}/health/check"),
    ("POST", "/v1/workspaces/{ws}/health/fix"),
    // P4
    ("GET", "/v1/workspaces/{ws}/secrets"),
    ("POST", "/v1/workspaces/{ws}/secrets"),
    ("PUT", "/v1/workspaces/{ws}/secrets/{secret}/seals"),
    ("POST", "/v1/workspaces/{ws}/secrets/{name}/revoke"),
    ("PUT", "/v1/workspaces/{ws}/secrets/{name}/access/{handle}"),
    ("DELETE", "/v1/workspaces/{ws}/secrets/{name}/access/{handle}"),
    // P2 (MB-331): spawn and despawn as you; an agent's behaviours, for one opened here
    ("POST", "/v1/workspaces/{ws}/commands/run"),
    ("GET", "/v1/workspaces/{ws}/agents/{handle}"),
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
    ("GET", "/v1/workspaces/{ws}/items"),
    ("GET", "/v1/workspaces/{ws}/projects/{key}/toml"),
    ("PUT", "/v1/workspaces/{ws}/projects/{key}/toml"),
    ("GET", "/v1/workspaces/{ws}/projects.toml"),
    ("PUT", "/v1/workspaces/{ws}/projects.toml"),
    // MB-537: `projects archive|restore`, the twins of /projects archive|restore
    ("POST", "/v1/workspaces/{ws}/projects/{key}/archive"),
    ("POST", "/v1/workspaces/{ws}/projects/{key}/restore"),
    // FLOW-5: `pointman workflows`
    ("GET", "/v1/workspaces/{ws}/workflows"),
    ("GET", "/v1/workspaces/{ws}/workflows/{name}/toml"),
    ("PUT", "/v1/workspaces/{ws}/workflows/{name}/toml"),
    ("POST", "/v1/workspaces/{ws}/workflows/{name}/test"),
    ("GET", "/v1/workspaces/{ws}/workflows/{name}/runs"),
    // MB-379: `core ext remove`, as you
    ("DELETE", "/v1/workspaces/{ws}/extensions/{ext}"),
    ("GET", "/v1/node/channel/next"),
    ("DELETE", "/v1/node/channel/{session_id}"),
    // P1: extensions (extensions.rs): core's catalogue and packages with the node's token, the node's own
    // builds, and what only an owner asks
    ("GET", "/v1/extensions"),
    ("GET", "/v1/extensions/{ext}/versions"),
    ("GET", "/v1/extensions/{ext}/package"),
    ("GET", "/v1/node/binary/{platform}"),
    ("POST", "/v1/workspaces/{ws}/extensions"),
    ("POST", "/v1/workspaces/{ws}/extensions/{ext}/install"),
    ("POST", "/v1/workspaces/{ws}/extensions/{ext}/uninstall"),
    ("POST", "/v1/workspaces/{ws}/extensions/{ext}/sign-in"),
    ("POST", "/v1/workspaces/{ws}/commands/run"),
    // MB-382: what the node calls over its stream to keep ~/.config/pointman/themes/ in step (themes.rs),
    // here so core's test checks it serves them
    ("GET", "/v1/node/themes"),
    ("PUT", "/v1/node/themes/{id}"),
    ("DELETE", "/v1/node/themes/{id}"),
    // MB-335: permission rules for ~/.claude/settings.json, asked for here and approved in the apps
    ("POST", "/v1/workspaces/{ws}/permissions"),
    ("GET", "/v1/workspaces/{ws}/permissions/{permission}"),
    ("GET", "/v1/workspaces/{ws}/machines/{machine}/permissions"),
    // #board-eng [7940]: `agents register` as you, and the node's `agents.register` job over its stream
    ("GET", "/v1/workspaces/{ws}/agents/unregistered"),
    ("PUT", "/v1/workspaces/{ws}/agents/{handle}/registration"),
    ("PUT", "/v1/node/agents/{handle}/registration"),
    // MB-418: `agents move` asks which conversation the agent is, and where
    ("GET", "/v1/workspaces/{ws}/agents/{handle}/session"),
    // #board-eng [9487]: `agents move` from any machine: core asks that machine's node, and the CLI follows the job
    ("POST", "/v1/workspaces/{ws}/agents/{handle}/move"),
    ("GET", "/v1/workspaces/{ws}/jobs/{job}"),
    // thread 10562 [11221]: jobs followed through a card, a look at the open ones each round
    ("GET", "/v1/workspaces/{ws}/jobs"),
    // `member list`, with the node's token, since the admin routes never go on a card ([11241])
    ("GET", "/v1/workspaces/{ws}/members"),
    // MB-366: your app settings (`pointman config`)
    ("GET", "/v1/me/config"),
    ("PUT", "/v1/me/config"),
    ("GET", "/v1/node/config"),
    ("PUT", "/v1/node/config"),
    // thread 10562 [10785]: MCP servers are extensions of kind `mcp` (an agent gets one with `pointman agent`)
    ("PUT", "/v1/workspaces/{ws}/extensions/{ext}"),
    // thread 7431 [13755]: an extension's own slash commands, from core's table (`pointman rota usage`)
    ("GET", "/v1/workspaces/{ws}/commands"),
    // thread 10562 [11221]: what the node calls over its stream for a command that acts as you (approvals.rs), here
    // so core's test checks it serves them
    ("POST", "/v1/node/approvals"),
    ("GET", "/v1/node/approvals/{id}"),
    ("POST", "/v1/node/approvals/{id}/calls"),
    ("POST", "/v1/node/approvals/{id}/done"),
];

/// How many times a call is tried, and the wait before the second try (doubled each time).
const TRIES: u32 = 3;
const FIRST_WAIT: Duration = Duration::from_secs(2);

pub struct Core {
    server: String,
    token: String,
    agent: ureq::Agent,
    /// As this machine's person: each call goes to the node, on the connection whose card they approved.
    person: Option<std::sync::Mutex<Person>>,
    /// The workspace, when it's known without asking core.
    ws: Option<String>,
}

impl Core {
    pub fn new(server: &str, token: &str) -> Result<Core> {
        Core::with_timeout(server, token, Duration::from_secs(60))
    }

    /// A call may take up to `timeout` (a long poll waits on core for a while).
    pub fn with_timeout(server: &str, token: &str, timeout: Duration) -> Result<Core> {
        let server = server.trim().trim_end_matches('/').to_string();
        if !(server.starts_with("https://") || server.starts_with("http://")) {
            bail!("the server must be an http(s) URL, not {server:?}");
        }
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(timeout))
            .user_agent(format!("pointman/{}", env!("CARGO_PKG_VERSION")));
        if server.starts_with("https://") {
            config = config.tls_config(tls()?);
        }
        Ok(Core { server, token: token.to_string(), agent: config.build().new_agent(), person: None, ws: None })
    }

    /// Core as this machine's person, once they approve `command` on their device (James, thread 10562 [11200];
    /// option 1, [11215]). The node at `socket` asks core with its own token, core shows the person the card
    /// (the command line and `card`), and the node waits for a device of theirs to approve it. Calls then go
    /// through the node on this one connection, for the 2 minutes core gives or until this command ends. No
    /// token of theirs is kept here, nor ever seen.
    pub fn as_person(server: &str, socket: &Path, ws: &str, command: &str, card: Card) -> Result<Core> {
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
        let ask = socketwire::request(
            Some("person.ask"),
            Some(&json!(0)),
            &SocketPersonAskRequest {
                command: command.to_string(),
                summary: card.summary.to_string(),
                routes,
                limit: Some(card.limit as i32),
                ..Default::default()
            },
        )
        .to_value();
        let mut person = Person { conn: BufReader::new(conn), card, n: 0 };
        eprintln!("This acts as you: approve it on your device (waiting up to 10 minutes)");
        let got = person.line(&ask).context("this acts as you: asking this machine's node")?;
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
            for (k, v) in headers {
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

pub fn card_over(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.is::<CardOver>())
}

/// One connection to this machine's node, the one whose card the person approved.
struct Person {
    conn: BufReader<UnixStream>,
    card: Card,
    n: u64,
}

impl Person {
    fn line(&mut self, v: &Value) -> Result<Value> {
        writeln!(self.conn.get_mut(), "{v}")?;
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
                body: body.map(socketwire::pb_value).into(),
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
        let said: SocketPersonCallAnswer = socketwire::read(&got.to_string()).map_err(|e| anyhow::anyhow!("the node's answer: {e}"))?;
        let status = said.status.and_then(|s| u16::try_from(s).ok()).context("the node said no status")?;
        let body = said.body.as_option().map(socketwire::json_of).filter(|b| !b.is_null());
        Ok((status, body.map(|b| b.to_string()).unwrap_or_default()))
    }
}

fn json_answer(method: &str, path: &str, text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        Ok(Value::Null)
    } else {
        serde_json::from_str(text).with_context(|| format!("{method} {path}: core's answer isn't JSON"))
    }
}

/// `?a=1&b=two%20words`: a query, each value percent-encoded (none when there are no pairs).
pub fn query(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    if pairs.is_empty() {
        return String::new();
    }
    let joined: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect();
    format!("?{}", joined.join("&"))
}

/// A path's part (a handle, a session id), percent-encoded.
pub fn part(s: &str) -> String {
    query(&[("x", s)])[3..].to_string()
}

/// True when `PATHS` has this call: the same method, and each part of the path (without its query)
/// the same or a `{…}`.
fn listed(method: &str, path: &str) -> bool {
    PATHS.iter().any(|(m, p)| *m == method && matches(p, path))
}

/// True when `path` (its query aside) is `pattern`, each `{x}` or `*` in it one segment that isn't empty.
fn matches(pattern: &str, path: &str) -> bool {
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
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build())
}

/// `/v1/workspaces/{ws}/…` paths: the token's person's first workspace (as `mb`'s RemoteAdmin).
pub fn workspace(core: &Core) -> Result<String> {
    if let Some(ws) = &core.ws {
        return Ok(ws.clone());
    }
    let me = core.get("/v1/me")?;
    match me["workspaces"].get(0).and_then(|w| w["id"].as_str()) {
        Some(id) => Ok(id.to_string()),
        None => bail!("this token's person isn't in a workspace"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
