//! Panes, the node's side (docs/dev/panes.md; MB-340, P2 of MB-338). Core sends `pane.open` for one
//! of an extension's `[[panes]]`; the node asks the extension (`pane.open`, a request), says `opened`,
//! and sends its content as `pane` frames on the stream, as terminals.rs does a terminal's bytes.
//!
//! - **Checked before it leaves the machine:** a `set` against blocks v2 (or a board's shape), block
//!   ids unique in the pane, at most [`MAX_CONTENT`]. A block (or a board's item or state) that doesn't
//!   check is left out, with a log line naming the extension. A block type the node doesn't know goes
//!   as it is: the apps draw it as `empty`. A patch is applied to the content the node keeps, all of it
//!   or none (RFC 6902's add, replace and remove; paths `/b/<block id>/…`, `/i/<item id>/…`, or from the
//!   frame's own object, `/blocks/…` and `/board/…`), and the result checked. One that doesn't apply or
//!   check is dropped whole. The kept content answers `resend`.
//!   Ids are unique and blocks checked wherever `/b/<id>` can reach them (every block's `children`
//!   and its `tabs`' `children`, whatever its type), and content nests at most [`MAX_JSON_DEPTH`] deep.
//! - **Opening:** the extension's answer to `pane.open` comes in order with what it sends, so what came
//!   before it, older than its content, is dropped (a title stands in for an answer without one).
//! - **Inputs** become `pane.input` requests, sent in the order they came. An error answer is the apps'
//!   `refused {input, reason}`. `context` and `close` become the `pane.context` and `pane.close`
//!   notifications.
//! - **`seq`:** one counter per pane for the `pane` frames the node sends, from 0. An app's input whose
//!   seq isn't above the last one taken is dropped.
//! - **Fast** (James, 5179 [5216]): nothing on a frame's path touches the disk or waits on another
//!   pane, and a patch goes out as soon as it has applied.
//! - **Never piling up** (shipwright, 5179 [5294]): while more than [`BACKLOG`] waits to go to core, a
//!   pane's sets and patches change only the content it keeps, and one `set` goes once there's room. A
//!   pane holds a few of its extension's notifications; past that the node reads no more of the
//!   extension's output until it's taken them. Dropped frames are logged once every few seconds.
//! - **Pages** (shipwright, 5179 [5267], [5271]): the app asks for each file with `pane_ctl {op: "get",
//!   path, req}`; the node answers with `pane {op: "file", req, path, status, type, part, last, data}`,
//!   `data` base64 in parts of at most [`PART`] bytes. Only regular files under the pane's folder (the
//!   `folder` its open answered: in the extension's package, a folder its permissions list, relative
//!   ones the package's, or a folder inside its state folder; the package when it gave none), symlinks
//!   resolved before that's checked and none followed after, no part of the path starting with `.`;
//!   404 for anything else, 413 for a file over [`MAX_FILE`]. Files are read off the frame path a part
//!   at a time, [`SERVES`] at once, and wait while the stream is backed up (sooner than a pane's changes
//!   do), so the pane's patches never queue behind them. The extension's `pane.message {data}` goes to the page
//!   as `pane {op: "message", data}` (EXT-220): data only, at most [`MESSAGE_MAX`] as JSON; one for a pane that
//!   isn't a page, or bigger, is dropped and logged.
//! - **Closing:** when either side says so, when the extension stops, or when the stream drops (core
//!   closes the pane then too). The job lasts as long as the pane, as `terminal.open`'s does. Logs say
//!   which pane and how many frames, never what's in them.
//! - **Video** (docs/dev/video.md; James, #extensions "Cam", thread 11576): opens only with a key of its own,
//!   from an open one of the person's devices signed (checked by terminals.rs, which keeps the key from the
//!   extension). The extension answers `{format: "video", title, video: {codec, width, height, fps}}`;
//!   `opened` carries `video` and where the node can be reached (`direct`, as a terminal's), and `pane_ctl
//!   direct` follows once iroh is up or its relay changes, and with `on` when the first path attaches and the
//!   last one goes. Its `pane.frame`s go sealed on its direct paths only (video.rs), the newest of them, never
//!   through core; one over 4 MiB is dropped and logged once. The extension hears `pane.viewers {attached}`
//!   when the paths attached change, and the app's hints as `pane.input {kind: "hint"}`. With no path attached
//!   for 60 s it closes (`no_viewer`), and every close says `bytes_down` to core.
//! - **Call** (docs/dev/call.md; VOICE-5): opens as a video pane does, its key of kind `call`. The extension
//!   answers `{format: "call", title, call: {down, up}}`, each `{codec: "opus", rate, channels}` with a rate
//!   Opus takes; `opened` carries `call` and `direct`. Its `pane.audio`, `pane.flush` and `pane.event` go
//!   sealed on its direct paths only (call.rs, from the extension's reading task), and the app's mic and
//!   controls come back to it as `pane.mic` and `pane.input`; `pane.viewers` and `no_viewer` as a video
//!   pane's, and every close says `bytes_down` and `bytes_up` to core.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch, Notify, Semaphore};
use tokio::time::Instant;
use tracing::{debug, info, warn};

use super::content::{self, clean};
use super::host::{Host, PaneNote};
use super::wire::{self, PaneContent, PaneInput};
use buffa_types::google::protobuf::Timestamp;
use crate::call::Call;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::stream::{Stream, MAX_FRAME};
use crate::types::pointman::v1::{PaneOpenParams, PaneOpenResult};
use crate::video::{self, Video};

/// The command kind this module answers.
pub const OPEN_KIND: &str = "pane.open";
/// A pane's content, as JSON: the stream's frame limit, less room for the frame around it.
pub const MAX_CONTENT: usize = MAX_FRAME - 1024;
/// At most this many panes open on a node at once.
pub const MAX_OPEN: usize = 64;
/// A page's file, at most; and the most of one a `file` frame carries (its base64 under the frame limit).
pub const MAX_FILE: u64 = 64 << 20;
pub const PART: usize = 704 << 10;
/// A page pane's `pane.message` data, as JSON, at most (EXT-220): under the frame limit, with room for the frame.
pub const MESSAGE_MAX: usize = 900 << 10;
/// While this much waits to go to core, a pane's changes are kept and not sent: one `set` goes once it's
/// below (terminals' output waits at the same).
const BACKLOG: usize = 4 << 20;
/// A page's file waits to send its next part at this, lower, so a pane's changes always go first.
const FILE_BACKLOG: usize = 1 << 20;
/// A page's files read at once: each holds one part in memory, never the whole file.
const SERVES: usize = 4;
/// How often a pane whose changes wait looks for room on the stream.
const FLUSH_EVERY: Duration = Duration::from_millis(20);
/// A pane's dropped frames are logged at most this often.
const WARN_EVERY: Duration = Duration::from_secs(5);
/// How long an extension has to answer `pane.open`, and an input.
const OPEN_WAIT: Duration = Duration::from_secs(30);
const INPUT_WAIT: Duration = Duration::from_secs(60);
/// How long a pane waits for its extension to be running.
const START_WAIT: Duration = Duration::from_secs(10);
/// The rates Opus takes, the only ones a call's sound may have (docs/dev/call.md).
const OPUS_RATES: [u64; 5] = [8000, 12000, 16000, 24000, 48000];
/// Remote control's input (docs/dev/panes.md, "Remote control"; EXT-58): the pointer, scrolling, keys and pasted
/// text, passed on only while a grant holds, a video pane's too.
const CONTROL_INPUTS: [&str; 4] = ["pointer", "scroll", "key", "text"];
/// How long an extension has to say whether it can take control (`pane.control`).
const CONTROL_WAIT: Duration = Duration::from_secs(10);
/// Each grant's number, so its end ends only it.
static GRANTS: AtomicU64 = AtomicU64::new(0);


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Blocks,
    Board,
    Page,
    Video,
    Call,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s {
            "blocks" => Some(Format::Blocks),
            "board" => Some(Format::Board),
            "page" => Some(Format::Page),
            "video" => Some(Format::Video),
            "call" => Some(Format::Call),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Format::Blocks => "blocks",
            Format::Board => "board",
            Format::Page => "page",
            Format::Video => "video",
            Format::Call => "call",
        }
    }
}

