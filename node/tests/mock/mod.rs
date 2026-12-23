//! A small stand-in for core's `/v1/stream`, for tests: it checks the token, answers `hello`, answers
//! calls the way core would (`/mcp` as JSON-RPC, `PATCH /v1/node/requests/{id}`), and tells the test
//! everything it sees. The test can send frames, close the connection, or make core go silent.
//!
//! The wire is protocol 2's, stream.proto's Frames in the standard JSON (TYPES-12); the tests write and read
//! today's `{"t": …}` objects, which [`Frames`] converts at the stand-in's edge with the node's own converter.

#![allow(dead_code)]

use std::io::{Read, Seek, SeekFrom};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::Message;

pub const TOKEN: &str = "node-test-token-0123456789";
/// The agents the stand-in core lists (ListAgents), mem_100 on, in this order.
/// One it doesn't list (sessions.rs's @stray) has its id from GetMember by name, as every handle does here.
pub const AGENTS: [&str; 11] =
    ["scene", "scout", "mbtest", "ranger", "panels", "loupe", "asker", "cairn", "editor", "design", "foreman"];

#[derive(Debug)]
pub enum Event {
    Rejected,
    Hello { conn: usize, hello: Value, auth: Option<String>, ctl: mpsc::UnboundedSender<Ctl> },
    Frame { conn: usize, frame: Value },
    Ping { conn: usize },
    Gone { conn: usize },
}

#[derive(Debug)]
pub enum Ctl {
    Send(Value),
    Close,
    /// Stop reading and writing (no pongs, no replies), as a dead peer would.
    Silence,
}

#[derive(Clone)]
pub struct Opts {
    pub token: String,
    pub ping: f64,
    /// What the welcome says of pane resume: seconds core holds a dropped node's panes (none: it doesn't)
    pub pane_resume: Option<f64>,
    /// What the welcome says of terminal resume: seconds core holds a dropped node's terminals (none: it doesn't)
    pub term_resume: Option<f64>,
    pub refuse_hello: bool,
    /// Answer hello as a core from before the switch would: one error in protocol 1's `{"t": …}` JSON, then 4400.
    pub old_core: bool,
    /// Never answer the first `PATCH /v1/node/requests/...` (as if the stream dropped before the reply).
    pub hang_first_patch: Arc<AtomicBool>,
    /// Answer this many `PATCH /v1/node/runs/...` with 429, as core's rate limit does, then as usual.
    pub limit_run_patches: Arc<std::sync::atomic::AtomicUsize>,
    /// The vault's side of core: machines' keys (all approved) and the seals it keeps.
    pub vault: Arc<Mutex<MockVault>>,
    /// Questions core has been sent (MB-259): their ids are q_1, q_2, … in this core.
    pub questions: Arc<std::sync::atomic::AtomicUsize>,
    /// The review notes `GET /v1/node/notes` answers with (a test sets them).
    pub notes: Arc<Mutex<Value>>,
    /// Files the node PUT to `/v1/node/blobs/{sha256}` over HTTP, by the sha256 in the path (MB-353),
    /// and what `GET /media/{sha256}/{name}` sends (a test may put files here for the node to fetch).
    pub blobs: Arc<Mutex<std::collections::BTreeMap<String, Vec<u8>>>>,
    /// Core's side of MCP servers' sign-ins (MB-352): whose tokens are whose, states, codes, tokens.
    pub oauth: Arc<Mutex<MockOAuth>>,
    /// Board files `GET /v1/node/assets/{id}` answers with, by id (MB-356); 404 for any other. A job's fetch,
    /// `GET /v1/node/requests/{job}/assets/{id}` (MB-817), answers with the same unless `job_refusals` says otherwise.
    pub assets: Arc<Mutex<serde_json::Map<String, Value>>>,
    /// What a job's fetch of a board file answers instead (MB-817), by `<job>/<asset id>` or `<job>/*` (every file):
    /// `(status, message)`, as core refuses a file the job's member can't see (404) or a job with no member (403).
    pub job_refusals: Arc<Mutex<std::collections::BTreeMap<String, (u16, String)>>>,
    /// How long `GET /media/…` waits before it answers (a slow line).
    pub media_delay: Duration,
    /// The machine's person's app settings (MB-366): `{version, values, set}` for `GET`/`PUT /v1/node/config`;
    /// null answers 404, as for a machine nobody approved.
    pub config: Arc<Mutex<Value>>,
    /// The machine's person's own themes (MB-382): `{person, version, themes: [{id, toml, updated_at}]}` for
    /// `GET /v1/node/themes` and `PUT`/`DELETE /v1/node/themes/{id}`; null answers 404, as for a machine
    /// nobody approved.
    pub themes: Arc<Mutex<Value>>,
    /// How long a `PUT`/`DELETE /v1/node/themes/{id}` waits before it answers (the change is made at once).
    pub themes_delay: Duration,
    /// The workspace's MCP servers on the node's machine, as `GET /v1/node/agent/mcp-servers` lists them (each a
    /// record with its `agents`); null answers 404, as a core from before them.
    pub mcp_servers: Arc<Mutex<Value>>,
    /// Extensions' own files (EXT-62, core's extfiles.py), by `<ext>/<path>`: each version's `{text, by, updated_at}`,
    /// oldest first. Only `demo` is installed on the node's machine.
    pub extfiles: Arc<Mutex<std::collections::BTreeMap<String, Vec<Value>>>>,
    /// What `POST /v1/node/agents/{handle}/live` answers (VOICE-6), each once and in order: `(status, body)`. With none
    /// left, a 404, as a core from before it.
    pub live: Arc<Mutex<std::collections::VecDeque<(u16, Value)>>>,
    /// Agents that run on the node's own machine (VOICE-23): `GET /v1/node/agents/{handle}` answers 200 for these, as
    /// core does only for an agent on the asking machine. Any other handle falls through to the 404 core gives an agent
    /// elsewhere, so remote agents stay remote.
    pub here: Arc<Mutex<Vec<String>>>,
    /// Core's traces (MB-669, TraceService): each run's events, the appends as asked, and the logs attached.
    pub traces: Arc<Mutex<MockTraces>>,
    /// Core's shared Google client (MB-841) for `GET /v1/node/oauth/google/client` and `POST …/token`: null answers
    /// 404 `no_shared_client`, as a self-hosted core; `{client_id, redirect_uri}` the client, and `{"down": true}`
    /// 502 `upstream`, as when the cloud doesn't answer. See [`shared_oauth_answer`] for the token calls.
    pub shared_oauth: Arc<Mutex<Value>>,
}

/// Core's side of runs' traces (MB-669): AppendRunEvents keeps the first of each seq and refuses a batch that starts
/// past its last + 1 (409), as core does; AttachRunLog takes a sha256 whose bytes the workspace has (uploaded through
/// /v1's uploads to ws_1, whose bytes go over HTTP and are kept in `Opts.blobs` by their sha256).
#[derive(Default)]
pub struct MockTraces {
    /// Each run's events as kept (`run_5` → its events in seq order).
    pub events: std::collections::BTreeMap<String, Vec<Value>>,
    /// Each AppendRunEvents as asked: its run, its first seq and how many it had.
    pub appends: Vec<(String, i64, usize)>,
    /// What each append said the run was doing, when it said (VEL-9): its run, and `{activity, steps}`.
    pub doing: Vec<(String, Value)>,
    /// Answer this many appends with 503 first, as a core that's restarting.
    pub fail_appends: usize,
    /// Keep each batch but answer a `last` one short of it, as a core stuck behind would (shipwright, [23580]).
    pub stale: bool,
    /// Answer this many attaches with 503 first, as an object store refusing writes (MB-662).
    pub fail_attaches: usize,
    /// Each run's log as attached: its sha256.
    pub logs: std::collections::BTreeMap<String, String>,
    /// Uploads begun, by id: their sha256.
    pub uploads: std::collections::BTreeMap<String, String>,
}

impl MockTraces {
    /// A run's events' kinds, in order.
    pub fn kinds(&self, run: &str) -> Vec<String> {
        self.events.get(run).into_iter().flatten().map(|e| e["kind"].as_str().unwrap_or("?").to_string()).collect()
    }
}

fn int(v: &Value) -> Option<i64> {
    v.as_i64().or(v.as_str().and_then(|s| s.parse().ok()))
}

