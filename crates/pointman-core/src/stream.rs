//! `/v1/stream`'s front door (docs/dev/rust-core.md "The stream"): every node's and app's WebSocket ends here, and
//! behind each this core keeps one to Python's core, its leg, opened with the client's own request. Every frame is
//! passed on as it came, either way, so Python's stream (server/stream.py) serves it whole, in its own memory, and
//! its relays stay in one process. A kind of frame moves here when this core stops passing it on, and says so to
//! Python in `X-MB-Stream-Serves`: the rust-stream file names the kinds, and `calls` is the first ([`Stream::call`]).
//!
//! The leg is dialled before the client's handshake is answered: what Python refuses (a token that isn't a node's or
//! an app's, a ninth stream, a board that moved) is refused here with Python's status, body and `X-MB-Moved-To`. When
//! the leg ends, the client's stream is closed with Python's own close code, or 1012 when Python went without one (a
//! restart); the leg is never dialled again behind an open stream, since Python's hello went with it. The client
//! reconnects, as it does to Python.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use hmac::Mac;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, protocol::frame::coding::CloseCode};
use tower::ServiceExt;

use crate::{auth, now, Core};

/// Headers of the client's handshake that are each connection's own, or ours alone to say.
const OWN: [&str; 4] = ["connection", "upgrade", "host", "x-mb-stream-serves"];
/// Python's leg gone with no close of its own: "service restart", so a client reconnects at once.
const RESTART: u16 = 1012;

/// The headers of a call a stream keeps (stream.py CALL_HEADERS).
const CALL_HEADERS: [&str; 7] = [
    "authorization",
    "x-mb-session",
    "x-mb-machine",
    "accept",
    "content-type",
    "mcp-protocol-version",
    "mcp-session-id",
];
/// An answer bigger than this comes back as 413 (stream.py MAX_REPLY).
const MAX_REPLY: usize = 8 << 20;
/// The whole numbers a double holds exactly (numbers.py): a frame with a number past it is Python's to refuse.
const MAX_WHOLE: u64 = 1 << 53;

type Leg = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

/// How often a client is pinged, and how long it has to answer (stream.py `keepalive`; MB_STREAM_PING seconds).
fn ping() -> Duration {
    let said = std::env::var("MB_STREAM_PING").ok().and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.0);
    Duration::from_secs_f64(said.unwrap_or(20.0))
}

/// How long a new stream waits for a Python that refuses the leg (MB_STREAM_HOLD seconds).
fn hold() -> Duration {
    let said = std::env::var("MB_STREAM_HOLD").ok().and_then(|s| s.parse::<f64>().ok()).filter(|s| *s >= 0.0);
    Duration::from_secs_f64(said.unwrap_or(15.0))
}

/// A file of lines read again when it changes (the hosted edge's rust-calls and rust-stream): what `read` makes of its
/// text, and of nothing while there's no file.
pub struct Lines<T> {
    path: Option<PathBuf>,
    read: fn(&str) -> T,
    now: Mutex<(Option<SystemTime>, Arc<T>)>,
}

impl<T> Lines<T> {
    pub fn at(path: Option<std::ffi::OsString>, read: fn(&str) -> T) -> Self {
        let path = path.filter(|p| !p.is_empty()).map(PathBuf::from);
        Lines { path, read, now: Mutex::new((None, Arc::new(read("")))) }
    }

    pub fn get(&self) -> Arc<T> {
        let at = self.path.as_ref().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
        let mut now = self.now.lock().expect("no reader panics");
        if now.0 != at {
            let text = self.path.as_ref().filter(|_| at.is_some()).and_then(|p| std::fs::read_to_string(p).ok());
            *now = (at, Arc::new((self.read)(text.as_deref().unwrap_or(""))));
        }
        now.1.clone()
    }
}

