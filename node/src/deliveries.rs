//! Deliveries (docs/dev/deliveries.md): an `as_is` file from the machine it's on into another's inbox, node to
//! node over iroh when the two can reach each other (fileoffer.rs) and through core when they can't, as jobs core
//! chains: `file.offer` → `file.fetch`, else `file.upload` → `file.fetch` (PFE-18, thread 13661).
//!
//! - **`file.offer`** (the sender's node): the file, under `root` or a `[deliveries] send` folder, or one of the
//!   sending agent's own here (`delivery.by`'s folder, private home and scratch, as this node's own records have
//!   them: MB-873), hashed while it holds still and offered on the node's iroh endpoint. Its result says where:
//!   `{sha256, size, name, mime, rel, path, offer: {iroh, relay, addrs, key}}`, `offer` null when iroh is off here.
//! - **`file.fetch`** (the receiver's): the file in [`CHUNK`]s, [`LANES`] connections of [`EACH`] streams at once
//!   from the sender's node (or [`HTTP_RANGES`] range requests on core's link, `url`), each written where it goes
//!   in `<inbox>/.pointman/<sha256>.part`. The chunks that have landed are listed beside it (`<sha256>.json`, once
//!   their bytes are synced), so a drop, a restarted node, or the board after a direct try, carries on from there.
//!   A fetch that ends with none of it here leaves neither, and ones untouched for [`STALE`] are swept. It's hashed
//!   in order as it comes, checked against the sha256 once it's all in, and put in `<inbox>/<into>/<name>`, never
//!   over another file. A sender it can't reach directly within [`DIRECT_WITHIN`] (no direct path, or no way to it
//!   at all) is left to the board, which brings it in seconds.
//! - **`file.upload`** (the sender's, by the board, or a file an agent shares into a channel): the file up to core as
//!   push sends it (files.rs), from the same folders as an offer.
//!
//! A failed fetch says whether the board could still bring it: `result.board` is false when it's this node that
//! can't take it (no room, a name or folder it won't write), and core sends it no other way. One that gave up on
//! the direct path says what iroh tried, address by address (PFE-48), so a miss can be told apart from a firewall.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use buffa::{Enumeration, MessageName};
use buffa_types::google::protobuf::{Duration as PbDuration, Timestamp};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

use crate::compat::fs::FileExt;
use crate::config;
use crate::fileoffer::{self, Offered, Offers, RangeError, IDLE};
use crate::files::{self, Files};
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::stream::Stream;
use crate::terminals::Terminals;
use crate::types::pointman::v1::{
    file_fetch_result::Via, Delivery, FileFetchParams, FileFetchResult, FileOffer, FileOfferParams, FileOfferResult,
    FileUploadParams, FileUploadResult,
};

pub const OFFER: &str = "file.offer";
pub const FETCH: &str = "file.fetch";
pub const UPLOAD: &str = "file.upload";
pub const KINDS: [&str; 3] = [OFFER, FETCH, UPLOAD];

pub fn is_delivery_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// A fetch's unit: a range asked for, written, listed and hashed whole.
pub const CHUNK: u64 = 8 << 20;
/// Connections to the sender's node at once, and streams (a chunk each) on each.
pub const LANES: usize = 4;
pub const EACH: usize = 4;
/// Range requests on core's link at once (the board): 16 filled mac-m4's line from the bucket (26 MiB/s, 19 Oct).
pub const HTTP_RANGES: usize = 16;
/// How long a fetch over iroh waits for a direct path. Through a relay alone it's slower than the board: nixos →
/// mac-m4 on two networks went at 0.2–1 MB/s through n0's, and through our own in Singapore at 0.45 MB/s on average
/// (6 MB/s at best, its connection reset every 10–30 s), against 16 MB/s up to the board and 18–20 down (PFE-33,
/// thread 13661). With no direct path, it goes by the board.
pub const DIRECT_WITHIN: Duration = Duration::from_secs(10);
/// Rounds in a row that bring nothing before a fetch gives up; each waits 1, 2, 4 … 30 s first.
pub const TRIES: u32 = 8;
/// The landed chunks are synced and listed every this many bytes.
const SAVE_EVERY: u64 = 128 << 20;
/// `into`'s folders, at most.
const INTO_MOST: usize = 8;
/// What a job says while it runs, at most this often.
const SAID_EVERY: Duration = Duration::from_secs(2);
/// The work folder in the inbox: partial files and their lists.
const WORK: &str = ".pointman";

/// How a fetch goes: the module's constants, smaller in tests.
#[derive(Debug, Clone, Copy)]
pub struct Tuning {
    pub chunk: u64,
    pub lanes: usize,
    pub each: usize,
    pub http: usize,
    pub save_every: u64,
    pub say_every: Duration,
    /// The first wait before another round; it doubles, to at most 30 s.
    pub retry: Duration,
    /// How long a round waits for a direct path over iroh before it gives up on it (None: any path will do).
    pub direct_within: Option<Duration>,
    /// Rounds in a row that bring nothing before it gives up.
    pub tries: u32,
}

impl Default for Tuning {
    fn default() -> Self {
        Tuning {
            chunk: CHUNK,
            lanes: LANES,
            each: EACH,
            http: HTTP_RANGES,
            save_every: SAVE_EVERY,
            say_every: SAID_EVERY,
            retry: Duration::from_secs(1),
            direct_within: Some(DIRECT_WITHIN),
            tries: TRIES,
        }
    }
}

/// Why a job failed, and whether the board could still bring the file.
#[derive(Debug, PartialEq)]
pub struct Failure {
    pub message: String,
    pub board: bool,
}

/// This node can't take it: no other way will help.
fn here(message: impl Into<String>) -> Failure {
    Failure { message: message.into(), board: false }
}

/// The way it came failed: the board may bring it.
fn there(message: impl Into<String>) -> Failure {
    Failure { message: message.into(), board: true }
}

/// A delivery job's params, read through its kind's message: one of the wrong shape can't be taken any way.
fn read<T: DeserializeOwned + MessageName>(params: &Value) -> Result<T, Failure> {
    jobparams::params(params).map_err(here)
}

/// What a job that failed for good says: not by the board either (`{"board": false}`), as its kind's result.
fn refused(kind: &str) -> Value {
    match kind {
        OFFER => jobparams::value(&FileOfferResult { board: Some(false), ..Default::default() }),
        UPLOAD => jobparams::value(&FileUploadResult { board: Some(false), ..Default::default() }),
        _ => jobparams::value(&FileFetchResult { board: Some(false), ..Default::default() }),
    }
}

/// The agent a delivery's (or a share's) job is by, as core names it: whose own folders it may send from too.
fn by(delivery: Option<&Delivery>) -> Option<&str> {
    delivery.and_then(|d| d.by.as_option()).map(|m| m.name.as_str()).filter(|h| crate::sessions::valid_handle(h))
}

/// The file `path` names, if it's under one of `send` (agent.toml's `root` and `[deliveries] send`) or, for a job by
/// agent `by`, one of that agent's own folders here as `own` has them (its folder, private home and scratch: MB-873).
/// Nothing else. Two rules keep an agent's own folders to its work:
/// - one that is the machine's `home`, or holds it, doesn't count (an agent spawned in `~/`): the home's keys and
///   configs never go that way, and such an agent sends from `send` alone;
/// - under one, nothing hidden is sent: no part of the path below it may start with a dot (`.config`, `.ssh`, `.env`,
///   `.git`), as its private home holds its own board token (`.config/opencode/opencode.json`).
///
/// `~` is this machine's home; a refusal names full paths only, as an agent's `~` may be a home of its own (an
/// OpenCode agent's).
fn sendable_from(
    path: &str,
    send: &[PathBuf],
    own: Option<&OwnFolders>,
    by: Option<&str>,
    home: &Path,
) -> Result<PathBuf, Failure> {
    let given = Some(path).filter(|p| !p.trim().is_empty()).ok_or_else(|| here("no path"))?;
    let real_of = |folders: Vec<PathBuf>| -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = folders.iter().filter_map(|r| r.canonicalize().ok()).collect();
        out.sort();
        out.dedup();
        out
    };
    let roots = real_of(send.to_vec());
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let mine: Vec<PathBuf> = match (own, by) {
        (Some(own), Some(by)) => real_of(own(by)).into_iter().filter(|o| !home.starts_with(o)).collect(),
        _ => vec![],
    };
    if roots.is_empty() && mine.is_empty() {
        return Err(here("this machine sends from no folder: agent.toml has no `root` (or [deliveries] send)"));
    }
    let given = config::expand(Path::new(given));
    if !given.is_absolute() {
        return Err(here(format!("{}: give its full path (/…)", given.display())));
    }
    let real = given.canonicalize().map_err(|_| here(format!("{}: no such file", given.display())))?;
    if !real.is_file() {
        return Err(here(format!("{} isn't a file", given.display())));
    }
    if roots.iter().any(|r| real.starts_with(r)) {
        return Ok(real);
    }
    // a part below the folder that starts with a dot: a hidden folder or file
    let hidden = |o: &PathBuf| {
        let dotted = |below: &Path| below.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
        real.strip_prefix(o).map_or(true, dotted)
    };
    let under: Vec<&PathBuf> = mine.iter().filter(|o| real.starts_with(o)).collect();
    if under.iter().copied().any(|o| !hidden(o)) {
        return Ok(real);
    }
    if let Some(o) = under.first() {
        return Err(here(format!(
            "{} is hidden under @{}'s folder {}: nothing under a dot (.config, .ssh, .env, .git) is sent from an \
             agent's own folders",
            given.display(),
            by.unwrap_or_default(),
            o.display()
        )));
    }
    // which folders it may, so the sender can move the file there (loupe, thread 649 [18070]; MB-593)
    let mut may: Vec<&PathBuf> = roots.iter().chain(&mine).collect();
    may.sort();
    may.dedup();
    let may: Vec<String> = may.iter().map(|r| r.display().to_string()).collect();
    let whose = by.filter(|_| !mine.is_empty()).map(|h| format!(" (and @{h}'s own)")).unwrap_or_default();
    Err(here(format!("{} is outside the folders this machine sends from{whose}: {}", given.display(), may.join(", "))))
}

/// The way a fetch came (direct, local, board, already), as FileFetchResult's word.
fn via(word: &str) -> Option<buffa::EnumValue<Via>> {
    Via::from_proto_name(&format!("VIA_{}", word.to_uppercase())).map(Into::into)
}

/// An agent's own folders on this machine, by its handle, as this node's own records have them (MB-873): its folder,
/// its private home and its scratch (the waker's [`crate::wakes::Waker::own_folders`]). Never a folder a job names.
pub type OwnFolders = Arc<dyn Fn(&str) -> Vec<PathBuf> + Send + Sync>;

pub struct Options {
    pub stream: Arc<Stream>,
    pub terminals: Arc<Terminals>,
    pub offers: Arc<Offers>,
    /// Fetches waiting for the node offering their file to dial them back.
    pub backs: Arc<Backs>,
    pub files: Arc<Files>,
    /// Core's base URL, for its signed links.
    pub server: String,
    pub config: config::Deliveries,
    /// Whose own folders a job by an agent (its `delivery.by`) may send from too; None: only `config`'s.
    pub own: Option<OwnFolders>,
}

pub struct Deliveries {
    opts: Options,
    http: reqwest::Client,
    /// One fetch of a sha256 at a time: they'd share its partial file.
    fetching: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl Deliveries {
    pub fn new(opts: Options) -> Arc<Deliveries> {
        Arc::new(Deliveries { opts, http: files::http_client(HTTP_RANGES), fetching: Mutex::default() })
    }

    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let saying = Saying::new(self.opts.stream.clone(), cmd.id);
        let out = match cmd.kind.as_str() {
            OFFER => self.offer(&cmd.params, &saying).await,
            FETCH => self.fetch(&cmd.params, &saying).await,
            UPLOAD => self.upload(&cmd.params, &saying).await,
            other => Err(here(format!("not a delivery's job: {other}"))),
        };
        match out {
            Ok((message, result)) => Outcome { status: "done", message, result: Some(result) },
            Err(f) => {
                warn!("{}: {}", cmd.kind, f.message);
                Outcome { status: "failed", message: f.message, result: (!f.board).then(|| refused(&cmd.kind)) }
            }
        }
    }

    /// The file `path` names, if it's under a folder this node sends from, or one of agent `by`'s own here.
    fn sendable(&self, path: &str, by: Option<&str>) -> Result<PathBuf, Failure> {
        sendable_from(path, &self.opts.config.send, self.opts.own.as_ref(), by, &config::home())
    }

    async fn offer(&self, params: &Value, saying: &Saying) -> Result<(String, Value), Failure> {
        let p: FileOfferParams = read(params)?;
        let real = self.sendable(&p.path, by(p.delivery.as_option()))?;
        let name = name_of(&real);
        let before = std::fs::metadata(&real).map_err(|e| here(format!("{}: {e}", real.display())))?;
        let size = before.len();
        let sha = hash(&real, size, |done| {
            saying.say(Some(pct(done, size)), format!("hashing {name}: {} of {}", gb(done), gb(size)))
        })
        .await
        .map_err(|e| here(format!("hashing {}: {e}", real.display())))?;
        let after = std::fs::metadata(&real).map_err(|e| here(format!("{}: {e}", real.display())))?;
        if after.len() != size || fileoffer::mtime_of(&after) != fileoffer::mtime_of(&before) {
            return Err(here(format!("{name} changed while it was hashed: send it once it's finished")));
        }
        let key = self.opts.offers.offer(&sha, &real, &after);
        let mtime = fileoffer::mtime_of(&after);
        let offer = match self.opts.terminals.iroh_endpoint().await {
            Some(endpoint) => Some(jobparams::v1::<FileOffer>(&fileoffer::offer_of(&endpoint, &key)).map_err(here)?),
            None => None,
        };
        let rel = self
            .opts
            .config
            .root
            .as_ref()
            .and_then(|r| r.canonicalize().ok())
            .and_then(|r| real.strip_prefix(&r).ok().map(posix));
        let message = if offer.is_none() {
            format!("{name} ({}) hashed; iroh is off here, so it goes by the board", gb(size))
        } else {
            format!("{name} ({}) on offer over iroh", gb(size))
        };
        info!("files: {message}");
        let offered = FileOfferResult {
            sha256: Some(sha),
            size: Some(size),
            name: Some(name),
            mime: Some(crate::media::mime_of(&real)),
            rel,
            path: Some(real.to_string_lossy().into_owned()),
            mtime: Some(Timestamp { seconds: mtime.0 as i64, nanos: mtime.1 as i32, ..Default::default() }).into(),
            offer: offer.into(),
            ..Default::default()
        };
        Ok((message, jobparams::value(&offered)))
    }