/// TraceService and /v1's uploads, for the node's traces (MB-669).
pub fn traces_answer(
    call: &Value,
    traces: &Mutex<MockTraces>,
    blobs: &Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
) -> Option<(Duration, u16, Value)> {
    let (method, path, body) = (call["method"].as_str()?, call["path"].as_str()?, &call["body"]);
    let rest = path.split('?').next()?.strip_prefix("/v1/workspaces/ws_1/")?;
    let mut t = traces.lock().unwrap();
    let unavailable = json!({"error": {"code": "unavailable", "message": "core is restarting"}});
    if let Some(run) =
        rest.strip_prefix("runs/").and_then(|r| r.strip_suffix("/events:append")).filter(|_| method == "POST")
    {
        if t.fail_appends > 0 {
            t.fail_appends -= 1;
            return Some((Duration::ZERO, 503, unavailable));
        }
        // protobuf's JSON leaves out a zero: an event with no seq is seq 0, and a last of 0 is no `last` at all
        let seq = |e: &Value| int(&e["seq"]).unwrap_or(0);
        let events = body["events"].as_array().cloned().unwrap_or_default();
        let first = events.first().map(seq).unwrap_or(0);
        t.appends.push((run.to_string(), first, events.len()));
        if body.get("activity").is_some() || body.get("steps").is_some() {
            t.doing.push((run.to_string(), json!({"activity": body["activity"], "steps": body["steps"]})));
        }
        let stale = t.stale;
        let kept = t.events.entry(run.to_string()).or_default();
        let last = kept.len() as i64 - 1;
        if first > last + 1 {
            let refused = json!({"error": {"code": "conflict", "message": format!("core has up to seq {last}")},
                                 "last": last.to_string()});
            return Some((Duration::ZERO, 409, refused));
        }
        for e in events {
            if seq(&e) == kept.len() as i64 {
                kept.push(e);
            }
        }
        let last = kept.len() as i64 - 1 - i64::from(stale);
        let answer = if last == 0 { json!({}) } else { json!({"last": last.to_string()}) };
        return Some((Duration::ZERO, 200, answer));
    }
    if let Some(run) =
        rest.strip_prefix("runs/").and_then(|r| r.strip_suffix("/log:attach")).filter(|_| method == "POST")
    {
        if t.fail_attaches > 0 {
            t.fail_attaches -= 1;
            return Some((Duration::ZERO, 503, unavailable));
        }
        let sha = body["sha256"].as_str().unwrap_or_default().to_string();
        let Some(bytes) = blobs.lock().unwrap().get(&sha).map(Vec::len) else {
            let refused =
                json!({"error": {"code": "invalid_request", "message": "the workspace doesn't have those bytes"}});
            return Some((Duration::ZERO, 400, refused));
        };
        t.logs.insert(run.to_string(), sha.clone());
        return Some((
            Duration::ZERO,
            200,
            json!({"log": {"run": {"id": run}, "sha256": sha, "bytes": bytes.to_string()}}),
        ));
    }
    if rest == "uploads" && method == "POST" {
        let (sha, size) = (body["sha256"].as_str().unwrap_or_default().to_string(), int(&body["size"]).unwrap_or(0));
        if blobs.lock().unwrap().contains_key(&sha) {
            let done = json!({"sha256": sha, "size": size.to_string(), "done": true, "received": size.to_string(), "via": "VIA_CORE"});
            return Some((Duration::ZERO, 200, json!({"upload": done})));
        }
        let id = format!("upl_{}", t.uploads.len() + 1);
        t.uploads.insert(id.clone(), sha.clone());
        let up = json!({"id": id, "sha256": sha, "size": size.to_string(), "done": false, "received": "0", "via": "VIA_CORE"});
        return Some((Duration::ZERO, 200, json!({"upload": up})));
    }
    None
}

/// Core's OAuth sign-ins for extensions (server/oauth.py), as far as the node uses them.
#[derive(Default)]
pub struct MockOAuth {
    /// sessions' board tokens: (member, person)
    pub tokens: std::collections::BTreeMap<String, (String, String)>,
    /// each sign-in state the node told core of, as sent
    pub states: Vec<Value>,
    /// codes the provider sent back, by state: (code, iss), each given once
    pub codes: std::collections::BTreeMap<String, (String, Option<String>)>,
    /// (extension, person): the secret ids of their tokens' versions, oldest first (the vault keeps the seals).
    /// `GET …/oauth/tokens` answers the newest one sealed to the machine asking.
    pub versions: std::collections::BTreeMap<(String, String), Vec<i64>>,
    /// One refresher per token (thread 10562 [10805]): (extension, person) → the machine that refreshes them. A
    /// sign-in's save (its `state`), or the first save, makes it the machine saving; any other save from another
    /// machine is a 409 `not_refresher`. None: a core from before, which says nothing of it (no `refresh`, no
    /// `…/oauth/refreshes`) and takes anyone's save.
    pub refreshers: Option<std::collections::BTreeMap<(String, String), String>>,
}

#[derive(Default)]
pub struct MockVault {
    pub keys: serde_json::Map<String, Value>,
    pub seals: std::collections::BTreeMap<(i64, String), String>,
    /// The workspace owners' devices core lists for `GET /v1/node/devices`: `{name, key, handle}`.
    pub devices: Vec<Value>,
    /// What core answers `GET /v1/node/devices/{fingerprint}` with (`{"device": {fingerprint, key, name}}`), by
    /// fingerprint; 404 for any other.
    pub vouched: std::collections::BTreeMap<String, Value>,
    /// What each store_secret call (an agent's, or the node's for an agent's `/secrets add`, thread 7431) had read:
    /// `{name, payload, access, headers}`. Real core asks the machine to read and seal it (`secret_read`); the mock
    /// reads the file itself, as that job would.
    pub stored: Vec<Value>,
    /// The vault's names this machine holds seals for, as `GET /v1/node/vault` lists them under its `prefix`.
    pub names: Vec<String>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            token: TOKEN.into(),
            ping: 20.0,
            pane_resume: None,
            term_resume: None,
            refuse_hello: false,
            old_core: false,
            hang_first_patch: Arc::new(AtomicBool::new(false)),
            limit_run_patches: Arc::default(),
            vault: Arc::default(),
            questions: Arc::default(),
            notes: Arc::new(Mutex::new(json!([]))),
            blobs: Arc::default(),
            oauth: Arc::default(),
            assets: Arc::default(),
            job_refusals: Arc::default(),
            media_delay: Duration::ZERO,
            config: Arc::new(Mutex::new(Value::Null)),
            themes: Arc::new(Mutex::new(Value::Null)),
            themes_delay: Duration::ZERO,
            mcp_servers: Arc::new(Mutex::new(Value::Null)),
            extfiles: Arc::default(),
            live: Arc::default(),
            here: Arc::default(),
            traces: Arc::default(),
            shared_oauth: Arc::new(Mutex::new(Value::Null)),
        }
    }
}

pub struct Mock {
    pub addr: SocketAddr,
    pub events: mpsc::UnboundedReceiver<Event>,
    /// Every call frame core got, in order (events are consumed by waits; this isn't).
    pub history: Arc<Mutex<Vec<Value>>>,
    /// Every frame the node sent, its hello first, as the wire had it.
    pub wire: Arc<Mutex<Vec<String>>>,
    /// The stand-in's converter, for a test that passes the node's frames on as the wire has them (an app's relay).
    pub frames: Arc<Frames>,
}

/// The node's own converter for the stream's frames (`pointman frames typed|today`), one of each way kept running for
/// a stand-in core. A command's params go through core's mapping (jobparams::params_pb), as core sends them.
pub struct Frames {
    typed: Mutex<Pipe>,
    today: Mutex<Pipe>,
}

struct Pipe {
    child: Child,
    to: std::process::ChildStdin,
    from: std::io::BufReader<std::process::ChildStdout>,
}

impl Pipe {
    fn start(way: &str) -> Pipe {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pointman"))
            .args(["frames", way])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let to = child.stdin.take().unwrap();
        let from = std::io::BufReader::new(child.stdout.take().unwrap());
        Pipe { child, to, from }
    }

