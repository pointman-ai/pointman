//! The node's extensions (docs/dev/extensions.md; MB-191, the Rust node taking over from the Python
//! one): which run here, their processes, the jobs core sends them, what they add to agents' runs,
//! and what the node reports of them.
//!
//! - **Which run:** every one installed, and agent.toml's `extensions`, less those turned off
//!   ([`turned_on`]; James, thread 649 [12181]: there's no allowlist). The node's state folder keeps
//!   `extensions/enabled.json`, `requirements.json` and `failed.json`, and each extension's own folder (its
//!   state, log and checkpoints), as the Python node kept them.
//! - **Settings, a folder each** ([`settings`], MB-383): `~/.config/pointman/extensions/<id>/config.toml`,
//!   written and checked as it starts (one that's wrong is kept stopped, and node health says why), and
//!   looked at every 2 s: an edit starts it again. agent.toml's `[extension_settings]` moved there once.
//! - **Which version:** the newest in `<extensions_dir>/<id>/<version>` within its range that hasn't
//!   failed to start here (a development copy, `<extensions_dir>/<id>/extension.toml`, wins).
//! - **Kept up with:** every 10 s, as the Python node's `follow()`: one added starts, one turned off
//!   stops, one with a newer version moves to it (the new one starts beside the old, which stops
//!   once the new one runs; one that doesn't start is marked failed and the old goes on).
//! - **Jobs:** each running extension's command kinds are offered to core; a job is run in its
//!   extension, its progress PATCHed, and its answer is the job's result (a slash command's or a
//!   panel's `{text, blocks}` as is). A command with `ready_when` is offered only while its status
//!   says so (Resolve's `connected`), as the Python node took Resolve's jobs only then.
//!   A board file it's given is fetched first, a part of a render split across machines answers
//!   with its frames, and `render.join` joins them ([`splits`]).
//! - **Agents' runs:** [`Extensions::prepare_session`] and [`Extensions::session_ended`] call the
//!   extensions with `[sessions]` (rota) around every run the waker starts.
//! - **Panes** (docs/dev/panes.md): `pane.open` is taken while a running extension has `[[panes]]`, and
//!   each pane is fed from its extension ([`panes`]).
//! - **Added and removed from the apps** and by `pointman add` (`extension.install`, `extension.remove`;
//!   [`install`]).
//! - **MCP servers for sessions** (`[mcp]`): their sign-ins, tokens and sessions ([`mcp`]).
//! - **From this machine** (EXT-23): the node's socket runs an extension's command (`ext.call`) and waits on its
//!   events (`ext.wait`), with no core ([`local`]).
//! - **The docs:** core's `docs.publish`, while agent.toml's `docs_repo` says this node publishes them
//!   with the Spacesheep CLI ([`crate::docs_publish`]).

pub mod host;
pub mod install;
pub mod local; // EXT-23
pub mod manifest;
pub mod mcp;
pub mod board_files; // MB-817
mod codex_image; // EXT-274
pub mod content; // TYPES-9
pub mod engine; // VOICE-16
pub mod outputs; // MB-353
pub mod pane_edits; // TYPES-9
pub mod panes;
pub mod pyenv; // MB-379
pub mod schema; // EXT-23
pub mod sdk; // MB-379
pub mod settings; // MB-383
pub mod splits; // MB-356
pub mod version;
pub mod wire; // TYPES-9

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, value::to_raw_value, Map, Value};
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

use crate::docs_publish;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::{Command, Extension, Offer, OfferChange};
use crate::journal::Journal;
use crate::secrets::Vault;
use crate::stream::{Changed, Stream};
use crate::vault_cache::{Kept, Lookup, VaultCache};
use crate::types::pointman::v1::{
    CredentialCodeParams, CredentialCodeResult, CredentialSignInParams, CredentialSignInResult, CredentialWaitParams,
    CredentialWaitResult, DocsPublishParams, PublishParams, PublishResult, RenderJoinParams, RescanParams,
    RescanResult,
};
use host::{Host, Launch, NodeMethods, Refusal};
use manifest::{Manifest, ToolDecl};

/// One `[[tools]]` entry of a running extension, as a session's tool list has it (agent_tools.rs).
#[derive(Debug, Clone, PartialEq)]
pub struct AgentTool {
    pub name: String,
    pub description: String,
    /// The command kind a call makes a job of.
    pub kind: String,
    /// `returns = "result"`: a call waits for the job.
    pub waits: bool,
    /// The command's `params`, as the tool's inputSchema.
    pub schema: serde_json::Value,
    pub extension: String,
    /// `machine = true`: a call may name the machine its job runs on (the schema has it; the command never sees it).
    pub machine: bool,
}
use wire::{
    agents_join_request, AgentRunRequest, AgentsJoinResponse, AgentsSessionsResponse, BoardPostRequest,
    BoardPostResponse, BoardUpdateRequest, BoardUpdateResponse, Call, CommandCancelRequest, CoreCallResponse, CredentialsCodeRequest, CredentialsSignInRequest,
    CredentialsWaitRequest, FilesGetRequest, FilesGetResponse, FilesListRequest, FilesListResponse,
    FilesPublishResponse, FilesPutRequest, FilesPutResponse, NotesChangedRequest, OauthSharedClientResponse,
    OauthTokenRequest, OauthTokenResponse, OwnFile, Reply, RunRef, SecretGetResponse, SecretListResponse,
    SessionEndedRequest, SessionPrepareRequest, SyncsChangedRequest,
};

pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How often the node looks at what's installed and turned on (MB-105's 10 s).
const FOLLOW_EVERY: Duration = Duration::from_secs(10);
/// How long one look at the extensions' folders waits on them: a folder macOS holds while it asks whether
/// the node may open it (a development copy linked into ~/Documents) is passed over until it answers.
const LOOK_WAIT: Duration = Duration::from_secs(3);
/// How often each extension's credentials are counted from the vault anyway (MB-154; an hour since VEL-15): a `vault`
/// frame, the stream coming up and an extension starting each count them at once, so this only catches what they miss.
/// It's also core's backstop for sealing: each count's `GET /v1/node/vault` has core seal the extension's items this
/// machine has no seal of yet, by a machine that holds them and is online then (ext_vault.follow, MB-585). So an item
/// none of its holders was online to seal when the extension came here is sealed within the hour after one is, even
/// if nothing else changes (velocity, thread 28818 [30062]). Keep it counting every hour, whatever else asks.
const CREDENTIALS_EVERY: Duration = Duration::from_secs(3600);
/// How long a re-count waits after what asked for it, so a burst of vault changes is one count of every extension.
const RECOUNT_SETTLE: Duration = Duration::from_secs(2);
/// How long an extension that started is waited for to be running, to count its credentials then (VEL-15): one slower
/// than this is counted at the hour.
const RUNNING_WAIT: Duration = Duration::from_secs(600);
/// How long a new version gets to start beside the old one before it's given up (START_WAIT).
const START_WAIT: Duration = Duration::from_secs(30);
/// What each extension with `[sessions]` gets to prepare a run: a run never waits longer on one.
const PREPARE_WAIT: Duration = Duration::from_secs(10);
/// A run's preparing by one extension this slow is logged.
const SLOW_PREPARE: Duration = Duration::from_millis(500);

/// Signing an extension's account in from the apps (MB-216; agent/sign_in.py), and one that finishes by itself
/// once its page says yes (`credential.wait`, EXT-69).
const SIGN_IN_KINDS: &[&str] = &["credential.sign_in", "credential.code", "credential.wait"];
/// How long a sign-in that waits gives its extension: under core's 15 minutes for it (sign_ins.GIVE_UP_WAITING).
const SIGN_IN_WAIT: Duration = Duration::from_secs(14 * 60);

/// A sign-in link's state that comes back by redirect (MB-816): URL-safe, and too long to guess (core's
/// sign_ins.STATE).
fn redirect_state(s: &str) -> bool {
    (16..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._~-".contains(&b))
}

/// The page a sign-in starts at (EXT-156), as core's sign_ins.start_page: an https link with a host, at most 2,048
/// characters, no spaces or control characters.
fn start_page(s: &str) -> bool {
    let host = s.strip_prefix("https://").map(|rest| rest.split(['/', '?', '#']).next().unwrap_or(""));
    s.len() <= 2048 && host.is_some_and(|h| !h.is_empty()) && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Core's kinds without a dot that an extension's `<id>.<verb>` takes: share_file's `publish` and
/// `rescan` go to the extension that publishes the dailies folder.
const BARE_KINDS: &[&str] = &["publish", "rescan"];

/// A job's params as its extension takes them. One of [`BARE_KINDS`]' is read as its message (PublishParams,
/// RescanParams) and handed on in today's JSON, as the Python node passed it on; an extension's own kind's is its
/// object, as it came.
fn ext_params(kind: &str, params: &Value) -> Result<Value, String> {
    match kind {
        "publish" => jobparams::params::<PublishParams>(params).map(|p| jobparams::value(&p)),
        "rescan" => jobparams::params::<RescanParams>(params).map(|p| jobparams::value(&p)),
        _ => Ok(params.clone()),
    }
}

/// What one of [`BARE_KINDS`] gave back: the extension's answer, checked against its message (PublishResult,
/// RescanResult) and forwarded whole, as its params are, since an extension may say more than core's fields. One that
/// isn't its message goes on as it is, said in the log; an extension's own kind's goes as it is.
fn bare_result(kind: &str, result: Value) -> Value {
    let checked = match kind {
        "publish" => jobparams::v1::<PublishResult>(&result).map(drop),
        "rescan" => jobparams::v1::<RescanResult>(&result).map(drop),
        _ => Ok(()),
    };
    if let Err(e) = checked {
        warn!("{kind}'s result isn't its message ({e}): sent as it is");
    }
    result
}

/// A job's result once its main output is posted: the extension's own answer (a PDF's text, its counts), with
/// core's answer to the post on top (`asset_id`, `version_id`, `number`, `deduped`, `message_id`). Core's alone
/// when the extension's isn't an object.
fn with_published(result: Value, published: Value) -> Value {
    match (result, published) {
        (Value::Object(mut own), Value::Object(post)) => {
            own.extend(post);
            Value::Object(own)
        }
        (_, published) => published,
    }
}

/// The apps' kinds from the Python node's Resolve thread (it took both spellings), each taken by the
/// command it names.
const OLD_KINDS: &[(&str, &str)] = &[("resolve_render", "resolve.render"), ("resolve_still", "resolve.still")];

/// Extensions `moved = ["extensions"]` leaves with the Python node: they move by name.
const MOVED_BY_NAME: &[&str] = &["dailies", "resolve"];

/// How long a command whose extension isn't ready (Resolve closed while its job was on the way) waits
/// for it before failing.
const READY_WAIT: Duration = Duration::from_secs(30 * 60);

/// Core's calls an extension may make through `core.call`, by method and path prefix: what the
/// dailies publisher needs (its syncs, the folder index), and nothing that names a person or a
/// secret.
const CORE_CALLS: &[(&str, &str)] = &[
    ("GET", "/v1/node/syncs"),
    ("PATCH", "/v1/node/syncs/"),
    ("PUT", "/v1/node/agent/index"),
    ("DELETE", "/v1/node/assets/"),
    ("GET", "/v1/node/notes"),
    ("POST", "/v1/node/notes/"),
];

/// And the `github` extension's own, by method and whole path (MB-707): the board's GitHub App and short-lived tokens
/// for its installations, so agents work on GitHub as the App's bot and not as a person. No other extension gets them.
const GITHUB_CALLS: &[(&str, &str)] = &[("GET", "/v1/node/github/app"), ("POST", "/v1/node/github/token")];

/// And core's posts as the extension's robot member sees them, for one whose permissions say `read = true` (EXT-151;
/// James, thread 49759 [54148]), GET only: `posts` (those linking pages), `posts/search`, `channels/{id}/posts`, and
/// `members/{handle}` (EXT-214).
/// The node names the extension to core (`extension=`), over any the extension sent.
const READ_POSTS: &str = "/v1/node/ext/";

/// Whether a path is one of [`READ_POSTS`]' routes.
fn reads_posts(path: &str) -> bool {
    match path.strip_prefix(READ_POSTS) {
        Some("posts" | "posts/search") => true,
        // one member by handle: who spawned and despawned it (EXT-214), never a list
        Some(rest) if rest.starts_with("members/") => {
            rest.len() > 8 && rest[8..].chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
        }
        Some(rest) => rest
            .strip_prefix("channels/")
            .and_then(|c| c.strip_suffix("/posts"))
            .is_some_and(|c| !c.is_empty() && !c.contains('/')),
        None => false,
    }
}

/// And `GET /v1/node/messages/{id}`, for a post the extension made itself (its `files.publish` with a `post`,
/// whose answer has the `message_id`, or its `board.post`): just its reactions, so a ✅ on a Resolve marker's post
/// turns the marker green (James, thread 13661 [14154]). Any other id is a 404 without asking core.
const OWN_POST: &str = "/v1/node/messages/";
/// What of its own post an extension gets back.
const OWN_POST_KEYS: &[&str] = &["id", "channel_id", "in_thread", "deleted", "reactions"];
/// How many of each extension's posts the node keeps, newest, in `extension-posts/<id>.json` in its state folder
/// (not the extension's own, which it can write).
const OWN_POSTS_KEPT: usize = 5000;

/// An extension's own files (`files.put`, `files.list`, `files.get`; EXT-62): the longest path and the most text, as
/// core's extfiles.py has them.
const FILE_PATH_MAX: usize = 200;
const FILE_TEXT_MAX: usize = 256 << 10;

/// The agents this node runs, each with its latest session, for extensions' `agents.sessions`.
/// Each agent by its handle, with its session (its `agent` both halves once the node has its id).
pub type AgentSessions = Arc<dyn Fn() -> Vec<(String, wire::AgentSessionOnMachine)> + Send + Sync>;

/// Agents' live sessions in voice calls, for the extension calls `agents.join`, `agents.say`, `agents.interrupt`
/// and `agents.leave` (docs/dev/call.md "Live sessions"; VOICE-6): the waker's (wakes.rs).
pub trait LiveCalls: Send + Sync {
    fn join(
        &self,
        j: crate::wakes::LiveJoin,
        out: crate::runs::LiveOut,
    ) -> BoxFuture<'_, Result<AgentsJoinResponse, String>>;
    /// Its words, after what's shared in the call as it sees it (VOICE-33): each share's caption, with a frame or
    /// without.
    fn say(
        &self,
        live: i64,
        text: String,
        shown: Vec<crate::types::pointman::v1::call_relay_frame::Shown>,
    ) -> BoxFuture<'_, Result<(), String>>;
    /// Whether frames reach its session: this machine's own always; one on another machine only over a direct stream
    /// to it, never through core (docs/dev/call-video.md).
    fn sees(&self, _live: i64) -> bool {
        true
    }
    fn interrupt(&self, live: i64) -> BoxFuture<'_, Result<(), String>>;
    fn leave(&self, live: i64, why: String) -> BoxFuture<'_, Result<(), String>>;
}

/// Each live session by its run: the extension that joined it, and its call's pane.
type Lives = Arc<Mutex<HashMap<i64, (String, String)>>>;

/// What an `agents.join` adds after a live session's system prompt, at most.
const MAX_INSTRUCTIONS: usize = 16 << 10;
/// One `agents.say`, at most.
const MAX_SAY: usize = 16 << 10;

/// Uploads and publishing, for commands' outputs and extensions' `files.publish` (files.rs).
pub trait Files: Send + Sync {
    /// `/v1/node/publish`'s payload with `file` (a local path) in place of `sha256`; every `file`
    /// inside one of `roots`. Core's answer as is.
    fn publish<'a>(&'a self, body: Value, roots: &'a [PathBuf]) -> BoxFuture<'a, anyhow::Result<Value>>;
    /// A JSON body sent gzipped (`PUT /v1/node/agent/index`), over HTTPS: (status, body).
    fn put_gzip<'a>(&'a self, path: &'a str, body: &'a Value) -> BoxFuture<'a, anyhow::Result<(u16, Value)>>;
    /// One file uploaded: its sha256 (a split render's part, for the join).
    fn upload<'a>(&'a self, path: &'a Path, mime: &'a str) -> BoxFuture<'a, anyhow::Result<String>>;
    /// A file core links to, saved at `dest`; checked against `sha256` when it's given.
    fn download<'a>(
        &'a self,
        url: &'a str,
        dest: &'a Path,
        sha256: Option<&'a str>,
    ) -> BoxFuture<'a, anyhow::Result<()>>;
}

impl Files for crate::files::Files {
    fn publish<'a>(&'a self, body: Value, roots: &'a [PathBuf]) -> BoxFuture<'a, anyhow::Result<Value>> {
        Box::pin(crate::files::Files::publish(self, body, roots))
    }
    fn put_gzip<'a>(&'a self, path: &'a str, body: &'a Value) -> BoxFuture<'a, anyhow::Result<(u16, Value)>> {
        Box::pin(crate::files::Files::put_gzip(self, path, body))
    }
    fn upload<'a>(&'a self, path: &'a Path, mime: &'a str) -> BoxFuture<'a, anyhow::Result<String>> {
        fn quiet(_: f64) {}
        Box::pin(crate::files::Files::upload(self, path, Some(mime), &quiet))
    }
    fn download<'a>(
        &'a self,
        url: &'a str,
        dest: &'a Path,
        sha256: Option<&'a str>,
    ) -> BoxFuture<'a, anyhow::Result<()>> {
        Box::pin(crate::files::Files::download(self, url, dest, sha256))
    }
}

/// Where the node finds its extensions and their state.
#[derive(Clone)]
pub struct Options {
    pub extensions_dir: PathBuf,
    /// the Python node's state folder (STATE_DIR): `extensions/…` in it
    pub state_dir: PathBuf,
    pub agent_config: PathBuf,
    /// every extension's settings folder is in this (`~/.config/pointman/extensions`, settings.rs)
    pub config_dir: PathBuf,
    pub node: String,
    pub machine: String,
    /// what the node takes besides its extensions' kinds (`--kinds`)
    pub base_kinds: Vec<String>,
    /// the Python every Python extension runs on instead of uv's (`$POINTMAN_EXTENSIONS_PYTHON`, tests)
    pub python: Option<PathBuf>,
    pub sdk: Option<PathBuf>,
    /// uv, which gives each Python extension its Python ([`pyenv`]), or why the node hasn't one (uv.rs)
    pub uv: crate::uv::Uv,
}

pub struct Extensions {
    opts: Options,
    stream: Arc<Stream>,
    vault: Arc<Vault>,
    /// Waker's home root can differ from the extension host's own state directory.
    harness_home_root: Mutex<Option<PathBuf>>,
    files: Mutex<Option<Arc<dyn Files>>>,
    /// the agents this node runs, for `agents.sessions` ([`Extensions::set_agents`])
    agents: Mutex<Option<AgentSessions>>,
    /// agents' live sessions in calls ([`Extensions::set_live`]), and whose each is
    live: Mutex<Option<Arc<dyn LiveCalls>>>,
    lives: Lives,
    /// what each agent in a call has seen of its shares, and its turns waiting for their frames (VOICE-33)
    sight: std::sync::OnceLock<Arc<crate::call_sight::Sight>>,
    hosts: Mutex<BTreeMap<String, Arc<Host>>>,
    /// the version folder each was last tried from, so a version that won't start is tried once
    tried: Mutex<HashMap<String, PathBuf>>,
    /// each extension's credentials this machine holds, by form (MB-154); None until counted
    have: Mutex<HashMap<String, HashMap<String, u32>>>,
    moving: tokio::sync::Mutex<()>,
    events: Mutex<Option<mpsc::UnboundedSender<(String, String)>>>,
    panes: Arc<panes::Panes>,
    /// one offer at a time, each from one look at the extensions' states (offer)
    offering: Mutex<()>,
    /// What the last offer said of the extensions and their kinds, whoever sent it: the 2 s look offers again when
    /// what it sees isn't that (MB-666: a restart's own offer, sent while the new process was starting, left the look's
    /// copy at what it saw before, so the extension running again changed nothing it compared).
    last_offered: Mutex<(Vec<Extension>, Vec<String>)>,
    /// what the node takes besides its extensions' kinds: `--kinds` at the start, then each `update`'s
    base_kinds: Mutex<Vec<String>>,
    /// core's URL and the node's token, for packages (install.rs)
    core: Mutex<Option<(String, String)>>,
    /// the workspace extensions' posts go in, once GetMe has said it (post_as)
    workspace: Mutex<Option<String>>,
    /// where the coding harnesses are looked for, as the node's report has them (harnesses.rs): installs and removals
    /// of one come here too, as kind `harness` (install.rs)
    harnesses: Mutex<Option<crate::harnesses::Search>>,
    /// whether the last offer had the apps' adds and removes ([`Extensions::manages`])
    managing: AtomicBool,
    /// sessions' MCP servers: their socket and whose sessions are whose (mcp.rs)
    mcp: mcp::Mcp,
    /// each extension's jobs going now, so node health's fixes don't restart one mid-job (MB-350)
    jobs: Arc<Mutex<HashMap<String, usize>>>,
    /// one started, stopped or moved, or its credentials' count changed: node health reports again
    /// (core opens an extension's vault items once a report lists it)
    changed: Arc<tokio::sync::Notify>,
    /// the extensions whose folders are being looked at ([`Extensions::looked_up`])
    looking: Arc<Mutex<BTreeSet<String>>>,
    /// each one's settings as it was last started: an edit since starts it again (MB-383)
    seen: Mutex<HashMap<String, Seen>>,
    /// The `[[tools]]` left out of the sessions' lists as the last list had them, by name: the extension and why
    /// ([`Extensions::agent_tools`]); node health says each.
    tool_clashes: Mutex<BTreeMap<String, (String, String)>>,
    /// agent.toml's tables that couldn't move to their files yet, by name, and why (settings.rs)
    stuck: Mutex<BTreeMap<String, String>>,
    /// the move is done: nothing to try again
    moved_done: AtomicBool,
    /// what the last move said when it failed, so it's said once
    move_said: Mutex<Option<String>>,
    /// a newest version kept from starting by its settings while an older one goes on: its version, why
    newer_held: Mutex<HashMap<String, (String, String)>>,
    /// agent.toml's stamp at the last 2 s look, and the extensions it had tables for
    agent_tables: Mutex<Option<(Option<settings::Stamp>, BTreeSet<String>)>>,
    /// a 2 s look is going (off the runtime): the next waits for it rather than piling up
    settings_look: Arc<AtomicBool>,
    /// a move is going (off the runtime), likewise
    moving_settings: AtomicBool,
    /// the behaviours and agent profiles turned on here, as the offer says them (`installed`, with their version): no
    /// host does, since neither runs a process ([`Extensions::note_behaviour`])
    behaviours: Mutex<BTreeMap<String, Extension>>,
    /// the calls this node hosts and their engine's host (VOICE-16, [`Extensions::start_calls`])
    calls: std::sync::OnceLock<(Arc<crate::calls::Hosted>, Arc<Host>)>,
    /// the seals of the vault this node keeps, and the journal its uses go in (MB-730, vault_cache.rs)
    vault_cache: Arc<VaultCache>,
    journal: Arc<Journal>,
    /// a count of every extension's credentials wanted soon ([`Extensions::recount`], VEL-15): one waiting at most,
    /// and what [`Extensions::start`] counts them on
    recount_ask: mpsc::Sender<()>,
    recount_asked: Mutex<Option<mpsc::Receiver<()>>>,
}

/// What an extension's settings were when it was started: its config.toml as it was read (None when there
/// was none), that file's stamp from before the read (None when the node wrote it), and whether agent.toml
/// still had a table for it.
#[derive(Clone, PartialEq, Debug)]
struct Seen {
    file: Option<String>,
    stamp: Option<settings::Stamp>,
    left_behind: bool,
}

/// One 2 s look at the extensions' settings (off the runtime): agent.toml parsed only when its stamp
/// changed, and each config.toml read only when its stamp did. The extensions to start again (an edit,
/// or a table that came or went), those whose file was only touched (its new stamp, the same text), and
/// agent.toml's stamp and tables for the next look.
#[allow(clippy::type_complexity)]
fn look_at_settings(
    root: &Path,
    agent: &Path,
    cache: Option<(Option<settings::Stamp>, BTreeSet<String>)>,
    seen: Vec<(String, Seen)>,
) -> (Vec<String>, Vec<(String, Option<settings::Stamp>, Option<String>)>, (Option<settings::Stamp>, BTreeSet<String>))
{
    let agent_stamp = settings::stamp(agent);
    let tables = match cache {
        Some((stamp, tables)) if stamp == agent_stamp => tables,
        _ => std::fs::read_to_string(agent)
            .ok()
            .and_then(|t| t.parse::<toml::Table>().ok())
            .and_then(|t| {
                t.get("extension_settings").and_then(toml::Value::as_table).map(|t| t.keys().cloned().collect())
            })
            .unwrap_or_default(),
    };
    let (mut again, mut touched) = (vec![], vec![]);
    for (id, was) in seen {
        if tables.contains(&id) != was.left_behind {
            again.push(id);
            continue;
        }
        let path = settings::file(root, &id);
        let stamp = settings::stamp(&path);
        if stamp == was.stamp {
            continue;
        }
        let text = std::fs::read_to_string(&path).ok();
        if text == was.file {
            touched.push((id, stamp, text));
        } else {
            again.push(id);
        }
    }
    (again, touched, (agent_stamp, tables))
}

/// Stops an extension's process and waits (up to 10 s) until it has: two never share its state.
async fn stop_and_wait(host: &Host) {
    host.stop();
    let until = Instant::now() + Duration::from_secs(10);
    while host.held().is_none() && host.state() != "off" && Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// One job going in an extension, counted until it's dropped.
struct Going {
    jobs: Arc<Mutex<HashMap<String, usize>>>,
    id: String,
}

impl Drop for Going {
    fn drop(&mut self) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(n) = jobs.get_mut(&self.id) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                jobs.remove(&self.id);
            }
        }
    }
}

fn read_json(path: &Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// The folder an extension runs from, in `dir` with the node's extensions state in `state`: a development
/// copy, else the newest installed version within its range that hasn't failed to start here.
/// The extensions that run here, and whose behaviours and `[permissions] rules` every run here gets (James, thread
/// 649 [12181]: no allowlist): `configured` (agent.toml's `extensions`), then every one installed in `dir`, less
/// those turned off in `state` (`enabled.json`'s `off`: `pointman remove` and the apps' remove), each once. Only
/// `dir`'s names are read, never a development copy linked from elsewhere.
pub fn turned_on(dir: &Path, state: &Path, configured: &[String]) -> Vec<String> {
    let off = strings(read_json(&state.join("enabled.json")).get("off"));
    let mut installed: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    installed.sort();
    let mut out: Vec<String> = Vec::new();
    for id in configured.iter().chain(&installed) {
        if crate::behaviors::valid_id(id) && !off.contains(id) && !out.contains(id) {
            out.push(id.clone());
        }
    }
    out
}

/// The installed candidate for the host, before reading its manifest.
fn root_in(dir: &Path, state: &Path, id: &str) -> Option<PathBuf> {
    let base = dir.join(id);
    if base.join("extension.toml").exists() {
        return Some(base);
    }
    let failed = failed_in(state);
    let skip: Vec<String> =
        failed.get(id).and_then(Value::as_object).map(|m| m.keys().cloned().collect()).unwrap_or_default();
    let want = read_json(&state.join("requirements.json")).get(id).and_then(Value::as_str).map(str::to_string);
    let mut versions: Vec<String> = std::fs::read_dir(&base)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|v| !v.starts_with('.') && version::valid(v) && base.join(v).join("extension.toml").exists())
        .filter(|v| !skip.contains(v))
        .filter(|v| want.as_deref().is_none_or(|w| version::in_range(v, w).unwrap_or(true)))
        .collect();
    versions.sort_by(|a, b| version::cmp(a, b));
    versions.pop().map(|v| base.join(v))
}

/// The host's selected release when its manifest can't be read. Development copies are edited in place.
/// The outer option indicates whether the guarded read answered.
pub(crate) fn refused_release(dir: &Path, state: &Path, id: &str) -> Option<Option<(String, bool)>> {
    let state = state.to_path_buf();
    crate::guarded::extension(dir, id, move |dir, id| {
        let root = root_in(dir, &state, id)?;
        if root == dir.join(id) {
            return None;
        }
        let error = Manifest::load(&root).err()?;
        let harness = error.downcast_ref::<manifest::UnknownManifestKey>().is_some_and(|key| key.legacy_harness());
        Some((root.file_name()?.to_str()?.to_string(), harness))
    })
}

/// The versions that didn't start here, by extension (`failed.json` in the extensions state).
fn failed_in(state: &Path) -> Map<String, Value> {
    read_json(&state.join("failed.json")).as_object().cloned().unwrap_or_default()
}

