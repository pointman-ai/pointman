//! Core's /v1 for the CLI: one blocking call at a time, with a token, on the node's own TLS (rustls
//! with ring, the system's root certificates). Every path a command calls is in [`PATHS`], which
//! core's tests check against its routes (tests/test_rust_cli.py), so the two can't drift apart.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;
use ureq::http::{Method, Request};
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};

/// Every (method, path) the CLI calls, with `{x}` for a part that varies.
pub const PATHS: &[(&str, &str)] = &[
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
    ("GET", "/v1/admin/machines"),
    ("GET", "/v1/admin/members"),
    ("POST", "/v1/admin/members"),
    ("DELETE", "/v1/admin/members/{handle}/tokens"),
    ("POST", "/v1/admin/machines/rename"),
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
    // `agents grant|revoke` a claude.ai connector, for an agent only in core's registry (thread 9927 [10437])
    ("PATCH", "/v1/workspaces/{ws}/agents/{handle}"),
    // `pointman spawn` opening an agent here: the workspace's MCP servers for it, as the node gets them (thread 10562)
    ("GET", "/v1/node/agent/mcp-servers"),
    // P3: board and files (board.rs; files.rs's uploads and publish, over HTTPS from the CLI)
    ("GET", "/v1/node/syncs"),
    ("POST", "/v1/node/syncs"),
    ("DELETE", "/v1/node/syncs/{id}"),
    ("GET", "/v1/node/messages/{id}"),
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
    ("POST", "/v1/admin/tokens"),
    // MB-379: `core token` and `core ext`, as you
    ("GET", "/v1/admin/tokens"),
    ("DELETE", "/v1/admin/tokens/{name}"),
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
    // MB-366: your app settings (`pointman config`)
    ("GET", "/v1/me/config"),
    ("PUT", "/v1/me/config"),
    ("GET", "/v1/node/config"),
    ("PUT", "/v1/node/config"),
    // James, thread 9927 [10559]: the workspace's MCP servers (`pointman mcp-servers`), as you
    ("GET", "/v1/workspaces/{ws}/mcp-servers"),
    ("POST", "/v1/workspaces/{ws}/mcp-servers"),
    ("PATCH", "/v1/workspaces/{ws}/mcp-servers/{name}"),
    ("DELETE", "/v1/workspaces/{ws}/mcp-servers/{name}"),
    ("POST", "/v1/workspaces/{ws}/mcp-servers/{name}/sign-in"),
];

/// How many times a call is tried, and the wait before the second try (doubled each time).
const TRIES: u32 = 3;
const FIRST_WAIT: Duration = Duration::from_secs(2);

pub struct Core {
    server: String,
    token: String,
    agent: ureq::Agent,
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
        Ok(Core { server, token: token.to_string(), agent: config.build().new_agent() })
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
    let path = path.split('?').next().unwrap_or("");
    let parts: Vec<&str> = path.split('/').collect();
    PATHS.iter().any(|(m, p)| {
        let want: Vec<&str> = p.split('/').collect();
        *m == method
            && want.len() == parts.len()
            && want.iter().zip(&parts).all(|(w, g)| w == g || (w.starts_with('{') && !g.is_empty()))
    })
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
