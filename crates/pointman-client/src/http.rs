//! One /v1 call, blocking (it runs on the runtime's blocking pool): the node CLI's own client (cli/api.rs) as a
//! library, on ureq with the system's root certificates and aws-lc-rs.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, PoisonError};
use std::time::Duration;

use buffa_descriptor::DynamicMessage;
use serde_json::{json, Value};
use ureq::http::{Method, Request};
use ureq::tls::{Certificate, RootCerts, TlsConfig, TlsProvider};

use crate::doors::{doors, Door, Service};
use crate::route::{answer, given, in_workspace, route};
use crate::{Error, Inner};

/// How many times a call is tried, and the wait before the second try (doubled each time).
const TRIES: u32 = 3;
const FIRST_WAIT: Duration = Duration::from_secs(2);

fn services() -> &'static [Service] {
    static DOORS: OnceLock<Vec<Service>> = OnceLock::new();
    DOORS.get_or_init(|| doors(pointman_types::pool()))
}

/// A method's door by its name (`ListChannels`), or by `Service.Method`.
pub fn door_of(method: &str) -> Result<&'static Door, Error> {
    static BY_NAME: OnceLock<HashMap<&'static str, &'static Door>> = OnceLock::new();
    let by_name = BY_NAME.get_or_init(|| {
        services().iter().flat_map(|s| &s.methods).map(|d| (d.method.as_str(), d)).collect()
    });
    let found = match method.split_once('.') {
        Some((service, name)) => {
            services().iter().filter(|s| s.service == service).flat_map(|s| &s.methods).find(|d| d.method == name)
        }
        None => by_name.get(method).copied(),
    };
    found.ok_or_else(|| Error::Request(format!("no {method} in the API's descriptors")))
}

