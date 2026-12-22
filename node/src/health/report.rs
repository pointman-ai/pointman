//! Node health from the Rust node itself (MB-350; health.py's `Health`, for when the Python node is
//! gone): what this machine runs and what each part needs, reported to core (`POST /v1/node/health`)
//! hourly, on a `health.check` job, after a fix, and when an extension or its credentials change; and
//! the fixes asked from the apps (`health.fix`, {part, action}).
//!
//! - **Parts:** `node` (this pointman-node: core's build for its platform, or another), its resident sessions, the
//!   coding harnesses (harnesses.rs), the extensions and what each reports under itself
//!   (extensions/mod.rs), the behaviours, and the MCP servers and connectors (mcp.rs).
//! - **Fixes** never run a command from core: the node knows how. Updating and restarting are core's to ask for
//!   (James, thread 649 [12181]: no allowlist); a sign-in only makes a link or says how.
//! - **Keeping up to date** (MB-52; James, 2255 [2902]): while the workspace keeps nodes up to date, what's
//!   behind is updated without anyone asking while nothing is going on, the node itself last; and the node only
//!   when it runs a build core gave it, so one installed by hand from a branch stays until a person taps Update.
//! - **An app's own node** (`in_app`) is updated by swapping in the whole new Pointman app (appswap.rs), offered when
//!   GitHub has a newer build and done when asked; keeping up to date leaves it to the app's in-app updates. A
//!   Pointman that runs on from the app swapped out needs a restart, which quits it as ⌘Q does and opens the new one
//!   (MB-628).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Notify;
use tracing::{info, warn};

use super::appswap::{self, AppSwap};
use super::common::{self, short, Env, Fixed, Part, ACTIONS};
use super::{accounts, harnesses, mcp, NODE_PART, SESSIONS_PART};
use crate::extensions::Extensions;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::stream::Stream;
use crate::types::pointman::v1::{health, HealthCheckParams, HealthFixParams};

pub const KINDS: [&str; 2] = ["health.check", "health.fix"];
/// A full check (it starts every stdio MCP server once).
const EVERY: Duration = Duration::from_secs(3600);
/// The first, once the extensions have had a moment to start.
const FIRST: Duration = Duration::from_secs(20);
/// A part whose update failed is tried again a day later.
const RETRY_UPDATE: Duration = Duration::from_secs(86_400);
/// The longest a fix waits for the machine to be idle.
const WAIT_IDLE: Duration = Duration::from_secs(3600);

pub fn is_health_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// What a fix gives back (a form, a link, a version), as HealthFixResult (read as a job's result is).
fn fix_result(result: Option<Value>) -> Result<Option<Value>, String> {
    let Some(result) = result else { return Ok(None) };
    Ok(jobparams::result_pb("health.fix", &result)?.map(|r| jobparams::result_value(&r)))
}

/// A fix's action as the fixes name it (ACTION_AUTH is auth); "" for none.
fn action_word(action: Option<health::Action>) -> &'static str {
    match action {
        Some(health::Action::ACTION_UPDATE) => "update",
        Some(health::Action::ACTION_AUTH) => "auth",
        Some(health::Action::ACTION_RESTART) => "restart",
        Some(health::Action::ACTION_CHECK) => "check",
        _ => "",
    }
}

pub struct Options {
    pub machine: String,
    pub stream: Arc<Stream>,
    pub sessions: Arc<crate::sessions::Sessions>,
    pub extensions: Option<Arc<Extensions>>,
    pub runs: Arc<crate::runs::Runs>,
    /// By handle: the profile a wake asked for, if this node lacks it (the waker's).
    pub missing_profiles: Arc<Mutex<BTreeMap<String, String>>>,
    pub extensions_dir: PathBuf,
    /// The extensions' state folder, whose `enabled.json` says which are turned off.
    pub extension_state: PathBuf,
    /// Refused releases whose automatic upgrade failed, by extension id with version and reason.
    pub startup_upgrade_failures: Arc<Mutex<BTreeMap<String, (String, String)>>>,
    /// health.json here: the builds of this node core gave it.
    pub state_dir: PathBuf,
    pub wake_toml: PathBuf,
    pub claude: Option<PathBuf>,
    /// Where the harnesses, brew and npm are found, and nowhere else (tests: no real claude runs).
    pub tools: Option<PathBuf>,
    pub claude_json: PathBuf,
    /// Codex's config.toml and Gemini's settings.json, whose MCP servers are parts too (tests: a scratch folder's, never
    /// the machine's own, MB-710).
    pub codex_config: PathBuf,
    pub gemini_settings: PathBuf,
    /// Core's address and the node's token, to fetch core's build of the node for an update.
    pub server: String,
    pub token: String,
    /// This program, as it started (an update replaces the file).
    pub exe: PathBuf,
    /// Claude Code's MCP logs (claude_logs.rs): whether channels work on this machine's login.
    pub claude_logs: PathBuf,
    /// The sessions this node started on another account than the machine's own login (rota's), by session
    /// id: their channel logs say nothing of this login's org.
    pub other_accounts: Option<OtherAccounts>,
    /// The workspace's MCP servers on this machine, one part each (mcp_records.rs): `mcp-server/<name>`.
    pub workspace_mcp: Option<WorkspaceMcp>,
    /// fseventsd's watch, on a Mac (fseventsd.rs): part `fseventsd`, from its last reading.
    pub fseventsd: Option<Arc<super::fseventsd::Watch>>,
    /// The disk home is on (disk.rs): part `disk`, from its last reading.
    pub disk: Option<Arc<super::disk::Watch>>,
    /// Folders that haven't answered a read (guarded.rs, MB-612): part `folders` while any is out.
    pub folders: Option<Arc<crate::guarded::Watch>>,
    /// node.toml's [keep_awake], followed (awake/): part `node/awake` while its mode isn't off.
    pub awake: Option<Arc<crate::awake::Keeper>>,
    /// The iroh endpoint's home relay (irohpaths.rs, VOICE-22): part `node/relay` once core lists relays.
    pub relay: Option<Arc<crate::irohpaths::RelayWatch>>,
}

/// [`Options::other_accounts`]: the waker's.
pub type OtherAccounts = Arc<dyn Fn() -> std::collections::HashSet<String> + Send + Sync>;

/// [`Options::workspace_mcp`]: their parts, read off the runtime (it reads node-allow.toml and opens secrets).
pub type WorkspaceMcp = Arc<dyn Fn() -> Vec<Part> + Send + Sync>;

/// Part `linger`, for a node systemd runs on Linux (MB-1189): with lingering off, it stops when its user's last
/// session ends. None elsewhere.
fn linger_part(runner: &dyn common::Runner) -> Option<Part> {
    #[cfg(target_os = "linux")]
    if super::supervised() {
        // SAFETY: getuid has no preconditions and can't fail
        let uid = unsafe { libc::getuid() };
        let user = std::env::var("USER").unwrap_or_else(|_| uid.to_string());
        return super::linger::part(runner, uid, &user, super::linger::nixos());
    }
    let _ = runner;
    None
}

/// What the last check found of the machine's own login, for its records (accounts.rs).
#[derive(Default, Clone)]
pub struct AccountsSeen {
    pub login: Option<accounts::Login>,
    pub heard: Option<crate::claude_logs::Evidence>,
}

/// What core said in its answer to the last report.
#[derive(Default, Clone, PartialEq)]
struct CoreSays {
    /// Its build of pointman-node for this platform: (SHA-256, commit).
    binary: Option<(String, String)>,
    /// false when core turns keeping up to date off for this node
    keep_up_to_date: bool,
}

pub struct Health {
    o: Options,
    now: Notify,
    checking: tokio::sync::Mutex<()>,
    core: Mutex<CoreSays>,
    tried: Mutex<HashMap<String, Instant>>,
    own_sha: OnceLock<Option<String>>,
    runner: Arc<dyn common::Runner>,
    registry: Arc<common::Registry>,
    unheard: AtomicBool,
    accounts: Mutex<AccountsSeen>,
    /// The app this node runs from, exactly when it's an app's own node (`in_app`): its updates (appswap.rs).
    swap: Option<Arc<AppSwap>>,
}

/// This machine as core names its node builds: aarch64-macos, x86_64-linux, …
fn platform_name() -> Option<String> {
    let arch = match std::env::consts::ARCH {
        a @ ("aarch64" | "x86_64") => a,
        _ => return None,
    };
    let os = match std::env::consts::OS {
        o @ ("macos" | "linux") => o,
        _ => return None,
    };
    Some(format!("{arch}-{os}"))
}