    /// One line the other way; None for `null`, one that isn't a frame.
    fn convert(&mut self, line: &str) -> Option<String> {
        use std::io::{BufRead, Write};
        writeln!(self.to, "{line}").unwrap();
        self.to.flush().unwrap();
        let mut got = String::new();
        self.from.read_line(&mut got).unwrap();
        let got = got.trim_end();
        (got != "null").then(|| got.to_string())
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Frames {
    pub fn start() -> Frames {
        Frames { typed: Mutex::new(Pipe::start("typed")), today: Mutex::new(Pipe::start("today")) }
    }

    /// One of today's frames as it goes on the wire: its Frame. One stream.proto hasn't got goes as the test wrote it,
    /// as a frame of a kind a later core might send.
    pub fn wire(&self, today: &Value) -> String {
        let text = today.to_string();
        self.typed.lock().unwrap().convert(&text).unwrap_or(text)
    }

    /// A frame off the wire as today's object; null for one that isn't a Frame.
    pub fn today(&self, wire: &str) -> Value {
        self.today.lock().unwrap().convert(wire).map_or(Value::Null, |t| serde_json::from_str(&t).unwrap())
    }
}

impl Mock {
    pub async fn start(opts: Opts) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        Self::serve(listener, opts)
    }

    pub async fn start_on(addr: SocketAddr, opts: Opts) -> Mock {
        let listener = TcpListener::bind(addr).await.unwrap();
        Self::serve(listener, opts)
    }

    fn serve(listener: TcpListener, opts: Opts) -> Mock {
        let addr = listener.local_addr().unwrap();
        let (tx, events) = mpsc::unbounded_channel();
        let history: Arc<Mutex<Vec<Value>>> = Arc::default();
        let wire: Arc<Mutex<Vec<String>>> = Arc::default();
        let frames = Arc::new(Frames::start());
        let (h, w, f) = (history.clone(), wire.clone(), frames.clone());
        tokio::spawn(async move {
            let mut n = 0;
            loop {
                let (tcp, _) = listener.accept().await.unwrap();
                n += 1;
                let seen = Seen { history: h.clone(), wire: w.clone(), frames: f.clone() };
                tokio::spawn(connection(tcp, n, opts.clone(), tx.clone(), seen));
            }
        });
        Mock { addr, events, history, wire, frames }
    }

    /// Waits for a call frame in the history, from position `from` on, that `want` takes.
    pub async fn seen(&self, from: usize, secs: f64, mut want: impl FnMut(&Value) -> bool) -> Option<Value> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        loop {
            if let Some(f) = self.history.lock().unwrap().iter().skip(from).find(|f| want(f)) {
                return Some(f.clone());
            }
            if tokio::time::Instant::now() > deadline {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The next event that `pick` takes, within `secs`.
    pub async fn wait<T>(&mut self, secs: f64, mut pick: impl FnMut(Event) -> Option<T>) -> Option<T> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
        loop {
            match tokio::time::timeout_at(deadline, self.events.recv()).await {
                Ok(Some(e)) => {
                    if let Some(t) = pick(e) {
                        return Some(t);
                    }
                }
                _ => return None,
            }
        }
    }

    pub async fn hello(&mut self, secs: f64) -> Option<(usize, Value, Option<String>, mpsc::UnboundedSender<Ctl>)> {
        self.wait(secs, |e| match e {
            Event::Hello { conn, hello, auth, ctl } => Some((conn, hello, auth, ctl)),
            _ => None,
        })
        .await
    }

    /// The next call frame matching `want`.
    pub async fn call(&mut self, secs: f64, mut want: impl FnMut(&Value) -> bool) -> Option<Value> {
        self.wait(secs, |e| match e {
            Event::Frame { frame, .. } if frame["t"] == "call" && want(&frame) => Some(frame),
            _ => None,
        })
        .await
    }
}

/// What a connection keeps for the test, and its converter.
struct Seen {
    history: Arc<Mutex<Vec<Value>>>,
    wire: Arc<Mutex<Vec<String>>>,
    frames: Arc<Frames>,
}

// tungstenite's handshake callback returns its error response by value
#[allow(clippy::result_large_err)]
async fn connection(
    tcp: tokio::net::TcpStream,
    conn: usize,
    opts: Opts,
    events: mpsc::UnboundedSender<Event>,
    seen: Seen,
) {
    let Seen { history, wire, frames } = seen;
    let mut auth = None;
    let want = format!("Bearer {}", opts.token);
    // a small file the node sends in one PUT, over HTTP beside the stream (files.rs's put_small)
    let mut head = [0u8; 4];
    if matches!(tcp.peek(&mut head).await, Ok(4)) && &head == b"PUT " {
        return blob(tcp, &want, &opts.blobs, &history).await;
    }
    // core's JSON calls over HTTPS rather than the stream, as the CLI makes them (`pointman traces backfill`)
    let first = peeked(&tcp, 11).await;
    if first.starts_with(b"POST ") || first.starts_with(b"GET /v1/me ") {
        return http_call(tcp, &want, &opts, &history).await;
    }
    // a signed link to a file (`/media/{sha256}/{name}?e=…&s=…`), fetched over HTTP
    if peeked(&tcp, 11).await.starts_with(b"GET /media/") {
        return media(tcp, &opts.blobs, &history, opts.media_delay).await;
    }
    let ws = tokio_tungstenite::accept_hdr_async(tcp, |req: &Request, resp: Response| {
        let got = req.headers().get("authorization").and_then(|v| v.to_str().ok()).map(str::to_string);
        auth = got.clone();
        if req.uri().path() != "/v1/stream" || got.as_deref() != Some(want.as_str()) {
            let mut e = ErrorResponse::new(Some("no".into()));
            *e.status_mut() = StatusCode::FORBIDDEN;
            return Err(e);
        }
        Ok(resp)
    })
    .await;
    let Ok(mut ws) = ws else {
        let _ = events.send(Event::Rejected);
        return;
    };
    let hello: Value = match ws.next().await {
        Some(Ok(Message::Text(t))) => {
            wire.lock().unwrap().push(t.to_string());
            frames.today(t.as_str())
        }
        _ => return,
    };
    let (ctl_tx, mut ctl) = mpsc::unbounded_channel();
    let _ = events.send(Event::Hello { conn, hello: hello.clone(), auth, ctl: ctl_tx });
    if opts.refuse_hello || opts.old_core {
        let refused = if opts.old_core {
            json!({"t": "error", "error": "core speaks protocol [1]; say hello with one of them"}).to_string()
        } else {
            frames.wire(&json!({"t": "error", "error": "core speaks protocol [3]"}))
        };
        let _ = ws.send(Message::text(refused)).await;
        let _ = ws.send(Message::Close(Some(CloseFrame { code: CloseCode::from(4400), reason: "".into() }))).await;
        return;
    }
    // the node's machine with both halves, as core's welcome names it (TYPES-20)
    let mut welcome = json!({"t": "welcome", "protocol": 2, "core": "mock", "node": hello["node"], "ping": opts.ping,
                             "machine": {"id": "machine_1", "name": hello["machine"]}});
    if let Some(s) = opts.term_resume {
        welcome["term_resume"] = json!(s);
    }
    if let Some(s) = opts.pane_resume {
        welcome["pane_resume"] = json!(s);
    }
    if ws.send(Message::text(frames.wire(&welcome))).await.is_err() {
        return;
    }
    let (out_tx, mut out) = mpsc::unbounded_channel::<String>();
    loop {
        tokio::select! {
            msg = ws.next() => match msg {
                Some(Ok(Message::Text(t))) => {
                    wire.lock().unwrap().push(t.to_string());
                    let frame = frames.today(t.as_str());
                    if frame["t"] == "call" {
                        history.lock().unwrap().push(frame.clone());
                        let out_tx = out_tx.clone();
                        let f = frame.clone();
                        let hang = f["method"] == "PATCH" && opts.hang_first_patch.swap(false, Ordering::SeqCst);
                        let limited = f["method"] == "PATCH"
                            && f["path"].as_str().is_some_and(|p| p.starts_with("/v1/node/runs/"))
                            && opts.limit_run_patches.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok();
                        let vault = opts.vault.clone();
                        let questions = opts.questions.clone();
                        let notes = opts.notes.clone();
                        let oauth = opts.oauth.clone();
                        let assets = opts.assets.clone();
                        let job_refusals = opts.job_refusals.clone();
                        let config = opts.config.clone();
                        let themes = opts.themes.clone();
                        let themes_delay = opts.themes_delay;
                        let mcp_servers = opts.mcp_servers.clone();
                        let extfiles = opts.extfiles.clone();
                        let live = opts.live.clone();
                        let here = opts.here.clone();
                        let (traces, blobs) = (opts.traces.clone(), opts.blobs.clone());
                        let shared_oauth = opts.shared_oauth.clone();
                        let frames = frames.clone();
                        tokio::spawn(async move {
                            if hang {
                                return;
                            }
                            if limited {
                                let body = json!({"error": {"code": "rate_limited", "message": "too many requests"}});
                                let _ = out_tx.send(frames.wire(&json!({"t": "reply", "id": f["id"], "status": 429, "body": body})));
                                return;
                            }
                            let got = mcp_servers_answer(&f, &mcp_servers)
                                .or_else(|| approvals_answer(&f))
                                .or_else(|| config_answer(&f, &config))
                                .or_else(|| themes_answer(&f, &themes, themes_delay))
                                .or_else(|| extfiles_answer(&f, &extfiles))
                                .or_else(|| live_answer(&f, &live))
                                .or_else(|| here_answer(&f, &here))
                                .or_else(|| traces_answer(&f, &traces, &blobs))
                                .or_else(|| job_file_answer(&f, &assets, &job_refusals))
                                .or_else(|| shared_oauth_answer(&f, &shared_oauth))
                                .or_else(|| answer(&f, &vault, &questions, &notes, &oauth, &assets));
                            if let Some((delay, status, body)) = got {
                                tokio::time::sleep(delay).await;
                                let _ = out_tx.send(frames.wire(&json!({"t": "reply", "id": f["id"], "status": status, "body": body})));
                            }
                        });
                    }
                    let _ = events.send(Event::Frame { conn, frame });
                }
                Some(Ok(Message::Ping(_))) => { let _ = events.send(Event::Ping { conn }); }
                Some(Ok(_)) => {}
                _ => { let _ = events.send(Event::Gone { conn }); return; }
            },
            Some(line) = out.recv() => { if ws.send(Message::text(line)).await.is_err() { return; } }
            // (a test that drops its handle leaves the connection be)
            Some(c) = ctl.recv() => match c {
                Ctl::Send(v) => { let _ = ws.send(Message::text(frames.wire(&v))).await; }
                Ctl::Close => {
                    let _ = ws.send(Message::Close(Some(CloseFrame { code: CloseCode::Away, reason: "restarting".into() }))).await;
                    return;
                }
                Ctl::Silence => {
                    // hold the connection open and never touch it again
                    std::future::pending::<()>().await;
                }
            },
        }
    }
}

/// `PUT /v1/node/blobs/{sha256}`: the bytes kept under the sha256 its path names, with the token,
/// and the call in the history as `{"t": "http", "line", "bytes"}`.
async fn blob(
    tcp: tokio::net::TcpStream,
    want: &str,
    blobs: &Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    history: &Mutex<Vec<Value>>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let mut r = BufReader::new(tcp);
    let (mut first, mut len, mut auth) = (String::new(), 0usize, String::new());
    let _ = r.read_line(&mut first).await;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        let (k, v) = line.split_once(':').unwrap_or((&line, ""));
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.trim().parse().unwrap_or(0),
            "authorization" => auth = v.trim().to_string(),
            _ => {}
        }
    }
    let mut body = vec![0u8; len];
    let _ = r.read_exact(&mut body).await;
    history.lock().unwrap().push(json!({"t": "http", "line": first.trim_end(), "bytes": len}));
    let path = first.split_whitespace().nth(1).unwrap_or("");
    let mut out = json!({});
    // an upload's bytes through /v1 (MB-669): all of them in one PUT, kept by their sha256, which finishes it
    if let Some(id) = path.strip_prefix("/v1/workspaces/ws_1/uploads/").map(|r| r.split('?').next().unwrap_or("")) {
        use sha2::Digest;
        let sha: String = sha2::Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect();
        let n = body.len();
        let status = if auth != want { "403 Forbidden" } else { "200 OK" };
        if auth == want {
            blobs.lock().unwrap().insert(sha.clone(), body);
            out = json!({"upload": {"id": id, "sha256": sha, "size": n.to_string(), "done": true,
                                    "received": n.to_string(), "via": "VIA_CORE"}});
        }
        let text = out.to_string();
        let reply = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        );
        let _ = r.get_mut().write_all(reply.as_bytes()).await;
        return;
    }
    let sha = path.strip_prefix("/v1/node/blobs/").map(|s| s.split('?').next().unwrap_or("").to_string());
    let status = match sha {
        Some(_) if auth != want => "403 Forbidden",
        Some(sha) => {
            blobs.lock().unwrap().insert(sha, body);
            "200 OK"
        }
        None => "404 Not Found",
    };
    let text = out.to_string();
    let reply = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = r.get_mut().write_all(reply.as_bytes()).await;
}

