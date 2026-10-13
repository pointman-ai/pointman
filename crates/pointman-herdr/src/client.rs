//! The client: one connection per request (herdr answers once and closes), so any number can be
//! in flight at once, each matched to its answer by id.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tracing::debug;

use crate::error::{Error, Result};
use crate::events::{Event, EventStream, Subscription, Watch};
use crate::frame::{encode_request, Frame, FrameReader};
use crate::socket::SocketTarget;
use crate::types::*;

/// The protocol this client speaks.
pub const PROTOCOL: u32 = 22;

/// The oldest herdr this client accepts.
pub const MIN_VERSION: (u64, u64, u64) = (0, 9, 0);

#[derive(Debug, Clone)]
pub struct ClientOptions {
    /// Deadline for a plain request (not a wait). None: no deadline.
    pub call_timeout: Option<Duration>,
    /// Added to herdr's own `timeout_ms` on waits, so herdr's `timeout` error wins the race.
    pub wait_margin: Duration,
    /// The protocol to require at connect.
    pub protocol: u32,
    /// The oldest herdr version to accept.
    pub min_version: (u64, u64, u64),
}

impl Default for ClientOptions {
    fn default() -> Self {
        ClientOptions {
            call_timeout: Some(Duration::from_secs(30)),
            wait_margin: Duration::from_secs(5),
            protocol: PROTOCOL,
            min_version: MIN_VERSION,
        }
    }
}

/// A herdr server, by socket. Cheap to clone; every call opens its own connection.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

struct Inner {
    target: SocketTarget,
    path: PathBuf,
    options: ClientOptions,
    server: Mutex<Option<Pong>>,
    id_prefix: String,
    next_id: AtomicU64,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").field("target", &self.inner.target).field("path", &self.inner.path).finish()
    }
}

impl Client {
    /// Resolve the socket, `ping`, and refuse a server that isn't protocol 22 and 0.9.0 or newer.
    pub async fn connect(target: SocketTarget) -> Result<Client> {
        Client::connect_with(target, ClientOptions::default()).await
    }

    pub async fn connect_with(target: SocketTarget, options: ClientOptions) -> Result<Client> {
        let client = Client::unchecked(target, options)?;
        let pong = client.ping().await?;
        client.check_compatible(&pong)?;
        Ok(client)
    }

    /// Keep trying to connect until `deadline` passes, for a server that's starting (or coming
    /// back from a restart). An incompatible server fails at once.
    pub async fn connect_when_ready(target: SocketTarget, options: ClientOptions, within: Duration) -> Result<Client> {
        let deadline = Instant::now() + within;
        let mut pause = Duration::from_millis(20);
        loop {
            match Client::connect_with(target.clone(), options.clone()).await {
                Err(e) if e.is_disconnect() && Instant::now() + pause < deadline => {
                    tokio::time::sleep(pause).await;
                    pause = (pause * 2).min(Duration::from_millis(500));
                }
                other => return other,
            }
        }
    }

    /// A client that hasn't talked to the server yet (no ping, no protocol check).
    pub fn unchecked(target: SocketTarget, options: ClientOptions) -> Result<Client> {
        let path = target.resolve()?;
        Ok(Client {
            inner: Arc::new(Inner {
                target,
                path,
                options,
                server: Mutex::new(None),
                id_prefix: format!("mb-{}-", std::process::id()),
                next_id: AtomicU64::new(1),
            }),
        })
    }

    pub fn target(&self) -> &SocketTarget {
        &self.inner.target
    }

    pub fn socket_path(&self) -> &Path {
        &self.inner.path
    }

    /// The last `ping` answer (from connect, or the last `ping` call).
    pub fn server(&self) -> Option<Pong> {
        self.inner.server.lock().map(|s| s.clone()).unwrap_or(None)
    }

    /// Err(Incompatible) unless the server speaks our protocol and is new enough.
    pub fn check_compatible(&self, pong: &Pong) -> Result<()> {
        let opts = &self.inner.options;
        let new_enough = parse_version(&pong.version).is_some_and(|v| v >= opts.min_version);
        if pong.protocol == opts.protocol && new_enough {
            return Ok(());
        }
        let (a, b, c) = opts.min_version;
        Err(Error::Incompatible {
            version: pong.version.clone(),
            protocol: pong.protocol,
            needed: opts.protocol,
            min_version: format!("{a}.{b}.{c}"),
        })
    }

    pub(crate) fn next_id(&self) -> String {
        format!("{}{}", self.inner.id_prefix, self.inner.next_id.fetch_add(1, Ordering::Relaxed))
    }