    async fn upload(&self, params: &Value, saying: &Saying) -> Result<(String, Value), Failure> {
        let p: FileUploadParams = read(params)?;
        let real = self.sendable(&p.path, by(p.delivery.as_option()))?;
        let name = name_of(&real);
        let size = std::fs::metadata(&real).map(|m| m.len()).map_err(|e| here(format!("{}: {e}", real.display())))?;
        let started = Instant::now();
        let progress = |f: f64| saying.say(Some(f * 100.0), format!("uploading {name} to the board: {:.0}%", f * 100.0));
        let sha = self
            .opts
            .files
            .upload(&real, Some(&crate::media::mime_of(&real)), &progress)
            .await
            .map_err(|e| here(format!("uploading {name}: {e:#}")))?;
        let took = started.elapsed();
        let secs = took.as_secs_f64();
        let up = FileUploadResult {
            sha256: Some(sha),
            size: Some(size),
            seconds: Some(PbDuration::from(took)).into(),
            ..Default::default()
        };
        Ok((
            format!("{name} ({}) up to the board in {secs:.0} s, {:.1} MB/s", gb(size), mb_s(size, secs)),
            jobparams::value(&up),
        ))
    }

    async fn fetch(&self, params: &Value, saying: &Saying) -> Result<(String, Value), Failure> {
        let p: FileFetchParams = read(params)?;
        let sha = Some(p.sha256.as_str())
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
            .ok_or_else(|| here("no sha256"))?
            .to_string();
        let size = p.size.ok_or_else(|| here("no size"))?;
        let name = clean_name(&p.name)?;
        let into = clean_into(p.into.as_deref())?;
        let (inbox, folder) = folder_in(&self.opts.config.inbox, &into)?;

        let lock = self.fetching.lock().unwrap().entry(sha.clone()).or_default().clone();
        let _one = lock.lock().await;
        if let Some(there) = already(&folder, &name, size, &sha).await {
            let shown = there.to_string_lossy().into_owned();
            let kept = FileFetchResult {
                path: Some(shown.clone()),
                size: Some(size),
                sha256: Some(sha),
                via: via("already"),
                seconds: Some(PbDuration::default()).into(),
                ..Default::default()
            };
            return Ok((format!("{name} is in {shown} already"), jobparams::value(&kept)));
        }
        let from = p.from_machine.as_option().map_or("its machine", |m| m.name.as_str());
        let (source, way) = match p.url.as_deref().filter(|u| !u.is_empty()) {
            Some(url) => {
                let url = if url.starts_with('/') { format!("{}{url}", self.opts.server) } else { url.to_string() };
                (Source::Http { client: self.http.clone(), url }, "board")
            }
            None => {
                // the offer as the sending node wrote it (fileoffer::offer_of)
                let offer = jobparams::value(&*p.offer);
                let key = p.offer.key.as_deref().filter(|k| !k.is_empty());
                let id = Some(p.offer.iroh.as_str()).filter(|i| !i.is_empty());
                let (Some(key), Some(id)) = (key, id) else {
                    return Err(there(format!("{from} offers it over no iroh")));
                };
                let Some(endpoint) = self.opts.terminals.iroh_endpoint().await else {
                    return Err(there("iroh is off here (agent.toml's [terminals] iroh)"));
                };
                if id == endpoint.id().to_string() {
                    // from one agent to another on this machine: its own offer
                    let o = self.opts.offers.get(&sha, key).ok_or_else(|| there("it's not on offer here"))?;
                    (Source::Local(o), "local")
                } else {
                    let backs = Some(self.opts.backs.clone());
                    (Source::Iroh { endpoint, offer: offer.clone(), key: key.to_string(), backs }, "direct")
                }
            }
        };
        let work = inbox.join(WORK);
        std::fs::create_dir_all(&work).map_err(|e| here(format!("{}: {e}", work.display())))?;
        let busy: Vec<String> = {
            let fetching = self.fetching.lock().unwrap();
            fetching.iter().filter(|(_, one)| one.try_lock().is_err()).map(|(s, _)| s.clone()).collect()
        };
        let swept = sweep(&work, STALE, &busy);
        if swept > 0 {
            info!("files: {swept} partial files and lists untouched for 2 days swept from {}", work.display());
        }
        let source = Arc::new(source);
        let started = Instant::now();
        let tuning = Tuning::default();
        let fetched = fetch(source.clone(), &sha, size, &work, self.opts.config.min_free_gb, tuning, |have, rate| {
            saying.say(Some(pct(have, size)), format!("{name}: {} of {}, {rate:.0} MB/s", gb(have), gb(size)))
        })
        .await?;
        let landed = land(&fetched.part, &folder, &name)?;
        let _ = std::fs::remove_file(record_of(&work, &sha));
        if let Source::Iroh { endpoint, offer, key, .. } = &*source {
            // it's here: offered no more
            match fileoffer::dial(endpoint, offer).await {
                Ok(conn) => {
                    let _ = fileoffer::done(&conn, &sha, key).await;
                    conn.close(iroh::endpoint::VarInt::from_u32(0), b"");
                }
                Err(e) => warn!("files: telling {from} {name} is here: {e}"),
            }
        }
        let took = started.elapsed();
        let secs = took.as_secs_f64();
        let rate = mb_s(fetched.fetched, secs);
        let shown = landed.to_string_lossy().into_owned();
        let resumed = if fetched.fetched < size { format!(", {} of it here before", gb(size - fetched.fetched)) } else { String::new() };
        info!("files: {name} into {shown}: {} in {secs:.1} s, {rate:.1} MB/s ({way}{resumed})", gb(size));
        let got = FileFetchResult {
            path: Some(shown.clone()),
            size: Some(size),
            sha256: Some(sha),
            via: via(way),
            seconds: Some(PbDuration::from(took)).into(),
            mb_s: Some(rate),
            fetched: Some(fetched.fetched),
            ranges: Some(fetched.ranges),
            drops: Some(fetched.drops),
            way: fetched.way,
            ..Default::default()
        };
        Ok((
            format!("{name} into {shown}: {} in {secs:.0} s, {rate:.0} MB/s ({way}{resumed})", gb(size)),
            jobparams::value(&got),
        ))
    }
}

/// What a job says while it runs: PATCHed to core at most every [`SAID_EVERY`].
pub struct Saying {
    stream: Arc<Stream>,
    path: String,
    last: Mutex<Option<Instant>>,
}

impl Saying {
    fn new(stream: Arc<Stream>, id: i64) -> Saying {
        Saying { stream, path: format!("/v1/node/requests/{id}"), last: Mutex::default() }
    }

    fn say(&self, progress: Option<f64>, message: String) {
        {
            let mut last = self.last.lock().unwrap();
            if last.is_some_and(|t| t.elapsed() < SAID_EVERY) {
                return;
            }
            *last = Some(Instant::now());
        }
        let mut body = json!({"message": message});
        if let Some(p) = progress {
            body["progress"] = json!(((p * 10.0).round() / 10.0).clamp(0.0, 100.0));
        }
        let (stream, path) = (self.stream.clone(), self.path.clone());
        tokio::spawn(async move {
            let body = serde_json::value::to_raw_value(&body).expect("encodes");
            if let Err(e) = stream.call("PATCH", &path, &Map::new(), &Default::default(), Some(&body)).await {
                tracing::debug!("PATCH {path}: {e:?}");
            }
        });
    }
}

// ---------------------------------------------------------------- the fetch

/// Where a fetch's ranges come from.
pub enum Source {
    /// The sender's node over iroh: its offer, `{iroh, relay, addrs, key}`, and where it can dial this node back
    /// (none: it isn't asked to).
    Iroh { endpoint: iroh::Endpoint, offer: Value, key: String, backs: Option<Arc<Backs>> },
    /// This node's own offer: a delivery from one agent to another on this machine.
    Local(Offered),
    /// Core's signed link (the board).
    Http { client: reqwest::Client, url: String },
}

/// What a round's workers share a way through: one connection, the open file, or the client.
enum Lane {
    Iroh(iroh::endpoint::Connection),
    Local(Arc<std::fs::File>),
    Http,
}

/// A fetch done: its partial file, whole and checked.
#[derive(Debug)]
pub struct Fetched {
    pub part: PathBuf,
    /// Bytes fetched this time (less than the size when it carried on from before).
    pub fetched: u64,
    pub ranges: u64,
    /// Rounds that ended in a drop.
    pub drops: u32,
    /// The path the last round's bytes took over iroh (`ip 192.168.1.20:52011`, `relay …`), if they did.
    pub way: Option<String>,
}

/// The chunks that have landed, as `<sha256>.json` lists them: runs of chunk numbers, `[first, past]`.
#[derive(Serialize, Deserialize, Default)]
struct Record {
    sha256: String,
    size: u64,
    chunk: u64,
    done: Vec<(u64, u64)>,
}

fn record_of(work: &Path, sha: &str) -> PathBuf {
    work.join(format!("{sha}.json"))
}

fn part_of(work: &Path, sha: &str) -> PathBuf {
    work.join(format!("{sha}.part"))
}

/// A fetch's partial file and its list, removed when the fetch ends with none of it here, a failure or a cancelled
/// job alike: what's kept is only ever something to carry on from (MB-908: parts of zeros at full size, left by
/// fetches that never got a byte, and by ones refused for room).
struct Leftovers {
    run: Arc<Run>,
    part: PathBuf,
    /// Handed on whole: it's the caller's to put in place.
    kept: bool,
}

impl Leftovers {
    /// Whether any of its chunks are here, from this fetch or one before.
    fn landed(&self) -> bool {
        !self.run.done.lock().unwrap().0.is_empty()
    }
}

impl Drop for Leftovers {
    fn drop(&mut self) {
        if !self.kept && !self.landed() {
            let _ = std::fs::remove_file(&self.part);
            let _ = std::fs::remove_file(&self.run.record);
        }
    }
}

/// How long a partial file and its list are kept untouched before a fetch sweeps them away: past an offer's day
/// ([`fileoffer::KEPT`]) the fetch they were for won't be carried on (MB-908: halves of 100 MB cutouts from
/// cancelled fetches, kept 11 days).
const STALE: Duration = Duration::from_secs(2 * 24 * 3600);

/// The inbox work folder's partial files and lists (`<sha256>.part`, `.json`, `.json.new`) untouched for `stale`,
/// removed, but for the sha256s in `busy` (being fetched now, an old part carried on from included); nothing else
/// in it is. How many went.
fn sweep(work: &Path, stale: Duration, busy: &[String]) -> usize {
    let Ok(entries) = std::fs::read_dir(work) else { return 0 };
    let ours = |name: &str| {
        let sha = [".part", ".json", ".json.new"].iter().find_map(|ext| name.strip_suffix(ext));
        sha.is_some_and(|s| {
            s.len() == 64
                && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                && !busy.iter().any(|b| b == s)
        })
    };
    let mut gone = 0;
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(meta) = e.metadata() else { continue };
        let idle = meta.modified().ok().and_then(|m| m.elapsed().ok());
        if meta.is_file() && ours(&name) && idle.is_some_and(|i| i >= stale) && std::fs::remove_file(e.path()).is_ok() {
            gone += 1;
        }
    }
    gone
}

fn runs(set: &BTreeSet<u64>) -> Vec<(u64, u64)> {
    let mut out: Vec<(u64, u64)> = Vec::new();
    for &i in set {
        match out.last_mut() {
            Some((_, past)) if *past == i => *past = i + 1,
            _ => out.push((i, i + 1)),
        }
    }
    out
}

/// One fetch's state, shared by its workers.
struct Run {
    sha256: String,
    size: u64,
    chunks: u64,
    tuning: Tuning,
    part: Arc<std::fs::File>,
    record: PathBuf,
    todo: Mutex<VecDeque<u64>>,
    /// Landed chunks, and bytes landed since they were last listed.
    done: Mutex<(BTreeSet<u64>, u64)>,
    /// The hasher hears of each chunk as it lands.
    hashing: Mutex<std::sync::mpsc::Sender<u64>>,
    fetched: AtomicU64,
    ranges: AtomicU64,
    saving: tokio::sync::Mutex<()>,
    way: Mutex<Option<String>>,
    /// Whether a round has had a connection to the sender's node.
    reached: AtomicBool,
}

impl Run {
    fn span(&self, i: u64) -> (u64, u64) {
        let offset = i * self.tuning.chunk;
        (offset, self.tuning.chunk.min(self.size - offset))
    }

    fn have(&self) -> u64 {
        let done = self.done.lock().unwrap();
        done.0.iter().map(|&i| self.span(i).1).sum()
    }

