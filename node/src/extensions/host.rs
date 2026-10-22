//! One extension's process (docs/dev/extensions.md, "Running an extension"): started, spoken to in
//! JSON-RPC over stdio, and started again if it dies. The same protocol as the Python node's
//! extensions/host.py, so the same extensions run on either node.
//!
//! - **Node to extension:** `initialize`, `command.start`, `command.cancel`, `settings.changed`,
//!   `shutdown`, and an extension's own methods (`session.prepare`, `credentials.sign_in`, …).
//! - **Extension to node:** notifications `progress`, `output`, `done`, `failed` (a command's),
//!   `checkpoint` and `event` (an event its `[[events]]` gives a `key` is kept per that key, for the node's socket
//!   alone: [`Host::latest_event`]); requests the node answers (`secret.get`, `secret.list`, `files.publish`,
//!   `files.put`, `files.list`, `files.get`, `core.call`) through [`NodeMethods`], which checks the extension's
//!   permissions first.
//! - **Panes** (docs/dev/panes.md): `pane.open` and `pane.input` are requests, `pane.context` and
//!   `pane.close` notifications; the extension's `pane.set`, `pane.patch`, `pane.title` and
//!   `pane.closed` go, in the order it sent them, to whoever watches that pane ([`Host::watch_pane`]). A video
//!   pane's `pane.frame`s go to its slot ([`Host::watch_video`]), the newest in place of one not yet taken,
//!   and its `pane.audio` in order, so neither holds up what the extension says after them (docs/dev/video.md).
//!   A call pane's `pane.audio`, `pane.flush` and `pane.event` are sealed onto its paths here, as they're read
//!   ([`Host::watch_call`]), so a barge-in's flush drops only the sound sent before it (docs/dev/call.md).
//! - **It never holds a token:** its environment is a short list (ENV_KEEP) plus what its manifest
//!   is given, and files reach core through the node.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, watch};
use tracing::{debug, info, warn};

use super::manifest::Manifest;
use super::pyenv;
use crate::call::Call;
use crate::video::Video;

/// The protocol both nodes speak to extensions.
pub const PROTOCOL: u64 = 1;

/// What an extension's process inherits from the node: never the board's tokens.
const ENV_KEEP: &[&str] = &["PATH", "HOME", "USER", "LANG", "LC_ALL", "TMPDIR", "PYTHONUTF8"];

const LOG_MAX: u64 = 5 << 20;

/// Why a call to an extension didn't give an answer.
#[derive(Debug, Clone)]
pub struct HostError {
    pub message: String,
    /// worth asking again: it wasn't running, or stopped mid-way
    pub retry: bool,
    pub cancelled: bool,
    /// what a command's `failed` said it was, a short word a caller can branch on (`stale`, `not_found`;
    /// docs/dev/review.md, "Errors"): the node's socket passes it on
    pub code: Option<String>,
}