    /// Connect and write one request; the stream is left open for its answer.
    pub(crate) async fn send_request<P: Serialize + ?Sized>(
        &self,
        id: &str,
        method: &str,
        params: &P,
    ) -> Result<UnixStream> {
        let line = encode_request(id, method, params)?;
        let mut stream = UnixStream::connect(&self.inner.path)
            .await
            .map_err(|source| Error::Unavailable { path: self.inner.path.clone(), source })?;
        stream.write_all(&line).await.map_err(|e| io_error(method, e))?;
        Ok(stream)
    }

    async fn round_trip<P: Serialize + ?Sized>(&self, method: &str, params: &P) -> Result<Value> {
        let id = self.next_id();
        let started = Instant::now();
        let stream = self.send_request(&id, method, params).await?;
        let mut reader = FrameReader::new(stream);
        let frame = reader.next_frame().await.map_err(|e| match e {
            Error::Io(io) => io_error(method, io),
            other => other,
        })?;
        debug!(%method, %id, elapsed_us = started.elapsed().as_micros() as u64, "herdr call");
        match frame {
            Some(Frame::Response { id: rid, result }) if rid == id => Ok(result),
            Some(Frame::Response { id: rid, .. }) => {
                Err(Error::Protocol(format!("{method}: answer for {rid:?} on request {id:?}")))
            }
            // herdr answers "" when it couldn't read the request's id.
            Some(Frame::Error { id: rid, error }) if rid == id || rid.is_empty() => {
                Err(Error::Server { method: method.to_string(), code: error.code, message: error.message })
            }
            Some(Frame::Error { id: rid, .. }) => {
                Err(Error::Protocol(format!("{method}: error for {rid:?} on request {id:?}")))
            }
            Some(Frame::Event(f)) => Err(Error::Protocol(format!("{method}: event {} instead of an answer", f.event))),
            None => Err(Error::Disconnected { method: method.to_string() }),
        }
    }

    async fn call_inner<P: Serialize + ?Sized>(
        &self,
        method: &str,
        params: &P,
        timeout: Option<Duration>,
    ) -> Result<Value> {
        match timeout {
            Some(after) => tokio::time::timeout(after, self.round_trip(method, params))
                .await
                .map_err(|_| Error::Timeout { method: method.to_string(), after })?,
            None => self.round_trip(method, params).await,
        }
    }