/// rust-calls' lines, `"~^<METHOD> <path regexp>$" yes`, as typed/rust.py `routed` reads them: the calls Caddy sends
/// this core, so the calls a stream's are run here too.
pub fn rust_calls(text: &str) -> Vec<regex::Regex> {
    let line = regex::Regex::new(r#"^"~(\^[A-Z]+ /[^"]*\$)" yes$"#).expect("a regexp");
    text.lines().filter_map(|l| regex::Regex::new(&line.captures(l.trim())?[1]).ok()).collect()
}

/// rust-stream's lines, `<node|app> <kind>`: the kinds of frame this core serves itself, for whose streams. Only the
/// kinds this build serves: one it doesn't know is never said to Python, which would leave it to nobody.
pub fn rust_stream(text: &str) -> Vec<(String, String)> {
    let lines = text.lines().filter_map(|l| l.trim().split_once(' '));
    let serves = |l: &(&str, &str)| matches!(l, ("node" | "app", "calls") | ("node", "pushes"));
    lines.filter(serves).map(|(w, k)| (w.into(), k.into())).collect()
}

/// The kinds this core serves on a node's or an app's stream now, as the header says them: sorted, joined by commas.
fn kinds(core: &Core, whose: &str) -> String {
    let lines = core.rust_stream.get();
    let mut kinds: Vec<&str> = lines.iter().filter(|(w, _)| w == whose).map(|(_, k)| k.as_str()).collect();
    kinds.sort_unstable();
    kinds.dedup();
    kinds.join(",")
}

/// `X-MB-Stream-Serves`: `<kinds>.<unix time>.<hex HMAC-SHA256>` under `derive("x-mb-stream-serves/v1")`, over the
/// token's hash, whose stream it is (node, app), the kinds this core serves on it and the time.
pub fn serves(key: &[u8], token: &str, whose: &str, kinds: &str, at: i64) -> String {
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(format!("x-mb-stream/v1\n{}\n{whose}\n{kinds}\n{at}", auth::hash_token(token)).as_bytes());
    format!("{kinds}.{at}.{}", hex::encode(mac.finalize().into_bytes()))
}

/// Whose stream a token opens, as stream.py's is_node and is_app say: none for any other, which Python refuses.
async fn whose(core: &Core, token: &str) -> Option<&'static str> {
    let db = core.pool.get().await.ok()?;
    let row = db
        .query_opt("SELECT kind, role FROM tokens WHERE token_hash = $1", &[&auth::hash_token(token)])
        .await
        .ok()??;
    let (kind, role): (Option<String>, String) = (row.get(0), row.get(1));
    match kind.as_deref() {
        Some("node") => Some("node"),
        None if role == "daemon" => Some("node"),
        Some("app") => Some("app"),
        _ => None,
    }
}

/// The leg's handshake: the client's request as it came (its token, X-Forwarded-For, X-MB-Conn, User-Agent), with
/// the address and the name it came to where no proxy before us said them.
fn leg_request(
    core: &Core,
    headers: &HeaderMap,
    peer: SocketAddr,
    whose: Option<(&str, &str)>,
    kinds: &str,
) -> anyhow::Result<Request<()>> {
    let base: axum::http::Uri = core.python.parse()?;
    let authority = base.authority().ok_or_else(|| anyhow::anyhow!("MB_PYTHON_URL has no host"))?;
    // tungstenite's own handshake headers (its key, Host, Upgrade), then the client's
    let mut req = format!("ws://{authority}/v1/stream").into_client_request()?;
    let said = req.headers_mut();
    for (k, v) in headers {
        if !OWN.contains(&k.as_str()) && !k.as_str().starts_with("sec-websocket-") {
            said.append(k, v.clone());
        }
    }
    if !headers.contains_key("x-forwarded-for") {
        said.insert("x-forwarded-for", HeaderValue::from_str(&peer.ip().to_string())?);
    }
    if !headers.contains_key("x-forwarded-host") {
        if let Some(host) = headers.get("host") {
            said.insert("x-forwarded-host", host.clone());
        }
    }
    if let Some((whose, token)) = whose {
        let serves = serves(&core.signs_stream, token, whose, kinds, now() as i64);
        said.insert("x-mb-stream-serves", HeaderValue::from_str(&serves)?);
    }
    Ok(req)
}