/// A pane's id as core makes them: `pane_` and its number.
pub fn valid_pane_id(id: &str) -> bool {
    id.strip_prefix("pane_").is_some_and(|n| (1..=18).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A page's file, under its pane: core's PAGE_PATH, no leading `/` (core never forwards one), and no
/// part that starts with `.` (`..`, `.env`) or is empty.
pub fn valid_page_path(p: &str) -> bool {
    let ok_char = |c: char| c.is_ascii_alphanumeric() || "_./-".contains(c);
    (1..=256).contains(&p.len())
        && p.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        && p.chars().all(ok_char)
        && p.split('/').all(|part| !part.is_empty() && !part.starts_with('.'))
}

// ------------------------------------------------------------------------------- one pane

/// A pane's content as its own task keeps it (no other task touches it): what the apps have, or will
/// once the stream has room.
#[derive(Default)]
struct View {
    /// Blocks or a board. None for a page, and until it's opened.
    content: Option<PaneContent>,
    /// Changed since the apps last had all of it: one `set` goes once the stream has room.
    dirty: bool,
}

struct Live {
    id: String,
    ext: String,
    open: String,
    /// What it was opened on, and for whom: what the node claims it by when the stream comes back.
    target: Value,
    person: Value,
    /// The stream dropped and it's waiting for it to come back: nothing of it is sent until it's resumed.
    held: AtomicBool,
    format: Format,
    host: Arc<Host>,
    /// The seq of the next `pane` frame. Held only while a built frame is handed to the stream, so
    /// frames leave in seq order.
    next: Mutex<u64>,
    /// The apps asked for all of it again: the pane's task sends it, woken by `wake`.
    resend: AtomicBool,
    wake: Notify,
    /// The last input seq taken from the apps.
    last_in: Mutex<Option<u64>>,
    closed: watch::Sender<bool>,
    reason: Mutex<Option<String>>,
    /// A page's folder, resolved: the only place its files come from.
    folder: OnceLock<PathBuf>,
    /// A page's files being read now, at most [`SERVES`].
    serving: Semaphore,
    /// When a line about its dropped frames was last logged, and how many weren't since.
    warned: Mutex<(Option<Instant>, u64)>,
    opened: Instant,
    inputs: AtomicU64,
    sent: AtomicU64,
    dropped: AtomicU64,
    /// A video pane's frames and paths, once its key checked.
    video: OnceLock<Arc<Video>>,
    /// A call pane's sound and paths, the same.
    call: OnceLock<Arc<Call>>,
    /// The channel its open named (`context.channel`, `ch_<id>`): a call's agents join in it (VOICE-6). A hosted
    /// call's pane, its call's channel.
    channel: Option<u64>,
    /// The call it's a pane of, when it's one this node hosts (VOICE-16, calls.rs): answered by the node, not asked of
    /// an extension.
    hosted_call: Option<String>,
    /// Said once: the extension sent a frame over 4 MiB.
    too_big: AtomicBool,
    /// Who controls it now, until when (EXT-58).
    control: Mutex<Option<Grant>>,
    /// What became of control's input since the last grant began (EXT-219): logged when it ends.
    tally: Mutex<Tally>,
}

/// Control's input under one grant (EXT-219): how many went to the extension, how many it refused and its last why,
/// and how many came while control was off. Without it a refusal is seen nowhere: core doesn't pass a video pane's
/// `refused` on to the apps.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Tally {
    passed: u64,
    refused: u64,
    off: u64,
    why: Option<String>,
}

impl Tally {
    fn line(&self) -> String {
        let why = self.why.as_deref().map(|w| format!(" (last: {w})")).unwrap_or_default();
        let (passed, refused, off) = (self.passed, self.refused, self.off);
        format!("{passed} inputs went to the extension, {refused} refused{why}, {off} came with control off")
    }
}

/// A grant to control a pane, as its node keeps it.
struct Grant {
    until: i64,
    by: String,
    device: String,
    n: u64,
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Live {
    fn controlled(&self) -> bool {
        self.control.lock().unwrap().as_ref().is_some_and(|g| g.until > unix_now())
    }
}

/// Whether the Pointman app is open on this machine (its process, or POINTMAN_APP_PROCESS's in tests): on a Mac a
/// pane is controlled only then, so whoever's at it sees it is (the app's banner). Other machines have no app: there
/// the extension shows it itself (screen on Hyprland: a notice) and refuses the grant when it can't.
#[cfg(not(test))]
fn pointman_open() -> bool {
    if !cfg!(target_os = "macos") {
        return true;
    }
    let names = app_processes(crate::config::env("APP_PROCESS").map(|n| n.to_string_lossy().into_owned()));
    crate::footprint::processes().iter().any(|p| names.contains(&p.name))
}

/// The app's process names: POINTMAN_APP_PROCESS's, else the Mac app's and Pointman Next's (`pointman-next`), which
/// shows the same banner (EXT-219).
fn app_processes(set: Option<String>) -> Vec<String> {
    match set.filter(|n| !n.is_empty()) {
        Some(n) => vec![n],
        None => vec!["Pointman".into(), "pointman-next".into()],
    }
}

#[cfg(test)]
static TEST_APP_OPEN: AtomicBool = AtomicBool::new(true);

#[cfg(test)]
fn pointman_open() -> bool {
    TEST_APP_OPEN.load(Ordering::Relaxed)
}

pub struct Panes {
    stream: Arc<Stream>,
    machine: String,
    open: Mutex<HashMap<String, Arc<Live>>>,
    /// Video and call panes' keys, listener and iroh: terminals' ([`Panes::set_terminals`]).
    terminals: OnceLock<Arc<crate::terminals::Terminals>>,
    /// How long a video or call pane stays with no path attached (60 s; tests say less).
    no_viewer: OnceLock<Duration>,
    /// Told each call pane that closes: its agents' live sessions leave (VOICE-6).
    call_closed: OnceLock<CallClosed>,
    /// The calls this node hosts (VOICE-16), and the engine's host their panes open on.
    hosted: OnceLock<(Arc<crate::calls::Hosted>, Arc<Host>)>,
}

/// What's told a call pane's id as it closes.
pub type CallClosed = Arc<dyn Fn(&str) + Send + Sync>;

/// A channel's id as a pane's context names it: `ch_<id>`.
fn channel_id(v: Option<&str>) -> Option<u64> {
    v?.strip_prefix("ch_")?.parse().ok().filter(|c| *c > 0)
}

/// A pane's context as core and the apps write it (`{channel: "ch_4159", item: "MB-3"}`), as the message the
/// extension reads: ids are text there, a number or `ch_<id>`.
fn pane_context(v: &Value) -> wire::PaneContext {
    let text = |k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string);
    let number = |k: &str, prefix: &str| {
        let n = v.get(k).and_then(|x| x.as_u64().or_else(|| x.as_str()?.strip_prefix(prefix)?.strip_prefix('_')?.parse().ok()));
        n.filter(|n| *n > 0)
    };
    let line = |k: &str| v.get(k).and_then(Value::as_i64).and_then(|n| i32::try_from(n).ok());
    wire::PaneContext {
        channel: number("channel", "ch").map(|n| wire::channel_id(n as i64)).into(),
        // an item by its id (task_412) or its name (MB-3): a name is never shaped like an id
        item: text("item")
            .map(|t| {
                let id = t.split_once('_').is_some_and(|(k, n)| {
                    k.bytes().all(|b| b.is_ascii_lowercase()) && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
                });
                let (id, name) = if id { (t, String::new()) } else { (String::new(), t) };
                crate::types::pointman::v1::ItemRef { id, name, ..Default::default() }
            })
            .into(),
        agent: text("agent").map(|h| wire::member(&h)).into(),
        post: number("post", "post").map(|n| wire::post_id(n as i64)).into(),
        file: number("file", "file")
            .map(|n| crate::types::pointman::v1::FileRef { id: format!("file_{n}"), ..Default::default() })
            .into(),
        path: text("path"),
        line: line("line"),
        end: line("end"),
        ..Default::default()
    }
}

/// What a video or call pane's task keeps of its paths.
struct Watching {
    events: mpsc::UnboundedReceiver<video::Event>,
    /// Paths attached, as last heard.
    viewers: usize,
    /// When it closes for want of a viewer, while none is attached.
    alone_until: Option<Instant>,
    /// The next hint's seq, the node's own count for the pane.
    hints: u64,
}

/// The `pane.input` for something done in a pane: the apps' count of its inputs, and the event.
fn input_request(pane: &str, seq: u64, event: PaneInput) -> wire::PaneInputRequest {
    wire::PaneInputRequest {
        pane: wire::pane_id(pane).into(),
        seq: i64::try_from(seq).unwrap_or(i64::MAX),
        event: event.into(),
        ..Default::default()
    }
}

/// The `pane.control` for a grant to control the pane until a time (unix seconds), or its end (`until` None).
fn control_request(pane: &str, until: Option<i64>, by: &str, device: &str) -> wire::PaneControlRequest {
    wire::PaneControlRequest {
        pane: wire::pane_id(pane).into(),
        until: until.map(|seconds| Timestamp { seconds, nanos: 0, ..Default::default() }).into(),
        by: Some(by).filter(|b| !b.is_empty()).map(wire::member).into(),
        // the device by its short name (TYPES-20: a DeviceRef's name, as pane addresses have it)
        device: Some(device)
            .filter(|d| !d.is_empty())
            .map(|d| crate::types::pointman::v1::DeviceRef { name: d.to_string(), ..Default::default() })
            .into(),
        ..Default::default()
    }
}

/// Forgets a request to the extension once nothing waits for its answer (a pane closed while opening).
struct Forget<'a>(&'a Host, u64);

impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.0.forget(self.1);
    }
}

/// A page's folder: the one its extension named, or its package. It has to be inside the package, a
/// folder its permissions list, or a folder inside its state folder (never that folder itself, where the
/// node keeps its log and checkpoints). Relative names, the folder's and the permissions', are under
/// the package, never the node's working folder (`/` under launchd; shipwright, 5179 [5296]).
fn page_folder(host: &Host, named: Option<&str>) -> Result<PathBuf, String> {
    let in_package = |f: &str| host.root.join(crate::config::expand(Path::new(f)));
    let folder = named.filter(|f| !f.is_empty()).map(in_package).unwrap_or_else(|| host.root.clone());
    let real = folder.canonicalize().ok().filter(|f| f.is_dir());
    let real = real.ok_or_else(|| format!("{}'s page folder {} isn't a folder", host.id, folder.display()))?;
    let mut homes = vec![host.root.clone()];
    homes.extend(host.manifest.permissions.folders.iter().map(|f| in_package(f)));
    let in_state = host.state_dir.canonicalize().is_ok_and(|s| real.starts_with(&s) && real != s);
    if in_state || homes.iter().filter_map(|h| h.canonicalize().ok()).any(|h| real.starts_with(h)) {
        Ok(real)
    } else {
        Err(format!("{}'s page folder {} isn't one of its own", host.id, folder.display()))
    }
}

/// One of a page's files, open: read a part at a time, and never past the size it had when opened.
struct PageFile {
    file: std::io::Take<std::fs::File>,
    mime: &'static str,
}

impl PageFile {
    /// The file, or the status to answer (404, 413).
    #[cfg(unix)]
    fn open(folder: &Path, path: &str) -> Result<PageFile, u16> {
        use std::os::unix::fs::OpenOptionsExt;
        if !valid_page_path(path) {
            return Err(404);
        }
        // symlinks resolved first, so none leads out of the folder
        let real = folder.join(path).canonicalize().map_err(|_| 404u16)?;
        if !real.starts_with(folder) {
            return Err(404);
        }
        // the path checked, as it is now: a link put there since isn't followed, and a FIFO isn't waited on
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&real)
            .map_err(|_| 404u16)?;
        // what's checked is what's open
        let meta = file.metadata().map_err(|_| 404u16)?;
        if !meta.is_file() {
            return Err(404);
        }
        if meta.len() > MAX_FILE {
            return Err(413);
        }
        Ok(PageFile { file: file.take(meta.len()), mime: mime_of(&real) })
    }

    /// Windows: a page's files aren't served yet (MB-358): opening one without following a link put in its
    /// place needs what Unix's O_NOFOLLOW gives.
    #[cfg(windows)]
    fn open(_folder: &Path, _path: &str) -> Result<PageFile, u16> {
        Err(404)
    }

    /// The next part, at most [`PART`] bytes, and whether it's the last: short when the file shrank.
    fn next_part(&mut self) -> std::io::Result<(Vec<u8>, bool)> {
        let mut part = Vec::with_capacity(PART.min(self.file.limit() as usize));
        (&mut self.file).take(PART as u64).read_to_end(&mut part)?;
        let last = part.len() < PART || self.file.limit() == 0;
        Ok((part, last))
    }
}