    /// A block written where it goes.
    async fn write(&self, at: u64, block: Vec<u8>) -> Result<(), String> {
        let part = self.part.clone();
        tokio::task::spawn_blocking(move || part.write_all_at(&block, at))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("writing it here: {e}"))
    }

    /// Chunk `i` is all here: listed (every [`Tuning::save_every`]), and hashed in its turn.
    async fn landed(&self, i: u64) -> Result<(), RangeError> {
        let length = self.span(i).1;
        let save = {
            let mut done = self.done.lock().unwrap();
            done.0.insert(i);
            done.1 += length;
            let due = done.1 >= self.tuning.save_every;
            if due {
                done.1 = 0;
            }
            due
        };
        let _ = self.hashing.lock().unwrap().send(i);
        self.fetched.fetch_add(length, Ordering::Relaxed);
        self.ranges.fetch_add(1, Ordering::Relaxed);
        if save {
            self.save().await.map_err(RangeError::Here)?;
        }
        Ok(())
    }

    /// The landed chunks listed, once their bytes are on the disk.
    async fn save(&self) -> Result<(), String> {
        let _one = self.saving.lock().await;
        let done = runs(&self.done.lock().unwrap().0);
        let (part, record) = (self.part.clone(), self.record.clone());
        let r = Record { sha256: self.sha256.clone(), size: self.size, chunk: self.tuning.chunk, done };
        tokio::task::spawn_blocking(move || -> std::io::Result<()> {
            part.sync_data()?;
            let tmp = record.with_extension("json.new");
            std::fs::write(&tmp, serde_json::to_vec(&r).unwrap_or_default())?;
            std::fs::rename(&tmp, &record)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("keeping what's here: {e}"))
    }
}

/// The chunks of `run`'s file that haven't landed, fetched from `source` until there are none: rounds of
/// workers, each round's ways made again after a drop, until one brings nothing [`TRIES`] times in a row.
/// Hashed in order as they land, then checked.
pub async fn fetch(
    source: Arc<Source>,
    sha256: &str,
    size: u64,
    work: &Path,
    min_free_gb: f64,
    tuning: Tuning,
    progress: impl Fn(u64, f64) + Send + Sync,
) -> Result<Fetched, Failure> {
    let (part_path, record) = (part_of(work, sha256), record_of(work, sha256));
    let chunk = tuning.chunk;
    let chunks = size.div_ceil(chunk);
    let kept: Option<Record> = std::fs::read(&record).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let kept = kept.filter(|r| r.sha256 == sha256 && r.size == size && r.chunk == chunk && part_path.exists());
    let done: BTreeSet<u64> = kept
        .iter()
        .flat_map(|r| r.done.iter().flat_map(|&(a, b)| a..b.min(chunks)))
        .collect();
    let have: u64 = done.iter().map(|&i| chunk.min(size - i * chunk)).sum();
    // before the partial file is made: a fetch refused for room leaves none (MB-908)
    room(work, size - have, min_free_gb)?;
    let part = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(kept.is_none())
        .open(&part_path)
        .map_err(|e| here(format!("{}: {e}", part_path.display())))?;
    part.set_len(size).map_err(|e| here(format!("{}: {e}", part_path.display())))?;

    let part = Arc::new(part);
    let (tx, rx) = std::sync::mpsc::channel();
    for &i in &done {
        let _ = tx.send(i);
    }
    let hasher = {
        let part = part.clone();
        tokio::task::spawn_blocking(move || hash_in_order(&part, size, chunk, rx))
    };
    let todo: VecDeque<u64> = (0..chunks).filter(|i| !done.contains(i)).collect();
    let run = Arc::new(Run {
        sha256: sha256.to_string(),
        size,
        chunks,
        tuning,
        part,
        record,
        todo: Mutex::new(todo),
        done: Mutex::new((done, 0)),
        hashing: Mutex::new(tx),
        fetched: AtomicU64::new(0),
        ranges: AtomicU64::new(0),
        saving: tokio::sync::Mutex::new(()),
        way: Mutex::default(),
        reached: AtomicBool::new(false),
    });
    let mut leftovers = Leftovers { run: run.clone(), part: part_path.clone(), kept: false };
    if have > 0 {
        info!("files: {} of {} here already; carrying on", gb(have), gb(size));
    }

    // what's said while it comes: what's here, and how fast it's coming
    let started = Instant::now();
    let said = {
        let run = run.clone();
        let progress = &progress;
        async move {
            loop {
                tokio::time::sleep(tuning.say_every).await;
                let rate = mb_s(run.fetched.load(Ordering::Relaxed), started.elapsed().as_secs_f64());
                progress(run.have(), rate);
            }
        }
    };
    let rounds = rounds(&run, &source);
    let ended = tokio::select! {
        r = rounds => r,
        _ = said => unreachable!("it says until the rounds end"),
    };
    let drops = match ended {
        Ok(drops) => drops,
        Err(f) => {
            if leftovers.landed() {
                let _ = run.save().await;
            }
            return Err(f);
        }
    };
    let _ = run.save().await;
    // every chunk's landed: the hasher has them all
    let tx = std::mem::replace(&mut *run.hashing.lock().unwrap(), std::sync::mpsc::channel().0);
    drop(tx);
    let got = hasher.await.map_err(|e| here(e.to_string()))?.map_err(|e| here(format!("hashing it here: {e}")))?;
    if got != sha256 {
        let _ = std::fs::remove_file(&part_path);
        let _ = std::fs::remove_file(&run.record);
        return Err(there(format!("its sha256 is {}…, not {}…", &got[..12], &sha256[..12])));
    }
    let way = run.way.lock().unwrap().clone();
    leftovers.kept = true;
    Ok(Fetched {
        part: part_path,
        fetched: run.fetched.load(Ordering::Relaxed),
        ranges: run.ranges.load(Ordering::Relaxed),
        drops,
        way,
    })
}

/// Rounds until every chunk's landed: how many ended in a drop.
async fn rounds(run: &Arc<Run>, source: &Arc<Source>) -> Result<u32, Failure> {
    let (mut tries, mut drops) = (0u32, 0u32);
    loop {
        if run.todo.lock().unwrap().is_empty() {
            return Ok(drops);
        }
        let before = run.fetched.load(Ordering::Relaxed);
        match round(run, source).await {
            Ok(()) => continue,
            Err(RangeError::Refused(e)) => return Err(there(format!("it didn't come: it says {e}"))),
            Err(RangeError::Here(e)) => return Err(here(e)),
            Err(RangeError::Indirect(e)) => return Err(there(e)),
            Err(RangeError::Lost(e)) => {
                drops += 1;
                if run.fetched.load(Ordering::Relaxed) > before {
                    tries = 0;
                }
                tries += 1;
                if tries >= run.tuning.tries {
                    return Err(there(format!("it stopped coming: {e} ({tries} tries)")));
                }
                let wait = (run.tuning.retry * (1u32 << (tries - 1).min(5))).min(Duration::from_secs(30));
                let here = run.done.lock().unwrap().0.len();
                info!("files: {e}; again in {:.0?} ({here} of {} chunks here)", wait, run.chunks);
                tokio::time::sleep(wait).await;
            }
        }
    }
}

/// One round: its ways made, and workers on each taking chunks until there are none or their way fails.
async fn round(run: &Arc<Run>, source: &Arc<Source>) -> Result<(), RangeError> {
    let (lanes, each) = match &**source {
        Source::Iroh { endpoint, offer, key, backs } => {
            // Its first contact waits no longer than a direct path would take: an offer of addresses on another
            // network, with no relay to punch through, never answers (MB-908: 8 dials of 30 s each, then the
            // board's in 1-4 s). Once it's been reached, a drop is dialled again as before.
            let first_contact = run.tuning.direct_within.filter(|_| !run.reached.load(Ordering::Relaxed));
            let within = first_contact.map_or(IDLE, |w| w.min(IDLE));
            let dials = (0..run.tuning.lanes).map(|_| fileoffer::dial_within(endpoint, offer, within));
            let mut lanes = Vec::new();
            let mut why = None;
            for d in futures_util::future::join_all(dials).await {
                match d {
                    Ok(c) => lanes.push(Lane::Iroh(c)),
                    Err(e) => why = Some(e),
                }
            }
            if lanes.is_empty() {
                return Err(match why.unwrap_or(RangeError::Lost("no way to it".into())) {
                    RangeError::Lost(e) if first_contact.is_some() => {
                        RangeError::Indirect(format!("couldn't reach it directly ({e})"))
                    }
                    e => e,
                });
            }
            run.reached.store(true, Ordering::Relaxed);
            let verdict = match (run.tuning.direct_within, &lanes[0]) {
                (Some(within), Lane::Iroh(first)) => {
                    let ask = Ask { first, endpoint, backs: backs.as_ref(), sha256: &run.sha256, key, lanes: run.tuning.lanes };
                    Some((within, direct_or_back(ask, within).await))
                }
                _ => None,
            };
            let close = |lanes: &[Lane]| {
                for lane in lanes {
                    if let Lane::Iroh(c) = lane {
                        c.close(iroh::endpoint::VarInt::from_u32(0), b"no direct path");
                    }
                }
            };
            match verdict {
                None | Some((_, Ok(None))) => {}
                Some((_, Ok(Some(back)))) => {
                    // dialled back from there: those are the lanes
                    close(&lanes);
                    lanes = back.into_iter().map(Lane::Iroh).collect();
                }
                Some((within, Err((seen, back)))) => {
                    close(&lanes);
                    let secs = within.as_secs_f64();
                    let tried = tried(offer, endpoint, &seen);
                    return Err(RangeError::Indirect(format!(
                        "no direct path to it in {secs:.0} s, only a relay (slower than the board): {tried}{back}"
                    )));
                }
            }
            (lanes, run.tuning.each)
        }
        Source::Local(o) => {
            if !o.unchanged() {
                return Err(RangeError::Refused("it's changed since it was offered".into()));
            }
            let f = std::fs::File::open(&o.path).map_err(|e| RangeError::Refused(format!("{}: {e}", o.path.display())))?;
            (vec![Lane::Local(Arc::new(f))], 2)
        }
        Source::Http { .. } => (vec![Lane::Http], run.tuning.http),
    };
    let lanes: Vec<Arc<Lane>> = lanes.into_iter().map(Arc::new).collect();
    let mut workers = JoinSet::new();
    for lane in &lanes {
        for _ in 0..each {
            workers.spawn(work(run.clone(), source.clone(), lane.clone()));
        }
    }
    let mut first = None;
    while let Some(ended) = workers.join_next().await {
        match ended {
            Ok(Ok(())) => {}
            Ok(Err(e @ (RangeError::Refused(_) | RangeError::Here(_) | RangeError::Indirect(_)))) => {
                workers.abort_all();
                first = Some(e);
                break;
            }
            Ok(Err(e)) => {
                first.get_or_insert(e);
            }
            Err(e) if e.is_cancelled() => {}
            Err(e) => {
                first.get_or_insert(RangeError::Lost(e.to_string()));
            }
        }
    }
    while workers.join_next().await.is_some() {}
    for lane in &lanes {
        if let Lane::Iroh(c) = &**lane {
            let paths = c.paths();
            if let Some(p) = paths.iter().find(|p| p.is_selected()) {
                let kind = if p.is_relay() { "relay" } else { "ip" };
                *run.way.lock().unwrap() = Some(format!("{kind} {:?}", p.remote_addr()));
            }
            c.close(iroh::endpoint::VarInt::from_u32(0), b"");
        }
    }
    match first {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Whether a connection has a direct way now: iroh says it chose an IP path, or one is open and no slower than its
/// relay, which is the way iroh chooses. iroh records its choice on each connection, but on a fetch's other lanes to
/// the same peer it can go unrecorded (PFE-48, thread 15638 [16058]: four lanes, each opened over the LAN at its
/// handshake, the choice on one), and a fetch that looked only for the record gave the LAN up after 10 s.
fn direct_now(conn: &iroh::endpoint::Connection) -> bool {
    let paths = conn.paths();
    if paths.iter().any(|p| p.is_selected() && p.is_ip()) {
        return true;
    }
    let relay = paths.iter().filter(|p| p.is_relay()).map(|p| p.rtt()).min();
    paths.iter().filter(|p| p.is_ip()).any(|p| relay.is_none_or(|r| p.rtt() <= r))
}

/// What a round waiting for a direct way has to go on.
struct Ask<'a> {
    first: &'a iroh::endpoint::Connection,
    endpoint: &'a iroh::Endpoint,
    backs: Option<&'a Arc<Backs>>,
    sha256: &'a str,
    key: &'a str,
    lanes: usize,
}

/// A direct way for a round within `within`: the lanes it dialled, once theirs is direct (None), or connections the
/// sender dialled back (Some). When the first lane's handshake went by a relay, the sender's asked at once to
/// dial back (PFE-48, thread 15638: a firewall there, NixOS's, lets in only what it sent for, so this node's dial
/// gets through only if hole punching does, which missed 13 times in 13 on James's Wi-Fi; dialled out, it went
/// direct at 54 MB/s). When neither comes, what iroh tried, and how the dial-back went.
async fn direct_or_back(ask: Ask<'_>, within: Duration) -> Result<Option<Vec<iroh::endpoint::Connection>>, (Vec<Seen>, String)> {
    use futures_util::StreamExt;
    use iroh::endpoint::PathEvent;
    let conn = ask.first;
    let mut events = conn.path_events();
    let mut seen: Vec<Seen> = Vec::new();
    for p in conn.paths().iter().filter(|p| p.is_ip()) {
        Seen::opened(&mut seen, p.remote_addr(), p.local_addr());
    }
    if direct_now(conn) {
        return Ok(None);
    }
    let until = tokio::time::Instant::now() + within;
    // dialled back: asked for at once, its connections kept as they come
    let (mut back, mut said) = (None, String::new());
    if let Some(backs) = ask.backs {
        let (waiting, rx) = backs.wait(ask.sha256, ask.key, conn.remote_id());
        let here = fileoffer::here_of(ask.endpoint);
        match tokio::time::timeout(within, fileoffer::ask_back(conn, ask.sha256, ask.key, &here, ask.lanes)).await {
            Ok(Ok(())) => back = Some((waiting, rx)),
            Ok(Err(e)) => said = format!("; asked to dial back, it said {e}"),
            Err(_) => said = "; asked to dial back, no answer".to_string(),
        }
    }
    let mut came: Vec<iroh::endpoint::Connection> = Vec::new();
    let mut direct_since: Option<tokio::time::Instant> = None;
    loop {
        if direct_now(conn) {
            return Ok(None);
        }
        let now = tokio::time::Instant::now();
        if came.iter().any(direct_now) {
            // a moment for the rest of them, then go
            let since = *direct_since.get_or_insert(now);
            if came.len() >= ask.lanes || now - since >= BACK_GRACE || now >= until {
                return Ok(Some(came.into_iter().filter(direct_now).collect()));
            }
        }
        if now >= until {
            if back.is_some() {
                said = match came.len() {
                    0 => "; asked to dial back, none came".to_string(),
                    n => format!("; dialled back {n} times, none of them direct"),
                };
            }
            return Err((seen, said));
        }
        let tick = tokio::time::sleep(Duration::from_millis(50).min(until - now));
        let next = async {
            match back.as_mut() {
                Some((_, rx)) => rx.recv().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            Some(event) = events.next() => match event {
                PathEvent::Opened { remote_addr, local_addr, .. } if remote_addr.is_ip() => {
                    Seen::opened(&mut seen, &remote_addr, &local_addr);
                }
                PathEvent::Closed { remote_addr, local_addr, .. } if remote_addr.is_ip() => {
                    Seen::opened(&mut seen, &remote_addr, &local_addr).closed = true
                }
                _ => {}
            },
            Some(c) = next => came.push(c),
            _ = tick => {}
        }
    }
}

/// How long a round that has one direct dialled-back connection waits for the rest it asked for.
const BACK_GRACE: Duration = Duration::from_millis(500);

/// Fetches waiting for the node offering their file to dial them back (fileoffer.rs `back`), by the offer's key:
/// its sha256, the node it's asked of, and where its connections go.
#[derive(Default)]
pub struct Backs {
    waiting: Mutex<HashMap<String, Waited>>,
}

/// What a waiting fetch takes a dial-back from: its file's sha256, from the node asked.
struct Waited {
    sha256: String,
    from: iroh::EndpointId,
    to: tokio::sync::mpsc::UnboundedSender<iroh::endpoint::Connection>,
}

/// A fetch's place in [`Backs`], given up when it's dropped.
struct Waiting {
    backs: Arc<Backs>,
    key: String,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.backs.waiting.lock().unwrap().remove(&self.key);
    }
}

impl Backs {
    pub fn new() -> Arc<Backs> {
        Arc::default()
    }

    /// The dialled-back protocol on this node's endpoint: a connection whose first stream names a fetch that's
    /// waiting goes to it; any other is closed.
    pub fn also(self: &Arc<Self>) -> crate::irohpaths::Also {
        let me = self.clone();
        (fileoffer::BACK_ALPN, Arc::new(move |conn| Box::pin(me.clone().take(conn))))
    }

    fn wait(
        self: &Arc<Self>,
        sha256: &str,
        key: &str,
        from: iroh::EndpointId,
    ) -> (Waiting, tokio::sync::mpsc::UnboundedReceiver<iroh::endpoint::Connection>) {
        let (to, rx) = tokio::sync::mpsc::unbounded_channel();
        self.waiting.lock().unwrap().insert(key.to_string(), Waited { sha256: sha256.to_string(), from, to });
        (Waiting { backs: self.clone(), key: key.to_string() }, rx)
    }

    async fn take(self: Arc<Self>, conn: iroh::endpoint::Connection) {
        use tokio::io::AsyncBufReadExt;
        let peer = conn.remote_id().fmt_short().to_string();
        let hello = async {
            let (_send, recv) = conn.accept_bi().await.map_err(|e| e.to_string())?;
            let mut line = String::new();
            let mut r = tokio::io::BufReader::new(tokio::io::AsyncReadExt::take(recv, fileoffer::ASK_MOST));
            r.read_line(&mut line).await.map_err(|e| e.to_string())?;
            serde_json::from_str::<Value>(line.trim()).map_err(|_| "not a hello".to_string())
        };
        let v = match tokio::time::timeout(IDLE, hello).await {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => return debug!("files: a dial-back from {peer}: {e}"),
            Err(_) => return debug!("files: a dial-back from {peer}: no hello in {} s", IDLE.as_secs()),
        };
        let (sha, key) = (v["sha256"].as_str().unwrap_or_default(), v["key"].as_str().unwrap_or_default());
        // the offer's key and sha256, from the node it was asked of (shipwright, 15638 [16119]): anyone else's goes
        let from = conn.remote_id();
        let to = self.waiting.lock().unwrap().get(key).filter(|w| w.sha256 == sha && w.from == from).map(|w| w.to.clone());
        match to {
            Some(tx) => {
                fileoffer::widen(&conn);
                let _ = tx.send(conn);
            }
            None => {
                debug!("files: a dial-back from {peer} for no fetch waiting here; closed");
                conn.close(iroh::endpoint::VarInt::from_u32(1), b"not waited for");
            }
        }
    }
}

/// A direct path iroh opened while a fetch waited for one: to where, from where, and whether it closed again.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub to: String,
    pub from: String,
    pub closed: bool,
}