    /// Any method: `params` as herdr wants them (`{}` when empty), the `result` object back
    /// (with its `type`). Uses the plain-call deadline.
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        self.call_inner(method, &params, self.inner.options.call_timeout).await
    }

    /// Any method, with its own deadline (None: none).
    pub async fn call_with_timeout(&self, method: &str, params: Value, timeout: Option<Duration>) -> Result<Value> {
        self.call_inner(method, &params, timeout).await
    }

    async fn request<P: Serialize + ?Sized, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        expect: &str,
        timeout: Option<Duration>,
    ) -> Result<R> {
        decode(method, expect, self.call_inner(method, params, timeout).await?)
    }

    async fn plain<P: Serialize + ?Sized, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        expect: &str,
    ) -> Result<R> {
        self.request(method, params, expect, self.inner.options.call_timeout).await
    }

    async fn ok<P: Serialize + ?Sized>(&self, method: &str, params: &P) -> Result<()> {
        self.plain::<P, Value>(method, params, "ok").await.map(drop)
    }

    /// A wait's client deadline: herdr's own plus the margin; none if herdr's is none.
    fn wait_deadline(&self, server_ms: Option<u64>) -> Option<Duration> {
        server_ms.map(|ms| Duration::from_millis(ms) + self.inner.options.wait_margin)
    }

    // -----------------------------------------------------------------------------------------
    // Server and session

    /// `ping`: version, protocol and capabilities. Also refreshes [`Client::server`].
    pub async fn ping(&self) -> Result<Pong> {
        let pong: Pong = self.plain("ping", &json!({}), "pong").await?;
        if let Ok(mut server) = self.inner.server.lock() {
            *server = Some(pong.clone());
        }
        Ok(pong)
    }

    /// `session.snapshot`: everything, to (re)build a cache. Subscribe first, then read this.
    pub async fn session_snapshot(&self) -> Result<SessionSnapshot> {
        let r: SnapshotField = self.plain("session.snapshot", &json!({}), "session_snapshot").await?;
        Ok(r.snapshot)
    }

    /// `server.live_handoff`: the server hands its live panes to a new server process and exits.
    /// Every open connection (subscriptions, waits) closes without an answer. Experimental in
    /// herdr.
    pub async fn server_live_handoff(&self, params: &LiveHandoff) -> Result<()> {
        self.request::<_, Value>("server.live_handoff", params, "ok", Some(Duration::from_secs(60))).await.map(drop)
    }

    /// `server.stop`: stops the server and every process in its panes. For tests and shutdown of
    /// a session the node owns; never for someone else's session.
    pub async fn server_stop(&self) -> Result<()> {
        match self.call_inner("server.stop", &json!({}), self.inner.options.call_timeout).await {
            Ok(_) | Err(Error::Disconnected { .. }) => Ok(()),
            Err(e) => Err(e),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Workspaces and tabs

    pub async fn workspace_create(&self, params: &WorkspaceCreate) -> Result<WorkspaceCreated> {
        self.plain("workspace.create", params, "workspace_created").await
    }

    pub async fn workspace_list(&self) -> Result<Vec<WorkspaceInfo>> {
        let r: Workspaces = self.plain("workspace.list", &json!({}), "workspace_list").await?;
        Ok(r.workspaces)
    }

    pub async fn workspace_get(&self, workspace_id: &str) -> Result<WorkspaceInfo> {
        let r: WorkspaceField =
            self.plain("workspace.get", &json!({ "workspace_id": workspace_id }), "workspace_info").await?;
        Ok(r.workspace)
    }

    /// Closes the workspace and every pane in it.
    pub async fn workspace_close(&self, workspace_id: &str) -> Result<()> {
        self.ok("workspace.close", &json!({ "workspace_id": workspace_id })).await
    }

    pub async fn tab_create(&self, params: &TabCreate) -> Result<TabCreated> {
        self.plain("tab.create", params, "tab_created").await
    }

    /// Tabs in one workspace, or all with None.
    pub async fn tab_list(&self, workspace_id: Option<&str>) -> Result<Vec<TabInfo>> {
        let r: Tabs = self.plain("tab.list", &json!({ "workspace_id": workspace_id }), "tab_list").await?;
        Ok(r.tabs)
    }

    pub async fn tab_close(&self, tab_id: &str) -> Result<()> {
        self.ok("tab.close", &json!({ "tab_id": tab_id })).await
    }

    // -----------------------------------------------------------------------------------------
    // Panes

    /// `pane.split`: a new shell pane. Name `target_pane_id`, or herdr splits the focused pane.
    pub async fn pane_split(&self, params: &PaneSplit) -> Result<PaneInfo> {
        let r: PaneField = self.plain("pane.split", params, "pane_info").await?;
        Ok(r.pane)
    }

    /// Panes in one workspace, or all with None.
    pub async fn pane_list(&self, workspace_id: Option<&str>) -> Result<Vec<PaneInfo>> {
        let r: Panes = self.plain("pane.list", &json!({ "workspace_id": workspace_id }), "pane_list").await?;
        Ok(r.panes)
    }

    pub async fn pane_get(&self, pane_id: &str) -> Result<PaneInfo> {
        let r: PaneField = self.plain("pane.get", &json!({ "pane_id": pane_id }), "pane_info").await?;
        Ok(r.pane)
    }

    pub async fn pane_read(&self, params: &PaneRead) -> Result<PaneReadResult> {
        let r: ReadField = self.plain("pane.read", params, "pane_read").await?;
        Ok(r.read)
    }

    /// Types `text` as it is (no Enter; a `\n` in it is typed as a newline).
    pub async fn pane_send_text(&self, pane_id: &str, text: &str) -> Result<()> {
        self.ok("pane.send_text", &json!({ "pane_id": pane_id, "text": text })).await
    }

    /// Key combos: `enter`, `esc`, `ctrl+c`, `shift+tab`, `f1`, `minus`, plain characters.
    pub async fn pane_send_keys(&self, pane_id: &str, keys: &[&str]) -> Result<()> {
        self.ok("pane.send_keys", &json!({ "pane_id": pane_id, "keys": keys })).await
    }

    /// Text then keys, in one request.
    pub async fn pane_send_input(&self, pane_id: &str, text: &str, keys: &[&str]) -> Result<()> {
        self.ok("pane.send_input", &json!({ "pane_id": pane_id, "text": text, "keys": keys })).await
    }

    /// A command line and Enter, in one request (the CLI's `pane run`).
    pub async fn pane_run(&self, pane_id: &str, command: &str) -> Result<()> {
        self.pane_send_input(pane_id, command, &["enter"]).await
    }

    pub async fn pane_close(&self, pane_id: &str) -> Result<()> {
        self.ok("pane.close", &json!({ "pane_id": pane_id })).await
    }

    /// Waits server-side until the pane's output matches (output already there matches too).
    /// herdr answers `timeout` when `timeout_ms` runs out.
    pub async fn pane_wait_for_output(&self, params: &PaneWaitForOutput) -> Result<OutputMatched> {
        let deadline = self.wait_deadline(params.timeout_ms);
        self.request("pane.wait_for_output", params, "output_matched", deadline).await
    }

    /// Sets (or with None clears) the pane's label.
    pub async fn pane_rename(&self, pane_id: &str, label: Option<&str>) -> Result<PaneInfo> {
        let r: PaneField =
            self.plain("pane.rename", &json!({ "pane_id": pane_id, "label": label }), "pane_info").await?;
        Ok(r.pane)
    }

    /// What a `SessionStart` hook sends. See [`ReportAgentSession`] for which sources are kept.
    pub async fn pane_report_agent_session(&self, params: &ReportAgentSession) -> Result<()> {
        self.ok("pane.report_agent_session", params).await
    }

    /// The pane's shell pid and foreground processes (pid, name, argv, cwd).
    pub async fn pane_process_info(&self, pane_id: &str) -> Result<PaneProcessInfo> {
        let r: ProcessField =
            self.plain("pane.process_info", &json!({ "pane_id": pane_id }), "pane_process_info").await?;
        Ok(r.process_info)
    }

    // -----------------------------------------------------------------------------------------
    // Agents

    pub async fn agent_list(&self) -> Result<Vec<AgentInfo>> {
        let r: Agents = self.plain("agent.list", &json!({}), "agent_list").await?;
        Ok(r.agents)
    }

    /// `target`: a live agent name or the pane id hosting it.
    pub async fn agent_get(&self, target: &str) -> Result<AgentInfo> {
        let r: AgentField = self.plain("agent.get", &json!({ "target": target }), "agent_info").await?;
        Ok(r.agent)
    }

    pub async fn agent_read(&self, params: &AgentRead) -> Result<PaneReadResult> {
        let r: ReadField = self.plain("agent.read", params, "pane_read").await?;
        Ok(r.read)
    }

    /// Names the agent in a pane (`[a-z][a-z0-9_-]{0,31}`, unique among live agents), or clears
    /// its name with None.
    pub async fn agent_rename(&self, target: &str, name: Option<&str>) -> Result<AgentInfo> {
        let r: AgentField =
            self.plain("agent.rename", &json!({ "target": target, "name": name }), "agent_info").await?;
        Ok(r.agent)
    }

    /// Starts an agent CLI in a pane at a shell prompt. Waits for it to be ready (herdr's
    /// `timeout_ms`, default 30 s, plus the margin).
    pub async fn agent_start(&self, params: &AgentStart) -> Result<AgentStarted> {
        let deadline = self.wait_deadline(Some(params.timeout_ms.unwrap_or(30_000)));
        self.request("agent.start", params, "agent_started", deadline).await
    }

    /// Types a prompt into an agent herdr started or recognises. See [`AgentPrompt`].
    pub async fn agent_prompt(&self, params: &AgentPrompt) -> Result<AgentInfo> {
        let deadline = match &params.wait {
            Some(wait) => self.wait_deadline(wait.timeout_ms),
            None => self.inner.options.call_timeout,
        };
        let r: AgentField = self.request("agent.prompt", params, "agent_prompted", deadline).await?;
        Ok(r.agent)
    }

    /// Waits server-side for the agent's state; answers with the agent at that state.
    pub async fn agent_wait(&self, params: &AgentWait) -> Result<AgentInfo> {
        let deadline = self.wait_deadline(params.timeout_ms);
        let r: AgentField = self.request("agent.wait", params, "agent_info", deadline).await?;
        Ok(r.agent)
    }

    /// How herdr classified the agent's screen (rule, evidence, skip reasons), as herdr sends it.
    pub async fn agent_explain(&self, target: &str) -> Result<Value> {
        let r: Explain = self.plain("agent.explain", &json!({ "target": target }), "agent_explain").await?;
        Ok(r.explain)
    }

    /// Keys to an agent's UI (`enter` to confirm a dialog, `esc`, `ctrl+c`).
    pub async fn agent_send_keys(&self, target: &str, keys: &[&str]) -> Result<()> {
        self.ok("agent.send_keys", &json!({ "target": target, "keys": keys })).await
    }

    // -----------------------------------------------------------------------------------------
    // Events

    /// `events.subscribe` on its own connection. Ends with a `Disconnected` notice.
    pub async fn subscribe(&self, subscriptions: &[Subscription]) -> Result<EventStream> {
        EventStream::open(self, subscriptions).await
    }

    /// A subscription that reconnects whenever herdr goes away (restart, handoff) and tells you
    /// each time it's back, so you can reread `session.snapshot`.
    pub fn watch(&self, subscriptions: Vec<Subscription>) -> Watch {
        Watch::new(self.clone(), subscriptions)
    }

    /// `events.wait`: one matching event, server-side.
    pub async fn events_wait(&self, matcher: &EventMatch, timeout_ms: Option<u64>) -> Result<Event> {
        #[derive(Serialize)]
        struct Params<'a> {
            match_event: &'a EventMatch,
            #[serde(skip_serializing_if = "Option::is_none")]
            timeout_ms: Option<u64>,
        }
        let deadline = self.wait_deadline(timeout_ms);
        let r: WaitMatched =
            self.request("events.wait", &Params { match_event: matcher, timeout_ms }, "wait_matched", deadline).await?;
        Ok(Event::from_frame(r.event))
    }
}