async fn dial(req: Request<()>) -> Result<Leg, Response> {
    let down = |e: &dyn std::fmt::Display| {
        eprintln!("stream: Python's core didn't take the leg: {e}");
        StatusCode::SERVICE_UNAVAILABLE.into_response()
    };
    let authority = req.uri().authority().map(|a| a.to_string()).unwrap_or_default();
    // while Python restarts (a deploy), a new stream is held and the dial tried again, as Caddy holds one sent
    // straight to Python (lb_try_duration): a refused connection reached nobody
    let until = tokio::time::Instant::now() + hold();
    let tcp = loop {
        match tokio::net::TcpStream::connect(&authority).await {
            Ok(tcp) => break tcp,
            Err(e) if tokio::time::Instant::now() >= until => return Err(down(&e)),
            Err(_) => tokio::time::sleep(Duration::from_millis(250)).await,
        }
    };
    match tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::client_async(req, tcp)).await {
        Ok(Ok((leg, _))) => Ok(leg),
        // Python's own refusal, passed on as it was: its status (403: a close before it accepted), the board it moved
        // to (a 410's X-MB-Moved-To, which a node follows) and its body
        Ok(Err(tungstenite::Error::Http(r))) => {
            let (parts, body) = (*r).into_parts();
            let mut out = (parts.status, body.unwrap_or_default()).into_response();
            for name in ["content-type", "x-mb-moved-to"] {
                if let Some(v) = parts.headers.get(name) {
                    out.headers_mut().insert(name, v.clone());
                }
            }
            Err(out)
        }
        Ok(Err(e)) => Err(down(&e)),
        Err(_) => Err(down(&"no answer in 15 s")),
    }
}

/// GET /v1/stream.
pub async fn open(core: Arc<Core>, ws: WebSocketUpgrade, peer: SocketAddr, headers: HeaderMap) -> Response {
    let token = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' ').filter(|(s, _)| s.eq_ignore_ascii_case("bearer")).map(|(_, t)| t.trim()));
    let whose = match token {
        Some(t) => whose(&core, t).await,
        None => None,
    };
    let kinds = whose.map(|w| kinds(&core, w)).unwrap_or_default();
    let req = match leg_request(&core, &headers, peer, whose.zip(token), &kinds) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("stream: {e}");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    };
    let leg = match dial(req).await {
        Ok(leg) => leg,
        Err(refusal) => return refusal,
    };
    let from = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).map_or(peer.ip().to_string(), Into::into);
    // at most uvicorn's own 16 MiB a message, held before Python can refuse it (its limit is 1 MiB, said in a frame)
    let said = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    let stream = Stream {
        core,
        whose,
        kinds,
        token: token.unwrap_or_default().to_string(),
        peer,
        // a call answers as if it had come to the address the client connected to (stream.py `origin`)
        origin: [
            ("x-forwarded-for", from.clone()),
            ("x-forwarded-proto", said("x-forwarded-proto").unwrap_or_else(|| "http".into())),
            ("x-forwarded-host", said("x-forwarded-host").or(said("host")).unwrap_or_else(|| "localhost".into())),
        ],
        conn: hex::encode(&Sha256::digest(format!("{peer} {:?} {from}", SystemTime::now()))[..6]),
        calls: Arc::default(),
    };
    let mut r = ws.max_message_size(16 << 20).on_upgrade(move |client| async move {
        let started = std::time::Instant::now();
        let closed = pipe(client, leg, &stream).await;
        let whose = whose.unwrap_or("?");
        eprintln!("stream: {whose} from {from} {:.0} s closed {closed}", started.elapsed().as_secs_f64());
    });
    r.headers_mut().insert("x-pointman-core", HeaderValue::from_static("rust"));
    r
}

/// A frame to the client, given a ping's time to take it: one that doesn't (a Mac asleep, its buffer full) is gone,
/// as for a ping it didn't answer, or the pipe would wait on it and never ping.
async fn give(to: &mut futures_util::stream::SplitSink<WebSocket, Message>, m: Message) -> bool {
    matches!(tokio::time::timeout(ping(), to.send(m)).await, Ok(Ok(())))
}