/// The newest channel log of a session on this machine's own login (claude_logs.rs), when its org decides
/// whether channels work (a file read: call it off the runtime's threads).
fn channels_heard(
    logs: &Path,
    login: Option<&accounts::Login>,
    other: Option<OtherAccounts>,
) -> Option<crate::claude_logs::Evidence> {
    login.filter(|l| l.logged_in && l.org_decides())?;
    let other = other.map(|f| f()).unwrap_or_default();
    let skip = |e: &crate::claude_logs::Evidence| e.session_id.as_ref().is_some_and(|s| other.contains(s));
    crate::claude_logs::newest_channel_heard(logs, accounts::evidence_since(), accounts::EVIDENCE_FILES, &skip)
}

fn sha256_file(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| format!("{:x}", Sha256::digest(&b)))
}

fn short7(s: &str) -> &str {
    &s[..s.len().min(7)]
}

impl Health {
    pub fn new(o: Options) -> Arc<Health> {
        let world = Arc::new(appswap::System::default());
        Health::with(o, Arc::new(common::System), Arc::new(common::Registry::web()), world)
    }

    pub fn with(
        o: Options,
        runner: Arc<dyn common::Runner>,
        registry: Arc<common::Registry>,
        world: Arc<dyn appswap::World>,
    ) -> Arc<Health> {
        let swap = AppSwap::of(&o.exe, world).map(Arc::new);
        Arc::new(Health {
            o,
            now: Notify::new(),
            checking: tokio::sync::Mutex::new(()),
            core: Mutex::new(CoreSays { binary: None, keep_up_to_date: true }),
            tried: Mutex::default(),
            own_sha: OnceLock::new(),
            runner,
            registry,
            unheard: AtomicBool::new(false),
            accounts: Mutex::default(),
            swap,
        })
    }

    /// Check and report again soon.
    pub fn kick(&self) {
        self.now.notify_one();
    }