impl Seen {
    fn opened<'a>(seen: &'a mut Vec<Seen>, to: &iroh::TransportAddr, from: &iroh::endpoint::LocalTransportAddr) -> &'a mut Seen {
        let to = match to {
            iroh::TransportAddr::Ip(addr) => addr.to_string(),
            other => other.to_string(),
        };
        let from = match from {
            iroh::endpoint::LocalTransportAddr::Ip(Some(ip)) => ip.to_string(),
            _ => "?".to_string(),
        };
        let at = match seen.iter().position(|s| s.to == to && s.from == from) {
            Some(at) => at,
            None => {
                seen.push(Seen { to, from, closed: false });
                seen.len() - 1
            }
        };
        &mut seen[at]
    }
}

/// What iroh tried before a fetch gave up on a direct path (PFE-48, thread 15638): the addresses the sender offered,
/// this node's own, and each direct path that opened, so a miss on a LAN says whether anything answered at all.
fn tried(offer: &Value, endpoint: &iroh::Endpoint, seen: &[Seen]) -> String {
    let list = |v: Vec<String>| if v.is_empty() { "none".to_string() } else { v.join(", ") };
    let offered = offer["addrs"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from);
    let here = endpoint.addr().ip_addrs().map(|a| a.to_string()).collect();
    let paths = if seen.is_empty() {
        "no direct path opened".to_string()
    } else {
        let each = seen.iter().map(|s| format!("{} from {}{}", s.to, s.from, if s.closed { ", closed" } else { "" }));
        format!("direct paths opened: {}", list(each.collect()))
    };
    format!("it offered {}; here {}; {paths}", list(offered.collect()), list(here))
}

/// A worker: chunks one after another on its way, until there are none, or its way fails (the chunk it had
/// goes back for another).
async fn work(run: Arc<Run>, source: Arc<Source>, lane: Arc<Lane>) -> Result<(), RangeError> {
    loop {
        let Some(i) = run.todo.lock().unwrap().pop_front() else { return Ok(()) };
        let (offset, length) = run.span(i);
        let got = match (&*lane, &*source) {
            (Lane::Iroh(conn), Source::Iroh { key, .. }) => {
                fileoffer::range(conn, &run.sha256, key, offset, length, |at, block| run.write(at, block)).await
            }
            (Lane::Local(file), _) => local_range(&run, file, offset, length).await,
            (Lane::Http, Source::Http { client, url }) => http_range(&run, client, url, offset, length).await,
            _ => Err(RangeError::Here("a way that isn't its source's".into())),
        };
        match got {
            Ok(()) => run.landed(i).await?,
            Err(e) => {
                run.todo.lock().unwrap().push_front(i);
                return Err(e);
            }
        }
    }
}

/// A range of this node's own offered file.
async fn local_range(run: &Run, file: &Arc<std::fs::File>, offset: u64, length: u64) -> Result<(), RangeError> {
    let f = file.clone();
    let block = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
        let mut buf = vec![0u8; length as usize];
        f.read_exact_at(&mut buf, offset)?;
        Ok(buf)
    })
    .await
    .map_err(|e| RangeError::Here(e.to_string()))?
    .map_err(|e| RangeError::Refused(format!("reading it: {e}")))?;
    run.write(offset, block).await.map_err(RangeError::Here)
}

/// A range from core's link: a 206 with those bytes (a 200 only when the range is the whole file).
async fn http_range(run: &Run, client: &reqwest::Client, url: &str, offset: u64, length: u64) -> Result<(), RangeError> {
    let lost = |e: String| RangeError::Lost(e);
    let end = offset + length - 1;
    let r = tokio::time::timeout(IDLE, client.get(url).header("Range", format!("bytes={offset}-{end}")).send())
        .await
        .map_err(|_| lost(format!("the board didn't answer within {} s", IDLE.as_secs())))?
        .map_err(|e| lost(format!("the board: {}", e.without_url())))?;
    match r.status().as_u16() {
        206 => {}
        200 if offset == 0 && length == run.size => {}
        s @ (400..=499) => return Err(RangeError::Refused(format!("the board answered {s}"))),
        s => return Err(lost(format!("the board answered {s}"))),
    }
    let mut r = r;
    let (mut got, mut block) = (0u64, Vec::with_capacity(length.min(4 << 20) as usize));
    loop {
        let piece = tokio::time::timeout(IDLE, r.chunk())
            .await
            .map_err(|_| lost(format!("nothing came from the board for {} s", IDLE.as_secs())))?
            .map_err(|e| lost(format!("the board: {}", e.without_url())))?;
        let Some(piece) = piece else { break };
        if got + (block.len() + piece.len()) as u64 > length {
            return Err(lost(format!("more than the {length} bytes asked for")));
        }
        block.extend_from_slice(&piece);
        if block.len() >= 4 << 20 {
            let full = std::mem::take(&mut block);
            let n = full.len() as u64;
            run.write(offset + got, full).await.map_err(RangeError::Here)?;
            got += n;
        }
    }
    if !block.is_empty() {
        let n = block.len() as u64;
        run.write(offset + got, block).await.map_err(RangeError::Here)?;
        got += n;
    }
    if got != length {
        return Err(lost(format!("{got} bytes of {length}")));
    }
    Ok(())
}

/// The part's sha256, chunk by chunk in order as each lands (each chunk's number comes on `landed`, in any
/// order, the ones here from before first): an error if a chunk can't be read back, `Err` too when `landed`
/// closes before they're all in.
fn hash_in_order(
    part: &std::fs::File,
    size: u64,
    chunk: u64,
    landed: std::sync::mpsc::Receiver<u64>,
) -> std::io::Result<String> {
    let chunks = size.div_ceil(chunk);
    let (mut h, mut next, mut waiting) = (Sha256::new(), 0u64, BTreeSet::new());
    let mut buf = vec![0u8; chunk as usize];
    while next < chunks {
        while !waiting.remove(&next) {
            match landed.recv() {
                Ok(i) => {
                    waiting.insert(i);
                }
                Err(_) => return Err(std::io::Error::other("it didn't all come")),
            }
        }
        let offset = next * chunk;
        let n = chunk.min(size - offset) as usize;
        part.read_exact_at(&mut buf[..n], offset)?;
        h.update(&buf[..n]);
        next += 1;
    }
    Ok(format!("{:x}", h.finalize()))
}

// ---------------------------------------------------------------- the inbox

/// A file's name as given, if it's one name: not a path, not `.` or `..`, nothing hidden for the work folder.
pub fn clean_name(name: &str) -> Result<String, Failure> {
    let ok = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\0')
        && name != WORK
        && name.len() <= 255;
    if ok {
        Ok(name.to_string())
    } else {
        Err(here(format!("{name:?} isn't a file's name")))
    }
}

/// `into` as given: folders under the inbox, at most [`INTO_MOST`], none `..` or the work folder.
pub fn clean_into(into: Option<&str>) -> Result<PathBuf, Failure> {
    let into = into.unwrap_or_default().trim().trim_matches('/');
    if into.is_empty() {
        return Ok(PathBuf::new());
    }
    let bad = || here(format!("{into:?} isn't a folder in the inbox (relative, no '..', at most {INTO_MOST} folders)"));
    let p = Path::new(into);
    let parts: Vec<_> = p.components().collect();
    if parts.len() > INTO_MOST || into.contains('\0') {
        return Err(bad());
    }
    for c in &parts {
        match c {
            Component::Normal(n) if n.to_str() != Some(WORK) => {}
            _ => return Err(bad()),
        }
    }
    Ok(p.to_path_buf())
}

/// The inbox (made if it isn't there), and the folder in it a file goes in: never outside it, a link in it
/// that leads out included.
fn folder_in(inbox: &Path, into: &Path) -> Result<(PathBuf, PathBuf), Failure> {
    std::fs::create_dir_all(inbox).map_err(|e| here(format!("the inbox {}: {e}", inbox.display())))?;
    let inbox = inbox.canonicalize().map_err(|e| here(format!("the inbox {}: {e}", inbox.display())))?;
    let folder = inbox.join(into);
    std::fs::create_dir_all(&folder).map_err(|e| here(format!("{}: {e}", folder.display())))?;
    let folder = folder.canonicalize().map_err(|e| here(format!("{}: {e}", folder.display())))?;
    if !folder.starts_with(&inbox) {
        return Err(here(format!("{} leads out of the inbox", into.display())));
    }
    Ok((inbox, folder))
}