/// One open stream: whose it is, and what its calls run here are sent with.
struct Stream {
    core: Arc<Core>,
    whose: Option<&'static str>,
    /// The kinds this core serves on it, as its leg's header said them: it's closed when rust-stream says others.
    kinds: String,
    token: String,
    peer: SocketAddr,
    origin: [(&'static str, String); 3],
    /// This stream among all, in its calls' X-MB-Conn (`stream:<conn>:<session>`, as stream.py's).
    conn: String,
    /// Its calls running here now.
    calls: Arc<AtomicUsize>,
}

/// One of a stream's calls, counted until its reply has gone to the client or been dropped with the stream, as
/// stream.py counts a call until its reply is sent: a client that reads slowly is held to that many answers.
pub(crate) struct Held(Arc<AtomicUsize>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A frame for the client: a ReplyFrame's text with the call it answers still counted (none for a call refused before
/// it ran, and for a push).
pub(crate) type Reply = (String, Option<Held>);

/// One CallFrame this core answers itself.
struct Call {
    id: u64,
    request: Request<axum::body::Body>,
}

/// Whether every number in this JSON is one core passes on (numbers.py: within ±2^53).
fn bounded(v: &Value) -> bool {
    match v {
        Value::Number(n) => match (n.as_i64(), n.as_f64()) {
            (Some(whole), _) => whole.unsigned_abs() <= MAX_WHOLE,
            (None, x) => !n.is_u64() && x.is_some_and(|x| x.abs() <= MAX_WHOLE as f64),
        },
        Value::Array(a) => a.iter().all(bounded),
        Value::Object(o) => o.values().all(bounded),
        _ => true,
    }
}

impl Stream {
    fn serves(&self, kind: &str) -> bool {
        self.kinds.split(',').any(|k| k == kind)
    }

    /// A frame from the client as a call this core runs: one rust-calls names, as stream.py's `run_call` would send
    /// it here (typed/rust.py `relay`), with the same headers. None for any other frame, and for a call Python would
    /// refuse or read otherwise (a number out of bounds, a path that isn't one): Python's leg gets those as they came.
    fn call(&self, text: &str) -> Option<Call> {
        if !self.serves("calls") || !text.starts_with("{\"call\"") {
            return None; // (a Frame's one key is its kind, and both ends write it with no space)
        }
        let frame: Value = serde_json::from_str(text).ok().filter(bounded)?;
        let call = frame.as_object().filter(|f| f.len() == 1)?.get("call")?.as_object()?;
        let text = |name: &str| call.get(name).and_then(Value::as_str);
        let id = match call.get("id")? {
            Value::String(s) => s.parse().ok()?,
            n => n.as_u64()?,
        };
        let (method, path) = (text("method").unwrap_or("GET").to_uppercase(), text("path")?);
        if path.contains(['?', '#'])
            || !self.core.rust_calls.get().iter().any(|c| c.is_match(&format!("{method} {path}")))
        {
            return None;
        }
        let mut query = Vec::new();
        for (name, value) in call.get("query").and_then(Value::as_object).into_iter().flatten() {
            for v in value.as_array().map_or(std::slice::from_ref(value), Vec::as_slice) {
                query.push((
                    name,
                    match v {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => {
                            n.as_f64().filter(|x| x.fract() == 0.0).map_or(n.to_string(), |x| format!("{x:.0}"))
                        }
                        Value::Bool(b) => b.to_string(),
                        Value::Null => String::new(),
                        _ => return None,
                    },
                ));
            }
        }
        let query = serde_urlencoded::to_string(&query).ok()?;
        let uri = if query.is_empty() { path.to_string() } else { format!("{path}?{query}") };
        let mut request = Request::builder().method(method.as_str()).uri(uri);
        let headers = request.headers_mut()?;
        for (name, value) in call.get("headers").and_then(Value::as_object).into_iter().flatten() {
            let name = name.to_lowercase();
            if CALL_HEADERS.contains(&name.as_str()) {
                headers.insert(HeaderName::try_from(name).ok()?, HeaderValue::from_str(value.as_str()?).ok()?);
            }
        }
        if !headers.contains_key("authorization") {
            headers.insert("authorization", HeaderValue::from_str(&format!("Bearer {}", self.token)).ok()?);
        }
        // each session its own key, as Caddy gives each HTTPS caller's connection one
        let who = match headers.get("x-mb-session").and_then(|v| v.to_str().ok()) {
            Some(session) => session.to_string(),
            None => hex::encode(Sha256::digest(headers["authorization"].as_bytes()))[..16].to_string(),
        };
        headers.insert("x-mb-conn", HeaderValue::from_str(&format!("stream:{}:{who}", self.conn)).ok()?);
        for (name, value) in &self.origin {
            headers.insert(*name, HeaderValue::from_str(value).ok()?);
        }
        let body = match text("body") {
            // (a body that isn't JSON: the route says so, as over HTTPS)
            Some(body) if serde_json::from_str::<Value>(body).is_ok_and(|b| !bounded(&b)) => return None,
            Some(body) => {
                headers.entry("content-type").or_insert(HeaderValue::from_static("application/json"));
                body.to_string().into()
            }
            None => axum::body::Body::empty(),
        };
        let mut request = request.body(body).ok()?;
        request.extensions_mut().insert(ConnectInfo(self.peer));
        Some(Call { id, request })
    }

    /// A call run on this core's own routes, as over HTTPS, its ReplyFrame given to `replies` (stream.py `run_call`).
    /// It finishes whether or not the stream is still there, as a call over HTTPS would.
    fn run(&self, call: Call, replies: &mpsc::UnboundedSender<Reply>) {
        let id = call.id;
        let reply = move |status: u16, body: Option<String>| {
            let mut reply = json!({"id": id.to_string(), "status": status});
            reply["body"] = body.map_or(Value::Null, Value::String);
            reply.as_object_mut().expect("an object").retain(|_, v| !v.is_null());
            json!({ "reply": reply }).to_string()
        };
        let most = if self.whose == Some("app") { 64 } else { 512 };
        if self.calls.load(Ordering::Relaxed) >= most {
            let which = if most == 64 { "an app's" } else { "one" };
            let said = json!({"detail": format!("at most {most} calls at once on {which} stream")});
            let _ = replies.send((reply(429, Some(said.to_string())), None));
            return;
        }
        self.calls.fetch_add(1, Ordering::Relaxed);
        let (core, held, replies) = (self.core.clone(), Held(self.calls.clone()), replies.clone());
        tokio::spawn(async move {
            let _running = core.stream_calls.read().await; // (stopping waits for it: `drained`)
            let router = core.router.get().expect("the router serves this stream").clone();
            let Ok(answer) = router.oneshot(call.request).await;
            let status = answer.status().as_u16();
            let said = match axum::body::to_bytes(answer.into_body(), usize::MAX).await {
                Ok(raw) if raw.len() > MAX_REPLY => reply(413, Some(too_big(raw.len()))),
                // the answer's JSON text as the route wrote it; one that isn't JSON as a JSON string of its text
                Ok(raw) if raw.is_empty() => reply(status, None),
                Ok(raw) => reply(
                    status,
                    Some(match std::str::from_utf8(&raw) {
                        Ok(text) if serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok() => text.to_string(),
                        _ => Value::String(String::from_utf8_lossy(&raw).into_owned()).to_string(),
                    }),
                ),
                Err(_) => reply(500, Some(json!({"detail": "core failed this call"}).to_string())),
            };
            let _ = replies.send((said, Some(held)));
        });
    }
}

/// The body of the 413 an answer of `len` bytes gets, byte for byte stream.py's: its `{len:,}`, and json.dumps's space.
fn too_big(len: usize) -> String {
    let digits = len.to_string();
    let grouped: Vec<&str> = digits.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap()).collect();
    format!("{{\"detail\": \"the answer is {} bytes; fetch it over HTTPS\"}}", grouped.join(","))
}

/// Stream calls still running when this core stops are let finish, for at most `secs` (stream.py `drain`).
pub async fn drained(core: &Core, secs: u64) {
    let _ = tokio::time::timeout(Duration::from_secs(secs), core.stream_calls.write()).await;
}

/// A stream's line once Python has welcomed it: `stream: node mac-m4 from <address> open, serves calls,pushes`.
fn opened(stream: &Stream, machine: Option<&str>) -> String {
    let whose = [stream.whose.unwrap_or("?"), machine.unwrap_or_default()].join(" ");
    let serves = if stream.kinds.is_empty() { "nothing" } else { &stream.kinds };
    format!("stream: {} from {} open, serves {serves}", whose.trim_end(), stream.origin[0].1)
}

/// A node's hello, if this frame is one as Python reads it (typed/stream.py `loads`: the JSON name or the proto's,
/// however it's spaced): its machine's name, 64 characters of it.
fn hello(text: &str) -> Option<Option<String>> {
    let frame: Value = serde_json::from_str(text).ok()?;
    let hello = frame.get("nodeHello").or_else(|| frame.get("node_hello")).filter(|h| h.is_object())?;
    Some(hello["machine"]["name"].as_str().map(|m| m.chars().take(64).collect()))
}

/// Frames passed both ways until either end goes: the close code the client was given, or 0 when it went first.
async fn pipe(client: WebSocket, leg: Leg, stream: &Stream) -> u16 {
    let (mut to_client, mut from_client) = client.split();
    let (mut to_leg, mut from_leg) = leg.split();
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + ping(), ping());
    let mut unanswered = false;
    // rust-stream looked at every 2 s: a stream whose kinds changed is closed, and comes back with the new ones
    let mut look = tokio::time::interval(Duration::from_secs(2));
    let (replies, mut answered) = mpsc::unbounded_channel();
    // nothing of this core's own goes to the client before Python's welcome has: a node skips what comes before it
    let mut welcomed = false;
    // a node's pushes (pushes.rs) start at its hello, so nothing that changes from its welcome on is missed
    let mut pushes: Option<tokio::task::JoinHandle<bool>> = None;
    // a node's machine, as its hello named it: its open line says it, to match Python's `connected` line
    let mut machine: Option<String> = None;
    let code = loop {
        tokio::select! {
            m = from_client.next() => {
                // any frame from a node that has said its hello answers the ping, not only its pong (MB-1140): on a
                // lossy link the pong waits behind what the node is sending, while that still arrives
                if machine.is_some() && matches!(m, Some(Ok(_))) {
                    unanswered = false;
                }
                match m {
                    Some(Ok(Message::Text(t))) => {
                        // (only frames before the welcome are read for it: the hello is one of them)
                        if let Some(said) = (machine.is_none() && !welcomed).then(|| hello(&t)).flatten() {
                            if stream.serves("pushes") {
                                let (core, token) = (stream.core.clone(), stream.token.clone());
                                pushes = Some(tokio::spawn(crate::pushes::push(core, token, said.clone(), replies.clone())));
                            }
                            machine = Some(said.unwrap_or_default());
                        }
                        match stream.call(&t).filter(|_| welcomed) {
                            Some(call) => stream.run(call, &replies),
                            None if to_leg.send(tungstenite::Message::text(t.as_str())).await.is_err() => break RESTART,
                            None => {}
                        }
                    }
                    Some(Ok(Message::Binary(b))) => {
                        if to_leg.send(tungstenite::Message::binary(b)).await.is_err() {
                            break RESTART;
                        }
                    }
                    Some(Ok(Message::Pong(_))) => unanswered = false,
                    Some(Ok(Message::Ping(_))) => {}          // answered by axum
                    Some(Ok(Message::Close(f))) => {
                        let f = f.map(|f| tungstenite::protocol::CloseFrame {
                            code: CloseCode::from(f.code),
                            reason: f.reason.as_str().into(),
                        });
                        let _ = to_leg.send(tungstenite::Message::Close(f)).await;
                        break 0;
                    }
                    Some(Err(_)) | None => break 0,
                }
            }
            m = from_leg.next() => match m {
                Some(Ok(tungstenite::Message::Text(t))) => {
                    if !welcomed && (t.starts_with("{\"nodeWelcome\"") || t.starts_with("{\"appWelcome\"")) {
                        welcomed = true;
                        eprintln!("{}", opened(stream, machine.as_deref()));
                    }
                    if !give(&mut to_client, Message::text(t.as_str())).await {
                        break 0;
                    }
                }
                Some(Ok(tungstenite::Message::Close(Some(f)))) => {
                    let code = u16::from(f.code);
                    let said = CloseFrame { code, reason: f.reason.as_str().into() };
                    let _ = to_client.send(Message::Close(Some(said))).await;
                    return code;
                }
                Some(Ok(tungstenite::Message::Close(None))) | Some(Err(_)) | None => break RESTART,
                // Python's pings, which tungstenite answers. Bytes too: Python's core sends a client none (no
                // send_bytes under server/), and one it ever sent would be dropped here
                Some(Ok(_)) => {}
            },
            Some((reply, _held)) = answered.recv(), if welcomed => {
                if !give(&mut to_client, Message::text(reply)).await {
                    break 0;
                }
            }
            // its pushes failed (the database went): Python sends this stream none, so it's closed as a restart, and
            // the node reads what it missed as it connects
            sent = async { pushes.as_mut().unwrap().await }, if pushes.is_some() => {
                pushes = None;
                if !matches!(sent, Ok(true)) {
                    break RESTART;
                }
            }
            _ = look.tick() => {
                if stream.whose.is_some_and(|whose| kinds(&stream.core, whose) != stream.kinds) {
                    break RESTART;
                }
            }
            _ = tick.tick() => {
                // a client that hasn't answered the last ping is gone (a Mac asleep, MB-577): Python hears with the leg
                if unanswered || !give(&mut to_client, Message::Ping(Default::default())).await {
                    break 0;
                }
                unanswered = true;
            }
        }
    };
    if let Some(pushes) = pushes {
        pushes.abort();
    }
    if code != 0 {
        let said = CloseFrame { code, reason: "core restarted: connect again".into() };
        let _ = to_client.send(Message::Close(Some(said))).await;
    }
    let _ = to_leg.close().await;
    code
}

#[cfg(test)]
mod tests {
    #[test]
    fn serves_is_signed_as_python_checks_it() {
        // hmac.new(b"k", b"x-mb-stream/v1\n" + sha256(b"tok").hexdigest() + b"\nnode\ncalls,jobs\n1796540400", sha256)
        let said = super::serves(b"k", "tok", "node", "calls,jobs", 1_796_540_400);
        assert_eq!(said, format!("calls,jobs.1796540400.{}", SIGNATURE));
    }