    /// The hourly check, and the one after a change.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            me.hash_self().await;
            tokio::select! {
                _ = tokio::time::sleep(FIRST) => {}
                _ = me.now.notified() => {}
            }
            loop {
                let parts = me.report().await;
                if !me.keep_current(&parts).await.is_empty() {
                    me.report().await; // what it's like now
                }
                tokio::select! {
                    _ = tokio::time::sleep(EVERY) => {}
                    _ = me.now.notified() => {}
                }
            }
        });
        // a harness installed or removed here (`pm add`, or a spawn's or wake's: harnesses.rs): reported again
        let (me, mut installs) = (self.clone(), crate::harnesses::watch_installs());
        tokio::spawn(async move {
            while installs.changed().await.is_ok() {
                tokio::time::sleep(Duration::from_secs(2)).await;
                me.kick();
            }
        });
        if let Some(x) = &self.o.extensions {
            let (me, changed) = (self.clone(), x.changed());
            tokio::spawn(async move {
                loop {
                    changed.notified().await;
                    tokio::time::sleep(Duration::from_secs(2)).await; // several changes, one report
                    me.kick();
                }
            });
        }
    }

    /// This program's SHA-256, worked out once (it's megabytes), to compare with core's build.
    async fn hash_self(&self) {
        if self.own_sha.get().is_none() {
            let exe = self.o.exe.clone();
            let sha = tokio::task::spawn_blocking(move || sha256_file(&exe)).await.unwrap_or(None);
            let _ = self.own_sha.set(sha);
        }
    }

    /// The agents' folders, from wake.toml (a file read: call it off the runtime's threads).
    fn agent_folders(&self) -> impl FnOnce() -> Vec<PathBuf> + Send + 'static {
        let wake = self.o.wake_toml.clone();
        move || {
            crate::cli::setup::load_wake(&wake, &crate::config::home())
                .map(|w| w.agents.into_iter().map(|a| a.dir).collect())
                .unwrap_or_default()
        }
    }

    fn env(&self) -> Env {
        let home = crate::config::home();
        let (h, tools) = (home.clone(), self.o.tools.clone());
        let claude = match &self.o.tools {
            Some(t) => Some(t.join("claude")).filter(|p| p.exists()),
            None => self.o.claude.clone().or_else(crate::wakes::find_claude),
        };
        Env {
            machine: self.o.machine.clone(),
            claude,
            cli: Arc::new(move |n: &str| match &tools {
                Some(t) => Some(t.join(n)).filter(|p| p.exists()),
                // a harness as wakes find it, the node's own copy too (harnesses.rs)
                None if crate::harnesses::named(n).is_some() => crate::harnesses::Search::here(None).find(n),
                None => common::find_cli(n, &h),
            }),
            claude_json: self.o.claude_json.clone(),
            codex_config: self.o.codex_config.clone(),
            gemini_settings: self.o.gemini_settings.clone(),
            folders: vec![], // agent_folders(), off the runtime's threads
            runner: self.runner.clone(),
            registry: self.registry.clone(),
            harnesses: match &self.o.tools {
                Some(t) => crate::harnesses::Search::only(t.clone(), None),
                None => crate::harnesses::Search::here(None),
            },
            home,
        }
    }

    // ------------------------------------------------------------ checking

    /// Every part this machine runs now, each once; `asked` for a check someone asked for (a `health.check` job:
    /// `pointman upgrade --nodes`, the apps' Check), which reads what it would keep afresh.
    pub async fn check(&self, asked: bool) -> Vec<Value> {
        let _one = self.checking.lock().await;
        if let Some(s) = self.swap.clone() {
            // GitHub's newest Pointman, hourly or when asked (MB-628: "up to date" two minutes after a publish,
            // thread 649 [19666]), and whether a Pointman runs on from an app swapped out
            let kept = if asked { Duration::ZERO } else { appswap::FEED_KEPT };
            let _ = tokio::task::spawn_blocking(move || {
                s.refresh(kept);
                s.look();
            })
            .await;
        }
        let mut out = vec![self.node_part().value()];
        let own = super::parts(&self.o.sessions).await;
        out.extend(
            own.parts
                .iter()
                .filter(|p| p.id == SESSIONS_PART)
                .map(|p| crate::socketwire::answer(p, &super::PART_NULLS).to_value()),
        );
        out.extend(self.o.fseventsd.as_ref().and_then(|w| w.part()).map(|p| p.value()));
        out.extend(self.o.disk.as_ref().and_then(|w| w.part()).map(|p| p.value()));
        out.extend(self.o.folders.as_ref().and_then(|w| w.part()).map(|p| p.value()));
        out.extend(self.o.awake.as_ref().and_then(|k| k.part()).map(|p| p.value()));
        out.extend(self.o.relay.as_ref().and_then(|r| r.part()).map(|p| p.value()));
        // every file read off the runtime's threads (a stalled read, as in sandboxd's hang on 8 Oct, then
        // holds up only this check)
        let (mut env, folders) = (self.env(), self.agent_folders());
        let (dir, state) = (self.o.extensions_dir.clone(), self.o.extension_state.clone());
        let startup_failures = self.o.startup_upgrade_failures.lock().unwrap().clone();
        let (logs, other) = (self.o.claude_logs.clone(), self.o.other_accounts.clone());
        let (profiles, machine) = (self.o.missing_profiles.lock().unwrap().clone(), self.o.machine.clone());
        let workspace = self.o.workspace_mcp.clone();
        let (harnesses, behaviors, servers, seen, linger) = tokio::task::spawn_blocking(move || {
            env.folders = folders();
            let mut behaviors = startup_upgrade_parts(&dir, &state, startup_failures);
            behaviors.extend(behavior_parts(&dir, &state));
            behaviors.extend(profile_parts(&dir, &state, &machine, &profiles));
            let (harnesses, login) = harnesses::parts_and_login(&env);
            let seen = AccountsSeen { heard: channels_heard(&logs, login.as_ref(), other), login };
            let mut servers = mcp::parts(&env);
            servers.extend(workspace.map(|w| w()).unwrap_or_default());
            // lingering, for a node systemd runs on Linux (MB-1189): off, it stops when its user's sessions end
            let linger = linger_part(&*env.runner);
            (harnesses, behaviors, servers, seen, linger)
        })
        .await
        .unwrap_or_default();
        out.extend(harnesses.iter().map(Part::value));
        let account = accounts::default_part(seen.login.as_ref(), seen.heard.as_ref(), &self.o.machine);
        out.extend(account.map(|p| p.value()));
        *self.accounts.lock().unwrap() = seen;
        out.extend(behaviors.iter().map(Part::value));
        out.extend(linger.map(|p| p.value()));
        if let Some(x) = &self.o.extensions {
            out.extend(x.health_parts().await);
        }
        out.extend(servers.iter().map(Part::value));
        // core refuses a report that names a part twice
        let mut seen = BTreeSet::new();
        out.retain(|p| seen.insert(p["id"].as_str().unwrap_or_default().to_string()));
        out
    }

    /// What the last check found of the machine's own login (accounts.rs's records come from it).
    pub fn accounts_seen(&self) -> AccountsSeen {
        self.accounts.lock().unwrap().clone()
    }

    /// `node`: this pointman-node, and whether it's the build core has for this platform; an app's own node, whether
    /// GitHub has a newer Pointman.
    fn node_part(&self) -> Part {
        let pkg = env!("CARGO_PKG_VERSION");
        let mut p = Part::new("node", "node").name("pointman-node");
        p.platform = Some(crate::cli::extensions::build());
        let core = self.core.lock().unwrap().binary.clone();
        let mine = self.own_sha.get().cloned().flatten();
        let p = match (core, mine) {
            (Some((sha, commit)), Some(m)) if sha == m => {
                self.remember(&m);
                p.version(Some(if commit.is_empty() { pkg.to_string() } else { commit }))
            }
            // an app's own node: core's build is newer, but only the app brings it (in_app)
            (Some((_, commit)), Some(m)) if in_app(&self.o.exe) => p
                .version(Some(format!("{pkg}+{}", short7(&m))))
                .latest(Some(commit.clone()).filter(|c| !c.is_empty()))
                .why(Some("the Pointman app's own node: it's updated with the app".into())),
            (Some((_, commit)), Some(m)) => p
                .version(Some(format!("{pkg}+{}", short7(&m))))
                .latest(Some(commit.clone()).filter(|c| !c.is_empty()))
                .needs(&["update"])
                .why(Some(format!(
                    "core has another build of pointman-node for {}{}",
                    platform_name().unwrap_or_default(),
                    if commit.is_empty() { String::new() } else { format!(" ({})", short7(&commit)) }
                ))),
            _ => p.version(Some(pkg.to_string())),
        };
        // an app's own node: a newer Pointman is its update, the whole app (appswap.rs); one running on from the app
        // swapped out needs a restart, which quits it and opens the new one (MB-628)
        let (offer, behind) = (self.swap.as_ref().and_then(|s| s.offer()), self.swap.as_ref().and_then(|s| s.behind()));
        let mut needs = vec![];
        needs.extend(offer.is_some().then_some("update"));
        needs.extend(behind.is_some().then_some("restart"));
        match (offer, behind) {
            (Some(r), _) => p
                .latest(Some(r.build.clone()))
                .needs(&needs)
                .why(Some(format!("Pointman {} is out: updating swaps in the whole app", r.build))),
            (None, Some(build)) => {
                p.needs(&needs).why(Some(format!("Pointman {build} is installed: quit and reopen it to use it")))
            }
            (None, None) => p,
        }
    }

    fn health_file(&self) -> PathBuf {
        self.o.state_dir.join("health.json")
    }

    /// The builds of this node core gave it (its SHA-256s): only those are updated without asking.
    fn core_builds(&self) -> Vec<String> {
        let v: Value =
            std::fs::read(self.health_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        v["from_core"]
            .as_array()
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    }

    fn remember(&self, sha: &str) {
        let mut have = self.core_builds();
        if have.iter().any(|h| h == sha) {
            return;
        }
        have.push(sha.to_string());
        let keep = have.len().saturating_sub(20);
        let body = json!({"from_core": have[keep..]});
        let path = self.health_file();
        let tmp = path.with_extension("tmp");
        let _ = std::fs::create_dir_all(&self.o.state_dir);
        if let Err(e) = std::fs::write(&tmp, body.to_string()).and_then(|_| std::fs::rename(&tmp, &path)) {
            warn!("health: writing {}: {e}", path.display());
        }
    }

    // ------------------------------------------------------------ reporting

    /// Checks and tells core; learns from its answer which build of the node it has.
    pub async fn report(&self) -> Vec<Value> {
        self.report_as(false).await
    }

    /// [`Health::report`], of a check someone asked for or not ([`Health::check`]).
    async fn report_as(&self, asked: bool) -> Vec<Value> {
        self.hash_self().await;
        let mut parts = self.check(asked).await;
        match self.send(&parts).await {
            Ok(Some(answer)) => {
                let before = self.node_part();
                self.heard(&answer);
                let after = self.node_part();
                if after != before {
                    // learnt only from the answer: say again at once, with the node judged against it
                    parts[0] = after.value();
                    if let Err(e) = self.send(&parts).await {
                        warn!("health: report failed: {e}");
                    }
                }
            }
            Ok(None) => {}
            Err(e) => warn!("health: report failed: {e}"),
        }
        parts
    }

    /// Core's answer; None when it doesn't take reports.
    async fn send(&self, parts: &[Value]) -> Result<Option<Value>, String> {
        let body = json!({"machine": self.o.machine, "parts": parts});
        let raw = serde_json::value::to_raw_value(&body).map_err(|e| e.to_string())?;
        let r = self
            .o
            .stream
            .call("POST", "/v1/node/health", &Map::new(), &BTreeMap::new(), Some(&raw))
            .await
            .map_err(|e| format!("{e:?}"))?;
        if r.status == 404 || r.status == 405 {
            if !self.unheard.swap(true, Ordering::Relaxed) {
                info!("health: core doesn't take health reports");
            }
            return Ok(None);
        }
        self.unheard.store(false, Ordering::Relaxed);
        let answer: Value = r.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
        if r.status >= 300 {
            return Err(format!("core answered {}: {}", r.status, answer["error"]["message"].as_str().unwrap_or("")));
        }
        Ok(Some(answer))
    }

    fn heard(&self, answer: &Value) {
        let mut core = self.core.lock().unwrap();
        core.keep_up_to_date = answer["keep_up_to_date"] != json!(false);
        let mine = platform_name().and_then(|p| answer["binaries"].get(p).cloned());
        core.binary = mine.and_then(|b| {
            let sha = b["sha256"].as_str().filter(|s| s.len() == 64)?.to_string();
            Some((sha, b["version"].as_str().unwrap_or_default().to_string()))
        });
    }

    // ------------------------------------------------------------ jobs

    /// `health.check` (check and report now) or `health.fix` ({part, action, force, person}).
    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let failed = |e: String| Outcome { status: "failed", message: e.chars().take(300).collect(), result: None };
        if cmd.kind == "health.check" {
            if let Err(e) = jobparams::params::<HealthCheckParams>(&cmd.params) {
                return failed(e);
            }
            let parts = self.report_as(true).await;
            let due = parts.iter().filter(|p| p["needs"].as_array().is_some_and(|n| !n.is_empty())).count();
            // as HealthCheckResult (read as a job's result is: what isn't its type left out)
            let result = match jobparams::result_pb(&cmd.kind, &json!({"parts": parts})) {
                Ok(r) => r.map(|r| jobparams::result_value(&r)),
                Err(e) => return failed(format!("the parts checked: {e}")),
            };
            return Outcome {
                status: "done",
                message: format!("{due} of {} parts on {} need something", parts.len(), self.o.machine),
                result,
            };
        }
        let p = match jobparams::params::<HealthFixParams>(&cmd.params) {
            Ok(p) => p,
            Err(e) => return failed(e),
        };
        let person = p.person.as_option().map(|m| m.name.as_str()).filter(|n| !n.is_empty()).or(cmd.created_by.as_deref()).map(str::to_string);
        let force = p.force.unwrap_or(false);
        let out = self.fix(&p.part, action_word(p.action.as_known()), force, person.as_deref(), Some(cmd.id)).await;
        if p.part != "node" {
            self.kick(); // report what it's like now
        }
        match out.and_then(|(message, result)| Ok((message, fix_result(result)?))) {
            Ok((message, result)) => Outcome { status: "done", message, result },
            Err(e) => failed(e),
        }
    }

    /// One fix: what to say, or why not.
    pub async fn fix(&self, pid: &str, action: &str, force: bool, person: Option<&str>, job: Option<i64>) -> Fixed {
        let m = &self.o.machine;
        if !ACTIONS.contains(&action) {
            return Err(format!("no action {action:?}: update, auth or restart"));
        }
        if pid == "node" || (pid == crate::irohpaths::RELAY_PART && action == "restart") {
            // node/relay: a restart is a new endpoint, connecting to its relay afresh
            return self.fix_node(action, force, job).await;
        }
        if pid == NODE_PART || pid == SESSIONS_PART {
            return super::fix(&json!({"part": pid, "action": action}).to_string(), m)
                .map(|v| (short(&Value::from(v.message), 300).unwrap_or_else(|| format!("{action} done for {pid}")), None));
        }
        if let Some(name) = pid.strip_prefix("harness/") {
            let (env, name, action) = (self.env(), name.to_string(), action.to_string());
            return tokio::task::spawn_blocking(move || harnesses::fix(&env, &name, &action, &|| 0))
                .await
                .map_err(|e| e.to_string())?;
        }
        if let Some(rest) = pid.strip_prefix("extension/") {
            let (id, own) = rest.split_once('/').unwrap_or((rest, ""));
            return self.fix_extension(id, own, action, force, person, job).await;
        }
        if pid.starts_with("mcp/") {
            let (mut env, folders, pid, action, person) =
                (self.env(), self.agent_folders(), pid.to_string(), action.to_string(), person.map(str::to_string));
            return tokio::task::spawn_blocking(move || {
                env.folders = folders();
                mcp::fix(&env, &pid, &action, person.as_deref())
            })
            .await
            .map_err(|e| e.to_string())?;
        }
        Err(format!("{m} has no part {pid:?}"))
    }

    /// What a restart would interrupt, said simply ("2 agent runs, 1 extension job"), or "". Resident
    /// sessions and `claude -p` runs live in their keepers, so neither stops with the node; a
    /// run counts all the same, as the Python node's did, so updates wait for a quiet moment.
    fn busy(&self) -> String {
        let n = |count: usize, what: &str| {
            (count > 0).then(|| format!("{count} {what}{}", if count == 1 { "" } else { "s" }))
        };
        let runs = self.o.runs.running().as_array().map_or(0, Vec::len);
        let jobs = self.o.extensions.as_ref().map_or(0, |x| x.jobs_going(None));
        [n(runs, "agent run"), n(jobs, "extension job")].into_iter().flatten().collect::<Vec<_>>().join(", ")
    }

    /// Waits until `busy` says nothing, saying so on the job; a fix that isn't a job (keeping up to date)
    /// doesn't wait.
    async fn wait_idle(&self, job: Option<i64>, force: bool, busy: impl Fn() -> String) -> Result<(), String> {
        if force {
            return Ok(());
        }
        let Some(id) = job else {
            let b = busy();
            return if b.is_empty() { Ok(()) } else { Err(format!("{} is busy ({b})", self.o.machine)) };
        };
        let end = Instant::now() + WAIT_IDLE;
        loop {
            let b = busy();
            if b.is_empty() {
                return Ok(());
            }
            if Instant::now() > end {
                return Err(format!("{} was still busy after an hour ({b}); ask again with force", self.o.machine));
            }
            let body = serde_json::value::to_raw_value(&json!({"message": format!("waiting for {b} to finish")}))
                .expect("encodes");
            let path = format!("/v1/node/requests/{id}");
            let _ = self.o.stream.call("PATCH", &path, &Map::new(), &BTreeMap::new(), Some(&body)).await;
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    }

    async fn fix_node(&self, action: &str, force: bool, job: Option<i64>) -> Fixed {
        let m = &self.o.machine;
        if action == "auth" {
            return Err("the node has nothing to sign in to".into());
        }
        if !super::supervised() {
            return Err(format!("{m}'s pointman-node isn't run by launchd or systemd, so it wouldn't come back"));
        }
        self.wait_idle(job, force, || self.busy()).await?;
        let mut said = format!("{m}'s pointman-node is restarting");
        let mut reopen = None;
        if let (Some(swap), "update") = (self.swap.clone(), action) {
            // an app's own node: the whole new app, never a file inside it (appswap.rs)
            let s = swap.clone();
            let r = tokio::task::spawn_blocking(move || s.update())
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{m}'s Pointman wasn't updated, and runs on as it was: {e}"))?;
            // the Pointman running is the old app's: it quits as ⌘Q asks, then the new one opens (MB-628)
            let s = swap.clone();
            let quit = tokio::task::spawn_blocking(move || s.quit_old()).await.unwrap_or(Err(1));
            said = match quit {
                Ok(0) => format!(
                    "{m}'s Pointman is updated to {} ({}): it opens, and its node restarts",
                    r.marketing, r.build
                ),
                Ok(_) => format!(
                    "{m}'s Pointman is updated to {} ({}): it quits and opens again, and its node restarts",
                    r.marketing, r.build
                ),
                Err(_) => format!(
                    "{m}'s Pointman {} is installed, but the app didn't quit when asked: quit and reopen it to use it. \
                     Its node restarts",
                    r.build
                ),
            };
            info!("health: {said}");
            reopen = quit.is_ok().then_some(swap);
        } else if let (Some(swap), "restart") = (self.swap.clone(), action) {
            // a Pointman running on from the app swapped out (it didn't quit then): asked again, then the new one opens
            let s = swap.clone();
            let build = appswap::bundle_version(&swap.app).unwrap_or_else(|| "the new build".into());
            match tokio::task::spawn_blocking(move || s.quit_old()).await.unwrap_or(Err(1)) {
                Ok(0) => {}
                Ok(_) => {
                    said = format!("{m}'s Pointman quits and opens again as {build}, and its node restarts");
                    reopen = Some(swap);
                }
                Err(_) => {
                    said = format!(
                        "{m}'s Pointman didn't quit when asked: quit and reopen it to use {build}. Its node restarts"
                    )
                }
            }
        } else if action == "update" {
            let (server, token, exe) = (self.o.server.clone(), self.o.token.clone(), self.o.exe.clone());
            let commit = tokio::task::spawn_blocking(move || install(&server, &token, &exe))
                .await
                .map_err(|e| e.to_string())??;
            said = format!(
                "{m}'s pointman-node is updated{} and restarting",
                if commit.is_empty() { String::new() } else { format!(" to {}", short7(&commit)) }
            );
            info!("health: {said}");
        }
        // said before it goes: core sends a job still running to the node again after it reconnects, so
        // an unreported restart would restart it again
        if let Some(id) = job {
            let out = Outcome { status: "done", message: said.clone(), result: None };
            crate::jobs::patch(
                &self.o.stream,
                &format!("/v1/node/requests/{id}"),
                &crate::jobs::report_body(&out),
                &format!("command {id}"),
            )
            .await;
        }
        // the new app registers its node again for its build (nodeheal), after the job's said done
        if let Some(swap) = reopen {
            let opened =
                tokio::task::spawn_blocking(move || swap.reopen()).await.unwrap_or_else(|e| Err(e.to_string()));
            if let Err(e) = opened {
                warn!("health: {e}");
            }
        }
        super::restart_soon();
        Ok((said, None))
    }

    async fn fix_extension(
        &self,
        id: &str,
        own: &str,
        action: &str,
        force: bool,
        person: Option<&str>,
        job: Option<i64>,
    ) -> Fixed {
        let m = &self.o.machine;
        let Some(x) = &self.o.extensions else {
            return Err(format!("{m}'s node doesn't run extensions"));
        };
        let host = x.host(id);
        if !own.is_empty() {
            let ok = (1..=64).contains(&own.len()) && own.chars().all(|c| c.is_alphanumeric() || "_.@+-".contains(c));
            if !ok {
                return Err(format!("no part {own:?} under {id}"));
            }
            let Some(host) = host.filter(|h| h.state() == "running") else {
                return Err(format!("{id} isn't running on {m}"));
            };
            if let Some(form) = host.manifest.credentials.iter().find(|c| c.id == own) {
                // filled in in the apps, where it's sealed for the person's machines
                return Ok((
                    format!("Add a {} in the apps: /{id} add in any channel", form.title),
                    Some(json!({"form": format!("{id}/{own}")})),
                ));
            }
            if action == "auth" && host.manifest.mcp.is_some() {
                // an MCP server's sign-in is a link for its person (core asks for it as them; the node
                // checks again, since the link signs in whoever opens it as them)
                let got = x.fix_sign_in(id, own, person, person).await?;
                let result = match got["url"].as_str() {
                    Some(url) => json!({"url": url}),
                    None => json!({"signed_in": true}),
                };
                return Ok((short(&got["message"], 300).unwrap_or_default(), Some(result)));
            }
            use crate::extensions::wire::{self, health::Action, HealthFixRequest};
            let ask = HealthFixRequest {
                part: own.to_string(),
                action: match action {
                    "update" => Action::ACTION_UPDATE,
                    "auth" => Action::ACTION_AUTH,
                    "restart" => Action::ACTION_RESTART,
                    "check" => Action::ACTION_CHECK,
                    _ => Action::ACTION_UNSPECIFIED,
                }
                .into(),
                force,
                person: person.filter(|p| !p.is_empty()).map(wire::member).into(),
                ..Default::default()
            };
            let got = host
                .call(&ask, Duration::from_secs(900), Duration::from_secs(1))
                .await
                .map_err(|e| e.to_string())?;
            let url = got.url.as_deref().filter(|u| u.starts_with("https://"));
            return Ok((
                short(&json!(got.message), 300).unwrap_or_else(|| format!("{action} done for {own}")),
                url.map(|u| json!({"url": u})),
            ));
        }
        if action == "auth" {
            return Err(format!("sign-ins are per person: pick one under {id}"));
        }
        let pid = format!("extension/{id}");
        if action == "restart" {
            if host.is_none() {
                return Err(format!("{id} isn't installed on {m}"));
            }
            let busy = || {
                let n = x.jobs_going(Some(id));
                if n == 0 {
                    String::new()
                } else {
                    format!("{n} {id} job{}", if n == 1 { "" } else { "s" })
                }
            };
            self.wait_idle(job, force, busy).await?;
        }
        if action == "update" {
            // the newest from core (MB-351), started over the old
            return Ok((x.install(id, None).await?, None));
        }
        let got = x.fix(&pid, action).await?;
        Ok((short(&got["message"], 300).unwrap_or_else(|| format!("{action} done for {id}")), None))
    }

    // ------------------------------------------------------------ keeping up to date

    /// "Keep up to date" (MB-52): what's behind, updated while nothing is going on, the node last. A part
    /// whose update fails is left for a day. What it did.
    async fn keep_current(&self, parts: &[Value]) -> Vec<String> {
        let keep = self.core.lock().unwrap().keep_up_to_date;
        if !keep || !self.busy().is_empty() {
            return vec![];
        }
        let mut due: Vec<&str> = parts
            .iter()
            .filter(|p| p["needs"].as_array().is_some_and(|n| n.iter().any(|a| a == "update")))
            .filter_map(|p| p["id"].as_str())
            .collect();
        due.sort_by_key(|id| *id == "node");
        let mut done = vec![];
        for id in due {
            if self.tried.lock().unwrap().get(id).is_some_and(|t| t.elapsed() < RETRY_UPDATE) {
                continue;
            }
            if !self.busy().is_empty() {
                break;
            }
            // an app's own node is the app's to update, with its in-app updates
            if id == "node" && in_app(&self.o.exe) {
                continue;
            }
            // only a build core gave it: one installed by hand is a person's to replace
            let mine = self.own_sha.get().cloned().flatten();
            if id == "node" && !mine.is_some_and(|m| self.core_builds().contains(&m)) {
                continue;
            }
            self.tried.lock().unwrap().insert(id.to_string(), Instant::now());
            match self.fix(id, "update", false, None, None).await {
                Ok((said, _)) => {
                    self.tried.lock().unwrap().remove(id);
                    info!("health: kept up to date: {said}");
                    done.push(said);
                }
                Err(e) => warn!("health: keeping {id} up to date failed: {e}"),
            }
        }
        done
    }
}