/// One of core's JSON calls over HTTP (the CLI's, which has no stream): answered as the stream's are, and in the
/// history as `{"t": "http", "line", "bytes"}` and as the call it was (`{"t": "call", …}`).
async fn http_call(tcp: tokio::net::TcpStream, want: &str, opts: &Opts, history: &Mutex<Vec<Value>>) {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    let mut r = BufReader::new(tcp);
    let (mut first, mut len, mut auth) = (String::new(), 0usize, String::new());
    let _ = r.read_line(&mut first).await;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
        let (k, v) = line.split_once(':').unwrap_or((&line, ""));
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.trim().parse().unwrap_or(0),
            "authorization" => auth = v.trim().to_string(),
            _ => {}
        }
    }
    let mut body = vec![0u8; len];
    let _ = r.read_exact(&mut body).await;
    history.lock().unwrap().push(json!({"t": "http", "line": first.trim_end(), "bytes": len}));
    let mut words = first.split_whitespace();
    let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query: serde_json::Map<String, Value> = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), Value::String(v.to_string())))
        .collect();
    let call = json!({"t": "call", "method": method, "path": path, "query": query,
                      "body": serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null)});
    history.lock().unwrap().push(call.clone());
    let (status, out) = if auth != want {
        (403, json!({"error": {"code": "forbidden", "message": "not this core's token"}}))
    } else {
        traces_answer(&call, &opts.traces, &opts.blobs)
            .or_else(|| job_file_answer(&call, &opts.assets, &opts.job_refusals))
            .or_else(|| answer(&call, &opts.vault, &opts.questions, &opts.notes, &opts.oauth, &opts.assets))
            .map(|(_, s, b)| (s, b))
            .unwrap_or((404, json!({"detail": "Not Found"})))
    };
    let text = out.to_string();
    let reply = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
        text.len()
    );
    let _ = r.get_mut().write_all(reply.as_bytes()).await;
}

/// The first `n` bytes sent (fewer if the peer stops first).
async fn peeked(tcp: &tokio::net::TcpStream, n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    for _ in 0..200 {
        match tcp.peek(&mut buf).await {
            Ok(got) if got >= n => return buf,
            Ok(0) | Err(_) => break,
            Ok(_) => tokio::time::sleep(Duration::from_millis(5)).await,
        }
    }
    let got = tcp.peek(&mut buf).await.unwrap_or(0);
    buf.truncate(got);
    buf
}

/// `GET /media/{sha256}/{name}`: the bytes held under that sha256 (`Opts.blobs`), else 404, after
/// `delay`; the call in the history as `{"t": "http", "line"}`.
async fn media(
    tcp: tokio::net::TcpStream,
    blobs: &Mutex<std::collections::BTreeMap<String, Vec<u8>>>,
    history: &Mutex<Vec<Value>>,
    delay: Duration,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut r = BufReader::new(tcp);
    let mut first = String::new();
    let _ = r.read_line(&mut first).await;
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).await.unwrap_or(0) == 0 || line.trim().is_empty() {
            break;
        }
    }
    history.lock().unwrap().push(json!({"t": "http", "line": first.trim_end()}));
    tokio::time::sleep(delay).await;
    let path = first.split_whitespace().nth(1).unwrap_or("");
    let sha = path.strip_prefix("/media/").and_then(|rest| rest.split('/').next()).unwrap_or("");
    let body = blobs.lock().unwrap().get(sha).cloned();
    let (status, body) = match body {
        Some(b) => ("200 OK", b),
        None => ("404 Not Found", b"{}".to_vec()),
    };
    let head = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
    let w = r.get_mut();
    let _ = w.write_all(head.as_bytes()).await;
    let _ = w.write_all(&body).await;
}

/// What a tools/call echoes: create_post's first block, or another tool's text (the mock's echo).
fn echoed(params: &Value) -> Value {
    let a = &params["arguments"];
    if params["name"] == "create_post" { a["blocks"][0].clone() } else { a["text"].clone() }
}

/// A job's board file (MB-817): `GET /v1/node/requests/{job}/assets/{id}`, the test's file unless the test refuses it
/// for that job, in /v1's error shape as core's /v1/node routes answer.
fn job_file_answer(
    call: &Value,
    assets: &Mutex<serde_json::Map<String, Value>>,
    refusals: &Mutex<std::collections::BTreeMap<String, (u16, String)>>,
) -> Option<(Duration, u16, Value)> {
    let path = call["path"].as_str()?.strip_prefix("/v1/node/requests/")?;
    let (job, id) = path.split_once("/assets/")?;
    if call["method"] != "GET" {
        return None;
    }
    let refused = refusals.lock().unwrap();
    let error = |status: u16, message: &str| {
        let code = if status == 403 { "permission_denied" } else { "not_found" };
        Some((Duration::ZERO, status, json!({"error": {"code": code, "message": message}})))
    };
    if let Some((status, message)) = refused.get(&format!("{job}/{id}")).or_else(|| refused.get(&format!("{job}/*"))) {
        return error(*status, message);
    }
    match assets.lock().unwrap().get(id) {
        Some(asset) => Some((Duration::ZERO, 200, asset.clone())),
        None => error(404, "no such asset that the job's member can see"),
    }
}