fn io_error(method: &str, e: std::io::Error) -> Error {
    use std::io::ErrorKind::*;
    match e.kind() {
        BrokenPipe | ConnectionReset | ConnectionAborted | UnexpectedEof => {
            Error::Disconnected { method: method.to_string() }
        }
        _ => Error::Io(e),
    }
}

/// Check `result.type` and decode the rest.
pub(crate) fn decode<R: DeserializeOwned>(method: &str, expect: &str, result: Value) -> Result<R> {
    let Value::Object(mut obj) = result else {
        return Err(Error::Protocol(format!("{method}: result isn't an object")));
    };
    let ty = obj.remove("type");
    match ty.as_ref().and_then(Value::as_str) {
        Some(t) if t == expect => {}
        other => return Err(Error::Protocol(format!("{method}: result type {other:?}, expected {expect:?}"))),
    }
    serde_json::from_value(Value::Object(obj)).map_err(|e| Error::Protocol(format!("{method}: {e}")))
}

/// `"0.9.0"`, `"v0.9.3"`, `"0.10.0-preview.1"` → numbers.
pub(crate) fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let core = version.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>());
    let major = parts.next()?.ok()?;
    let minor = parts.next().unwrap_or(Ok(0)).ok()?;
    let patch = parts.next().unwrap_or(Ok(0)).ok()?;
    Some((major, minor, patch))
}