/// An installed extension's manifest, its folder read with a limit: none for a folder that isn't one
/// or doesn't answer (macOS asking about ~/Documents, MB-612; guarded.rs). Its link is never followed out here:
/// `is_dir` on one would wait as the read does.
fn manifest(extensions_dir: &Path, id: &str) -> Option<anyhow::Result<crate::extensions::manifest::Manifest>> {
    let read = |dir: &Path, id: &str| {
        Some(crate::extensions::manifest::Manifest::load(&crate::behaviors::find(dir, id)?))
    };
    crate::guarded::extension(extensions_dir, id, read).flatten()
}

fn startup_upgrade_parts(dir: &Path, state: &Path, failures: BTreeMap<String, (String, String)>) -> Vec<Part> {
    if failures.is_empty() {
        return vec![];
    }
    let on = crate::extensions::turned_on(dir, state, &[]);
    failures
        .into_iter()
        .filter(|(id, (version, _))| {
            on.contains(id)
                && crate::extensions::refused_release(dir, state, id)
                    .is_none_or(|refused| refused.is_some_and(|(v, _)| v == *version))
        })
        .map(|(id, (version, why))| {
            Part::new(format!("extension/{id}"), "extension")
                .name(&id)
                .version(Some(version))
                .state("failing")
                .needs(&["update"])
                .why(Some(why))
        })
        .collect()
}