impl HostError {
    pub fn new(message: impl Into<String>) -> Self {
        HostError { message: message.into(), retry: false, cancelled: false, code: None }
    }
    fn retry(message: impl Into<String>) -> Self {
        HostError { message: message.into(), retry: true, cancelled: false, code: None }
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// A `failed`'s `code` the node passes on: a short word, lowercase letters, digits and `_`, at most 32 characters.
fn is_code(c: &str) -> bool {
    (1..=32).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// What the node answers when an extension asks it something: given the manifest, so each answer
/// can check the extension's permissions.
pub trait NodeMethods: Send + Sync {
    fn answer<'a>(
        &'a self,
        manifest: &'a Manifest,
        method: &'a str,
        params: Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value, String>> + Send + 'a>>;
}

/// A file a command made: published by the node when it's the main one (host.py's Output).
#[derive(Debug, Clone)]
pub struct Output {
    pub path: PathBuf,
    pub kind: String,
    pub role: String,
    pub meta: Value,
}

/// A finished command: its outputs and what it answered.
#[derive(Debug, Clone, Default)]
pub struct Finished {
    pub outputs: Vec<Output>,
    pub result: Value,
}

/// What an open pane hears from its extension: its notifications and the answer to its `pane.open`
/// in the order it sent them, then the process stopping, if it does.
#[derive(Debug)]
pub enum PaneNote {
    /// `pane.set`, `pane.patch`, `pane.title` or `pane.closed`, and its params
    Note(String, Value),
    /// The answer to a request asked with [`Host::ask_pane`]
    Answer(Result<Value, HostError>),
    Stopped(String),
}

/// What a pane holds of its extension's notifications, at most. Past that the extension's output isn't
/// read until the pane takes one, so a flood waits in the extension (shipwright, 5179 [5294]).
pub const PANE_NOTES: usize = 16;

/// Who waits for a request's answer: a task ([`Host::answer`]), or a pane ([`Host::ask_pane`]).
enum Waiter {
    Task(oneshot::Sender<Result<Value, HostError>>),
    Pane(String),
}

/// A request sent and not yet answered ([`Host::ask`]).
pub struct Asked {
    id: u64,
    method: String,
    rx: oneshot::Receiver<Result<Value, HostError>>,
}

/// What a running command hears from the extension.
enum RunMsg {
    Progress(Option<f64>, Option<String>, Value),
    Output(Output),
    Done(Value),
    Failed(HostError),
}

struct Inner {
    state: &'static str,
    error: Option<String>,
    events: Map<String, Value>,
    /// the latest of each keyed event (`[[events]]` with a `key`), by name and key value, with when it came (to let
    /// the oldest go past [`KEYED_KEPT`])
    keyed: HashMap<(String, String), (u64, Value)>,
    tx: Option<mpsc::UnboundedSender<String>>,
    pending: HashMap<u64, Waiter>,
    runs: HashMap<String, mpsc::UnboundedSender<RunMsg>>,
    panes: HashMap<String, mpsc::Sender<PaneNote>>,
    /// video panes, for their frames and sound
    videos: HashMap<String, Arc<Video>>,
    /// call panes, for their sound and events
    calls: HashMap<String, Arc<Call>>,
    pid: Option<u32>,
    /// why it's kept from starting (its config.toml is wrong, MB-383)
    held: Option<String>,
}

/// How the process is started: what `initialize` says, and where Python extensions find Python.
#[derive(Clone)]
pub struct Launch {
    pub node: String,
    pub machine: String,
    /// what its config.toml sets (settings.rs, MB-383)
    pub settings: Value,
    /// its own folder for settings, config.toml in it (`~/.config/pointman/extensions/<id>`)
    pub config_dir: PathBuf,
    /// folders it may read and write beyond its own (the dailies folder, agents' folders)
    pub roots: Vec<PathBuf>,
    pub env: Vec<(String, String)>,
    /// the Python that runs `runtime = "python3.x"` extensions in place of uv's for each (tests), and the
    /// SDK they import
    pub python: Option<PathBuf>,
    pub sdk: Option<PathBuf>,
    /// uv, which gives a Python extension its Python (pyenv.rs), or why the node hasn't one (uv.rs)
    pub uv: crate::uv::Uv,
}

pub struct Host {
    pub id: String,
    pub root: PathBuf,
    pub manifest: Manifest,
    pub state_dir: PathBuf,
    pub work_dir: PathBuf,
    launch: Launch,
    methods: Arc<dyn NodeMethods>,
    inner: Mutex<Inner>,
    ids: AtomicU64,
    ready: watch::Sender<bool>,
    stop: watch::Sender<bool>,
    /// the event changes the node reports at once (an account moved): sent here
    on_event: Option<mpsc::UnboundedSender<(String, String)>>,
    /// how many events it has sent: `ext.wait` looks again at each ([`Host::events_seen`])
    seen: watch::Sender<u64>,
}

/// At most this many keyed events kept per extension, the oldest let go first: a review's `review.changed` is a few
/// bytes, and a review nobody has touched in that many changes is asked for again (`ext.wait` with nothing kept
/// answers `data: null` at its timeout).
const KEYED_KEPT: usize = 4096;

impl Host {
    pub fn new(
        root: PathBuf,
        manifest: Manifest,
        extensions_state: &Path,
        launch: Launch,
        methods: Arc<dyn NodeMethods>,
        on_event: Option<mpsc::UnboundedSender<(String, String)>>,
    ) -> Arc<Host> {
        let id = manifest.id().to_string();
        let state_dir = extensions_state.join(&id);
        let work_dir = state_dir.join("work");
        Arc::new(Host {
            id,
            root,
            manifest,
            state_dir,
            work_dir,
            launch,
            methods,
            inner: Mutex::new(Inner {
                state: "off",
                error: None,
                events: Map::new(),
                keyed: HashMap::new(),
                tx: None,
                pending: HashMap::new(),
                runs: HashMap::new(),
                panes: HashMap::new(),
                videos: HashMap::new(),
                calls: HashMap::new(),
                pid: None,
                held: None,
            }),
            ids: AtomicU64::new(1),
            ready: watch::channel(false).0,
            stop: watch::channel(false).0,
            on_event,
            seen: watch::channel(0).0,
        })
    }

    pub fn state(&self) -> &'static str {
        self.inner.lock().unwrap().state
    }

    pub fn error(&self) -> Option<String> {
        self.inner.lock().unwrap().error.clone()
    }

    /// Kept from starting, for `why` (its settings are wrong): it reports `failed` with that, and
    /// [`Host::start`] isn't called.
    pub fn hold(&self, why: String) {
        let mut i = self.inner.lock().unwrap();
        i.state = "failed";
        i.error = Some(why.clone());
        i.held = Some(why);
    }

    /// Why it's kept from starting, if it is.
    pub fn held(&self) -> Option<String> {
        self.inner.lock().unwrap().held.clone()
    }

    /// Whether its latest status (event `<id>.status`) says `field` is true: a command's `ready_when`.
    pub fn says(&self, field: &str) -> bool {
        let i = self.inner.lock().unwrap();
        i.events.get(&format!("{}.status", self.id)).and_then(|s| s.get(field)).and_then(Value::as_bool) == Some(true)
    }

    /// The latest event of that name it sent: by `key`'s value for one its `[[events]]` gives a key, else the one
    /// per name core also hears of. None before the first.
    pub fn latest_event(&self, name: &str, key: Option<&str>) -> Option<Value> {
        let i = self.inner.lock().unwrap();
        match key {
            Some(k) => i.keyed.get(&(name.to_string(), k.to_string())).map(|(_, v)| v.clone()),
            None => i.events.get(name).cloned(),
        }
    }

    /// Changes each time it sends an event, so `ext.wait` looks again ([`Host::latest_event`]).
    pub fn events_seen(&self) -> watch::Receiver<u64> {
        self.seen.subscribe()
    }

    /// What the node reports for it, in its heartbeat and under the machine in the apps.
    pub fn status(&self) -> Value {
        let i = self.inner.lock().unwrap();
        json!({"id": self.id, "version": self.manifest.version(), "state": i.state, "error": i.error,
               "events": i.events})
    }

    // ------------------------------------------------------------ the process

    /// The Python it runs on, when it's a Python extension: the node's own for tests, else uv's for it
    /// (its own environment from its lockfile, or the Python of its version: pyenv.rs), worked out on a
    /// blocking thread, as a sync downloads packages.
    async fn python(&self) -> Result<Option<PathBuf>, HostError> {
        let Some(run) = self.manifest.run.as_ref().filter(|r| r.runtime.starts_with("python")) else {
            return Ok(None);
        };
        if self.manifest.binary() {
            return Ok(None);
        }
        if let Some(python) = &self.launch.python {
            return Ok(Some(python.clone()));
        }
        let uv = self.launch.uv.get().map_err(|why| {
            HostError::new(format!("{} runs on Python, which this node gets from uv, and it hasn't uv: {why}", self.id))
        })?;
        let (runtime, root, env_dir, scratch) =
            (run.runtime.clone(), self.root.clone(), self.state_dir.join("venv"), self.state_dir.clone());
        let started = Instant::now();
        let got = tokio::task::spawn_blocking(move || pyenv::python_for(&uv, &runtime, &root, &env_dir, &scratch))
            .await
            .map_err(|e| HostError::new(format!("{}'s Python: {e}", self.id)))?;
        let (python, synced) = got.map_err(|e| HostError::new(format!("{}'s Python: {e}", self.id)))?;
        if synced {
            info!(
                "extension {}: its environment made from its uv.lock in {:.1} s",
                self.id,
                started.elapsed().as_secs_f64()
            );
        }
        Ok(Some(python))
    }

    fn argv(&self, python: Option<&Path>) -> Result<Vec<String>, HostError> {
        let run = self.manifest.run.as_ref().ok_or_else(|| HostError::new(format!("{} has no process", self.id)))?;
        let mut argv = run.command.clone();
        if argv.is_empty() {
            return Err(HostError::new(format!("{}'s run.command is empty", self.id)));
        }
        if self.manifest.binary() {
            // bin/<id>, the package's own build, never one on PATH
            argv[0] = self.root.join(&argv[0]).to_string_lossy().into_owned();
        } else if run.runtime.starts_with("python") && (argv[0] == "python" || argv[0] == "python3") {
            let py = python.ok_or_else(|| {
                HostError::new(format!("{} runs on Python, and this node hasn't one for extensions", self.id))
            })?;
            argv[0] = py.to_string_lossy().into_owned();
        }
        Ok(argv)
    }

    fn env(&self) -> Vec<(String, String)> {
        let mut env: Vec<(String, String)> =
            ENV_KEEP.iter().filter_map(|k| std::env::var(k).ok().map(|v| (k.to_string(), v))).collect();
        env.push(("PYTHONUNBUFFERED".into(), "1".into()));
        env.push(("PYTHONNOUSERSITE".into(), "1".into())); // only its own packages, not the user's
        let mut path = vec![self.root.to_string_lossy().into_owned()];
        if let Some(sdk) = &self.launch.sdk {
            path.push(sdk.to_string_lossy().into_owned());
        }
        env.push(("PYTHONPATH".into(), path.join(":")));
        env.extend(self.launch.env.iter().cloned());
        env
    }

    fn log_file(&self) -> std::io::Result<std::fs::File> {
        let path = self.state_dir.join("extension.log");
        if std::fs::metadata(&path).map(|m| m.len() > LOG_MAX).unwrap_or(false) {
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
        std::fs::OpenOptions::new().create(true).append(true).open(path)
    }

    /// Start it, and keep it running until [`Host::stop`].
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move { me.supervise().await });
    }

    pub async fn wait_ready(&self, timeout: Duration) -> bool {
        let mut rx = self.ready.subscribe();
        tokio::time::timeout(timeout, rx.wait_for(|r| *r)).await.is_ok_and(|r| r.is_ok())
    }

    /// Ready, or given up on: false as soon as it fails once, not after every retry (extensions.py's
    /// `_ready`).
    pub async fn started(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        loop {
            if self.wait_ready(Duration::from_millis(200)).await {
                return true;
            }
            if self.error().is_some() || Instant::now() > end {
                return false;
            }
        }
    }

    async fn supervise(self: Arc<Self>) {
        let mut delay = Duration::from_secs(1);
        let mut stop = self.stop.subscribe();
        loop {
            if *stop.borrow() {
                break;
            }
            let started = Instant::now();
            let error = match self.spawn().await {
                Ok(mut child) => {
                    tokio::select! {
                        status = child.wait() => match status {
                            Ok(s) => format!("exited with {s}"),
                            Err(e) => format!("waiting on it: {e}"),
                        },
                        _ = async { let _ = stop.wait_for(|s| *s).await; } => {
                            self.shut(&mut child).await;
                            break;
                        }
                    }
                }
                Err(e) => e.message,
            };
            self.ready.send_replace(false);
            self.fail_all(HostError::retry(format!("{} stopped: {error}", self.id)));
            {
                let mut i = self.inner.lock().unwrap();
                i.state = "failed";
                i.error = Some(error.clone());
                i.tx = None;
                i.pid = None;
            }
            warn!("extension {} stopped ({error}); starting it again in {} s", self.id, delay.as_secs());
            delay = if started.elapsed() > Duration::from_secs(60) {
                Duration::from_secs(1)
            } else {
                (delay * 2).min(Duration::from_secs(60))
            };
            tokio::select! {
                _ = tokio::time::sleep(delay) => {}
                _ = async { let _ = stop.wait_for(|s| *s).await; } => break,
            }
        }
        self.ready.send_replace(false);
        self.fail_all(HostError::retry(format!("{} was stopped", self.id)));
        let mut i = self.inner.lock().unwrap();
        i.state = "off";
        i.tx = None;
        i.pid = None;
    }

    async fn spawn(self: &Arc<Self>) -> Result<tokio::process::Child, HostError> {
        self.inner.lock().unwrap().state = "starting";
        std::fs::create_dir_all(&self.work_dir).map_err(|e| HostError::new(format!("its state folder: {e}")))?;
        let python = self.python().await?;
        let argv = self.argv(python.as_deref())?;
        let log = self.log_file().map_err(|e| HostError::new(format!("its log: {e}")))?;
        let mut child = tokio::process::Command::new(&argv[0])
            .args(&argv[1..])
            .current_dir(&self.root)
            .env_clear()
            .envs(self.env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(log))
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| HostError::new(format!("couldn't start {}: {e}", argv[0])))?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let (tx, mut rx) = mpsc::unbounded_channel::<String>();
        {
            let mut i = self.inner.lock().unwrap();
            i.tx = Some(tx);
            i.pid = child.id();
        }
        tokio::spawn(async move {
            let mut stdin = stdin;
            while let Some(line) = rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err() || stdin.flush().await.is_err() {
                    break;
                }
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                // a pane's, waited for while the pane is behind: nothing more is read until it's taken
                if let Some((pane, note)) = me.read(&line) {
                    let _ = pane.send(note).await;
                }
            }
        });
        let init = json!({
            "protocol": PROTOCOL, "node": self.launch.node, "machine": self.launch.machine,
            "settings": self.launch.settings, "work_dir": self.work_dir, "state_dir": self.state_dir,
            "config_dir": self.launch.config_dir, "roots": self.launch.roots,
        });
        let info = match self.request("initialize", init, Duration::from_secs(20)).await {
            Ok(info) => info,
            Err(e) => {
                let _ = child.start_kill();
                return Err(e);
            }
        };
        if info.get("protocol").and_then(Value::as_u64) != Some(PROTOCOL) {
            let _ = child.start_kill();
            return Err(HostError::new(format!(
                "{} speaks protocol {}, the node {PROTOCOL}",
                self.id,
                info.get("protocol").unwrap_or(&Value::Null)
            )));
        }
        {
            let mut i = self.inner.lock().unwrap();
            i.state = "running";
            i.error = None;
        }
        self.ready.send_replace(true);
        info!("extension {} {} running (pid {:?})", self.id, self.manifest.version(), child.id());
        Ok(child)
    }

    async fn shut(&self, child: &mut tokio::process::Child) {
        let _ = self.request("shutdown", json!({}), Duration::from_secs(2)).await;
        self.inner.lock().unwrap().tx = None; // closes its stdin
        if tokio::time::timeout(Duration::from_secs(5), child.wait()).await.is_err() {
            let _ = child.kill().await;
        }
    }

    /// Stop it for good (removed, turned off, or the node is stopping).
    pub fn stop(&self) {
        self.stop.send_replace(true);
    }

    // ------------------------------------------------------------ JSON-RPC

    fn send(&self, msg: &Value) -> Result<(), HostError> {
        let line = format!("{}\n", serde_json::to_string(msg).expect("JSON always encodes"));
        let i = self.inner.lock().unwrap();
        match &i.tx {
            Some(tx) if tx.send(line).is_ok() => Ok(()),
            _ => Err(HostError::retry(format!("{} isn't running", self.id))),
        }
    }

    pub async fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, HostError> {
        let asked = self.ask(method, params)?;
        self.answer(asked, timeout).await
    }

    /// A request sent now, its answer waited for later ([`Host::answer`]): requests asked one after
    /// another reach the extension in that order (a pane's inputs).
    pub fn ask(&self, method: &str, params: Value) -> Result<Asked, HostError> {
        let (tx, rx) = oneshot::channel();
        let id = self.ask_for(Waiter::Task(tx), method, params)?;
        Ok(Asked { id, method: method.to_string(), rx })
    }

    /// A request whose answer comes to the pane's watcher ([`Host::watch_pane`]) as [`PaneNote::Answer`],
    /// in order with its notifications: what the extension sent before answering is older than the
    /// answer. [`Host::forget`] it once nothing waits for it.
    pub fn ask_pane(&self, pane: &str, method: &str, params: Value) -> Result<u64, HostError> {
        self.ask_for(Waiter::Pane(pane.to_string()), method, params)
    }

    fn ask_for(&self, waiter: Waiter, method: &str, params: Value) -> Result<u64, HostError> {
        let id = self.ids.fetch_add(1, Ordering::Relaxed);
        self.inner.lock().unwrap().pending.insert(id, waiter);
        if let Err(e) = self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})) {
            self.forget(id);
            return Err(e);
        }
        Ok(id)
    }

    /// Nothing waits for this request's answer any more: dropped when it comes.
    pub fn forget(&self, id: u64) {
        self.inner.lock().unwrap().pending.remove(&id);
    }

    /// The answer to [`Host::ask`]. Forgotten when this stops waiting, timed out or dropped (a pane
    /// closed while an input waited).
    pub async fn answer(&self, asked: Asked, timeout: Duration) -> Result<Value, HostError> {
        let Asked { id, method, rx } = asked;
        struct Forget<'a>(&'a Host, u64);
        impl Drop for Forget<'_> {
            fn drop(&mut self) {
                self.0.forget(self.1);
            }
        }
        let _forget = Forget(self, id);
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) => Err(HostError::retry(format!("{} stopped before answering {method}", self.id))),
            Err(_) => Err(HostError::retry(format!("{} didn't answer {method} in {} s", self.id, timeout.as_secs()))),
        }
    }

    /// A notification to it (`pane.context`, `pane.close`).
    pub fn notify(&self, method: &str, params: Value) -> Result<(), HostError> {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}))
    }

    /// From now on the pane's notifications come here, in order, and [`PaneNote::Stopped`] if the
    /// process stops. Watched before `pane.open` is asked, so nothing it sends while opening is lost.
    pub fn watch_pane(&self, pane: &str) -> mpsc::Receiver<PaneNote> {
        let (tx, rx) = mpsc::channel(PANE_NOTES);
        self.inner.lock().unwrap().panes.insert(pane.to_string(), tx);
        rx
    }

    /// From now on the pane's `pane.frame`s go to `video`, each in place of one not yet taken, and its
    /// `pane.audio` too, in order.
    pub fn watch_video(&self, pane: &str, video: Arc<Video>) {
        self.inner.lock().unwrap().videos.insert(pane.to_string(), video);
    }

    /// From now on the pane's `pane.audio`, `pane.flush` and `pane.event` go to `call`, as they're read.
    pub fn watch_call(&self, pane: &str, call: Arc<Call>) {
        self.inner.lock().unwrap().calls.insert(pane.to_string(), call);
    }

    pub fn unwatch_pane(&self, pane: &str) {
        let mut i = self.inner.lock().unwrap();
        i.panes.remove(pane);
        i.videos.remove(pane);
        i.calls.remove(pane);
    }

    /// One line from the extension. A pane's notification or answer comes back, for the reading task to
    /// hand over: it waits while that pane is behind.
    fn read(self: &Arc<Self>, line: &str) -> Option<(mpsc::Sender<PaneNote>, PaneNote)> {
        let Ok(mut msg) = serde_json::from_str::<Value>(line) else {
            warn!("extension {}: a line that isn't JSON on its stdout", self.id);
            return None;
        };
        let method = msg.get("method").and_then(Value::as_str).map(str::to_string);
        match (method, msg.get("id").cloned()) {
            (None, Some(id)) => {
                // an answer to one of ours
                let waiter = self.inner.lock().unwrap().pending.remove(&id.as_u64()?)?;
                let answer = match msg.get("error") {
                    Some(e) => Err(HostError::new(
                        e.get("message").and_then(Value::as_str).unwrap_or("the extension failed").to_string(),
                    )),
                    // taken, not copied: a pane's open answer can be a megabyte
                    None => Ok(msg.get_mut("result").map(Value::take).unwrap_or(Value::Null)),
                };
                match waiter {
                    Waiter::Task(tx) => {
                        let _ = tx.send(answer);
                    }
                    Waiter::Pane(pane) => {
                        let tx = self.inner.lock().unwrap().panes.get(&pane).cloned()?;
                        return Some((tx, PaneNote::Answer(answer)));
                    }
                }
            }
            (Some(method), Some(id)) => {
                // it asks the node something: answered off the reading task
                let me = self.clone();
                let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
                tokio::spawn(async move {
                    let reply = match me.methods.answer(&me.manifest, &method, params).await {
                        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": e}}),
                    };
                    let _ = me.send(&reply);
                });
            }
            // taken, not copied: a pane's `set` can be a megabyte
            (Some(method), None) => {
                let params = msg.get_mut("params").map(Value::take).filter(|p| !p.is_null());
                return self.notification(&method, params.unwrap_or_else(|| json!({})));
            }
            (None, None) => {}
        }
        None
    }

    fn notification(&self, method: &str, p: Value) -> Option<(mpsc::Sender<PaneNote>, PaneNote)> {
        if let Some(op) = method.strip_prefix("pane.") {
            if matches!(op, "audio" | "flush" | "event") {
                let pane = p.get("pane").and_then(Value::as_str).unwrap_or_default();
                let call = self.inner.lock().unwrap().calls.get(pane).cloned();
                if let Some(c) = call {
                    // a few hundred bytes sealed: done here, in the order the extension sent them
                    let sent = match op {
                        "audio" => c.send_sound(&p).map(|_| ()),
                        "flush" => {
                            c.flush();
                            Ok(())
                        }
                        _ => c.send_event(&p).map(|_| ()),
                    };
                    if let Err(why) = sent {
                        c.refuse(&self.id, method, &why);
                    }
                    return None;
                }
                if op != "audio" {
                    debug!("extension {}: {method} for pane {pane:?}, which isn't a call pane open here", self.id);
                    return None;
                }
            }
            if op == "frame" || op == "audio" {
                let pane = p.get("pane").and_then(Value::as_str).unwrap_or_default();
                let video = self.inner.lock().unwrap().videos.get(pane).cloned();
                match video {
                    Some(v) if op == "frame" => {
                        v.frames.put(p);
                    }
                    Some(v) => v.take_sound(p),
                    None => {
                        debug!("extension {}: {method} for pane {pane:?}, which isn't a video pane open here", self.id)
                    }
                }
                return None;
            }
            if !matches!(op, "set" | "patch" | "title" | "closed") {
                return None;
            }
            let pane = p.get("pane").and_then(Value::as_str).unwrap_or_default();
            let tx = self.inner.lock().unwrap().panes.get(pane).cloned();
            if tx.is_none() {
                debug!("extension {}: {method} for pane {pane:?}, which isn't open", self.id);
            }
            return Some((tx?, PaneNote::Note(method.to_string(), p)));
        }
        if method == "event" {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("");
            if !name.starts_with(&format!("{}.", self.id)) {
                return None;
            }
            let data = p.get("data").cloned().unwrap_or_else(|| json!({}));
            if let Some(field) = self.manifest.event(name).and_then(|e| e.key.as_deref()) {
                // keyed: the node's alone, one per value of its key, never sent to core (which keeps one per name)
                let key = match data.get(field) {
                    Some(Value::String(k)) => k.clone(),
                    Some(k @ Value::Number(_)) => k.to_string(),
                    _ => {
                        debug!("extension {}: event {name} has no {field} to keep it by", self.id);
                        return None;
                    }
                };
                let n = *self.seen.borrow() + 1;
                let mut i = self.inner.lock().unwrap();
                i.keyed.insert((name.to_string(), key), (n, data));
                if i.keyed.len() > KEYED_KEPT {
                    if let Some(oldest) = i.keyed.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) {
                        i.keyed.remove(&oldest);
                    }
                }
            } else {
                self.inner.lock().unwrap().events.insert(name.to_string(), data);
                if let Some(tx) = &self.on_event {
                    let _ = tx.send((self.id.clone(), name.to_string()));
                }
            }
            self.seen.send_modify(|n| *n += 1);
            return None;
        }
        let cid = match p.get("id") {
            Some(Value::String(s)) => s.clone(),
            Some(other) => other.to_string(),
            None => return None,
        };
        if method == "checkpoint" {
            // kept even if no one's waiting: the command resumes from it
            self.save_checkpoint(&cid, p.get("state").cloned().unwrap_or(Value::Null));
            return None;
        }
        let msg = match method {
            "progress" => RunMsg::Progress(
                p.get("fraction").and_then(Value::as_f64),
                p.get("stage").and_then(Value::as_str).map(str::to_string),
                p.get("detail").cloned().unwrap_or_else(|| json!({})),
            ),
            "output" => RunMsg::Output(Output {
                path: PathBuf::from(p.get("path").and_then(Value::as_str).unwrap_or("")),
                kind: p.get("kind").and_then(Value::as_str).unwrap_or("").to_string(),
                role: p.get("role").and_then(Value::as_str).unwrap_or("main").to_string(),
                meta: p.get("meta").cloned().unwrap_or_else(|| json!({})),
            }),
            "done" => RunMsg::Done(p.get("result").cloned().unwrap_or(Value::Null)),
            "failed" => RunMsg::Failed(HostError {
                message: p.get("error").and_then(Value::as_str).unwrap_or("failed").to_string(),
                retry: p.get("retry").and_then(Value::as_bool).unwrap_or(false),
                cancelled: p.get("cancelled").and_then(Value::as_bool).unwrap_or(false),
                code: p.get("code").and_then(Value::as_str).filter(|c| is_code(c)).map(str::to_string),
            }),
            _ => return None,
        };
        if let Some(tx) = self.inner.lock().unwrap().runs.get(&cid) {
            let _ = tx.send(msg);
        }
        None
    }

    fn fail_all(&self, error: HostError) {
        let mut i = self.inner.lock().unwrap();
        for (_, waiter) in i.pending.drain() {
            // a pane's hears it below
            if let Waiter::Task(tx) = waiter {
                let _ = tx.send(Err(error.clone()));
            }
        }
        for tx in i.runs.values() {
            let _ = tx.send(RunMsg::Failed(error.clone()));
        }
        // a pane whose notes are full hears it as its notes ending, once it's taken them
        for (_, tx) in i.panes.drain() {
            let _ = tx.try_send(PaneNote::Stopped(error.message.clone()));
        }
    }

    fn checkpoints_path(&self) -> PathBuf {
        self.state_dir.join("checkpoints.json")
    }

    fn checkpoints(&self) -> Map<String, Value> {
        std::fs::read_to_string(self.checkpoints_path())
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }

    fn save_checkpoint(&self, cid: &str, state: Value) {
        let mut all = self.checkpoints();
        if state.is_null() {
            if all.remove(cid).is_none() {
                return;
            }
        } else {
            all.insert(cid.to_string(), state);
        }
        let path = self.checkpoints_path();
        let tmp = path.with_extension("tmp");
        let ok = std::fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(serde_json::to_string(&all).unwrap_or_default().as_bytes()))
            .and_then(|_| std::fs::rename(&tmp, &path));
        if let Err(e) = ok {
            warn!("extension {}: keeping a checkpoint: {e}", self.id);
        }
    }

    // ------------------------------------------------------------ commands and calls

    /// One of its commands, waited for. `progress` hears its progress; a true on `cancel` asks it
    /// to stop. An error with `retry` is worth asking again later; `cancelled`, it stopped as asked.
    pub async fn run(
        &self,
        kind: &str,
        params: Value,
        cid: &str,
        progress: &(dyn Fn(Option<f64>, Option<String>, Value) + Send + Sync),
        mut cancel: watch::Receiver<bool>,
        start_timeout: Duration,
    ) -> Result<Finished, HostError> {
        if self.manifest.command(kind).is_none() {
            return Err(HostError::new(format!("{kind} isn't a command of {}", self.id)));
        }
        if !self.wait_ready(start_timeout).await {
            let why = self.error().unwrap_or_else(|| "starting".into());
            return Err(HostError::retry(format!("{} isn't running: {why}", self.id)));
        }
        let work = self.work_dir.join(cid);
        let mut start = json!({"id": cid, "kind": kind, "params": params, "work": work,
                               "checkpoint": self.checkpoints().get(cid).cloned()});
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.inner.lock().unwrap().runs.insert(cid.to_string(), tx.clone());
        let out = async {
            if let Err(e) = self.request("command.start", start.clone(), Duration::from_secs(30)).await {
                // it died before saying it had the command: once it's back, ask again from its
                // checkpoint (the id makes a repeat harmless)
                if !e.retry || !self.wait_ready(start_timeout).await {
                    return Err(e);
                }
                while rx.try_recv().is_ok() {}
                self.inner.lock().unwrap().runs.insert(cid.to_string(), tx.clone());
                start["checkpoint"] = self.checkpoints().get(cid).cloned().unwrap_or(Value::Null);
                self.request("command.start", start.clone(), Duration::from_secs(30)).await?;
            }
            let mut outputs = Vec::new();
            let mut asked_cancel = false;
            let mut last_progress = Instant::now() - Duration::from_secs(10);
            loop {
                tokio::select! {
                    msg = rx.recv() => match msg {
                        Some(RunMsg::Progress(f, stage, detail)) => {
                            if last_progress.elapsed() >= Duration::from_secs(1) {
                                last_progress = Instant::now();
                                progress(f, stage, detail);
                            }
                        }
                        Some(RunMsg::Output(o)) => outputs.push(o),
                        Some(RunMsg::Done(result)) => return Ok(Finished { outputs, result }),
                        Some(RunMsg::Failed(e)) => return Err(e),
                        None => return Err(HostError::retry(format!("{} stopped", self.id))),
                    },
                    changed = cancel.changed(), if !asked_cancel => {
                        if changed.is_err() || *cancel.borrow() {
                            asked_cancel = true;
                            let _ = self.request("command.cancel", json!({"id": cid}), Duration::from_secs(10)).await;
                        }
                    }
                }
            }
        }
        .await;
        self.inner.lock().unwrap().runs.remove(cid);
        if !matches!(&out, Err(e) if e.retry) {
            self.save_checkpoint(cid, Value::Null);
        }
        out
    }

    /// One of its own methods beyond commands (`session.prepare`, `credentials.sign_in`).
    pub async fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        start_timeout: Duration,
    ) -> Result<Value, HostError> {
        if !self.wait_ready(start_timeout).await {
            let why = self.error().unwrap_or_else(|| "starting".into());
            return Err(HostError::retry(format!("{} isn't running: {why}", self.id)));
        }
        self.request(method, params, timeout).await
    }
}