fn write_json(path: &Path, v: &Value) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("tmp");
    let ok =
        std::fs::write(&tmp, serde_json::to_string(v).unwrap_or_default()).and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = ok {
        warn!("writing {}: {e}", path.display());
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

/// The Python that runs every `runtime = "python3.x"` extension in place of uv's for each ([`pyenv`]):
/// `$POINTMAN_EXTENSIONS_PYTHON`, for tests, else none. And the SDK (`pointman_extension`) they import:
/// `$POINTMAN_EXTENSIONS_SDK` (tests), else this binary's own, written into `state_dir` ([`sdk`]).
pub fn python_runtime(state_dir: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let sdk = match crate::config::env("EXTENSIONS_SDK") {
        Some(p) => Some(PathBuf::from(p)),
        None => sdk::write(state_dir)
            .map_err(|e| warn!("the extensions' SDK wasn't written into {}: {e}", state_dir.display()))
            .ok(),
    };
    (crate::config::env("EXTENSIONS_PYTHON").map(PathBuf::from), sdk)
}

/// The Python node's state folder (config.py's STATE_DIR), where extensions keep theirs.
pub fn default_state_dir() -> PathBuf {
    match crate::config::env("AGENT_STATE") {
        Some(p) => crate::config::expand(Path::new(&p)),
        None if cfg!(target_os = "macos") => {
            crate::config::home().join("Library/Application Support/message-board/agent")
        }
        None => crate::config::home().join(".local/state/message-board/agent"),
    }
}

/// `~/x` as the home folder's.
fn expand(p: &str) -> PathBuf {
    crate::config::expand(Path::new(p))
}

impl Extensions {
    /// Video panes take terminals' keys, listener and iroh endpoint (docs/dev/video.md), and close after
    /// `no_viewer` with no path attached.
    pub fn set_terminals(&self, terminals: Arc<crate::terminals::Terminals>, no_viewer: std::time::Duration) {
        self.panes.set_terminals(terminals, no_viewer);
    }

    pub fn set_harness_home_root(&self, root: PathBuf) {
        *self.harness_home_root.lock().unwrap() = Some(root);
    }

    pub fn new(opts: Options, stream: Arc<Stream>, vault: Arc<Vault>) -> Arc<Extensions> {
        let panes = panes::Panes::new(stream.clone(), opts.machine.clone());
        let mcp = mcp::Mcp::new(&opts.state_dir);
        let base_kinds = Mutex::new(opts.base_kinds.clone());
        let journal = Journal::new(&opts.state_dir);
        let offline = crate::config::vault_offline(Some(&opts.agent_config));
        let vault_cache = VaultCache::new(&opts.state_dir, journal.clone(), offline);
        let (recount_ask, recount_asked) = mpsc::channel(1);
        Arc::new(Extensions {
            opts,
            stream,
            vault,
            harness_home_root: Mutex::new(None),
            files: Mutex::new(None),
            agents: Mutex::new(None),
            live: Mutex::new(None),
            lives: Lives::default(),
            sight: std::sync::OnceLock::new(),
            hosts: Mutex::new(BTreeMap::new()),
            tried: Mutex::new(HashMap::new()),
            have: Mutex::new(HashMap::new()),
            moving: tokio::sync::Mutex::new(()),
            events: Mutex::new(None),
            panes,
            offering: Mutex::new(()),
            last_offered: Mutex::default(),
            base_kinds,
            core: Mutex::new(None),
            workspace: Mutex::new(None),
            harnesses: Mutex::new(None),
            managing: AtomicBool::new(false),
            mcp,
            jobs: Arc::default(),
            changed: Arc::default(),
            looking: Arc::default(),
            seen: Mutex::default(),
            tool_clashes: Mutex::default(),
            stuck: Mutex::default(),
            moved_done: AtomicBool::new(false),
            move_said: Mutex::default(),
            newer_held: Mutex::default(),
            agent_tables: Mutex::default(),
            settings_look: Arc::default(),
            moving_settings: AtomicBool::new(false),
            behaviours: Mutex::default(),
            calls: std::sync::OnceLock::new(),
            vault_cache,
            journal,
            recount_ask,
            recount_asked: Mutex::new(Some(recount_asked)),
        })
    }

    /// Hosts calls from now on (VOICE-16, docs/dev/calls.md "The node"): the engine built into this binary written
    /// out and run on a host of its own (engine.rs), its call panes answered by the node, its five jobs taken, and
    /// each hello naming the calls hosted here. A build without the engine hosts none.
    /// `warm`: whether the engine starts now, so it's ready before anyone calls; else at the first call this node hosts.
    pub fn start_calls(self: &Arc<Self>, warm: crate::nodetoml::CallsWarm) {
        if !engine::built_in() && crate::config::env("CALL_ENGINE").is_none() {
            warn!("this build has no calls' engine: it hosts no calls");
            return;
        }
        // `$POINTMAN_CALL_ENGINE`: an engine's folder to run in place of the built-in one (tests' stand-in, an engine
        // being worked on), on `$POINTMAN_CALL_ENGINE_PYTHON` in place of its own environment's
        let root = match crate::config::env("CALL_ENGINE") {
            Some(given) => PathBuf::from(given),
            None => match engine::write(&self.opts.state_dir) {
                Ok(root) => root,
                Err(e) => {
                    warn!(
                        "the calls' engine wasn't written into {}: {e}; this node hosts no calls",
                        self.opts.state_dir.display()
                    );
                    return;
                }
            },
        };
        let launch = Launch {
            node: self.opts.node.clone(),
            machine: self.opts.machine.clone(),
            settings: json!({}),
            config_dir: self.opts.config_dir.join(engine::ID),
            roots: vec![],
            env: vec![],
            python: crate::config::env("CALL_ENGINE_PYTHON").map(PathBuf::from),
            sdk: None,
            uv: self.opts.uv.clone(),
        };
        let methods: Arc<dyn NodeMethods> = self.clone();
        let host = Host::new(root, engine::manifest(), &self.ext_state(), launch, methods, None);
        host.set_engine();
        let engine = Arc::new(crate::calls::HostEngine::new(host.clone()));
        let booted = engine.clone();
        tokio::spawn(async move { booted.start_with_node(warm).await });
        let hosted = crate::calls::Hosted::new(engine, Arc::new(crate::calls::StreamCore(self.stream.clone())));
        // `$POINTMAN_CALL_MARKS`: a test's folder for them, never the machine's own
        hosted.mark_calls_in(crate::config::env("CALL_MARKS").map(PathBuf::from).unwrap_or_else(crate::calls::markers_dir));
        let tap = Arc::downgrade(&hosted);
        host.tap_calls(Arc::new(move |pane: &str, e: &wire::PaneEventRequest| {
            if let (Some(h), Some(e)) = (tap.upgrade(), e.event.as_option()) {
                h.engine_event(pane, &wire::from_struct(e));
            }
        }));
        self.panes.set_hosted(hosted.clone(), host.clone());
        // its calls' shares, for what agents in them see (VOICE-33)
        if let Some(sight) = self.sight.get() {
            let h = Arc::downgrade(&hosted);
            sight.set_stores(Arc::new(move |call: &str| {
                h.upgrade()?.shares(call).map(|s| s as Arc<dyn crate::call_sight::Shares>)
            }));
        }
        let ids = Arc::downgrade(&hosted);
        self.stream.set_hosted_calls(Arc::new(move || ids.upgrade().map(|h| h.ids()).unwrap_or_default()));
        let _ = self.calls.set((hosted, host.clone()));
        info!("hosting calls, with the engine in {}", host.root.display());
    }

    /// The node is stopping: every call it hosts ends SHUTDOWN, core told within `wait` (VOICE-16).
    pub async fn end_calls(&self, wait: std::time::Duration) {
        if let Some((hosted, _)) = self.calls.get() {
            hosted.shutdown(wait).await;
        }
    }

    /// Notified when node health should report again (an extension started, stopped or moved, or its
    /// credentials' count changed).
    pub fn changed(&self) -> Arc<tokio::sync::Notify> {
        self.changed.clone()
    }

    /// The extension running (or starting, or failed) here as `id`.
    pub fn host(&self, id: &str) -> Option<Arc<Host>> {
        self.hosts.lock().unwrap().get(id).cloned()
    }

    /// The jobs going now, in one extension or (`None`) in all of them.
    pub fn jobs_going(&self, id: Option<&str>) -> usize {
        let jobs = self.jobs.lock().unwrap();
        match id {
            Some(id) => jobs.get(id).copied().unwrap_or(0),
            None => jobs.values().sum(),
        }
    }

    pub fn set_files(&self, files: Arc<dyn Files>) {
        *self.files.lock().unwrap() = Some(files);
    }

    /// What `agents.sessions` answers with: the waker's agents ([`crate::wakes::Waker::agent_sessions`]).
    pub fn set_agents(&self, agents: AgentSessions) {
        *self.agents.lock().unwrap() = Some(agents);
    }

    /// Calls agents here are in now: their panes (keep-awake's working mode counts them: awake/).
    pub fn calls_going(&self) -> usize {
        let lives = self.lives.lock().unwrap();
        let panes: std::collections::HashSet<&String> = lives.values().map(|(_, pane)| pane).collect();
        panes.len()
    }

    /// What agents see of the calls' shares (call_sight.rs): set before [`Extensions::start_calls`].
    pub fn set_sight(&self, sight: Arc<crate::call_sight::Sight>) {
        let _ = self.sight.set(sight);
    }

    /// Agents' live sessions in calls (the waker's). A call pane that closes, whatever closes it (the app, the
    /// extension, the extension stopping, the node losing core), takes its agents' sessions with it, so none holds
    /// an agent's posts after its call (pick 6).
    pub fn set_live(&self, calls: Arc<dyn LiveCalls>) {
        *self.live.lock().unwrap() = Some(calls.clone());
        let lives = self.lives.clone();
        self.panes.on_call_closed(Arc::new(move |pane: &str| {
            let gone: Vec<i64> =
                lives.lock().unwrap().iter().filter(|(_, (_, p))| p == pane).map(|(l, _)| *l).collect();
            for live in gone {
                let calls = calls.clone();
                tokio::spawn(async move {
                    if let Err(e) = calls.leave(live, "its call ended".into()).await {
                        debug!("live session {live}: leaving with its call: {e}");
                    }
                });
            }
        }));
    }

    /// The call a live session is in, when this node hosts it: by its pane.
    fn call_of_live(&self, live: i64) -> Option<String> {
        let pane = self.lives.lock().unwrap().get(&live).map(|(_, p)| p.clone())?;
        self.calls.get().and_then(|(h, _)| h.call_of(&pane))
    }

    /// A live session of `ext`'s: refused for one it didn't join.
    fn own_live(&self, ext: &str, live: &RunRef) -> Result<(Arc<dyn LiveCalls>, i64), String> {
        let calls = self.live.lock().unwrap().clone().ok_or("this node runs no live sessions")?;
        let live = wire::run_number(live).ok_or("live: the session's id, from agents.join")?;
        match self.lives.lock().unwrap().get(&live) {
            Some((owner, _)) if owner == ext => Ok((calls, live)),
            Some(_) => Err(format!("live session {live} is another extension's")),
            None => Err(format!("no live session {live} here (it left, or never joined)")),
        }
    }

    /// One of `ext`'s calls on agents' live sessions (docs/dev/call.md "Live sessions"; VOICE-6). An agent joins
    /// in the thread of one of `ext`'s own open call panes; what its session says goes to `ext` alone, and only `ext`
    /// speaks to it, interrupts it or takes it out.
    async fn live_call(&self, ext: &str, call: Call) -> Result<Reply, String> {
        let join = match call {
            Call::AgentsSay(r) => {
                let (calls, live) = self.own_live(ext, &r.live)?;
                let said = Some(r.text).filter(|t| !t.trim().is_empty()).ok_or("agents.say needs the text")?;
                if said.len() > MAX_SAY {
                    return Err(format!("agents.say's text is over {} KiB", MAX_SAY >> 10));
                }
                let Some(sight) = self.sight.get() else {
                    return calls.say(live, said, vec![]).await.map(|_| Reply::AgentsSay(Default::default()));
                };
                // answered once it's queued: the frames are picked after, and go in before the words (call-video.md)
                let store = self.call_of_live(live).and_then(|call| sight.store(&call));
                sight.say(calls, live, said, r.to_ms, store);
                return Ok(Reply::AgentsSay(Default::default()));
            }
            Call::AgentsInterrupt(r) => {
                let (calls, live) = self.own_live(ext, &r.live)?;
                let done = match self.sight.get() {
                    // after a turn still having its frames picked, so it stops the answer to that one
                    Some(sight) => sight.interrupt(calls, live).await,
                    None => calls.interrupt(live).await,
                };
                return done.map(|_| Reply::AgentsInterrupt(Default::default()));
            }
            Call::AgentsLeave(r) => {
                let (calls, live) = self.own_live(ext, &r.live)?;
                return calls
                    .leave(live, format!("{ext} took it out of the call"))
                    .await
                    .map(|_| Reply::AgentsLeave(Default::default()));
            }
            Call::AgentsJoin(join) => join,
            other => return Err(format!("no method {}", other.method())),
        };
        let calls = self.live.lock().unwrap().clone().ok_or("this node runs no live sessions")?;
        let agent = wire::handle_of(&join.agent).filter(|a| !a.is_empty()).ok_or("agents.join needs the agent")?;
        let pane = Some(join.pane.id.clone()).filter(|p| !p.is_empty()).ok_or("agents.join needs the call's pane")?;
        let channel = self.panes.call_channel(&pane, ext)?;
        let instructions = join.instructions.clone();
        if instructions.as_ref().is_some_and(|i| i.len() > MAX_INSTRUCTIONS) {
            return Err(format!("agents.join's instructions are over {} KiB", MAX_INSTRUCTIONS >> 10));
        }
        // the calls' engine joins agents to the calls the node hosts (VOICE-16): they're the node's to list
        let hosted = self.calls.get().filter(|(_, e)| e.id == ext).map(|(h, e)| (h.clone(), e.clone()));
        let host = match &hosted {
            Some((_, engine)) => engine.clone(),
            None => self.hosts.lock().unwrap().get(ext).cloned().ok_or_else(|| format!("{ext} isn't running"))?,
        };
        let lives = self.lives.clone();
        let sight = self.sight.get().cloned();
        let left_call = hosted.as_ref().map(|(h, _)| Arc::downgrade(h));
        let out: crate::runs::LiveOut = Arc::new(move |note: crate::runs::LiveNote| {
            use crate::runs::LiveNote;
            use crate::types::pointman::extension::v1::agents_tool_request;
            let call = left_call.as_ref().and_then(|h| h.upgrade());
            match note {
                LiveNote::Text(n) => host.notify(&n),
                LiveNote::Tool(n) => {
                    if let (Some(h), Some(live)) = (&call, wire::run_number(&n.live)) {
                        match n.state.as_known() {
                            Some(agents_tool_request::State::STATE_END) => h.agent_stepped(live, Some(&n.id)),
                            _ => h.agent_steps(live, &n.id, &n.text),
                        }
                    }
                    host.notify(&n)
                }
                LiveNote::Turn(n) => {
                    // a turn cut off may leave a tool with no result
                    if let (Some(h), Some(live)) = (&call, wire::run_number(&n.live)) {
                        h.agent_stepped(live, None);
                    }
                    host.notify(&n)
                }
                LiveNote::Left(n) => {
                    if let Some(live) = wire::run_number(&n.live) {
                        lives.lock().unwrap().remove(&live);
                        if let Some(s) = &sight {
                            s.left(live);
                        }
                        if let Some(h) = &call {
                            h.agent_left(live);
                        }
                    }
                    host.notify(&n)
                }
            }
            .is_ok()
        });
        let effort = join.effort.and_then(|e| e.as_known()).and_then(|e| {
            use agents_join_request::Effort;
            Some(match e {
                Effort::EFFORT_LOW => "low",
                Effort::EFFORT_MEDIUM => "medium",
                Effort::EFFORT_HIGH => "high",
                Effort::EFFORT_XHIGH => "xhigh",
                Effort::EFFORT_MAX => "max",
                Effort::EFFORT_UNSPECIFIED => return None,
            })
        });
        let join = crate::wakes::LiveJoin {
            agent: agent.to_string(),
            pane: pane.clone(),
            channel,
            // a hosted call's: an agent on another machine joins it through core (callrelay.rs, VOICE-23)
            call: hosted.as_ref().and_then(|(h, _)| h.call_of(&pane)),
            instructions,
            effort: effort.map(str::to_string),
        };
        let joined = calls.join(join, out).await?;
        if let Some(live) = wire::run_number(&joined.live) {
            if let Some((h, _)) = &hosted {
                h.agent_joined(&pane, agent, live);
                if let (Some(sight), Some(call)) = (self.sight.get(), h.call_of(&pane)) {
                    sight.joined(live, &call);
                }
            }
            self.lives.lock().unwrap().insert(live, (ext.to_string(), pane));
        }
        Ok(Reply::AgentsJoin(joined))
    }

    fn ext_state(&self) -> PathBuf {
        self.opts.state_dir.join("extensions")
    }

    fn own_posts_file(&self, id: &str) -> PathBuf {
        self.opts.state_dir.join("extension-posts").join(format!("{id}.json"))
    }

    /// The posts `id` made with `files.publish` and `board.post`, oldest first ([`OWN_POST`]).
    fn own_posts(&self, id: &str) -> Vec<i64> {
        let kept = read_json(&self.own_posts_file(id));
        kept.as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
    }

    /// One more post of `id`'s, kept with its newest [`OWN_POSTS_KEPT`].
    fn keep_own_post(&self, id: &str, message: i64) {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap();
        let mut posts = self.own_posts(id);
        if posts.contains(&message) {
            return;
        }
        posts.push(message);
        posts.drain(..posts.len().saturating_sub(OWN_POSTS_KEPT));
        write_json(&self.own_posts_file(id), &json!(posts));
    }

    // ------------------------------------------------------------ which run here

    fn agent_toml(&self) -> toml::Table {
        std::fs::read_to_string(&self.opts.agent_config)
            .ok()
            .and_then(|t| t.parse::<toml::Table>().ok())
            .unwrap_or_default()
    }

    /// The extensions this node runs ([`turned_on`]).
    pub fn wanted(&self) -> Vec<String> {
        let configured: Vec<String> = self
            .agent_toml()
            .get("extensions")
            .and_then(|e| e.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let mut out = turned_on(&self.opts.extensions_dir, &self.ext_state(), &configured);
        // beside the Python node, only what agent.toml's `moved` gives this one (config.py's `moved`):
        // the rest it still runs, and two processes mustn't share one extension's state
        if let Some(moved) = self.agent_toml().get("moved").and_then(|m| m.as_array()).cloned() {
            let moved: Vec<String> = moved.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
            let all = moved.iter().any(|m| m == "extensions");
            out.retain(|e| moved.contains(e) || (all && !MOVED_BY_NAME.contains(&e.as_str())));
        }
        out
    }

    /// Its settings as it starts: config.toml, written when it isn't there and checked against the
    /// manifest; what's wrong when it can't start with them, a table in agent.toml included (one that
    /// couldn't move says why). What it was started with is kept, the text as it was read, so an edit
    /// after that read is seen. On a version move, the keys only the version the file was written for had
    /// are taken out of it, each logged (MB-539): that version's manifest is read from its installed folder.
    fn settings(&self, manifest: &Manifest) -> Result<Map<String, Value>, String> {
        let id = manifest.id();
        let left = settings::left_in_agent_toml(&self.agent_toml(), id);
        let held = self.stuck.lock().unwrap().get(id).cloned();
        let got = match held.or_else(|| left.then(|| settings::left_behind(id, &self.opts.config_dir))) {
            Some(why) => {
                let (text, stamp) = settings::snapshot(&self.opts.config_dir, id);
                settings::Prepared { values: Err(why), text, stamp, taken_out: vec![] }
            }
            None => {
                let base = self.opts.extensions_dir.join(id);
                let was = |v: &str| version::valid(v).then(|| Manifest::load(&base.join(v)).ok()).flatten();
                settings::prepare(&self.opts.config_dir, manifest, &was)
            }
        };
        for line in &got.taken_out {
            info!("extension {line}");
        }
        self.seen.lock().unwrap().insert(id.to_string(), Seen { file: got.text, stamp: got.stamp, left_behind: left });
        got.values
    }

    /// agent.toml's `[extension_settings]` moved to each extension's config.toml (MB-383): at the start,
    /// then again every 10 s while a table couldn't move (until it can, or it's done). Each file gets just
    /// its values, and every key when the extension first starts: no extension's folder is read here, on
    /// the runtime (thread 868 [5911]).
    pub fn move_settings(&self) {
        if self.moved_done.load(Ordering::Relaxed) {
            return;
        }
        let moved = settings::move_from_agent_toml(
            &self.opts.agent_config,
            &self.opts.config_dir,
            &self.ext_state().join(settings::MOVED),
            &settings::today(),
            &|_| None,
        );
        match moved {
            Ok(m) => {
                if !m.moved.is_empty() {
                    info!(
                        "extensions: agent.toml's settings for {} moved to {}",
                        m.moved.join(", "),
                        settings::tilde(&self.opts.config_dir)
                    );
                }
                let mut stuck = self.stuck.lock().unwrap();
                for (name, why) in &m.stuck {
                    if stuck.get(name) != Some(why) {
                        warn!("extensions: {why}");
                    }
                }
                *stuck = m.stuck;
                self.moved_done.store(m.done, Ordering::Relaxed);
                *self.move_said.lock().unwrap() = None;
            }
            Err(e) => {
                let mut said = self.move_said.lock().unwrap();
                if said.as_deref() != Some(e.as_str()) {
                    warn!("extensions: agent.toml's [extension_settings] weren't moved: {e}");
                    *said = Some(e);
                }
            }
        }
    }

    /// [`Extensions::move_settings`] on a blocking thread, waited for up to [`LOOK_WAIT`]; one still going
    /// (a disk that makes it wait) isn't started again until it's back.
    async fn move_settings_off_runtime(self: &Arc<Self>) {
        if self.moved_done.load(Ordering::Relaxed) || self.moving_settings.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        let task = tokio::task::spawn_blocking(move || {
            me.move_settings();
            me.moving_settings.store(false, Ordering::SeqCst);
        });
        if tokio::time::timeout(LOOK_WAIT, task).await.is_err() {
            warn!("extensions: moving agent.toml's settings didn't finish in {LOOK_WAIT:?}; the extensions go on");
        }
    }

    fn failed(&self) -> Map<String, Value> {
        failed_in(&self.ext_state())
    }

    fn mark_failed(&self, id: &str, version: &str, why: &str) {
        let mut all = self.failed();
        let entry = all.entry(id.to_string()).or_insert_with(|| json!({}));
        if let Some(m) = entry.as_object_mut() {
            m.insert(version.to_string(), json!(why.chars().take(300).collect::<String>()));
        }
        write_json(&self.ext_state().join("failed.json"), &Value::Object(all));
    }

    /// The folder it runs from: a development copy, else the newest installed version within its
    /// range that hasn't failed to start here.
    pub fn root_for(&self, id: &str) -> Option<PathBuf> {
        root_in(&self.opts.extensions_dir, &self.ext_state(), id)
    }

    /// Each of `ids` with the folder it runs from and its manifest, each looked at on a blocking thread of
    /// its own (Pointman thread 868 [5911]: one development copy linked into ~/Documents, waiting on
    /// macOS's question, held up every extension's start). One that hasn't answered in [`LOOK_WAIT`] is
    /// left out this time, and isn't looked at again until that look returns; the others go on.
    async fn looked_up(&self, ids: &[String]) -> Vec<(String, PathBuf, anyhow::Result<Manifest>)> {
        let deadline = tokio::time::Instant::now() + LOOK_WAIT;
        let mut looks = vec![];
        for id in ids {
            if !self.looking.lock().unwrap().insert(id.clone()) {
                continue; // its last look hasn't come back
            }
            let (dir, state, looking, of) =
                (self.opts.extensions_dir.clone(), self.ext_state(), self.looking.clone(), id.clone());
            let task = tokio::task::spawn_blocking(move || {
                let found = root_in(&dir, &state, &of).map(|root| {
                    let manifest = Manifest::load(&root);
                    (root, manifest)
                });
                looking.lock().unwrap().remove(&of);
                found
            });
            looks.push((id.clone(), task));
        }
        let mut out = vec![];
        for (id, task) in looks {
            match tokio::time::timeout_at(deadline, task).await {
                Ok(Ok(Some((root, manifest)))) => out.push((id, root, manifest)),
                Ok(_) => {}
                Err(_) => warn!(
                    "extension {id}: its folder didn't answer in {LOOK_WAIT:?} (macOS asking whether the node may \
                     open it?); the others go on"
                ),
            }
        }
        out
    }

    fn make(self: &Arc<Self>, id: &str, root: &Path) -> Option<Arc<Host>> {
        self.make_from(id, root, Manifest::load(root))
    }

    /// As [`Extensions::make`], with its manifest already read ([`Extensions::looked_up`] reads it off the
    /// runtime, so a folder that makes the node wait never holds up the others here either).
    fn make_from(self: &Arc<Self>, id: &str, root: &Path, manifest: anyhow::Result<Manifest>) -> Option<Arc<Host>> {
        let mut manifest = match manifest {
            Ok(m) => m,
            Err(e) => {
                warn!("extension {id} can't start: {e:#}");
                return None;
            }
        };
        if manifest.id() != id || !manifest.runs_here() {
            return None; // a behaviour, or a service
        }
        manifest.installed_release = root == self.opts.extensions_dir.join(id).join(&manifest.extension.version);
        for why in manifest.today().1 {
            warn!("extension {id}: {why}; left out of Today");
        }
        let mut roots: Vec<PathBuf> = manifest.permissions.folders.iter().map(|f| expand(f)).collect();
        if let Some(dailies) = self.agent_toml().get("root").and_then(|r| r.as_str()) {
            roots.push(expand(dailies));
        }
        let settings = self.settings(&manifest);
        let launch = Launch {
            node: self.opts.node.clone(),
            machine: self.opts.machine.clone(),
            settings: Value::Object(settings.clone().unwrap_or_default()),
            config_dir: self.opts.config_dir.join(id),
            roots,
            env: vec![],
            python: self.opts.python.clone(),
            sdk: self.opts.sdk.clone(),
            uv: self.opts.uv.clone(),
        };
        let methods: Arc<dyn NodeMethods> = self.clone();
        let events = self.events.lock().unwrap().clone();
        let host = Host::new(root.to_path_buf(), manifest, &self.ext_state(), launch, methods, events);
        if let Err(why) = settings {
            host.hold(why);
        }
        Some(host)
    }

    /// Starts what's wanted, and keeps up with it every 10 s; counts credentials when asked to
    /// ([`Extensions::recount`]), as each extension with credentials is running, and every hour.
    pub fn start(self: &Arc<Self>) {
        self.panes.start();
        let (tx, mut rx) = mpsc::unbounded_channel::<(String, String)>();
        *self.events.lock().unwrap() = Some(tx);
        if let Some(mut asked) = self.recount_asked.lock().unwrap().take() {
            let me = self.clone();
            tokio::spawn(async move {
                while asked.recv().await.is_some() {
                    tokio::time::sleep(RECOUNT_SETTLE).await;
                    while asked.try_recv().is_ok() {} // asked again while it settled: this count is theirs too
                    me.refresh_credentials().await;
                }
            });
        }
        let me = self.clone();
        tokio::spawn(async move {
            let mut counted = Instant::now() - CREDENTIALS_EVERY;
            loop {
                me.move_settings_off_runtime().await; // first, and then a table that couldn't move goes once it can
                let done = me.follow().await;
                if !done.is_empty() {
                    info!("extensions: {}", done.join(", "));
                    me.changed.notify_one();
                }
                if counted.elapsed() >= CREDENTIALS_EVERY {
                    counted = Instant::now();
                    me.refresh_credentials().await;
                }
                tokio::time::sleep(FOLLOW_EVERY).await;
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(settings::LOOK_EVERY).await;
                let again = me.settings_changed().await;
                if !again.is_empty() {
                    info!("extensions: settings changed: {}", again.join(", "));
                    me.changed.notify_one();
                }
            }
        });
        // core's notes and syncs (VEL-9): the running extensions told when they change, and each time the stream comes
        // up for what changed while it was down, so none polls them
        let (tx, mut changes) = mpsc::unbounded_channel::<Changed>();
        self.stream.take_changes(tx);
        let mut up = self.stream.watch_up();
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    c = changes.recv() => match c {
                        Some(c) => me.tell_changed(&[c]),
                        None => return,
                    },
                    r = up.changed() => {
                        if r.is_err() {
                            return;
                        }
                        if *up.borrow_and_update() {
                            me.tell_changed(&[Changed::Notes, Changed::Syncs]);
                        }
                    }
                }
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            // a state change (running, failed) changes what the node takes: say so, against what was last offered
            loop {
                tokio::select! {
                    _ = rx.recv() => {}
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                }
                // and so does a status a command waits on (Resolve opening or closing)
                me.offer_if_changed();
            }
        });
    }

    /// Keeps up with what's installed and turned on (extensions.py's `follow`). What it did.
    pub async fn follow(self: &Arc<Self>) -> Vec<String> {
        let Ok(_moving) = self.moving.try_lock() else { return vec![] };
        let want = self.wanted();
        let mut done: Vec<String> = {
            // a behaviour or profile turned off here is said, as one that's installed is (note_behaviour)
            let mut behaviours = self.behaviours.lock().unwrap();
            let off: Vec<String> = behaviours.keys().filter(|id| !want.contains(id)).cloned().collect();
            behaviours.retain(|id, _| want.contains(id));
            off.into_iter().map(|id| format!("{id} turned off")).collect()
        };
        let current: Vec<(String, Arc<Host>)> =
            self.hosts.lock().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (id, host) in &current {
            // the workspace's OAuth servers are core's list's, not agent.toml's (mcp.rs)
            if !want.contains(id) && !self.is_record(id) {
                host.stop();
                self.hosts.lock().unwrap().remove(id);
                self.tried.lock().unwrap().remove(id); // stopped, not broken: wanted again, it starts again
                done.push(format!("stopped {id}"));
            }
        }
        for (id, root, manifest) in self.looked_up(&want).await {
            let id = &id;
            done.extend(self.note_behaviour(id, &manifest));
            // running from there already (a newer one that didn't start leaves it so), or tried from there
            let running = self.hosts.lock().unwrap().get(id).is_some_and(|h| h.root == root);
            if running || self.tried.lock().unwrap().get(id) == Some(&root) {
                continue;
            }
            self.tried.lock().unwrap().insert(id.clone(), root.clone());
            let Some(new) = self.make_from(id, &root, manifest) else { continue };
            let old = self.hosts.lock().unwrap().get(id).cloned();
            if let Some(why) = new.held() {
                match old.filter(|o| o.held().is_none()) {
                    // a new version that won't take these settings: the old one goes on, as with one that
                    // didn't start (an edit to them tries the new one again)
                    Some(old) => {
                        let v = new.manifest.version().to_string();
                        done.push(format!(
                            "{id} {v} can't start with its settings ({why}); {} goes on",
                            old.manifest.version()
                        ));
                        self.newer_held.lock().unwrap().insert(id.clone(), (v, why));
                    }
                    // its settings are wrong: it stays stopped until they're fixed
                    None => {
                        warn!("extension {id} can't start: {why}");
                        if let Some(old) = self.hosts.lock().unwrap().insert(id.clone(), new.clone()) {
                            old.stop();
                        }
                        done.push(format!("{id} kept stopped ({why})"));
                    }
                }
                continue;
            }
            new.start();
            self.count_once_running(&new);
            match old {
                None => {
                    self.hosts.lock().unwrap().insert(id.clone(), new.clone());
                    self.newer_held.lock().unwrap().remove(id);
                    done.push(format!("started {id} {}", new.manifest.version()));
                }
                Some(old) => {
                    if new.started(START_WAIT).await {
                        self.hosts.lock().unwrap().insert(id.clone(), new.clone());
                        self.newer_held.lock().unwrap().remove(id);
                        old.stop();
                        done.push(format!("moved {id} to {}", new.manifest.version()));
                    } else {
                        let why = new.error().unwrap_or_else(|| "it didn't start".into());
                        new.stop();
                        self.mark_failed(id, new.manifest.version(), &why);
                        done.push(format!(
                            "{id} {} didn't start ({why}); {} goes on",
                            new.manifest.version(),
                            old.manifest.version()
                        ));
                    }
                }
            }
        }
        // `moved` gaining "extensions" (or losing it) changes whether the apps' adds and removes are taken
        if !done.is_empty() || self.manages() != self.managing.load(Ordering::Relaxed) {
            self.offer();
        }
        self.mcp_listen();
        done
    }

    /// node health's fix for one of its parts (`node.fix` from the Python node's report): `restart`
    /// stops its process and starts its newest version again; updates are `pointman upgrade <id>`; a
    /// person's sign-in to an MCP server is a link for them ([`Extensions::fix_sign_in`]).
    pub async fn fix(self: &Arc<Self>, part: &str, action: &str) -> Result<Value, String> {
        let rest = part.trim_start_matches("extension/");
        let (id, own) = rest.split_once('/').unwrap_or((rest, ""));
        let id = id.to_string();
        let mcp = self.hosts.lock().unwrap().get(&id).is_some_and(|h| h.manifest.mcp.is_some());
        match action {
            "auth" if mcp && !own.is_empty() => self.fix_sign_in(&id, own, None, None).await,
            "auth" if mcp => Err(format!("sign-ins are per person: pick one under {id}")),
            "restart" => {
                self.restart(&id).await;
                Ok(json!({"ok": true, "message": format!("{id} is starting again on {}", self.opts.machine)}))
            }
            "update" => Err(format!("update {id} with `pointman upgrade {id}` on {}", self.opts.machine)),
            "auth" => Err(format!("add {id}'s account from the apps: /{id} add in any channel")),
            other => Err(format!("nothing to {other} for {part}")),
        }
    }

    /// Starts it again, its settings read again (they changed, or node health's fix). It waits its turn
    /// behind a look at the extensions that's going, rather than being dropped, and the old process has
    /// stopped before the new one starts. A newest version that won't take the settings leaves the older
    /// one that's running going, with them, as [`Extensions::follow`] does. What it did.
    async fn restart(self: &Arc<Self>, id: &str) -> Vec<String> {
        if self.is_record(id) {
            return self.restart_record(id).await;
        }
        let _moving = self.moving.lock().await;
        let old = self.hosts.lock().unwrap().get(id).cloned();
        if !self.wanted().iter().any(|w| w == id) {
            let Some(old) = self.hosts.lock().unwrap().remove(id) else { return vec![] };
            self.tried.lock().unwrap().remove(id);
            stop_and_wait(&old).await;
            return vec![format!("stopped {id}")];
        }
        let Some((_, root, manifest)) = self.looked_up(&[id.to_string()]).await.into_iter().next() else {
            return vec![]; // its folder didn't answer: the next look tries again
        };
        self.tried.lock().unwrap().insert(id.to_string(), root.clone());
        let Some(mut new) = self.make_from(id, &root, manifest) else { return vec![] };
        let mut newer = None;
        if let (Some(why), Some(o)) = (new.held(), old.as_ref()) {
            if o.root != root {
                if let Some(alt) = self.make_from(id, &o.root, Ok(o.manifest.clone())).filter(|a| a.held().is_none()) {
                    newer = Some((new.manifest.version().to_string(), why));
                    new = alt;
                }
            }
        }
        if let Some(old) = &old {
            stop_and_wait(old).await;
        }
        self.hosts.lock().unwrap().insert(id.to_string(), new.clone());
        let did = match new.held() {
            Some(why) => {
                warn!("extension {id} can't start: {why}");
                format!("{id} kept stopped ({why})")
            }
            None => {
                new.start();
                self.count_once_running(&new);
                format!("started {id} {} again", new.manifest.version())
            }
        };
        match newer {
            Some(n) => self.newer_held.lock().unwrap().insert(id.to_string(), n),
            None => self.newer_held.lock().unwrap().remove(id),
        };
        self.offer();
        vec![did]
    }

    /// Each one whose config.toml changed since it started (or whose table came to agent.toml or went) is
    /// started again with it; one with a job going waits for that to finish. Looked at every 2 s, off the
    /// runtime: each file's stamp first, and agent.toml parsed only when its own changed. What was done.
    pub async fn settings_changed(self: &Arc<Self>) -> Vec<String> {
        if self.settings_look.swap(true, Ordering::SeqCst) {
            return vec![]; // the last look hasn't come back (a disk that makes it wait)
        }
        let seen: Vec<(String, Seen)> = {
            let (hosts, seen) = (self.hosts.lock().unwrap(), self.seen.lock().unwrap());
            hosts.keys().filter_map(|id| seen.get(id).map(|s| (id.clone(), s.clone()))).collect()
        };
        let (root, agent, busy) =
            (self.opts.config_dir.clone(), self.opts.agent_config.clone(), self.settings_look.clone());
        let cache = self.agent_tables.lock().unwrap().clone();
        let task = tokio::task::spawn_blocking(move || {
            let got = look_at_settings(&root, &agent, cache, seen);
            busy.store(false, Ordering::SeqCst);
            got
        });
        let Ok(Ok((again, touched, tables))) = tokio::time::timeout(LOOK_WAIT, task).await else { return vec![] };
        *self.agent_tables.lock().unwrap() = Some(tables);
        {
            let mut seen = self.seen.lock().unwrap();
            for (id, stamp, text) in touched {
                if let Some(s) = seen.get_mut(&id).filter(|s| s.file == text) {
                    s.stamp = stamp;
                }
            }
        }
        let mut done = vec![];
        for id in again {
            if self.jobs_going(Some(&id)) == 0 {
                done.extend(self.restart(&id).await);
            }
        }
        done
    }

    /// Stops every extension (the node is stopping).
    pub fn stop(&self) {
        for host in self.hosts.lock().unwrap().values() {
            host.stop();
        }
        if let Some((_, engine)) = self.calls.get() {
            engine.stop();
        }
        self.mcp_close();
    }

    // ------------------------------------------------------------ what the node takes and reports

    fn running(&self) -> Vec<Arc<Host>> {
        self.hosts.lock().unwrap().values().filter(|h| h.state() == "running").cloned().collect()
    }

    fn offered(&self) -> Vec<Extension> {
        let mut out: Vec<Extension> =
            self.hosts.lock().unwrap().values().map(|h| Self::reported(h, h.state())).collect();
        out.extend(self.behaviours.lock().unwrap().values().cloned());
        out
    }

    /// A behaviour or an agent profile (AP1, MB-399) among the extensions turned on here, kept for the offer as
    /// `installed` with its version, so core lists it on this node (and doesn't send its install again) as it does
    /// one that runs (patchbay, thread 9921 [12884]); runs get a behaviour, and a profile's agents its persona, from
    /// their next wake. Anything else isn't one. What changed, if anything: a new one or another version is said as a
    /// process starting is, so the offer and node health follow at once (AP4, MB-402: a spawn whose profile needs it
    /// waits until node health has it).
    fn note_behaviour(&self, id: &str, manifest: &anyhow::Result<Manifest>) -> Option<String> {
        let mut behaviours = self.behaviours.lock().unwrap();
        match manifest {
            Ok(m) if m.id() == id && (m.guidance_only() || m.configuration() || m.agent.is_some()) => {
                let e =
                    Extension { id: id.into(), version: m.version().into(), state: "installed".into(), today: vec![] };
                let new = behaviours.get(id).is_none_or(|was| was.version != e.version);
                behaviours.insert(id.into(), e);
                let what = if m.agent.is_some() {
                    "an agent profile"
                } else if m.configuration() {
                    "a configuration"
                } else {
                    "a behaviour"
                };
                new.then(|| format!("{id} {} installed ({what})", m.version()))
            }
            _ => behaviours.remove(id).map(|_| format!("{id} isn't a behaviour or an agent profile any more")),
        }
    }

    /// One extension as hello and `update` carry it: its state, and its sections for Today that check.
    fn reported(h: &Host, state: &str) -> Extension {
        Extension {
            id: h.id.clone(),
            version: h.manifest.version().into(),
            state: state.into(),
            today: h.manifest.today().0,
        }
    }

    /// The kinds these running extensions take now (a command with `ready_when` while its status says
    /// so), and core's bare and old kinds one of them answers.
    fn kinds_of(running: &[Arc<Host>]) -> Vec<String> {
        let mut out = BTreeSet::new();
        if running.iter().any(|h| h.manifest.credentials.iter().any(|c| c.sign_in)) {
            out.extend(SIGN_IN_KINDS.iter().map(|k| k.to_string()));
        }
        if running.iter().any(|h| !h.manifest.panes.is_empty()) {
            out.insert(panes::OPEN_KIND.to_string());
        }
        if running.iter().any(|h| Self::splittable(h)) {
            out.insert(splits::JOIN.to_string());
        }
        for h in running {
            for c in &h.manifest.commands {
                if c.ready_when.as_deref().is_some_and(|field| !h.says(field)) {
                    continue;
                }
                out.insert(c.kind.clone());
                if let Some((_, verb)) = c.kind.split_once('.') {
                    if BARE_KINDS.contains(&verb) {
                        out.insert(verb.to_string());
                    }
                }
                out.extend(OLD_KINDS.iter().filter(|(_, new)| *new == c.kind).map(|(old, _)| old.to_string()));
            }
        }
        out.into_iter().collect()
    }

    /// The 2 s look's offer: again when the extensions' states or kinds aren't what the last offer said, whoever sent
    /// it (MB-666). Whether it offered.
    fn offer_if_changed(&self) -> bool {
        let now = (self.offered(), Self::kinds_of(&self.running()));
        if now == *self.last_offered.lock().unwrap() {
            return false;
        }
        self.offer();
        true
    }

    /// Tells core what the node takes now: its own kinds and its extensions'. The kinds and the states come
    /// from one look at the extensions, and offers go one at a time, in order: an extension turning
    /// `running` between two looks (the node has four threads) made an update say it was running before
    /// its kinds were taken, and a job for it then was refused. Returns the offer, and whether core has it.
    pub fn offer(&self) -> (Offer, bool) {
        let _one = self.offering.lock().unwrap();
        let states: Vec<(Arc<Host>, String)> =
            self.hosts.lock().unwrap().values().map(|h| (h.clone(), h.state().to_string())).collect();
        let running: Vec<Arc<Host>> = states.iter().filter(|(_, s)| s == "running").map(|(h, _)| h.clone()).collect();
        let mut extensions: Vec<Extension> = states.iter().map(|(h, s)| Self::reported(h, s)).collect();
        extensions.extend(self.behaviours.lock().unwrap().values().cloned());
        let mut kinds = self.base_kinds.lock().unwrap().clone();
        let manages = self.manages();
        if manages {
            kinds.extend(install::KINDS.iter().map(|k| k.to_string()));
        }
        kinds.push(install::HARNESS_COMMAND.into());
        self.managing.store(manages, Ordering::Relaxed);
        let theirs = Self::kinds_of(&running);
        *self.last_offered.lock().unwrap() = (extensions.clone(), theirs.clone());
        kinds.extend(theirs);
        if self.calls.get().is_some() {
            // the calls it hosts (VOICE-16): their jobs, and their panes' opens
            kinds.extend(crate::calls::KINDS.iter().map(|k| k.to_string()));
            kinds.push(panes::OPEN_KIND.into());
        }
        kinds.extend(self.mcp_kinds(&running));
        if self.docs().is_some() {
            kinds.push(docs_publish::KIND.into());
        }
        self.stream.change_offer(OfferChange { kinds: Some(kinds), extensions: Some(extensions), harnesses: None })
    }

    /// `pointman-node update`: the node's own kinds are these from now on. Its extensions' stay, and this
    /// and later offers start from these, not `--kinds` (ttydirect, thread 6653 [7869]).
    pub fn set_base_kinds(&self, kinds: Vec<String>) -> (Offer, bool) {
        *self.base_kinds.lock().unwrap() = kinds;
        self.offer()
    }

    fn host_for(&self, kind: &str) -> Option<(Arc<Host>, String)> {
        let hosts = self.hosts.lock().unwrap();
        if let Some(h) = hosts.values().find(|h| h.manifest.command(kind).is_some()) {
            return Some((h.clone(), kind.to_string()));
        }
        if BARE_KINDS.contains(&kind) {
            return hosts.values().find_map(|h| {
                let full = format!("{}.{kind}", h.id);
                h.manifest.command(&full).map(|_| (h.clone(), full))
            });
        }
        let (_, new) = OLD_KINDS.iter().find(|(old, _)| *old == kind)?;
        hosts.values().find(|h| h.manifest.command(new).is_some()).map(|h| (h.clone(), new.to_string()))
    }

    /// The `[[tools]]` of the extensions running here, as every session's tool list gains them (agent_tools.rs): each
    /// valid one whose name is free. A name that is in `taken` (core's tools, the node's own) or in two extensions is
    /// left out of both, said once in the log and in node health.
    pub fn agent_tools(&self, taken: &[String]) -> Vec<AgentTool> {
        let hosts: Vec<Arc<Host>> =
            self.hosts.lock().unwrap().values().filter(|h| h.state() == "running").cloned().collect();
        let all: Vec<(&Arc<Host>, ToolDecl)> =
            hosts.iter().flat_map(|h| h.manifest.agent_tools().0.into_iter().map(move |t| (h, t))).collect();
        let (mut out, mut clashes) = (vec![], BTreeMap::new());
        for (h, t) in &all {
            let twice = all.iter().filter(|(_, o)| o.name == t.name).count() > 1;
            if twice || taken.contains(&t.name) {
                let why = if twice {
                    format!("tool {}: another extension has a tool of that name", t.name)
                } else {
                    format!("tool {}: a tool of the board's or the node's has that name", t.name)
                };
                clashes.insert(t.name.clone(), (h.id.clone(), why));
                continue;
            }
            let mut schema = h.manifest.command(&t.command).and_then(manifest::Command::params_schema).unwrap_or_default();
            if !schema.is_object() {
                schema = serde_json::json!({});
            }
            schema["type"] = serde_json::json!("object");
            if t.machine {
                schema["properties"]["machine"] = serde_json::json!({"type": "string",
                    "description": "The machine to run it on, by name (list_nodes): this one when left out."});
            }
            out.push(AgentTool {
                name: t.name.clone(),
                description: t.description.clone(),
                kind: t.command.clone(),
                waits: t.returns == "result",
                schema,
                extension: h.id.clone(),
                machine: t.machine,
            });
        }
        let mut seen = self.tool_clashes.lock().unwrap();
        for (name, (id, why)) in &clashes {
            if seen.get(name).is_none_or(|(i, _)| i != id) {
                warn!("{id}: {why}: left out of the agents' tools");
            }
        }
        *seen = clashes;
        out
    }

    /// Whether a job of this kind is one of its extensions', or adds or removes one (install.rs).
    pub fn takes(&self, kind: &str) -> bool {
        SIGN_IN_KINDS.contains(&kind)
            || install::KINDS.contains(&kind)
            || kind == install::HARNESS_COMMAND
            || kind == panes::OPEN_KIND
            || (crate::calls::is_call_kind(kind) && self.calls.get().is_some())
            || mcp::KINDS.contains(&kind)
            || kind == docs_publish::KIND
            || (kind == splits::JOIN && self.hosts.lock().unwrap().values().any(|h| Self::splittable(h)))
            || self.host_for(kind).is_some()
    }

    /// Whether it takes a kind core may split across machines (whose parts this node may join).
    fn splittable(h: &Host) -> bool {
        h.manifest.commands.iter().any(|c| splits::SPLITTABLE.contains(&c.kind.as_str()))
    }

    /// What the node reports of each in its heartbeat (`extensions`): {id, version, state, error,
    /// events, credentials}, as the Python node's.
    pub fn status(&self) -> Value {
        let have = self.have.lock().unwrap().clone();
        let hosts: Vec<Arc<Host>> = self.hosts.lock().unwrap().values().cloned().collect();
        Value::Array(
            hosts
                .iter()
                .map(|h| {
                    let mut s = h.status();
                    let forms: Vec<Value> = h
                        .manifest
                        .credential_forms()
                        .into_iter()
                        .map(|mut f| {
                            let id = f["id"].as_str().unwrap_or("").to_string();
                            f["have"] =
                                have.get(&h.id).map(|m| json!(m.get(&id).copied().unwrap_or(0))).unwrap_or(Value::Null);
                            f
                        })
                        .collect();
                    if !forms.is_empty() {
                        s["credentials"] = Value::Array(forms);
                    }
                    s
                })
                .collect(),
        )
    }

    /// Its parts for node health (health.py's extension_parts): each wanted extension, what each
    /// reports under itself (`health.check`), and the credentials it still needs (MB-154). The vault
    /// opens an extension's items only once the node's health report lists `extension/<id>`.
    pub async fn health_parts(&self) -> Vec<Value> {
        fn part(
            id: &str,
            kind: &str,
            name: &str,
            version: Option<&str>,
            state: &str,
            needs: &[&str],
            why: Option<String>,
        ) -> Value {
            let needs: Vec<&str> = ["update", "auth", "restart"].into_iter().filter(|a| needs.contains(a)).collect();
            json!({"id": id, "kind": kind, "name": name, "parent": null, "version": version, "latest": null,
                   "state": state, "needs": needs, "why": why, "for": null})
        }
        let hosts: BTreeMap<String, Arc<Host>> = self.hosts.lock().unwrap().clone();
        let mut ids: BTreeSet<String> = hosts.keys().cloned().collect();
        let wanted = self.wanted();
        let looked = self.looked_up(&wanted).await;
        for id in wanted {
            let installed = looked.iter().find(|(i, _, _)| *i == id).and_then(|(_, _, m)| m.as_ref().ok());
            // a behaviour isn't this host's: its own parts say how it is
            if installed.is_none_or(|m| m.runs_here()) {
                ids.insert(id);
            }
        }
        let failed = self.failed();
        let wants = read_json(&self.ext_state().join("requirements.json"));
        let have = self.have.lock().unwrap().clone();
        let mut out = vec![];
        let reported = ids.clone();
        for id in ids {
            let pid = format!("extension/{id}");
            let Some(host) = hosts.get(&id) else {
                // installed and not running: its version still, which core checks dependencies by (AP4, MB-402)
                let have = looked.iter().find(|(i, _, _)| *i == id).and_then(|(_, _, m)| m.as_ref().ok());
                let name = have.map(|m| m.extension.name.clone()).filter(|n| !n.is_empty()).unwrap_or(id.clone());
                let why = match have {
                    Some(_) => format!("installed on {}, but not running yet, or it can't start", self.opts.machine),
                    None => format!("not installed on {}, or it can't start", self.opts.machine),
                };
                out.push(part(
                    &pid,
                    "extension",
                    &name,
                    have.map(Manifest::version),
                    "failing",
                    &["update"],
                    Some(format!("{why} (the node's log says why)")),
                ));
                continue;
            };
            let version = host.manifest.version();
            let name =
                if host.manifest.extension.name.is_empty() { id.clone() } else { host.manifest.extension.name.clone() };
            if let Some(why) = host.held() {
                // its settings are wrong: fixing the file starts it, a restart wouldn't
                out.push(part(&pid, "extension", &name, Some(version), "failing", &[], Some(why)));
                continue;
            }
            let newer = self.newer_held.lock().unwrap().get(&id).cloned();
            let state = match host.state() {
                "running" | "starting" => "ok",
                "failed" => "failing",
                "off" => "stopped",
                _ => "unknown",
            };
            let mut held: Vec<String> = failed
                .get(&id)
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter(|(v, _)| version::cmp(v, version) == std::cmp::Ordering::Greater)
                        .map(|(v, why)| {
                            format!("{v} didn't start ({}), so {version} goes on", why.as_str().unwrap_or(""))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Some((v, why)) = newer.filter(|(v, _)| version::cmp(v, version) == std::cmp::Ordering::Greater) {
                held.push(format!("{v} can't start with its settings ({why}), so {version} goes on"));
            }
            let why = if state != "ok" {
                host.error()
            } else if held.is_empty() {
                None
            } else {
                Some(held.join("; "))
            };
            let mut p = part(
                &pid,
                "extension",
                &name,
                Some(version),
                state,
                if matches!(state, "failing" | "stopped") { &["restart"] } else { &[] },
                why,
            );
            if let Some(w) = wants.get(&id).and_then(Value::as_str) {
                p["want"] = json!(w);
            }
            out.push(p);
            let mut taken = BTreeSet::new();
            if state == "ok" {
                let ask = self.health_params(host);
                if let Ok(own) = host.call(&ask, Duration::from_secs(120), Duration::from_secs(1)).await {
                    for o in own.parts.into_iter().take(50) {
                        let oid = o.id.as_str();
                        if !((1..=64).contains(&oid.len())
                            && oid.chars().all(|c| c.is_alphanumeric() || "_.@+-".contains(c)))
                        {
                            continue;
                        }
                        use wire::health::{part::State, Action};
                        let st = match o.state.as_known() {
                            Some(State::STATE_OK) => "ok",
                            Some(State::STATE_FAILING) => "failing",
                            Some(State::STATE_STOPPED) => "stopped",
                            _ => "unknown",
                        };
                        let needs: Vec<&str> = o
                            .needs
                            .iter()
                            .filter_map(|a| match a.as_known()? {
                                Action::ACTION_UPDATE => Some("update"),
                                Action::ACTION_AUTH => Some("auth"),
                                Action::ACTION_RESTART => Some("restart"),
                                _ => None,
                            })
                            .collect();
                        let short = |v: &Option<String>, n: usize| {
                            v.as_deref().filter(|s| !s.is_empty()).map(|s| s.chars().take(n).collect::<String>())
                        };
                        let kind: String =
                            Some(o.kind.as_str()).filter(|k| !k.is_empty()).unwrap_or("item").chars().take(24).collect();
                        let pname = short(&o.name, 80).unwrap_or_else(|| format!("{name} {oid}"));
                        let mut q = part(&format!("{pid}/{oid}"), &kind, &pname, None, st, &needs, short(&o.why, 200));
                        q["parent"] = json!(pid);
                        q["version"] = json!(short(&o.version, 40));
                        q["latest"] = json!(short(&o.latest, 40));
                        q["for"] = json!(wire::handle_of(&o.person)
                            .map(|h| h.chars().take(64).collect::<String>())
                            .filter(|s| !s.is_empty()));
                        taken.insert(format!("{pid}/{oid}"));
                        out.push(q);
                    }
                }
            }
            for (name, (_, why)) in self.tool_clashes.lock().unwrap().iter().filter(|(_, (o, _))| *o == id) {
                let mut q = part(
                    &format!("{pid}/tool-{name}"),
                    "tool",
                    &format!("{name} tool"),
                    None,
                    "failing",
                    &[],
                    Some(format!("{why}; agents don't have it")),
                );
                q["parent"] = json!(pid);
                out.push(q);
            }
            let counts = have.get(&id);
            for c in &host.manifest.credentials {
                let cid = format!("{pid}/{}", c.id);
                let Some(n) = counts.and_then(|m| m.get(&c.id)) else { continue };
                if *n >= c.needed || taken.contains(&cid) {
                    continue;
                }
                let mut q = part(
                    &cid,
                    "credential",
                    &format!("{name}: {}", c.title),
                    None,
                    "stopped",
                    &["auth"],
                    Some(format!("No {} yet: /{id} add in any channel", c.title)),
                );
                q["parent"] = json!(pid);
                out.push(q);
            }
        }
        // agent.toml's tables that couldn't move, for extensions that aren't here to say so themselves
        // (an id that isn't one, one not installed)
        for (name, why) in self.stuck.lock().unwrap().iter().filter(|(n, _)| !reported.contains(*n)) {
            let pid = format!("extension_settings/{name}");
            out.push(part(
                &pid,
                "settings",
                &format!("agent.toml's [extension_settings.{name}]"),
                None,
                "failing",
                &[],
                Some(why.clone()),
            ));
        }
        out
    }

    // ------------------------------------------------------------ jobs

    /// The docs' publisher, when this node publishes them: agent.toml's `docs_repo` names a checkout
    /// (off unless set, since it runs the repo's build.py here), and uv and the Spacesheep CLI are here.
    fn docs(&self) -> Option<docs_publish::Publisher> {
        let repo = self.agent_toml().get("docs_repo").and_then(|r| r.as_str()).map(str::to_string)?;
        if repo.trim().is_empty() {
            return None;
        }
        let publisher = docs_publish::Publisher::new(expand(repo.trim()));
        publisher.available().then_some(publisher)
    }

    /// Core's `docs.publish`.
    async fn publish_docs(&self, cmd: &Command) -> Outcome {
        let p = match jobparams::params::<DocsPublishParams>(&cmd.params) {
            Ok(p) => p,
            Err(e) => return Outcome { status: "failed", message: format!("publishing the docs: {e}"), result: None },
        };
        let Some(publisher) = self.docs() else {
            let why = "docs_repo in agent.toml, uv, and spacesheep or npx";
            return Outcome {
                status: "failed",
                message: format!("publishing the docs: {} doesn't publish them ({why})", self.opts.machine),
                result: None,
            };
        };
        match publisher.publish(&p).await {
            Ok((message, result)) => Outcome { status: "done", message, result: Some(jobparams::value(&result)) },
            Err(e) => Outcome { status: "failed", message: format!("publishing the docs: {e}"), result: None },
        }
    }

    /// One job of an extension's kind: run in it, its progress PATCHed as it goes, its answer the
    /// job's result.
    pub async fn perform(self: &Arc<Self>, cmd: &Command) -> Outcome {
        if install::KINDS.contains(&cmd.kind.as_str()) {
            return self.manage(cmd).await;
        }
        if cmd.kind == install::HARNESS_COMMAND {
            return self.harness_command(cmd).await;
        }
        if mcp::KINDS.contains(&cmd.kind.as_str()) {
            return self.perform_mcp(cmd).await;
        }
        if cmd.kind == docs_publish::KIND {
            return self.publish_docs(cmd).await;
        }
        if cmd.kind == panes::OPEN_KIND {
            return self.panes.perform(|ext| self.hosts.lock().unwrap().get(ext).cloned(), cmd).await;
        }
        if crate::calls::is_call_kind(&cmd.kind) {
            return match self.calls.get() {
                Some((hosted, _)) => hosted.perform(cmd).await,
                None => Outcome { status: "failed", message: "this node hosts no calls".into(), result: None },
            };
        }
        if SIGN_IN_KINDS.contains(&cmd.kind.as_str()) {
            let out = match cmd.kind.as_str() {
                "credential.sign_in" => self.sign_in(&cmd.params).await,
                "credential.wait" => self.sign_in_wait(&cmd.params).await,
                _ => self.sign_in_code(&cmd.params).await,
            };
            return match out {
                Ok((message, result)) => Outcome { status: "done", message, result: Some(result) },
                Err(e) => Outcome { status: "failed", message: e.chars().take(300).collect(), result: None },
            };
        }
        if cmd.kind == splits::JOIN {
            return self.join(cmd).await;
        }
        let mut params = match ext_params(&cmd.kind, &cmd.params) {
            Ok(params) => params,
            Err(message) => return Outcome { status: "failed", message, result: None },
        };
        let Some((host, kind)) = self.host_for(&cmd.kind) else {
            return Outcome {
                status: "failed",
                message: format!("no extension here takes {} jobs", cmd.kind),
                result: None,
            };
        };
        let name = if host.manifest.extension.name.is_empty() {
            host.id.clone()
        } else {
            host.manifest.extension.name.clone()
        };
        *self.jobs.lock().unwrap().entry(host.id.clone()).or_default() += 1;
        let _going = Going { jobs: self.jobs.clone(), id: host.id.clone() };
        let path = format!("/v1/node/requests/{}", cmd.id);
        self.patch(&path, json!({"message": format!("starting in {name}")})).await;
        let failed = |message: String| Outcome { status: "failed", message, result: None };
        // one part of a render split across machines (splits.py)
        let part = params.as_object_mut().and_then(|p| p.remove("part"));
        // its board files, each with the access of whoever asked for the job (board_files.rs, MB-817)
        let schema = host.manifest.command(&kind).and_then(|c| c.params_schema());
        if let Some(p) = board_files::not_links(schema.as_ref(), &params).first() {
            return failed(format!(
                "{} isn't a board link: {} takes board files only (pointman://asset/<id>)",
                p.link,
                p.pointer.trim_start_matches('/')
            ));
        }
        // an unmarked `file` may be a path, but not to a board file fetched for an earlier job
        let fetched = host.state_dir.join("files");
        let cached = |f: &&str| board_files::in_fetched(f, &host.root, &fetched);
        if let Some(f) = params.get("file").and_then(Value::as_str).filter(cached) {
            return failed(format!(
                "{f} names a board file this node fetched for another job: give its board link (pointman://asset/<id>) \
                 instead, so it's fetched with your access"
            ));
        }
        let links = board_files::links(schema.as_ref(), &params);
        if !links.is_empty() {
            let what = match links.len() {
                1 => "fetching the file from the board".to_string(),
                n => format!("fetching {n} files from the board"),
            };
            self.patch(&path, json!({"message": what})).await;
            // Blender's .zip is a .blend and its textures; anything else's is a file like any other
            let unpack = splits::UNPACKS.contains(&kind.as_str());
            match self.fetch(cmd.id, &links, &host.state_dir, unpack).await {
                Ok(paths) => {
                    for (l, local) in links.iter().zip(paths) {
                        if let Some(v) = params.pointer_mut(&l.pointer) {
                            *v = json!(local);
                        }
                    }
                }
                Err(e) => return failed(format!("{e:#}")),
            }
        }
        if part.is_some() {
            match splits::part_folder(&host.state_dir, &params) {
                Ok(folder) => params["output"] = json!(folder),
                Err(e) => return failed(format!("{e:#}")),
            }
        }
        let (progress_tx, mut progress_rx) = mpsc::unbounded_channel::<Value>();
        let progress = move |fraction: Option<f64>, stage: Option<String>, detail: Value| {
            let pct = ((fraction.unwrap_or(0.0) * 1000.0).round() / 10.0).clamp(0.0, 100.0);
            let _ = progress_tx.send(json!({"progress": pct, "message": describe(stage.as_deref(), &detail)}));
        };
        // the board hears progress at most every 2 s, off the job's own task
        let (stream, progress_path) = (self.stream.clone(), path.clone());
        let reporter = tokio::spawn(async move {
            let mut last = Instant::now() - Duration::from_secs(5);
            while let Some(body) = progress_rx.recv().await {
                if last.elapsed() >= Duration::from_secs(2) {
                    last = Instant::now();
                    let body = to_raw_value(&body).expect("encodes");
                    let _ = stream.call("PATCH", &progress_path, &Map::new(), &BTreeMap::new(), Some(&body)).await;
                }
            }
        });
        // the job's task is aborted when it's cancelled: the guard tells the extension to stop
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let guard = CancelOnDrop { host: host.clone(), cid: format!("req-{}", cmd.id), armed: true };
        if kind != cmd.kind {
            // core's share_file job, as the Python node passed it on: which request, and who asked
            if let Some(p) = params.as_object_mut() {
                p.insert("request_id".into(), json!(cmd.id));
                p.insert("by".into(), json!(cmd.created_by));
            }
        }
        let mut out =
            host.run(&kind, params.clone(), &guard.cid, &progress, cancel_rx.clone(), Duration::from_secs(30)).await;
        // its status said it wasn't ready after all (Resolve closed while the job was on its way): it
        // waits until the status says so again, then goes again; anything else that's worth asking
        // again later fails as it is
        if let Some(field) = host.manifest.command(&kind).and_then(|c| c.ready_when.clone()) {
            let until = Instant::now() + READY_WAIT;
            while let Err(e) = &out {
                if !e.retry || e.cancelled || host.says(&field) {
                    break;
                }
                self.patch(&path, json!({"message": format!("waiting for {name}: {}", e.message)})).await;
                while !host.says(&field) && Instant::now() < until {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
                if !host.says(&field) {
                    break;
                }
                out = host
                    .run(&kind, params.clone(), &guard.cid, &progress, cancel_rx.clone(), Duration::from_secs(30))
                    .await;
            }
        }
        let mut guard = guard;
        guard.armed = false;
        drop(cancel_tx);
        reporter.abort();
        match out {
            Ok(done) if part.is_some() => {
                // a part posts nothing of its own: its frames go up as a short video for the join
                let files = self.files.lock().unwrap().clone();
                let Some(files) = files else { return failed("this node can't upload files yet".into()) };
                let got = splits::part_result(
                    files.as_ref(),
                    &done,
                    &params,
                    part.as_ref().unwrap_or(&Value::Null),
                    &self.opts.node,
                )
                .await;
                match got {
                    Ok(result) => {
                        Outcome { status: "done", message: summary(&kind, &done.result), result: Some(result) }
                    }
                    Err(e) => failed(format!("{e:#}")),
                }
            }
            Ok(done) => {
                let mut result = done.result.clone();
                let mains: Vec<&host::Output> = done.outputs.iter().filter(|o| o.is_main()).collect();
                if !mains.is_empty() {
                    match self.publish_outputs(&host, cmd, &done).await {
                        Ok(Some(published)) => result = with_published(result, published),
                        Ok(None) => {}
                        Err(e) => {
                            return Outcome {
                                status: "failed",
                                message: format!("made it, but couldn't publish it: {e:#}"),
                                result: None,
                            }
                        }
                    }
                }
                Outcome {
                    status: "done",
                    message: summary(&kind, &done.result),
                    result: (!result.is_null()).then(|| bare_result(&cmd.kind, result)),
                }
            }
            Err(e) if e.cancelled => Outcome { status: "cancelled", message: "cancelled".into(), result: None },
            // the extension stopped mid-job: back in the queue, and it carries on from its checkpoint
            Err(e) if e.retry && host.manifest.command(&kind).is_some_and(|c| c.resumable) => {
                Outcome { status: "queued", message: format!("resuming: {}", e.message), result: None }
            }
            Err(e) => Outcome { status: "failed", message: e.message, result: None },
        }
    }

    /// The board files a job names (board_files.rs), each fetched into its extension's folder, in `links`' order. Core
    /// is asked for every one through the job (`/v1/node/requests/{job}/assets/{id}`), so it's the access of the member
    /// who asked for it, never the node's, and a file already in the folder is asked for too (MB-817). Any it refuses
    /// fails the job, saying which, before anything is downloaded; so do a `?v=` that names none of the file's versions
    /// and too little room for what isn't here yet.
    async fn fetch(
        &self,
        job: i64,
        links: &[board_files::Link],
        state_dir: &Path,
        unpack: bool,
    ) -> anyhow::Result<Vec<PathBuf>> {
        let files = self.files.lock().unwrap().clone();
        let Some(files) = files else { anyhow::bail!("this node can't fetch board files yet") };
        let mut assets = Vec::with_capacity(links.len());
        for l in links {
            let Some((id, query)) = splits::asset_link(&l.link) else { anyhow::bail!("{} isn't a board file", l.link) };
            let at = format!("/v1/node/requests/{job}/assets/{id}");
            let (status, asset) = self.core("GET", &at, Map::new(), None).await.map_err(anyhow::Error::msg)?;
            if status >= 400 {
                let why = asset["error"]["message"]
                    .as_str()
                    .or_else(|| asset["detail"].as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| asset.to_string());
                anyhow::bail!("couldn't get board file {} ({status}): {why}", l.link);
            }
            assets.push((asset, query));
        }
        // room on the disk for what isn't in the folder yet, each file once
        let mut need = HashMap::new();
        for (l, (asset, query)) in links.iter().zip(&assets) {
            // a pin to no version of it, or one with no original, fails here, before anything is downloaded
            let (sha, size) = splits::to_fetch(asset, query, state_dir)
                .map_err(|e| anyhow::anyhow!("couldn't get board file {}: {e:#}", l.link))?;
            need.insert(sha, size);
        }
        let need: u64 = need.values().sum();
        if need > 0 {
            let dir = state_dir.join("files");
            std::fs::create_dir_all(&dir).map_err(|e| anyhow::anyhow!("making {}: {e}", dir.display()))?;
            let free = crate::health::disk::free(&dir).map_err(anyhow::Error::msg)?;
            if need > free {
                anyhow::bail!(
                    "its board files need {} MB on this node's disk and {} MB is free: make room, or run it on another machine",
                    need.div_ceil(1 << 20),
                    free >> 20
                );
            }
        }
        let mut paths = Vec::with_capacity(assets.len());
        for (asset, query) in &assets {
            paths.push(splits::fetch(files.as_ref(), asset, query, state_dir, unpack).await?);
        }
        Ok(paths)
    }

    /// `render.join`: a split render's parts as one video, published as the render's file.
    async fn join(&self, cmd: &Command) -> Outcome {
        let p = match jobparams::params::<RenderJoinParams>(&cmd.params) {
            Ok(p) => p,
            Err(message) => return Outcome { status: "failed", message, result: None },
        };
        let files = self.files.lock().unwrap().clone();
        let Some(files) = files else {
            return Outcome { status: "failed", message: "this node can't publish files yet".into(), result: None };
        };
        let path = format!("/v1/node/requests/{}", cmd.id);
        let say = |message: String| self.patch(&path, json!({"message": message}));
        match splits::join(files.as_ref(), cmd, &p, &self.opts.node, say).await {
            Ok((caption, published)) => Outcome { status: "done", message: caption, result: Some(published) },
            Err(e) => Outcome { status: "failed", message: format!("{e:#}"), result: None },
        }
    }

    /// A command's main outputs, built and published where the job was asked (outputs.rs): the
    /// first one published is the job's result.
    async fn publish_outputs(
        &self,
        host: &Arc<Host>,
        cmd: &Command,
        done: &host::Finished,
    ) -> anyhow::Result<Option<Value>> {
        let Some(files) = self.files.lock().unwrap().clone() else {
            anyhow::bail!("this node can't publish files yet");
        };
        // what it may write (its folders, its state and the dailies, as make() gives it), and where
        // the dailies are
        let mut roots: Vec<PathBuf> = host.manifest.permissions.folders.iter().map(|f| expand(f)).collect();
        roots.push(host.state_dir.clone());
        let dailies = self.agent_toml().get("root").and_then(|r| r.as_str()).map(expand);
        roots.extend(dailies.clone());
        outputs::publish(files.as_ref(), cmd, done, roots, dailies, &self.opts.node).await
    }

    /// `files.put`, `files.list` and `files.get`: the extension's own files, versioned in the workspace (core's
    /// extfiles.py, EXT-62), so it reads back what it kept from any node it runs on. `id` is the extension the node
    /// runs, never one it names; a bad path or too much text is refused before core is asked.
    fn own_files_query(&self) -> Map<String, Value> {
        let mut q = Map::new();
        q.insert("machine".into(), json!(self.opts.machine));
        q
    }

    async fn own_file_list(&self, id: &str, r: FilesListRequest) -> Result<Reply, String> {
        file_path(&r.prefix, "prefix")?;
        let mut q = self.own_files_query();
        q.insert("prefix".into(), json!(r.prefix));
        let (status, body) = self.core("GET", &format!("/v1/node/extfiles/{id}"), q, None).await?;
        if status != 200 {
            return Err(core_said(status, &body));
        }
        let files = body.get("files").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(Reply::FilesList(FilesListResponse {
            files: files.iter().filter_map(|f| own_file(f, None)).collect(),
            ..Default::default()
        }))
    }

    async fn own_file_put(&self, id: &str, r: FilesPutRequest) -> Result<Reply, String> {
        file_path(&r.path, "path")?;
        if r.text.len() > FILE_TEXT_MAX {
            return Err(format!("text: at most 256 KiB, and this is {} bytes", r.text.len()));
        }
        let at = format!("/v1/node/extfiles/{id}/{}", r.path);
        let (status, body) = self.core("PUT", &at, self.own_files_query(), Some(json!({"text": r.text}))).await?;
        if status != 200 {
            return Err(core_said(status, &body));
        }
        let version = body["version"].as_i64().and_then(|v| i32::try_from(v).ok()).unwrap_or(0);
        Ok(Reply::FilesPut(FilesPutResponse { path: r.path, version, ..Default::default() }))
    }

    async fn own_file_get(&self, id: &str, r: FilesGetRequest) -> Result<Reply, String> {
        file_path(&r.path, "path")?;
        if r.path.is_empty() {
            return Err("files.get needs the file's path".into());
        }
        let mut q = self.own_files_query();
        if let Some(v) = r.version {
            if v < 1 {
                return Err("files.get's version is a number from 1".into());
            }
            q.insert("version".into(), json!(v.to_string()));
        }
        let (status, body) = self.core("GET", &format!("/v1/node/extfiles/{id}/{}", r.path), q, None).await?;
        if status == 404 {
            return Err(r.version.map_or_else(
                || format!("no file {}", r.path),
                |v| format!("no file {} at version {v}", r.path),
            ));
        }
        if status != 200 {
            return Err(core_said(status, &body));
        }
        let file = own_file(&body, Some(&r.path)).ok_or("core gave no version of that file")?;
        Ok(Reply::FilesGet(FilesGetResponse { file: file.into(), ..Default::default() }))
    }

    async fn patch(&self, path: &str, body: Value) {
        let body = to_raw_value(&body).expect("encodes");
        if let Err(e) = self.stream.call("PATCH", path, &Map::new(), &BTreeMap::new(), Some(&body)).await {
            warn!("PATCH {path}: {e:?}");
        }
    }

    /// `board.post`: an extension's post, as its own robot (EXT-83): CreatePost with `as_extension`, which core takes
    /// from the node running that extension only, in the node's workspace (GetMe's first, as the CLI finds it), with
    /// the tasks it's about and the pages it links. Its words first, then its blocks (core checks them:
    /// docs/dev/panes.md, "In posts"). A reply's thread must be in the channel it names. The post's id.
    async fn post_as(&self, ext: &str, r: &BoardPostRequest) -> Result<i64, String> {
        let said = |status: u16, body: &Value| {
            let why = body["error"]["message"].as_str().or(body["detail"].as_str());
            why.map_or_else(|| format!("core answered {status}"), str::to_string)
        };
        let ws = self.workspace().await?;
        let mut blocks = vec![json!({"text": {"markdown": r.text}})];
        blocks.extend(r.blocks.iter().map(|b| serde_json::to_value(b).expect("encodes")));
        let mut post = json!({"blocks": blocks, "asExtension": {"id": ext}});
        match r.in_thread.as_option() {
            Some(first) => {
                // core takes the thread alone, so that it's in the channel named is asked first (MB-974)
                let path = format!("/v1/workspaces/{ws}/posts/{}", first.id);
                let (status, got) = self.core("GET", &path, Map::new(), None).await?;
                if status != 200 {
                    return Err(format!("core didn't give the thread's post: {}", said(status, &got)));
                }
                if got["post"]["channel"]["id"].as_str() != Some(r.channel.id.as_str()) {
                    return Err(format!("board.post: {} isn't in {}", first.id, r.channel.id));
                }
                post["inThread"] = json!({"id": first.id});
            }
            None => post["channel"] = json!({"id": r.channel.id}),
        }
        if !r.tasks.is_empty() {
            post["tasks"] = serde_json::to_value(&r.tasks).expect("encodes");
        }
        if !r.links.is_empty() {
            post["links"] = json!(r.links);
        }
        let (status, posted) = self.core("POST", &format!("/v1/workspaces/{ws}/posts"), Map::new(), Some(post)).await?;
        let id = posted["post"]["id"].as_str().and_then(|v| v.strip_prefix("post_")?.parse().ok());
        id.filter(|_| (200..300).contains(&status))
            .ok_or_else(|| format!("core didn't take the post: {}", said(status, &posted)))
    }

    /// `board.update`: a post of the extension's own robot, its words and blocks replaced (EXT-231): UpdatePost with
    /// `as_extension`, which core takes from the node running that extension only, and refuses for any post its robot
    /// didn't write. Its words first, then its blocks, as `post_as` posts them; links given replace its chips. An edit
    /// wakes nobody: core wakes on a new post's mentions, never on an edit's.
    async fn update_as(&self, ext: &str, post: i64, r: &BoardUpdateRequest) -> Result<i64, String> {
        let said = |status: u16, body: &Value| {
            let why = body["error"]["message"].as_str().or(body["detail"].as_str());
            why.map_or_else(|| format!("core answered {status}"), str::to_string)
        };
        let ws = self.workspace().await?;
        let mut blocks = vec![json!({"text": {"markdown": r.text}})];
        blocks.extend(r.blocks.iter().map(|b| serde_json::to_value(b).expect("encodes")));
        let mut edit = json!({"blocks": blocks, "asExtension": {"id": ext}});
        if !r.links.is_empty() {
            edit["links"] = json!(r.links);
        }
        let path = format!("/v1/workspaces/{ws}/posts/post_{post}");
        let (status, edited) = self.core("PATCH", &path, Map::new(), Some(edit)).await?;
        let id = edited["post"]["id"].as_str().and_then(|v| v.strip_prefix("post_")?.parse().ok());
        id.filter(|_| (200..300).contains(&status))
            .ok_or_else(|| format!("core didn't take the edit: {}", said(status, &edited)))
    }

    /// The workspace the node's posts go in: its token's first (MeService.GetMe), asked once.
    async fn workspace(&self) -> Result<String, String> {
        if let Some(ws) = self.workspace.lock().unwrap().clone() {
            return Ok(ws);
        }
        let (status, me) = self.core("GET", "/v1/me", Map::new(), None).await?;
        let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|_| status == 200).map(str::to_string);
        let ws = ws.ok_or_else(|| format!("core didn't say the node's workspace (answered {status})"))?;
        *self.workspace.lock().unwrap() = Some(ws.clone());
        Ok(ws)
    }

    async fn core(
        &self,
        method: &str,
        path: &str,
        query: Map<String, Value>,
        body: Option<Value>,
    ) -> Result<(u16, Value), String> {
        let raw = body.map(|b| to_raw_value(&b).expect("encodes"));
        let reply = self
            .stream
            .call(method, path, &query, &BTreeMap::new(), raw.as_deref())
            .await
            .map_err(|e| format!("core didn't answer {method} {path}: {e:?}"))?;
        let body = reply.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        Ok((reply.status, body))
    }

    // ------------------------------------------------------------ agents' runs ([sessions]: rota)

    fn session_hosts(&self, harness: &str) -> Vec<Arc<Host>> {
        self.running()
            .into_iter()
            .filter(|h| h.manifest.sessions.as_ref().is_some_and(|s| s.harnesses.iter().any(|c| c == harness)))
            .collect()
    }

    /// What the extensions with `[sessions]` add to a run before it starts: {env, account}. Only the
    /// variables each one's manifest names are kept, and one that fails or is slow changes nothing.
    pub async fn prepare_session(&self, mut info: SessionPrepareRequest) -> crate::runs::Prepared {
        let harness = info.harness.clone();
        let mut out_env: BTreeMap<String, String> = BTreeMap::new();
        let mut account = None;
        let mut key_label: Option<String> = None;
        // all asked at once, each run's start waiting on the slowest rather than on them all in turn (rota
        // and github each may ask core for their vault items first), and taken in order as before
        let hosts = self.session_hosts(&harness);
        // the harness's keys to pick from, by label (EXT-113): the node reads its key, so no hook needs to open one.
        // Listed for every keyed harness, as an agent may have a key of its own among them (AGC-89).
        let labels = match self.harness_key_labels(crate::harnessspec::named(&harness)).await {
            Ok(labels) => labels,
            Err(e) => {
                warn!("couldn't list {harness}'s keys for run {}: {e}", info.run.id.trim_start_matches("run_"));
                // not knowing whether the agent has its own key, the run could go out on another's: it doesn't start
                return crate::runs::Prepared { error: Some(e), ..Default::default() };
            }
        };
        // another agent's own key here is never a hook's to hand out: its wake would start that agent's routine
        let others = self.other_agents(&info.agent.name);
        info.key_labels = hooks_key_labels(&labels, &others);
        let asks = hosts.iter().map(|host| {
            let info = &info;
            async move {
                let started = Instant::now();
                let got = host.call(info, PREPARE_WAIT, Duration::from_secs(1)).await;
                (got, started.elapsed())
            }
        });
        let answers = futures_util::future::join_all(asks).await;
        for (host, (got, took)) in hosts.iter().zip(answers) {
            if took >= SLOW_PREPARE {
                info!("{} took {:.1} s to prepare run {}", host.id, took.as_secs_f64(), info.run.id.trim_start_matches("run_"));
            }
            let got = match got {
                Ok(v) => v,
                Err(e) => {
                    warn!("{} couldn't prepare run {}: {e}", host.id, info.run.id.trim_start_matches("run_"));
                    continue;
                }
            };
            let allowed = host.manifest.sessions.as_ref().map(|s| s.env.clone()).unwrap_or_default();
            for (k, v) in got.env {
                // PATH and HOME are never an extension's to set, whatever its manifest says (core refuses them too)
                if allowed.contains(&k) && k != "PATH" && k != "HOME" {
                    out_env.insert(k, v);
                }
            }
            if let Some(a) = got.account {
                account = Some(a.chars().take(64).collect());
            }
            // which of the harness's sealed keys (EXT-113): a label only, never the key itself. When two hosts both
            // answer one, the last in host order wins.
            if let Some(l) = got.key_label.filter(|l| valid_key_label(l)) {
                key_label = Some(l);
            }
        }
        // their own folders first on the run's PATH ([sessions] path, MB-708), in extension-id order
        let firsts: Vec<(String, PathBuf, Vec<String>)> = hosts
            .iter()
            .filter_map(|h| h.manifest.sessions.as_ref().map(|s| (h.id.clone(), h.state_dir.clone(), s.path.clone())))
            .collect();
        if let Some(path) = path_with(&firsts, &crate::wakes::session_path()) {
            out_env.insert("PATH".into(), path);
        }
        // Even an absent vault key must not leave a hook-supplied credential in its place.
        if let Some(key) = crate::harnessspec::named(&harness).and_then(|s| s.harness_key()) {
            for name in key.env.iter().chain(key.env_file.iter()) {
                out_env.remove(name);
            }
        }
        // Required harness credentials are delivered last, so session hooks cannot override them.
        let key_label = run_key_label(&info.agent.name, &labels, key_label, &others);
        match self.prepare_harness_key(&harness, &info.agent.name, key_label.as_deref()).await {
            Ok(env) => {
                out_env.extend(env);
                crate::runs::Prepared { env: out_env.into_iter().collect(), account, error: None }
            }
            Err(error) => crate::runs::Prepared { error: Some(error), ..Default::default() },
        }
    }

    /// The labels of a harness's own keys this machine holds a seal of (EXT-113): "" for its key itself, and each
    /// `<key>.<label>`'s label. Empty for a harness with no vault key; an error when core can't say.
    async fn harness_key_labels(&self, spec: Option<&dyn crate::harnessspec::HarnessSpec>) -> Result<Vec<String>, String> {
        let Some(key) = spec.and_then(|s| s.harness_key()) else { return Ok(vec![]) };
        let Some((ext, _)) = key.secret.split_once('.') else { return Ok(vec![]) };
        let names = self.vault_names(&format!("{ext}.")).await?;
        Ok(key_labels(&key.secret, &names))
    }

    /// This machine's agents other than `handle` (the waker's: [`Extensions::set_agents`]).
    fn other_agents(&self, handle: &str) -> Vec<String> {
        let Some(agents) = self.agents.lock().unwrap().clone() else { return vec![] };
        agents().into_iter().map(|(h, _)| h).filter(|h| h != handle).collect()
    }

    /// Only an installed harness's own declared key is fetched; built-in/vendor-login harnesses need none.
    async fn prepare_harness_key(
        &self,
        harness: &str,
        handle: &str,
        label: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        let spec = crate::harnessspec::named(harness).ok_or("the run's harness is not installed")?;
        self.deliver_harness_key(spec, handle, label).await
    }

    async fn deliver_harness_key(
        &self,
        spec: &dyn crate::harnessspec::HarnessSpec,
        handle: &str,
        label: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        let harness = spec.harness().name;
        let Some(key) = spec.harness_key() else { return Ok(vec![]) };
        // Resident launch files persist their environment. Key delivery needs a separate design there.
        if spec.resident() {
            return Err("vault keys cannot be delivered to resident harnesses".into());
        }
        let home_root = match self.harness_home_root.lock().unwrap().clone() {
            Some(root) => root,
            None if key.file.is_none() => self.opts.state_dir.clone(), // env-only delivery never writes here
            None => return Err("the harness's home root has not been configured".into()),
        };
        // A session hook may pick which of the harness's sealed keys (`<secret>.<label>`), never set one.
        let name = match label {
            Some(l) => format!("{}.{l}", key.secret),
            None => key.secret.clone(),
        };
        let (dir, state, id, item) =
            (self.opts.extensions_dir.clone(), self.ext_state(), harness.to_string(), name.clone());
        let watch = format!("harness-key:{harness}:{handle}");
        tokio::task::spawn_blocking(move || {
            let watched = dir.clone();
            crate::guarded::look(&watch, &watched, LOOK_WAIT, move || validate_harness_key(&dir, &state, &id, &item))
                .ok_or("the harness's installed manifest could not be read")?
        })
        .await
        .map_err(|_| "the harness's installed manifest could not be checked")??;
        let value = self
            .open_secret_if_present(&name, harness, true)
            .await
            .map_err(|_| "the harness's vault key could not be opened; check this machine's vault access".to_string())?;
        // A hook that names a label asked for that one key: without it the run must not start keyless.
        if label.is_some() && value.is_none() {
            return Err(format!("no vault item {name} sealed for this machine"));
        }
        let fields = value.as_deref().map(|record| key_fields(spec, record.as_bytes())).transpose();
        if let Some(env) = fields.map_err(|why| format!("the harness's vault key {name}: {why}"))?.flatten() {
            return Ok(env);
        }
        // A seal opens to the vault's record, {"kind":"env","vars":{…}}: the harness gets the key inside it.
        let value = value
            .map(|record| crate::mcp_records::value_of(&name, record.as_bytes()))
            .transpose()
            .map_err(|why| format!("the harness's vault key {name}: {why}"))?;
        spec.apply_harness_key(&home_root, handle, value.as_deref())
            // Never return an adapter error that could include the value it was handed.
            .map_err(|_| "the harness's vault key could not be delivered".to_string())
    }

    /// Core's notes or syncs changed (VEL-9): every running extension is told, and reads them again if it reads them
    /// (one that doesn't skips the notification). One that starts later reads them as it starts.
    fn tell_changed(&self, what: &[Changed]) {
        for host in self.running() {
            for c in what {
                let sent = match c {
                    Changed::Notes => host.notify(&NotesChangedRequest::default()),
                    Changed::Syncs => host.notify(&SyncsChangedRequest::default()),
                };
                if let Err(e) = sent {
                    debug!("{} wasn't told core's {c:?} changed: {e}", host.id);
                }
            }
        }
    }

    /// What a run of one of this node's agents is doing (`agent.run`; EXT-198): each running extension whose
    /// permissions have agents = true is told, with the agent's both halves (as `agents.sessions`: not before its id
    /// is known); no other ever is.
    pub fn agent_run(&self, run: &AgentRunRequest) {
        let Some(agent) = crate::members::member(&run.agent.name) else { return };
        let run = AgentRunRequest { agent: agent.into(), ..run.clone() };
        for host in self.running().into_iter().filter(|h| h.manifest.permissions.agents) {
            if let Err(e) = host.notify(&run) {
                debug!("{} wasn't told what run {} is doing: {e}", host.id, run.run.id);
            }
        }
    }

    /// Tells them how a run ended, with its account's limits as Claude Code last reported them.
    pub fn session_ended(&self, info: SessionEndedRequest) {
        for host in self.session_hosts(&info.harness) {
            let info = info.clone();
            tokio::spawn(async move {
                if let Err(e) = host.call(&info, Duration::from_secs(30), Duration::from_secs(1)).await {
                    warn!("{} wasn't told run {} ended: {e}", host.id, info.run.id.trim_start_matches("run_"));
                }
            });
        }
    }

    // ------------------------------------------------------------ credentials and the vault

    /// The vault's names this machine holds under an extension's prefix (`rota.`).
    async fn vault_names(&self, prefix: &str) -> Result<Vec<String>, String> {
        let mut q = Map::new();
        q.insert("prefix".into(), json!(prefix));
        q.insert("machine".into(), json!(self.opts.machine));
        let (status, body) = self.core("GET", "/v1/node/vault", q, None).await?;
        if status >= 300 {
            return Err(format!("core answered {status} for the vault's names under {prefix}"));
        }
        let items = body.get("items").cloned().unwrap_or(body);
        Ok(items
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|i| {
                        i.as_str()
                            .map(str::to_string)
                            .or_else(|| i.get("name").and_then(Value::as_str).map(str::to_string))
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Counts every extension's credentials soon (VEL-15): asks made within [`RECOUNT_SETTLE`] of each other are one
    /// count, and one made while a count is going gets another after it. Never waits.
    pub fn recount(&self) {
        let _ = self.recount_ask.try_send(()); // full: a count is asked for already
    }

    /// Counts every extension's credentials once `host` is running (VEL-15), not at the hour: the count passes over
    /// one still starting, and a start returns before it's running (a Python extension on a loaded Mac takes seconds).
    fn count_once_running(self: &Arc<Self>, host: &Arc<Host>) {
        if host.manifest.credentials.is_empty() {
            return;
        }
        let (me, host) = (self.clone(), host.clone());
        tokio::spawn(async move {
            if host.wait_ready(RUNNING_WAIT).await {
                me.recount();
            }
        });
    }

    /// Counts each extension's credentials (MB-154): how many of the vault's items this machine
    /// holds match each form's `item`.
    pub async fn refresh_credentials(&self) {
        let before = self.have.lock().unwrap().clone();
        self.count_credentials().await;
        if *self.have.lock().unwrap() != before {
            self.changed.notify_one(); // one was added (or taken away): the alert follows at once
        }
    }

    async fn count_credentials(&self) {
        for host in self.running() {
            if host.manifest.credentials.is_empty() {
                continue;
            }
            let Ok(names) = self.vault_names(&format!("{}.", host.id)).await else { continue };
            let counts: HashMap<String, u32> = host
                .manifest
                .credentials
                .iter()
                .map(|c| (c.id.clone(), names.iter().filter(|n| c.counts(n)).count() as u32))
                .collect();
            self.have.lock().unwrap().insert(host.id.clone(), counts);
        }
    }

    /// The running extension, its form (one that signs in), and the vault item for the label.
    fn sign_in_form(
        &self,
        ext: &str,
        form_id: &str,
        label: Option<&str>,
    ) -> Result<(Arc<Host>, manifest::Credential, String), String> {
        let host = self.hosts.lock().unwrap().get(ext).cloned().filter(|h| h.state() == "running");
        let host = host.ok_or_else(|| {
            format!("{} isn't running on {}", if ext.is_empty() { "that extension" } else { ext }, self.opts.machine)
        })?;
        let form =
            host.manifest.credentials.iter().find(|c| c.id == form_id && c.sign_in).cloned().ok_or_else(|| {
                format!(
                    "{} can't sign in {} by itself: paste the value instead",
                    host.manifest.extension.name,
                    if form_id.is_empty() { "that" } else { form_id }
                )
            })?;
        let item = form.name(label.unwrap_or(""))?;
        Ok((host, form, item))
    }

    /// Core's shared OAuth client for a provider (MB-841, `GET /v1/node/oauth/{provider}/client`): None on a 404, when
    /// this core has none (a self-hosted core). Any other answer refuses, never falls back to core's own callback.
    async fn shared_client(&self, provider: &str) -> Result<Option<OauthSharedClientResponse>, Refusal> {
        if !provider_name(provider) {
            return Err(format!("{provider:?} isn't a provider: lowercase letters, digits and _").into());
        }
        let path = format!("/v1/node/oauth/{provider}/client");
        let (status, body) = self.core("GET", &path, Map::new(), None).await?;
        match status {
            200 => {
                let text = |k: &str| body.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_string);
                let redirect_uri = text("redirect_uri").filter(|u| u.starts_with("https://"));
                let (Some(client_id), Some(redirect_uri)) = (text("client_id"), redirect_uri) else {
                    let why = format!("core's shared {provider} client has no client_id or https redirect_uri");
                    return Err(why.into());
                };
                Ok(Some(OauthSharedClientResponse { shared: true, client_id, redirect_uri, ..Default::default() }))
            }
            404 => Ok(None),
            _ => Err(core_refusal(status, &body)),
        }
    }

    /// `oauth.shared_client` (MB-841): the provider's shared client, or `shared` false when core has none.
    async fn oauth_shared_client(&self, manifest: &Manifest, provider: &str) -> Result<Reply, Refusal> {
        shared_provider(manifest, provider)?;
        Ok(Reply::OauthSharedClient(self.shared_client(provider).await?.unwrap_or_default()))
    }

    /// `oauth.token` (MB-841): a code exchanged, or a refresh token refreshed, with the provider's shared client,
    /// through core (`POST /v1/node/oauth/{provider}/token`), which the cloud answers with the provider's own answer.
    /// Core's refusal comes back with its code. Nothing here logs the code, verifier or tokens.
    async fn oauth_token(&self, manifest: &Manifest, r: OauthTokenRequest) -> Result<Reply, Refusal> {
        use wire::oauth_token_request::Grant;
        let provider = r.provider.as_str();
        shared_provider(manifest, provider)?;
        let (body, did) = match &r.grant {
            Some(Grant::Code(c)) => {
                if c.code.is_empty() || c.verifier.is_empty() || !c.redirect_uri.starts_with("https://") {
                    return Err("oauth.token's code needs its code, verifier and https redirect_uri".into());
                }
                let (code, verifier, redirect_uri) = (&c.code, &c.verifier, &c.redirect_uri);
                let body = json!({"grant": "code", "code": code, "verifier": verifier, "redirect_uri": redirect_uri});
                (body, "exchanged a code")
            }
            Some(Grant::RefreshToken(t)) if !t.is_empty() => {
                (json!({"grant": "refresh", "refresh_token": t}), "refreshed a token")
            }
            _ => return Err("oauth.token needs a code or a refresh_token".into()),
        };
        let path = format!("/v1/node/oauth/{provider}/token");
        let (status, got) = self.core("POST", &path, Map::new(), Some(body)).await?;
        if status != 200 {
            return Err(core_refusal(status, &got));
        }
        let text = |k: &str| got.get(k).and_then(Value::as_str).map(str::to_string);
        let access_token = text("access_token").filter(|t| !t.is_empty());
        let access_token = access_token.ok_or_else(|| format!("core's {provider} token answer has no access_token"))?;
        info!("extension {} {did} with the shared {provider} client, through core", manifest.id());
        Ok(Reply::OauthToken(OauthTokenResponse {
            access_token,
            expires_in: got.get("expires_in").and_then(Value::as_i64).unwrap_or(0),
            token_type: text("token_type").unwrap_or_default(),
            scope: text("scope").unwrap_or_default(),
            refresh_token: text("refresh_token"),
            id_token: text("id_token"),
            ..Default::default()
        }))
    }

    /// `credential.sign_in`: the extension starts its sign-in and gives the link (agent/sign_in.py), or one of its
    /// panes to sign in in (EXT-156).
    async fn sign_in(&self, params: &Value) -> Result<(String, Value), String> {
        let p: CredentialSignInParams = jobparams::params(params)?;
        let (host, form, item) = self.sign_in_form(&p.extension.id, &p.form, p.label.as_deref())?;
        // the page the person typed in the form's Sign-in page row (EXT-156): https only, as core checked it
        let start = p.start.clone().filter(|s| !s.is_empty());
        if let Some(s) = start.as_deref() {
            if !start_page(s) {
                return Err("start: the sign-in page's https link".into());
            }
        }
        let mut redirect_uri = self.redirect_or_refuse()?;
        // a form with a shared client comes back to the shared client's redirect_uri (the cloud's callback, which
        // routes it to this core) when core has one; core's own on a 404 (a self-hosted core); refused on anything else
        // (MB-841)
        if let Some(provider) = form.shared_client.as_deref() {
            let shared = self.shared_client(provider).await;
            if let Some(shared) = shared.map_err(|e| format!("the shared {provider} client: {}", e.message))? {
                redirect_uri = shared.redirect_uri;
            }
        }
        let person = Some(p.person.name.as_str()).filter(|h| !h.is_empty()).map(wire::member);
        let ask = CredentialsSignInRequest {
            form: form.id.clone(),
            label: p.label.as_deref().unwrap_or("").to_lowercase(),
            person: person.into(),
            session: wire::SignInRef { id: p.sign_in.id.clone(), ..Default::default() }.into(),
            // always: a link that comes back by redirect sends the browser to core's /oauth/callback (MB-816), or the
            // shared client's (MB-841)
            redirect_uri,
            start,
            ..Default::default()
        };
        let got = host.call(&ask, Duration::from_secs(90), Duration::from_secs(30)).await.map_err(|e| e.message)?;
        let name = &host.manifest.extension.name;
        // one that signs in in a pane of its own (EXT-156): the apps open it beside the form, and Save sends the code
        // "save". Only one of its own panes, and nothing to open or paste besides.
        if let Some(pane) = got.pane.as_option() {
            if got.waits || got.state.as_deref().is_some_and(|s| !s.is_empty()) {
                return Err(format!("{name} said its sign-in is in a pane and also waits or comes back by redirect"));
            }
            if host.manifest.pane(&pane.open).is_none() {
                return Err(format!(
                    "{name} gave the pane {:?} to sign in in, which isn't one of its panes",
                    pane.open
                ));
            }
            let said = "Sign in in the pane, then tap Save.";
            let prompt: String =
                got.prompt.as_deref().filter(|p| !p.is_empty()).unwrap_or(said).chars().take(200).collect();
            let out = CredentialSignInResult {
                prompt,
                secret: crate::types::pointman::v1::SecretRef { name: item.clone(), ..Default::default() }.into(),
                pane: crate::types::pointman::v1::sign_in::Pane {
                    open: pane.open.clone(),
                    target: pane.target.clone(),
                    ..Default::default()
                }
                .into(),
                ..Default::default()
            };
            return Ok((format!("Sign in in {name}'s pane for {item}"), jobparams::value(&out)));
        }
        let url = Some(got.url.as_str()).filter(|u| u.starts_with("https://"));
        let url = url.ok_or_else(|| format!("{name} didn't give a sign-in link"))?;
        // one that comes back by redirect (MB-816): its state goes up in the result, which core takes out and keeps
        // in memory, so the code the redirect brings finds this sign-in. Nothing to paste.
        let state = got.state.as_deref().filter(|s| !s.is_empty());
        if let Some(s) = state {
            if got.waits {
                return Err(format!("{name} said its sign-in both waits and comes back by redirect"));
            }
            if !redirect_state(s) {
                return Err(format!("{name} gave a state that isn't 16 to 128 URL-safe characters"));
            }
        }
        let said = if state.is_some() {
            "Sign in on the page that opens: it finishes by itself."
        } else {
            "Sign in, then paste the code the page shows."
        };
        let prompt: String = got.prompt.as_deref().unwrap_or(said).chars().take(200).collect();
        let mut out = CredentialSignInResult { url: url.into(), prompt, secret: crate::types::pointman::v1::SecretRef { name: item.clone(), ..Default::default() }.into(), state: state.map(str::to_string), ..Default::default() };
        if let Some(s) = state {
            // people get core's go link; the provider's goes up beside the state, for core to keep in memory (MB-820)
            (out.url, out.provider_url) = (self.go_link(s)?, Some(url.to_string()));
        }
        // one that finishes by itself (EXT-69): the code the person enters on the page, and nothing to paste back
        if got.waits {
            let code: String = got.code.as_deref().unwrap_or("").chars().take(64).collect();
            if code.is_empty() {
                return Err(format!("{} said its sign-in waits but gave no code", host.manifest.extension.name));
            }
            (out.code, out.waits) = (Some(code), Some(true));
        }
        Ok((format!("Open the link and sign in for {item}"), jobparams::value(&out)))
    }

    /// `credential.wait` (EXT-69): a sign-in that finishes by itself. The extension answers once its page has said
    /// yes (GitHub's device flow), and the value is stored as `credential.code` stores it.
    async fn sign_in_wait(&self, params: &Value) -> Result<(String, Value), String> {
        let p: CredentialWaitParams = jobparams::params(params)?;
        let (host, form, item) = self.sign_in_form(&p.extension.id, &p.form, p.label.as_deref())?;
        let sign_in = p.sign_in.id.clone();
        let ask = CredentialsWaitRequest {
            form: form.id.clone(),
            session: wire::SignInRef { id: sign_in.clone(), ..Default::default() }.into(),
            ..Default::default()
        };
        let got = host.call(&ask, SIGN_IN_WAIT, Duration::from_secs(30)).await.map_err(|e| e.message)?;
        let value = Some(got.value.as_str()).filter(|v| !v.is_empty());
        let value = value.ok_or_else(|| format!("{} didn't give a value", host.manifest.extension.name))?;
        let (message, version) = self.store_signed_in(&sign_in, &item, value).await?;
        Ok((message, jobparams::value(&CredentialWaitResult { secret: crate::types::pointman::v1::SecretRef { name: item.clone(), ..Default::default() }.into(), version, ..Default::default() })))
    }

    /// `credential.code`: core gives the pasted code once, the extension turns it into the value, and
    /// the node seals that to every machine core names. No message, result or log line has the value.
    async fn sign_in_code(&self, params: &Value) -> Result<(String, Value), String> {
        let p: CredentialCodeParams = jobparams::params(params)?;
        let (host, form, item) = self.sign_in_form(&p.extension.id, &p.form, p.label.as_deref())?;
        let sign_in = p.sign_in.id.clone();
        let mut q = Map::new();
        q.insert("machine".into(), json!(self.opts.machine));
        let (status, got) = self.core("GET", &format!("/v1/node/sign-ins/{sign_in}/code"), q, None).await?;
        let code = got.get("code").and_then(Value::as_str).unwrap_or("");
        if status >= 300 || code.is_empty() {
            return Err("no code to give it: paste the code the page showed in the app".into());
        }
        let ask = CredentialsCodeRequest {
            form: form.id.clone(),
            session: wire::SignInRef { id: sign_in.clone(), ..Default::default() }.into(),
            code: code.to_string(),
            ..Default::default()
        };
        let got = host.call(&ask, Duration::from_secs(180), Duration::from_secs(30)).await.map_err(|e| e.message)?;
        let value = Some(got.value.as_str()).filter(|v| !v.is_empty());
        let value = value.ok_or_else(|| format!("{} didn't give a value", host.manifest.extension.name))?;
        let (message, version) = self.store_signed_in(&sign_in, &item, value).await?;
        // its line for the person about what it kept (EXT-156: a session cut down to its site's to fit the vault)
        let note =
            got.note.as_deref().map(|n| n.trim().chars().take(300).collect::<String>()).filter(|n| !n.is_empty());
        Ok((
            message,
            jobparams::value(&CredentialCodeResult {
                secret: crate::types::pointman::v1::SecretRef { name: item.clone(), ..Default::default() }.into(),
                version,
                note,
                ..Default::default()
            }),
        ))
    }

    /// A signed-in value into the vault: core makes the sign-in's one version, this node seals it to every machine
    /// core names. No message, result or log line has the value. What to say, and the version core made.
    async fn store_signed_in(&self, sign_in: &str, item: &str, value: &str) -> Result<(String, Option<i64>), String> {
        let (status, made) =
            self.core("POST", "/v1/node/secrets", Map::new(), Some(json!({"sign_in": sign_in, "name": item}))).await?;
        if status >= 300 {
            return Err(format!("the board: couldn't make {item} ({status})"));
        }
        let id = made.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let number: i64 = id.rsplit('_').next().and_then(|n| n.parse().ok()).ok_or("the board gave no secret id")?;
        let mut seals = vec![];
        for t in made.get("seal_to").and_then(Value::as_array).cloned().unwrap_or_default() {
            let (Some(m), Some(k)) = (t.get("machine").and_then(Value::as_str), t.get("key").and_then(Value::as_str))
            else {
                continue;
            };
            let sealed = pointman_vault::seal(value.as_bytes(), k, number, false)
                .map_err(|e| format!("sealing it for {m}: {e}"))?;
            seals.push(json!({"machine": m, "sealed": sealed}));
        }
        if seals.is_empty() {
            return Err("no machine to seal it to: approve one on Machines first".into());
        }
        let (status, _) = self
            .core("PUT", &format!("/v1/node/secrets/{id}/seals"), Map::new(), Some(json!({"seals": seals})))
            .await?;
        if status >= 300 {
            return Err(format!("the board: couldn't keep the seals ({status})"));
        }
        // health stops asking for it at once (James, thread 2921 [3894])
        self.refresh_credentials().await;
        let version = made.get("version").cloned().unwrap_or(Value::Null);
        Ok((format!("{item} is in the vault, version {version}"), version.as_i64()))
    }

    async fn open_secret(&self, name: &str, extension: &str, installed_release: bool) -> Result<String, String> {
        self.open_secret_if_present(name, extension, installed_release).await?.ok_or_else(|| {
            format!("{} has no seal of {name}: store it in the vault, for this machine", self.opts.machine)
        })
    }

    async fn open_secret_if_present(
        &self,
        name: &str,
        extension: &str,
        installed_release: bool,
    ) -> Result<Option<String>, String> {
        if !legacy_vault_item(name) && !installed_release {
            return Err(format!(
                "{extension} may not use named vault items from a development copy: install a released version"
            ));
        }
        let key = self.vault.key().map_err(|e| format!("{}'s key for secrets: {e}", self.opts.machine))?;
        // Existing extension-owned credentials keep their namespaced path. Ordinary named
        // items carry the actual caller and need its robot's explicit grant in core.
        let named = !legacy_vault_item(name);
        let caller = if named { "robot" } else { "node" };
        // the seal this node keeps of it, if core's grant still holds as far as it knows (MB-730)
        let owner = self.vault_owner(&key);
        let held = match self.vault_cache.lookup(&owner, name, extension, caller) {
            Lookup::Hit(k) => match pointman_vault::unseal(&k.sealed, &key, k.secret) {
                Ok(bytes) => match self.vault_cache.used(&k) {
                    Ok(()) => return String::from_utf8(bytes).map(Some).map_err(|_| format!("{name} isn't text")),
                    Err(e) => {
                        debug!("vault cache: {name} from core this time ({e})");
                        None
                    }
                },
                Err(_) => {
                    self.vault_cache.forget(name, extension, caller);
                    None
                }
            },
            Lookup::Held(why) => Some(why),
            Lookup::Miss => None,
        };
        let mut q = Map::new();
        q.insert("machine".into(), json!(self.opts.machine));
        if named {
            q.insert("extension".into(), json!(extension));
        }
        let path = format!("/v1/node/vault/{}", name);
        let asked = self.vault_cache.now();
        let (status, got) = match self.core("GET", &path, q, None).await {
            Ok(answer) => answer,
            Err(_) if held.is_some() && !self.stream.is_up() => {
                return Err(format!(
                    "core is unreachable and {name} needs a fresh check: {}",
                    held.unwrap_or_default()
                ))
            }
            Err(e) => return Err(e),
        };
        if status == 404 {
            return Ok(None);
        }
        if status == 403 {
            // no grant now: what's kept of this one goes (a 401, the node's token, empties it all: follow_vault)
            self.vault_cache.forget(name, extension, caller);
        }
        if status >= 300 {
            return Err(format!("core answered {status} for {name}"));
        }
        let secret = got
            .get("secret")
            .and_then(Value::as_i64)
            .ok_or_else(|| format!("core didn't say which version of {name} its seal is for"))?;
        let sealed = got.get("sealed").and_then(Value::as_str).ok_or_else(|| format!("core gave no seal of {name}"))?;
        let bytes = pointman_vault::unseal(sealed, &key, secret).map_err(|e| format!("couldn't open {name}: {e}"))?;
        let value = String::from_utf8(bytes).map_err(|_| format!("{name} isn't text"))?;
        // only what core marks may be kept (shipwright's condition 2)
        if got.get("cacheable").and_then(Value::as_bool) == Some(true) {
            let k = Kept {
                name: name.to_string(),
                extension: extension.to_string(),
                caller: caller.to_string(),
                secret,
                version: got.get("version").and_then(Value::as_i64),
                sealed: sealed.to_string(),
                fetched_at: asked,
            };
            self.vault_cache.keep(&owner, &k);
        }
        Ok(Some(value))
    }

    /// Whom the kept seals are for: this machine's key and the node's token, so a new one of either empties the cache
    /// (shipwright's condition 7). vault_cache.rs keeps only a hash of it.
    fn vault_owner(&self, key: &pointman_vault::MachineKey) -> String {
        let token = self.core.lock().unwrap().as_ref().map(|(_, t)| t.clone()).unwrap_or_default();
        format!("{}\n{token}", key.public_key())
    }

    /// What's kept of the vault, checked with core (POST /v1/node/vault/sync): the stale deleted, the rest used again.
    /// False when core didn't answer, so it's asked again.
    async fn sync_vault(&self) -> bool {
        let (asked, held) = self.vault_cache.held();
        for part in held.chunks(512) {
            let list: Vec<Value> = part
                .iter()
                .map(|k| {
                    let extension = (k.caller == "robot").then_some(&k.extension);
                    json!({"name": k.name, "secret": k.secret, "extension": extension})
                })
                .collect();
            let body = json!({"machine": self.opts.machine, "held": list});
            let got = match self.core("POST", "/v1/node/vault/sync", Map::new(), Some(body)).await {
                Ok((200, got)) => got,
                // the route refuses only the node itself (not a node's token, another machine's): nothing kept is used
                Ok((status @ (401 | 403), _)) => {
                    warn!("vault cache: core answered {status} to a sync; every kept seal is deleted");
                    self.vault_cache.refused();
                    return false;
                }
                Ok((status, _)) => {
                    warn!("vault cache: core answered {status} to a sync; what's kept isn't used until it answers");
                    return false;
                }
                Err(e) => {
                    debug!("vault cache: no sync ({e})");
                    return false;
                }
            };
            let stale: Vec<(String, Option<String>, i64)> = got
                .get("stale")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|s| {
                            Some((
                                s.get("name")?.as_str()?.to_string(),
                                s.get("extension").and_then(Value::as_str).map(str::to_string),
                                s.get("secret")?.as_i64()?,
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            for (name, _, _) in &stale {
                info!("vault cache: {name} is stale, as core says; it's deleted");
            }
            self.vault_cache.synced(asked, part, &stale);
        }
        true
    }

    /// Keeps what's kept of the vault in step with core (MB-730): a `vault` frame stops every use of it as the stream
    /// reads it, and a sync follows; the stream coming up does the same, and it going down starts the offline limit.
    /// Core refusing the node's token deletes everything kept at once. A sync that fails is tried again a minute later.
    /// Uses go to the journal, which this sends to core too. Ends when `stop` turns true.
    pub fn follow_vault(self: &Arc<Self>, stop: watch::Receiver<bool>) {
        let nudge = Arc::new(tokio::sync::Notify::new());
        {
            let (cache, nudge, recount) = (self.vault_cache.clone(), nudge.clone(), self.recount_ask.clone());
            self.stream.on_vault_frames(Arc::new(move || {
                cache.changed();
                nudge.notify_one();
                let _ = recount.try_send(()); // what's held may have changed: the credentials are counted again (VEL-15)
            }));
            let cache = self.vault_cache.clone();
            self.stream.on_refused(Arc::new(move || cache.refused()));
        }
        self.journal.follow(self.stream.clone(), self.opts.machine.clone(), stop.clone());
        let x = self.clone();
        tokio::spawn(async move {
            let mut stop = stop;
            let mut up = x.stream.watch_up();
            up.mark_changed();
            loop {
                tokio::select! {
                    _ = stop.wait_for(|s| *s) => break,
                    () = nudge.notified() => {}
                    Ok(()) = up.changed() => {
                        if *up.borrow_and_update() {
                            x.vault_cache.up();
                            x.recount(); // a frame sent while it was down is lost: count again (VEL-15)
                        } else {
                            x.vault_cache.down();
                            continue;
                        }
                    }
                    () = tokio::time::sleep(Duration::from_secs(60)) => {}
                }
                if x.stream.is_up() && x.vault_cache.owed() {
                    x.sync_vault().await;
                }
            }
        });
    }
}

/// A harness key's record that sets several values, as a form with fields seals them (MB-912), for its run's environment
/// (AGC-88): only a key given by env takes them, the key's own env among them, and otherwise only names the harness lists
/// in api_keys, so a record never sets PATH or what keeps a run apart. None for a record of one value, which goes in the
/// key's own env name. Errors hold no value.
fn key_fields(
    spec: &dyn crate::harnessspec::HarnessSpec,
    record: &[u8],
) -> Result<Option<Vec<(String, String)>>, String> {
    let Ok(vars) = pointman_vault::environment(record) else { return Ok(None) };
    if vars.len() < 2 {
        return Ok(None);
    }
    let Some(env) = spec.harness_key().and_then(|k| k.env.as_deref()) else {
        return Err("it holds several values, and only a key given by env takes them".into());
    };
    if !vars.iter().any(|(name, _)| name == env) {
        return Err(format!("it doesn't set {env}, the harness's key"));
    }
    for (name, value) in &vars {
        if name != env && !spec.api_keys().contains(name) {
            return Err(format!("it sets {name}, which isn't one of the harness's api_keys"));
        }
        if value.trim().is_empty() || value.contains(['\n', '\r', '\0']) {
            return Err(format!("its {name} is empty or has a line break in it"));
        }
    }
    Ok(Some(vars))
}

/// Check the manifest read from the selected installed release, rather than trusting a cached spec
/// or a development manifest's provenance claim. Errors deliberately omit manifest contents.
fn validate_harness_key(dir: &Path, state: &Path, harness: &str, name: &str) -> Result<(), String> {
    let denied = || "the harness's key must be declared and permitted by its installed release".to_string();
    // the key itself, or one of its labels (`<harness>.key.<label>`, EXT-113): both are the key the harness declares
    let declared = format!("{harness}.key");
    let labelled = name.strip_prefix(&format!("{declared}.")).is_some_and(valid_key_label);
    if !crate::behaviors::valid_id(harness) || (name != declared && !labelled) {
        return Err(denied());
    }
    let root = root_in(dir, state, harness).ok_or_else(denied)?;
    let text = std::fs::read_to_string(root.join("extension.toml")).map_err(|_| denied())?;
    let manifest: Manifest = manifest::parse_checked(&text).map_err(|_| denied())?;
    let raw: toml::Value = toml::from_str(&text).map_err(|_| denied())?;
    let declaration =
        raw.get("harness").and_then(|c| c.get("key")).and_then(|k| k.get("secret")).and_then(toml::Value::as_str);
    if manifest.id() != harness
        || !version::valid(manifest.version())
        || root != dir.join(harness).join(manifest.version())
        || declaration != Some(declared.as_str())
        || !manifest.allows_secret(&declared)
    {
        return Err(denied());
    }
    Ok(())
}

/// A key label a session hook may name (EXT-113): the part after `<harness>.key.` in the vault, and so the only labels a
/// fixed credential item takes (`/grok add work`, EXT-115).
fn valid_key_label(l: &str) -> bool {
    (1..=32).contains(&l.len())
        && l.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The harness's key labels a run's session hooks may pick from: all but this machine's other agents' own keys.
fn hooks_key_labels(labels: &[String], others: &[String]) -> Vec<String> {
    labels.iter().filter(|l| !others.contains(l)).cloned().collect()
}

/// Which of a harness's keys a run uses: the agent's own, `<key>.<its handle>`, when this machine holds it (AGC-89:
/// two Grok Bot agents on one machine, each on its own routine), else the one a session hook named, else the key
/// itself (None). A person sealed that key for that agent, so a hook's turn-taking never moves it off it, and a
/// hook's pick of another agent's own key (one of `others`, this machine's other agents) is refused.
fn run_key_label(handle: &str, labels: &[String], hooked: Option<String>, others: &[String]) -> Option<String> {
    if valid_key_label(handle) && labels.iter().any(|l| l == handle) {
        return Some(handle.to_string());
    }
    hooked.filter(|l| !others.contains(l))
}

/// The labels among the vault's `names` of the key `secret` (EXT-113): "" for `secret` itself, and each
/// `<secret>.<label>` a hook may name, sorted.
fn key_labels(secret: &str, names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = names
        .iter()
        .filter_map(|n| match n.strip_prefix(secret)? {
            "" => Some(String::new()),
            rest => rest.strip_prefix('.').filter(|l| valid_key_label(l)).map(str::to_string),
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// A run's PATH with each extension's `[sessions] path` folders first, by extension id (MB-708), then `rest`: None
/// when none of them has a folder there. A folder counts only when it's a real folder inside that extension's
/// state folder (no `..`, nothing absolute, no symlink out of it); one that isn't is left out and logged.
pub(crate) fn path_with(firsts: &[(String, PathBuf, Vec<String>)], rest: &str) -> Option<String> {
    let mut by_id: Vec<&(String, PathBuf, Vec<String>)> = firsts.iter().collect();
    by_id.sort_by(|a, b| a.0.cmp(&b.0));
    let mut folders: Vec<String> = Vec::new();
    for (id, state, rels) in by_id {
        for rel in rels {
            match own_folder(state, rel) {
                Some(dir) => {
                    let dir = dir.display().to_string();
                    if !folders.contains(&dir) {
                        folders.push(dir);
                    }
                }
                None => warn!("{id}'s [sessions] path {rel:?} isn't a folder inside its state folder: left off PATH"),
            }
        }
    }
    (!folders.is_empty()).then(|| folders.into_iter().chain([rest.to_string()]).collect::<Vec<_>>().join(":"))
}

/// `rel` inside `state`, as the real folder it is, if it is one there.
fn own_folder(state: &Path, rel: &str) -> Option<PathBuf> {
    let rel_path = Path::new(rel);
    if rel.is_empty()
        || rel.contains(':')
        || !rel_path.components().all(|c| matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    let root = state.canonicalize().ok()?;
    let dir = state.join(rel_path).canonicalize().ok()?;
    (dir.starts_with(&root) && dir.is_dir()).then_some(dir)
}

/// Matches core's existing `<extension>.<label>` vault namespace. Other names use robot grants.
fn legacy_vault_item(name: &str) -> bool {
    let Some((prefix, label)) = name.split_once('.') else { return false };
    (2..=32).contains(&prefix.len())
        && prefix.as_bytes()[0].is_ascii_lowercase()
        && prefix.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        && (1..=63).contains(&label.len())
        && label.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Tells the extension to stop a command whose job was aborted (cancelled from the board).
struct CancelOnDrop {
    host: Arc<Host>,
    cid: String,
    armed: bool,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.armed {
            let (host, cid) = (self.host.clone(), self.cid.clone());
            tokio::spawn(async move {
                let stop = CommandCancelRequest { command: wire::command_id(&cid).into(), ..Default::default() };
                let _ = host.request(&stop, Duration::from_secs(10)).await;
            });
        }
    }
}

impl crate::runs::Hooks for Extensions {
    fn prepare(&self, info: SessionPrepareRequest) -> BoxFuture<'_, crate::runs::Prepared> {
        Box::pin(self.prepare_session(info))
    }
    fn ended(&self, info: SessionEndedRequest) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.session_ended(info) })
    }
}

impl NodeMethods for Extensions {
    fn answer<'a>(&'a self, manifest: &'a Manifest, call: Call) -> BoxFuture<'a, Result<Reply, Refusal>> {
        Box::pin(async move {
            let id = manifest.id();
            match call {
                Call::SecretList(r) => {
                    // under its own prefix or one its permissions cover (`github.` for `github.*`), and only the
                    // names it may open: so it learns nothing it couldn't already open (EXT-36)
                    let prefix = r.prefix;
                    if !manifest.lists_secrets(&prefix) {
                        let may: Vec<String> = manifest.secret_prefixes().iter().map(|p| format!("\"{p}\"")).collect();
                        return Err(format!("secret.list takes a prefix {id} may list: {}", may.join(", ")).into());
                    }
                    let mut names: Vec<String> =
                        self.vault_names(&prefix).await?.into_iter().filter(|n| manifest.allows_secret(n)).collect();
                    names.sort();
                    names.dedup();
                    Ok(Reply::SecretList(SecretListResponse { names, ..Default::default() }))
                }
                Call::SecretGet(r) => {
                    let name = r.secret.name.clone();
                    if !manifest.allows_secret(&name) {
                        return Err(format!("{id} may not use the secret {name:?}: it isn't in its permissions").into());
                    }
                    let value = self.open_secret(&name, id, manifest.installed_release).await?;
                    info!("extension {id} used the secret {name}");
                    Ok(Reply::SecretGet(SecretGetResponse { value, ..Default::default() }))
                }
                Call::FilesPublish(r) => {
                    let files = self.files.lock().unwrap().clone().ok_or("this node can't publish files yet")?;
                    let mut roots: Vec<PathBuf> = manifest.permissions.folders.iter().map(|f| expand(f)).collect();
                    roots.push(self.ext_state().join(id));
                    let body = r.body.as_option().map(wire::from_struct).unwrap_or_else(|| json!({}));
                    let published = files.publish(body, &roots).await.map_err(|e| format!("{e:#}"))?;
                    if let Some(message) = published.get("message_id").and_then(Value::as_i64) {
                        self.keep_own_post(id, message);
                    }
                    Ok(Reply::FilesPublish(published_as_reply(&published)))
                }
                Call::FilesPut(r) => Ok(self.own_file_put(id, r).await?),
                Call::FilesList(r) => Ok(self.own_file_list(id, r).await?),
                Call::FilesGet(r) => Ok(self.own_file_get(id, r).await?),
                Call::AgentsSessions(_) => {
                    if !manifest.permissions.agents {
                        return Err(format!(
                            "{id} may not list this node's agents: its permissions have no agents = true"
                        )
                        .into());
                    }
                    let agents = self.agents.lock().unwrap().clone().ok_or("this node runs no agents")?;
                    // each agent with both halves: the ids it lacks asked for first, a few seconds at most; one still
                    // without its id then is left out, never named by half (TYPES-20; patchbay, 24392 [25111])
                    let mut list = agents();
                    let lacking: Vec<&str> =
                        list.iter().filter(|(_, a)| a.agent.as_option().is_none()).map(|(h, _)| h.as_str()).collect();
                    if !lacking.is_empty() {
                        crate::members::settle(&lacking).await;
                        list = agents();
                    }
                    let agents = list.into_iter().map(|(_, a)| a).filter(|a| a.agent.as_option().is_some()).collect();
                    Ok(Reply::AgentsSessions(AgentsSessionsResponse { agents, ..Default::default() }))
                }
                call @ (Call::AgentsJoin(_) | Call::AgentsSay(_) | Call::AgentsInterrupt(_) | Call::AgentsLeave(_)) => {
                    if !manifest.permissions.agents {
                        return Err(format!(
                            "{id} may not have agents join calls: its permissions have no agents = true"
                        )
                        .into());
                    }
                    Ok(self.live_call(id, call).await?)
                }
                Call::BoardPost(r) => {
                    if !manifest.permissions.post {
                        let why = format!("{id} may not post on the board: its permissions have no post = true");
                        return Err(why.into());
                    }
                    let channel = wire::channel_number(&r.channel)
                        .ok_or("board.post needs the channel to post in (ch_<number>)")?;
                    if r.text.trim().is_empty() {
                        return Err("board.post needs the text to post".into());
                    }
                    if r.text.trim_start().starts_with('/') {
                        return Err("board.post posts text, never a slash command".into());
                    }
                    if let Some(bad) = r.links.iter().find(|l| !l.starts_with("https://") || l.len() > 2048) {
                        return Err(format!("board.post: a link is https, at most 2,048 characters: {bad}").into());
                    }
                    if r.in_thread.as_option().is_some_and(|p| wire::post_number(p).is_none()) {
                        return Err("board.post's in_thread is its thread's first post (post_<number>)".into());
                    }
                    // from the extension's own robot, with its tasks and links (EXT-83); its blocks (stats, tables,
                    // charts) under the text, as agents' posts have them (James, thread 649 [16650])
                    let message = self.post_as(id, &r).await?;
                    self.keep_own_post(id, message);
                    info!("extension {id} posted [{message}] in channel {channel}");
                    Ok(Reply::BoardPost(BoardPostResponse { post: wire::post_id(message).into(), ..Default::default() }))
                }
                Call::BoardUpdate(r) => {
                    if !manifest.permissions.post {
                        let why = format!("{id} may not post on the board: its permissions have no post = true");
                        return Err(why.into());
                    }
                    let post = r.post.as_option().and_then(wire::post_number);
                    let post = post.ok_or("board.update needs the post to edit (post_<number>)")?;
                    if r.text.trim().is_empty() {
                        return Err("board.update needs the text to post".into());
                    }
                    if r.text.trim_start().starts_with('/') {
                        return Err("board.update posts text, never a slash command".into());
                    }
                    if let Some(bad) = r.links.iter().find(|l| !l.starts_with("https://") || l.len() > 2048) {
                        return Err(format!("board.update: a link is https, at most 2,048 characters: {bad}").into());
                    }
                    // as the robot board.post posts as: core refuses a post that isn't its own (EXT-231)
                    let message = self.update_as(id, post, &r).await?;
                    info!("extension {id} edited [{message}] (asked for [{post}])");
                    Ok(Reply::BoardUpdate(BoardUpdateResponse { post: wire::post_id(message).into(), ..Default::default() }))
                }
                Call::CoreCall(r) => {
                    let m = if r.method.is_empty() { "GET".to_string() } else { r.method.to_uppercase() };
                    let full = r.path.as_str();
                    let (path, query_string) = full.split_once('?').unwrap_or((full, ""));
                    if let Some(message) =
                        path.strip_prefix(OWN_POST).filter(|_| m == "GET").and_then(|n| n.parse::<i64>().ok())
                    {
                        if !self.own_posts(id).contains(&message) {
                            let why = format!("{id} made no post {message}");
                            return Ok(core_reply(404, &json!({"error": {"code": "not_found", "message": why}})));
                        }
                        let (status, body) = self.core("GET", path, Map::new(), None).await?;
                        let body = match body {
                            Value::Object(o) if status == 200 => Value::Object(
                                o.into_iter().filter(|(k, _)| OWN_POST_KEYS.contains(&k.as_str())).collect(),
                            ),
                            other => other,
                        };
                        return Ok(core_reply(status, &body));
                    }
                    let reads = m == "GET" && reads_posts(path) && !path.contains("..");
                    if reads && !manifest.permissions.read {
                        return Err(format!("{id} may not read posts: its permissions have no read = true").into());
                    }
                    let ok = (reads
                        || CORE_CALLS.iter().any(|(cm, prefix)| *cm == m && path.starts_with(prefix))
                        || (id == "github" && GITHUB_CALLS.iter().any(|(cm, p)| *cm == m && path == *p)))
                        && !path.contains("..");
                    if !ok {
                        return Err(format!("{id} may not call {m} {path} on core").into());
                    }
                    let body = r.body.as_option().map(wire::from_value);
                    let (status, body) = if r.gzip {
                        let files =
                            self.files.lock().unwrap().clone().ok_or("this node can't send gzipped calls yet")?;
                        files
                            .put_gzip(path, body.as_ref().unwrap_or(&Value::Null))
                            .await
                            .map_err(|e| format!("{e:#}"))?
                    } else {
                        let mut query = r.query.as_option().map(wire::from_struct).and_then(|q| match q {
                            Value::Object(o) => Some(o),
                            _ => None,
                        });
                        let mut query = query.take().unwrap_or_default();
                        // a key the path repeats (`link=a&link=b`) goes to core as every value, as a list in
                        // `query` does, not as the last
                        let mut in_path = Map::new();
                        for pair in query_string.split('&').filter(|x| !x.is_empty()) {
                            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                            let (k, v) = (unescape(k), json!(unescape(v)));
                            let all = match in_path.remove(&k) {
                                None => v,
                                Some(Value::Array(mut all)) => {
                                    all.push(v);
                                    Value::Array(all)
                                }
                                Some(first) => Value::Array(vec![first, v]),
                            };
                            in_path.insert(k, all);
                        }
                        query.extend(in_path);
                        if reads {
                            query.insert("extension".into(), json!(id));
                        }
                        self.core(&m, path, query, body).await?
                    };
                    Ok(core_reply(status, &body))
                }
                call @ (Call::OauthLoad(_) | Call::OauthSave(_) | Call::OauthPeople(_)) if manifest.mcp.is_some() => {
                    Ok(self.oauth(manifest, call).await?)
                }
                Call::OauthSharedClient(r) => self.oauth_shared_client(manifest, &r.provider).await,
                Call::OauthToken(r) => self.oauth_token(manifest, r).await,
                other => Err(format!("no method {}", other.method()).into()),
            }
        })
    }
}

/// core's answer to a published file as `files.publish` gives it: the file, its version and the post it made.
fn published_as_reply(published: &Value) -> FilesPublishResponse {
    let number = |k: &str| published.get(k).and_then(Value::as_i64).filter(|n| *n > 0);
    FilesPublishResponse {
        file: number("asset_id").map(|n| crate::types::pointman::v1::FileRef { id: format!("file_{n}"), ..Default::default() }).into(),
        version: number("version_id")
            .map(|n| crate::types::pointman::v1::FileVersionRef { id: format!("ver_{n}"), ..Default::default() })
            .into(),
        post: number("message_id").map(wire::post_id).into(),
        ..Default::default()
    }
}

/// core's answer to an extension's `core.call`.
fn core_reply(status: u16, body: &Value) -> Reply {
    Reply::CoreCall(CoreCallResponse {
        status: i32::from(status),
        body: Some(wire::to_value(body)).into(),
        ..Default::default()
    })
}

/// An `oauth.*` call for a provider none of its sign-in forms names as `shared_client` is refused before core is asked
/// (MB-841).
fn shared_provider(manifest: &Manifest, provider: &str) -> Result<(), Refusal> {
    if manifest.shares_client(provider) {
        return Ok(());
    }
    let id = manifest.id();
    let why = format!("{id} may not use a shared {provider:?} client: none of its sign-in forms names it");
    Err(why.into())
}

/// A provider as a form's `shared_client` names it, and core's routes take it: `google`.
fn provider_name(p: &str) -> bool {
    (1..=32).contains(&p.len())
        && p.starts_with(|c: char| c.is_ascii_lowercase())
        && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Core's refusal as an extension gets it (MB-841): what core said, and its error's code kept (`invalid_grant`,
/// `upstream`, `not_yours`), so the extension can tell signing in again from trying later.
fn core_refusal(status: u16, body: &Value) -> Refusal {
    let code = body["error"]["code"].as_str().filter(|c| host::is_code(c)).map(str::to_string);
    Refusal { message: core_said(status, body), code }
}

/// What core said was wrong in an answer that wasn't what was asked for.
fn core_said(status: u16, body: &Value) -> String {
    let why = body["error"]["message"].as_str().or(body["detail"].as_str());
    why.map_or_else(|| format!("core answered {status}"), str::to_string)
}

/// One of an extension's own files as core's extfiles route gives it (`updated_at`, `by`, and `text` for one file's
/// own answer), as `pointman.extension.v1.OwnFile`.
fn own_file(f: &Value, path: Option<&str>) -> Option<OwnFile> {
    let mut o = Map::new();
    o.insert("path".into(), f.get("path").cloned().or_else(|| path.map(|p| json!(p)))?);
    o.insert("version".into(), f.get("version")?.clone());
    if let Some(at) = f.get("updated_at").filter(|v| v.is_string()) {
        o.insert("updatedAt".into(), at.clone());
    }
    // the machine that wrote it, by its name as core's file list has it; with its id too when it's this one (core's
    // welcome named it: TYPES-20)
    if let Some(by) = f.get("by").and_then(Value::as_str) {
        let here = crate::members::machine().filter(|m| m.name == by);
        o.insert("by".into(), here.map_or_else(|| json!({"name": by}), |m| json!({"id": m.id, "name": m.name})));
    }
    if let Some(text) = f.get("text").filter(|v| v.is_string()) {
        o.insert("text".into(), text.clone());
    }
    wire::decode(Value::Object(o)).ok()
}

/// A path of an extension's own file (or a prefix of them, which may be empty), as core's extfiles.py takes one:
/// relative, at most 200 characters of `a-z 0-9 . _ - /`, with no `..` and no empty part (a prefix may end in `/`).
fn file_path(path: &str, what: &str) -> Result<(), String> {
    let mut parts: Vec<&str> = path.split('/').collect();
    if what == "prefix" {
        parts.pop();
    }
    let ok = path.len() <= FILE_PATH_MAX
        && path.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-' | b'/'))
        && !path.contains("..")
        && !parts.contains(&"");
    if ok {
        Ok(())
    } else {
        Err(format!("{what}: relative, at most 200 characters of a-z 0-9 . _ - /, with no .. or empty part"))
    }
}

/// A query string's part, %-decoded (`+` as a space).
fn unescape(s: &str) -> String {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(hi), Some(lo)) => {
                out.push(hi * 16 + lo);
                i += 3;
            }
            (b'+', _, _) => {
                out.push(b' ');
                i += 1;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A job's progress in a line, for the board (extensions.py's `describe`).
pub fn describe(stage: Option<&str>, d: &Value) -> String {
    if let Some(total) = d.get("frames_total").and_then(Value::as_u64).filter(|t| *t > 0) {
        let mut line = format!(
            "{}: {} of {total} frames",
            stage.unwrap_or("working"),
            d.get("frames_done").and_then(Value::as_u64).unwrap_or(0)
        );
        if let Some(s) = d.get("seconds_per_frame").and_then(Value::as_f64) {
            line += &format!(", {s} s a frame");
        }
        if let Some(eta) = d.get("eta_seconds").and_then(Value::as_u64) {
            line += &if eta >= 3600 {
                format!(", ~{} h {} min left", eta / 3600, eta % 3600 / 60)
            } else {
                format!(", ~{} min left", (eta / 60).max(1))
            };
        }
        if let Some(dev) = d.get("device").and_then(Value::as_str) {
            line += &format!(" ({dev})");
        }
        return line;
    }
    stage.unwrap_or("working").to_string()
}

/// A finished job's message (extensions.py's `summary`, for the kinds it names).
pub fn summary(kind: &str, result: &Value) -> String {
    let r = result.as_object().filter(|r| !r.is_empty());
    if let (Some(r), "blender.render") = (r, kind) {
        // said only when it's there and not 0 or empty, as Python's truthiness has it
        let said = |k: &str| r.get(k).filter(|v| !matches!(v, Value::Null | Value::Bool(false)) && !is_empty(v));
        let count = |k: &str| said(k).map(|v| v.as_array().map_or(0, Vec::len));
        let mut line = format!("Rendered {} frames", r.get("rendered").map_or("0".into(), py_str));
        if let Some(kept) = said("kept") {
            line += &format!(", kept {} already there", py_str(kept));
        }
        if let Some(n) = count("claimed_elsewhere") {
            line += &format!(", {n} claimed elsewhere");
        }
        if let Some(n) = count("missing") {
            line += &format!(", {n} missing");
        }
        if let Some(secs) = said("seconds").and_then(Value::as_f64) {
            line += &format!(" in {secs:.0} s");
        }
        return line;
    }
    if kind == "opendesign.make" {
        if let Some(project) = result.get("project").and_then(Value::as_str) {
            let took = result
                .get("seconds")
                .and_then(Value::as_f64)
                .map(|s| format!(" in {} min", (s / 60.0).round().max(1.0)))
                .unwrap_or_default();
            let verb =
                if result.get("revised").and_then(Value::as_bool) == Some(true) { "Revised" } else { "Designed" };
            return format!(
                "{verb} with Open Design{took}. To revise it, run opendesign.make again with project {project}"
            );
        }
    }
    let field = |k: &str| result.get(k).and_then(Value::as_str);
    match (kind, field("timeline"), field("timecode")) {
        ("resolve.render", Some(timeline), _) => return format!("Rendered {timeline}"),
        ("resolve.still", _, Some(timecode)) => return format!("Frame at {timecode}"),
        _ => {}
    }
    match kind {
        "blender.render" => "Blender render".into(),
        "blender.preview" => "Blender preview".into(),
        "opendesign.make" => "Open Design".into(),
        _ => kind.into(),
    }
}

/// Python's falsy 0, "" and empty lists and dicts.
fn is_empty(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        _ => false,
    }
}

/// A value as Python's `str()` writes it in an f-string.
fn py_str(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MB-708 (James, thread 8446 [27013]): each extension's `[sessions] path` folders go first on a run's PATH, by
    /// extension id, and only real folders inside its own state folder; with none, PATH is left as it is.
    #[cfg(unix)]
    #[test]
    fn an_extensions_own_folders_go_first_on_a_runs_path() {
        let root = std::env::temp_dir().join(format!("mbn-session-path-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (gh, zz, other) = (root.join("github"), root.join("zz"), root.join("other"));
        for d in [gh.join("app/bin"), zz.join("bin"), other.join("bin")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::os::unix::fs::symlink(other.join("bin"), gh.join("out")).unwrap();
        let canon = |p: PathBuf| p.canonicalize().unwrap().display().to_string();
        let firsts = vec![
            ("zz".to_string(), zz.clone(), vec!["bin".to_string()]),
            (
                "github".to_string(),
                gh.clone(),
                vec!["app/bin".into(), "missing".into(), "../other/bin".into(), "/usr/bin".into(), "out".into()],
            ),
        ];
        assert_eq!(
            path_with(&firsts, "/usr/bin:/bin").unwrap(),
            format!("{}:{}:/usr/bin:/bin", canon(gh.join("app/bin")), canon(zz.join("bin"))),
            "by id, github's before zz's; missing, .., absolute and a symlink out are left off"
        );
        assert_eq!(path_with(&[("github".into(), gh.clone(), vec!["missing".into()])], "/usr/bin"), None);
        assert_eq!(path_with(&[], "/usr/bin"), None);
        let _ = std::fs::remove_dir_all(&root);
    }
    use crate::harnessspec::HarnessSpec;

    fn key_harness(dir: &Path, id: &str) -> crate::harnessmanifest::ManifestHarness {
        let root = dir.join("ext").join(id).join("0.1.0");
        std::fs::create_dir_all(&root).unwrap();
        let text = format!(
            r#"
[extension]
id = "{id}"
name = "Vault fixture"
version = "0.1.0"
[permissions]
secrets = ["{id}.key"]
[harness]
binaries = ["vault-fixture"]
protocol = "text"
home_env = "VAULT_FIXTURE_HOME"
api_keys = ["VAULT_FIXTURE_KEY"]
[harness.install]
from = "npm"
package = "vault-fixture"
[harness.run]
args = ["-p", "{{prompt}}"]
[harness.key]
secret = "{id}.key"
env = "VAULT_FIXTURE_KEY"
"#
        );
        std::fs::write(root.join("extension.toml"), &text).unwrap();
        crate::harnessmanifest::ManifestHarness::new(&dir.join("ext"), &text).unwrap()
    }

    #[test]
    fn harness_keys_require_the_own_declared_permission_in_a_released_install() {
        let dir = std::env::temp_dir().join(format!("mbn-key-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _harness = key_harness(&dir, "vaulttoy");
        let ext = dir.join("ext");
        let state = dir.join("state/extensions");
        assert!(validate_harness_key(&ext, &state, "vaulttoy", "vaulttoy.key").is_ok());
        // a label of the declared key is the same key (EXT-113); no other name under it is
        assert!(validate_harness_key(&ext, &state, "vaulttoy", "vaulttoy.key.work").is_ok());
        for name in ["vaulttoy.key.", "vaulttoy.key.Work", "vaulttoy.key.a.b", "vaulttoy.key.-x", "vaulttoy.keyx", "vaulttoy.other.work"] {
            assert!(validate_harness_key(&ext, &state, "vaulttoy", name).is_err(), "{name}");
        }
        assert!(valid_key_label("work-2") && !valid_key_label("") && !valid_key_label(&"a".repeat(33)));
        // what a session hook hears it may pick from: the same names, as labels, and "" for the key itself
        let names: Vec<String> = ["vaulttoy.key.work", "vaulttoy.other", "vaulttoy.key", "vaulttoy.key.Work"]
            .into_iter()
            .chain(["vaulttoy.keyx", "vaulttoy.key.a.b", "vaulttoy.key.home", "vaulttoy.key.work"])
            .map(String::from)
            .collect();
        assert_eq!(key_labels("vaulttoy.key", &names), ["", "home", "work"]);
        assert!(key_labels("vaulttoy.key", &["vaulttoy.other".into()]).is_empty());
        // an agent's own key wins over a hook's pick (AGC-89); without one, the hook's pick or the key itself
        let labels: Vec<String> = ["", "grokbot2", "work"].into_iter().map(String::from).collect();
        let others = ["grokbot2".to_string()];
        assert_eq!(run_key_label("grokbot2", &labels, Some("work".into()), &[]).as_deref(), Some("grokbot2"));
        assert_eq!(run_key_label("grokbot", &labels, Some("work".into()), &others).as_deref(), Some("work"));
        assert_eq!(run_key_label("grokbot", &labels, None, &others), None);
        // the hooks never see another agent's own key, and their pick of one is refused: that agent's routine would answer
        assert_eq!(hooks_key_labels(&labels, &others), ["", "work"]);
        assert_eq!(hooks_key_labels(&labels, &[]), labels);
        assert_eq!(run_key_label("grokbot", &labels, Some("grokbot2".into()), &others), None);
        // a handle that can't be a key's label never names one, even if a hook's label looks like it
        assert_eq!(run_key_label("grok_bot", &["grok_bot".to_string()], None, &[]), None);
        for (id, name) in [("vaulttoy", "other.key"), ("../vaulttoy", "../vaulttoy.key"), ("missing", "missing.key")] {
            assert!(validate_harness_key(&ext, &state, id, name).is_err());
        }
        let released = ext.join("vaulttoy/0.1.0/extension.toml");
        let original = std::fs::read_to_string(&released).unwrap();
        for changed in [
            original.replace("secrets = [\"vaulttoy.key\"]", "secrets = []"),
            original.replace("secret = \"vaulttoy.key\"", "secret = \"other.key\""),
            original.replace("id = \"vaulttoy\"", "id = \"other\""),
            original.replace("version = \"0.1.0\"", "version = \"0.2.0\""),
        ] {
            std::fs::write(&released, changed).unwrap();
            assert!(validate_harness_key(&ext, &state, "vaulttoy", "vaulttoy.key").is_err());
        }
        std::fs::write(&released, &original).unwrap();
        // A development override cannot claim release provenance or borrow the installed version's grant.
        std::fs::write(ext.join("vaulttoy/extension.toml"), format!("installed_release = true\n{original}")).unwrap();
        assert!(validate_harness_key(&ext, &state, "vaulttoy", "vaulttoy.key").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What a harness's key form seals: the vault's record, as the apps make it, not the bare value.
    fn key_record(name: &str, value: &str) -> Vec<u8> {
        json!({"kind": "env", "vars": {name: value}}).to_string().into_bytes()
    }

    struct ResidentKey<'a>(&'a crate::harnessmanifest::ManifestHarness);

    impl crate::harnessspec::HarnessSpec for ResidentKey<'_> {
        fn harness(&self) -> &'static crate::harnesses::Harness {
            self.0.harness()
        }
        fn harness_key(&self) -> Option<&crate::harnessmanifest::Key> {
            self.0.harness_key()
        }
        fn resident(&self) -> bool {
            true
        }
        fn sign_in(&self) -> crate::harnessspec::SignIn {
            self.0.sign_in()
        }
        fn mcp(&self) -> crate::harnessspec::McpVia {
            self.0.mcp()
        }
        fn protocol(&self) -> crate::harnessspec::Protocol {
            self.0.protocol()
        }
        fn command(&self, s: &crate::harnessspec::Session<'_>) -> Result<crate::harnessspec::CommandLine, String> {
            self.0.command(s)
        }
        fn keep(&self, logs: &Path, run: i64, argv: &[String]) -> i32 {
            self.0.keep(logs, run, argv)
        }
        fn events(&self, line: &str) -> Vec<crate::harnessspec::Event> {
            self.0.events(line)
        }
    }

    /// A run doesn't start when core can't list its harness's keys: it might be the agent's own key it misses (AGC-89).
    #[tokio::test]
    async fn listing_a_harnesses_keys_fails_when_core_cant_say() {
        let dir = std::env::temp_dir().join(format!("mbn-key-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let toy = key_harness(&dir, "vaulttoy");
        let x = demo_node(&dir, "/nowhere/python3");
        assert!(x.harness_key_labels(Some(&toy)).await.is_err(), "core offline");
        assert_eq!(x.harness_key_labels(None).await, Ok(vec![]), "no keyed harness, nothing to list");
        let mut rx = x.stream.connect_for_test();
        for (status, got) in [(500, Err(())), (200, Ok(vec!["".to_string(), "grokbot2".to_string()]))] {
            let listing = tokio::time::timeout(Duration::from_secs(2), x.harness_key_labels(Some(&toy)));
            let answer = async {
                let raw = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
                let frame = Stream::today_for_test(&raw);
                let body = json!({"items": ["vaulttoy.key", "vaulttoy.key.grokbot2"]});
                assert!(x.stream.answer_for_test(frame["id"].as_u64().unwrap(), status, &body));
            };
            let (listed, ()) = tokio::join!(listing, answer);
            assert_eq!(listed.unwrap().map_err(|_| ()), got);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn harness_key_delivery_distinguishes_absence_denial_and_bad_seals_without_leaking() {
        let dir = std::env::temp_dir().join(format!("mbn-key-delivery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let toy = key_harness(&dir, "vaulttoy");
        let other = key_harness(&dir, "vaultother");
        let x = demo_node(&dir, "/nowhere/python3");
        let mut rx = x.stream.connect_for_test();
        let error = x.deliver_harness_key(&ResidentKey(&toy), "scene", None).await.unwrap_err();
        assert!(error.contains("resident"));
        assert!(rx.try_recv().is_err(), "resident key delivery must fail before reading the vault");
        let key = x.vault.key().unwrap();
        let record = key_record("vaulttoy.key", "fixture-key-never-in-errors");
        let sealed = pointman_vault::seal(&record, &key.public_key(), 17, false).unwrap();
        // Not a record: the run must not start with it, and the error must not hold it.
        let bare = pointman_vault::seal(b"fixture-key-never-in-errors", &key.public_key(), 17, false).unwrap();
        for (id, spec) in [
            ("vaulttoy", &toy as &dyn crate::harnessspec::HarnessSpec),
            ("vaultother", &other as &dyn crate::harnessspec::HarnessSpec),
        ] {
            for (status, body, expected) in [
                (200, json!({"secret": 17, "sealed": sealed}), Some(true)),
                (404, json!({"detail": "fixture-key-never-in-errors"}), Some(false)),
                (403, json!({"detail": "fixture-key-never-in-errors"}), None),
                (500, json!({"detail": "fixture-key-never-in-errors"}), None),
                (200, json!({"secret": 17, "sealed": "fixture-key-never-in-errors"}), None),
                (200, json!({"sealed": sealed}), None),
                (200, json!({"secret": 17, "sealed": bare}), None),
            ] {
                let delivery = tokio::time::timeout(Duration::from_secs(2), x.deliver_harness_key(spec, "scene", None));
                let answer = async {
                    let raw = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
                    let frame = Stream::today_for_test(&raw);
                    assert_eq!(frame["path"], format!("/v1/node/vault/{id}.key"));
                    assert_eq!(frame["query"]["machine"], "studio");
                    assert!(x.stream.answer_for_test(frame["id"].as_u64().unwrap(), status, &body));
                };
                let (got, ()) = tokio::join!(delivery, answer);
                let got = got.expect("key delivery must finish after core's reply");
                match expected {
                    Some(true) => {
                        assert_eq!(got.unwrap(), [("VAULT_FIXTURE_KEY".into(), "fixture-key-never-in-errors".into())])
                    }
                    Some(false) => assert!(got.unwrap().is_empty()),
                    None => {
                        let error = got.unwrap_err();
                        assert!(!error.contains("fixture-key-never-in-errors"));
                    }
                }
            }
        }
        // An offline transport is an error, never vendor-login fallback. Dropping a fake
        // receiver does not detach Stream as its real connection loop does.
        let disconnected = demo_node(&dir, "/nowhere/python3");
        let error = tokio::time::timeout(Duration::from_secs(2), disconnected.deliver_harness_key(&toy, "scene", None))
            .await
            .expect("an offline key read must finish within the stream's wait")
            .unwrap_err();
        assert!(!error.contains("fixture-key-never-in-errors"));
        // No delivery path writes the raw env value to state or a launch file.
        assert!(!dir.join("state").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_labelled_harness_key_reads_its_own_item_and_fails_the_run_when_it_is_missing() {
        let dir = std::env::temp_dir().join(format!("mbn-key-label-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let toy = key_harness(&dir, "vaulttoy");
        let x = demo_node(&dir, "/nowhere/python3");
        let mut rx = x.stream.connect_for_test();
        let record = key_record("vaulttoy.key.work", "labelled-fixture-key");
        let sealed = pointman_vault::seal(&record, &x.vault.key().unwrap().public_key(), 17, false).unwrap();
        for (status, body) in [(200, json!({"secret": 17, "sealed": sealed})), (404, json!({"detail": "none"}))] {
            let delivery = tokio::time::timeout(Duration::from_secs(2), x.deliver_harness_key(&toy, "labelled", Some("work")));
            let answer = async {
                let raw = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.expect("a vault read").unwrap();
                let frame = Stream::today_for_test(&raw);
                assert_eq!(frame["path"], "/v1/node/vault/vaulttoy.key.work");
                assert!(x.stream.answer_for_test(frame["id"].as_u64().unwrap(), status, &body));
            };
            let (got, ()) = tokio::join!(delivery, answer);
            let got = got.expect("key delivery must finish after core's reply");
            if status == 200 {
                assert_eq!(got.unwrap(), [("VAULT_FIXTURE_KEY".into(), "labelled-fixture-key".into())]);
            } else {
                let error = got.unwrap_err();
                assert!(error.contains("vaulttoy.key.work"), "{error}");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn a_harness_key_with_fields_gives_the_run_each_one_its_harness_takes() {
        let dir = std::env::temp_dir().join(format!("mbn-key-fields-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        key_harness(&dir, "vaultform");
        let file = dir.join("ext/vaultform/0.1.0/extension.toml");
        let text = std::fs::read_to_string(&file)
            .unwrap()
            .replace(r#"["VAULT_FIXTURE_KEY"]"#, r#"["VAULT_FIXTURE_URL", "VAULT_FIXTURE_ORG"]"#);
        std::fs::write(&file, &text).unwrap();
        let form = crate::harnessmanifest::ManifestHarness::new(&dir.join("ext"), &text).unwrap();
        let x = demo_node(&dir, "/nowhere/python3");
        let mut rx = x.stream.connect_for_test();
        let key = x.vault.key().unwrap().public_key();
        let seal = |vars: Value| {
            let record = json!({"kind": "env", "vars": vars}).to_string();
            pointman_vault::seal(record.as_bytes(), &key, 17, false).unwrap()
        };
        let both = seal(json!({"VAULT_FIXTURE_URL": "https://h.example/r", "VAULT_FIXTURE_KEY": "fields-fixture-key"}));
        // A name the harness doesn't take never reaches the run's environment, nor does the value beside it; nor does a
        // record without the key, or with a value of only spaces.
        let stray = seal(json!({"VAULT_FIXTURE_KEY": "fields-fixture-key", "PATH": "/elsewhere"}));
        let keyless = seal(json!({"VAULT_FIXTURE_URL": "https://h.example/r", "VAULT_FIXTURE_ORG": "o"}));
        let spaces = seal(json!({"VAULT_FIXTURE_URL": "  ", "VAULT_FIXTURE_KEY": "fields-fixture-key"}));
        let cases = [(both, None), (stray, Some("PATH")), (keyless, Some("VAULT_FIXTURE_KEY")), (spaces, Some("URL"))];
        for (sealed, refused) in cases {
            let delivery = tokio::time::timeout(Duration::from_secs(2), x.deliver_harness_key(&form, "fields", None));
            let answer = async {
                let raw = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.expect("a vault read").unwrap();
                let frame = Stream::today_for_test(&raw);
                let body = json!({"secret": 17, "sealed": sealed});
                assert!(x.stream.answer_for_test(frame["id"].as_u64().unwrap(), 200, &body));
            };
            let (got, ()) = tokio::join!(delivery, answer);
            let got = got.expect("key delivery must finish after core's reply");
            if let Some(named) = refused {
                let error = got.unwrap_err();
                assert!(error.contains(named) && !error.contains("fields-fixture-key"), "{error}");
            } else {
                let env: BTreeMap<_, _> = got.unwrap().into_iter().collect();
                assert_eq!(env["VAULT_FIXTURE_URL"], "https://h.example/r");
                assert_eq!(env["VAULT_FIXTURE_KEY"], "fields-fixture-key");
                assert_eq!(env.len(), 2);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn harness_key_files_use_the_waker_home_root_and_require_it_before_a_vault_read() {
        let dir = std::env::temp_dir().join(format!("mbn-key-home-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _env_harness = key_harness(&dir, "vaultfile");
        let path = dir.join("ext/vaultfile/0.1.0/extension.toml");
        let text = std::fs::read_to_string(&path).unwrap().replace(
            "\nenv = \"VAULT_FIXTURE_KEY\"",
            "\nfile = \".vendor/managed.json\"\nenv_file = \"VENDOR_CONFIG\"\npath = \"/apiKey\"\nsettings = {apiKey = \"\"}",
        );
        std::fs::write(path, &text).unwrap();
        let spec = crate::harnessmanifest::ManifestHarness::new(&dir.join("ext"), &text).unwrap();
        let x = demo_node(&dir, "/nowhere/python3");
        let mut rx = x.stream.connect_for_test();
        assert!(x.deliver_harness_key(&spec, "scene", None).await.is_err());
        assert!(rx.try_recv().is_err(), "missing home root fails before reading the vault");
        let home_root = dir.join("waker-state");
        x.set_harness_home_root(home_root.clone());
        let record = key_record("vaultfile.key", "file-fixture-key");
        let sealed = pointman_vault::seal(&record, &x.vault.key().unwrap().public_key(), 17, false).unwrap();
        let answer = async {
            let raw = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
            let f = Stream::today_for_test(&raw);
            assert_eq!(f["path"], "/v1/node/vault/vaultfile.key");
            assert!(x.stream.answer_for_test(f["id"].as_u64().unwrap(), 200, &json!({"secret":17,"sealed":sealed})));
        };
        let (env, ()) = tokio::join!(x.deliver_harness_key(&spec, "scene", None), answer);
        let file = home_root.join("homes/vaultfile/scene/.vendor/managed.json");
        assert_eq!(env.unwrap(), [("VENDOR_CONFIG".into(), file.to_string_lossy().into_owned())]);
        assert_eq!(
            serde_json::from_slice::<Value>(&std::fs::read(file).unwrap()).unwrap()["apiKey"],
            "file-fixture-key"
        );
        assert!(!dir.join("state/homes").exists(), "extension state is not the waker's home root");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Core's stand-in for the vault cache's tests: answers each call to a path in `answers` once (in any order), and
    /// the journal's by taking every record, until all of `answers` are answered. The calls it saw.
    async fn core_answers(
        rx: &mut mpsc::UnboundedReceiver<String>,
        stream: &Stream,
        mut answers: Vec<(&str, u16, Value)>,
    ) -> Vec<Value> {
        let mut seen = Vec::new();
        while !answers.is_empty() {
            let raw = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.expect("a call to core").unwrap();
            let f = Stream::today_for_test(&raw);
            if f["t"] != "call" {
                continue;
            }
            let (id, path) = (f["id"].as_u64().unwrap(), f["path"].as_str().unwrap().to_string());
            match answers.iter().position(|(p, _, _)| *p == path) {
                Some(i) => {
                    let (_, status, body) = answers.remove(i);
                    assert!(stream.answer_for_test(id, status, &body));
                }
                None if path == "/v1/node/journal" => {
                    let took: Vec<Value> = f["body"]["records"].as_array().unwrap().iter()
                        .map(|r| json!({"key": r["key"], "result": "ok"})).collect();
                    stream.answer_for_test(id, 200, &json!({"records": took}));
                }
                None => panic!("a call core's stand-in wasn't told of: {f}"),
            }
            seen.push(f);
        }
        seen
    }

    /// A node for the vault cache's tests: on the stream, following core's vault frames, with rota.work's seal (17)
    /// and the rest of what they need.
    struct CacheNode {
        dir: PathBuf,
        x: Arc<Extensions>,
        rx: mpsc::UnboundedReceiver<String>,
        _stop: watch::Sender<bool>,
    }

    impl CacheNode {
        async fn new(name: &str, toml: &str) -> CacheNode {
            let dir = std::env::temp_dir().join(format!("mbn-vnode-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let x = demo_node_with(&dir, "/nowhere/python3", toml);
            let rx = x.stream.connect_for_test();
            let (stop_tx, stop) = watch::channel(false);
            x.follow_vault(stop);
            tokio::time::sleep(Duration::from_millis(20)).await;
            CacheNode { dir, x, rx, _stop: stop_tx }
        }

        fn sealed(&self, value: &str, secret: i64) -> String {
            pointman_vault::seal(value.as_bytes(), &self.x.vault.key().unwrap().public_key(), secret, false).unwrap()
        }

        fn given(&self, value: &str, secret: i64, cacheable: bool) -> Value {
            json!({"name": "rota.work", "secret": secret, "version": secret - 16, "sealed": self.sealed(value, secret),
                   "cacheable": cacheable})
        }

        /// A use of rota.work with core answering `answers` meanwhile: what the use gave, and the calls core saw.
        async fn use_it(&mut self, answers: Vec<(&str, u16, Value)>) -> (Result<String, String>, Vec<Value>) {
            let (got, seen) = tokio::join!(
                tokio::time::timeout(Duration::from_secs(5), self.x.open_secret("rota.work", "rota", true)),
                core_answers(&mut self.rx, &self.x.stream, answers)
            );
            (got.expect("a use finishes"), seen)
        }

        /// A use core isn't asked about.
        async fn use_kept(&mut self) -> String {
            let got = self.x.open_secret("rota.work", "rota", true).await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(self.asked(), 0, "core wasn't asked");
            got
        }

        /// The calls to core since the last look, but the journal's (taken, as core would).
        fn asked(&mut self) -> usize {
            let mut n = 0;
            while let Ok(raw) = self.rx.try_recv() {
                let f = Stream::today_for_test(&raw);
                if f["t"] != "call" {
                    continue;
                }
                if f["path"] == "/v1/node/journal" {
                    let took: Vec<Value> = f["body"]["records"].as_array().unwrap().iter()
                        .map(|r| json!({"key": r["key"], "result": "ok"})).collect();
                    self.x.stream.answer_for_test(f["id"].as_u64().unwrap(), 200, &json!({"records": took}));
                } else {
                    n += 1;
                }
            }
            n
        }

        fn journal(&self) -> String {
            std::fs::read_to_string(self.dir.join("state/journal/pending.jsonl")).unwrap_or_default()
        }

        fn kept(&self) -> usize {
            let dir = self.dir.join("state/vault-cache");
            let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
            entries.filter(|e| e.path().extension().is_some_and(|x| x == "json")).count()
        }
    }

    impl Drop for CacheNode {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const ROTA: &str = "/v1/node/vault/rota.work";
    const SYNC: &str = "/v1/node/vault/sync";

    #[tokio::test]
    async fn a_cacheable_seal_is_used_again_without_core_and_each_use_is_journalled() {
        let mut n = CacheNode::new("hit", "").await;
        let (got, seen) = n.use_it(vec![(ROTA, 200, n.given("rota-fixture-secret", 17, true))]).await;
        assert_eq!(got.unwrap(), "rota-fixture-secret");
        assert_eq!(seen.len(), 1);
        assert_eq!(n.kept(), 1);
        let started = Instant::now();
        for _ in 0..5 {
            assert_eq!(n.use_kept().await, "rota-fixture-secret");
        }
        assert!(started.elapsed() < Duration::from_secs(1));
        let journal = n.journal();
        let records: Vec<Value> = journal.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(records.len(), 5, "one record a use made from the cache, none for core's own");
        assert_eq!(records[0]["body"], json!({"name": "rota.work", "secret": 17, "extension": null}));
        assert_eq!(records[0]["by"], "rota");
        assert!(!journal.contains("rota-fixture-secret"), "a value never goes in the journal");
        let kept = std::fs::read_dir(n.dir.join("state/vault-cache")).unwrap().flatten()
            .map(|e| std::fs::read(e.path()).unwrap()).collect::<Vec<_>>().concat();
        assert!(!String::from_utf8_lossy(&kept).contains("rota-fixture-secret"), "nor on disk: it's kept sealed");
    }

    #[tokio::test]
    async fn one_core_didnt_mark_cacheable_is_asked_for_each_time() {
        let mut n = CacheNode::new("uncacheable", "").await;
        for _ in 0..2 {
            let (got, seen) = n.use_it(vec![(ROTA, 200, n.given("brief", 17, false))]).await;
            assert_eq!((got.unwrap(), seen.len()), ("brief".to_string(), 1));
        }
        assert_eq!((n.kept(), n.journal().len()), (0, 0));
    }

    #[tokio::test]
    async fn a_revoke_stops_its_use_as_the_vault_frame_is_read_and_the_sync_deletes_it() {
        let mut n = CacheNode::new("revoke", "").await;
        n.use_it(vec![(ROTA, 200, n.given("rota-fixture-secret", 17, true))]).await.0.unwrap();
        assert_eq!(n.use_kept().await, "rota-fixture-secret");
        n.x.stream.core_sent_for_test(&json!({"t": "vault", "version": 1}));
        // the very next use asks core, which says no seal; the sync names it stale
        let stale = json!({"stale": [{"name": "rota.work", "extension": null, "secret": 17, "why": "gone"}]});
        let (got, seen) = n.use_it(vec![(ROTA, 404, json!({"detail": "none"})), (SYNC, 200, stale)]).await;
        assert!(got.unwrap_err().contains("has no seal of rota.work"));
        let sync = seen.iter().find(|f| f["path"] == SYNC).unwrap();
        assert_eq!(sync["body"]["held"], json!([{"name": "rota.work", "secret": 17, "extension": null}]));
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(n.kept(), 0);
    }

    #[tokio::test]
    async fn a_refused_token_empties_the_cache_at_once_with_no_offline_minutes() {
        // shipwright's review [28970]: a revoked node token stops kept uses now, not 10 minutes later
        let mut n = CacheNode::new("refused", "").await;
        n.use_it(vec![(ROTA, 200, n.given("rota-fixture-secret", 17, true))]).await.0.unwrap();
        assert_eq!(n.use_kept().await, "rota-fixture-secret");
        // core no longer knows the node's token: a call made with it is answered 401
        let home = "/v1/node/vault/rota.home";
        let (got, _) = tokio::join!(
            n.x.open_secret("rota.home", "rota", true),
            core_answers(&mut n.rx, &n.x.stream, vec![(home, 401, json!({"detail": "that token isn't recognised"}))])
        );
        assert!(got.is_err());
        assert_eq!(n.kept(), 0, "every kept seal is deleted at once");
        n.x.stream.disconnect_for_test();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let error = n.x.open_secret("rota.work", "rota", true).await.unwrap_err();
        assert!(error.contains("didn't answer") && !error.contains("rota-fixture-secret"), "{error}");
    }

    #[tokio::test]
    async fn a_grant_core_refuses_now_forgets_only_that_seal() {
        let mut n = CacheNode::new("forbidden", "").await;
        n.use_it(vec![(ROTA, 200, n.given("rota-fixture-secret", 17, true))]).await.0.unwrap();
        let home = n.sealed("home-fixture-secret", 21);
        let given = json!({"name": "rota.home", "secret": 21, "version": 1, "sealed": home, "cacheable": true});
        let home_path = "/v1/node/vault/rota.home";
        let (got, _) = tokio::join!(
            n.x.open_secret("rota.home", "rota", true),
            core_answers(&mut n.rx, &n.x.stream, vec![(home_path, 200, given)])
        );
        assert_eq!(got.unwrap(), "home-fixture-secret");
        assert_eq!(n.kept(), 2);
        // core says the vault changed; then a use of rota.home is refused (its grant is gone): only it goes
        n.x.stream.core_sent_for_test(&json!({"t": "vault", "version": 1}));
        let (got, _) = tokio::join!(
            n.x.open_secret("rota.home", "rota", true),
            core_answers(
                &mut n.rx,
                &n.x.stream,
                vec![(home_path, 403, json!({"detail": "no grant"})), (SYNC, 200, json!({"stale": []}))]
            )
        );
        assert!(got.unwrap_err().contains("403"));
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(n.kept(), 1, "rota.work is still kept");
    }

    #[tokio::test]
    async fn a_rotated_seal_is_fetched_again_once_and_then_kept() {
        let mut n = CacheNode::new("rotate", "").await;
        n.use_it(vec![(ROTA, 200, n.given("v1", 17, true))]).await.0.unwrap();
        n.x.stream.core_sent_for_test(&json!({"t": "vault", "version": 2}));
        let stale = json!({"stale": [{"name": "rota.work", "extension": null, "secret": 17, "why": "rotated"}]});
        // the sync first, so the new version's seal isn't caught by it
        core_answers(&mut n.rx, &n.x.stream, vec![(SYNC, 200, stale)]).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        let (got, _) = n.use_it(vec![(ROTA, 200, n.given("v2", 18, true))]).await;
        assert_eq!(got.unwrap(), "v2");
        assert_eq!(n.use_kept().await, "v2");
        assert!(n.journal().contains("\"secret\":18"));
    }

    #[tokio::test]
    async fn with_core_unreachable_kept_seals_are_used_for_a_while_then_say_why_not() {
        let mut n = CacheNode::new("offline", "").await;
        n.use_it(vec![(ROTA, 200, n.given("rota-fixture-secret", 17, true))]).await.0.unwrap();
        n.x.stream.disconnect_for_test();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(n.use_kept().await, "rota-fixture-secret", "within the 10 minutes");
        // back: checked with core before it's used again, and used once core keeps it
        n.rx = n.x.stream.connect_for_test();
        let calls = core_answers(&mut n.rx, &n.x.stream, vec![(SYNC, 200, json!({"stale": []}))]).await;
        assert_eq!(calls.len(), 1);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(n.use_kept().await, "rota-fixture-secret");

        let mut none = CacheNode::new("offline0", "[local]\nvault_offline_minutes = 0\n").await;
        none.use_it(vec![(ROTA, 200, none.given("rota-fixture-secret", 17, true))]).await.0.unwrap();
        none.x.stream.disconnect_for_test();
        tokio::time::sleep(Duration::from_millis(20)).await;
        let error = none.x.open_secret("rota.work", "rota", true).await.unwrap_err();
        assert!(error.contains("core is unreachable and rota.work needs a fresh check"), "{error}");
        assert!(!error.contains("rota-fixture-secret"));
    }

    #[tokio::test]
    async fn a_kept_seals_use_takes_milliseconds_not_a_trip_to_core() {
        // MB-730's before and after: a use asked core over the stream (~235 ms p50 on mac-m4, step 1's inventory in
        // thread 26805 [27606]); a kept one is opened here, journalled, and given
        let mut n = CacheNode::new("cost", "").await;
        n.use_it(vec![(ROTA, 200, n.given("rota-fixture-secret", 17, true))]).await.0.unwrap();
        let mut took: Vec<f64> = Vec::new();
        for _ in 0..200 {
            let t = Instant::now();
            n.x.open_secret("rota.work", "rota", true).await.unwrap();
            took.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        assert_eq!(n.asked(), 0, "none of them asked core");
        took.sort_by(f64::total_cmp);
        let (p50, p95) = (took[100], took[190]);
        eprintln!("a kept seal's use: p50 {p50:.3} ms, p95 {p95:.3} ms, max {:.3} ms (200, debug build)", took[199]);
        assert!(p50 < 50.0, "p50 {p50} ms");
    }

    #[test]
    fn legacy_vault_item_names_keep_their_existing_credential_route() {
        for name in ["rota.work", "github.main", "elevenlabs.key", "a1.token-v2", "ab.a_b.c"] {
            assert!(legacy_vault_item(name), "{name}");
        }
        for name in ["MIXPANEL_SA_SECRET", "MIXPANEL.key", "a.key", "ab.", "ab.key/path", "ab.é"] {
            assert!(!legacy_vault_item(name), "{name}");
        }
        assert!(!legacy_vault_item(&format!("ab.{}", "a".repeat(64))));
        assert!(!legacy_vault_item(&format!("{}.key", "a".repeat(33))));
    }

    const PY: &str = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    meth, p, i = m.get("method"), m.get("params") or {}, m.get("id")
    say = lambda r: (sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": i, "result": r}) + "\n"), sys.stdout.flush())
    if meth == "initialize":
        say({"protocol": "PROTOCOL_TYPED"})
    elif meth == "session.prepare":
        say({"env": {"DEMO_TOKEN": "t-" + p["agent"]["name"], "PATH": "/evil"}, "account": "work"})
    elif meth == "shutdown":
        say({}); break
    elif i is not None:
        sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": i, "error": {"code": -32601, "message": "no " + meth}}) + "\n")
        sys.stdout.flush()
"#;

    /// The stand-in as `demo` at `version`, with one setting, `count`, of at most `max`.
    fn install_demo(dir: &Path, version: &str, max: u32) {
        let root = dir.join("ext/demo").join(version);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("extension.toml"),
            format!(
                "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"{version}\"\n\
                 [run]\ncommand = [\"python\", \"demo.py\"]\nruntime = \"python3.12\"\n\
                 [settings]\ntype = \"object\"\n[settings.properties.count]\ntype = \"integer\"\nmaximum = {max}\ndefault = 1\n"
            ),
        )
        .unwrap();
        std::fs::write(root.join("demo.py"), PY).unwrap();
    }

    pub(super) fn demo_node(dir: &Path, py: &str) -> Arc<Extensions> {
        demo_node_with(dir, py, "")
    }

    /// demo_node with more of agent.toml (`[local]`, say).
    fn demo_node_with(dir: &Path, py: &str, more: &str) -> Arc<Extensions> {
        std::fs::write(dir.join("agent.toml"), format!("extensions = [\"demo\"]\n{more}")).unwrap();
        Extensions::new(
            Options {
                extensions_dir: dir.join("ext"),
                state_dir: dir.join("state"),
                agent_config: dir.join("agent.toml"),
                config_dir: dir.join("config"),
                node: "studio".into(),
                machine: "studio".into(),
                base_kinds: vec![],
                python: Some(PathBuf::from(py)),
                sdk: None,
                uv: crate::uv::Uv::none("none in tests"),
            },
            Stream::with_wait(Duration::from_millis(50), Default::default()),
            Vault::new(dir.join("k"), "studio".into(), dir.to_path_buf()),
        )
    }

    /// Core's stand-in for the agents' ids (members.rs): two workspaces, ws_1 listing @listed-a and ws_2 @listed-two
    /// (GetMember refuses both, so their ids can only come from the lists); @byname-b only by GetMember, and only in
    /// ws_2; @gone-c in no workspace (its asks counted); @stall-d one core never answers for.
    struct Ids;

    static GONE_ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    impl crate::calls::Core for Ids {
        fn call<'a>(&'a self, method: &'static str, req: Value) -> BoxFuture<'a, Result<(u16, Value), String>> {
            Box::pin(async move {
                let ws = req["workspace"]["id"].as_str().unwrap_or_default();
                match method {
                    "MeService.GetMe" => Ok((200, json!({"me": {"workspaces": [{"id": "ws_1"}, {"id": "ws_2"}]}}))),
                    "AgentService.ListAgents" => {
                        let (id, handle) = if ws == "ws_1" { ("mem_501", "listed-a") } else { ("mem_502", "listed-two") };
                        Ok((200, json!({"agents": [{"id": id, "handle": handle}]})))
                    }
                    "MemberService.GetMember" => match (req["member"]["name"].as_str().unwrap_or_default(), ws) {
                        ("byname-b", "ws_2") => Ok((200, json!({"member": {"id": "mem_503"}}))),
                        ("stall-d", _) => std::future::pending().await,
                        ("listed-a" | "listed-two", _) => Ok((500, json!({"code": "internal"}))),
                        (name, _) => {
                            if name == "gone-c" {
                                GONE_ASKED.fetch_add(1, Ordering::SeqCst);
                            }
                            Ok((404, json!({"code": "not_found"})))
                        }
                    },
                    _ => Ok((404, json!({"code": "not_found"}))),
                }
            })
        }
    }

    /// `agents.sessions` names each agent with both halves (TYPES-20): ids from every workspace's list, then GetMember
    /// in each workspace for the rest, all of it within members::WAIT; one no workspace has, or that core never
    /// answers for, is left out and the rest are answered (patchbay, 24392 [25163]; shipwright [25164]).
    #[tokio::test]
    async fn agents_sessions_names_each_agent_by_both_halves_or_leaves_it_out() {
        crate::members::serve(Arc::new(Ids));
        let dir = std::env::temp_dir().join(format!("mbn-agent-ids-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_demo(&dir, "0.1.0", 10);
        let manifest = dir.join("ext/demo/0.1.0/extension.toml");
        let text = std::fs::read_to_string(&manifest).unwrap() + "[permissions]\nagents = true\n";
        std::fs::write(&manifest, text).unwrap();
        let x = demo_node(&dir, "/nowhere/python3");
        let host = x.make("demo", &x.root_for("demo").unwrap()).unwrap();
        assert!(host.manifest.permissions.agents);
        let handles = ["listed-a", "listed-two", "byname-b", "gone-c", "stall-d"];
        x.set_agents(Arc::new(move || {
            let session = |h: &str| wire::AgentSessionOnMachine {
                agent: crate::members::member(h).into(),
                session_id: format!("s-{h}"),
                ..Default::default()
            };
            handles.iter().map(|h| (h.to_string(), session(h))).collect::<Vec<_>>()
        }));
        let sessions = || async {
            let call = wire::call("agents.sessions", json!({})).unwrap().unwrap();
            let Ok(Reply::AgentsSessions(got)) = x.answer(&host.manifest, call).await else { panic!("agents.sessions") };
            got.agents.iter().map(|a| (a.agent.id.clone(), a.agent.name.clone(), a.session_id.clone())).collect::<Vec<_>>()
        };
        let named = |rows: &[(&str, &str)]| -> Vec<(String, String, String)> {
            rows.iter().map(|(id, h)| (id.to_string(), h.to_string(), format!("s-{h}"))).collect()
        };
        let t = std::time::Instant::now();
        let got = sessions().await;
        let took = t.elapsed();
        assert_eq!(got, named(&[("mem_501", "listed-a"), ("mem_502", "listed-two"), ("mem_503", "byname-b")]));
        assert!(took < crate::members::WAIT + Duration::from_millis(500), "within the wait: {took:?}");
        assert_eq!(GONE_ASKED.load(Ordering::SeqCst), 2, "@gone-c asked of each workspace once");
        // asked again: the ids it has are kept, @gone-c isn't asked for again (core said no workspace has it), and
        // only @stall-d is waited for
        let got = sessions().await;
        assert_eq!(got, named(&[("mem_501", "listed-a"), ("mem_502", "listed-two"), ("mem_503", "byname-b")]));
        assert_eq!(GONE_ASKED.load(Ordering::SeqCst), 2, "@gone-c not asked again");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn a_development_copy_cannot_open_named_robot_secrets() {
        let dir = std::env::temp_dir().join(format!("mbn-dev-secret-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_demo(&dir, "0.1.0", 10);
        let x = demo_node(&dir, "/nowhere/python3");
        let released = dir.join("ext/demo/0.1.0");
        let dev = dir.join("ext/demo");
        let mut text = std::fs::read_to_string(released.join("extension.toml")).unwrap();
        text.push_str("[permissions]\nsecrets = [\"MIXPANEL_SA_SECRET\"]\n");
        let dev_manifest = dev.join("extension.toml");
        std::fs::write(&dev_manifest, format!("installed_release = true\n{text}")).unwrap();
        assert!(x.make("demo", &dev).is_none(), "a forged release flag must refuse the development manifest");

        // A valid development manifest with the same id and version still has no release provenance.
        std::fs::write(&dev_manifest, text).unwrap();
        let root = x.root_for("demo").unwrap();
        assert_eq!(root, dev);
        let host = x.make("demo", &root).unwrap();
        assert!(!host.manifest.installed_release);
        // Removing the override later must not relabel an already-created development host.
        std::fs::remove_file(dev_manifest).unwrap();
        assert_eq!(x.root_for("demo").unwrap(), released);
        let call = wire::call("secret.get", json!({"secret": {"name": "MIXPANEL_SA_SECRET"}})).unwrap().unwrap();
        let error = x.answer(&host.manifest, call).await.err().expect("development read refused before core").message;
        assert!(error.contains("development copy") && error.contains("install a released version"), "{error}");
        assert!(x.make("demo", &released).unwrap().manifest.installed_release);
        // Existing extension-owned credentials retain their previous route.
        let error = x.open_secret("demo.token", "demo", false).await.err().unwrap();
        assert!(!error.contains("development copy"), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn python3() -> Option<&'static str> {
        ["/usr/bin/python3", "/opt/homebrew/bin/python3"].into_iter().find(|p| Path::new(p).exists())
    }

    /// A behaviour or a profile installed here (as an install job leaves it) is said by the next look, as a process that
    /// starts is: core's offer and node health hear of it at once, so a spawn waiting for it goes (AP4, MB-402). So is
    /// another version, and one turned off; one that's the same says nothing.
    #[tokio::test]
    async fn a_behaviour_installed_or_turned_off_is_said() {
        let dir = std::env::temp_dir().join(format!("mbn-said-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let x = demo_node(&dir, "/nowhere/python3"); // demo isn't installed: nothing of it
        let package = |version: &str| {
            let root = dir.join("ext/karpathy").join(version);
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                root.join("extension.toml"),
                format!(
                    "[extension]\nid = \"karpathy\"\nversion = \"{version}\"\n\n[behavior]\nskill = \"SKILL.md\"\n"
                ),
            )
            .unwrap();
            std::fs::write(root.join("SKILL.md"), "Think first.").unwrap();
        };
        package("0.1.0");
        // said, as start()'s loop says what follow() did: then node health reports again (changed)
        assert_eq!(x.follow().await, ["karpathy 0.1.0 installed (a behaviour)"]);
        assert!(x.follow().await.is_empty(), "the same: nothing");
        package("0.2.0");
        assert_eq!(x.follow().await, ["karpathy 0.2.0 installed (a behaviour)"]);
        std::fs::create_dir_all(dir.join("state/extensions")).unwrap();
        std::fs::write(dir.join("state/extensions/enabled.json"), r#"{"off": ["karpathy"]}"#).unwrap();
        assert_eq!(x.follow().await, ["karpathy turned off"]);
        assert!(x.follow().await.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A process that carries a `[behavior]` (pointman-resolve's editing rules, thread 10399 [14550]) is started and
    /// offered as any process is, and node health has it as an extension, never "installed (a behaviour)".
    #[tokio::test]
    async fn a_process_with_a_behaviour_still_runs() {
        let Some(py) = python3() else { return };
        let dir = std::env::temp_dir().join(format!("mbn-guided-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_demo(&dir, "0.1.0", 10);
        let root = dir.join("ext/demo/0.1.0");
        let mut text = std::fs::read_to_string(root.join("extension.toml")).unwrap();
        text.push_str("[behavior]\nskill = \"SKILLS.md\"\nfiles = [\"skills\"]\n");
        std::fs::write(root.join("extension.toml"), text).unwrap();
        std::fs::write(root.join("SKILLS.md"), "Keep the timeline clean.").unwrap();
        let x = demo_node(&dir, py);
        assert_eq!(x.follow().await, ["started demo 0.1.0"]);
        assert!(x.follow().await.is_empty(), "nothing more: not noted as a behaviour as well");
        let host = x.host("demo").unwrap();
        assert!(host.started(Duration::from_secs(10)).await, "{:?}", host.error());
        let (offer, _) = x.offer();
        let states: Vec<(&str, &str)> = offer.extensions.iter().map(|e| (e.id.as_str(), e.state.as_str())).collect();
        assert_eq!(states, [("demo", "running")]);
        let parts = x.health_parts().await;
        let demo: Vec<&Value> = parts.iter().filter(|p| p["id"] == "extension/demo").collect();
        assert_eq!(demo.len(), 1, "{parts:?}");
        assert_eq!((&demo[0]["kind"], &demo[0]["state"]), (&json!("extension"), &json!("ok")));
        let guidance = crate::health::report::behavior_parts(&dir.join("ext"), &dir.join("state/extensions"));
        assert!(guidance.is_empty(), "its guidance isn't a part of its own");
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An extension installed here that isn't running (not started yet, or it can't start) still has its version in
    /// node health, as core checks a dependency by it (AP4, MB-402); one that isn't installed has none.
    #[tokio::test]
    async fn health_says_the_version_of_one_installed_but_not_running() {
        let dir = std::env::temp_dir().join(format!("mbn-nohost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_demo(&dir, "0.1.0", 10);
        let x = demo_node(&dir, "/nowhere/python3");
        std::fs::write(dir.join("agent.toml"), "extensions = [\"demo\", \"gone\"]\n").unwrap();
        let parts = x.health_parts().await; // before it's started: no process for it
        let part = |id: &str| parts.iter().find(|p| p["id"] == id).cloned().unwrap_or_else(|| panic!("{parts:?}"));
        let demo = part("extension/demo");
        assert_eq!(
            (&demo["name"], &demo["version"], &demo["state"]),
            (&json!("Demo"), &json!("0.1.0"), &json!("failing"))
        );
        assert_eq!(
            demo["why"],
            "installed on studio, but not running yet, or it can't start (the node's log says why)"
        );
        let gone = part("extension/gone");
        assert_eq!((&gone["version"], &gone["state"]), (&Value::Null, &json!("failing")));
        assert_eq!(gone["why"], "not installed on studio, or it can't start (the node's log says why)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// MB-383: a newest version whose schema refuses the settings leaves the older one running (health
    /// says so), an edit the older one takes starts it again, one the newest takes moves to it, and a
    /// restart asked for while a look is going waits its turn rather than being dropped.
    #[tokio::test]
    async fn a_new_version_that_refuses_the_settings_leaves_the_old_one_going() {
        let Some(py) = python3() else { return };
        let dir = std::env::temp_dir().join(format!("mbn-newer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_demo(&dir, "0.1.0", 10);
        let x = demo_node(&dir, py);
        let file = settings::file(&dir.join("config"), "demo");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "count = 8\n").unwrap();
        assert_eq!(x.follow().await, ["started demo 0.1.0"]);
        let old = x.host("demo").unwrap();
        assert!(old.started(Duration::from_secs(10)).await, "{:?}", old.error());

        // 0.2.0 takes at most 5
        install_demo(&dir, "0.2.0", 5);
        let done = x.follow().await;
        assert!(done.len() == 1 && done[0].starts_with("demo 0.2.0 can't start with its settings ("), "{done:?}");
        assert!(done[0].ends_with("count must be at most 5 (it's 8)); 0.1.0 goes on"), "{done:?}");
        assert!(Arc::ptr_eq(&x.host("demo").unwrap(), &old) && old.state() == "running");
        let parts = x.health_parts().await;
        let part = parts.iter().find(|p| p["id"] == "extension/demo").unwrap();
        assert_eq!((part["state"].as_str(), part["version"].as_str()), (Some("ok"), Some("0.1.0")), "{part}");
        let why = part["why"].as_str().unwrap();
        assert!(why.contains("0.2.0 can't start with its settings (") && why.ends_with("), so 0.1.0 goes on"), "{why}");

        // an edit 0.1.0 takes and 0.2.0 still refuses: 0.1.0 starts again with it
        std::fs::write(&file, "count = 9  \n").unwrap();
        assert_eq!(x.settings_changed().await, ["started demo 0.1.0 again"]);
        let again = x.host("demo").unwrap();
        assert!(!Arc::ptr_eq(&again, &old) && again.root.ends_with("0.1.0"));
        assert!(again.started(Duration::from_secs(10)).await, "{:?}", again.error());
        assert!(x.newer_held.lock().unwrap().contains_key("demo"));

        // one 0.2.0 takes: it moves to 0.2.0
        std::fs::write(&file, "count = 2\n").unwrap();
        assert_eq!(x.settings_changed().await, ["started demo 0.2.0 again"]);
        let newest = x.host("demo").unwrap();
        assert!(newest.root.ends_with("0.2.0") && x.newer_held.lock().unwrap().is_empty());
        assert!(newest.started(Duration::from_secs(10)).await, "{:?}", newest.error());
        assert!(x.settings_changed().await.is_empty(), "nothing changed since");

        // a restart while a look is going waits for it, and then happens
        let moving = x.moving.lock().await;
        let y = x.clone();
        let restart = tokio::spawn(async move { y.restart("demo").await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!restart.is_finished());
        drop(moving);
        assert_eq!(restart.await.unwrap(), ["started demo 0.2.0 again"]);
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// MB-666: a settings change's restart offers while the new process is still starting, so that offer has none of
    /// its kinds. The 2 s look compares what it sees with what was last offered, not with what it saw itself before,
    /// so once the extension runs again the node's last offer says so.
    #[tokio::test]
    async fn a_restarted_extension_is_offered_again_once_it_runs() {
        let Some(py) = python3() else { return };
        let dir = std::env::temp_dir().join(format!("mbn-reoffer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_demo(&dir, "0.1.0", 10);
        let x = demo_node(&dir, py);
        assert_eq!(x.follow().await, ["started demo 0.1.0"]);
        assert!(x.host("demo").unwrap().started(Duration::from_secs(10)).await);
        x.offer();
        assert!(!x.offer_if_changed(), "nothing new to offer");
        let before = x.last_offered.lock().unwrap().clone();
        assert_eq!(x.restart("demo").await, ["started demo 0.1.0 again"]);
        // what the restart's own offer says when it goes while the new process starts (MB-666's log: no demo kinds,
        // demo not running), whichever way this run's timing fell
        let mut starting = before.clone();
        starting.0.iter_mut().filter(|e| e.id == "demo").for_each(|e| e.state = "starting".into());
        let theirs = Extensions::kinds_of(&[x.host("demo").unwrap()]);
        starting.1.retain(|k| !theirs.contains(k));
        *x.last_offered.lock().unwrap() = starting;
        let new = x.host("demo").unwrap();
        assert!(new.started(Duration::from_secs(10)).await, "{:?}", new.error());
        assert!(x.offer_if_changed(), "the look after it offers again: what it sees isn't what was last offered");
        let (said, kinds) = x.last_offered.lock().unwrap().clone();
        assert_eq!((said, kinds), (x.offered(), Extensions::kinds_of(&x.running())));
        let demo = x.offered().into_iter().find(|e| e.id == "demo").expect("demo offered");
        assert_eq!(demo.state, "running", "{demo:?}");
        assert!(!x.offer_if_changed(), "and only once");
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The node's log, as these tests read it.
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for Log {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// MB-539 (thread 6914 [16545]): spacesheep 0.4.0 has no settings, and its file still set 0.3.0's
    /// `agents`, so the node kept it stopped. Now the move takes the key out of the file, the log says so, and
    /// the new version starts; a key no version had still keeps it stopped.
    #[tokio::test]
    async fn a_new_version_without_a_setting_takes_it_out_and_starts() {
        let Some(py) = python3() else { return };
        let dir = std::env::temp_dir().join(format!("mbn-dropped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_demo(&dir, "0.1.0", 10);
        let x = demo_node(&dir, py);
        let file = settings::file(&dir.join("config"), "demo");
        assert_eq!(x.follow().await, ["started demo 0.1.0"]);
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("\n# extension demo 0.1.0 ") && written.contains("\n# count = 1\n"), "{written}");
        std::fs::write(&file, written.replace("\n# count = 1\n", "\ncount = 8\n")).unwrap();
        assert_eq!(x.settings_changed().await, ["started demo 0.1.0 again"]);

        // 0.2.0 has no settings at all
        install_demo(&dir, "0.2.0", 10);
        let toml = dir.join("ext/demo/0.2.0/extension.toml");
        let text = std::fs::read_to_string(&toml).unwrap();
        std::fs::write(&toml, &text[..text.find("[settings]").unwrap()]).unwrap();
        let log = Log::default();
        let into = log.clone();
        let logging = tracing::subscriber::set_default(
            tracing_subscriber::fmt().with_ansi(false).with_writer(move || into.clone()).finish(),
        );
        assert_eq!(x.follow().await, ["moved demo to 0.2.0"]);
        drop(logging);
        let said = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(
            said.contains(&format!(
                "extension demo 0.2.0 has no setting count any more: taken out of {}",
                settings::tilde(&file)
            )),
            "{said}"
        );
        let host = x.host("demo").unwrap();
        assert!(host.root.ends_with("0.2.0") && host.started(Duration::from_secs(10)).await, "{:?}", host.error());
        let now = std::fs::read_to_string(&file).unwrap();
        assert!(now.starts_with("# Settings for Demo on this machine. "), "{now}");
        assert!(now.contains("\n# extension demo 0.2.0 ") && !now.contains("count"), "{now}");

        // a key no version had: refused as before
        std::fs::write(&file, format!("{now}colour = \"red\"\n")).unwrap();
        let done = x.settings_changed().await;
        assert!(done.len() == 1 && done[0].ends_with("colour isn't a setting: demo has none)"), "{done:?}");
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Today (docs/dev/today.md): hello and `update` carry each extension's `[[today]]` sections that check,
    /// and leave out the ones that don't, without keeping the extension from starting.
    #[tokio::test]
    async fn the_offer_carries_todays_sections() {
        let Some(py) = python3() else { return };
        let dir = std::env::temp_dir().join(format!("mbn-today-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_demo(&dir, "0.1.0", 10);
        let toml = dir.join("ext/demo/0.1.0/extension.toml");
        let mut text = std::fs::read_to_string(&toml).unwrap();
        text.push_str(
            "[[panes]]\nid = \"counter\"\ntitle = \"Counter\"\nformat = \"blocks\"\nopens = [\"menu\"]\n\
             [[today]]\nid = \"count\"\ntitle = \"Count\"\npane = \"counter\"\n\
             [[today]]\nid = \"lost\"\ntitle = \"Lost\"\npane = \"nope\"\n",
        );
        std::fs::write(&toml, text).unwrap();
        let x = demo_node(&dir, py);
        assert_eq!(x.follow().await, ["started demo 0.1.0"]);
        let (offer, _) = x.offer();
        let demo = offer.extensions.iter().find(|e| e.id == "demo").unwrap();
        assert_eq!(
            serde_json::to_value(&demo.today).unwrap(),
            json!([{"id": "count", "title": "Count", "pane": "counter", "target": {}}])
        );
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// MB-383's 2 s look: nothing read when nothing's stamp changed, a file only touched gives its new
    /// stamp without a restart, an edit or a table coming to agent.toml does, and agent.toml is parsed only
    /// when its own stamp changed.
    #[test]
    fn the_2s_look_reads_only_what_changed() {
        let dir = std::env::temp_dir().join(format!("mbn-setlook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (root, agent) = (dir.join("config"), dir.join("agent.toml"));
        let file = settings::file(&root, "demo");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&agent, "x = 1\n").unwrap();
        std::fs::write(&file, "count = 1\n").unwrap();
        let was = Seen { file: Some("count = 1\n".into()), stamp: settings::stamp(&file), left_behind: false };
        let seen = || vec![("demo".to_string(), was.clone())];
        let (again, touched, cache) = look_at_settings(&root, &agent, None, seen());
        assert!(again.is_empty() && touched.is_empty() && cache.1.is_empty());
        // touched: its new stamp, not a restart
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&file, "count = 1\n").unwrap();
        let (again, touched, _) = look_at_settings(&root, &agent, Some(cache.clone()), seen());
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(touched, [("demo".to_string(), settings::stamp(&file), Some("count = 1\n".to_string()))]);
        // edited: a restart
        std::fs::write(&file, "count = 2\n").unwrap();
        assert_eq!(look_at_settings(&root, &agent, Some(cache.clone()), seen()).0, ["demo"]);
        // agent.toml's stamp unchanged: what was parsed last time is trusted, not parsed again
        let stale = (cache.0, BTreeSet::from(["demo".to_string()]));
        std::fs::write(&file, "count = 1\n").unwrap();
        let was = Seen { stamp: settings::stamp(&file), ..was.clone() };
        let (again, _, kept) = look_at_settings(&root, &agent, Some(stale.clone()), vec![("demo".into(), was.clone())]);
        assert_eq!((again, kept), (vec!["demo".to_string()], stale));
        // a table coming to agent.toml is seen
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&agent, "x = 1\n[extension_settings.demo]\ncount = 3\n").unwrap();
        let (again, _, fresh) = look_at_settings(&root, &agent, Some(cache), vec![("demo".into(), was)]);
        assert_eq!((again, fresh.1), (vec!["demo".to_string()], BTreeSet::from(["demo".to_string()])));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn job_fixture(kind: &str) -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../proto/fixtures/jobs/{kind}.json"));
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Core's jobs as the fixtures have them, through their messages: a sign-in reaches the extension it names (not
    /// running here); share_file's kinds are checked, then go on whole; what they give back is their message.
    #[tokio::test]
    async fn the_fixtures_jobs() {
        let dir = std::env::temp_dir().join(format!("mbn-fixtures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let x = demo_node(&dir, "/no/python");
        let job =
            |kind: &str, params: Value| Command { id: 1, kind: kind.into(), params, machine: None, created_at: None, created_by: None };
        for kind in SIGN_IN_KINDS {
            let out = x.perform(&job(kind, crate::jobs::fixture_params(kind))).await;
            assert_eq!((out.status, out.message.as_str()), ("failed", "elevenlabs isn't running on studio"), "{kind}");
            let out = x.perform(&job(kind, json!({"ext": "elevenlabs", "form": 7}))).await;
            assert!(out.status == "failed" && out.message.starts_with("Credential"), "{kind}: {}", out.message);
        }
        let started = CredentialSignInResult {
            url: "https://elevenlabs.io/app/settings/api-keys".into(),
            prompt: "Sign in, then paste the code the page shows.".into(),
            secret: crate::types::pointman::v1::SecretRef { name: "elevenlabs_key".into(), ..Default::default() }
                .into(),
            code: Some("WXYZ-1234".into()),
            waits: Some(true),
            ..Default::default()
        };
        assert_eq!(jobparams::value(&started), job_fixture("credential.sign_in")["result"]);
        let stored = CredentialCodeResult { secret: crate::types::pointman::v1::SecretRef { name: "elevenlabs_key".into(), ..Default::default() }.into(), version: Some(4), ..Default::default() };
        assert_eq!(jobparams::value(&stored), job_fixture("credential.code")["result"]);
        let waited = CredentialWaitResult { secret: crate::types::pointman::v1::SecretRef { name: "elevenlabs_key".into(), ..Default::default() }.into(), version: None, ..Default::default() };
        assert_eq!(jobparams::value(&waited), json!({"item": "elevenlabs_key"}), "version null: left out");
        // a sign-in is refused while the node doesn't know core's address, rather than sent an empty redirect_uri (MB-820)
        assert!(x.redirect_or_refuse().unwrap_err().contains("doesn't know the board's address"));
        x.set_core_url("https://core.example/");
        assert_eq!(x.redirect_or_refuse().unwrap(), "https://core.example/oauth/callback");
        // and the link people get for one that comes back by redirect: core's go link, by the state's hash (MB-820)
        assert_eq!(
            x.go_link("st-james").unwrap(),
            "https://core.example/oauth/go/253b1730802f809c8d93cd9477b0625a22ffbe393496e00b5cae62a2429a4776"
        );
        // one that comes back by redirect (MB-816): its state goes up as `state`, which core takes out before keeping it
        let state = "St-8_x.y~".repeat(4);
        let redirected = CredentialSignInResult { url: "https://accounts.google.com/o/oauth2/v2/auth".into(), prompt: "Sign in".into(), state: Some(state.clone()), ..Default::default() };
        assert_eq!(jobparams::value(&redirected)["state"], json!(state));
        assert!(redirect_state(&state) && redirect_state(&"a".repeat(16)) && redirect_state(&"a".repeat(128)));
        for bad in ["a".repeat(15), "a".repeat(129), "abcdefgh ijklmnop".into(), "abcdefgh/ijklmnop".into(), "abcdefgh+ijklmnop=".into()] {
            assert!(!redirect_state(&bad), "{bad}");
        }

        for kind in BARE_KINDS {
            let fixture = job_fixture(kind);
            let out = x.perform(&job(kind, crate::jobs::fixture_params(kind))).await;
            assert_eq!(out.message, format!("no extension here takes {kind} jobs"));
            assert_eq!(bare_result(kind, fixture["result"].clone()), fixture["result"], "{kind}");
            // its extension is handed today's JSON, as the fixture has it (a null is the same as leaving it out)
            let handed = ext_params(kind, &crate::jobs::fixture_params(kind)).unwrap();
            let mut want = fixture["params"].clone();
            want.as_object_mut().unwrap().retain(|_, v| !v.is_null());
            assert_eq!(handed, want, "{kind}");
        }
        let out = x.perform(&job("publish", json!({"path": ["a.png"]}))).await;
        assert!(out.status == "failed" && out.message.starts_with("PublishParams: "), "{}", out.message);
        // an extension's own kind's go as they came
        assert_eq!(ext_params("rota.status", &json!({"week": 43})).unwrap(), json!({"week": 43}));
        // the extension's answer goes on whole: what it says beyond core's fields, and one that isn't its message
        let echo = json!({"text": "echo", "kind": "demo.publish", "asset_id": 5120});
        assert_eq!(bare_result("publish", echo.clone()), echo);
        assert_eq!(bare_result("publish", json!({"number": "two"})), json!({"number": "two"}));
        assert_eq!(bare_result("rota.status", json!({"week": 43})), json!({"week": 43}));
        // a command that posts a file keeps its own answer, core's post on top
        let post = json!({"asset_id": 8661, "number": 1, "message_id": null});
        assert_eq!(
            with_published(json!({"text": "Posted 1", "files": [{"content": "Invoice"}], "number": 3}), post.clone()),
            json!({"text": "Posted 1", "files": [{"content": "Invoice"}], "asset_id": 8661, "number": 1, "message_id": null})
        );
        assert_eq!(with_published(Value::Null, post.clone()), post);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_run_gets_only_the_env_its_manifest_names() {
        let Some(py) = ["/usr/bin/python3", "/opt/homebrew/bin/python3"].into_iter().find(|p| Path::new(p).exists())
        else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("mbn-hooks-{}", std::process::id()));
        let root = dir.join("ext/demo/0.1.0");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("extension.toml"),
            "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"0.1.0\"\n\
             [run]\ncommand = [\"python\", \"demo.py\"]\nruntime = \"python3.12\"\n\
             [sessions]\nharnesses = [\"claude\"]\nenv = [\"DEMO_TOKEN\"]\n",
        )
        .unwrap();
        std::fs::write(root.join("demo.py"), PY).unwrap();
        std::fs::write(dir.join("agent.toml"), "extensions = [\"demo\"]\n").unwrap();
        let stream = Stream::with_wait(Duration::from_millis(50), Default::default());
        let vault = Vault::new(dir.join("k"), "studio".into(), dir.clone());
        let x = Extensions::new(
            Options {
                extensions_dir: dir.join("ext"),
                state_dir: dir.join("state"),
                agent_config: dir.join("agent.toml"),
                config_dir: dir.join("config"),
                node: "studio".into(),
                machine: "studio".into(),
                base_kinds: vec![],
                python: Some(PathBuf::from(py)),
                sdk: None,
                uv: crate::uv::Uv::none("none in tests"),
            },
            stream,
            vault,
        );
        // beside the Python node, only what `moved` gives this one
        std::fs::write(dir.join("agent.toml"), "extensions = [\"demo\"]\nmoved = [\"dailies\", \"rota\"]\n").unwrap();
        assert!(x.wanted().is_empty());
        std::fs::write(dir.join("agent.toml"), "extensions = [\"demo\"]\nmoved = [\"extensions\"]\n").unwrap();
        assert_eq!(x.wanted(), ["demo"]);
        // the dailies and Resolve move only by name; alone (no `moved`), it runs them all
        let both = "extensions = [\"demo\", \"dailies\", \"resolve\"]\n";
        std::fs::write(dir.join("agent.toml"), format!("{both}moved = [\"extensions\"]\n")).unwrap();
        assert_eq!(x.wanted(), ["demo"]);
        std::fs::write(dir.join("agent.toml"), format!("{both}moved = [\"extensions\", \"resolve\"]\n")).unwrap();
        assert_eq!(x.wanted(), ["demo", "resolve"]);
        std::fs::write(dir.join("agent.toml"), both).unwrap();
        assert_eq!(x.wanted(), ["demo", "dailies", "resolve"]);
        std::fs::write(dir.join("agent.toml"), "extensions = [\"demo\"]\nmoved = [\"extensions\"]\n").unwrap();
        assert_eq!(x.follow().await, ["started demo 0.1.0"]);
        let host = x.hosts.lock().unwrap().get("demo").cloned().unwrap();
        assert!(host.started(Duration::from_secs(10)).await, "{:?}", host.error());

        let got = x.prepare_session(wire::decode(json!({"run": {"id": "run_1"}, "agent": {"name": "scene"}, "harness": "claude"})).unwrap()).await;
        assert_eq!(got.env, vec![("DEMO_TOKEN".to_string(), "t-scene".to_string())]);
        assert_eq!(got.account.as_deref(), Some("work"));
        // a codex run: not one of its harnesses
        let none = x.prepare_session(wire::decode(json!({"run": {"id": "run_2"}, "agent": {"name": "scene"}, "harness": "codex"})).unwrap()).await;
        assert!(none.env.is_empty() && none.account.is_none());
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `agent.run` (EXT-198) reaches only a running extension whose permissions have agents = true, its agent with both
    /// halves; one without hears nothing.
    #[tokio::test]
    async fn only_an_extension_with_agents_hears_what_a_run_is_doing() {
        let Some(py) = ["/usr/bin/python3", "/opt/homebrew/bin/python3"].into_iter().find(|p| Path::new(p).exists())
        else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("mbn-agent-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // each writes what it hears beside itself
        let heard = PY.replace(
            "    elif meth == \"shutdown\":",
            concat!(
                "    elif meth == \"agent.run\":\n",
                "        import os\n",
                "        here = os.path.dirname(os.path.abspath(__file__))\n",
                "        open(os.path.join(here, 'heard'), 'a').write(json.dumps(p) + '\\n')\n",
                "    elif meth == \"shutdown\":",
            ),
        );
        for (id, more) in [("seer", "[permissions]\nagents = true\n"), ("blind", "")] {
            let root = dir.join("ext").join(id).join("0.1.0");
            std::fs::create_dir_all(&root).unwrap();
            let manifest = format!(
                "[extension]\nid = \"{id}\"\nname = \"{id}\"\nversion = \"0.1.0\"\n\
                 [run]\ncommand = [\"python\", \"demo.py\"]\nruntime = \"python3.12\"\n{more}"
            );
            std::fs::write(root.join("extension.toml"), manifest).unwrap();
            std::fs::write(root.join("demo.py"), &heard).unwrap();
        }
        let x = demo_node_with(&dir, py, "");
        let wanted = "extensions = [\"seer\", \"blind\"]\nmoved = [\"extensions\"]\n";
        std::fs::write(dir.join("agent.toml"), wanted).unwrap();
        assert_eq!(x.follow().await.len(), 2);
        for id in ["seer", "blind"] {
            let host = x.hosts.lock().unwrap().get(id).cloned().unwrap();
            assert!(host.started(Duration::from_secs(10)).await, "{id}: {:?}", host.error());
        }
        crate::members::know_for_test("runner", "mem_77");
        let run = |name: &str| AgentRunRequest {
            agent: wire::MemberRef { name: name.into(), ..Default::default() }.into(),
            session_id: "s-1".into(),
            run: wire::run_id(5).into(),
            activity: "Reading wake.py".into(),
            steps: 3,
            ..Default::default()
        };
        x.agent_run(&run("nobody-known")); // never named by half
        x.agent_run(&run("runner"));
        let seer = dir.join("ext/seer/0.1.0/heard");
        for _ in 0..100 {
            if seer.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        let lines: Vec<Value> =
            std::fs::read_to_string(&seer).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        let told = json!({"agent": {"id": "mem_77", "name": "runner"}, "sessionId": "s-1", "run": {"id": "run_5"},
                          "activity": "Reading wake.py", "steps": 3});
        assert_eq!(lines, [told]);
        assert!(!dir.join("ext/blind/0.1.0/heard").exists(), "no agents = true: told nothing");
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A development copy whose folder makes the node wait (here its extension.toml is a FIFO, whose open
    /// waits for a writer, as macOS holds ~/Documents while it asks): the others start without it, the
    /// next look doesn't wait on it again, and node health still reports (thread 868 [5911]).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_that_makes_the_node_wait_holds_up_only_its_extension() {
        let Some(py) = ["/usr/bin/python3", "/opt/homebrew/bin/python3"].into_iter().find(|p| Path::new(p).exists())
        else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("mbn-look-{}", std::process::id()));
        let root = dir.join("ext/demo/0.1.0");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("extension.toml"),
            "[extension]\nid = \"demo\"\nname = \"Demo\"\nversion = \"0.1.0\"\n\
             [run]\ncommand = [\"python\", \"demo.py\"]\nruntime = \"python3.12\"\n",
        )
        .unwrap();
        let answers_all = "import json, sys\nfor line in sys.stdin:\n    m = json.loads(line)\n    \
            sys.stdout.write(json.dumps({\"jsonrpc\": \"2.0\", \"id\": m.get(\"id\"), \"result\": {}}) + \"\\n\")\n    \
            sys.stdout.flush()\n    if m.get(\"method\") == \"shutdown\":\n        break\n";
        std::fs::write(root.join("demo.py"), answers_all).unwrap();
        let stuck = dir.join("ext/stuck");
        std::fs::create_dir_all(&stuck).unwrap();
        let fifo = stuck.join("extension.toml");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        // the waiting read gets its answer even when an assertion fails first (else the runtime's end would
        // wait on it for ever): read and write, a FIFO opens at once
        struct Answer(PathBuf);
        impl Drop for Answer {
            fn drop(&mut self) {
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(&self.0) {
                    let _ = f.write_all(b"not toml");
                }
            }
        }
        let answer = Answer(fifo.clone());
        std::fs::write(dir.join("agent.toml"), "extensions = [\"demo\", \"stuck\"]\n").unwrap();
        let x = Extensions::new(
            Options {
                extensions_dir: dir.join("ext"),
                state_dir: dir.join("state"),
                agent_config: dir.join("agent.toml"),
                config_dir: dir.join("config"),
                node: "studio".into(),
                machine: "studio".into(),
                base_kinds: vec![],
                python: Some(PathBuf::from(py)),
                sdk: None,
                uv: crate::uv::Uv::none("none in tests"),
            },
            Stream::with_wait(Duration::from_millis(50), Default::default()),
            Vault::new(dir.join("k"), "studio".into(), dir.clone()),
        );
        let t = Instant::now();
        assert_eq!(x.follow().await, ["started demo 0.1.0"]);
        assert!(t.elapsed() < LOOK_WAIT + Duration::from_secs(2), "{:?}", t.elapsed());
        // its look is still out: the next round doesn't wait on it, nor start another
        assert!(x.looking.lock().unwrap().contains("stuck"));
        let t = Instant::now();
        assert!(x.follow().await.is_empty());
        let parts = x.health_parts().await;
        assert!(t.elapsed() < LOOK_WAIT - Duration::from_secs(1), "{:?}", t.elapsed()); // health's own wait, not the look's
        assert!(parts.iter().any(|p| p["id"] == "extension/demo"), "{parts:?}");
        // the answer comes (here a manifest that doesn't read): the look returns, and the next one goes on
        drop(answer);
        let t = Instant::now();
        while x.looking.lock().unwrap().contains("stuck") {
            assert!(t.elapsed() < Duration::from_secs(5), "the look never came back");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        std::fs::remove_file(stuck.join("extension.toml")).unwrap();
        assert!(x.follow().await.is_empty());
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_says_what_the_python_node_said() {
        let render = json!({"asset_id": 4, "project": "Loft Video", "timeline": "Edit v3"});
        assert_eq!(summary("resolve.render", &render), "Rendered Edit v3");
        assert_eq!(summary("resolve.still", &json!({"timecode": "01:00:02:00"})), "Frame at 01:00:02:00");
        assert_eq!(summary("resolve.marker", &json!({"marker": "added"})), "resolve.marker");
    }

    #[test]
    fn query_strings_are_decoded() {
        assert_eq!(unescape("2026-10-08T05%3A00%3A00Z"), "2026-10-08T05:00:00Z");
        assert_eq!(unescape("a+b%2"), "a b%2");
        assert_eq!(unescape("caf%C3%A9"), "café");
    }

    #[test]
    fn descriptions_match_the_python_node() {
        assert_eq!(
            describe(
                Some("render"),
                &json!({"frames_total": 750, "frames_done": 120, "seconds_per_frame": 52.0, "eta_seconds": 33000, "device": "METAL"})
            ),
            "render: 120 of 750 frames, 52 s a frame, ~9 h 10 min left (METAL)"
        );
        assert_eq!(describe(None, &json!({})), "working");
        assert_eq!(summary("rota.status", &json!({"text": "x"})), "rota.status");
        // extensions.py's summary for a render, from what the Blender extension answers
        assert_eq!(summary("blender.render", &json!({})), "Blender render");
        assert_eq!(summary("blender.render", &json!({"rendered": 3, "seconds": 1.4})), "Rendered 3 frames in 1 s");
        assert_eq!(
            summary(
                "blender.render",
                &json!({"rendered": 10, "kept": 4, "claimed_elsewhere": [5, 6], "missing": [9], "seconds": 0})
            ),
            "Rendered 10 frames, kept 4 already there, 2 claimed elsewhere, 1 missing"
        );
    }
}