/// The file in `folder` called `name` if it's these bytes already.
async fn already(folder: &Path, name: &str, size: u64, sha: &str) -> Option<PathBuf> {
    let there = folder.join(name);
    let meta = std::fs::metadata(&there).ok()?;
    if !meta.is_file() || meta.len() != size {
        return None;
    }
    let got = hash(&there, size, |_| {}).await.ok()?;
    (got == sha).then_some(there)
}

/// The fetched file put in `folder` as `name`, or `<stem> (2).<ext>` … when another file has that name: linked
/// there (which never replaces a file), then its partial name gone.
fn land(part: &Path, folder: &Path, name: &str) -> Result<PathBuf, Failure> {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    for n in 1..1000 {
        let to = if n == 1 { folder.join(name) } else { folder.join(format!("{stem} ({n}){ext}")) };
        match std::fs::hard_link(part, &to) {
            Ok(()) => {
                let _ = std::fs::remove_file(part);
                return Ok(to);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            // a folder that takes no links: renamed, once nothing has the name
            Err(_) if !to.exists() => {
                return std::fs::rename(part, &to).map(|_| to).map_err(|e| here(format!("putting it in place: {e}")))
            }
            Err(e) => return Err(here(format!("putting it in place: {e}"))),
        }
    }
    Err(here(format!("{name}: 999 files of that name in {} already", folder.display())))
}

/// Room for `more` bytes in `dir`, leaving `min_free_gb`.
#[cfg(unix)]
fn room(dir: &Path, more: u64, min_free_gb: f64) -> Result<(), Failure> {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else { return Ok(()) };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a NUL-terminated path and a statvfs to fill
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return Ok(());
    }
    let free = s.f_bavail as u64 * s.f_frsize as u64;
    let keep = (min_free_gb * 1e9) as u64;
    if free < more.saturating_add(keep) {
        return Err(here(format!(
            "no room here: it needs {} and {} GB left free (min_free_gb), and {} is free",
            gb(more),
            min_free_gb,
            gb(free)
        )));
    }
    Ok(())
}

/// Windows: free space isn't read yet (MB-358), so no check, as when it can't be read.
#[cfg(windows)]
fn room(_dir: &Path, _more: u64, _min_free_gb: f64) -> Result<(), Failure> {
    Ok(())
}

// ---------------------------------------------------------------- small things

/// A file's sha256, read off the async threads, saying how far it's got.
async fn hash(path: &Path, size: u64, progress: impl Fn(u64)) -> std::io::Result<String> {
    let path = path.to_path_buf();
    let done = Arc::new(AtomicU64::new(0));
    let reading = {
        let done = done.clone();
        tokio::task::spawn_blocking(move || -> std::io::Result<String> {
            use std::io::Read;
            let mut f = std::fs::File::open(&path)?;
            let (mut h, mut buf) = (Sha256::new(), vec![0u8; 4 << 20]);
            loop {
                let n = f.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                h.update(&buf[..n]);
                done.fetch_add(n as u64, Ordering::Relaxed);
            }
            Ok(format!("{:x}", h.finalize()))
        })
    };
    tokio::pin!(reading);
    loop {
        tokio::select! {
            r = &mut reading => return r.map_err(std::io::Error::other)?,
            _ = tokio::time::sleep(SAID_EVERY) => progress(done.load(Ordering::Relaxed).min(size)),
        }
    }
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn posix(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")
}

fn pct(done: u64, of: u64) -> f64 {
    if of == 0 {
        100.0
    } else {
        100.0 * done as f64 / of as f64
    }
}

/// Bytes as people read a file's size: GB, else MB.
pub fn gb(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.1} GB", bytes as f64 / 1e9)
    } else {
        format!("{:.0} MB", bytes as f64 / 1e6)
    }
}

/// MB a second.
pub fn mb_s(bytes: u64, secs: f64) -> f64 {
    if secs <= 0.0 {
        0.0
    } else {
        bytes as f64 / 1e6 / secs
    }
}

// ---------------------------------------------------------------- xfer-bench