    #[test]
    fn an_answer_too_big_is_refused_in_pythons_words() {
        // json.dumps({"detail": f"the answer is {23920048:,} bytes; fetch it over HTTPS"})
        assert_eq!(super::too_big(23_920_048), r#"{"detail": "the answer is 23,920,048 bytes; fetch it over HTTPS"}"#);
        assert_eq!(super::too_big(8_388_609), r#"{"detail": "the answer is 8,388,609 bytes; fetch it over HTTPS"}"#);
    }

    #[test]
    fn a_call_is_counted_until_its_reply_has_gone_or_its_stream_has() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = std::sync::Arc::new(AtomicUsize::new(2));
        let (replies, mut answered) = tokio::sync::mpsc::unbounded_channel::<super::Reply>();
        for _ in 0..2 {
            replies.send(("{}".into(), Some(super::Held(calls.clone())))).unwrap();
        }
        replies.send(("{}".into(), None)).unwrap(); // (a call refused before it ran was never counted)
        assert_eq!(calls.load(Ordering::Relaxed), 2); // answered, but still waiting for the client to take them
        let (_reply, held) = answered.try_recv().unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 2); // being given to the client
        drop(held);
        assert_eq!(calls.load(Ordering::Relaxed), 1); // given
        drop(answered); // the stream went: what waited for it goes too
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_hello_is_found_however_its_written() {
        let named = Some(Some("studio".to_string()));
        assert_eq!(super::hello(r#"{"nodeHello":{"machine":{"name":"studio"}}}"#), named);
        assert_eq!(super::hello("{ \"node_hello\" : {\"protocol\": 2, \"machine\": {\"name\": \"studio\"}} }"), named);
        assert_eq!(super::hello(r#"{"nodeHello":{}}"#), Some(None));
        for other in
            [r#"{"appHello":{}}"#, r#"{"nodeHello":"studio"}"#, r#"{"call":{"id":"nodeHello"}}"#, "{\"nodeHello\""]
        {
            assert_eq!(super::hello(other), None, "{other}");
        }
    }
    const SIGNATURE: &str = "ce21dd8cde77ee580bdc97a5f8925df23c992eea565bf3897afee56af959e3a5";
}
