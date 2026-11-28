//! Claude Code's own telemetry in Grafana beside the node's (James, thread 15619 [15672]): tokens, cost,
//! sessions, tool calls and API requests, for the telemetry dashboard. Each Claude Code session the node
//! starts gets Claude Code's OTLP exporter on ([`env`]), sending OTLP/HTTP JSON to a relay here on the
//! loopback ([`start`]). The relay passes each export to core as the node's log lines go
//! (`POST /v1/node/otlp/v1/{signal}`, logs.rs), and core forwards it with its own credentials: no session
//! holds the Grafana key, nor the node's token.
//! - The relay takes only exports that carry this node's key (`otlp.key` in its state folder). The key is
//!   kept across restarts, so a session that outlives its node still gets in to the next one. Nothing else
//!   on the machine posts through it.
//! - It listens only once core says it passes telemetry on, so a test's node, whose core doesn't, never
//!   takes the port.
//! - Each session is tagged with its agent and machine, and its `service.instance.id` is `<agent>@<machine>`, so
//!   Grafana's `instance` label says whose each series is. Prompt text stays off (Claude Code's default).
//! - Metrics go cumulative, as Grafana's Prometheus takes them (Claude Code's own default is delta), with the
//!   session id on each, so two sessions of one agent never write the same series. A session's series go
//!   stale once it ends, so Grafana's count of active series stays at about 20 a session at work.
//! - Sessions are answered at once, and their exports are gathered ([`Batches`]): every session's go to core
//!   together, one call a signal each [`GATHER`] (VEL-9: one call each, every few seconds a session, was
//!   ~2,000 calls an hour to core on a busy machine). What core can't take yet is kept and sent again; a batch
//!   core refuses goes again in halves, so only an entry it refuses alone is dropped. When the node stops, what's
//!   gathered goes to core first ([`drain`]): sessions were told 200 for it, so nothing else would send it.

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read as _, Write as _};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use rand_core::{OsRng, RngCore};
use serde_json::value::RawValue;
use serde_json::Map;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Notify};
use tracing::{info, warn};

use crate::stream::{CallError, Stream};

/// The relay's port on 127.0.0.1. OTLP/HTTP's own 4318 is left for a collector a person runs.
pub const PORT: u16 = 14318;
/// The header an export carries this node's key in.
const KEY_HEADER: &str = "x-pointman-key";
/// The biggest export it takes, as core's proxy (health.py's OTLP_MAX). One over the stream's frame never goes.
const MAX_BODY: usize = 8 << 20;
const MAX_HEAD: usize = 64 << 10;
/// How long a kept-alive connection may wait for its next export (Claude Code's metrics come each minute).
const IDLE: Duration = Duration::from_secs(150);
/// How long the rest of a request may take once it has begun.
const READ: Duration = Duration::from_secs(30);
/// How often a node whose core doesn't pass telemetry on asks again.
const ASK_AGAIN: Duration = Duration::from_secs(600);
/// How often it tries for the port again while something else has it.
const BIND_AGAIN: Duration = Duration::from_secs(10);
const SIGNALS: [&str; 3] = ["traces", "metrics", "logs"];
/// How long the relay gathers sessions' exports before they go to core, one call a signal.
const GATHER: Duration = Duration::from_secs(60);
/// A signal's batch goes sooner once it reaches this, well under the stream's frame (stream.rs's MAX_FRAME). An
/// export bigger than this goes on alone, as it came.
const BATCH: usize = 768 << 10;
/// What it keeps of a signal for core while core can't take it: past this the oldest go.
const HELD: usize = 8 << 20;
/// How long it waits after core couldn't take a batch, before trying again sooner than [`GATHER`].
const AGAIN: Duration = Duration::from_secs(10);

/// The relay, once it's listening.
struct On {
    key: String,
    machine: String,
    port: u16,
}

static ON: OnceLock<On> = OnceLock::new();
/// The relay's batches and the stream they go on, once it's listening ([`drain`]).
static GATHERED: OnceLock<(Arc<Stream>, Arc<Batches>)> = OnceLock::new();

/// Whether the relay has settled at start: listening, or not (core doesn't pass telemetry on, the port's taken).
fn decided() -> &'static watch::Sender<bool> {
    static DECIDED: OnceLock<watch::Sender<bool>> = OnceLock::new();
    DECIDED.get_or_init(|| watch::channel(false).0)
}

fn decide() {
    decided().send_replace(true);
}

/// Waits, at most `within`, for the relay to settle at start, so the sessions the node brings back then
/// start with the exporter when there is one.
pub async fn ready(within: Duration) {
    let mut rx = decided().subscribe();
    let _ = tokio::time::timeout(within, rx.wait_for(|d| *d)).await;
}

/// What a session gets in its environment for Claude Code's exporter: nothing while the relay isn't
/// listening, and nothing for a harness other than Claude Code.
pub fn env(harness: &str, handle: &str) -> Vec<(String, String)> {
    match ON.get() {
        Some(on) if crate::harnessspec::named(harness).is_some_and(|s| s.telemetry()) => on.env(handle),
        _ => Vec::new(),
    }
}