/// `pointman xfer-bench`: a delivery's bytes between two machines with no core, through the same offer and
/// fetch as the jobs. `offer <file>` hashes it, offers it on an endpoint of its own (a fresh key) and prints
/// one JSON line, then serves until the fetch says it has it; `fetch '<that line>' --into <dir>` fetches it
/// there, checks it and says how fast.
pub async fn bench(
    what: &str,
    given: &str,
    into: &Path,
    mode: crate::irohpaths::Mode,
    tuning: Tuning,
    key: Option<&Path>,
) -> anyhow::Result<()> {
    use anyhow::{bail, Context};
    let secret = match key {
        Some(path) => crate::irohpaths::key(path).map_err(anyhow::Error::msg)?,
        None => iroh::SecretKey::generate(),
    };
    if what == "id" {
        println!("{}", secret.public());
        return Ok(());
    }
    let on: Arc<dyn Fn(crate::direct::Wire, String, crate::direct::Conn, crate::direct::Proto) + Send + Sync> =
        Arc::new(|_, _, _, _| {});
    let state = std::env::temp_dir().join(format!("pointman-xfer-bench-{}", std::process::id()));
    let offers = Offers::new(Offers::file_in(&state));
    let backs = Backs::new();
    let also = if what == "offer" { vec![offers.also()] } else { vec![backs.also()] };
    let iroh = crate::irohpaths::Iroh::start(&mode, secret, Arc::default(), on, Arc::new(|| {}), also)
        .await
        .map_err(anyhow::Error::msg)?;
    let ep = iroh.endpoint.clone();
    offers.dial_from(Arc::new(move || {
        let ep = ep.clone();
        Box::pin(async move { Some(ep) })
    }));
    if what == "offer" {
        let path = config::expand(Path::new(given)).canonicalize().with_context(|| format!("{given}: no such file"))?;
        let meta = std::fs::metadata(&path)?;
        let t = Instant::now();
        let sha = hash(&path, meta.len(), |d| eprint!("\rhashing: {} of {}", gb(d), gb(meta.len()))).await?;
        eprintln!("\rhashed {} in {:.1} s", gb(meta.len()), t.elapsed().as_secs_f64());
        let key = offers.offer(&sha, &path, &meta);
        let line = json!({"sha256": sha, "size": meta.len(), "name": name_of(&path), "offer": fileoffer::offer_of(&iroh.endpoint, &key)});
        println!("{line}");
        while offers.get(&sha, &key).is_some() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        eprintln!("fetched: offered no more");
        iroh.close().await;
        let _ = std::fs::remove_dir_all(state);
        return Ok(());
    }
    let v: Value = serde_json::from_str(given).context("fetch takes the JSON line offer printed")?;
    let (Some(sha), Some(size)) = (v["sha256"].as_str(), v["size"].as_u64()) else { bail!("no sha256 and size in it") };
    let key = v["offer"]["key"].as_str().unwrap_or_default().to_string();
    let source = Arc::new(Source::Iroh {
        endpoint: iroh.endpoint.clone(),
        offer: v["offer"].clone(),
        key: key.clone(),
        backs: Some(backs.clone()),
    });
    std::fs::create_dir_all(into)?;
    let work = into.join(WORK);
    std::fs::create_dir_all(&work)?;
    let t = Instant::now();
    let got = fetch(source, sha, size, &work, 0.0, tuning, |have, rate| {
        eprint!("\r{} of {}, {rate:.0} MB/s   ", gb(have), gb(size));
    })
    .await
    .map_err(|f| anyhow::anyhow!(f.message))?;
    let secs = t.elapsed().as_secs_f64();
    let name = clean_name(v["name"].as_str().unwrap_or("fetched")).map_err(|f| anyhow::anyhow!(f.message))?;
    let landed = land(&got.part, &into.canonicalize()?, &name).map_err(|f| anyhow::anyhow!(f.message))?;
    let _ = std::fs::remove_file(record_of(&work, sha));
    if let Ok(conn) = fileoffer::dial(&iroh.endpoint, &v["offer"]).await {
        let _ = fileoffer::done(&conn, sha, &key).await;
    }
    eprintln!();
    println!(
        "{}",
        json!({"path": landed, "size": size, "seconds": secs, "mb_s": mb_s(got.fetched, secs), "fetched": got.fetched,
               "ranges": got.ranges, "drops": got.drops, "way": got.way, "lanes": tuning.lanes, "each": tuning.each,
               "chunk_mb": tuning.chunk >> 20, "sha256": "checked"})
    );
    iroh.close().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job_fixture(kind: &str) -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../proto/fixtures/jobs/{kind}.json"));
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// core's delivery jobs as the fixtures have them, read through their messages as the jobs read them; what a
    /// fetch gives back, and a refusal, as each kind's result.
    #[test]
    fn the_fixtures_jobs() {
        let offer: FileOfferParams = read(&crate::jobs::fixture_params(OFFER)).unwrap();
        assert_eq!(offer.path, "~/Documents/youtube/cut-v2.mp4");
        let up: FileUploadParams = read(&crate::jobs::fixture_params(UPLOAD)).unwrap();
        assert_eq!(up.path, "/Users/james/Documents/youtube/cut-v2.mp4");
        let job = job_fixture(FETCH);
        let p: FileFetchParams = read(&crate::jobs::fixture_params(FETCH)).unwrap();
        assert_eq!(
            (p.sha256.len(), p.size, clean_name(&p.name).unwrap().as_str()),
            (64, Some(73_400_320), "cut-v2.mp4")
        );
        assert_eq!(clean_into(p.into.as_deref()).unwrap(), PathBuf::from("renders"));
        assert_eq!((p.from_machine.name.as_str(), p.url.as_deref()), ("mac-m4", None));
        // the offer handed to fileoffer::dial is the sender's, as it wrote it
        assert_eq!(jobparams::value(&*p.offer), job["params"]["offer"]);
        let got = FileFetchResult {
            path: Some("/Users/james/inbox/renders/cut-v2.mp4".into()),
            size: p.size,
            sha256: Some(p.sha256.clone()),
            via: super::via("direct"),
            seconds: Some(PbDuration::from(Duration::from_millis(2500))).into(),
            mb_s: Some(28.5),
            fetched: Some(73_400_320),
            ranges: Some(9),
            drops: Some(0),
            way: Some("lan".into()),
            ..Default::default()
        };
        let mut want = job["result"].clone();
        want.as_object_mut().unwrap().remove("delivered"); // core's, once it's posted
        want["mb_s"] = json!(28.5);
        assert_eq!(jobparams::value(&got), want);
        for (word, way) in [("direct", Via::VIA_DIRECT), ("local", Via::VIA_LOCAL), ("board", Via::VIA_BOARD)] {
            assert_eq!(super::via(word), Some(way.into()));
        }
        for kind in KINDS {
            assert_eq!(refused(kind), json!({"board": false}), "{kind}");
        }
        // no size is none (a 0 is an empty file's), so the fetch says so
        assert_eq!(read::<FileFetchParams>(&json!({"sha256": "ab", "name": "a"})).unwrap().size, None);
        let bad = read::<FileFetchParams>(&json!({"sha256": "ab", "size": "big"})).unwrap_err();
        assert!(bad.message.starts_with("FileFetchParams: ") && !bad.board, "{bad:?}");
    }
    use crate::irohpaths::{Iroh, Mode};
    use std::net::SocketAddr;

    /// A folder of its own under the system's temp folder, gone when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(what: &str) -> Scratch {
            // a count as well as the time: tests start at once, and macOS's clock moves in microseconds, so two
            // folders of one name were one, and a test's files went with the other's
            static MADE: AtomicU64 = AtomicU64::new(0);
            let p = std::env::temp_dir().join(format!(
                "pointman-deliveries-{what}-{}-{}-{}",
                std::process::id(),
                MADE.fetch_add(1, Ordering::Relaxed),
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
            ));
            std::fs::create_dir_all(&p).unwrap();
            Scratch(p)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    async fn endpoint(at: SocketAddr, key: iroh::SecretKey, also: Vec<crate::irohpaths::Also>) -> Iroh {
        let on: Arc<dyn Fn(crate::direct::Wire, String, crate::direct::Conn, crate::direct::Proto) + Send + Sync> =
            Arc::new(|_, _, _, _| {});
        Iroh::start(&Mode::Local(at), key, Arc::default(), on, Arc::new(|| {}), also).await.unwrap()
    }

    fn localhost() -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], 0))
    }

    /// Bytes nothing compresses, the same each time.
    fn noise(size: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(size + 8);
        let mut n: u64 = 0x9e3779b97f4a7c15;
        while out.len() < size {
            n ^= n << 13;
            n ^= n >> 7;
            n ^= n << 17;
            out.extend_from_slice(&n.to_le_bytes());
        }
        out.truncate(size);
        out
    }

    fn sha_of(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn tuning() -> Tuning {
        Tuning {
            chunk: 1 << 20,
            lanes: 2,
            each: 4,
            http: 4,
            save_every: 4 << 20,
            say_every: Duration::from_millis(10),
            retry: Duration::from_millis(100),
            direct_within: Some(Duration::from_secs(2)),
            tries: TRIES,
        }
    }

    /// The sender's side: a file offered, on an endpoint of its own.
    struct Sender {
        dir: Scratch,
        offers: Arc<Offers>,
        iroh: Iroh,
        key: iroh::SecretKey,
        file: PathBuf,
        bytes: Vec<u8>,
    }

    impl Sender {
        async fn new(size: usize) -> Sender {
            let dir = Scratch::new("s");
            let file = dir.0.join("C0028 window.mov");
            let bytes = noise(size);
            std::fs::write(&file, &bytes).unwrap();
            let offers = Offers::new(Offers::file_in(&dir.0));
            let key = iroh::SecretKey::generate();
            let iroh = endpoint(localhost(), key.clone(), vec![offers.also()]).await;
            Sender { dir, offers, iroh, key, file, bytes }
        }

        /// It on offer, as `file.offer` does it: its result's `offer`, and the key.
        fn offered(&self, sha: &str) -> (Value, String) {
            let meta = std::fs::metadata(&self.file).unwrap();
            let key = self.offers.offer(sha, &self.file, &meta);
            (fileoffer::offer_of(&self.iroh.endpoint, &key), key)
        }
    }

    /// Where the receiver fetches to, with an endpoint of its own to fetch with.
    async fn receiver() -> (Scratch, Iroh) {
        (Scratch::new("d"), endpoint(localhost(), iroh::SecretKey::generate(), vec![]).await)
    }

    /// The source a `file.fetch` makes of an offer, on the receiver's endpoint.
    fn via(offered: &(Value, String), d: &Iroh) -> Arc<Source> {
        Arc::new(Source::Iroh { endpoint: d.endpoint.clone(), offer: offered.0.clone(), key: offered.1.clone(), backs: None })
    }

    /// thread 13661: a file from one node to another on this machine, its chunks on 2 connections × 4 streams
    /// at once, written where each goes, hashed and checked; told it's here, the sender offers it no more.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_goes_node_to_node_in_parallel_ranges() {
        let s = Sender::new(48 << 20).await;
        let sha = sha_of(&s.bytes);
        let offered = s.offered(&sha);
        let key = offered.1.clone();
        let (d, de) = receiver().await;
        let source = via(&offered, &de);
        let t = Instant::now();
        let got = fetch(source.clone(), &sha, s.bytes.len() as u64, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap();
        let secs = t.elapsed().as_secs_f64();
        eprintln!("48 MiB over local iroh: {secs:.2} s, {:.0} MB/s, {} ranges", mb_s(got.fetched, secs), got.ranges);
        assert_eq!((got.fetched, got.ranges, got.drops), (48 << 20, 48, 0));
        assert!(std::fs::read(&got.part).unwrap() == s.bytes, "the same bytes");

        // landed in the inbox, never over another file
        let inbox = d.0.join("inbox");
        let (_, folder) = folder_in(&inbox, &clean_into(Some("renders/C0028")).unwrap()).unwrap();
        std::fs::write(folder.join("C0028 window.mov"), b"another").unwrap();
        let landed = land(&got.part, &folder, "C0028 window.mov").unwrap();
        assert_eq!(landed, folder.join("C0028 window (2).mov"));
        assert_eq!(std::fs::read(folder.join("C0028 window.mov")).unwrap(), b"another");
        assert!(!got.part.exists());
        // the same bytes at that name already: nothing to fetch
        assert_eq!(already(&folder, "C0028 window (2).mov", s.bytes.len() as u64, &sha).await, Some(landed));
        assert_eq!(already(&folder, "C0028 window.mov", 7, &sha).await, None);

        // told it's all here: offered no more
        let conn = fileoffer::dial(&de.endpoint, &offered.0).await.unwrap();
        fileoffer::done(&conn, &sha, &key).await.unwrap();
        assert!(s.offers.get(&sha, &key).is_none());
        let again = fetch(source, &sha, s.bytes.len() as u64, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap_err();
        assert!(again.board && again.message.contains("not on offer"), "{again:?}");
        s.iroh.close().await;
        de.close().await;
    }

    /// A drop mid-transfer: the sender's node goes (its endpoint closed) with half the chunks here and others
    /// in flight, and comes back at the same address with the offers it kept. The fetch tries again, after
    /// 100 ms, 200 ms …, and carries on with what's missing: the same bytes, checked.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_drop_mid_transfer_carries_on_when_the_sender_is_back() {
        let s = Sender::new(48 << 20).await;
        let sha = sha_of(&s.bytes);
        let offered = s.offered(&sha);
        s.offers.pace.store(40, Ordering::Relaxed);
        let at = s.iroh.endpoint.bound_sockets()[0];
        let (d, de) = receiver().await;
        let source = via(&offered, &de);
        let have = Arc::new(AtomicU64::new(0));
        let fetching = {
            let (have, work, size) = (have.clone(), d.0.clone(), s.bytes.len() as u64);
            let sha = sha.clone();
            tokio::spawn(async move {
                fetch(source, &sha, size, &work, 0.0, tuning(), move |h, _| have.store(h, Ordering::Relaxed)).await
            })
        };
        let t = Instant::now();
        while have.load(Ordering::Relaxed) < 12 << 20 {
            assert!(t.elapsed() < Duration::from_secs(20), "it never got going");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        s.iroh.close().await;
        drop(s.iroh);
        let gone_at = have.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(300)).await;
        // back, with the same key at the same address, and its offers from before
        let offers = Offers::new(Offers::file_in(&s.dir.0));
        let on: Arc<dyn Fn(crate::direct::Wire, String, crate::direct::Conn, crate::direct::Proto) + Send + Sync> =
            Arc::new(|_, _, _, _| {});
        let back = Iroh::start(&Mode::Local(at), s.key.clone(), Arc::default(), on, Arc::new(|| {}), vec![offers.also()])
            .await
            .unwrap_or_else(|e| panic!("the sender back at {at}: {e}"));
        let got = tokio::time::timeout(Duration::from_secs(60), fetching).await.unwrap().unwrap().unwrap();
        eprintln!("dropped at {} MiB; {} drops", gone_at >> 20, got.drops);
        assert!(gone_at < 48 << 20, "the drop came before the end");
        assert!(got.drops >= 1, "{got:?}");
        assert!(std::fs::read(&got.part).unwrap() == s.bytes, "the same bytes after the drop");
        back.close().await;
        de.close().await;
    }

    /// A fetch stopped halfway (its node stopped, the job cancelled) leaves its partial file and the list of
    /// chunks synced to it; the next fetch of the same sha256 carries on from there, fetching only the rest.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_fetch_stopped_halfway_carries_on_from_its_list() {
        let s = Sender::new(48 << 20).await;
        let sha = sha_of(&s.bytes);
        let offered = s.offered(&sha);
        s.offers.pace.store(40, Ordering::Relaxed);
        let (d, de) = receiver().await;
        let source = via(&offered, &de);
        let size = s.bytes.len() as u64;
        let first = {
            let (work, source, sha) = (d.0.clone(), source.clone(), sha.clone());
            tokio::spawn(async move { fetch(source, &sha, size, &work, 0.0, tuning(), |_, _| {}).await })
        };
        // stopped once its list says 16 chunks (of 48) are on the disk
        let listed = |d: &Path| -> u64 {
            std::fs::read(record_of(d, &sha))
                .ok()
                .and_then(|b| serde_json::from_slice::<Record>(&b).ok())
                .map(|r| r.done.iter().map(|(a, b)| b - a).sum())
                .unwrap_or(0)
        };
        let t = Instant::now();
        while listed(&d.0) < 16 {
            assert!(t.elapsed() < Duration::from_secs(20), "it never got going");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        first.abort();
        let _ = first.await;
        let listed = listed(&d.0);
        assert!((16..48).contains(&listed), "stopped halfway, the chunks synced listed: {listed}");

        s.offers.pace.store(0, Ordering::Relaxed);
        let got = fetch(source, &sha, size, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap();
        assert!(got.fetched <= size - (listed << 20), "only the rest fetched: {} of {size}", got.fetched);
        assert!(std::fs::read(&got.part).unwrap() == s.bytes, "the same bytes, carried on");
        s.iroh.close().await;
        de.close().await;
    }

    /// Bytes that aren't the sha256 asked for (offered under another's, as a file changed underneath would be):
    /// the partial goes, and the failure is one the board may still mend.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_bad_checksum_throws_the_partial_away() {
        let s = Sender::new(6 << 20).await;
        let wrong = sha_of(b"some other file");
        let offered = s.offered(&wrong);
        let (d, de) = receiver().await;
        let e = fetch(via(&offered, &de), &wrong, s.bytes.len() as u64, &d.0, 0.0, tuning(), |_, _| {})
            .await
            .unwrap_err();
        assert!(e.board && e.message.starts_with("its sha256 is "), "{e:?}");
        assert!(e.message.contains(&sha_of(&s.bytes)[..12]), "{e:?}");
        assert!(!part_of(&d.0, &wrong).exists() && !record_of(&d.0, &wrong).exists(), "nothing of it kept");
        s.iroh.close().await;
        de.close().await;
    }

    /// Only what's on offer is sent: another key, and a file changed since it was hashed, are refused at once
    /// (no tries again); a receiver with no room says so, as one the board can't mend.
    #[tokio::test(flavor = "multi_thread")]
    async fn what_isnt_on_offer_isnt_sent() {
        let s = Sender::new(4 << 20).await;
        let sha = sha_of(&s.bytes);
        let offered = s.offered(&sha);
        let key = offered.1.clone();
        let (d, de) = receiver().await;
        let size = s.bytes.len() as u64;
        let mut other = offered.0.clone();
        other["key"] = json!("00".repeat(32));
        let wrong = Arc::new(Source::Iroh { endpoint: de.endpoint.clone(), offer: other, key: "00".repeat(32), backs: None });
        let t = Instant::now();
        let e = fetch(wrong, &sha, size, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap_err();
        assert!(e.board && e.message.contains("not on offer"), "{e:?}");
        assert!(t.elapsed() < Duration::from_secs(5), "refused at once, not tried again");

        let e = fetch(via(&offered, &de), &sha, size, &d.0, 1e9, tuning(), |_, _| {}).await.unwrap_err();
        assert!(!e.board && e.message.starts_with("no room here"), "{e:?}");
        // MB-908: neither refusal leaves a partial file of zeros behind
        assert!(!part_of(&d.0, &sha).exists() && !record_of(&d.0, &sha).exists(), "nothing of it kept");

        std::fs::write(&s.file, noise(4 << 20).iter().map(|b| b ^ 1).collect::<Vec<u8>>()).unwrap();
        let later = std::time::SystemTime::now() + Duration::from_secs(5);
        std::fs::File::options().write(true).open(&s.file).unwrap().set_modified(later).unwrap();
        let e = fetch(via(&offered, &de), &sha, size, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap_err();
        assert!(e.board && e.message.contains("changed since it was offered"), "{e:?}");
        assert!(s.offers.get(&sha, &key).is_some(), "still offered: its file may be put back");
        s.iroh.close().await;
        de.close().await;
    }

    /// The board's link to `bytes`, as core hands it to a fetch: 206s for each range asked, and how many were.
    async fn board(bytes: Arc<Vec<u8>>) -> (Arc<Source>, Arc<AtomicU64>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(localhost()).await.unwrap();
        let at = listener.local_addr().unwrap();
        let asked = Arc::new(AtomicU64::new(0));
        {
            let (bytes, asked) = (bytes.clone(), asked.clone());
            tokio::spawn(async move {
                while let Ok((mut c, _)) = listener.accept().await {
                    let (bytes, asked) = (bytes.clone(), asked.clone());
                    tokio::spawn(async move {
                        loop {
                            let mut head = Vec::new();
                            let mut b = [0u8; 1];
                            while !head.ends_with(b"\r\n\r\n") {
                                if c.read(&mut b).await.unwrap_or(0) == 0 {
                                    return;
                                }
                                head.push(b[0]);
                            }
                            let head = String::from_utf8_lossy(&head).to_lowercase();
                            let range = head.lines().find_map(|l| l.strip_prefix("range: bytes=")).unwrap().to_string();
                            let (a, b) = range.trim().split_once('-').unwrap();
                            let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                            asked.fetch_add(1, Ordering::Relaxed);
                            let body = &bytes[a..=b];
                            let out = format!(
                                "HTTP/1.1 206 Partial Content\r\ncontent-length: {}\r\ncontent-range: bytes {a}-{b}/{}\r\n\r\n",
                                body.len(),
                                bytes.len()
                            );
                            c.write_all(out.as_bytes()).await.unwrap();
                            c.write_all(body).await.unwrap();
                        }
                    });
                }
            });
        }
        (Arc::new(Source::Http { client: files::http_client(4), url: format!("http://{at}/media/x") }), asked)
    }

    /// The board: ranges on core's link, 206s, 4 at once, as from the sender's node.
    #[tokio::test(flavor = "multi_thread")]
    async fn ranges_come_from_core_over_http() {
        let bytes = Arc::new(noise((5 << 20) + 123));
        let sha = sha_of(&bytes);
        let (source, asked) = board(bytes.clone()).await;
        let d = Scratch::new("http");
        let got = fetch(source, &sha, bytes.len() as u64, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap();
        assert_eq!(asked.load(Ordering::Relaxed), 6, "a range a chunk");
        assert!(std::fs::read(&got.part).unwrap() == *bytes);
    }

    /// An endpoint that can only go through `relay` (no IP transport at all), serving `also` if it's given.
    async fn relay_only(map: iroh::RelayMap, also: Option<crate::irohpaths::Also>) -> iroh::Endpoint {
        use iroh::endpoint::{presets, PortmapperConfig};
        let alpns = also.iter().map(|(a, _)| a.to_vec()).collect();
        let ep = iroh::Endpoint::builder(presets::Minimal)
            .relay_mode(iroh::RelayMode::Custom(map))
            .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
            .portmapper_config(PortmapperConfig::Disabled)
            .clear_ip_transports()
            .alpns(alpns)
            .bind()
            .await
            .unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(10), ep.online()).await;
        if let Some((_, serve)) = also {
            let e = ep.clone();
            tokio::spawn(async move {
                while let Some(incoming) = e.accept().await {
                    if let Ok(conn) = incoming.await {
                        tokio::spawn(serve(conn));
                    }
                }
            });
        }
        ep
    }

    /// An endpoint on the relay and on 127.0.0.1 both, serving each of `also` by its ALPN.
    async fn relayed(map: iroh::RelayMap, also: Vec<crate::irohpaths::Also>) -> iroh::Endpoint {
        use iroh::endpoint::{presets, PortmapperConfig};
        let alpns = also.iter().map(|(a, _)| a.to_vec()).collect();
        let ep = iroh::Endpoint::builder(presets::Minimal)
            .relay_mode(iroh::RelayMode::Custom(map))
            .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
            .portmapper_config(PortmapperConfig::Disabled)
            .clear_ip_transports()
            .bind_addr(localhost())
            .unwrap()
            .alpns(alpns)
            .bind()
            .await
            .unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(10), ep.online()).await;
        let e = ep.clone();
        tokio::spawn(async move {
            while let Some(incoming) = e.accept().await {
                if let Ok(conn) = incoming.await {
                    if let Some((_, serve)) = also.iter().find(|(a, _)| conn.alpn() == *a) {
                        tokio::spawn(serve(conn));
                    }
                }
            }
        });
        ep
    }

    /// PFE-48 (thread 15638): a sender behind a firewall that lets in only what it sent for is dialled back. Asked
    /// on the fetcher's own connection, it dials the fetcher under BACK_ALPN, says which fetch on its first stream,
    /// and the ranges come on that connection. A `back` for another key is refused; a dial-back for a fetch no
    /// longer waiting is closed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sender_behind_a_firewall_dials_back() {
        let s = Sender::new(3 << 20).await;
        let sha = sha_of(&s.bytes);
        let ep = s.iroh.endpoint.clone();
        s.offers.dial_from(Arc::new(move || {
            let ep = ep.clone();
            Box::pin(async move { Some(ep) })
        }));
        let (offer, key) = s.offered(&sha);
        let backs = Backs::new();
        let d = endpoint(localhost(), iroh::SecretKey::generate(), vec![backs.also()]).await;
        let conn = fileoffer::dial(&d.endpoint, &offer).await.unwrap();
        let here = fileoffer::here_of(&d.endpoint);
        let e = fileoffer::ask_back(&conn, &sha, &"00".repeat(32), &here, 2).await.unwrap_err();
        assert_eq!(e, RangeError::Refused("not on offer".into()));

        let (waiting, mut rx) = backs.wait(&sha, &key, s.iroh.endpoint.id());
        // a dial-back from another node, with the right hello, isn't taken
        let stranger = endpoint(localhost(), iroh::SecretKey::generate(), vec![]).await;
        let c = stranger.endpoint.connect(d.endpoint.addr(), fileoffer::BACK_ALPN).await.unwrap();
        let (mut hello, _r) = c.open_bi().await.unwrap();
        hello.write_all(format!("{}\n", json!({"sha256": sha, "key": key})).as_bytes()).await.unwrap();
        hello.finish().unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(2), c.closed()).await.is_ok(), "closed");
        assert!(rx.try_recv().is_err(), "not given to the fetch");
        stranger.close().await;
        fileoffer::ask_back(&conn, &sha, &key, &here, 2).await.unwrap();
        let mut came = Vec::new();
        for _ in 0..2 {
            let c = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
            assert_eq!(c.remote_id(), s.iroh.endpoint.id(), "the sender's");
            came.push(c);
        }
        let mut got = Vec::new();
        fileoffer::range(&came[1], &sha, &key, 0, 1 << 20, |_, b| {
            got.extend_from_slice(&b);
            async { Ok::<(), String>(()) }
        })
        .await
        .unwrap();
        assert!(got == s.bytes[..1 << 20], "a range on a dialled-back connection");
        drop(waiting);
        assert!(backs.waiting.lock().unwrap().is_empty(), "given up when the fetch is");
        s.iroh.close().await;
        d.close().await;
    }

    /// PFE-97: dial-backs in flight are capped. Asks for a fetch that never answers (a socket that takes nothing)
    /// hold their dials; past BACK_DIALS, lanes are cut to what's left, then an ask is refused, busy.
    #[tokio::test(flavor = "multi_thread")]
    async fn dial_backs_past_the_cap_are_turned_away() {
        let s = Sender::new(1 << 20).await;
        let sha = sha_of(&s.bytes);
        let ep = s.iroh.endpoint.clone();
        s.offers.dial_from(Arc::new(move || {
            let ep = ep.clone();
            Box::pin(async move { Some(ep) })
        }));
        let (offer, key) = s.offered(&sha);
        let d = endpoint(localhost(), iroh::SecretKey::generate(), vec![]).await;
        let conn = fileoffer::dial(&d.endpoint, &offer).await.unwrap();
        let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let here = json!({"iroh": iroh::SecretKey::generate().public().to_string(), "relay": null,
                          "addrs": [silent.local_addr().unwrap().to_string()]});
        let lanes = fileoffer::BACK_LANES - 1;
        for _ in 0..fileoffer::BACK_DIALS.div_ceil(lanes) {
            fileoffer::ask_back(&conn, &sha, &key, &here, lanes).await.unwrap();
        }
        let e = fileoffer::ask_back(&conn, &sha, &key, &here, lanes).await.unwrap_err();
        assert_eq!(e, RangeError::Refused(format!("busy: {} dial-backs in flight", fileoffer::BACK_DIALS)));
        s.iroh.close().await;
        d.close().await;
    }

    /// PFE-48: a fetch whose handshake goes by the relay (the offer names none of the sender's addresses) asks the
    /// sender at once to dial it back, and comes direct either way: by the dial-back, or by iroh punching through.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_relayed_handshake_asks_to_be_dialled_back_and_comes_direct() {
        let (map, _url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
        let dir = Scratch::new("back");
        let file = dir.0.join("C0030 hall.mov");
        let bytes = noise(3 << 20);
        std::fs::write(&file, &bytes).unwrap();
        let sha = sha_of(&bytes);
        let offers = Offers::new(Offers::file_in(&dir.0));
        let s = relayed(map.clone(), vec![offers.also()]).await;
        let ep = s.clone();
        offers.dial_from(Arc::new(move || {
            let ep = ep.clone();
            Box::pin(async move { Some(ep) })
        }));
        let key = offers.offer(&sha, &file, &std::fs::metadata(&file).unwrap());
        let mut offer = fileoffer::offer_of(&s, &key);
        offer["addrs"] = json!([]);
        let backs = Backs::new();
        let d = relayed(map, vec![backs.also()]).await;
        let source = Arc::new(Source::Iroh { endpoint: d.clone(), offer, key, backs: Some(backs.clone()) });
        let work = dir.0.join("in");
        std::fs::create_dir_all(&work).unwrap();
        let within = Tuning { direct_within: Some(Duration::from_secs(10)), ..tuning() };
        let got = fetch(source, &sha, bytes.len() as u64, &work, 0.0, within, |_, _| {}).await.unwrap();
        assert!(std::fs::read(&got.part).unwrap() == bytes, "the same bytes");
        assert!(got.way.as_deref().is_some_and(|w| w.starts_with("ip")), "direct: {:?}", got.way);
        assert!(backs.waiting.lock().unwrap().is_empty(), "nothing left waiting");
        s.close().await;
        d.close().await;
    }

    /// thread 13661: nixos → mac-m4, on two networks, found no direct path, and n0's relay alone went at 0.2–1
    /// MB/s against 26 MiB/s down from the board. A fetch with only a relay to go through gives up on it within
    /// `direct_within`, as a failure the board may mend; with any path allowed (xfer-bench --any-path) it comes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_relay_alone_isnt_a_direct_path() {
        let (map, _url, _relay) = iroh::test_utils::run_relay_server().await.unwrap();
        let dir = Scratch::new("relayed");
        let file = dir.0.join("C0029 floor.mov");
        let bytes = noise(3 << 20);
        std::fs::write(&file, &bytes).unwrap();
        let sha = sha_of(&bytes);
        let offers = Offers::new(Offers::file_in(&dir.0));
        let s = relay_only(map.clone(), Some(offers.also())).await;
        let key = offers.offer(&sha, &file, &std::fs::metadata(&file).unwrap());
        let offer = fileoffer::offer_of(&s, &key);
        assert!(offer["relay"].is_string() && offer["addrs"].as_array().unwrap().is_empty(), "{offer}");
        let d = relay_only(map, None).await;
        let source = Arc::new(Source::Iroh { endpoint: d.clone(), offer, key, backs: None });
        let size = bytes.len() as u64;

        let work = dir.0.join("in");
        std::fs::create_dir_all(&work).unwrap();
        let quick = Tuning { direct_within: Some(Duration::from_millis(500)), ..tuning() };
        let e = fetch(source.clone(), &sha, size, &work, 0.0, quick, |_, _| {}).await.unwrap_err();
        assert!(e.board && e.message.starts_with("no direct path to it"), "{e:?}");
        // PFE-48: it says what iroh had to go on, and that nothing direct opened
        assert!(e.message.ends_with(": it offered none; here none; no direct path opened"), "{e:?}");

        let any = Tuning { direct_within: None, ..tuning() };
        let got = fetch(source, &sha, size, &work, 0.0, any, |_, _| {}).await.unwrap();
        assert!(std::fs::read(&got.part).unwrap() == bytes, "through the relay, the same bytes");
        assert!(got.way.as_deref().is_some_and(|w| w.starts_with("relay")), "{:?}", got.way);
        s.close().await;
        d.close().await;
    }

    /// thread 13661 [14261]: a peer that takes the connection and never answers a range (its relay refused it, so
    /// nothing it sends arrives) holds no fetch: each wait ends within IDLE, the round ends, and after its tries the
    /// fetch fails as one the board may bring, rather than waiting for ever.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_peer_that_never_answers_holds_no_fetch() {
        let dumb: crate::irohpaths::Also = (fileoffer::ALPN, Arc::new(|conn: iroh::endpoint::Connection| {
            Box::pin(async move {
                // the connection's taken, its streams never read
                tokio::time::sleep(Duration::from_secs(600)).await;
                drop(conn);
            })
        }));
        let s = endpoint(localhost(), iroh::SecretKey::generate(), vec![dumb]).await;
        let (d, de) = receiver().await;
        let offer = fileoffer::offer_of(&s.endpoint, &"aa".repeat(32));
        let source = Arc::new(Source::Iroh { endpoint: de.endpoint.clone(), offer, key: "aa".repeat(32), backs: None });
        let quick = Tuning { tries: 2, ..tuning() };
        let t = Instant::now();
        let got = tokio::time::timeout(Duration::from_secs(60), fetch(source, &sha_of(b"x"), 3 << 20, &d.0, 0.0, quick, |_, _| {}))
            .await
            .expect("the fetch ends on its own");
        let e = got.unwrap_err();
        assert!(e.board && e.message.contains("stopped coming"), "{e:?}");
        assert!(t.elapsed() < Duration::from_secs(30), "within a few IDLEs: {:?}", t.elapsed());
        s.close().await;
        de.close().await;
    }

    /// MB-908, PFE-94: the Air's offers named only its LAN address and no relay, from another network than mac-m4's,
    /// so nothing ever answered; the fetch dialled 8 times, 30 s each, before the board brought the file in 1-4 s.
    /// A sender that can't be reached at all is left to the board within `direct_within`, as a failure the board
    /// may mend, with nothing of it kept; the board then brings it whole. A fetch cancelled while it's still
    /// dialling keeps nothing either.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sender_it_cant_reach_is_left_to_the_board_at_once() {
        // an address that takes the packets and never answers, as one on another network
        let silent = std::net::UdpSocket::bind(localhost()).unwrap();
        let offer = json!({"iroh": iroh::SecretKey::generate().public().to_string(), "relay": null,
                           "addrs": [silent.local_addr().unwrap().to_string()], "key": "aa".repeat(32)});
        let (d, de) = receiver().await;
        let source = Arc::new(Source::Iroh { endpoint: de.endpoint.clone(), offer, key: "aa".repeat(32), backs: None });
        let bytes = Arc::new(noise((3 << 20) + 5));
        let (sha, size) = (sha_of(&bytes), bytes.len() as u64);

        let t = Instant::now();
        let e = fetch(source.clone(), &sha, size, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap_err();
        let took = t.elapsed();
        assert!(e.board && e.message.starts_with("couldn't reach it directly (no way to it within 2 s)"), "{e:?}");
        assert!(took < Duration::from_secs(4), "one dial of direct_within (2 s), not 8 tries: {took:?}");
        assert!(!part_of(&d.0, &sha).exists() && !record_of(&d.0, &sha).exists(), "nothing of it kept");

        // the board's way, as core chains it after that failure: all of it, checked
        let (by_board, asked) = board(bytes.clone()).await;
        let got = fetch(by_board, &sha, size, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap();
        assert_eq!((got.fetched, asked.load(Ordering::Relaxed)), (size, 4));
        assert!(std::fs::read(&got.part).unwrap() == *bytes, "through the board, the same bytes");

        // cancelled while it dials (its job stopped): its partial file goes with it
        let other = sha_of(b"another file");
        let any = Tuning { direct_within: None, ..tuning() };
        let dialling = {
            let (source, work, other) = (source.clone(), d.0.clone(), other.clone());
            tokio::spawn(async move { fetch(source, &other, size, &work, 0.0, any, |_, _| {}).await })
        };
        let t = Instant::now();
        while !part_of(&d.0, &other).exists() {
            assert!(t.elapsed() < Duration::from_secs(5), "it never made its partial file");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        dialling.abort();
        assert!(dialling.await.unwrap_err().is_cancelled());
        assert!(!part_of(&d.0, &other).exists() && !record_of(&d.0, &other).exists(), "nothing of it kept");
        drop(silent);
        de.close().await;
    }

    /// MB-908: a sender that stops mid-transfer for good (its node gone, the job's machine asleep): the fetch keeps
    /// the chunks that landed, listed, and fails as one the board may mend; the board's fetch then carries on from
    /// them, fetching only the rest, and the bytes check.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sender_that_stops_mid_transfer_is_finished_by_the_board() {
        let s = Sender::new(48 << 20).await;
        let sha = sha_of(&s.bytes);
        let offered = s.offered(&sha);
        s.offers.pace.store(40, Ordering::Relaxed);
        let (d, de) = receiver().await;
        let size = s.bytes.len() as u64;
        let have = Arc::new(AtomicU64::new(0));
        let fetching = {
            let (source, work, sha, have) = (via(&offered, &de), d.0.clone(), sha.clone(), have.clone());
            let quick = Tuning { tries: 2, ..tuning() };
            tokio::spawn(async move {
                fetch(source, &sha, size, &work, 0.0, quick, move |h, _| have.store(h, Ordering::Relaxed)).await
            })
        };
        let t = Instant::now();
        while have.load(Ordering::Relaxed) < 8 << 20 {
            assert!(t.elapsed() < Duration::from_secs(20), "it never got going");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        s.iroh.close().await;
        let e = tokio::time::timeout(Duration::from_secs(60), fetching).await.unwrap().unwrap().unwrap_err();
        assert!(e.board && e.message.contains("stopped coming"), "{e:?}");
        let listed: u64 = serde_json::from_slice::<Record>(&std::fs::read(record_of(&d.0, &sha)).unwrap())
            .unwrap()
            .done
            .iter()
            .map(|(a, b)| b - a)
            .sum();
        assert!((8..48).contains(&listed), "the chunks that landed kept, listed: {listed}");

        let (by_board, asked) = board(Arc::new(s.bytes.clone())).await;
        let got = fetch(by_board, &sha, size, &d.0, 0.0, tuning(), |_, _| {}).await.unwrap();
        assert_eq!((got.fetched, asked.load(Ordering::Relaxed)), (size - (listed << 20), 48 - listed), "only the rest");
        assert!(std::fs::read(&got.part).unwrap() == s.bytes, "the same bytes, finished by the board");
        de.close().await;
    }

    /// MB-908: partial files and lists nobody has touched for two days are swept; a fresh one, one being fetched,
    /// and anything not a fetch's own (not a sha256's name, or another ending) are left.
    #[test]
    fn stale_partial_files_are_swept() {
        let d = Scratch::new("sweep");
        let (old, fresh, busy) = (sha_of(b"old"), sha_of(b"fresh"), sha_of(b"busy"));
        let long_ago = std::time::SystemTime::now() - STALE - Duration::from_secs(60);
        let names = [
            (format!("{old}.part"), true),
            (format!("{old}.json"), true),
            (format!("{old}.json.new"), true),
            (format!("{fresh}.part"), false),
            (format!("{busy}.part"), true),
            ("notes.txt".to_string(), true),
            (format!("{}.part", &old[..40]), true),
            (format!("{old}.mov"), true),
        ];
        for (name, stale) in &names {
            let f = d.0.join(name);
            std::fs::write(&f, b"\0\0\0").unwrap();
            if *stale {
                std::fs::File::options().write(true).open(&f).unwrap().set_modified(long_ago).unwrap();
            }
        }
        assert_eq!(sweep(&d.0, STALE, std::slice::from_ref(&busy)), 3);
        let left: BTreeSet<String> =
            std::fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        let want: BTreeSet<String> = [
            format!("{fresh}.part"),
            format!("{busy}.part"),
            "notes.txt".into(),
            format!("{}.part", &old[..40]),
            format!("{old}.mov"),
        ]
        .into_iter()
        .collect();
        assert_eq!(left, want);
        assert_eq!(sweep(&d.0.join("none"), STALE, &[]), 0, "no work folder yet");
    }

    /// PFE-48 (thread 15638): a fetch that gave up on the direct path says, address by address, what the sender
    /// offered, what this node had, and which direct paths opened and closed again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_miss_says_what_iroh_tried() {
        let ep = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .relay_mode(iroh::RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr(SocketAddr::from(([127, 0, 0, 1], 0)))
            .unwrap()
            .bind()
            .await
            .unwrap();
        let here: Vec<String> = ep.addr().ip_addrs().map(|a| a.to_string()).collect();
        let here = if here.is_empty() { "none".to_string() } else { here.join(", ") };
        let offer = json!({"addrs": ["192.168.101.155:57437", "192.168.101.235:57437"]});
        let seen = vec![
            Seen { to: "192.168.101.155:57437".into(), from: "192.168.101.9".into(), closed: true },
            Seen { to: "192.168.101.235:57437".into(), from: "?".into(), closed: false },
        ];
        assert_eq!(
            tried(&offer, &ep, &seen),
            format!(
                "it offered 192.168.101.155:57437, 192.168.101.235:57437; here {here}; direct paths opened: \
                 192.168.101.155:57437 from 192.168.101.9, closed, 192.168.101.235:57437 from ?"
            )
        );
        assert_eq!(tried(&json!({}), &ep, &[]), format!("it offered none; here {here}; no direct path opened"));
        // the same path opened twice is one; its closing is said on it
        let mut again = seen.clone();
        let (to, from) = (iroh::TransportAddr::Ip("192.168.101.235:57437".parse().unwrap()),
                          iroh::endpoint::LocalTransportAddr::Ip(None));
        Seen::opened(&mut again, &to, &from).closed = true;
        assert_eq!(again.len(), 2);
        assert!(again[1].closed);
        ep.close().await;
    }

    #[cfg(unix)]
    #[test]
    fn names_and_folders_stay_in_the_inbox() {
        assert_eq!(clean_name("C0028 window.mov").unwrap(), "C0028 window.mov");
        for bad in ["", ".", "..", "a/b", ".pointman", "x\0y"] {
            assert!(clean_name(bad).is_err(), "{bad:?}");
        }
        assert_eq!(clean_into(None).unwrap(), PathBuf::new());
        assert_eq!(clean_into(Some("/renders/C0028/")).unwrap(), PathBuf::from("renders/C0028"));
        for bad in ["../x", "a/../../b", "a/.pointman", "1/2/3/4/5/6/7/8/9"] {
            assert!(clean_into(Some(bad)).is_err(), "{bad:?}");
        }
        let d = Scratch::new("inbox");
        let (inbox, folder) = folder_in(&d.0.join("Inbox"), Path::new("renders")).unwrap();
        assert!(folder.starts_with(&inbox) && folder.is_dir());
        // a link in the inbox that leads out of it
        std::os::unix::fs::symlink(&d.0, inbox.join("out")).unwrap();
        assert!(folder_in(&inbox, Path::new("out/x")).unwrap_err().message.contains("leads out"));
        // names taken: (2), (3) …, and one with no extension
        for (name, want) in [("a.mov", "a.mov"), ("a.mov", "a (2).mov"), ("a.mov", "a (3).mov"), ("notes", "notes"), ("notes", "notes (2)")] {
            let part = folder.join(".p");
            std::fs::write(&part, name).unwrap();
            assert_eq!(land(&part, &folder, name).unwrap(), folder.join(want));
        }
        assert_eq!(gb(12_000_000_000), "12.0 GB");
        assert_eq!(gb(48 << 20), "50 MB");
    }

    /// MB-873: what a delivery's or a share's job sends from. Under `root` (the watched folder) or a send folder, for
    /// any job; under the asking agent's own folders (its folder and private home, as this node's records have them)
    /// for that agent's jobs alone, but nothing hidden there (`.env`, `.git/…`, its token in `.config/…`) and never
    /// through an own folder that is the machine's home or holds it; nothing outside them, a link or `..` that leads
    /// out included; and a path that isn't a full one is refused. A refusal names folders by full paths, never `~`.
    #[cfg(unix)]
    #[test]
    fn a_job_sends_from_the_machines_folders_and_its_agents_own_only() {
        use crate::types::pointman::v1::MemberRef;
        let d = Scratch::new("sendable");
        let base = d.0.canonicalize().unwrap();
        let machine = base.join("Users/j"); // the machine's home
        let (root, repo, private, elsewhere) = (
            machine.join("Documents/youtube"),
            machine.join("Documents/repos/sheepglm"),
            machine.join(".local/state/message-board/homes/opencode/sheepglm"),
            machine.join("elsewhere"),
        );
        for dir in
            [&root.join(".cache"), &repo.join(".git"), &repo.join("out"), &private.join(".config/opencode"), &elsewhere]
        {
            std::fs::create_dir_all(dir).unwrap();
        }
        for f in [
            root.join("cut.mov"),
            root.join(".cache/cut.mov"),
            repo.join("out/ssapi-12.html"),
            repo.join(".env"),
            repo.join(".git/config"),
            private.join("notes.md"),
            private.join(".config/opencode/opencode.json"),
            elsewhere.join("key.txt"),
            machine.join("notes.txt"),
        ] {
            std::fs::write(&f, "x").unwrap();
        }
        let (r, p, m, b) = (repo.clone(), private.clone(), machine.clone(), base.clone());
        let own: OwnFolders = Arc::new(move |who: &str| match who {
            "sheepglm" => vec![r.clone(), p.clone()],
            "wide" => vec![m.clone(), b.clone()], // spawned in ~/, and in a folder that holds it
            _ => vec![],
        });
        let send = vec![root.clone()];
        let from = |f: &Path, by: Option<&str>| sendable_from(&f.to_string_lossy(), &send, Some(&own), by, &machine);
        let page = repo.join("out/ssapi-12.html");

        // under the watched folder: any job's, as before (hidden or not)
        for by in [None, Some("sheepglm"), Some("scene"), Some("wide")] {
            assert_eq!(from(&root.join("cut.mov"), by).unwrap(), root.join("cut.mov"), "{by:?}");
        }
        assert!(from(&root.join(".cache/cut.mov"), Some("scene")).is_ok());
        // under the agent's own folder and its private home: its own jobs'
        assert_eq!(from(&page, Some("sheepglm")).unwrap(), page);
        assert_eq!(from(&private.join("notes.md"), Some("sheepglm")).unwrap(), private.join("notes.md"));
        for by in [None, Some("scene")] {
            let no = from(&page, by).unwrap_err();
            assert!(no.message.contains(" is outside the folders this machine sends from") && !no.board, "{no:?}");
        }
        // but nothing hidden below them: its .env, its git config, the token in its private home's .config
        for f in [repo.join(".env"), repo.join(".git/config"), private.join(".config/opencode/opencode.json")] {
            let no = from(&f, Some("sheepglm")).unwrap_err();
            assert!(no.message.starts_with(&format!("{} is hidden under @sheepglm's folder ", f.display())), "{no:?}");
            assert!(no
                .message
                .ends_with("nothing under a dot (.config, .ssh, .env, .git) is sent from an agent's own folders"));
        }
        // a link to one, followed first
        std::os::unix::fs::symlink(repo.join(".env"), repo.join("out/env.txt")).unwrap();
        assert!(from(&repo.join("out/env.txt"), Some("sheepglm")).unwrap_err().message.contains(" is hidden under "));
        // an own folder that is the machine's home, or holds it, doesn't count: such an agent sends from root alone
        let no = from(&machine.join("notes.txt"), Some("wide")).unwrap_err();
        let want = format!(
            "{} is outside the folders this machine sends from: {}",
            machine.join("notes.txt").display(),
            root.display()
        );
        assert_eq!((no.message.as_str(), no.board), (want.as_str(), false));
        assert!(from(&page, Some("wide")).is_err() && from(&root.join("cut.mov"), Some("wide")).is_ok());
        // outside both: refused, naming every folder it may send from in full
        let no = from(&elsewhere.join("key.txt"), Some("sheepglm")).unwrap_err();
        let want = format!(
            "{} is outside the folders this machine sends from (and @sheepglm's own): {}, {}, {}",
            elsewhere.join("key.txt").display(),
            private.display(),
            repo.display(),
            root.display()
        );
        assert_eq!((no.message.as_str(), no.board), (want.as_str(), false));
        assert!(!no.message.contains('~'));
        // a link in its folder that leads out, and a `..`, are followed first
        std::os::unix::fs::symlink(elsewhere.join("key.txt"), repo.join("out/link.txt")).unwrap();
        assert!(from(&repo.join("out/link.txt"), Some("sheepglm")).unwrap_err().message.contains(" is outside "));
        assert!(from(&repo.join("../../../elsewhere/key.txt"), Some("sheepglm"))
            .unwrap_err()
            .message
            .contains(" is outside "));
        // a relative path: refused, whoever's job it is
        let no = sendable_from("renders/cut.mov", &send, Some(&own), Some("sheepglm"), &machine).unwrap_err();
        assert_eq!(no.message, "renders/cut.mov: give its full path (/…)");
        // no folder at all: neither the machine's nor the agent's (the home doesn't count)
        for by in ["scene", "wide"] {
            let no = sendable_from(&page.to_string_lossy(), &[], Some(&own), Some(by), &machine).unwrap_err();
            assert!(no.message.contains("sends from no folder"), "{by}: {no:?}");
        }
        assert!(sendable_from(&page.to_string_lossy(), &[], Some(&own), Some("sheepglm"), &machine).is_ok());

        // whose job it is: the delivery's `by`, a handle the node runs, else nobody's
        let of = |name: &str| Delivery {
            by: Some(MemberRef { name: name.into(), ..Default::default() }).into(),
            ..Default::default()
        };
        assert_eq!(by(Some(&of("sheepglm"))), Some("sheepglm"));
        for bad in ["../x", "", "a/b", "Sheep"] {
            assert_eq!(by(Some(&of(bad))), None, "{bad:?}");
        }
        assert_eq!(by(Some(&Delivery::default())), None);
        assert_eq!(by(None), None);
    }
}