/// Behaviours (thread 2484): each one installed here, kind `behavior`, ids `extension/<id>`. One not turned off
/// is in every run here (James, thread 6914 [9835]); no agent asks for one, so none is ever missing.
/// This scan also reports unknown agent table keys, before the host can supply a less specific failure.
pub fn behavior_parts(extensions_dir: &Path, state: &Path) -> Vec<Part> {
    let on = crate::extensions::turned_on(extensions_dir, state, &[]);
    let mut ids: Vec<String> = std::fs::read_dir(extensions_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| crate::behaviors::valid_id(n))
        .collect();
    ids.sort();
    let mut out = vec![];
    for id in ids {
        let m = match manifest(extensions_dir, &id) {
            Some(Ok(m)) => m,
            Some(Err(e)) => {
                let (name, why) = match e.downcast_ref::<crate::extensions::manifest::UnknownManifestKey>() {
                    Some(key) => (key.name.as_str(), key.to_string()),
                    None => (id.as_str(), format!("{e:#}")),
                };
                out.push(Part::new(format!("extension/{id}"), "extension")
                    .name(name)
                    .state("failing")
                    .why(Some(why)));
                continue;
            }
            None => continue,
        };
        // a process's guidance isn't a part of its own: it's the extension's (health_parts)
        if !m.guidance_only() || m.id() != id {
            continue;
        }
        let ok = on.contains(&id);
        let name = if m.extension.name.is_empty() { id.clone() } else { m.extension.name.clone() };
        out.push(
            Part::new(format!("extension/{id}"), "behavior")
                .name(name)
                .version(Some(m.version().to_string()))
                .state(if ok { "ok" } else { "stopped" })
                .why((!ok).then(|| format!("turned off here, so runs leave it out (`pointman add {id}` turns it on)"))),
        );
    }
    out
}

/// Agent profiles (AP1, MB-399), kind `profile`, ids `extension/<id>`: each one installed here (ok; stopped when
/// turned off; failing when it can't be read), and each one a wake asked for that this node hasn't got. A profile
/// is its own agents', not every run's, so one can be missing as a behaviour can't.
pub fn profile_parts(
    extensions_dir: &Path,
    state: &Path,
    machine: &str,
    missing: &BTreeMap<String, String>,
) -> Vec<Part> {
    let mut ids: Vec<String> = std::fs::read_dir(extensions_dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| crate::behaviors::valid_id(n))
        .collect();
    ids.sort();
    let on = crate::extensions::turned_on(extensions_dir, state, &[]);
    let (mut out, mut have) = (vec![], BTreeSet::new());
    for id in ids {
        let Some(Ok(m)) = manifest(extensions_dir, &id) else { continue };
        if m.agent.is_none() || m.id() != id {
            continue;
        }
        have.insert(id.clone());
        let (st, why) = if !on.contains(&id) {
            (
                "stopped",
                Some(format!("turned off here, so agents aren't spawned from it (`pointman add {id}` turns it on)")),
            )
        } else {
            match crate::profiles::load(extensions_dir, state, &id) {
                Ok(_) => ("ok", None),
                Err(why) => ("failing", Some(why)),
            }
        };
        let name = if m.extension.name.is_empty() { id.clone() } else { m.extension.name.clone() };
        out.push(
            Part::new(format!("extension/{id}"), "profile")
                .name(name)
                .version(Some(m.version().to_string()))
                .state(st)
                .why(why),
        );
    }
    let mut asked: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (handle, id) in missing.iter().filter(|(_, id)| crate::behaviors::valid_id(id)) {
        asked.entry(id.clone()).or_default().push(format!("@{handle}"));
    }
    for (id, who) in asked {
        if !have.contains(&id) {
            out.push(
                Part::new(format!("extension/{id}"), "profile")
                    .name(id)
                    .state("failing")
                    .needs(&["update"])
                    .why(Some(format!("the profile of {}, but not installed on {}", who.join(", "), machine))),
            );
        }
    }
    out
}

/// Whether `exe` is an app's own node (Pointman.app/Contents/MacOS/pointman-node, which the app registers with
/// SMAppService: setup.rs APP_LABEL). macOS keeps the signature it registered and starts nothing else there, so
/// it's updated with the whole app (appswap.rs), never in place: one replaced inside Pointman.app was refused for
/// good (`spawn failed`, exit 78) until the app registered it again (the Air, thread 1018 [16912]).
pub(crate) fn in_app(exe: &Path) -> bool {
    let mut up = exe.ancestors().skip(1);
    match (up.next(), up.next(), up.next()) {
        (Some(macos), Some(contents), Some(app)) => {
            macos.file_name().is_some_and(|n| n == "MacOS")
                && contents.file_name().is_some_and(|n| n == "Contents")
                && app.extension().is_some_and(|e| e == "app")
        }
        _ => false,
    }
}

