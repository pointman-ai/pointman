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
        let server = server.trim().trim_end_matches('/').to_string();
        if !(server.starts_with("https://") || server.starts_with("http://")) {
            bail!("the server must be an http(s) URL, not {server:?}");
        }
        let mut config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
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
                    if status >= 400 {
                        bail!("{} {path}: {status} {}", method, error_message(&text));
                    }
                    return if text.trim().is_empty() {
                        Ok(Value::Null)
                    } else {
                        serde_json::from_str(&text)
                            .with_context(|| format!("{method} {path}: core's answer isn't JSON"))
                    };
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

fn tls() -> Result<TlsConfig> {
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
    fn only_http_servers() {
        assert!(Core::new("board.example", "t").is_err());
        assert!(Core::new("http://127.0.0.1:9/", "t").is_ok());
    }
}