/// The stream's TLS: the system's roots, aws-lc-rs, the hybrid post-quantum key exchange (X25519MLKEM768) first.
pub(crate) fn stream_tls() -> Result<Arc<rustls::ClientConfig>, Error> {
    let found = rustls_native_certs::load_native_certs();
    let mut roots = rustls::RootCertStore::empty();
    let (added, _) = roots.add_parsable_certificates(found.certs);
    if added == 0 {
        return Err(Error::Request("no trusted root certificates on this machine".into()));
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| Error::Request(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

fn tls() -> Result<TlsConfig, Error> {
    let found = rustls_native_certs::load_native_certs();
    if found.certs.is_empty() {
        return Err(Error::Request("no trusted root certificates on this machine".into()));
    }
    let roots: Vec<Certificate<'static>> =
        found.certs.iter().map(|c| Certificate::from_der(c.as_ref()).to_owned()).collect();
    Ok(TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(RootCerts::Specific(Arc::new(roots)))
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .build())
}

/// Connections kept open to the board between calls (ureq's default is 3).
pub(crate) const IDLE_PER_HOST: usize = 8;

pub(crate) fn agent(inner: &Inner) -> Result<&ureq::Agent, Error> {
    inner
        .agent
        .get_or_init(|| {
            if !(inner.base.starts_with("https://") || inner.base.starts_with("http://")) {
                return Err(Error::Request(format!("the server must be an http(s) URL, not {:?}", inner.base)));
            }
            let mut config = ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(Duration::from_secs(60)))
                .user_agent(concat!("pointman-client/", env!("CARGO_PKG_VERSION")))
                // a connection kept for each of the app's calls at once (6 channels' threads, posts, Today): ureq keeps
                // 3 a host, and a fourth call opens a new TLS connection, about 0.6 s more to a board far away
                .max_idle_connections_per_host(IDLE_PER_HOST);
            if let Some(pinned) = &inner.pin {
                if !inner.base.starts_with("https://") || !crate::pair::nearby(&inner.base) {
                    return Err(crate::pair::not_nearby(&inner.base));
                }
                return crate::pin::agent(pinned, config.build());
            }
            if inner.base.starts_with("https://") {
                config = config.tls_config(tls()?);
            }
            Ok(config.build().new_agent())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// The text of one request: (status, body). A 401 has the sign-in asked for its token again (auth.rs) and, with
/// another, the request sent once more with it: core turned the first away before acting on it. `timeout`: a call that
/// may take longer than the agent's minute (CompleteUpload stitching a big file's parts).
fn send(inner: &Inner, method: &str, path: &str, body: Option<&Value>, timeout: Option<Duration>) -> Result<(u16, String), Error> {
    let token = inner.auth.token();
    let got = send_as(inner, &token, method, path, body, timeout)?;
    if got.0 == 401 && !token.is_empty() {
        if let Some(fresh) = inner.auth.refused(&token) {
            return send_as(inner, &fresh, method, path, body, timeout);
        }
    }
    Ok(got)
}

/// [`send`] with `token`. Tried again when it never left (a connection that failed), and a read also after a 5xx;
/// anything else that was sent is never sent twice by itself.
fn send_as(inner: &Inner, token: &str, method: &str, path: &str, body: Option<&Value>, timeout: Option<Duration>) -> Result<(u16, String), Error> {
    let agent = agent(inner)?;
    let url = format!("{}{path}", inner.base);
    let verb = Method::from_bytes(method.as_bytes()).map_err(|e| Error::Request(format!("{method}: {e}")))?;
    let bytes = body.map(serde_json::to_vec).transpose().map_err(|e| Error::Request(e.to_string()))?.unwrap_or_default();
    let mut wait = FIRST_WAIT;
    for attempt in 1..=TRIES {
        let mut req = Request::builder()
            .method(verb.clone())
            .uri(&url)
            .header("Authorization", format!("Bearer {token}"));
        if body.is_some() {
            req = req.header("Content-Type", "application/json");
        }
        let last = attempt == TRIES;
        let req = req.body(bytes.clone()).map_err(|e| Error::Request(e.to_string()))?;
        // a call that may take longer than the agent's minute (CompleteUpload stitching a big file's parts)
        let req = match timeout {
            Some(t) => agent.configure_request(req).timeout_global(Some(t)).build(),
            None => req,
        };
        match agent.run(req) {
            Ok(mut r) => {
                let status = r.status().as_u16();
                let text = r.body_mut().with_config().limit(64 << 20).read_to_string().unwrap_or_default();
                if status >= 500 && verb == Method::GET && !last {
                    std::thread::sleep(wait);
                    wait *= 2;
                    continue;
                }
                return Ok((status, text));
            }
            Err(_) if inner.pin.as_ref().is_some_and(|p| p.changed(&inner.base).is_some()) => {
                return Err(inner.pin.as_ref().and_then(|p| p.changed(&inner.base)).expect("checked"));
            }
            Err(e) if !last && (verb == Method::GET || not_sent(&e)) => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            Err(e) => return Err(Error::Network(format!("can't reach {}: {e}", inner.base))),
        }
    }
    unreachable!("the last try returns")
}

/// True when the request never left this machine, so trying again can't do anything twice.
fn not_sent(e: &ureq::Error) -> bool {
    matches!(e, ureq::Error::ConnectionFailed | ureq::Error::HostNotFound)
}

/// /v1's `{"error": {"code", "message", …}}` (what else it says in `more`), else FastAPI's `detail`, else the text.
pub(crate) fn status_error(status: u16, text: &str) -> Error {
    let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let code = v["error"]["code"].as_str().unwrap_or("").to_string();
    let message = match (v["error"]["message"].as_str(), &v["detail"]) {
        (Some(m), _) => m.to_string(),
        (None, Value::String(s)) => s.clone(),
        (None, Value::Null) => text.chars().take(300).collect(),
        (None, d) => d.to_string(),
    };
    let mut more = v["error"].as_object().cloned().unwrap_or_default();
    more.retain(|k, _| k != "code" && k != "message");
    let more = if more.is_empty() { Value::Null } else { Value::Object(more) };
    Error::Status { status, code, message, more }
}

/// The caller's workspace: the one given, else the token's person's first (`GetMe`), kept.
pub(crate) fn workspace(inner: &Inner) -> Result<String, Error> {
    if let Some(ws) = inner.workspace.lock().unwrap_or_else(PoisonError::into_inner).clone() {
        return Ok(ws);
    }
    let d = door_of("GetMe")?;
    let (path, query) = route(d, &json!({}), &[]).map_err(|e| Error::Request(e.to_string()))?;
    let (status, text) = send(inner, &d.http, &format!("{path}{query}"), None, None)?;
    if status >= 400 {
        return Err(status_error(status, &text));
    }
    let me: Value = serde_json::from_str(&text).map_err(|e| Error::Decode(format!("GetMe: {e}")))?;
    let id = me["me"]["workspaces"][0]["id"]
        .as_str()
        .ok_or_else(|| Error::Request("this token's person isn't in a workspace".into()))?
        .to_string();
    *inner.workspace.lock().unwrap_or_else(PoisonError::into_inner) = Some(id.clone());
    Ok(id)
}

/// One method's call: `req` in protobuf's standard JSON, checked against its message; the answer read as its response
/// message, in the same JSON.
pub(crate) fn call(inner: &Inner, method: &str, req: Value) -> Result<Value, Error> {
    call_for(inner, method, req, &crate::guard::For::Nothing)
}

/// [`call`], with what the write is for when its request doesn't say (guard.rs's `For`).
pub(crate) fn call_for(inner: &Inner, method: &str, req: Value, what: &crate::guard::For) -> Result<Value, Error> {
    call_timed(inner, method, req, what, None)
}

/// [`call_for`], waiting up to `timeout` for core's answer in place of the agent's minute.
pub(crate) fn call_timed(inner: &Inner, method: &str, mut req: Value, what: &crate::guard::For, timeout: Option<Duration>) -> Result<Value, Error> {
    let d = door_of(method)?;
    let bad = |e: anyhow::Error| Error::Request(format!("{method}: {e:#}"));
    if !req.is_object() {
        return Err(Error::Request(format!("{method}: a request is an object, not {req}")));
    }
    // before anything is asked of core, even the workspace: a write it may not send never leaves (guard.rs)
    crate::guard::check_for(&inner.effective_writes(), &d.method, &req, &inner.auth.token(), &|m, r| call(inner, m, r), what)?;
    if in_workspace(d).map_err(bad)? && req.get("workspace").is_none() {
        req["workspace"] = json!({"id": workspace(inner)?});
    }
    let pool = pointman_types::pool();
    let idx = pool
        .message_index(&d.input)
        .ok_or_else(|| Error::Request(format!("no {} in the API's descriptors", d.input)))?;
    DynamicMessage::from_json(pool.clone(), idx, &req.to_string())
        .map_err(|e| Error::Request(format!("{method}: not a {}: {e}", d.input)))?;
    let (path, query) = route(d, &req, &given(d, &req)).map_err(bad)?;
    let body = (d.place == "body").then_some(&req);
    let (status, text) = send(inner, &d.http, &format!("{path}{query}"), body, timeout)?;
    if status >= 400 {
        return Err(status_error(status, &text));
    }
    let out: Value = if text.trim().is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).map_err(|e| Error::Decode(format!("{method}: core's answer isn't JSON: {e}")))?
    };
    // a GetMe asked for answers the workspace too: the calls after it don't each ask core for it again
    if d.method == "GetMe" {
        let mut ws = inner.workspace.lock().unwrap_or_else(PoisonError::into_inner);
        if ws.is_none() {
            *ws = out["me"]["workspaces"][0]["id"].as_str().map(str::to_string);
        }
    }
    answer(d, &out).map_err(|e| Error::Decode(format!("{method}: {e:#}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stream offers the hybrid post-quantum key exchange first, so a recorded session can't be opened later.
    #[test]
    fn tls_offers_the_post_quantum_key_exchange_first() {
        let first = stream_tls().unwrap().crypto_provider().kx_groups[0].name();
        assert_eq!(first, rustls::NamedGroup::X25519MLKEM768);
    }

    fn routed(method: &str, req: Value) -> (String, String, bool) {
        let d = door_of(method).unwrap();
        let (path, query) = route(d, &req, &given(d, &req)).unwrap();
        (d.http.clone(), format!("{path}{query}"), d.place == "body")
    }

    /// A call given its own limit (CompleteUpload's ten minutes) waits that long and no longer, in place of the agent's
    /// minute: a core slower than a short limit fails at it, one inside a longer limit answers.
    #[test]
    fn a_calls_own_limit_replaces_the_agents() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let mut buf = [0u8; 8192];
                let _ = conn.read(&mut buf);
                std::thread::sleep(Duration::from_millis(1500));
                let body = r#"{"upload": {"id": "upl_1", "done": true}}"#;
                let _ = write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let c = crate::Client::new(&url, "tok").with_workspace("ws_1");
        let req = || json!({"upload": {"id": "upl_1"}});
        let at = std::time::Instant::now();
        let short = call_timed(&c.inner, "CompleteUpload", req(), &crate::guard::For::Nothing, Some(Duration::from_millis(400)));
        assert!(matches!(short, Err(Error::Network(_))), "{short:?}");
        assert!(at.elapsed() < Duration::from_millis(1400), "it gave up at its own limit: {:?}", at.elapsed());
        let long = call_timed(&c.inner, "CompleteUpload", req(), &crate::guard::For::Nothing, Some(Duration::from_secs(10)));
        assert_eq!(long.unwrap()["upload"]["done"], true);
    }

    #[test]
    fn a_method_is_found_by_its_name_or_its_services() {
        let d = door_of("ListChannels").unwrap();
        assert_eq!(d.http, "GET");
        assert!(door_of("ConversationService.ListChannels").is_ok() || door_of("ChannelService.ListChannels").is_ok());
        assert!(door_of("NoSuchMethod").is_err());
        assert!(door_of("Nope.ListChannels").is_err());
    }

    #[test]
    fn method_names_are_unique_across_services() {
        let mut seen = std::collections::HashSet::new();
        for d in services().iter().flat_map(|s| &s.methods) {
            assert!(seen.insert(&d.method), "{} is in two services", d.method);
        }
    }

    #[test]
    fn reads_go_in_the_path_and_query_and_writes_in_the_body() {
        let (verb, url, body) = routed("ListChannels", json!({"workspace": {"id": "ws_1"}, "page": {"limit": 50}}));
        assert_eq!((verb.as_str(), body), ("GET", false));
        assert!(url.starts_with("/v1/workspaces/ws_1/channels"), "{url}");
        assert!(url.contains("limit=50"), "{url}");
        let (verb, url, body) = routed(
            "CreatePost",
            json!({"workspace": {"id": "ws_1"}, "channel": {"id": "ch_868"}, "blocks": [{"text": {"markdown": "hi"}}]}),
        );
        assert_eq!((verb.as_str(), body), ("POST", true));
        assert!(url.starts_with("/v1/workspaces/ws_1/") && url.contains("posts"), "{url}");
        // by a name: the twin, the name in the query
        let (verb, url, _) = routed("GetTask", json!({"workspace": {"id": "ws_1"}, "task": {"name": "MB-12"}}));
        assert_eq!(verb, "GET");
        assert!(url.contains("task=MB-12"), "{url}");
        let (_, url, _) = routed("GetTask", json!({"workspace": {"id": "ws_1"}, "task": {"id": "task_412"}}));
        assert!(url.contains("task_412"), "{url}");
    }

    /// A day in a read goes in the query as its ISO text, as core reads it there (the request holds it as an object).
    #[test]
    fn a_day_goes_in_a_query_as_its_iso_text() {
        let day = |d: u32| json!({"year": 2026, "month": 11, "day": d});
        let (verb, url, body) =
            routed("ListTelemetryEvents", json!({"workspace": {"id": "ws_1"}, "events": "agents", "fromDay": day(5), "toDay": day(17), "tz": 480}));
        assert_eq!((verb.as_str(), body), ("GET", false));
        assert!(url.starts_with("/v1/workspaces/ws_1/telemetry/events?"), "{url}");
        assert!(url.contains("from_day=2026-11-05") && url.contains("to_day=2026-11-17") && url.contains("tz=480"), "{url}");
        assert_eq!(crate::route::day(&json!({"year": 2026, "month": 1, "day": 2})).as_deref(), Some("2026-01-02"));
        assert_eq!(crate::route::day(&json!({"id": "ch_1"})), None, "not a day");
        assert_eq!(crate::route::day(&json!({})), None);
    }

    #[test]
    fn core_errors_say_what_core_said() {
        let e = status_error(404, r#"{"error": {"code": "not_found", "message": "no such thread"}}"#);
        assert_eq!(e, Error::Status { status: 404, code: "not_found".into(), message: "no such thread".into(), more: Value::Null });
        let e = status_error(403, r#"{"detail": "agents use MCP"}"#);
        assert!(matches!(e, Error::Status { ref message, .. } if message == "agents use MCP"));
        assert!(matches!(status_error(502, "<html>Bad Gateway</html>"), Error::Status { ref message, .. } if message.starts_with("<html>")));
        // what else the error says: a file's problems, a conflict's revision
        let e = status_error(422, r#"{"error": {"code": "invalid_request", "message": "t: Unknown kind trigger.x.", "problems": [{"code": "E_UNKNOWN_KIND", "at": "t", "message": "Unknown kind trigger.x.", "fix": "Did you mean trigger.event?"}]}}"#);
        assert!(matches!(e, Error::Status { ref more, .. } if more["problems"][0]["at"] == "t" && more.as_object().unwrap().len() == 1), "{e:?}");
        let e = status_error(409, r#"{"error": {"code": "conflict", "message": "the workflow has changed since revision 6: read it again", "revision": 7}}"#);
        assert!(matches!(e, Error::Status { ref more, .. } if *more == json!({"revision": 7})), "{e:?}");
        assert_eq!(e.to_string(), "core: 409 the workflow has changed since revision 6: read it again", "Display as it was");
        assert!(matches!(status_error(500, ""), Error::Status { more: Value::Null, .. }));
    }

    #[test]
    fn a_bad_request_is_refused_before_it_is_sent() {
        let client = crate::Client::new("http://127.0.0.1:9", "t");
        let r: Result<Value, Error> =
            futures::executor::block_on(client.call("ListChannels", &json!({"workspace": {"id": "ws_1"}, "bogus": 1})));
        assert!(matches!(r, Err(Error::Request(_))), "{r:?}");
        let r: Result<Value, Error> = futures::executor::block_on(client.call("NoSuchMethod", &json!({})));
        assert!(matches!(r, Err(Error::Request(_))), "{r:?}");
    }
}