/// Core's build of pointman-node for this platform, checked against its hash, over `exe` (a rename, so
/// the running one keeps its file). Returns the commit it was built from.
fn install(server: &str, token: &str, exe: &Path) -> Result<String, String> {
    let platform = platform_name().ok_or("core has no builds of pointman-node for this kind of machine")?;
    let server = server.trim().trim_end_matches('/');
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent(format!("pointman/{}", env!("CARGO_PKG_VERSION")));
    if server.starts_with("https://") {
        config = config.tls_config(crate::cli::api::tls().map_err(|e| e.to_string())?);
    }
    let agent = config.build().new_agent();
    let mut r = agent
        .get(&format!("{server}/v1/node/binary/{platform}"))
        .header("Authorization", &format!("Bearer {token}"))
        .call()
        .map_err(|e| format!("can't reach {server}: {e}"))?;
    let status = r.status().as_u16();
    if status == 404 {
        return Err(format!("core has no pointman-node for {platform}"));
    }
    if status != 200 {
        return Err(format!("core didn't give pointman-node: {status}"));
    }
    let header = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let (sha, commit) = (header("x-mb-sha256"), header("x-mb-version"));
    let body = r.body_mut().with_config().limit(1 << 30).read_to_vec().map_err(|e| e.to_string())?;
    if format!("{:x}", Sha256::digest(&body)) != sha {
        return Err("pointman-node doesn't match its hash; not installed".into());
    }
    let (dir, name) = (exe.parent().ok_or("no folder")?, exe.file_name().ok_or("no name")?.to_string_lossy());
    let new = dir.join(format!(".{name}.new"));
    std::fs::write(&new, &body).map_err(|e| format!("writing {}: {e}", new.display()))?;
    crate::compat::set_mode(&new, 0o755).map_err(|e| e.to_string())?;
    std::fs::rename(&new, exe).map_err(|e| format!("moving it to {}: {e}", exe.display()))?;
    Ok(commit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-hreport-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn health(d: &Path) -> Arc<Health> {
        health_with(d, None)
    }

    fn health_with(d: &Path, fseventsd: Option<Arc<super::super::fseventsd::Watch>>) -> Arc<Health> {
        let world = Arc::new(appswap::Fake::new(d));
        health_at(d, "pointman-node", fseventsd, world, None)
    }

    /// A node whose program is `exe` under `d` (Pointman.app/Contents/MacOS/pointman-node: the app's own), whose web
    /// and programs for an app's update are `world`'s.
    fn health_at(
        d: &Path,
        exe: &str,
        fseventsd: Option<Arc<super::super::fseventsd::Watch>>,
        world: Arc<dyn appswap::World>,
        awake: Option<Arc<crate::awake::Keeper>>,
    ) -> Arc<Health> {
        let stream = Stream::with_wait(Duration::from_millis(20), crate::proto::Offer::default());
        let sessions = crate::sessions::Sessions::new(crate::sessions::Options {
            state_dir: d.to_path_buf(),
            exe: "pointman-node".into(),
            node_exe: "pointman-node".into(),
            shell: "/bin/sh".into(),
            settle: Duration::from_secs(1),
            alone: Duration::from_secs(5),
            starts_within: crate::sessions::STARTS_WITHIN,
        });
        let exe = d.join(exe);
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, b"this build").unwrap();
        if in_app(&exe) {
            appswap::Fake::make_app(exe.ancestors().nth(3).unwrap(), "100", "this build");
        }
        let tools = d.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        Health::with(
            Options {
                machine: "studio".into(),
                stream: stream.clone(),
                sessions,
                extensions: None,
                runs: crate::runs::Runs::new(stream, d.join("runs")),
                missing_profiles: Arc::default(),
                extensions_dir: d.join("extensions"),
                extension_state: d.join("extension-state"),
                startup_upgrade_failures: Arc::default(),
                state_dir: d.join("state"),
                wake_toml: d.join("wake.toml"),
                claude: None,
                tools: Some(tools),
                claude_json: d.join(".claude.json"),
                codex_config: d.join(".codex/config.toml"),
                gemini_settings: d.join(".gemini/settings.json"),
                server: "http://127.0.0.1:9".into(),
                token: "t".into(),
                exe,
                claude_logs: d.join("claude-cli-nodejs"),
                other_accounts: None,
                workspace_mcp: None,
                fseventsd,
                disk: None,
                folders: None,
                awake,
                relay: None,
            },
            Arc::new(common::System),
            Arc::new(common::Registry::new(Arc::new(|_: &str| None))),
            world,
        )
    }

    fn core_says(h: &Health, sha: &str) {
        let mut binaries = Map::new();
        binaries.insert(platform_name().unwrap(), json!({"sha256": sha, "version": "b".repeat(40)}));
        h.heard(&json!({"ok": true, "commit": "c".repeat(40), "binaries": binaries}));
    }

    #[tokio::test]
    async fn an_app_s_own_node_is_updated_with_the_app_never_in_place() {
        // the Air (thread 1018 [16912]): replaced inside Pointman.app, macOS refused to start it again
        assert!(in_app(Path::new("/Applications/Pointman.app/Contents/MacOS/pointman-node")));
        for not in ["/Users/j/.local/bin/pointman-node", "/opt/MacOS/pointman-node", "/x/Contents/MacOS/pointman-node"]
        {
            assert!(!in_app(Path::new(not)), "{not}");
        }
        let d = scratch("app");
        let exe = "Applications/Pointman.app/Contents/MacOS/pointman-node";
        let h = health_at(&d, exe, None, Arc::new(appswap::Fake::new(&d)), None);
        h.hash_self().await;
        core_says(&h, &"0".repeat(64));
        let p = h.node_part();
        assert!(p.needs.is_empty(), "core's newer build isn't one this node can take: {:?}", p.needs);
        assert_eq!(p.latest, Some("b".repeat(40)));
        assert_eq!(p.why.as_deref(), Some("the Pointman app's own node: it's updated with the app"));
        // GitHub can't be reached: a check offers nothing
        let parts = h.check(false).await;
        assert!(parts[0]["needs"].as_array().unwrap().is_empty(), "{}", parts[0]);
        assert!(h.keep_current(&parts).await.is_empty());
        let e = h.fix("node", "update", true, None, None).await.unwrap_err();
        assert!(e.contains("isn't run by launchd or systemd"), "{e}");
        assert_eq!(std::fs::read(d.join(exe)).unwrap(), b"this build");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_newer_pointman_is_an_app_s_own_node_s_update() {
        // the whole app, so never a file inside it (appswap.rs has the swap itself)
        let d = scratch("appnewer");
        let exe = "Applications/Pointman.app/Contents/MacOS/pointman-node";
        let mut fake = appswap::Fake::new(&d.join("Applications/Pointman.app"));
        fake.publish("200", b"a DMG", &"0".repeat(64));
        let h = health_at(&d, exe, None, Arc::new(fake), None);
        h.hash_self().await;
        core_says(&h, &format!("{:x}", Sha256::digest(b"this build"))); // core's build, so one it would keep current
        let parts = h.check(false).await;
        assert_eq!((parts[0]["needs"].clone(), parts[0]["latest"].clone()), (json!(["update"]), json!("200")));
        assert_eq!(parts[0]["why"], "Pointman 200 is out: updating swaps in the whole app");
        assert_eq!(h.core_builds().len(), 1);
        assert!(h.keep_current(&parts).await.is_empty(), "the app's own in-app updates keep it up to date");
        assert!(h.tried.lock().unwrap().is_empty(), "not even tried");
        // a fix asks the node to swap in the app, from launchd only (a test is never supervised: appswap.rs has those)
        let e = h.fix("node", "update", true, None, None).await.unwrap_err();
        assert!(e.contains("isn't run by launchd or systemd"), "{e}");
        assert_eq!(std::fs::read(d.join(exe)).unwrap(), b"this build");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_check_someone_asks_for_reads_github_s_list_afresh() {
        // 202610231106 published at 11:15, and `pointman upgrade --nodes` said "up to date" at 11:16 and 11:18 (thread
        // 649 [19666]): the list read before it was kept an hour
        let d = scratch("appasked");
        let exe = "Applications/Pointman.app/Contents/MacOS/pointman-node";
        let mut fake = appswap::Fake::new(&d.join("Applications/Pointman.app"));
        fake.publish("200", b"a DMG", &"0".repeat(64));
        let fake = Arc::new(fake);
        let h = health_at(&d, exe, None, fake.clone(), None);
        let latest = |parts: &[Value]| parts[0]["latest"].clone();
        assert_eq!(latest(&h.check(false).await), json!("200"));
        fake.web.lock().unwrap().insert(appswap::FEED.into(), appswap::Fake::list("300"));
        assert_eq!(latest(&h.check(false).await), json!("200"), "the hourly check keeps the list it read");
        assert_eq!(fake.gets.lock().unwrap().len(), 1);
        // a health.check job is someone asking: `pointman upgrade --nodes` asks for one before it reads the node's
        let cmd = Command {
            id: 7,
            kind: "health.check".into(),
            params: json!({}),
            machine: Some("studio".into()),
            created_at: None,
            created_by: Some("loupe".into()),
        };
        let out = h.perform(&cmd).await;
        let parts = out.result.unwrap()["parts"].as_array().unwrap().clone();
        assert_eq!((parts[0]["needs"].clone(), latest(&parts)), (json!(["update"]), json!("300")));
        assert_eq!(parts[0]["why"], "Pointman 300 is out: updating swaps in the whole app");
        assert_eq!(fake.gets.lock().unwrap().len(), 2, "read afresh");
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn a_pointman_running_on_from_the_app_swapped_out_needs_a_restart() {
        // the Air: Pointman 202610230854 installed, its app running since 21 Oct (thread 649 [19664])
        let d = scratch("appbehind");
        let exe = "Applications/Pointman.app/Contents/MacOS/pointman-node";
        let app = d.join("Applications/Pointman.app");
        let fake = Arc::new(appswap::Fake::new(&app));
        let h = health_at(&d, exe, None, fake.clone(), None);
        fake.launch(501, false);
        let parts = h.check(false).await;
        assert!(parts[0]["needs"].as_array().unwrap().is_empty(), "it runs the app there: {}", parts[0]);
        // swapped out under it (its program removed): the app there is another build
        appswap::Fake::make_app(&d.join("new/Pointman.app"), "200", "new node");
        std::fs::remove_dir_all(&app).unwrap();
        std::fs::rename(d.join("new/Pointman.app"), &app).unwrap();
        let parts = h.check(false).await;
        assert_eq!(parts[0]["needs"], json!(["restart"]));
        assert_eq!(parts[0]["why"], "Pointman 200 is installed: quit and reopen it to use it");
        assert!(h.keep_current(&parts).await.is_empty(), "never quit without someone asking");
        assert_eq!(fake.pids(), [501]);
        // and a newer build out besides: its update quits the old one too
        fake.web.lock().unwrap().insert(appswap::FEED.into(), appswap::Fake::list("300"));
        let cmd = Command { id: 8, kind: "health.check".into(), params: json!({}), machine: None, created_at: None,
                            created_by: None };
        let parts = h.perform(&cmd).await.result.unwrap()["parts"].as_array().unwrap().clone();
        assert_eq!(
            (parts[0]["needs"].clone(), parts[0]["latest"].clone()),
            (json!(["update", "restart"]), json!("300"))
        );
        assert_eq!(parts[0]["why"], "Pointman 300 is out: updating swaps in the whole app");
    }

    #[tokio::test]
    async fn the_node_part_says_whether_it_runs_core_s_build() {
        let d = scratch("node");
        let h = health(&d);
        h.hash_self().await;
        let mine = format!("{:x}", Sha256::digest(b"this build"));
        assert_eq!(h.node_part().version.as_deref(), Some(env!("CARGO_PKG_VERSION")), "core hasn't said yet");
        core_says(&h, &"0".repeat(64));
        let p = h.node_part();
        assert_eq!(p.needs, ["update"]);
        assert_eq!(p.version, Some(format!("{}+{}", env!("CARGO_PKG_VERSION"), &mine[..7])));
        assert_eq!(p.latest, Some("b".repeat(40)));
        assert!(h.core_builds().is_empty(), "a build core never gave isn't one of its own");
        core_says(&h, &mine);
        let p = h.node_part();
        assert_eq!((p.version, p.needs.len()), (Some("b".repeat(40)), 0));
        // and this machine, as a manifest's platforms name it (AP4, MB-402): core checks dependencies' against it
        let here = if cfg!(target_arch = "aarch64") { "arm64" } else { "x86_64" };
        let platform = format!("{}-{here}", if cfg!(target_os = "macos") { "macos" } else { "linux" });
        assert_eq!(h.node_part().value()["platform"], json!(platform));
        assert_eq!(h.core_builds(), [mine], "remembered: core gave this build");
        h.heard(&json!({"ok": true, "keep_up_to_date": false}));
        assert!(!h.core.lock().unwrap().keep_up_to_date && h.core.lock().unwrap().binary.is_none());
    }

    #[tokio::test]
    async fn a_hand_installed_node_is_never_replaced_by_itself() {
        let d = scratch("keep");
        let h = health(&d);
        h.hash_self().await;
        core_says(&h, &"0".repeat(64));
        let parts = vec![h.node_part().value()];
        assert!(h.keep_current(&parts).await.is_empty());
        assert!(h.tried.lock().unwrap().is_empty(), "not even tried: a person decides");
    }

    #[tokio::test]
    async fn fixes_need_a_part_this_machine_has() {
        let d = scratch("fix");
        let h = health(&d);
        assert!(h.fix("node", "reboot", false, None, None).await.unwrap_err().contains("no action \"reboot\""));
        // no allowlist to name them in (James, thread 649 [12181]): an old `upkeep` is ignored
        std::fs::write(d.join("node-allow.toml"), "upkeep = []\n").unwrap();
        let e = h.fix("node", "restart", false, None, None).await.unwrap_err();
        assert!(e.contains("isn't run by launchd or systemd"), "{e}");
        assert!(h.fix("node", "auth", false, None, None).await.unwrap_err().contains("nothing to sign in to"));
        assert!(h.fix("printer/x", "restart", false, None, None).await.unwrap_err().contains("studio has no part"));
        let e = h.fix("extension/rota", "restart", false, None, None).await.unwrap_err();
        assert!(e.contains("doesn't run extensions"), "{e}");
        let e = h.fix("node/sessions", "restart", false, None, None).await.unwrap_err();
        assert!(e.contains("nothing to restart for node/sessions"), "{e}");
        assert!(h.fix("tmux", "restart", false, None, None).await.unwrap_err().contains("studio has no part"));
    }

    fn job_fixture(kind: &str) -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../proto/fixtures/jobs/{kind}.json"));
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Each kind's job as core sends it, through its message: a check answers its parts as HealthCheckResult, a fix
    /// reads its part, action and person.
    #[tokio::test]
    async fn the_fixtures_jobs() {
        let d = scratch("fixtures");
        let h = health(&d);
        // as the stream carries them: the standard JSON as given, or a job in today's through core's mapping
        let raw =
            |kind: &str, params: Value| Command { id: 7, kind: kind.into(), params, machine: None, created_at: None, created_by: None };
        let job = |kind: &str, today: Value| raw(kind, crate::jobs::wire(kind, &today));
        let out = h.perform(&raw("health.check", crate::jobs::fixture_params("health.check"))).await;
        assert_eq!(out.status, "done", "{}", out.message);
        let result = out.result.unwrap();
        let ids: Vec<&str> = result["parts"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["node", "node/sessions"]);
        assert_eq!((&result["parts"][1]["state"], &result["parts"][1]["parent"]), (&json!("ok"), &json!("node")));
        // the fixture's parts, read and written as the result: what's left out is their nulls
        let parts = jobparams::result_pb("health.check", &job_fixture("health.check")["result"]).unwrap().unwrap();
        let back = jobparams::result_value(&parts);
        assert_eq!(back["parts"][1]["needs"], json!(["auth"]));
        assert_eq!((&back["parts"][1]["for"], &back["parts"][1]["want"]), (&json!("james"), &json!(">=0.3,<1")));
        assert_eq!(
            back["parts"][2],
            json!({"id": "harness/codex", "kind": "harness", "parent": "node", "state": "unknown"})
        );

        let out = h.perform(&raw("health.fix", crate::jobs::fixture_params("health.fix"))).await;
        assert!(out.status == "failed" && out.message.contains("doesn't run extensions"), "{}", out.message);
        let out = h.perform(&job("health.fix", json!({"part": "printer/x", "action": "restart", "force": true}))).await;
        assert!(out.message.contains("studio has no part \"printer/x\""), "{}", out.message);
        // an action that isn't one, or one that isn't a fix
        let out = h.perform(&raw("health.fix", json!({"part": "node", "action": "REBOOT"}))).await;
        assert!(out.message.starts_with("HealthFixParams: "), "{}", out.message);
        let out = h.perform(&job("health.fix", json!({"part": "node", "action": "check"}))).await;
        assert!(out.message.starts_with("no action \"check\""), "{}", out.message);
        let out = h.perform(&raw("health.fix", json!({"part": 7}))).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.starts_with("HealthFixParams: "), "{}", out.message);
        // what fixes give back, as HealthFixResult
        for r in [
            json!({"form": "elevenlabs/key"}),
            json!({"url": "https://claude.ai/settings/connectors"}),
            json!({"signed_in": true}),
            json!({"on_machine": "studio"}),
            json!({"version": "2.1.289"}),
        ] {
            assert_eq!(fix_result(Some(r.clone())).unwrap(), Some(r));
        }
        assert_eq!(fix_result(None).unwrap(), None);
    }

    #[test]
    fn startup_upgrade_timeout_clears_when_compatible_release_is_selected() {
        let d = scratch("startup-upgrade");
        let extensions = d.join("extensions");
        let state = d.join("extension-state");
        let root = extensions.join("demo/0.1.0");
        std::fs::create_dir_all(&root).unwrap();
        let manifest = "[extension]\nid = \"demo\"\nversion = \"0.1.0\"\n";
        std::fs::write(root.join("extension.toml"), format!("{manifest}[client]\n")).unwrap();
        let timeouts = BTreeMap::from([("demo".to_string(), ("0.1.0".to_string(), "startup extension upgrade timed out".to_string()))]);
        let parts = startup_upgrade_parts(&extensions, &state, timeouts.clone());
        assert_eq!(parts[0].value()["state"], "failing");

        let updated = extensions.join("demo/0.2.0");
        std::fs::create_dir_all(&updated).unwrap();
        std::fs::write(updated.join("extension.toml"), manifest.replace("0.1.0", "0.2.0")).unwrap();
        assert!(startup_upgrade_parts(&extensions, &state, timeouts).is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    #[tokio::test]
    async fn behaviours_installed_here() {
        let d = scratch("behaviors");
        let h = health(&d);
        for (id, name) in [("karpathy", "Karpathy"), ("terse", "Terse")] {
            let dir = d.join("extensions").join(id).join("0.2.0");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("extension.toml"),
                format!("[extension]\nid = \"{id}\"\nname = \"{name}\"\nversion = \"0.2.0\"\n\n[behavior]\n"),
            )
            .unwrap();
            std::fs::write(dir.join("SKILL.md"), "Be terse.").unwrap();
        }
        // what node-allow.toml said once counts for nothing now (James, thread 649 [12181]); `pointman remove`
        // turned terse off, and caveman isn't installed: nothing to say of it, as no agent asks for one
        std::fs::write(d.join("node-allow.toml"), "extensions = [\"caveman\"]\n").unwrap();
        std::fs::create_dir_all(&h.o.extension_state).unwrap();
        std::fs::write(h.o.extension_state.join("enabled.json"), r#"{"off": ["terse", "caveman"]}"#).unwrap();
        let got: Vec<Value> =
            behavior_parts(&h.o.extensions_dir, &h.o.extension_state).iter().map(Part::value).collect();
        let ids: Vec<&str> = got.iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["extension/karpathy", "extension/terse"]);
        assert_eq!((got[0]["kind"].clone(), got[0]["state"].clone()), (json!("behavior"), json!("ok")));
        assert_eq!((got[0]["name"].clone(), got[0]["version"].clone()), (json!("Karpathy"), json!("0.2.0")));
        assert_eq!(got[1]["state"], "stopped");
        assert!(got[1]["why"].as_str().unwrap().contains("turned off here, so runs leave it out"));
    }

    #[tokio::test]
    async fn unknown_agent_manifest_keys_fail_health_with_the_extension_name() {
        let d = scratch("unknown-agent-manifest-key");
        let h = health(&d);
        let ext = d.join("extensions");
        for table in ["agent", "behavior", "sessions"] {
            let root = ext.join(table).join("0.1.0");
            std::fs::create_dir_all(&root).unwrap();
            std::fs::write(
                root.join("extension.toml"),
                format!("[extension]\nid = \"{table}\"\nname = \"Named {table}\"\nversion = \"0.1.0\"\n[{table}]\nunknown = true\n"),
            ).unwrap();
        }
        let root = ext.join("root/0.1.0");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("extension.toml"),
            "[extension]\nid = \"root\"\nname = \"Named root\"\nversion = \"0.1.0\"\n[unrecognized]\n").unwrap();
        let parts = h.check(false).await;
        for table in ["agent", "behavior", "sessions"] {
            let part = parts.iter().find(|p| p["id"] == format!("extension/{table}")).unwrap();
            assert_eq!(part["state"], "failing", "{part}");
            assert_eq!(part["name"], format!("Named {table}"), "{part}");
            assert_eq!(part["why"], format!("Named {table}: unknown manifest key {table}.unknown"), "{part}");
        }
        let root = parts.iter().find(|p| p["id"] == "extension/root").unwrap();
        assert_eq!(root["state"], "failing", "{root}");
        assert_eq!(root["why"], "Named root: unknown manifest key unrecognized", "{root}");
        assert!(crate::behaviors::installed(&ext, &h.o.extension_state).is_empty());
        assert!(crate::profiles::load(&ext, &h.o.extension_state, "agent").unwrap_err().contains("agent.unknown"));
    }

    #[tokio::test]
    async fn profiles_installed_and_asked_for() {
        let d = scratch("profiles");
        let h = health(&d);
        let ext = d.join("extensions");
        crate::profiles::fixture(&ext.join("loupe/0.3.0"), "loupe", "", true);
        crate::profiles::fixture(&ext.join("cairn"), "cairn", "", false);
        crate::profiles::fixture(&ext.join("broken"), "broken", "persona = \"GONE.md\"", false);
        std::fs::create_dir_all(&h.o.extension_state).unwrap();
        std::fs::write(h.o.extension_state.join("enabled.json"), r#"{"off": ["cairn"]}"#).unwrap();
        for (handle, id) in [("ux2", "shipwright"), ("ux3", "shipwright"), ("ux4", "loupe"), ("odd", "../x")] {
            h.o.missing_profiles.lock().unwrap().insert(handle.into(), id.into());
        }
        let missing = h.o.missing_profiles.lock().unwrap().clone();
        let got: Vec<Value> =
            profile_parts(&ext, &h.o.extension_state, "studio", &missing).iter().map(Part::value).collect();
        let ids: Vec<&str> = got.iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["extension/broken", "extension/cairn", "extension/loupe", "extension/shipwright"]);
        assert_eq!((got[0]["kind"].clone(), got[0]["state"].clone()), (json!("profile"), json!("failing")));
        assert_eq!(got[0]["why"], "broken: can't read its persona GONE.md");
        assert_eq!(got[1]["state"], "stopped");
        assert!(got[1]["why"].as_str().unwrap().contains("turned off here, so agents aren't spawned from it"));
        assert_eq!((got[2]["state"].clone(), got[2]["version"].clone()), (json!("ok"), json!("0.3.0")));
        assert_eq!((got[3]["state"].clone(), got[3]["needs"].clone()), (json!("failing"), json!(["update"])));
        assert_eq!(got[3]["why"], "the profile of @ux2, @ux3, but not installed on studio");
        // in a check, beside the behaviours, and never a behaviour part of its own
        let parts = h.check(false).await;
        assert!(parts.iter().any(|p| p["id"] == "extension/shipwright" && p["kind"] == "profile"), "{parts:?}");
        assert!(!parts.iter().any(|p| p["kind"] == "behavior"), "{parts:?}");
    }

    #[tokio::test]
    async fn a_check_names_each_part_once() {
        let d = scratch("check");
        let h = health(&d);
        let dir = d.join("extensions").join("karpathy");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("extension.toml"),
            "[extension]\nid = \"karpathy\"\nversion = \"0.1.0\"\n\n[behavior]\n",
        )
        .unwrap();
        let parts = h.check(false).await;
        let ids: Vec<&str> = parts.iter().map(|p| p["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["node", "node/sessions", "extension/karpathy"]);
    }

    #[tokio::test]
    async fn a_check_has_fseventsd_s_part_once_it_s_been_read() {
        use super::super::fseventsd::{Reading, Watch};
        struct Nowhere;
        impl crate::needlink::NeedSink for Nowhere {
            fn set(&self, _: crate::needlink::NeedRecord) {}
            fn clear(&self, _: &str) {}
        }
        let d = scratch("fseventsd");
        let w = Watch::new("studio".into(), Arc::new(Nowhere));
        let h = health_with(&d, Some(w.clone()));
        let ids = |parts: &[Value]| parts.iter().map(|p| p["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(ids(&h.check(false).await), ["node", "node/sessions"]);
        w.take(Ok(Reading { pid: 41831, kb: 13_841_152, cpu: 140.0 }));
        let parts = h.check(false).await;
        assert_eq!(ids(&parts), ["node", "node/sessions", "fseventsd"]);
        assert_eq!((parts[2]["kind"].as_str(), parts[2]["state"].as_str()), (Some("service"), Some("failing")));
        assert!(parts[2]["why"].as_str().unwrap().starts_with("13.2 GB, 140% CPU"), "{}", parts[2]);
    }

    #[tokio::test]
    async fn a_check_says_the_mac_is_kept_awake_while_it_is() {
        struct Fake;
        impl crate::awake::Power for Fake {
            fn name(&self, _: crate::awake::Kind) -> Option<&'static str> {
                Some("PreventUserIdleSystemSleep")
            }
            fn hold(&self, _: crate::awake::Kind) -> Result<u64, String> {
                Ok(7)
            }
            fn release(&self, _: u64) {}
        }
        let d = scratch("awake");
        let file = d.join("node.toml");
        let k = crate::awake::Keeper::new(file.clone(), Some(Arc::new(Fake)));
        let h = health_at(&d, "pointman-node", None, Arc::new(appswap::Fake::new(&d)), Some(k.clone()));
        let ids = |parts: &[Value]| parts.iter().map(|p| p["id"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        k.look();
        assert_eq!(ids(&h.check(false).await), ["node", "node/sessions"], "off: no part");
        crate::awake::write(&file, "mode", Some("always")).unwrap();
        k.look();
        let parts = h.check(false).await;
        assert_eq!(ids(&parts), ["node", "node/sessions", "node/awake"]);
        let machine = if cfg!(target_os = "macos") { "this Mac" } else { "this machine" };
        assert_eq!(parts[2]["why"], format!("keeps {machine} awake (always): always"));
    }
}