/// What core would answer a call with: (delay, status, body), or None to never answer.
fn answer(
    call: &Value,
    vault: &Mutex<MockVault>,
    questions: &std::sync::atomic::AtomicUsize,
    notes: &Mutex<Value>,
    oauth: &Mutex<MockOAuth>,
    assets: &Mutex<serde_json::Map<String, Value>>,
) -> Option<(Duration, u16, Value)> {
    // core serves a node's routes at /v1/node/X and (until it goes) /api/X, with the same handlers
    let path = call["path"].as_str().unwrap_or("");
    let path = &path.strip_prefix("/v1/node/").map_or_else(|| path.to_string(), |rest| format!("/api/{rest}"));
    let method = call["method"].as_str().unwrap_or("");
    let body = &call["body"];
    // the calls a node hosts (VOICE-16, calls.rs): members' ids by handle (james mem_2, anyone else mem_9), and its
    // reports, captions and closes taken
    // the workspace's agents (ListAgents), which a node lists once welcomed for their ids (members.rs, TYPES-20): the
    // handles these tests run sessions for
    if method == "GET" && path.split('?').next() == Some("/v1/workspaces/ws_1/agents") {
        let agents: Vec<Value> = AGENTS
            .iter()
            .enumerate()
            .map(|(i, h)| json!({"id": format!("mem_{}", 100 + i), "handle": h, "kind": "KIND_AGENT"}))
            .collect();
        return Some((Duration::ZERO, 200, json!({"agents": agents})));
    }
    // (by its name, the route's twin: TYPES-20)
    let by_name = path.strip_prefix("/v1/workspaces/ws_1/members:get?member=");
    if let Some(handle) = path.strip_prefix("/v1/workspaces/ws_1/members/").or(by_name).filter(|_| method == "GET") {
        let id = if handle == "james" { "mem_2" } else { "mem_9" };
        return Some((Duration::ZERO, 200, json!({"member": {"id": id, "handle": handle}})));
    }
    if path.starts_with("/v1/workspaces/ws_1/calls/")
        && method == "POST"
        && [":report", ":caption", ":close"].iter().any(|v| path.ends_with(v))
    {
        return Some((Duration::ZERO, 200, json!({})));
    }
    // the board's GitHub App and a token for an owner's installation, as core gives them to a node (MB-707)
    if method == "GET" && path == "/api/github/app" {
        let bot = json!({"name": "pointman-app[bot]", "email": "9+pointman-app[bot]@users.noreply.github.com"});
        return Some((Duration::ZERO, 200, json!({"slug": "pointman-app", "bot": bot,
                                                 "installations": [{"owner": "pointman-ai", "id": 123}]})));
    }
    if method == "POST" && path == "/api/github/token" {
        return Some((Duration::ZERO, 200, json!({"owner": body["owner"], "token": "ghs_mock",
                                                 "expires_at": "2099-01-01T00:00:00.000Z"})));
    }
    if method == "GET" && path == "/api/devices" {
        let devices = vault.lock().unwrap().devices.clone();
        return Some((Duration::ZERO, 200, json!({"ws": "ws_1", "devices": devices})));
    }
    if let Some(fp) = path.strip_prefix("/api/devices/").filter(|r| !r.contains('/') && method == "GET") {
        return Some(match vault.lock().unwrap().vouched.get(fp) {
            Some(device) => (Duration::ZERO, 200, device.clone()),
            None => (Duration::ZERO, 404, json!({"error": {"code": "not_found", "message": "no such device"}})),
        });
    }
    // a spawn's token and its ready (spawning.py). Request ids from 900 stand for one cancelled while the
    // node set it up (its ready refused), from 950 for one cancelled before (its token refused too).
    if let Some(rest) = path.strip_prefix("/api/agent/spawns/").filter(|_| method == "POST") {
        let (rid, step) = rest.split_once('/').unwrap_or((rest, ""));
        let rid: i64 = rid.parse().unwrap_or(0);
        if rid >= 950 || (rid >= 900 && step == "ready") {
            return Some((Duration::ZERO, 400, json!({"detail": format!("request {rid} isn't a spawn in progress")})));
        }
        return Some(match step {
            "token" => (Duration::ZERO, 200, json!({"token": format!("spawn-token-{rid}")})),
            "ready" => (Duration::ZERO, 200, json!({"message_id": 7000 + rid})),
            _ => (Duration::ZERO, 404, json!({"detail": "Not Found"})),
        });
    }
    // an agent registered for a person's tap (agents.register, #board-eng [7940]): its settings back; core
    // refuses @taken (not one the job names)
    if let Some(h) = path.strip_prefix("/api/agents/").and_then(|r| r.strip_suffix("/registration")) {
        if method == "PUT" && h == "taken" {
            let refused = json!({"error": {"code": "forbidden", "message": "job 61 doesn't register @taken"}});
            return Some((Duration::ZERO, 403, refused));
        }
        if method == "PUT" {
            return Some((
                Duration::ZERO,
                200,
                json!({"handle": h, "machine": body["machine"], "folder": body["folder"]}),
            ));
        }
    }
    if method == "GET" && path == "/api/vault" {
        let prefix = call["query"]["prefix"].as_str().unwrap_or_default();
        let names: Vec<String> =
            vault.lock().unwrap().names.iter().filter(|n| n.starts_with(prefix)).cloned().collect();
        return Some((Duration::ZERO, 200, json!({"items": names})));
    }
    if path.starts_with("/api/agent/oauth/") {
        let (status, out) =
            oauth_answer(method, path, &call["query"], body, &mut oauth.lock().unwrap(), &vault.lock().unwrap());
        return Some((Duration::ZERO, status, out));
    }
    if path.starts_with("/api/agent/") {
        let (status, out) = vault_answer(method, path, &call["query"], body, &mut vault.lock().unwrap());
        return Some((Duration::ZERO, status, out));
    }
    if path == "/mcp" && method == "POST" {
        let rpc = body["method"].as_str().unwrap_or("");
        if body.get("id").is_none() {
            return Some((Duration::ZERO, 202, Value::Null)); // a notification
        }
        let id = body["id"].clone();
        let headers = call["headers"].clone();
        let result = match rpc {
            "initialize" => {
                json!({"protocolVersion": body["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                                   "capabilities": {"tools": {"listChanged": true}},
                                   "serverInfo": {"name": "mock-core", "version": "0"},
                                   "instructions": "Mock instructions."})
            }
            "tools/list" => json!({"tools": [{"name": "echo", "description": "Echo a test message",
                "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}, "required": ["text"]}},
                {"name": "demo_taken", "description": "A core tool a demo_ name could clash with",
                "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}], "headers": headers}),
            "tools/call" if body["params"]["name"] == "store_secret" => {
                let a = &body["params"]["arguments"];
                let keys: Vec<String> =
                    a["keys"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                let (name, path) = (a["name"].as_str().unwrap_or_default(), a["path"].as_str().unwrap_or_default());
                match pointman_vault::read(Path::new(path), &keys, Path::new("/none")) {
                    Ok((payload, _)) => {
                        vault.lock().unwrap().stored.push(json!({"name": name, "access": a["access"],
                            "payload": String::from_utf8_lossy(&payload), "headers": headers}));
                        json!({"content": [{"type": "text", "text": format!("Stored {name} v1 in the vault, for @agent.")}],
                               "isError": false})
                    }
                    Err(e) => {
                        json!({"content": [{"type": "text", "text": format!("Your machine couldn't read it: {e}")}],
                               "isError": true})
                    }
                }
            }
            // create_job (EXT-108): the job's number from the call's `params.extension.job` (a test's own), else 700; one
            // told to `refuse` is refused as core refuses a machine not running the extension
            "tools/call" if body["params"]["name"] == "create_job" => {
                let a = &body["params"]["arguments"];
                let ext = &a["params"]["extension"];
                if ext["refuse"] == true {
                    json!({"content": [{"type": "text", "text": format!("job.machine: {} isn't running Demo right now. Machines that are: none", a["machine"].as_str().unwrap_or(""))}],
                           "isError": true})
                } else {
                    let n = ext["job"].as_i64().unwrap_or(700);
                    json!({"content": [{"type": "text", "text": format!("id: job_{n}\nkind: {}\nstate: queued", a["kind"].as_str().unwrap_or(""))}],
                           "isError": false})
                }
            }
            "tools/call" => {
                json!({"content": [{"type": "text", "text": echoed(&body["params"])}], "isError": false})
            }
            "sleep" => {
                let ms = body["params"]["ms"].as_u64().unwrap_or(0);
                return Some((
                    Duration::from_millis(ms),
                    200,
                    json!({"jsonrpc": "2.0", "id": id, "result": {"slept": ms, "headers": headers}}),
                ));
            }
            "hang" => return None,
            "refuse" => return Some((Duration::ZERO, 401, json!({"detail": "Not authenticated"}))),
            other => json!({"method": other, "headers": headers}),
        };
        return Some((Duration::ZERO, 200, json!({"jsonrpc": "2.0", "id": id, "result": result})));
    }
    if method == "PATCH" && path.starts_with("/api/runs/") {
        let id: i64 = path.rsplit('/').next().unwrap().parse().unwrap_or(0);
        return Some((Duration::ZERO, 200, json!({"id": id, "status": body["status"]})));
    }
    // agents' questions (MB-259): an id for each, and their ends taken
    if method == "POST" && path == "/api/questions" {
        let n = questions.fetch_add(1, Ordering::SeqCst) + 1;
        return Some((Duration::ZERO, 200, json!({"id": format!("q_{n}")})));
    }
    if method == "PATCH" && path.starts_with("/api/questions/") {
        return Some((Duration::ZERO, 200, json!({"state": body["state"]})));
    }
    // a board file (MB-356): the test's, by id
    if method == "GET" && path.starts_with("/api/assets/") {
        let id = path.trim_start_matches("/api/assets/");
        return Some(match assets.lock().unwrap().get(id) {
            Some(asset) => (Duration::ZERO, 200, asset.clone()),
            None => (Duration::ZERO, 404, json!({"detail": "no such asset"})),
        });
    }
    // publishing (files.rs): small files came in one PUT (blob), so core has every one it's asked about,
    // and takes the publish
    if method == "POST" && path == "/api/uploads" {
        return Some((Duration::ZERO, 200, json!({"exists": true})));
    }
    if method == "POST" && path == "/api/publish" {
        let mut out =
            json!({"asset_id": 41, "version_id": 42, "number": 1, "deduped": false, "path": body["asset"]["path"]});
        if body["post"].is_object() {
            out["message_id"] = json!(4301); // posted where its `post` said
        }
        return Some((Duration::ZERO, 200, out));
    }
    // a post in a channel, as the machine posts through core's node route: a reply in the thread it names, if any
    if let Some(channel) = path
        .strip_prefix("/api/channels/")
        .and_then(|r| r.strip_suffix("/messages"))
        .and_then(|n| n.parse::<i64>().ok())
        .filter(|_| method == "POST")
    {
        let out = json!({"id": 4401, "channel_id": channel, "in_thread": body["in_thread"], "body": body["body"]});
        return Some((Duration::ZERO, 200, out));
    }
    // whose token it is (MeService.GetMe): the node's workspace, where its extensions' posts go (EXT-83)
    if method == "GET" && path == "/v1/me" {
        return Some((Duration::ZERO, 200, json!({"me": {"workspaces": [{"id": "ws_1"}]}})));
    }
    // GetJob (EXT-238), for a job on another machine no frame told the node of: job_780 to job_789 are done, with what
    // they gave; any other is still running
    if let Some(n) = path.strip_prefix("/v1/workspaces/ws_1/jobs/job_").and_then(|n| n.parse::<i64>().ok()) {
        let job = if (780..790).contains(&n) {
            json!({"id": format!("job_{n}"), "kind": "demo.echo", "state": "STATE_DONE", "message": "done",
                   "result": {"extension": {"text": "asked", "n": n}}})
        } else {
            json!({"id": format!("job_{n}"), "kind": "demo.echo", "state": "STATE_RUNNING"})
        };
        return Some((Duration::ZERO, 200, json!({ "job": job })));
    }
    // an extension's post from its own robot (CreatePost with as_extension, EXT-83): in the channel it names, or the
    // thread, but ch_404, which there isn't
    if method == "POST" && path == "/v1/workspaces/ws_1/posts" {
        if body["channel"]["id"] == "ch_404" {
            return Some((Duration::ZERO, 404, json!({"error": {"code": "not_found", "message": "no such channel"}})));
        }
        let channel = if body["channel"].is_object() { body["channel"].clone() } else { json!({"id": "ch_5"}) };
        let mut post = json!({"id": "post_4401", "channel": channel});
        if body["inThread"].is_object() {
            post["inThread"] = body["inThread"].clone();
        }
        return Some((Duration::ZERO, 201, json!({"post": post})));
    }
    // an edit of an extension's post by its own robot (UpdatePost with as_extension, EXT-231): any post but post_4402,
    // someone else's
    if let Some(id) = path.strip_prefix("/v1/workspaces/ws_1/posts/").filter(|_| method == "PATCH") {
        if id == "post_4402" {
            let refused = json!({"error": {"code": "forbidden", "message": "you can only change your own posts"}});
            return Some((Duration::ZERO, 403, refused));
        }
        return Some((Duration::ZERO, 200, json!({"post": {"id": id, "channel": {"id": "ch_5"}}})));
    }
    // a post (GetPost): in ch_5, any id but post_404, which there isn't
    if let Some(id) = path.strip_prefix("/v1/workspaces/ws_1/posts/").filter(|_| method == "GET") {
        if id == "post_404" {
            return Some((Duration::ZERO, 404, json!({"error": {"code": "not_found", "message": "no such post"}})));
        }
        return Some((Duration::ZERO, 200, json!({"post": {"id": id, "channel": {"id": "ch_5"}}})));
    }
    // a message, as core's GET /v1/node/messages/{id} answers (with a ✅ on it): any id but 404, which there isn't
    if let Some(id) =
        path.strip_prefix("/api/messages/").and_then(|n| n.parse::<i64>().ok()).filter(|_| method == "GET")
    {
        if id == 404 {
            return Some((Duration::ZERO, 404, json!({"detail": "no such message"})));
        }
        let reactions = json!([{"emoji": "✅", "count": 1, "handles": ["james"], "mine": false}]);
        return Some((
            Duration::ZERO,
            200,
            json!({"id": id, "channel_id": 5, "in_thread": null, "body": "a marker", "deleted": false,
                   "author": {"handle": "editor", "name": "Editor"}, "mentions": ["james"], "reactions": reactions}),
        ));
    }
    // review notes: the test's, and marking one synced
    if method == "GET" && path == "/api/notes" {
        return Some((Duration::ZERO, 200, notes.lock().unwrap().clone()));
    }
    if method == "POST" && path.starts_with("/api/notes/") && path.ends_with("/synced") {
        return Some((Duration::ZERO, 200, json!({"ok": true})));
    }
    // node health (MB-350): taken, with core's commit and a build of the node for every platform that
    // isn't the one running, so the node says it needs an update
    if method == "POST" && path == "/api/health" {
        let build = json!({"sha256": "0".repeat(64), "version": "b".repeat(40)});
        let binaries: serde_json::Map<String, Value> =
            ["aarch64-macos", "x86_64-macos", "aarch64-linux", "x86_64-linux"]
                .iter()
                .map(|p| (p.to_string(), build.clone()))
                .collect();
        return Some((Duration::ZERO, 200, json!({"ok": true, "commit": "c".repeat(40), "binaries": binaries})));
    }
    // what each extension's presence looks like on each platform (the heartbeat's `detected`): each package's
    // `detect`, as ListPackages gives them
    if method == "GET" && path == "/v1/packages" {
        let package = |id: &str, detect: Value| json!({"id": id, "name": id, "detect": detect});
        return Some((
            Duration::ZERO,
            200,
            json!({"packages": [
                package("blender", json!({"macos": ["/"], "linux": ["/"]})),
                package("resolve", json!({"macos": ["/nonexistent/Resolve.app"]})),
                package("unlisted", json!({"macos": ["/"], "linux": ["/"]})),
            ]}),
        ));
    }
    if method == "PATCH" && path.starts_with("/api/requests/") {
        let id: i64 = path.rsplit('/').next().unwrap().parse().unwrap_or(0);
        return Some((Duration::ZERO, 200, json!({"id": id, "status": body["status"]})));
    }
    // Needs you records (needs.rs): the node's whole set, taken
    if method == "PUT" && path == "/v1/node/needs" {
        return Some((Duration::ZERO, 200, json!({"refused": [], "stale": false})));
    }
    Some((Duration::ZERO, 404, json!({"detail": "Not Found"})))
}

/// A person's app settings as core keeps them (MB-366, docs/dev/config.md): the config of the machine's
/// person, versioned, values as they come and without defaults (thread 649 [7053]); a PUT changes only the
/// keys it gives, null takes one out. Each value is on a layer (thread 7945, core's person_config): app.toml's
/// in `values`, a group's or a device's in `layers` (`[{on, values}]`, an empty one left out), with `groups`
/// and `devices` beside them; `?layers=1` gives them all, `?on=` a device's or a group's view.
/// A command that acts as you (thread 10562 [11221]): `POST /v1/node/approvals` makes apr_1, pending; its device
/// approves it by the first look; each call on it answers 200 with the path it was for; `done` ends it.
pub fn approvals_answer(call: &Value) -> Option<(Duration, u16, Value)> {
    let path = call["path"].as_str()?.strip_prefix("/v1/node/approvals")?;
    Some(match (call["method"].as_str()?, path) {
        ("POST", "") => (Duration::ZERO, 201, json!({"id": "apr_1", "state": "pending", "expires_at": "x"})),
        ("GET", "/apr_1") => {
            (Duration::ZERO, 200, json!({"id": "apr_1", "state": "approved", "ends_at": "2026-10-15T12:02:00Z"}))
        }
        ("POST", "/apr_1/calls") => {
            (Duration::ZERO, 200, json!({"status": 200, "body": {"made": call["body"]["path"]}}))
        }
        ("POST", "/apr_1/done") => (Duration::ZERO, 204, Value::Null),
        _ => (Duration::ZERO, 404, json!({"error": {"code": "not_found", "message": "no such approval"}})),
    })
}

/// `GET /v1/node/agent/mcp-servers?machine=`: the servers a test set, on the machine `studio` only.
pub fn mcp_servers_answer(call: &Value, servers: &Mutex<Value>) -> Option<(Duration, u16, Value)> {
    if call["method"] != "GET" || call["path"] != "/v1/node/agent/mcp-servers" {
        return None;
    }
    let servers = servers.lock().unwrap().clone();
    Some(match (servers.is_null(), call["query"]["machine"].as_str()) {
        (true, _) => (Duration::ZERO, 404, json!({"detail": "Not Found"})),
        (false, Some("studio")) => (Duration::ZERO, 200, json!({"servers": servers})),
        (false, m) => (Duration::ZERO, 403, json!({"detail": format!("this token isn't {m:?}'s")})),
    })
}

/// Core's shared OAuth client's node routes (MB-841): the client, and the token broker. A code `c-ok` or a refresh
/// token `rt-ok` gets Google's answer (with a new refresh token and an id token only for the code); `rt-theirs` is
/// one issued to another workspace (403 `not_yours`); any other is Google's `invalid_grant` (400).
pub fn shared_oauth_answer(call: &Value, shared: &Mutex<Value>) -> Option<(Duration, u16, Value)> {
    let path = call["path"].as_str()?.split('?').next()?;
    let (provider, what) = path.strip_prefix("/v1/node/oauth/")?.split_once('/')?;
    let refused = |status: u16, code: &str, message: &str| {
        Some((Duration::ZERO, status, json!({"error": {"code": code, "message": message}})))
    };
    let client = shared.lock().unwrap().clone();
    if provider != "google" || client.is_null() {
        return refused(404, "no_shared_client", &format!("this core has no shared {provider} client"));
    }
    if client["down"] == true {
        return refused(502, "upstream", "api.pointman.ai didn't answer");
    }
    let body = &call["body"];
    let ok = |body: Value| Some((Duration::ZERO, 200, body));
    match (call["method"].as_str()?, what) {
        ("GET", "client") => ok(json!({"provider": provider, "client_id": client["client_id"],
                                       "redirect_uri": client["redirect_uri"]})),
        ("POST", "token") => {
            let given = (body["grant"].as_str(), body["code"].as_str(), body["refresh_token"].as_str());
            let scope = "https://www.googleapis.com/auth/calendar";
            let pkce = body["verifier"].is_string() && body["redirect_uri"].is_string();
            match given {
                (Some("code"), Some("c-ok"), _) if pkce => ok(json!({"access_token": "at-1", "expires_in": 3599,
                    "token_type": "Bearer", "scope": scope, "refresh_token": "rt-1", "id_token": "idt-1"})),
                (Some("refresh"), _, Some("rt-ok")) => {
                    ok(json!({"access_token": "at-2", "expires_in": 3599, "token_type": "Bearer", "scope": scope}))
                }
                (Some("refresh"), _, Some("rt-theirs")) => {
                    refused(403, "not_yours", "that refresh token was issued to another workspace")
                }
                _ => refused(400, "invalid_grant", "Bad Request"),
            }
        }
        _ => None,
    }
}

/// An agent's live session in a call (VOICE-6): the next of the answers the test set.
pub fn live_answer(
    call: &Value,
    live: &Mutex<std::collections::VecDeque<(u16, Value)>>,
) -> Option<(Duration, u16, Value)> {
    let path = call["path"].as_str()?.split('?').next()?;
    let handle = path.strip_prefix("/v1/node/agents/")?.strip_suffix("/live")?;
    if call["method"] != "POST" || handle.contains('/') {
        return None;
    }
    let (status, body) = live
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or_else(|| (404, json!({"error": {"code": "not_found", "message": "no such route"}})));
    Some((Duration::ZERO, status, body))
}

/// Where an agent runs (VOICE-23): this machine, for one of `here`.
pub fn here_answer(call: &Value, here: &Mutex<Vec<String>>) -> Option<(Duration, u16, Value)> {
    let path = call["path"].as_str()?.split('?').next()?;
    let handle = path.strip_prefix("/v1/node/agents/")?;
    if call["method"] != "GET" || handle.contains('/') || !here.lock().unwrap().iter().any(|h| h == handle) {
        return None;
    }
    // core's body (server/v1/agents.py); the node goes by the status alone
    let body = json!({"handle": handle, "profile": null, "notes": null, "voice": null, "voice_speed": null});
    Some((Duration::ZERO, 200, body))
}

pub fn config_answer(call: &Value, config: &Mutex<Value>) -> Option<(Duration, u16, Value)> {
    let (method, full) = (call["method"].as_str()?, call["path"].as_str()?);
    let (path, asked) = full.split_once('?').unwrap_or((full, ""));
    if !matches!((method, path), ("GET", "/v1/node/config") | ("PUT", "/v1/node/config")) {
        return None;
    }
    let mut query = call["query"].as_object().cloned().unwrap_or_default();
    for pair in asked.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        query.insert(k.to_string(), json!(v));
    }
    let mut c = config.lock().unwrap();
    if c.is_null() {
        return Some((
            Duration::ZERO,
            404,
            json!({"error": {"code": "not_found", "message": "no person for this machine"}}),
        ));
    }
    let refused = |m: String| Some((Duration::ZERO, 400, json!({"error": {"code": "invalid_request", "message": m}})));
    if method == "GET" {
        let on = query.get("on").and_then(Value::as_str);
        if let Some(on) = on.filter(|on| !config_known(&c, on)) {
            return refused(format!("on: there's no group or device called {on:?}"));
        }
        return Some((Duration::ZERO, 200, config_view(&c, on, query.contains_key("layers"))));
    }
    let body = &call["body"];
    if body["version"] != c["version"] {
        let current = config_view(&c, None, false);
        return Some((
            Duration::ZERO,
            409,
            json!({"error": {"code": "conflict", "message": "stale", "current": current}}),
        ));
    }
    let on = body["on"].as_str();
    let values = body["values"].as_object().cloned().unwrap_or_default();
    if let Some(groups) = values.get("groups") {
        if on.is_some() {
            return refused("groups are listed in app.toml only: leave out `on`".into());
        }
        c["groups"] = if groups.is_null() { json!([]) } else { groups.clone() };
    }
    if let Some(on) = on.filter(|on| !config_known(&c, on)) {
        return refused(format!("on: there's no group or device called {on:?}"));
    }
    for (k, v) in values.iter().filter(|(k, _)| *k != "groups") {
        if !k.starts_with("app.") {
            return refused(format!("no key {k}"));
        }
        let own = match on {
            None => c["values"].as_object_mut().unwrap(),
            Some(on) => {
                if !c["layers"].is_array() {
                    c["layers"] = json!([]);
                }
                let layers = c["layers"].as_array_mut().unwrap();
                if !layers.iter().any(|l| l["on"] == on) {
                    layers.push(json!({"on": on, "values": {}}));
                }
                layers.iter_mut().find(|l| l["on"] == on).unwrap()["values"].as_object_mut().unwrap()
            }
        };
        if v.is_null() {
            own.remove(k);
        } else {
            own.insert(k.clone(), v.clone());
        }
    }
    if let Some(layers) = c["layers"].as_array_mut() {
        layers.retain(|l| l["values"].as_object().is_some_and(|v| !v.is_empty()));
    }
    let mut set: Vec<String> = c["values"].as_object().unwrap().keys().cloned().collect();
    set.sort();
    c["set"] = json!(set);
    let n = c["version"].as_i64().unwrap_or(0) + 1;
    c["version"] = json!(n);
    Some((Duration::ZERO, 200, config_view(&c, None, false)))
}

/// Whether `on` is a layer of the mock's person: a built-in group, one of theirs, or a device.
fn config_known(c: &Value, on: &str) -> bool {
    let named = |list: &str, field: &str| c[list].as_array().into_iter().flatten().any(|x| x[field] == on);
    ["mobile", "desktop"].contains(&on) || named("groups", "name") || named("devices", "name")
}

/// What core answers for a view: app.toml's (`on` none), a device's (app.toml, its kind's group, the groups
/// that hold it in order, its own) or a group's (app.toml, then it), each key with its file; `layers`, all of
/// them too.
fn config_view(c: &Value, on: Option<&str>, layers: bool) -> Value {
    let groups = c["groups"].as_array().cloned().unwrap_or_default();
    let devices = c["devices"].as_array().cloned().unwrap_or_default();
    let mut chain: Vec<Option<String>> = vec![None];
    if let Some(on) = on {
        if let Some(d) = devices.iter().find(|d| d["name"] == on) {
            chain.push(d["kind"].as_str().map(String::from));
            chain.extend(
                groups
                    .iter()
                    .filter(|g| g["devices"].as_array().is_some_and(|ds| ds.iter().any(|x| x == on)))
                    .map(|g| g["name"].as_str().map(String::from)),
            );
        }
        chain.push(Some(on.to_string()));
    }
    let own = |layer: &Option<String>| -> Value {
        match layer {
            None => c["values"].clone(),
            Some(on) => c["layers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|l| l["on"] == on.as_str())
                .map(|l| l["values"].clone())
                .unwrap_or(json!({})),
        }
    };
    let (mut values, mut from) = (serde_json::Map::new(), serde_json::Map::new());
    for layer in &chain {
        let file = layer.as_ref().map_or("app.toml".to_string(), |on| format!("app.{on}.toml"));
        for (k, v) in own(layer).as_object().cloned().unwrap_or_default() {
            values.insert(k.clone(), v);
            from.insert(k, json!(file));
        }
    }
    let mut set: Vec<&String> = values.keys().collect();
    set.sort();
    let mut out = json!({"version": c["version"], "device": null, "values": values, "from": from, "groups": groups,
                         "set": set, "updated_at": null, "updated_by": null});
    if layers {
        let mut all = vec![json!({"on": null, "values": c["values"]})];
        all.extend(c["layers"].as_array().cloned().unwrap_or_default());
        out["layers"] = json!(all);
        out["devices"] = json!(devices);
    }
    out
}

/// An extension's own files as core keeps them (EXT-62, core's extfiles.py): `PUT /v1/node/extfiles/{ext}/{path}`
/// adds a version (the same text as the newest adds none), `GET /v1/node/extfiles/{ext}?prefix=` lists the newest of
/// each under the prefix, and `GET /v1/node/extfiles/{ext}/{path}?version=` gives one, 404 when there's none. Only
/// `demo` is installed: any other extension is a 403, as core's is.
fn extfiles_answer(
    call: &Value,
    files: &Mutex<std::collections::BTreeMap<String, Vec<Value>>>,
) -> Option<(Duration, u16, Value)> {
    let (method, rest) = (call["method"].as_str()?, call["path"].as_str()?.strip_prefix("/v1/node/extfiles/")?);
    let (ext, path) = rest.split_once('/').unwrap_or((rest, ""));
    let machine = call["query"]["machine"].as_str().unwrap_or_default();
    let error = |status: u16, code: &str, message: String| {
        Some((Duration::ZERO, status, json!({"error": {"code": code, "message": message}})))
    };
    if ext != "demo" {
        return error(403, "forbidden", format!("{ext} isn't installed on {machine} (as its node last reported)"));
    }
    let mut files = files.lock().unwrap();
    let key = format!("{ext}/{path}");
    // a version as core gives it: with its text for a get, without in a list
    let out = |path: &str, n: usize, v: &Value, text: bool| {
        let mut o = json!({"path": path, "version": n, "updated_at": v["updated_at"], "by": v["by"]});
        if text {
            o["text"] = v["text"].clone();
        }
        o
    };
    match (method, path) {
        ("GET", "") => {
            let prefix = call["query"]["prefix"].as_str().unwrap_or_default();
            let listed: Vec<Value> = files
                .iter()
                .filter_map(|(k, vs)| k.strip_prefix("demo/").filter(|p| p.starts_with(prefix)).map(|p| (p, vs)))
                .map(|(p, vs)| out(p, vs.len(), vs.last().unwrap(), false))
                .collect();
            Some((Duration::ZERO, 200, json!({"files": listed})))
        }
        ("PUT", _) => {
            let versions = files.entry(key).or_default();
            if versions.last().is_none_or(|v| v["text"] != call["body"]["text"]) {
                let at = format!("2026-10-22T08:00:{:02}.000Z", versions.len());
                versions.push(json!({"text": call["body"]["text"], "by": machine, "updated_at": at}));
            }
            Some((Duration::ZERO, 200, json!({"path": path, "version": versions.len()})))
        }
        ("GET", _) => {
            let versions = files.get(&key).cloned().unwrap_or_default();
            let n = call["query"]["version"].as_str().and_then(|v| v.parse().ok()).unwrap_or(versions.len());
            match versions.get(n.wrapping_sub(1)) {
                Some(v) => Some((Duration::ZERO, 200, out(path, n, v, true))),
                None => error(404, "not_found", format!("no file {path}")),
            }
        }
        _ => None,
    }
}

/// A person's own themes as core keeps them (MB-382, docs/dev/themes.md § Sync): one version for all of
/// them; a PUT or DELETE at another is a 409, and a PUT whose file says `not a theme` is a 400.
fn themes_answer(call: &Value, themes: &Mutex<Value>, delay: Duration) -> Option<(Duration, u16, Value)> {
    let (method, path) = (call["method"].as_str()?, call["path"].as_str()?);
    let id = match (method, path.strip_prefix("/v1/node/themes")?) {
        ("GET", "") => None,
        ("PUT" | "DELETE", rest) => Some(rest.strip_prefix('/')?.to_string()),
        _ => return None,
    };
    let mut c = themes.lock().unwrap();
    if c.is_null() {
        return Some((
            Duration::ZERO,
            404,
            json!({"error": {"code": "not_found", "message": "no person for this machine"}}),
        ));
    }
    let Some(id) = id else { return Some((Duration::ZERO, 200, c.clone())) };
    let body = &call["body"];
    if body["version"] != c["version"] {
        let current = c.clone();
        return Some((
            Duration::ZERO,
            409,
            json!({"error": {"code": "conflict", "message": "stale", "current": current}}),
        ));
    }
    let mut list: Vec<Value> = c["themes"].as_array().cloned().unwrap_or_default();
    let had = list.iter().any(|t| t["id"] == json!(id));
    if method == "DELETE" {
        if !had {
            return Some((Duration::ZERO, 404, json!({"error": {"code": "not_found", "message": "no such theme"}})));
        }
        list.retain(|t| t["id"] != json!(id));
    } else {
        let text = body["toml"].as_str().unwrap_or_default();
        if text.contains("not a theme") {
            let message = format!("{id}.toml: line 1: not a theme");
            return Some((Duration::ZERO, 400, json!({"error": {"code": "invalid_request", "message": message}})));
        }
        list.retain(|t| t["id"] != json!(id));
        list.push(json!({"id": id, "toml": text, "updated_at": "2026-10-09T00:00:00Z"}));
        list.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    }
    let n = c["version"].as_i64().unwrap_or(0) + 1;
    c["version"] = json!(n);
    c["themes"] = json!(list);
    Some((delay, 200, c.clone()))
}

/// Core's OAuth endpoints for a node's MCP servers (app.py's /api/agent/oauth/…). A new version of a
/// person's tokens is sealed to the machine's key from the vault, and its seal kept there (PUT
/// /api/agent/secrets/{id}, vault_answer).
fn oauth_answer(
    method: &str,
    path: &str,
    query: &Value,
    body: &Value,
    o: &mut MockOAuth,
    v: &MockVault,
) -> (u16, Value) {
    let q = |k: &str| query[k].as_str().unwrap_or_default().to_string();
    let b = |k: &str| body[k].as_str().unwrap_or_default().to_string();
    match (method, path) {
        ("POST", "/api/agent/oauth/person") => match o.tokens.get(&b("token")) {
            Some((member, person)) => (200, json!({"member": member, "person": person})),
            None => (404, json!({"detail": "unknown token"})),
        },
        ("POST", "/api/agent/oauth/states") => {
            o.states.push(body.clone());
            (200, json!({"ok": true}))
        }
        ("POST", "/api/agent/oauth/code") => match o.codes.remove(&b("state")) {
            Some((code, iss)) => (200, json!({"code": code, "iss": iss})),
            None => (404, json!({"detail": "no code for that sign-in: taken already, or too late"})),
        },
        ("GET", "/api/agent/oauth/tokens") => {
            let key = (q("extension"), q("person"));
            let sids = o.versions.get(&key).cloned().unwrap_or_default();
            let newest =
                sids.iter().rev().find_map(|sid| v.seals.get(&(*sid, q("machine"))).map(|s| (*sid, s.clone())));
            match newest {
                Some((sid, sealed)) => {
                    let mut out = json!({"secret_id": sid, "sealed": sealed});
                    if let Some(r) = &o.refreshers {
                        out["refresh"] = json!(r.get(&key) == Some(&q("machine")));
                    }
                    (200, out)
                }
                None => (404, json!({"detail": format!("@{} isn't signed in to {}", q("person"), q("extension"))})),
            }
        }
        ("GET", "/api/agent/oauth/refreshes") => match &o.refreshers {
            Some(r) => {
                let held = r.iter().filter(|(_, m)| **m == q("machine"));
                (200, json!(held.map(|((e, p), _)| json!({"extension": e, "person": p})).collect::<Vec<_>>()))
            }
            None => (404, json!({"detail": "Not Found"})),
        },
        ("POST", "/api/agent/oauth/tokens") => {
            let (key, machine) = ((b("extension"), b("person")), b("machine"));
            if let Some(r) = o.refreshers.as_mut() {
                match r.get(&key) {
                    Some(m) if *m != machine && b("state").is_empty() => {
                        let message = format!("{m} refreshes @{}'s {} sign-in", key.1, key.0);
                        return (409, json!({"error": {"code": "not_refresher", "message": message}}));
                    }
                    _ => {
                        r.insert(key.clone(), machine.clone());
                    }
                }
            }
            let sid = o.versions.values().flatten().max().map_or(41, |m| m + 1);
            o.versions.entry(key).or_default().push(sid);
            let keys: serde_json::Map<String, Value> =
                v.keys.get(&machine).map(|k| (machine.clone(), k.clone())).into_iter().collect();
            (200, json!({"secret_id": sid, "keys": keys}))
        }
        _ => (404, json!({"detail": "Not Found"})),
    }
}

/// Core's vault endpoints, as far as the node's vault jobs use them.
fn vault_answer(method: &str, path: &str, query: &Value, body: &Value, v: &mut MockVault) -> (u16, Value) {
    let sid = |p: &str| p.split('/').nth(4).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    let store = |v: &mut MockVault, sid: i64, seals: &Value| -> Vec<String> {
        let mut names = Vec::new();
        for (m, sealed) in seals.as_object().into_iter().flatten() {
            v.seals.insert((sid, m.clone()), sealed.as_str().unwrap_or_default().to_string());
            names.push(m.clone());
        }
        names
    };
    match (method, path) {
        ("PUT", "/api/agent/machine-key") => {
            let m = body["machine"].as_str().unwrap_or_default().to_string();
            v.keys.insert(m, json!({"key": body["public_key"], "opens": body["opens"]}));
            (200, json!({"status": "approved"}))
        }
        ("GET", "/api/agent/machine-keys") => {
            let asked = query["machines"].as_str().unwrap_or_default();
            let found: serde_json::Map<String, Value> =
                asked.split(',').filter_map(|m| v.keys.get(m).map(|k| (m.to_string(), k.clone()))).collect();
            (200, Value::Object(found))
        }
        ("PUT", p) if p.ends_with("/seals") => {
            let names = store(v, sid(p), &body["seals"]);
            (200, json!({"machines": names}))
        }
        ("PUT", p) if p.starts_with("/api/agent/secrets/") => {
            store(v, sid(p), &body["seals"]);
            (200, json!({"message_id": 99}))
        }
        ("GET", p) if p.ends_with("/seal") => {
            let machine = query["machine"].as_str().unwrap_or_default().to_string();
            match v.seals.get(&(sid(p), machine)) {
                Some(s) => (200, json!({"sealed": s})),
                None => (404, json!({"detail": "not sealed for that machine"})),
            }
        }
        _ => (404, json!({"detail": "Not Found"})),
    }
}

/// A scratch directory for one test, removed when dropped. Short, so a socket path fits (104 bytes).
pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new(tag: &str) -> Scratch {
        let p = std::env::temp_dir().join(format!("mbn-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Scratch(p)
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::env::var_os("MBN_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// `pointman-node run` against `server`, with a token file and socket in `dir`; its log in `dir/node.log`.
pub struct Node {
    pub child: Child,
    pub socket: PathBuf,
    pub log: PathBuf,
}

impl Node {
    pub fn start(dir: &Scratch, server: &str, token: &str, extra: &[&str]) -> Node {
        Self::start_with_env(dir, server, token, extra, &[])
    }

    pub fn start_with_env(dir: &Scratch, server: &str, token: &str, extra: &[&str], env: &[(&str, &Path)]) -> Node {
        Self::start_from(Path::new(env!("CARGO_BIN_EXE_pointman")), dir, server, token, extra, env)
    }

    /// As `start_with_env`, run from `exe` (a copy of the binary, say, as an update replaces it).
    pub fn start_from(
        exe: &Path,
        dir: &Scratch,
        server: &str,
        token: &str,
        extra: &[&str],
        env: &[(&str, &Path)],
    ) -> Node {
        let token_file = dir.path("token");
        std::fs::write(&token_file, format!("{token}\n")).unwrap();
        let socket = dir.path("node.sock");
        let log = dir.path("node.log");
        // its extensions in the scratch folder, never this machine's: every one installed is in every wake's
        // behaviours and rules (James, thread 649 [12181])
        let own = dir.path("xdg/pointman/agent.toml");
        if !extra.contains(&"--config") && !own.exists() && !env.iter().any(|(k, _)| *k == "POINTMAN_AGENT_CONFIG") {
            std::fs::create_dir_all(own.parent().unwrap()).unwrap();
            std::fs::write(&own, format!("extensions_dir = {:?}\n", dir.path("extensions").to_string_lossy())).unwrap();
        }
        let child = Command::new(exe)
            .args(["run", "--server", server, "--name", "testnode", "--socket"])
            .arg(&socket)
            // terminals' direct listener on loopback, on a port of its own: never 7744 on every interface
            .args(if extra.contains(&"--direct-listen") { &[][..] } else { &["--direct-listen", "127.0.0.1:0"][..] })
            // no iroh unless a test asks: never n0's relays from a test
            .args(if extra.contains(&"--iroh") { &[][..] } else { &["--iroh", "off"][..] })
            .arg("--token-file")
            .arg(&token_file)
            .args(extra)
            .env("MB_NODE_LOG", "debug")
            // this machine's config folder (node-allow.toml, agents/, app.toml, extensions' settings) in the
            // scratch folder, never anyone's real one
            .env("XDG_CONFIG_HOME", dir.path("xdg"))
            // never "run by launchd or systemd", as a session the node started is: a test's node never updates or
            // restarts itself when a fix asks, whatever this machine's own node is
            .env_remove("XPC_SERVICE_NAME")
            .env_remove("INVOCATION_ID")
            .envs(env.iter().map(|(k, v)| (*k, *v)))
            .env_remove("MB_AGENT_CONFIG")
            .env_remove("MB_AGENT_STATE")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        Node { child, socket, log }
    }

    pub fn log_text(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    #[cfg(unix)]
    pub async fn socket_ready(&self) {
        for _ in 0..200 {
            if tokio::net::UnixStream::connect(&self.socket).await.is_ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the node's socket never came up:\n{}", self.log_text());
    }

    /// Its exit status within `secs` (after a SIGTERM): a node still running then fails the test, and
    /// drop kills it, rather than the test hanging and the node outliving it (thread 868 [5838]: ten
    /// left spinning at 50% CPU, each writing gigabytes of log).
    pub async fn exited(&mut self, secs: f64) -> ExitStatus {
        let until = Instant::now() + Duration::from_secs_f64(secs);
        while Instant::now() < until {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the node hadn't exited after {secs}s; its log ends:\n{}", self.log_tail());
    }

    /// The last few KB of its log: a hung node's runs to gigabytes.
    fn log_tail(&self) -> String {
        let Ok(mut f) = std::fs::File::open(&self.log) else { return String::new() };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        let mut buf = Vec::new();
        let _ = f.seek(SeekFrom::Start(len.saturating_sub(4096))).and_then(|_| f.read_to_end(&mut buf));
        String::from_utf8_lossy(&buf).into_owned()
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}