/// A file's type from its extension, for the web view.
pub fn mime_of(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// A `pane` frame but its seq, which [`Panes::emit`] adds last as it's sent: `{"t":"pane","id":…,
/// "op":…,"<key>":<value>,"seq":`. Built outside the pane's lock: a set can be a megabyte.
fn frame(id: &str, op: &str, key: &str, value: &impl serde::Serialize) -> String {
    let mut f = format!(r#"{{"t":"pane","id":{},"op":"{op}","{key}":"#, Value::from(id)).into_bytes();
    serde_json::to_writer(&mut f, value).expect("JSON always encodes");
    f.extend_from_slice(br#","seq":"#);
    f.reserve(24);
    String::from_utf8(f).expect("JSON is UTF-8")
}

/// The same for a frame of several fields (`refused`, `file`), given as an object.
fn frame_of(id: &str, op: &str, fields: Value) -> String {
    let mut f = json!({"t": "pane", "id": id, "op": op});
    if let (Some(f), Value::Object(more)) = (f.as_object_mut(), fields) {
        f.extend(more);
    }
    let mut f = f.to_string();
    f.pop(); // its closing brace: the seq goes last
    f.push_str(r#","seq":"#);
    f.reserve(24);
    f
}

fn short(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// A video pane's `video`, as its extension answered `pane.open`, for core (`{codec: "mjpeg", width, height, fps}`
/// and, when it has sound, `audio: {codec: "aac", rate, channels}`), each checked, nothing else passed on.
fn video_shape(v: Option<&wire::pane_open_response::Video>) -> Result<Value, String> {
    use wire::pane_open_response::video::{audio, Codec};
    let v = v.ok_or("no video: {codec, width, height, fps}")?;
    if v.codec != Codec::CODEC_MJPEG {
        return Err(format!("the codec {}: mjpeg is the one", v.codec.to_i32()));
    }
    let dim = |n: i32| u16::try_from(n).ok().filter(|n| *n > 0);
    let (Some(width), Some(height)) = (dim(v.width), dim(v.height)) else {
        return Err("a video's width and height: 1–65535".into());
    };
    if !(v.fps > 0.0 && v.fps <= 240.0) {
        return Err("a video's fps: above 0, at most 240".into());
    }
    let mut shape = json!({"codec": "mjpeg", "width": width, "height": height, "fps": v.fps});
    if let Some(a) = v.audio.as_option() {
        let rate = Some(a.rate).filter(|r| (8000..=96000).contains(r));
        let channels = Some(a.channels).filter(|c| matches!(c, 1 | 2));
        match (a.codec == audio::Codec::CODEC_AAC, rate, channels) {
            (true, Some(rate), Some(channels)) => {
                shape["audio"] = json!({"codec": "aac", "rate": rate, "channels": channels})
            }
            _ => return Err("a video's audio: {codec: \"aac\", rate 8000–96000, channels 1 or 2}".into()),
        }
    }
    Ok(shape)
}

/// Where a video or call pane's `opened` says the node can be reached, in a line for the log (VOICE-22: James's first
/// call couldn't say what his phone was given).
fn reach_line(d: &Value) -> String {
    if d.is_null() {
        return "nowhere: no listener and no iroh".into();
    }
    let addrs: Vec<&str> =
        d["addrs"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let iroh = d["iroh"].as_str().map(|i| i.chars().take(10).collect::<String>());
    format!(
        "port {}, addresses [{}], iroh {}, relay {}",
        d["port"].as_u64().map_or("none".into(), |p| p.to_string()),
        addrs.join(", "),
        iroh.as_deref().unwrap_or("none"),
        d["relay"].as_str().unwrap_or("none")
    )
}

/// A call pane's `call`, as its extension answered `pane.open`, for core: `{down, up}`, each `{codec: "opus", rate,
/// channels}` with a rate Opus takes (8, 12, 16, 24 or 48 kHz) and 1 or 2 channels, nothing else passed on.
fn call_shape(v: Option<&wire::pane_open_response::Call>) -> Result<Value, String> {
    use wire::pane_open_response::call::{sound, Sound};
    let v = v.ok_or("no call: {down, up}")?;
    let way = |k: &str, a: Option<&Sound>| {
        let a = a.cloned().unwrap_or_default();
        let rate = u64::try_from(a.rate).ok().filter(|r| OPUS_RATES.contains(r));
        let channels = Some(a.channels).filter(|c| matches!(c, 1 | 2));
        match (a.codec == sound::Codec::CODEC_OPUS, rate, channels) {
            (true, Some(rate), Some(channels)) => Ok(json!({"codec": "opus", "rate": rate, "channels": channels})),
            _ => Err(format!(
                "a call's {k}: {{codec: \"opus\", rate 8000, 12000, 16000, 24000 or 48000, channels 1 or 2}}"
            )),
        }
    };
    Ok(json!({"down": way("down", v.down.as_option())?, "up": way("up", v.up.as_option())?}))
}

impl Panes {
    pub fn new(stream: Arc<Stream>, machine: String) -> Arc<Panes> {
        Arc::new(Panes {
            stream,
            machine,
            open: Mutex::default(),
            terminals: OnceLock::new(),
            no_viewer: OnceLock::new(),
            call_closed: OnceLock::new(),
            hosted: OnceLock::new(),
        })
    }

    /// The calls this node hosts, whose panes open on the engine's host (VOICE-16).
    pub fn set_hosted(self: &Arc<Self>, hosted: Arc<crate::calls::Hosted>, engine: Arc<Host>) {
        let me = Arc::downgrade(self);
        hosted.on_close_pane(Arc::new(move |pane: &str, why: &str| {
            if let Some(me) = me.upgrade() {
                me.close(pane, why, true, true);
            }
        }));
        let _ = self.hosted.set((hosted, engine));
    }

    fn hosted(&self) -> Option<&Arc<crate::calls::Hosted>> {
        self.hosted.get().map(|(h, _)| h)
    }

    /// What's told each call pane that closes (once: the extensions' live sessions).
    pub fn on_call_closed(&self, f: CallClosed) {
        let _ = self.call_closed.set(f);
    }

    /// The channel of `ext`'s open call pane `pane`, for its agents to join a call in (VOICE-6): only its own, only
    /// a call whose key checked, only one whose open named a channel.
    pub fn call_channel(&self, pane: &str, ext: &str) -> Result<u64, String> {
        let live =
            self.open.lock().unwrap().get(pane).cloned().ok_or_else(|| format!("no pane {pane:?} is open here"))?;
        if live.ext != ext {
            return Err(format!("pane {pane} is {}'s, not {ext}'s", live.ext));
        }
        if live.format != Format::Call || live.call.get().is_none() || *live.closed.borrow() {
            return Err(format!("pane {pane} isn't an open call"));
        }
        live.channel.ok_or_else(|| format!("pane {pane}'s call names no channel (context.channel)"))
    }

    /// Video and call panes take terminals' keys, listener and iroh endpoint, and close after `no_viewer` without
    /// a path attached. A node without them opens neither.
    pub fn set_terminals(&self, terminals: Arc<crate::terminals::Terminals>, no_viewer: Duration) {
        let _ = self.terminals.set(terminals);
        let _ = self.no_viewer.set(no_viewer);
    }

    /// Takes the stream's pane frames. When the stream drops, every pane is held for as long as core said
    /// it holds them (its welcome's `pane_resume`): back within that, to a core that takes them back, core
    /// is told which panes this node still has and each sends all of its content again; else they close,
    /// as they all did before (thread 6216: 18 drops on 9 Oct closed 92 panes, most core restarts of
    /// 1–6 s, and every one was opened and fetched again).
    pub fn start(self: &Arc<Self>) {
        let (tx, mut rx) = mpsc::unbounded_channel();
        self.stream.take_pane_frames(tx);
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(frame) = rx.recv().await {
                me.on_frame(frame);
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut up = me.stream.watch_up();
            let lost = "the node lost its connection to core";
            loop {
                if up.wait_for(|u| !*u).await.is_err() {
                    return;
                }
                match me.stream.pane_resume() {
                    Some(hold) if me.hold() > 0 => {
                        tokio::select! {
                            back = up.wait_for(|u| *u) => {
                                if back.is_err() {
                                    return;
                                }
                                drop(back);
                                // the core that's back says whether it takes them back (one rolled back may not)
                                match me.stream.pane_resume() {
                                    Some(_) => me.resume(),
                                    None => me.release(lost),
                                }
                                continue;
                            }
                            _ = tokio::time::sleep(hold) => me.release(lost),
                        }
                    }
                    _ => {
                        me.hold();
                        me.release(lost);
                    }
                }
                if up.wait_for(|u| *u).await.is_err() {
                    return;
                }
            }
        });
    }

    /// Every open pane held, the stream being down: how many.
    fn hold(&self) -> usize {
        let open = self.open.lock().unwrap();
        for live in open.values() {
            live.held.store(true, Ordering::Relaxed);
        }
        open.len()
    }

    /// The stream is back within the hold: core is told which panes this node still has, before any of
    /// their frames (`pane_ctl {op: "resume"}`), with the last input each took (`up`, so core counts the
    /// apps' inputs on from there). Core asks each pane it takes back for all of its content (`resend`)
    /// and closes the rest.
    fn resume(&self) {
        let held: Vec<Arc<Live>> =
            self.open.lock().unwrap().values().filter(|l| l.held.load(Ordering::Relaxed)).cloned().collect();
        if held.is_empty() {
            return;
        }
        let panes: Vec<Value> = held
            .iter()
            .map(|l| match &l.hosted_call {
                Some(call) => json!({"id": l.id, "call": call, "target": l.target, "person": l.person,
                                     "up": *l.last_in.lock().unwrap()}),
                None => json!({"id": l.id, "extension": l.ext, "open": l.open, "target": l.target, "person": l.person,
                               "up": *l.last_in.lock().unwrap()}),
            })
            .collect();
        let sent = self.stream.send_frame(json!({"t": "pane_ctl", "op": "resume", "panes": panes}).to_string());
        for live in &held {
            live.held.store(false, Ordering::Relaxed);
            // core forgot which were direct (vidcore, thread 11576 [11672]): one watched still is, so it isn't
            // taken for idle
            if live.video.get().is_some_and(|v| v.attached() > 0) || live.call.get().is_some_and(|c| c.attached() > 0) {
                self.ctl_of(live, "direct", json!({"on": true}));
            }
        }
        info!("the stream is back: {} pane(s) resumed{}", held.len(), if sent { "" } else { ", but core wasn't told" });
    }

    /// The hold ran out with the stream still down: what's still held closes.
    fn release(&self, reason: &str) {
        let ids: Vec<String> = self
            .open
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, l)| l.held.load(Ordering::Relaxed))
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.close(&id, reason, false, true);
        }
    }

    fn ctl(&self, id: &str, op: &str, mut extra: Value) {
        extra["t"] = json!("pane_ctl");
        extra["id"] = json!(id);
        extra["op"] = json!(op);
        if !self.stream.send_frame(extra.to_string()) {
            debug!("pane {id}: {op} not sent (no stream)");
        }
    }

    /// A `pane_ctl` of an open pane (`opened`, `title`): never after its `closed`, as [`Panes::emit`].
    fn ctl_of(&self, live: &Live, op: &str, extra: Value) {
        let _next = live.next.lock().unwrap();
        if !*live.closed.borrow() && !live.held.load(Ordering::Relaxed) {
            self.ctl(&live.id, op, extra);
        }
    }

    /// Sends a frame from [`frame`] or [`frame_of`] as the pane's next seq. Under the seq's lock, which
    /// [`Panes::close`] takes to mark it closed: no frame of a pane leaves after its `closed`, whichever
    /// thread sends it.
    fn emit(&self, live: &Live, mut frame: String) {
        use std::fmt::Write;
        let mut next = live.next.lock().unwrap();
        // held: its frames wait for the resume, which sends all of its content again
        if *live.closed.borrow() || live.held.load(Ordering::Relaxed) {
            return;
        }
        let _ = write!(frame, "{}}}", *next);
        *next += 1;
        if self.stream.send_frame(frame) {
            live.sent.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Whether the stream has room for a pane's changes.
    fn room(&self) -> bool {
        self.stream.backlog() <= BACKLOG
    }

    /// Closes one: its job ends, the extension is told when `ext`, and the apps when `apps`. A video pane always
    /// tells core, with the bytes its paths carried (`bytes_down`), which core records; a call pane with both
    /// ways' (`bytes_down`, `bytes_up`).
    pub fn close(&self, id: &str, reason: &str, apps: bool, ext: bool) {
        let Some(live) = self.open.lock().unwrap().remove(id) else { return };
        let reason = short(reason, 200);
        *live.reason.lock().unwrap() = Some(reason.clone());
        {
            // under the seq's lock, so a frame another thread is sending goes before `closed` or not at all
            let _next = live.next.lock().unwrap();
            live.closed.send_replace(true);
        }
        live.host.unwatch_pane(id);
        if ext {
            let _ = live.host.notify(&wire::PaneCloseRequest {
                pane: wire::pane_id(id).into(),
                reason: reason.clone(),
                ..Default::default()
            });
        }
        match (&live.hosted_call, self.hosted()) {
            // a hosted call's agents stay in it when one device's pane goes: they leave when the call ends
            (Some(_), Some(h)) => h.closed(id, &reason),
            _ if live.format == Format::Call => {
                if let Some(f) = self.call_closed.get() {
                    f(id);
                }
            }
            _ => {}
        }
        let video = live.video.get().map(|v| {
            v.close();
            json!({"reason": reason, "bytes_down": v.bytes_down()})
        });
        let call = live.call.get().map(|c| {
            c.close();
            json!({"reason": reason, "bytes_down": c.bytes_down(), "bytes_up": c.bytes_up()})
        });
        if let (Some(_), Some(t)) = (video.as_ref().or(call.as_ref()), self.terminals.get()) {
            t.pane_closed(id);
        }
        match video.or(call) {
            Some(counts) => self.ctl(id, "closed", counts),
            None if apps => self.ctl(id, "closed", json!({"reason": reason})),
            None => {}
        }
        info!(
            "pane {id} closed ({reason}): {} {}, open {:.0} s, {} inputs, {} frames sent, {} dropped",
            live.ext,
            live.open,
            live.opened.elapsed().as_secs_f64(),
            live.inputs.load(Ordering::Relaxed),
            live.sent.load(Ordering::Relaxed),
            live.dropped.load(Ordering::Relaxed)
        );
    }

    /// A line about what the extension sent, at most once every [`WARN_EVERY`] for each pane: the next
    /// says how many weren't logged.
    fn warn(&self, live: &Live, line: impl FnOnce() -> String) {
        let quiet = {
            let mut w = live.warned.lock().unwrap();
            if w.0.is_some_and(|t| t.elapsed() < WARN_EVERY) {
                w.1 += 1;
                return;
            }
            w.0 = Some(Instant::now());
            std::mem::take(&mut w.1)
        };
        match quiet {
            0 => warn!("pane {}: {}", live.id, line()),
            n => warn!("pane {}: {} ({n} more since, not logged)", live.id, line()),
        }
    }

    fn drop_one(&self, live: &Live, what: &str, why: &str) {
        live.dropped.fetch_add(1, Ordering::Relaxed);
        self.warn(live, || format!("{}'s {what} dropped: {why}", live.ext));
    }

    fn left_out(&self, live: &Live, problems: &[String]) {
        if let Some(first) = problems.first() {
            let more = match problems.len() - 1 {
                0 => String::new(),
                n => format!(" (and {n} more)"),
            };
            self.warn(live, || format!("{} sent {first}; left out{more}", live.ext));
        }
    }

    /// All of its content: checked, kept, and sent as soon as the stream has room.
    fn set(&self, live: &Live, view: &mut View, content: PaneContent) {
        let (content, problems) = match clean(live.format, content) {
            Ok(c) => c,
            Err(why) => return self.drop_one(live, "set", &why),
        };
        self.left_out(live, &problems);
        view.content = Some(content);
        view.dirty = true;
        self.flush(live, view);
    }

    /// Edits, applied to the kept content or dropped whole. They go as they came while the apps have
    /// the rest and the stream has room; else the pane sends all of it as one `set` once there's room,
    /// so an extension's flood never piles up on the stream (shipwright, 5179 [5294]).
    fn edit(&self, live: &Live, view: &mut View, edits: Vec<wire::PaneEdit>) {
        let Some(content) = view.content.as_mut() else {
            return self.drop_one(live, "edit", "there's no content to edit");
        };
        if let Err(why) = content::apply(content, live.format, &edits) {
            return self.drop_one(live, "edit", &why);
        }
        if !view.dirty && self.room() {
            let f = frame(&live.id, "edit", "edits", &edits);
            if f.len() + 24 <= MAX_FRAME {
                return self.emit(live, f);
            }
        }
        view.dirty = true;
    }

    /// All of the kept content as one `set`, when it changed since the apps had all of it (or they
    /// asked for it again) and the stream has room.
    fn flush(&self, live: &Live, view: &mut View) {
        if live.resend.swap(false, Ordering::Relaxed) {
            view.dirty = true;
        }
        if !view.dirty || !self.room() {
            return;
        }
        view.dirty = false;
        if let Some(content) = &view.content {
            let f = match live.format {
                Format::Board => frame(&live.id, "set", "board", &content.board.as_option()),
                _ => frame(&live.id, "set", "blocks", &content.blocks),
            };
            self.emit(live, f);
        }
    }

    /// A page's file for the app's `get`, read off the frame path a part at a time, a few files at once.
    /// Each part waits while the stream is backed up, sooner than a pane's changes do, so the pane's
    /// patches never queue behind it.
    fn serve(self: &Arc<Self>, live: Arc<Live>, req: u64, path: String) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut closed = live.closed.subscribe();
            let _turn = tokio::select! {
                turn = live.serving.acquire() => turn,
                _ = closed.wait_for(|c| *c) => return,
            };
            let opened = match live.folder.get().cloned() {
                None => Err(404),
                Some(folder) => {
                    let rel = path.clone();
                    tokio::task::spawn_blocking(move || PageFile::open(&folder, &rel)).await.unwrap_or(Err(500))
                }
            };
            let mut file = match opened {
                Ok(file) => file,
                Err(status) => {
                    debug!("pane {}: get {path:?}: {status}", live.id);
                    let fields = json!({"req": req, "path": path, "status": status,
                                        "type": "text/plain; charset=utf-8", "part": 0, "last": true, "data": ""});
                    return me.emit(&live, frame_of(&live.id, "file", fields));
                }
            };
            for part in 0u64.. {
                while me.stream.backlog() > FILE_BACKLOG && !*closed.borrow() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                if *closed.borrow() {
                    return;
                }
                let (id, p) = (live.id.clone(), path.clone());
                let read = tokio::task::spawn_blocking(move || {
                    let built = file.next_part().map(|(data, last)| {
                        let mut fields = json!({"req": req, "path": p, "status": 200, "type": file.mime,
                                                "part": part, "last": last});
                        fields["data"] = Value::String(B64.encode(&data));
                        (frame_of(&id, "file", fields), last)
                    });
                    (file, built)
                });
                let Ok((back, built)) = read.await else { return };
                file = back;
                // a file that can't be read on: what came of it, and the end
                let (frame, last) = built.unwrap_or_else(|e| {
                    debug!("pane {}: get {path:?}: {e}", live.id);
                    let fields = json!({"req": req, "path": path, "status": 200, "type": file.mime,
                                        "part": part, "last": true, "data": ""});
                    (frame_of(&live.id, "file", fields), true)
                });
                me.emit(&live, frame);
                if last {
                    return;
                }
            }
        });
    }

    /// Data for a page pane's page (EXT-220): passed on as it is, only for a page and at most [`MESSAGE_MAX`].
    fn message(&self, live: &Live, data: Value) {
        let size = serde_json::to_vec(&data).map_or(usize::MAX, |b| b.len());
        let why = match live.format {
            Format::Page if size <= MESSAGE_MAX => None,
            Format::Page => Some(format!("{size} bytes, over the {} KiB a message", MESSAGE_MAX >> 10)),
            f => Some(format!("a {} pane takes no pane.message", f.as_str())),
        };
        if let Some(why) = why {
            return self.drop_one(live, "pane.message", &why);
        }
        self.emit(live, frame_of(&live.id, "message", json!({"data": data})));
    }

    fn refused(&self, live: &Live, input: u64, reason: &str) {
        if *live.closed.borrow() {
            return;
        }
        self.emit(live, frame_of(&live.id, "refused", json!({"input": input, "reason": short(reason, 200)})));
    }

    /// The extension turned an input down: the app hears why, and control's input is counted and logged at info
    /// (at most every [`WARN_EVERY`]), since a video pane's app never hears it (EXT-219).
    fn input_refused(&self, live: &Live, input: u64, control: bool, reason: &str) {
        if control {
            {
                let mut t = live.tally.lock().unwrap();
                t.refused += 1;
                t.why = Some(short(reason, 200));
            }
            self.warn(live, || format!("{} refused control's input {input}: {reason}", live.ext));
        }
        self.refused(live, input, reason);
    }

    /// One notification from the extension, in the order it sent them.
    fn note(&self, live: &Live, view: &mut View, note: PaneNote) {
        let content_pane = !matches!(live.format, Format::Page | Format::Video | Format::Call);
        match note {
            PaneNote::Set(p) if content_pane => self.set(live, view, p.content.into_option().unwrap_or_default()),
            PaneNote::Edit(p) if content_pane => self.edit(live, view, p.edits),
            PaneNote::Title(p) => self.ctl_of(live, "title", json!({"title": short(&p.title, 200)})),
            PaneNote::Message(p) => self.message(live, p.data.as_option().map(wire::from_value).unwrap_or(Value::Null)),
            PaneNote::Closed(p) => {
                let reason = Some(p.reason.as_str()).filter(|r| !r.is_empty()).unwrap_or("closed");
                self.close(&live.id, reason, true, false);
            }
            PaneNote::Set(_) => self.drop_one(live, "pane.set", &format!("a {} pane takes no pane.set", live.format.as_str())),
            PaneNote::Edit(_) => {
                self.drop_one(live, "pane.edit", &format!("a {} pane takes no pane.edit", live.format.as_str()))
            }
            // the answer to a pane.open is taken where it's asked; the process stopping, where the pane's task waits
            PaneNote::Answer(_) | PaneNote::Stopped(_) => {}
        }
    }

    /// One `pane` or `pane_ctl` frame from core: an app's.
    fn on_frame(self: &Arc<Self>, mut f: Value) {
        let id = f["id"].as_str().unwrap_or_default().to_string();
        let Some(live) = self.open.lock().unwrap().get(&id).cloned() else {
            debug!("a {} frame for pane {id:?}, which isn't open here", f["t"]);
            return;
        };
        let control_input = f["t"] == "pane"
            && f["op"] == "input"
            && f["event"]["kind"].as_str().is_some_and(|k| CONTROL_INPUTS.contains(&k));
        // a video pane's frames and hints go on its direct paths, never through core: only its context, close and
        // remote control come this way
        if live.format == Format::Video
            && !control_input
            && (f["t"] == "pane" || !matches!(f["op"].as_str(), Some("context" | "close" | "control")))
        {
            debug!("pane {id}: a {} {} for a video pane, dropped", f["t"], f["op"]);
            return;
        }
        // a call pane's sound and controls go on its direct paths: only its context and close come this way
        if live.format == Format::Call && (f["t"] == "pane" || !matches!(f["op"].as_str(), Some("context" | "close"))) {
            debug!("pane {id}: a {} {} for a call pane, dropped", f["t"], f["op"]);
            return;
        }
        if f["t"] == "pane" {
            let (Some(seq), true) = (f["seq"].as_u64(), f["op"] == "input" && f["event"].is_object()) else {
                debug!("pane {id}: a pane frame that isn't an input");
                return;
            };
            {
                let mut last = live.last_in.lock().unwrap();
                if last.is_some_and(|l| seq <= l) {
                    debug!("pane {id}: input {seq} again, or out of turn");
                    return;
                }
                *last = Some(seq);
            }
            if control_input && !live.controlled() {
                live.tally.lock().unwrap().off += 1;
                self.refused(&live, seq, "control is off");
                return;
            }
            live.inputs.fetch_add(1, Ordering::Relaxed);
            if control_input {
                live.tally.lock().unwrap().passed += 1;
            }
            let event = wire::input_of(&f["event"].take());
            // asked now, in the order inputs came; answered whenever the extension does, or not at all
            // once the pane's closed
            match live.host.ask(&input_request(&id, seq, event)) {
                Err(e) => self.input_refused(&live, seq, control_input, &e.message),
                Ok(asked) => {
                    let me = self.clone();
                    tokio::spawn(async move {
                        let mut closed = live.closed.subscribe();
                        tokio::select! {
                            answer = live.host.answer(asked, INPUT_WAIT) => {
                                if let Err(e) = answer {
                                    me.input_refused(&live, seq, control_input, &e.message);
                                }
                            }
                            _ = closed.wait_for(|c| *c) => {}
                        }
                    });
                }
            }
            return;
        }
        match f["op"].as_str().unwrap_or_default() {
            "context" => {
                let context = pane_context(&f["context"]);
                let _ = live.host.notify(&wire::PaneContextRequest {
                    pane: wire::pane_id(&id).into(),
                    context: context.into(),
                    ..Default::default()
                });
            }
            // a megabyte to encode: the pane's own task sends it, not this one, which takes every pane's frames
            "resend" => {
                live.resend.store(true, Ordering::Relaxed);
                live.wake.notify_one();
            }
            "get" => {
                let (Some(req), Some(path)) = (f["req"].as_u64(), f["path"].as_str()) else {
                    debug!("pane {id}: a get without req or path");
                    return;
                };
                self.serve(live, req, path.to_string());
            }
            "close" => {
                let reason = f["reason"].as_str().filter(|r| !r.is_empty()).unwrap_or("closed").to_string();
                self.close(&id, &reason, false, true);
            }
            "control" => {
                let signed = f["signed"].take();
                let me = self.clone();
                tokio::spawn(async move { me.control(live, signed).await });
            }
            other => debug!("pane {id}: control {other:?} ignored"),
        }
    }

    /// A grant to control the pane, or its end (`signed` null), from one of the person's apps through core
    /// (docs/dev/panes.md, "Remote control"; EXT-58). Checked as a terminal's open is, for exactly this pane and at
    /// most an hour, and refused unless Pointman is open on this Mac, so whoever's at it sees it's being controlled.
    /// The extension says whether it can (`pane.control`, a request), and core hears who controls the pane now
    /// (`controlled`), or why nobody does.
    async fn control(self: &Arc<Self>, live: Arc<Live>, signed: Value) {
        if signed.is_null() {
            self.end_control(&live, None, "stopped");
            return;
        }
        let person = live.person.as_str().unwrap_or_default().to_string();
        let granted = if !pointman_open() {
            Err(format!("Pointman isn't open on {}, so it couldn't show it's being controlled", self.machine))
        } else {
            match self.terminals.get() {
                Some(t) => t.control_grant(&signed, &live.ext, &live.id).await,
                None => Err("this node can't check a device's signature yet".to_string()),
            }
        };
        let granted = granted.and_then(|g| match g.by.is_empty() || person.is_empty() || g.by == person {
            true => Ok(g),
            false => Err(format!("{}'s device can't control {person}'s pane", g.by)),
        });
        let g = match granted {
            Ok(g) => g,
            Err(why) => {
                warn!("pane {}: control refused: {why}", live.id);
                self.ctl(&live.id, "controlled", json!({"until": null, "by": null, "reason": short(&why, 200)}));
                return;
            }
        };
        let by = if g.by.is_empty() { person } else { g.by };
        let ask = control_request(&live.id, Some(g.until), &by, &g.device);
        let answer = match live.host.ask(&ask) {
            Ok(asked) => live.host.answer(asked, CONTROL_WAIT).await.map_err(|e| e.message),
            Err(e) => Err(e.message),
        };
        if let Err(why) = answer {
            info!("pane {}: {} can't be controlled: {why}", live.id, live.ext);
            self.ctl(&live.id, "controlled", json!({"until": null, "by": null, "reason": short(&why, 200)}));
            return;
        }
        let n = GRANTS.fetch_add(1, Ordering::Relaxed) + 1;
        let until = g.until;
        info!("pane {}: controlled by {by} from {} until {until}", live.id, g.device);
        let shown = json!({"person": by, "device": g.device});
        *live.control.lock().unwrap() = Some(Grant { until, by, device: g.device, n });
        *live.tally.lock().unwrap() = Tally::default();
        self.ctl(&live.id, "controlled", json!({"until": until, "by": shown}));
        // its end, unless a stop, another grant or the pane's close comes first
        let me = self.clone();
        tokio::spawn(async move {
            let left = Duration::from_secs(u64::try_from(until - unix_now()).unwrap_or(0));
            let mut closed = live.closed.subscribe();
            tokio::select! {
                _ = tokio::time::sleep(left) => me.end_control(&live, Some(n), "its time ran out"),
                _ = closed.wait_for(|c| *c) => {}
            }
        });
    }

    /// Nobody controls the pane now (`only`: unless another grant than that one holds): the extension hears it, as
    /// `pane.control` with `until` null, and core, so the switch goes off and the banner goes.
    fn end_control(&self, live: &Arc<Live>, only: Option<u64>, reason: &str) {
        let ended = {
            let mut held = live.control.lock().unwrap();
            if held.as_ref().is_some_and(|g| only.is_none_or(|n| g.n == n)) {
                held.take()
            } else if only.is_some() {
                return; // a newer grant holds
            } else {
                None
            }
        };
        if let Some(g) = ended {
            let tally = live.tally.lock().unwrap().line();
            info!("pane {}: control by {} ended: {reason}; {tally}", live.id, g.by);
            let ask = control_request(&live.id, None, &g.by, &g.device);
            if let Ok(asked) = live.host.ask(&ask) {
                let host = live.host.clone();
                tokio::spawn(async move {
                    let _ = host.answer(asked, CONTROL_WAIT).await;
                });
            }
        }
        self.ctl(&live.id, "controlled", json!({"until": null, "by": null, "reason": reason}));
    }

    /// One `pane.open`. Its job lasts as long as the pane: done once it's closed, or failed with why
    /// it couldn't open. Cancelling the job closes the pane.
    pub async fn perform(self: &Arc<Self>, host_of: impl FnOnce(&str) -> Option<Arc<Host>>, cmd: &Command) -> Outcome {
        let p = match jobparams::params::<PaneOpenParams>(&cmd.params) {
            Ok(p) => p,
            Err(why) => {
                warn!("pane.open refused: {why}");
                return Outcome { status: "failed", message: why, result: None };
            }
        };
        let id = p.pane.id.clone();
        let host = match p.call.as_option() {
            Some(_) => self.hosted.get().map(|(_, engine)| engine.clone()),
            None => host_of(&p.extension.id),
        };
        let (live, mut notes) = match self.register(host, cmd, &p) {
            Ok(r) => r,
            Err(why) => {
                warn!("pane.open refused: {why}");
                if valid_pane_id(&id) && !self.open.lock().unwrap().contains_key(&id) {
                    self.ctl(&id, "closed", json!({"reason": why}));
                }
                return Outcome { status: "failed", message: why, result: None };
            }
        };
        struct CloseOnDrop<'a>(&'a Panes, &'a str);
        impl Drop for CloseOnDrop<'_> {
            fn drop(&mut self) {
                self.0.close(self.1, "cancelled", true, true); // nothing when it's closed already
            }
        }
        let _guard = CloseOnDrop(self, &id);
        let mut closed = live.closed.subscribe();
        let mut view = View::default();
        let mut watching = None;
        // a close while it opens wins: it drops the pane's notes, which the open would take for its
        // extension stopping (on the node's several threads either can come first; shipwright, 5179 [5337])
        let opened = tokio::select! {
            biased;
            _ = closed.wait_for(|c| *c) => Ok(()),
            r = async {
                // a video or call pane's key, checked before its extension hears of it
                match live.format {
                    Format::Video => watching = Some(self.video_key(&live, &p).await?),
                    Format::Call => watching = Some(self.call_key(&live, &p).await?),
                    _ => {}
                }
                self.open_one(&live, &p, &mut notes, &mut view).await
            } => r,
        };
        if let Err(why) = opened.or_else(|why| if *live.closed.borrow() { Ok(()) } else { Err(why) }) {
            warn!("pane {id} ({} {}) didn't open: {why}", live.ext, live.open);
            // a video or call pane whose key was refused never reached its extension, so it hears nothing of it
            let asked = match live.format {
                Format::Video => live.video.get().is_some(),
                Format::Call => live.call.get().is_some(),
                _ => true,
            };
            self.close(&id, &why, true, asked);
            return Outcome { status: "failed", message: why, result: None };
        }
        let frames = live.video.get().map(|v| v.frames.clone()).unwrap_or_default();
        let sound = live.video.get().map(|v| v.sound.clone()).unwrap_or_default();
        loop {
            let alone_until = watching.as_ref().and_then(|w| w.alone_until);
            let (mut new_frame, mut new_sound) = (false, false);
            tokio::select! {
                biased;
                _ = closed.wait_for(|c| *c) => break,
                note = notes.recv() => match note {
                    // why names the extension: "github stopped: exited with …"
                    Some(PaneNote::Stopped(why)) => self.close(&id, &why, true, false),
                    Some(note) => self.note(&live, &mut view, note),
                    None => self.close(&id, &format!("{} stopped", live.ext), true, false),
                },
                Some(e) = async {
                    match watching.as_mut() {
                        Some(w) => w.events.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if let Some(w) = watching.as_mut() {
                        self.video_event(&live, w, e);
                    }
                }
                _ = sound.wait(), if watching.is_some() => new_sound = true,
                _ = frames.wait(), if watching.is_some() => new_frame = true,
                _ = tokio::time::sleep_until(alone_until.unwrap_or_else(Instant::now)), if alone_until.is_some() => {
                    self.close(&id, "no_viewer", true, true);
                }
                _ = live.wake.notified() => {}
                _ = tokio::time::sleep(FLUSH_EVERY), if view.dirty => {}
            }
            if new_sound {
                self.video_sound(&live);
            }
            if new_frame {
                self.video_frame(&live, &frames).await;
            }
            self.flush(&live, &mut view);
        }
        let reason = live.reason.lock().unwrap().clone().unwrap_or_else(|| "closed".into());
        let seconds = live.opened.elapsed().as_secs();
        let mut result = PaneOpenResult {
            seconds: Some(buffa_types::google::protobuf::Duration { seconds: seconds as i64, ..Default::default() })
                .into(),
            inputs: Some(live.inputs.load(Ordering::Relaxed)),
            sent: Some(live.sent.load(Ordering::Relaxed)),
            dropped: Some(live.dropped.load(Ordering::Relaxed)),
            ..Default::default()
        };
        if let Some(v) = live.video.get() {
            result.bytes_down = Some(v.bytes_down());
            // sound that went before a slow path could write it
            result.sound_dropped = Some(v.sound_dropped());
        }
        if let Some(c) = live.call.get() {
            (result.bytes_down, result.bytes_up) = (Some(c.bytes_down()), Some(c.bytes_up()));
            result.sound_dropped = Some(c.sound_dropped());
        }
        Outcome {
            status: "done",
            message: format!("{} {} closed after {seconds} s: {reason}", live.ext, live.open),
            result: Some(jobparams::value(&result)),
        }
    }

    // --------------------------------------------------------------------------- video panes

    /// A video pane's key from its signed open (terminals.rs checks both), and its frames and paths from now
    /// on: findable by an app attaching, and fed by the extension's `pane.frame`s.
    async fn video_key(&self, live: &Live, p: &PaneOpenParams) -> Result<Watching, String> {
        let terminals = self.terminals.get().ok_or("this node has no direct paths for video")?;
        let key = terminals.pane_key(p, "video").await?;
        let (video, events) = Video::new(&live.id, &key);
        live.host.watch_video(&live.id, video.clone());
        terminals.videos().add(video.clone());
        let _ = live.video.set(video);
        let alone_until = Some(Instant::now() + self.no_viewer());
        Ok(Watching { events, viewers: 0, alone_until, hints: 0 })
    }

    /// A call pane's key from its signed open, as a video pane's, and its sound and paths from now on: findable
    /// by an app attaching, and fed by the extension's `pane.audio`, `pane.flush` and `pane.event`.
    async fn call_key(&self, live: &Live, p: &PaneOpenParams) -> Result<Watching, String> {
        let terminals = self.terminals.get().ok_or("this node has no direct paths for calls")?;
        let key = terminals.pane_key(p, "call").await?;
        let (call, events) = Call::new(&live.id, &key);
        live.host.watch_call(&live.id, call.clone());
        terminals.calls().add(call.clone());
        let _ = live.call.set(call);
        let alone_until = Some(Instant::now() + self.no_viewer());
        Ok(Watching { events, viewers: 0, alone_until, hints: 0 })
    }

    fn no_viewer(&self) -> Duration {
        self.no_viewer.get().copied().unwrap_or(video::NO_VIEWER)
    }

    /// What a video or call pane's paths said: how many are attached (the extension hears, core hears when the
    /// first attaches and the last goes, and with none the pane's time alone starts), the app's hint (the
    /// extension's `pane.input`), where the node can be reached now, or a call's mic (`pane.mic`) and control
    /// (`pane.input`, under the app's seq).
    fn video_event(&self, live: &Arc<Live>, w: &mut Watching, e: video::Event) {
        match e {
            video::Event::Viewers(n) => {
                if n == w.viewers {
                    return;
                }
                if let (Some(_), Some(h)) = (&live.hosted_call, self.hosted()) {
                    h.viewers(&live.id, n);
                }
                let _ = live.host.notify(&wire::PaneViewersRequest {
                    pane: wire::pane_id(&live.id).into(),
                    attached: i32::try_from(n).unwrap_or(i32::MAX),
                    ..Default::default()
                });
                if (n == 0) != (w.viewers == 0) {
                    self.ctl_of(live, "direct", json!({"on": n > 0}));
                }
                w.alone_until = (n == 0).then(|| Instant::now() + self.no_viewer());
                w.viewers = n;
            }
            video::Event::Hint(event) => {
                let seq = w.hints;
                w.hints += 1;
                live.inputs.fetch_add(1, Ordering::Relaxed);
                match live.host.ask(&input_request(&live.id, seq, event)) {
                    Err(e) => debug!("pane {}: a hint not sent to {}: {e}", live.id, live.ext),
                    Ok(asked) => {
                        let live = live.clone();
                        tokio::spawn(async move {
                            let mut closed = live.closed.subscribe();
                            tokio::select! {
                                answer = live.host.answer(asked, INPUT_WAIT) => {
                                    if let Err(e) = answer {
                                        debug!("pane {}: {} didn't take a hint: {e}", live.id, live.ext);
                                    }
                                }
                                _ = closed.wait_for(|c| *c) => {}
                            }
                        });
                    }
                }
            }
            video::Event::Reach(direct) => {
                if live.format == Format::Call {
                    info!("pane {}: reachable now: {}", live.id, reach_line(&direct));
                }
                self.ctl_of(live, "direct", json!({"direct": direct}))
            }
            video::Event::Mic(mic) => {
                if let Err(e) = live.host.notify(&mic) {
                    debug!("pane {}: the mic not sent to {}: {e}", live.id, live.ext);
                }
            }
            video::Event::Control(seq, event) => {
                live.inputs.fetch_add(1, Ordering::Relaxed);
                // a hosted call's mute and hand are the node's (calls.rs), never its engine's
                if let (Some(_), Some(h)) = (&live.hosted_call, self.hosted()) {
                    h.control(&live.id, &wire::input_json(&event));
                    return;
                }
                match live.host.ask(&input_request(&live.id, seq, event)) {
                    Err(e) => debug!("pane {}: a control not sent to {}: {e}", live.id, live.ext),
                    Ok(asked) => {
                        let live = live.clone();
                        tokio::spawn(async move {
                            let mut closed = live.closed.subscribe();
                            tokio::select! {
                                answer = live.host.answer(asked, INPUT_WAIT) => {
                                    if let Err(e) = answer {
                                        debug!("pane {}: {} didn't take a control: {e}", live.id, live.ext);
                                    }
                                }
                                _ = closed.wait_for(|c| *c) => {}
                            }
                        });
                    }
                }
            }
        }
    }

    /// The extension's sound, all that waits, in order, sealed onto the paths that want it. It's small (at most
    /// 64 KiB, about every 20–100 ms), so it's sealed here.
    fn video_sound(&self, live: &Live) {
        let Some(video) = live.video.get() else { return };
        while let Some(p) = video.sound.pop() {
            if let Err(video::Dropped::Bad(why)) = video.send_sound(&p) {
                self.drop_one(live, "audio", &why);
            }
        }
    }

    /// The extension's newest frame, sealed onto the pane's paths. One over 4 MiB is said once; others that
    /// can't go are logged as any dropped change is. Decoding and sealing megabytes is CPU work, done off the
    /// node's async threads: inline, a frame held its thread long enough that the path woken to write the last
    /// one waited behind the next (tokio's LIFO slot isn't stolen), and frames were skipped on a reader that kept up.
    async fn video_frame(&self, live: &Live, frames: &crate::direct::Latest<wire::PaneFrameRequest>) {
        let (Some(p), Some(video)) = (frames.take(), live.video.get().cloned()) else { return };
        let Ok(sent) = tokio::task::spawn_blocking(move || video.send(&p)).await else { return };
        match sent {
            Ok(Some(_)) => {
                live.sent.fetch_add(1, Ordering::Relaxed);
            }
            Ok(None) => {}
            Err(video::Dropped::TooBig(n)) => {
                live.dropped.fetch_add(1, Ordering::Relaxed);
                if !live.too_big.swap(true, Ordering::Relaxed) {
                    warn!(
                        "pane {}: {}'s frames over 4 MiB are dropped ({n} bytes sealed; said once)",
                        live.id, live.ext
                    );
                }
            }
            Err(video::Dropped::Bad(why)) => self.drop_one(live, "frame", &why),
        }
    }

    /// The open checked and the pane taken here, watched before the extension is asked, so nothing it
    /// sends while opening is lost.
    fn register(
        &self,
        host: Option<Arc<Host>>,
        cmd: &Command,
        p: &PaneOpenParams,
    ) -> Result<(Arc<Live>, mpsc::Receiver<PaneNote>), String> {
        if let Some(m) = cmd.machine.as_deref().filter(|m| *m != self.machine) {
            return Err(format!("this pane is for machine {m}; this node is on {}", self.machine));
        }
        let id = p.pane.id.as_str();
        if !valid_pane_id(id) {
            return Err("pane: an id like pane_12".into());
        }
        let hosted_call = p.call.as_option().map(|c| c.id.clone());
        let (ext, open, format, channel) = match &hosted_call {
            // a call's pane (VOICE-16): the node hosts the call, and the engine's host does its sound
            Some(call) => {
                let hosted = self.hosted().ok_or("this node hosts no calls")?;
                let channel = hosted.check_open(call, &p.viewer.person.name)?;
                let host = host.as_ref().ok_or("this node hosts no calls")?;
                (host.id.clone(), "call".to_string(), Format::Call, Some(channel))
            }
            None => {
                let (ext, open) = (p.extension.id.as_str(), p.open.as_str());
                let h = host.as_ref().ok_or_else(|| format!("{ext} doesn't run on {}", self.machine))?;
                let decl = h.manifest.pane(open).ok_or_else(|| format!("{open:?} isn't one of {ext}'s panes"))?;
                let format = Format::parse(&decl.format).ok_or_else(|| {
                    format!("{ext}'s {open} pane has the format {:?}: blocks, board, page, video or call", decl.format)
                })?;
                (ext.to_string(), open.to_string(), format, channel_id(p.context.channel.as_option().map(|c| c.id.as_str())))
            }
        };
        let host = host.expect("checked above");
        let mut map = self.open.lock().unwrap();
        if map.contains_key(id) {
            return Err(format!("pane {id} is already open"));
        }
        if map.len() >= MAX_OPEN {
            return Err(format!("this node has {MAX_OPEN} panes open already: close one first"));
        }
        let notes = host.watch_pane(id);
        let live = Arc::new(Live {
            id: id.to_string(),
            ext,
            open,
            // the target as the app sent it
            target: jobparams::value(p)["target"].take(),
            person: Some(&p.viewer.person.name).filter(|h| !h.is_empty()).map_or(Value::Null, |h| json!(h)),
            channel,
            hosted_call,
            held: AtomicBool::new(false),
            format,
            host,
            next: Mutex::new(0),
            resend: AtomicBool::new(false),
            wake: Notify::new(),
            last_in: Mutex::new(None),
            closed: watch::channel(false).0,
            reason: Mutex::new(None),
            folder: OnceLock::new(),
            serving: Semaphore::new(SERVES),
            warned: Mutex::new((None, 0)),
            opened: Instant::now(),
            inputs: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            video: OnceLock::new(),
            call: OnceLock::new(),
            too_big: AtomicBool::new(false),
            control: Mutex::new(None),
            tally: Mutex::new(Tally::default()),
        });
        map.insert(id.to_string(), live.clone());
        Ok((live, notes))
    }

    /// Asks the extension for it, then says `opened` and sends its first content. Its answer comes in
    /// order with what it sends, and what came first is older than the answer's content (shipwright,
    /// 5179 [5294]): a set or patch then is dropped, a title stands in for an answer without one, and
    /// its closing it stands.
    async fn open_one(
        &self,
        live: &Live,
        p: &PaneOpenParams,
        notes: &mut mpsc::Receiver<PaneNote>,
        view: &mut View,
    ) -> Result<(), String> {
        let host = &live.host;
        if !host.wait_ready(START_WAIT).await {
            return Err(format!("{} isn't running: {}", live.ext, host.error().unwrap_or_else(|| "starting".into())));
        }
        if let (Some(call), Some(sound), Some(hosted)) = (&live.hosted_call, live.call.get(), self.hosted()) {
            // the node answers it (calls.rs): a person's other pane in the call closes, this one takes over
            hosted.opened(call, &live.id, &p.viewer.person.name, sound.clone())?;
            let mut opened = json!({"format": "call", "title": "Call", "call": crate::calls::shape()});
            let terminals = self.terminals.get().ok_or("this node has no direct paths for calls")?;
            if let Some(d) = terminals.pane_opened(sound.clone()).await {
                opened["direct"] = d;
            }
            info!("pane {}: opened for {call}: {}", live.id, reach_line(&opened["direct"]));
            self.ctl_of(live, "opened", opened);
            return Ok(());
        }
        // the open as the app sent it, typed and written as today's JSON
        let p = jobparams::value(p);
        let person = p["viewer"]["person"].as_str().filter(|h| !h.is_empty()).map(wire::member);
        let ask = wire::PaneOpenRequest {
            pane: wire::pane_id(&live.id).into(),
            open: live.open.clone(),
            target: wire::to_struct(&p["target"]).into(),
            context: pane_context(&p["context"]).into(),
            viewer: wire::PaneViewer { person: person.into(), ..Default::default() }.into(),
            ..Default::default()
        };
        let asked = host.ask_pane(&live.id, &ask).map_err(|e| e.message)?;
        let _forget = Forget(host, asked);
        let mut early_title = None;
        let answered = async {
            loop {
                match notes.recv().await {
                    Some(PaneNote::Answer(answer)) => return answer.map_err(|e| e.message),
                    Some(PaneNote::Title(t)) => early_title = Some(t.title),
                    Some(PaneNote::Closed(c)) => {
                        return Err(Some(c.reason).filter(|r| !r.is_empty()).unwrap_or_else(|| "closed".into()))
                    }
                    Some(PaneNote::Set(_) | PaneNote::Edit(_)) => debug!(
                        "pane {}: {}'s content came before its open answer, which replaces it",
                        live.id, live.ext
                    ),
                    Some(PaneNote::Message(_)) => {
                        self.drop_one(live, "pane.message", "it came before the pane's open answer, with no page yet")
                    }
                    Some(PaneNote::Stopped(why)) => return Err(why),
                    None => return Err(format!("{} stopped", live.ext)),
                }
            }
        };
        let waited = tokio::time::timeout(OPEN_WAIT, answered).await;
        let answer = waited
            .unwrap_or_else(|_| Err(format!("{} didn't answer pane.open in {} s", live.ext, OPEN_WAIT.as_secs())))?;
        let format = live.format.as_str();
        use crate::types::pointman::extension::v1::__buffa::oneof::pane_open_response::First;
        use crate::types::pointman::v1::PaneFormat;
        let said = match answer.format.as_known() {
            Some(PaneFormat::PANE_FORMAT_BLOCKS) => Some("blocks"),
            Some(PaneFormat::PANE_FORMAT_BOARD) => Some("board"),
            Some(PaneFormat::PANE_FORMAT_PAGE) => Some("page"),
            Some(PaneFormat::PANE_FORMAT_VIDEO) => Some("video"),
            Some(PaneFormat::PANE_FORMAT_CALL) => Some("call"),
            _ => None,
        };
        if let Some(said) = said.filter(|f| *f != format) {
            return Err(format!("{} opened it as {said}, and its manifest says {format}", live.ext));
        }
        let text = |v: Option<String>| v.filter(|t| !t.is_empty());
        let title = text(answer.title.clone())
            .or_else(|| text(early_title))
            .or_else(|| host.manifest.pane(&live.open).map(|d| d.title.clone()))
            .unwrap_or_default();
        let title = short(&title, 200);
        if let Some(video) = live.video.get() {
            let first = match &answer.first {
                Some(First::Video(v)) => Some(&**v),
                _ => None,
            };
            let shape = video_shape(first).map_err(|why| format!("{} sent {why}", live.ext))?;
            video.set_sound(shape.get("audio").is_some());
            let mut opened = json!({"format": format, "title": title, "video": shape});
            // a pane its extension lets people control (EXT-156): the apps offer Control from this, not its id
            if answer.control == Some(true) {
                opened["control"] = json!(true);
            }
            let terminals = self.terminals.get().ok_or("this node has no direct paths for video")?;
            if let Some(d) = terminals.pane_opened(video.clone()).await {
                opened["direct"] = d;
            }
            self.ctl_of(live, "opened", opened);
            return Ok(());
        }
        if let Some(call) = live.call.get() {
            let first = match &answer.first {
                Some(First::Call(c)) => Some(&**c),
                _ => None,
            };
            let shape = call_shape(first).map_err(|why| format!("{} sent {why}", live.ext))?;
            let mut opened = json!({"format": format, "title": title, "call": shape});
            let terminals = self.terminals.get().ok_or("this node has no direct paths for calls")?;
            if let Some(d) = terminals.pane_opened(call.clone()).await {
                opened["direct"] = d;
            }
            info!("pane {}: opened as a call: {}", live.id, reach_line(&opened["direct"]));
            self.ctl_of(live, "opened", opened);
            return Ok(());
        }
        if live.format == Format::Page {
            let page = match &answer.first {
                Some(First::Page(p)) => (**p).clone(),
                _ => Default::default(),
            };
            let path = page.path.as_str();
            if !valid_page_path(path) {
                return Err(format!("{} gave the page {path:?}: a file under the pane, never ..", live.ext));
            }
            let folder = page_folder(host, page.folder.as_deref())?;
            let _ = live.folder.set(folder);
            self.ctl_of(live, "opened", json!({"format": format, "title": title, "path": path}));
            return Ok(());
        }
        let content = match answer.first {
            Some(First::Content(c)) => *c,
            _ => PaneContent::default(),
        };
        // checked before `opened`, so a pane that can't be shown never looks open
        let (content, problems) = clean(live.format, content).map_err(|why| format!("{} sent {why}", live.ext))?;
        self.left_out(live, &problems);
        self.ctl_of(live, "opened", json!({"format": format, "title": title}));
        view.content = Some(content);
        view.dirty = true;
        self.flush(live, view);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_all(folder: &Path, path: &str) -> Result<(Vec<u8>, &'static str), u16> {
        let mut file = PageFile::open(folder, path)?;
        let mut all = vec![];
        loop {
            let (part, last) = file.next_part().unwrap();
            all.extend(part);
            if last {
                return Ok((all, file.mime));
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn page_files_come_only_from_the_folder() {
        let dir = std::env::temp_dir().join(format!("mbn-pagefiles-{}", std::process::id()));
        let folder = dir.join("pages");
        std::fs::create_dir_all(folder.join("css")).unwrap();
        std::fs::write(folder.join("index.html"), "<p>hi</p>").unwrap();
        std::fs::write(folder.join("css/a.css"), "p{}").unwrap();
        std::fs::write(folder.join(".env"), "TOKEN=x").unwrap();
        std::fs::write(dir.join("secret.txt"), "no").unwrap();
        let _ = std::os::unix::fs::symlink(dir.join("secret.txt"), folder.join("link.txt"));
        // a FIFO: refused, and never waited on for a writer
        let fifo = std::ffi::CString::new(folder.join("fifo").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let folder = folder.canonicalize().unwrap();
        assert_eq!(read_all(&folder, "index.html").unwrap(), (b"<p>hi</p>".to_vec(), "text/html; charset=utf-8"));
        assert_eq!(read_all(&folder, "css/a.css").unwrap().1, "text/css; charset=utf-8");
        for bad in
            ["../secret.txt", "css/../../secret.txt", "link.txt", "css", "nope.js", "", "/css/a.css", ".env", "fifo"]
        {
            assert_eq!(read_all(&folder, bad).err(), Some(404), "{bad}");
        }
        assert_eq!(mime_of(Path::new("a.WOFF2")), "font/woff2");
        assert_eq!(mime_of(Path::new("a")), "application/octet-stream");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_page_file_is_read_as_it_was_opened() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("mbn-pagegrow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let folder = dir.canonicalize().unwrap();
        let path = folder.join("log.txt");
        // in parts of PART, the last one short
        std::fs::write(&path, vec![b'a'; 2 * PART + 5]).unwrap();
        let mut file = PageFile::open(&folder, "log.txt").unwrap();
        let (first, last) = file.next_part().unwrap();
        assert_eq!((first.len(), last), (PART, false));
        // it grows while it's read: the rest is what it had when opened
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(&[b'b'; 3 * PART]).unwrap();
        assert_eq!(file.next_part().unwrap().0.len(), PART);
        let (end, last) = file.next_part().unwrap();
        assert_eq!((end, last), (b"aaaaa".to_vec(), true));
        // it shrinks: it ends where the file does
        std::fs::write(&path, vec![b'c'; 2 * PART]).unwrap();
        let mut file = PageFile::open(&folder, "log.txt").unwrap();
        assert!(!file.next_part().unwrap().1);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_len(PART as u64).unwrap();
        assert_eq!(file.next_part().unwrap(), (vec![], true));
        // an empty file is one empty last part
        std::fs::write(&path, "").unwrap();
        assert_eq!(PageFile::open(&folder, "log.txt").unwrap().next_part().unwrap(), (vec![], true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ids_and_page_paths() {
        assert!(
            valid_pane_id("pane_12")
                && !valid_pane_id("pane_")
                && !valid_pane_id("pane_1x")
                && !valid_pane_id("term_1")
        );
        assert!(valid_page_path("pages/index.html") && valid_page_path("_a/b.js") && valid_page_path("a/b.c.js"));
        for bad in ["../x", "a/../b", "/abs", "", ".env", "pages/.env", "a//b", "a/", "./a", "a/./b"] {
            assert!(!valid_page_path(bad), "{bad}");
        }
    }


    // ---------------------------------------------------------------- a pane on a test stream

    struct NoMethods;
    use super::super::host::Refusal;
    use super::super::wire::Reply;

    impl super::super::host::NodeMethods for NoMethods {
        fn answer<'a>(
            &'a self,
            _: &'a super::super::manifest::Manifest,
            _: super::super::wire::Call,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Reply, Refusal>> + Send + 'a>> {
            Box::pin(async { Err(Refusal::from("nothing here")) })
        }
    }

    /// A blocks pane on an extension that isn't running, its frames on a test stream.
    fn test_pane(name: &str) -> (Arc<Panes>, Arc<Live>, Arc<Stream>, PathBuf) {
        test_pane_for(name, json!({"pane": "pane_1", "extension": "demo", "open": "counter"}))
    }

    /// [`test_pane`], opened with `params`.
    fn test_pane_for(name: &str, params: Value) -> (Arc<Panes>, Arc<Live>, Arc<Stream>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mbn-{name}-{}", std::process::id()));
        let root = dir.join("package");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("extension.toml"),
            "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"0.1.0\"\n\n[run]\ncommand = [\"true\"]\nruntime = \"binary\"\n\n\
             [[panes]]\nid = \"counter\"\ntitle = \"Counter\"\nformat = \"blocks\"\nopens = [\"command\"]\n",
        )
        .unwrap();
        let manifest = super::super::manifest::Manifest::load(&root).unwrap();
        let launch = super::super::host::Launch {
            node: "n".into(),
            machine: "m".into(),
            settings: json!({}),
            config_dir: dir.join("config/demo"),
            roots: vec![],
            env: vec![],
            python: None,
            sdk: None,
            uv: crate::uv::Uv::none("none in tests"),
        };
        let host = Host::new(root, manifest, &dir.join("state"), launch, Arc::new(NoMethods), None);
        let stream = Stream::new(crate::proto::Offer::default());
        let panes = Panes::new(stream.clone(), "m".into());
        let params = crate::jobs::wire(OPEN_KIND, &params);
        let cmd = Command { id: 1, kind: OPEN_KIND.into(), params, machine: None, created_at: None, created_by: None };
        let (live, _notes) = panes.register(Some(host), &cmd, &jobparams::params(&cmd.params).unwrap()).unwrap();
        (panes, live, stream, dir)
    }

    /// core's open as the fixture has it, read through PaneOpenParams: what the pane keeps of it; and what it gives
    /// back once it's closed, as PaneOpenResult.
    #[tokio::test]
    async fn the_fixtures_open() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto/fixtures/jobs/pane.open.json");
        let job: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mut params = job["params"].clone();
        params["open"] = json!("counter"); // the stand-in's pane
        let (panes, live, _stream, dir) = test_pane_for("fixture-open", params);
        assert_eq!((live.id.as_str(), live.ext.as_str(), live.open.as_str()), ("pane_42", "resolve", "counter"));
        assert_eq!(live.target, json!({"project": "Episode 12", "timeline": 2}));
        assert_eq!((&live.person, live.channel), (&json!("james"), Some(5918)));
        let closed = PaneOpenResult {
            seconds: Some(buffa_types::google::protobuf::Duration { seconds: 900, ..Default::default() }).into(),
            inputs: Some(12),
            sent: Some(840),
            dropped: Some(0),
            ..Default::default()
        };
        assert_eq!(jobparams::value(&closed), job["result"]);
        // an open of the wrong shape fails, naming the field
        let bad = Command {
            id: 2,
            kind: OPEN_KIND.into(),
            params: json!({"pane": {"id": "pane_43"}, "open": ["counter"]}),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let out = panes.perform(|_| None, &bad).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.starts_with("PaneOpenParams: "), "{}", out.message);
        assert_eq!((channel_id(Some("ch_0")), channel_id(Some("5918")), channel_id(None)), (None, None, None));
        let _ = std::fs::remove_dir_all(dir);
    }

    fn content_of(v: Value) -> PaneContent {
        serde_json::from_value(v).unwrap()
    }

    fn set_of(content: PaneContent) -> wire::PaneSetRequest {
        wire::PaneSetRequest { pane: wire::pane_id("pane_1").into(), content: content.into(), ..Default::default() }
    }

    fn edit_of(edit: Value) -> wire::PaneEditRequest {
        serde_json::from_value(json!({"pane": {"id": "pane_1"}, "edits": [edit]})).unwrap()
    }

    /// The edit that sets the stat block `n`'s one value.
    fn row_edit(n: i32) -> Value {
        json!({"replace": {"block": {"name": "n", "chart": {"type": "TYPE_STAT", "title": "n",
            "data": {"columns": ["value"], "rows": [[n]]}}}}})
    }

    fn frames(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<Value> {
        std::iter::from_fn(|| rx.try_recv().ok()).map(|f| Stream::today_for_test(&f)).collect()
    }

    #[tokio::test]
    async fn a_flood_waits_in_the_pane_not_on_the_stream() {
        let (panes, live, stream, dir) = test_pane("flood");
        let mut rx = stream.connect_for_test();
        let mut view = View::default();
        let big = |n: usize| content_of(json!({"blocks": [
            {"name": "t", "text": {"markdown": format!("{n} {}", "x".repeat(900 << 10))}},
            {"name": "n", "chart": {"type": "TYPE_STAT", "title": "n", "data": {"columns": ["value"], "rows": [[0]]}}}]}));
        // nothing drains the stream: it stops taking sets once the backlog's high, and the pane keeps
        // up with what the extension sends
        for n in 0..60 {
            panes.note(&live, &mut view, PaneNote::Set(set_of(big(n))));
            panes.flush(&live, &mut view);
        }
        let sent = frames(&mut rx);
        assert!(stream.backlog() <= BACKLOG + MAX_FRAME, "{} bytes waiting", stream.backlog());
        assert!((4..=6).contains(&sent.len()), "{} sets sent", sent.len());
        assert!(view.dirty);
        // edits while it's behind apply to what's kept, and aren't sent
        panes.note(&live, &mut view, PaneNote::Edit(edit_of(row_edit(7))));
        assert!(frames(&mut rx).is_empty());
        // it drains: one set, all of it, the next seq
        let mut rx = stream.connect_for_test();
        panes.flush(&live, &mut view);
        let after = frames(&mut rx);
        assert_eq!(after.len(), 1);
        assert_eq!((after[0]["op"].as_str(), after[0]["seq"].as_u64()), (Some("set"), Some(sent.len() as u64)));
        assert!(after[0]["blocks"][0]["text"]["markdown"].as_str().unwrap().starts_with("59 "));
        assert_eq!(after[0]["blocks"][1]["chart"]["data"]["rows"][0][0], 7.0);
        // then edits go as they come again
        panes.note(&live, &mut view, PaneNote::Edit(edit_of(row_edit(8))));
        let patch = frames(&mut rx);
        assert_eq!((patch[0]["op"].as_str(), patch[0]["seq"].as_u64()), (Some("edit"), Some(sent.len() as u64 + 1)));
        assert!(!view.dirty);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The pane's frames to core, after `f` ran and any task it spawned had a moment.
    async fn after(rx: &mut mpsc::UnboundedReceiver<String>, f: impl FnOnce()) -> Vec<Value> {
        f();
        tokio::time::sleep(Duration::from_millis(50)).await;
        frames(rx)
    }

    fn pointer(seq: u64) -> Value {
        json!({"t": "pane", "id": "pane_1", "seq": seq, "op": "input",
               "event": {"kind": "pointer", "x": 0.5, "y": 0.5, "phase": "down", "button": "left", "clicks": 1}})
    }

    #[tokio::test]
    async fn remote_controls_input_passes_only_while_a_grant_holds() {
        let (panes, live, stream, dir) = test_pane("control");
        let mut rx = stream.connect_for_test();
        let reasons = |got: Vec<Value>| -> Vec<String> {
            got.iter().filter(|f| f["op"] == "refused").map(|f| f["reason"].as_str().unwrap().to_string()).collect()
        };
        // no grant: refused here, never asked of the extension
        assert_eq!(reasons(after(&mut rx, || panes.on_frame(pointer(0))).await), ["control is off"]);
        // a grant: it reaches the extension (which isn't running here, so the host says no)
        *live.control.lock().unwrap() =
            Some(Grant { until: unix_now() + 60, by: "james".into(), device: "iPhone".into(), n: 1 });
        let got = reasons(after(&mut rx, || panes.on_frame(pointer(1))).await);
        assert!(got.len() == 1 && got[0] != "control is off", "{got:?}");
        for kind in ["scroll", "key", "text"] {
            let mut f = pointer(2);
            f["event"] = json!({"kind": kind});
            f["seq"] = json!(match kind {
                "scroll" => 2,
                "key" => 3,
                _ => 4,
            });
            let got = reasons(after(&mut rx, || panes.on_frame(f)).await);
            assert!(got.len() == 1 && got[0] != "control is off", "{kind}: {got:?}");
        }
        // its time passed: refused again; a tap needs no grant
        live.control.lock().unwrap().as_mut().unwrap().until = unix_now() - 1;
        assert_eq!(reasons(after(&mut rx, || panes.on_frame(pointer(5))).await), ["control is off"]);
        let tap = json!({"t": "pane", "id": "pane_1", "seq": 6, "op": "input", "event": {"kind": "tap", "block": "b"}});
        let got = reasons(after(&mut rx, || panes.on_frame(tap)).await);
        assert!(got.len() == 1 && got[0] != "control is off", "{got:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn control_ends_on_a_stop_or_its_own_time_and_core_hears_it() {
        let (panes, live, stream, dir) = test_pane("uncontrol");
        let mut rx = stream.connect_for_test();
        let controlled = |got: Vec<Value>| -> Vec<Value> {
            got.into_iter().filter(|f| f["op"] == "controlled").map(|f| json!([f["until"], f["reason"]])).collect()
        };
        *live.control.lock().unwrap() =
            Some(Grant { until: unix_now() + 60, by: "james".into(), device: "iPhone".into(), n: 7 });
        // an older grant's end leaves a newer one alone
        assert!(controlled(after(&mut rx, || panes.end_control(&live, Some(6), "its time ran out")).await).is_empty());
        assert!(live.controlled());
        assert_eq!(
            controlled(after(&mut rx, || panes.end_control(&live, Some(7), "its time ran out")).await),
            [json!([null, "its time ran out"])]
        );
        assert!(live.control.lock().unwrap().is_none());
        // a stop from an app, through core: said whether or not a grant held, so the switch is right
        *live.control.lock().unwrap() =
            Some(Grant { until: unix_now() + 60, by: "james".into(), device: "iPhone".into(), n: 8 });
        let stop = json!({"t": "pane_ctl", "id": "pane_1", "op": "control", "signed": null});
        assert_eq!(controlled(after(&mut rx, || panes.on_frame(stop.clone())).await), [json!([null, "stopped"])]);
        assert_eq!(controlled(after(&mut rx, || panes.on_frame(stop)).await), [json!([null, "stopped"])]);
        assert!(!live.controlled());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_mac_app_and_next_count_as_pointman_open_by_their_exact_names() {
        let names = app_processes(None);
        assert!(names.contains(&"Pointman".into()), "the Mac app");
        assert!(names.contains(&"pointman-next".into()), "Pointman Next");
        for other in ["pointman", "Pointman Next", "pointman-next-debug", "pointman-node"] {
            assert!(!names.contains(&other.into()), "{other} isn't the app");
        }
        assert_eq!(app_processes(Some("Test".into())), ["Test"], "POINTMAN_APP_PROCESS's alone");
        assert_eq!(app_processes(Some(String::new())), names, "an empty one is unset");
    }

    #[tokio::test]
    async fn a_grant_is_refused_without_pointman_open_or_a_signature_check() {
        let (panes, _live, stream, dir) = test_pane("grant");
        let mut rx = stream.connect_for_test();
        let grant = json!({"t": "pane_ctl", "id": "pane_1", "op": "control",
                           "signed": {"device": "1A2B-3C4D-5E6F-7A8B", "payload": "{}", "signature": "x"}});
        let reason = |got: Vec<Value>| got.into_iter().find(|f| f["op"] == "controlled").map(|f| f["reason"].clone());
        TEST_APP_OPEN.store(false, Ordering::Relaxed);
        let got = reason(after(&mut rx, || panes.on_frame(grant.clone())).await);
        TEST_APP_OPEN.store(true, Ordering::Relaxed);
        assert_eq!(got, Some(json!("Pointman isn't open on m, so it couldn't show it's being controlled")));
        let got = reason(after(&mut rx, || panes.on_frame(grant)).await);
        assert_eq!(got, Some(json!("this node can't check a device's signature yet")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn resend_and_titles_go_through_the_panes_task() {
        let (panes, live, stream, dir) = test_pane("resend");
        let mut rx = stream.connect_for_test();
        let mut view = View::default();
        panes.note(&live, &mut view, PaneNote::Set(set_of(content_of(json!({"blocks": [{"name": "e", "empty": {}}]})))));
        assert_eq!(frames(&mut rx).len(), 1);
        // the frames task only marks it; the pane's task sends it
        panes.on_frame(json!({"t": "pane_ctl", "id": "pane_1", "op": "resend"}));
        panes.on_frame(json!({"t": "pane_ctl", "id": "pane_1", "op": "resend"}));
        assert!(frames(&mut rx).is_empty());
        panes.flush(&live, &mut view);
        let again = frames(&mut rx);
        assert_eq!(again.len(), 1, "two asks, one set");
        assert_eq!((again[0]["op"].as_str(), again[0]["seq"].as_u64()), (Some("set"), Some(1)));
        // an edit that can't apply is dropped whole, not sent
        let bad = edit_of(json!({"remove": "nothing"}));
        panes.note(&live, &mut view, PaneNote::Edit(bad));
        assert!(frames(&mut rx).is_empty());
        assert_eq!(live.dropped.load(Ordering::Relaxed), 1);
        let title = wire::PaneTitleRequest { title: "Three".into(), ..Default::default() };
        panes.note(&live, &mut view, PaneNote::Title(title));
        assert_eq!(frames(&mut rx)[0], json!({"t": "pane_ctl", "id": "pane_1", "op": "title", "title": "Three"}));
        // a get on a blocks pane: 404
        panes.on_frame(json!({"t": "pane_ctl", "id": "pane_1", "op": "get", "req": 4, "path": "index.html"}));
        tokio::time::sleep(Duration::from_millis(100)).await;
        let f = frames(&mut rx);
        assert_eq!(
            (f[0]["op"].as_str(), f[0]["status"].as_u64(), f[0]["seq"].as_u64()),
            (Some("file"), Some(404), Some(2))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A hosted call's stand-in engine and core (calls.rs): every request answered, every member mem_2.
    struct AnyEngine;

    impl crate::calls::Engine for AnyEngine {
        fn ask<'a>(&'a self, _: &'a str, _: Value) -> crate::extensions::BoxFuture<'a, Result<Value, String>> {
            Box::pin(async { Ok(json!({})) })
        }
    }

    struct AnyCore;

    impl crate::calls::Core for AnyCore {
        fn call<'a>(&'a self, _: &'static str, _: Value) -> crate::extensions::BoxFuture<'a, Result<(u16, Value), String>> {
            Box::pin(async { Ok((200, json!({"member": {"id": "mem_2"}}))) })
        }
    }

    /// A call's pane (VOICE-16) opens on the engine's host for a call hosted here, in its call's channel; another
    /// call's is refused; it's claimed back by its call; and its close is the hosted calls', so its agents stay in.
    #[tokio::test]
    async fn a_calls_pane_is_the_hosted_calls() {
        let dir = std::env::temp_dir().join(format!("mbn-callpane-{}", std::process::id()));
        let launch = super::super::host::Launch {
            node: "n".into(),
            machine: "m".into(),
            settings: json!({}),
            config_dir: dir.join("config/calls"),
            roots: vec![],
            env: vec![],
            python: None,
            sdk: None,
            uv: crate::uv::Uv::none("none in tests"),
        };
        let engine = Host::new(dir.join("engine"), super::super::engine::manifest(), &dir.join("state"), launch, Arc::new(NoMethods), None);
        let hosted = crate::calls::Hosted::new(Arc::new(AnyEngine), Arc::new(AnyCore));
        let start = json!({"call": {"id": "call_7"}, "channel": {"id": "ch_4159"}, "agents": [],
                           "startedBy": {"name": "james"}, "workspace": {"id": "ws_1"}});
        let cmd = Command { id: 1, kind: "call.start".into(), params: start, machine: None, created_at: None, created_by: None };
        assert_eq!(hosted.perform(&cmd).await.status, "done");
        let stream = Stream::new(crate::proto::Offer::default());
        let panes = Panes::new(stream.clone(), "m".into());
        panes.set_hosted(hosted.clone(), engine.clone());
        let told = Arc::new(AtomicBool::new(false));
        let t = told.clone();
        panes.on_call_closed(Arc::new(move |_: &str| t.store(true, Ordering::Relaxed)));

        let open = |pane: &str, call: &str| {
            let params = crate::jobs::wire(
                OPEN_KIND,
                &json!({"pane": pane, "call": call, "target": {"call": call}, "viewer": {"person": "james"}}),
            );
            Command { id: 2, kind: OPEN_KIND.into(), params, machine: None, created_at: None, created_by: None }
        };
        let cmd = open("pane_40", "call_7");
        let p: PaneOpenParams = jobparams::params(&cmd.params).unwrap();
        assert!(p.extension.id.is_empty() && p.call.as_option().is_some(), "{:?}", cmd.params);
        let (live, _notes) = panes.register(Some(engine.clone()), &cmd, &p).unwrap();
        assert_eq!(
            (live.ext.as_str(), live.open.as_str(), live.format, live.channel, live.hosted_call.as_deref()),
            ("calls", "call", Format::Call, Some(4159), Some("call_7"))
        );
        let cmd = open("pane_41", "call_8");
        let p: PaneOpenParams = jobparams::params(&cmd.params).unwrap();
        let refused = panes.register(Some(engine.clone()), &cmd, &p).err().unwrap();
        assert!(refused.contains("isn't hosted"), "{refused}");

        // the stream drops and comes back: it's claimed by its call, with no extension or open
        let mut rx = stream.connect_for_test();
        live.held.store(true, Ordering::Relaxed);
        panes.resume();
        let claim = frames(&mut rx).pop().unwrap();
        assert_eq!(claim["op"], "resume");
        let c = &claim["panes"][0];
        assert_eq!((c["id"].as_str(), c["call"].as_str()), (Some("pane_40"), Some("call_7")), "{claim}");
        assert!(c.get("extension").is_none() && c.get("open").is_none(), "{claim}");

        panes.close("pane_40", "closed", true, true);
        assert!(!told.load(Ordering::Relaxed), "a hosted call's agents leave when it ends, not with a pane");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_call_panes_reach_is_said_in_a_line() {
        let d = json!({"port": 7744, "addrs": ["192.168.1.20", "fd00::5"], "iroh": "e103f87a203379491b9d", "relay": "https://sin1.relay.pointman.network/"});
        assert_eq!(
            reach_line(&d),
            "port 7744, addresses [192.168.1.20, fd00::5], iroh e103f87a20, relay https://sin1.relay.pointman.network/"
        );
        assert_eq!(reach_line(&json!({"iroh": "abc"})), "port none, addresses [], iroh abc, relay none");
        assert_eq!(reach_line(&Value::Null), "nowhere: no listener and no iroh");
    }

    #[test]
    fn page_folders_are_the_extensions_own() {
        let (_panes, live, _stream, dir) = test_pane("folders");
        let host = &live.host;
        std::fs::create_dir_all(dir.join("package/pages")).unwrap();
        std::fs::create_dir_all(dir.join("state/demo/pages")).unwrap();
        let root = dir.join("package").canonicalize().unwrap();
        assert_eq!(page_folder(host, None).unwrap(), root);
        assert_eq!(page_folder(host, Some("pages")).unwrap(), root.join("pages"));
        // inside its state folder, never that folder itself (its log, its checkpoints)
        let state = dir.join("state/demo");
        assert!(page_folder(host, Some(state.join("pages").to_str().unwrap())).is_ok());
        assert!(page_folder(host, Some(state.to_str().unwrap())).unwrap_err().contains("isn't one of its own"));
        // out of its package, or the node's working folder: never
        assert!(page_folder(host, Some("..")).is_err());
        assert!(page_folder(host, Some("/")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_permitted_folders_are_the_packages() {
        let dir = std::env::temp_dir().join(format!("mbn-permfolders-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("shared")).unwrap();
        std::fs::write(
            dir.join("extension.toml"),
            "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"0.1.0\"\n\n[run]\ncommand = [\"true\"]\nruntime = \"binary\"\n\n\
             [permissions]\nfolders = [\".\", \"shared\"]\n",
        )
        .unwrap();
        let manifest = super::super::manifest::Manifest::load(&dir).unwrap();
        assert_eq!(manifest.permissions.folders, [".", "shared"]);
        let launch = super::super::host::Launch {
            node: "n".into(),
            machine: "m".into(),
            settings: json!({}),
            config_dir: dir.join("config/demo"),
            roots: vec![],
            env: vec![],
            python: None,
            sdk: None,
            uv: crate::uv::Uv::none("none in tests"),
        };
        let host = Host::new(dir.clone(), manifest, &dir.join("state"), launch, Arc::new(NoMethods), None);
        // "." is the package, not the node's working folder (`/` under launchd)
        let cwd = std::env::current_dir().unwrap();
        assert!(page_folder(&host, Some(cwd.to_str().unwrap())).unwrap_err().contains("isn't one of its own"));
        assert!(page_folder(&host, Some("shared")).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