/// Whether a herdr of this version (`herdr --version`'s number) is one this client speaks to: MIN_VERSION or
/// newer. One that can't be read isn't.
pub fn new_enough(version: &str) -> bool {
    parse_version(version).is_some_and(|v| v >= MIN_VERSION)
}

// Result shapes (`type` is checked and removed before these are decoded).

#[derive(Deserialize)]
struct SnapshotField {
    snapshot: SessionSnapshot,
}

#[derive(Deserialize)]
struct Workspaces {
    workspaces: Vec<WorkspaceInfo>,
}

#[derive(Deserialize)]
struct WorkspaceField {
    workspace: WorkspaceInfo,
}

#[derive(Deserialize)]
struct Tabs {
    tabs: Vec<TabInfo>,
}

#[derive(Deserialize)]
struct Panes {
    panes: Vec<PaneInfo>,
}

#[derive(Deserialize)]
struct PaneField {
    pane: PaneInfo,
}

#[derive(Deserialize)]
struct ReadField {
    read: PaneReadResult,
}

#[derive(Deserialize)]
struct ProcessField {
    process_info: PaneProcessInfo,
}

#[derive(Deserialize)]
struct Agents {
    agents: Vec<AgentInfo>,
}

#[derive(Deserialize)]
struct AgentField {
    agent: AgentInfo,
}

#[derive(Deserialize)]
struct Explain {
    explain: Value,
}

#[derive(Deserialize)]
struct WaitMatched {
    event: crate::frame::EventFrame,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("0.9.0"), Some((0, 9, 0)));
        assert_eq!(parse_version("v0.9.3"), Some((0, 9, 3)));
        assert_eq!(parse_version("0.10.0-preview.1"), Some((0, 10, 0)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0)));
        assert_eq!(parse_version("nope"), None);
        assert!(parse_version("0.10.0").unwrap() > MIN_VERSION);
        assert!(new_enough("0.9.0") && new_enough("0.9.3") && new_enough("0.10.0"));
        assert!(!new_enough("0.8.2") && !new_enough("nope"));
    }

    #[test]
    fn decode_checks_the_type() {
        let ok: Value = decode("x", "ok", json!({"type": "ok"})).unwrap();
        assert_eq!(ok, json!({}));
        assert!(matches!(decode::<Value>("x", "ok", json!({"type": "pong"})), Err(Error::Protocol(_))));
        assert!(matches!(decode::<Value>("x", "ok", json!([1])), Err(Error::Protocol(_))));
    }
}