impl On {
    fn env(&self, handle: &str) -> Vec<(String, String)> {
        [
            ("CLAUDE_CODE_ENABLE_TELEMETRY", "1".to_string()),
            ("OTEL_METRICS_EXPORTER", "otlp".into()),
            ("OTEL_LOGS_EXPORTER", "otlp".into()),
            ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/json".into()),
            ("OTEL_EXPORTER_OTLP_ENDPOINT", format!("http://127.0.0.1:{}", self.port)),
            ("OTEL_EXPORTER_OTLP_HEADERS", format!("{KEY_HEADER}={}", self.key)),
            (
                "OTEL_RESOURCE_ATTRIBUTES",
                format!(
                    "service.instance.id={handle}@{m},pointman.agent={handle},pointman.machine={m}",
                    m = self.machine
                ),
            ),
            ("OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE", "cumulative".into()),
            ("OTEL_METRIC_EXPORT_INTERVAL", "60000".into()),
            // events in batches of 100, well under the stream's 1 MB frame
            ("OTEL_BLRP_MAX_EXPORT_BATCH_SIZE", "100".into()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect()
    }
}

/// This node's key for the relay: made once, owner-only, and kept.
#[cfg(unix)]
fn key(dir: &Path) -> std::io::Result<String> {
    let path = dir.join("otlp.key");
    if let Ok(k) = std::fs::read_to_string(&path) {
        if k.trim().len() == 64 {
            return Ok(k.trim().to_string());
        }
    }
    let mut raw = [0u8; 32];
    OsRng.fill_bytes(&mut raw);
    let k: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::create_dir_all(dir)?;
    let new = dir.join(".otlp.key.new");
    let _ = std::fs::remove_file(&new);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
    f.write_all(k.as_bytes())?;
    std::fs::rename(&new, &path)?;
    Ok(k)
}

/// Windows: the key is owner-only, which isn't there yet (MB-361), so no relay key and no exporter.
#[cfg(windows)]
fn key(dir: &Path) -> std::io::Result<String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", dir.join("otlp.key").display())))
}

/// The relay, once core says it passes telemetry on. Until then, and for good when it never does, sessions
/// start without the exporter.
pub fn start(stream: Arc<Stream>, machine: String, state_dir: PathBuf) {
    tokio::spawn(async move {
        let key = match key(&state_dir) {
            Ok(k) => k,
            Err(e) => {
                warn!("Claude Code's telemetry: no key for its relay in {}: {e}", state_dir.display());
                decide();
                return;
            }
        };
        while !matches!(crate::logs::call(&stream, "GET", "/v1/node/otlp", None).await,
                        Some((200, v)) if v["on"] == true)
        {
            decide();
            tokio::time::sleep(ASK_AGAIN).await;
        }
        let mut said = false;
        let listener = loop {
            match TcpListener::bind(("127.0.0.1", PORT)).await {
                Ok(l) => break l,
                Err(e) => {
                    if !said {
                        warn!("Claude Code's telemetry: 127.0.0.1:{PORT} is taken ({e}): sessions start without it until it's free");
                        said = true;
                    }
                    decide();
                    tokio::time::sleep(BIND_AGAIN).await;
                }
            }
        };
        let _ = ON.set(On { key: key.clone(), machine, port: PORT });
        decide();
        info!("Claude Code's telemetry: sessions send it to 127.0.0.1:{PORT}, and it goes on to core");
        let batches = Batches::new(GATHER, HELD);
        let _ = GATHERED.set((stream.clone(), batches.clone()));
        serve(listener, stream, Arc::from(key), batches).await;
    });
}

/// The node is stopping: what the relay has gathered goes to core now, for at most `within`, while the stream's up.
pub async fn drain(within: Duration) {
    if let Some((stream, batches)) = GATHERED.get() {
        batches.drain(stream, within).await;
    }
}

async fn serve(listener: TcpListener, stream: Arc<Stream>, key: Arc<str>, batches: Arc<Batches>) {
    tokio::spawn(gather(stream.clone(), batches.clone()));
    loop {
        match listener.accept().await {
            Ok((conn, _)) => {
                let (stream, key, batches) = (stream.clone(), key.clone(), batches.clone());
                tokio::spawn(async move { connection(conn, &stream, &key, &batches).await });
            }
            Err(e) => {
                warn!("Claude Code's telemetry: its relay couldn't take a connection: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

/// One connection's exports, one after another while it's kept alive.
async fn connection(conn: TcpStream, stream: &Stream, key: &str, batches: &Batches) {
    let (r, mut w) = conn.into_split();
    let mut r = BufReader::new(r);
    loop {
        match tokio::time::timeout(IDLE, r.fill_buf()).await {
            Ok(Ok(b)) if !b.is_empty() => {}
            _ => return, // closed, idle too long, or broken
        }
        let req = match tokio::time::timeout(READ, request(&mut r)).await {
            Ok(Ok(req)) => req,
            Ok(Err(status)) => {
                let _ = reply(&mut w, status, true).await;
                return;
            }
            Err(_) => return,
        };
        let close = req.close;
        let status = answer(stream, key, batches, req).await;
        if reply(&mut w, status, close).await.is_err() || close {
            return;
        }
    }
}

#[derive(Debug)]
struct Request {
    method: String,
    path: String,
    /// By lowercased name.
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
    close: bool,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

/// A line, to its end, of at most `cap` bytes.
async fn line<R: AsyncBufRead + Unpin>(r: &mut R, cap: usize) -> Result<String, u16> {
    let mut s = String::new();
    let n = (&mut *r).take(cap as u64).read_line(&mut s).await.map_err(|_| 400u16)?;
    if n == 0 || !s.ends_with('\n') {
        return Err(if n >= cap { 431 } else { 400 });
    }
    Ok(s.trim_end_matches(['\r', '\n']).to_string())
}

/// An HTTP/1.1 request, its body read whole (by its length, or in chunks); Err is the status to answer
/// before closing.
async fn request<R: AsyncBufRead + Unpin>(r: &mut R) -> Result<Request, u16> {
    let mut first = line(r, MAX_HEAD).await?;
    while first.is_empty() {
        first = line(r, MAX_HEAD).await?; // a blank line or two before a request is allowed
    }
    let mut parts = first.split(' ');
    let (method, path, version) = match (parts.next(), parts.next(), parts.next()) {
        (Some(m), Some(p), Some(v)) if v.starts_with("HTTP/1.") => (m.to_string(), p.to_string(), v.to_string()),
        _ => return Err(400),
    };
    let mut headers = BTreeMap::new();
    let mut size = first.len();
    loop {
        let h = line(r, MAX_HEAD).await?;
        size += h.len();
        if size > MAX_HEAD {
            return Err(431);
        }
        if h.is_empty() {
            break;
        }
        let (name, value) = h.split_once(':').ok_or(400u16)?;
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
    }
    let wants = |name: &str, word: &str| {
        headers.get(name).is_some_and(|v: &String| v.split(',').any(|x| x.trim().eq_ignore_ascii_case(word)))
    };
    let close = wants("connection", "close") || (version == "HTTP/1.0" && !wants("connection", "keep-alive"));
    let mut body = Vec::new();
    if wants("transfer-encoding", "chunked") {
        loop {
            let size_line = line(r, 1024).await?;
            let n = usize::from_str_radix(size_line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| 400u16)?;
            if n == 0 {
                while !line(r, MAX_HEAD).await?.is_empty() {} // trailers, to the blank line
                break;
            }
            if body.len() + n > MAX_BODY {
                return Err(413);
            }
            let at = body.len();
            body.resize(at + n, 0);
            r.read_exact(&mut body[at..]).await.map_err(|_| 400u16)?;
            if !line(r, 2).await?.is_empty() {
                return Err(400);
            }
        }
    } else if let Some(n) = headers.get("content-length") {
        let n: usize = n.parse().map_err(|_| 400u16)?;
        if n > MAX_BODY {
            return Err(413);
        }
        body.resize(n, 0);
        r.read_exact(&mut body).await.map_err(|_| 400u16)?;
    } else if method == "POST" {
        return Err(411);
    }
    Ok(Request { method, path, headers, body, close })
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

/// An export, gathered for core (or passed on alone, when it's too big to gather): the status to answer it with.
async fn answer(stream: &Stream, key: &str, batches: &Batches, req: Request) -> u16 {
    let path = req.path.split('?').next().unwrap_or_default();
    let Some(&signal) = SIGNALS.iter().find(|&&s| path.strip_prefix("/v1/") == Some(s)) else {
        return 404;
    };
    if req.method != "POST" {
        return 405;
    }
    if !same(req.header(KEY_HEADER).unwrap_or_default(), key) {
        return 401;
    }
    if !req.header("content-type").unwrap_or_default().starts_with("application/json") {
        return 415; // OTLP's protobuf can't go over the stream as it is: sessions are told http/json
    }
    let encoding = req.header("content-encoding").map(str::to_ascii_lowercase);
    let body = match encoding.as_deref() {
        None | Some("identity") => req.body,
        Some("gzip") => {
            let mut out = Vec::new();
            let read = flate2::read::GzDecoder::new(&req.body[..]).take(MAX_BODY as u64 + 1).read_to_end(&mut out);
            match read {
                Ok(n) if n <= MAX_BODY => out,
                Ok(_) => return 413,
                Err(_) => return 400,
            }
        }
        Some(_) => return 415,
    };
    let Ok(text) = String::from_utf8(body) else { return 400 };
    let Some(entries) = entries(signal, &text) else { return 400 };
    if text.len() > BATCH {
        let Ok(raw) = RawValue::from_string(text) else { return 400 };
        return send_on(stream, signal, &raw).await;
    }
    batches.add(signal, entries);
    200
}

/// An export to core: the status to answer its session with.
async fn send_on(stream: &Stream, signal: &str, body: &RawValue) -> u16 {
    let headers = BTreeMap::from([("content-type".to_string(), "application/json".to_string())]);
    match stream.call("POST", &format!("/v1/node/otlp/v1/{signal}"), &Map::new(), &headers, Some(body)).await {
        Ok(r) if r.status < 300 => 200,
        Ok(r) if matches!(r.status, 400 | 413 | 429) => r.status,
        Ok(_) => 502,
        Err(CallError::TooBig) => 413,
        Err(_) => 503,
    }
}

/// The field of an OTLP/JSON export that holds a signal's entries, one a resource.
fn field(signal: &str) -> &'static str {
    match signal {
        "traces" => "resourceSpans",
        "metrics" => "resourceMetrics",
        _ => "resourceLogs",
    }
}

/// An OTLP/JSON export's entries (`{"resourceLogs": [...]}`), each kept as it came; none for an empty export (`{}`),
/// None when it isn't an export of `signal`.
fn entries(signal: &str, body: &str) -> Option<Vec<Box<RawValue>>> {
    let mut export: BTreeMap<String, Vec<Box<RawValue>>> = serde_json::from_str(body).ok()?;
    let entries = export.remove(field(signal)).unwrap_or_default();
    export.is_empty().then_some(entries)
}

/// Sessions' exports gathered for core: each signal's entries, in the order they came, which go as one export a
/// signal every `every`, or sooner once a signal's reach [`BATCH`].
struct Batches {
    every: Duration,
    /// The most kept of a signal while core can't take it.
    held: usize,
    signals: Mutex<BTreeMap<&'static str, Batch>>,
    full: Notify,
}

#[derive(Default)]
struct Batch {
    entries: VecDeque<Box<RawValue>>,
    bytes: usize,
}

impl Batch {
    /// The oldest go until it's within `held`; how many went.
    fn trim(&mut self, held: usize) -> usize {
        let mut gone = 0;
        while self.bytes > held {
            let Some(e) = self.entries.pop_front() else { break };
            self.bytes -= size(&e);
            gone += 1;
        }
        gone
    }
}

/// An entry's bytes in a batch, with its comma.
fn size(entry: &RawValue) -> usize {
    entry.get().len() + 1
}

impl Batches {
    fn new(every: Duration, held: usize) -> Arc<Self> {
        Arc::new(Batches { every, held, signals: Mutex::default(), full: Notify::new() })
    }

    fn add(&self, signal: &'static str, entries: Vec<Box<RawValue>>) {
        let mut signals = self.signals.lock().unwrap();
        let b = signals.entry(signal).or_default();
        for e in entries {
            b.bytes += size(&e);
            b.entries.push_back(e);
        }
        let gone = b.trim(self.held);
        if gone > 0 {
            warn!("Claude Code's telemetry: core hasn't taken its {signal} for a while; {gone} of the oldest dropped");
        }
        if b.bytes >= BATCH {
            self.full.notify_one();
        }
    }

    /// A signal's oldest entries, up to [`BATCH`] bytes (one at least).
    fn take(&self, signal: &'static str) -> Vec<Box<RawValue>> {
        let mut signals = self.signals.lock().unwrap();
        let Some(b) = signals.get_mut(signal) else { return Vec::new() };
        let (mut out, mut bytes) = (Vec::new(), 0);
        while let Some(e) = b.entries.front() {
            if !out.is_empty() && bytes + size(e) > BATCH {
                break;
            }
            bytes += size(e);
            out.push(b.entries.pop_front().unwrap());
        }
        b.bytes -= bytes;
        out
    }

    /// Entries core couldn't take yet, back in front of the newer ones.
    fn keep(&self, signal: &'static str, entries: Vec<Box<RawValue>>) {
        let mut signals = self.signals.lock().unwrap();
        let b = signals.entry(signal).or_default();
        for e in entries.into_iter().rev() {
            b.bytes += size(&e);
            b.entries.push_front(e);
        }
        let gone = b.trim(self.held);
        if gone > 0 {
            warn!("Claude Code's telemetry: core hasn't taken its {signal} for a while; {gone} of the oldest dropped");
        }
    }

    /// Everything gathered, to core, a batch at a time: false when core couldn't take one, which is kept for the
    /// next try. A batch core refuses (400, 413) goes again in halves, so one bad entry doesn't take every
    /// session's with it: only an entry refused on its own is dropped.
    async fn send(&self, stream: &Stream) -> bool {
        for signal in SIGNALS {
            loop {
                let entries = self.take(signal);
                if entries.is_empty() {
                    break;
                }
                let mut parts = vec![entries]; // the next to send on top
                while let Some(mut part) = parts.pop() {
                    match send_batch(stream, signal, &part).await {
                        200 => {}
                        400 | 413 if part.len() > 1 => {
                            let second = part.split_off(part.len() / 2);
                            parts.extend([second, part]);
                        }
                        s @ (400 | 413) => {
                            warn!("Claude Code's telemetry: core refused one of its {signal} ({s}); dropped")
                        }
                        _ => {
                            let rest: Vec<_> = std::iter::once(part).chain(parts.into_iter().rev()).flatten().collect();
                            self.keep(signal, rest);
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Everything gathered, to core, for at most `within`: whether it all went.
    async fn drain(&self, stream: &Stream, within: Duration) -> bool {
        let bytes: usize = self.signals.lock().unwrap().values().map(|b| b.bytes).sum();
        if bytes == 0 {
            return true;
        }
        let sent = matches!(tokio::time::timeout(within, self.send(stream)).await, Ok(true));
        let kb = bytes >> 10;
        if sent {
            info!("Claude Code's telemetry: what was gathered ({kb} KB) went to core before the node stopped");
        } else {
            warn!("Claude Code's telemetry: not all that was gathered ({kb} KB) reached core before the node stopped");
        }
        sent
    }
}

/// Entries of a signal to core as one export: the status, as [`send_on`] gives it.
async fn send_batch(stream: &Stream, signal: &str, entries: &[Box<RawValue>]) -> u16 {
    let all: Vec<&str> = entries.iter().map(|e| e.get()).collect();
    match RawValue::from_string(format!("{{\"{}\":[{}]}}", field(signal), all.join(","))) {
        Ok(body) => send_on(stream, signal, &body).await,
        Err(_) => 400,
    }
}

/// The relay's batches to core: every `every`, sooner when one is full, and after [`AGAIN`] when core couldn't take
/// the last.
async fn gather(stream: Arc<Stream>, batches: Arc<Batches>) {
    loop {
        let _ = tokio::time::timeout(batches.every, batches.full.notified()).await;
        if !batches.send(&stream).await {
            tokio::time::sleep(AGAIN.min(batches.every)).await;
        }
    }
}

async fn reply<W: AsyncWrite + Unpin>(w: &mut W, status: u16, close: bool) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        502 => "Bad Gateway",
        _ => "Service Unavailable",
    };
    let connection = if close { "connection: close\r\n" } else { "" };
    let text = format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: 2\r\n{connection}\r\n{{}}"
    );
    w.write_all(text.as_bytes()).await?;
    w.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Offer;
    use serde_json::{json, Value};
    use std::sync::Mutex;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-otlp-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn sessions_get_the_exporter_tagged_with_their_agent_and_machine() {
        let on = On { key: "k".repeat(64), machine: "mac-m4".into(), port: 14318 };
        let env: BTreeMap<String, String> = on.env("thumbs").into_iter().collect();
        assert_eq!(env["CLAUDE_CODE_ENABLE_TELEMETRY"], "1");
        assert_eq!(env["OTEL_EXPORTER_OTLP_PROTOCOL"], "http/json");
        assert_eq!(env["OTEL_EXPORTER_OTLP_ENDPOINT"], "http://127.0.0.1:14318");
        assert_eq!(env["OTEL_EXPORTER_OTLP_HEADERS"], format!("x-pointman-key={}", "k".repeat(64)));
        assert_eq!(
            env["OTEL_RESOURCE_ATTRIBUTES"],
            "service.instance.id=thumbs@mac-m4,pointman.agent=thumbs,pointman.machine=mac-m4"
        );
        assert_eq!(env["OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE"], "cumulative", "as Grafana takes them");
        assert!(!env.contains_key("OTEL_METRICS_INCLUDE_SESSION_ID"), "each session its own series");
        assert!(!env.contains_key("OTEL_LOG_USER_PROMPTS"), "prompt text stays off");
        assert!(env.keys().all(|k| !k.contains("TOKEN")), "no token of the node's");
    }

    #[test]
    fn nothing_while_the_relay_isnt_listening_or_for_another_harness() {
        // this test binary's relay never starts
        assert!(env("claude", "thumbs").is_empty());
        assert!(env("codex", "thumbs").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn the_key_is_made_once_owner_only_and_kept() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch("key");
        let k = key(&d).unwrap();
        assert_eq!(k.len(), 64);
        assert!(k.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(std::fs::metadata(d.join("otlp.key")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(key(&d).unwrap(), k, "the same one after a restart");
        std::fs::write(d.join("otlp.key"), "short").unwrap();
        assert_ne!(key(&d).unwrap(), k, "a broken one is made again");
    }

    async fn parse(raw: &[u8]) -> Result<Request, u16> {
        request(&mut BufReader::new(raw)).await
    }

    #[tokio::test]
    async fn requests_are_read_by_their_length_or_in_chunks() {
        let r = parse(b"POST /v1/metrics HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: 4\r\n\r\n{\"a\"").await;
        let r = r.unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.body.as_slice()), ("POST", "/v1/metrics", &b"{\"a\""[..]));
        assert_eq!(r.header("content-type"), Some("application/json"));
        assert!(!r.close);
        let r = parse(b"POST /v1/logs HTTP/1.1\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\n{\"a\r\n4;x=y\r\n\":1}\r\n0\r\n\r\n")
            .await
            .unwrap();
        assert_eq!(r.body, b"{\"a\":1}");
        assert!(r.close);
        assert_eq!(parse(b"POST /v1/logs HTTP/1.1\r\n\r\n").await.unwrap_err(), 411);
        assert_eq!(parse(b"POST /v1/logs HTTP/1.1\r\nContent-Length: 99999999999\r\n\r\n").await.unwrap_err(), 413);
        assert_eq!(parse(b"nonsense\r\n\r\n").await.unwrap_err(), 400);
        let long = format!("POST /v1/logs HTTP/1.1\r\nx: {}\r\n\r\n", "y".repeat(MAX_HEAD));
        assert_eq!(parse(long.as_bytes()).await.unwrap_err(), 431);
    }

    type Calls = Arc<Mutex<Vec<(String, Value)>>>;

    /// Core over the stream: each call's path and body, answered with `status`.
    fn fake_core(stream: &Arc<Stream>, status: u16) -> Calls {
        fake_core_with(stream, move |_, _| status)
    }

    /// Core over the stream, answering its calls with `statuses` in turn, the last one from then on.
    fn fake_core_answering(stream: &Arc<Stream>, statuses: Vec<u16>) -> Calls {
        fake_core_with(stream, move |n, _| statuses[(n - 1).min(statuses.len() - 1)])
    }

    /// Core over the stream, answering each call with `answer(its number from 1, its body)`.
    fn fake_core_with(stream: &Arc<Stream>, answer: impl Fn(usize, &Value) -> u16 + Send + 'static) -> Calls {
        let mut frames = stream.connect_for_test();
        let calls: Calls = Arc::default();
        let (s, seen) = (stream.clone(), calls.clone());
        tokio::spawn(async move {
            while let Some(frame) = frames.recv().await {
                let f: Value = crate::stream::Stream::today_for_test(&frame);
                if f["t"] != "call" {
                    continue;
                }
                assert_eq!(f["headers"]["content-type"], "application/json");
                let n = {
                    let mut seen = seen.lock().unwrap();
                    seen.push((f["path"].as_str().unwrap().to_string(), f["body"].clone()));
                    seen.len()
                };
                s.answer_for_test(f["id"].as_u64().unwrap(), answer(n, &f["body"]), &json!({}));
            }
        });
        calls
    }

    /// The calls core has had, once there are `n` of them (within 5 s).
    async fn until(calls: &Calls, n: usize) -> Vec<(String, Value)> {
        for _ in 0..500 {
            if calls.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let calls = calls.lock().unwrap().clone();
        assert!(calls.len() >= n, "{} calls to core, not {n}", calls.len());
        calls
    }

    /// The relay on a port of its own, with `key`, sending what it gathers every `every`.
    async fn relay(stream: &Arc<Stream>, key: &str, every: Duration) -> u16 {
        relay_with(stream, key, Batches::new(every, HELD)).await
    }

    /// The relay on a port of its own, with `key`, gathering into `batches`.
    async fn relay_with(stream: &Arc<Stream>, key: &str, batches: Arc<Batches>) -> u16 {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(serve(listener, stream.clone(), Arc::from(key), batches));
        port
    }

    /// Requests on one kept-alive connection; each answer's status.
    async fn send(port: u16, requests: &[String]) -> Vec<u16> {
        let conn = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (r, mut w) = conn.into_split();
        let mut r = BufReader::new(r);
        let mut out = Vec::new();
        for q in requests {
            w.write_all(q.as_bytes()).await.unwrap();
            let status = line(&mut r, 1024).await.unwrap();
            while !line(&mut r, 1024).await.unwrap().is_empty() {}
            let mut body = [0u8; 2];
            r.read_exact(&mut body).await.unwrap();
            out.push(status.split(' ').nth(1).unwrap().parse().unwrap());
        }
        out
    }

    fn post(path: &str, key: &str, body: &str) -> String {
        format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nx-pointman-key: {key}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    /// A logs export of one entry, `tag`ged, about `bytes` long.
    fn logs(tag: &str, bytes: usize) -> String {
        format!(r#"{{"resourceLogs":[{{"tag":"{tag}","pad":"{}"}}]}}"#, "x".repeat(bytes))
    }

    /// The tags of a call's entries, in order.
    fn tags(body: &Value, field: &str) -> Vec<String> {
        body[field].as_array().unwrap().iter().map(|e| e["tag"].as_str().unwrap().to_string()).collect()
    }

    #[tokio::test]
    async fn exports_with_the_key_go_to_core_gathered() {
        let stream = Stream::with_wait(Duration::from_millis(500), Offer::default());
        let calls = fake_core(&stream, 200);
        let port = relay(&stream, "good", Duration::from_millis(100)).await;
        let metrics = r#"{"resourceMetrics":[{"resource":{"attributes":[]}}]}"#;
        let statuses = send(
            port,
            &[
                post("/v1/metrics", "good", metrics),
                post("/v1/logs", "good", &logs("a", 1)),
                post("/v1/logs", "bad", &logs("b", 1)),
                post("/v1/other", "good", "{}"),
                post("/v1/logs", "good", "not json"),
                post("/v1/logs", "good", r#"{"resourceSpans":[]}"#),
                post("/v1/logs", "good", "{}"),
            ],
        )
        .await;
        assert_eq!(statuses, [200, 200, 401, 404, 400, 400, 200], "answered at once, before core has them");
        let got = until(&calls, 2).await;
        let paths: Vec<&str> = got.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(paths, ["/v1/node/otlp/v1/metrics", "/v1/node/otlp/v1/logs"], "only the good ones");
        assert_eq!(got[0].1, serde_json::from_str::<Value>(metrics).unwrap(), "entries as they came");
        assert_eq!(tags(&got[1].1, "resourceLogs"), ["a"]);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(calls.lock().unwrap().len(), 2, "an empty export sends nothing");
    }

    #[tokio::test]
    async fn every_sessions_exports_go_as_one_call_a_signal() {
        let stream = Stream::with_wait(Duration::from_millis(500), Offer::default());
        let calls = fake_core(&stream, 200);
        let port = relay(&stream, "good", Duration::from_secs(1)).await;
        let metrics = |tag: &str| format!(r#"{{"resourceMetrics":[{{"tag":"{tag}"}}]}}"#);
        for session in ["a", "b"] {
            let exports = [
                post("/v1/logs", "good", &logs(&format!("{session}1"), 10)),
                post("/v1/metrics", "good", &metrics(session)),
                post("/v1/logs", "good", &logs(&format!("{session}2"), 10)),
            ];
            assert_eq!(send(port, &exports).await, [200, 200, 200]);
        }
        let got = until(&calls, 2).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(calls.lock().unwrap().len(), 2, "6 exports from 2 sessions, 2 calls to core");
        assert_eq!(got[0].0, "/v1/node/otlp/v1/metrics");
        assert_eq!(tags(&got[0].1, "resourceMetrics"), ["a", "b"]);
        assert_eq!(got[1].0, "/v1/node/otlp/v1/logs");
        assert_eq!(tags(&got[1].1, "resourceLogs"), ["a1", "a2", "b1", "b2"], "in the order they came");
    }

    #[tokio::test]
    async fn a_full_batch_goes_at_once_split_under_the_frame() {
        let stream = Stream::with_wait(Duration::from_millis(500), Offer::default());
        let calls = fake_core(&stream, 200);
        let port = relay(&stream, "good", Duration::from_secs(600)).await;
        let third = BATCH / 3 + 1000;
        let exports: Vec<String> = ["1", "2", "3"].iter().map(|t| post("/v1/logs", "good", &logs(t, third))).collect();
        assert_eq!(send(port, &exports).await, [200, 200, 200]);
        let got = until(&calls, 2).await; // long before the 10 minutes are up
        assert_eq!(tags(&got[0].1, "resourceLogs"), ["1", "2"], "as many as fit in BATCH");
        assert_eq!(tags(&got[1].1, "resourceLogs"), ["3"]);
        assert!(got.iter().all(|c| c.1.to_string().len() < BATCH));
    }

    #[tokio::test]
    async fn what_core_cant_take_yet_is_kept_and_sent_again() {
        let stream = Stream::with_wait(Duration::from_millis(500), Offer::default());
        let calls = fake_core_answering(&stream, vec![429, 503, 200]);
        let port = relay(&stream, "good", Duration::from_millis(100)).await;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(logs("gz", 1).as_bytes()).unwrap();
        let gz = gz.finish().unwrap();
        let conn = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (r, mut w) = conn.into_split();
        let head = format!(
            "POST /v1/logs HTTP/1.1\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nx-pointman-key: good\r\nContent-Length: {}\r\n\r\n",
            gz.len()
        );
        w.write_all(head.as_bytes()).await.unwrap();
        w.write_all(&gz).await.unwrap();
        let mut r = BufReader::new(r);
        assert_eq!(line(&mut r, 1024).await.unwrap(), "HTTP/1.1 200 OK", "gzip opened, answered at once");
        let got = until(&calls, 3).await;
        assert!(got.iter().all(|c| tags(&c.1, "resourceLogs") == ["gz"]), "the same export, after 429 and 503");
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(calls.lock().unwrap().len(), 3, "and not again once core has it");
        let proto = "POST /v1/logs HTTP/1.1\r\nContent-Type: application/x-protobuf\r\nx-pointman-key: good\r\nContent-Length: 1\r\n\r\nx";
        assert_eq!(send(port, &[proto.to_string()]).await, [415]);
    }

    #[tokio::test]
    async fn a_big_export_goes_alone_and_cores_answer_comes_back() {
        let stream = Stream::with_wait(Duration::from_millis(500), Offer::default());
        let calls = fake_core(&stream, 429);
        let port = relay(&stream, "good", Duration::from_secs(600)).await;
        let status = send(port, &[post("/v1/logs", "good", &logs("big", BATCH))]).await;
        assert_eq!(status, [429], "core's 429, so it backs off");
        assert_eq!(tags(&calls.lock().unwrap()[0].1, "resourceLogs"), ["big"]);
    }

    #[tokio::test]
    async fn with_no_stream_exports_are_kept_until_core_is_back() {
        let stream = Stream::with_wait(Duration::from_millis(100), Offer::default());
        let port = relay(&stream, "good", Duration::from_millis(100)).await;
        assert_eq!(send(port, &[post("/v1/metrics", "good", r#"{"resourceMetrics":[{"tag":"m"}]}"#)]).await, [200]);
        assert_eq!(send(port, &[post("/v1/logs", "good", &logs("big", BATCH))]).await, [503], "a big one, at once");
        tokio::time::sleep(Duration::from_millis(400)).await; // a try or two with no stream
        let calls = fake_core(&stream, 200);
        let got = until(&calls, 1).await;
        assert_eq!(tags(&got[0].1, "resourceMetrics"), ["m"]);
    }

    #[tokio::test]
    async fn a_refused_batch_goes_again_in_halves_and_only_the_bad_entry_is_dropped() {
        let stream = Stream::with_wait(Duration::from_millis(500), Offer::default());
        let calls = fake_core_with(&stream, |_, body| if body.to_string().contains("\"bad\"") { 400 } else { 200 });
        let port = relay(&stream, "good", Duration::from_secs(1)).await;
        let exports: Vec<String> =
            ["g1", "g2", "bad", "g3", "g4"].iter().map(|t| post("/v1/logs", "good", &logs(t, 10))).collect();
        assert_eq!(send(port, &exports).await, [200; 5]);
        // [g1 g2 bad g3 g4] refused, [g1 g2] taken, [bad g3 g4] refused, [bad] refused and dropped, [g3 g4] taken
        let got = until(&calls, 5).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(calls.lock().unwrap().len(), 5, "the bad one isn't sent again");
        let taken: Vec<String> = got
            .iter()
            .map(|c| tags(&c.1, "resourceLogs"))
            .filter(|t| !t.iter().any(|x| x == "bad"))
            .flatten()
            .collect();
        assert_eq!(taken, ["g1", "g2", "g3", "g4"], "every good entry reached core, in order");
        assert_eq!(tags(&got[3].1, "resourceLogs"), ["bad"], "dropped only once refused on its own");
    }

    #[tokio::test]
    async fn what_was_gathered_goes_to_core_when_the_node_stops() {
        let stream = Stream::with_wait(Duration::from_millis(500), Offer::default());
        let calls = fake_core(&stream, 200);
        let batches = Batches::new(Duration::from_secs(600), HELD);
        let port = relay_with(&stream, "good", batches.clone()).await;
        let exports = [
            post("/v1/logs", "good", &logs("l", 10)),
            post("/v1/metrics", "good", r#"{"resourceMetrics":[{"tag":"m"}]}"#),
        ];
        assert_eq!(send(port, &exports).await, [200, 200]);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(calls.lock().unwrap().is_empty(), "gathered, and the minute isn't up");
        assert!(batches.drain(&stream, Duration::from_secs(3)).await, "all of it went");
        let got = calls.lock().unwrap().clone();
        assert_eq!(got.len(), 2);
        assert_eq!(tags(&got[0].1, "resourceMetrics"), ["m"]);
        assert_eq!(tags(&got[1].1, "resourceLogs"), ["l"]);
        assert!(batches.drain(&stream, Duration::from_secs(3)).await, "nothing left: nothing to send");
    }

    #[tokio::test]
    async fn stopping_waits_for_core_only_so_long() {
        let stream = Stream::with_wait(Duration::from_secs(30), Offer::default()); // no core: a call would wait 30 s
        let batches = Batches::new(Duration::from_secs(600), HELD);
        batches.add("logs", vec![RawValue::from_string(r#"{"tag":"l"}"#.to_string()).unwrap()]);
        let started = std::time::Instant::now();
        assert!(!batches.drain(&stream, Duration::from_millis(300)).await, "core never had it");
        assert!(started.elapsed() < Duration::from_secs(2), "bounded: {:?}", started.elapsed());
    }

    #[test]
    fn past_what_it_keeps_the_oldest_go() {
        let raw = |t: &str| RawValue::from_string(format!("\"{t}\"")).unwrap();
        let got = |v: Vec<Box<RawValue>>| v.iter().map(|e| e.get().to_string()).collect::<Vec<_>>();
        let b = Batches::new(Duration::from_secs(60), 12); // 3 entries of 4 bytes, with their commas
        b.add("logs", vec![raw("1"), raw("2"), raw("3"), raw("4")]);
        let taken = b.take("logs");
        assert_eq!(got(taken.clone()), ["\"2\"", "\"3\"", "\"4\""], "1 went");
        b.add("logs", vec![raw("5")]);
        b.keep("logs", taken); // core couldn't take them: back in front of 5, and the oldest go
        assert_eq!(got(b.take("logs")), ["\"3\"", "\"4\"", "\"5\""]);
        assert!(b.take("logs").is_empty() && b.take("metrics").is_empty());
    }
}
