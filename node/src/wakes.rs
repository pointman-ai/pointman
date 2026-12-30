//! The node's half of core waking resident agents (docs/dev/sessions.md, "Next: core wakes
//! resident agents"; PRD step 2): the commands `agent.wake`, `agent.prompt` and `agent.stop`.
//!
//! - **The node is the last word on how it runs.** A wake's permission mode and tools are the node's own
//!   (`node-allow.toml`), never core's. Its folder is any absolute one, made when it isn't there, and its
//!   harness runs if it's installed here (harnesses.rs): there's no list of folders or harnesses (James, thread
//!   649 [12181]; thread 10399 [10869]).
//! - **No command lines from core.** The node builds argv from structured fields, each checked:
//!   its own `claude`, the prompt first, `--permission-mode` from a fixed set, `--name`,
//!   `--allowedTools` (tool names only), `--session-id` or `--resume` (a UUID), `--model` (a model
//!   name), and an owner-only MCP config with the board through this node's relay and the agent's own
//!   token (its token file, else its project's entry in `~/.claude.json`, else the user's), plus the
//!   project's own servers for `mcp = "board"`, and the workspace's servers core sends for it (`mcp_records`,
//!   mcp_records.rs), with `--strict-mcp-config` unless it's granted a claude.ai connector. A field that
//!   doesn't pass refuses the whole wake.
//! - **One session per agent** (James, thread 1018 [5655]): sessions, runs and the commands are keyed by
//!   handle. A wake's `channel` is only where the post that woke it is, for the run's record; `agent.prompt`
//!   (`{run_id, handle, text, channel}`) goes into the agent's session or run whatever the channel, its `channel`
//!   moving only what `agents.sessions` says, and `agent.stop` is `{handle}`.
//! - **Claude Code's hooks:** every Claude session the node starts, resident or a run, has the node's hooks in its
//!   `--settings` (hooks.rs), so it says itself what it's doing: working, idle, blocked on a permission, a
//!   question or a sign-in, stopped by a usage limit (status.rs, which knows which agent each session id is from
//!   here). Their state is what the waker watches, not a guess from the screen.
//! - **The board's channel:** a resident session gets `pointman channel` as an MCP server, as the agent,
//!   and starts with it loaded as a channel, so posts arrive in the session itself (James, thread 1018
//!   [5638]); sessions.rs answers Claude Code's question about it.
//! - **Runs:** done when the session goes idle after working (or idle 30 s without being seen
//!   working, as the waker's grace), failed with a reason when refused or when the session closes
//!   before it worked. Kept on disk, so a restarted node still finishes them. A session whose `--model`
//!   Claude Code can't use doesn't exit: it answers with its model error and goes idle, so a run that
//!   would end done ends failed with that error when it's the reply on screen (James, thread 1018
//!   [5839]). The session stays open: core decides what happens to it. One working that says nothing for
//!   [`HUNG_AFTER`] with no tool going is hung (MB-941): put away, and its run fails with `give_back`, so what it
//!   took and didn't answer wakes it again. A tool going, or a session whose hooks never say one started (an older
//!   build's), has no such clock.
//! - **Sessions to core:** `POST /v1/node/agent/resident` with every session (`{handle, state, session_id,
//!   since, state_since}`), whenever one changes (core replaces its last report). A core without that
//!   endpoint (404) is carried on past.
//! - **Restarts** (restarts.rs): a resident session keeps the command line it started with, so one an earlier
//!   build of the node started has that build's settings. [`Waker::restart`] ends an idle one in its pane and
//!   resumes its conversation there with this build's, and its MCP file and flags made again from the newest
//!   records core gave it (thread 9927 [10555]: a restart had kept the old list).

use std::collections::{BTreeMap, HashMap};
use std::io::Write as _;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tracing::{debug, info, warn};

use crate::claude;
use crate::harnessspec::McpVia;
use crate::config;
use crate::jobparams;
use crate::extensions::wire::{self, AgentSessionOnMachine, AgentsJoinResponse};
use crate::jobs::{self, Outcome};
use crate::proto::Command;
use crate::sessions::{self, Sessions, State};
use crate::stream::Stream;
use crate::types::pointman::node::v1::SocketSessionStartAnswer;
use crate::types::pointman::v1::{
    agent, agent_wake_params, AgentPromptParams, AgentPromptResult, AgentStopParams,
    AgentStopResult, AgentWakeParams, AgentWakeResult, MemberRef, RunRef,
};

/// The command kinds this module answers.
pub const KINDS: [&str; 3] = ["agent.wake", "agent.prompt", "agent.stop"];

pub fn is_wake_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// Permission modes a wake may ask for.
pub const PERMISSION_MODES: [&str; 4] = ["auto", "default", "acceptEdits", "plan"];

/// A session idle this long after starting without being seen working is done (the waker's
/// RESIDENT_GRACE).
pub const GRACE_SECS: f64 = 30.0;

/// The PATH a session gets (before your shell's start-up files add to it): `~/.local/bin` for `mb` and
/// `pointman-node`, NixOS's profiles where they're there (it has no `ls` or `tail` in /usr/bin or /bin;
/// ttydirect, thread 6653 [7468]), and the usual places, Homebrew's included.
pub fn session_path() -> String {
    let home = config::home();
    let mut dirs = vec![home.join(".local/bin").display().to_string()];
    if cfg!(target_os = "linux") {
        let user = std::env::var("USER")
            .ok()
            .filter(|u| !u.is_empty() && !u.contains('/'))
            .or_else(|| home.file_name().map(|n| n.to_string_lossy().into_owned()));
        let mut nix = vec!["/run/wrappers/bin".to_string(), home.join(".nix-profile/bin").display().to_string()];
        nix.extend(user.map(|u| format!("/etc/profiles/per-user/{u}/bin")));
        nix.push("/run/current-system/sw/bin".into());
        dirs.extend(nix.into_iter().filter(|d| Path::new(d).is_dir()));
    }
    dirs.push("/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".into());
    dirs.join(":")
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// `~` and `~/…` only.
fn expand(s: &str) -> PathBuf {
    if s == "~" {
        config::home()
    } else if let Some(rest) = s.strip_prefix("~/") {
        config::home().join(rest)
    } else {
        PathBuf::from(s)
    }
}

// ------------------------------------------------------------------------------- the allowlist

/// node-allow.toml in this machine's config folder (`~/.config/pointman`).
pub fn default_allow_file() -> PathBuf {
    config::config_dir().join("node-allow.toml")
}

/// What this node lets core do: the rest below. The node's own, never core's. Agents run in any folder, the apps
/// open both kinds of terminal, every extension added runs, and others may update and restart it (James, thread 649
/// [12181]): an old `folders`, `extensions`, `terminals`, `upkeep` or `mcp_stdio` here is ignored.
#[derive(Deserialize, Default, Debug)]
pub struct Allow {
    /// How sessions here may act without asking, set on this node only, never by core (an app or a
    /// stolen admin token could otherwise widen it; shipwright's review, thread 1809 [1875]).
    #[serde(default)]
    pub permission_mode: Option<String>,
    /// The tools sessions here may use without asking; the board's own when unset.
    #[serde(default)]
    pub allowed_tools: Option<Vec<String>>,
    /// Whether agents' questions (a resident session's permission prompts) go to the apps as cards,
    /// and taps on them come back as answers (MB-259). Off unless this file says so: the cards carry
    /// what's on screen to core, and an answer approves what the agent asked.
    #[serde(default)]
    pub questions: bool,
    /// Devices pinned here (MB-269): the network's first device, pinned at this machine by `pointman init`,
    /// never by core. Only what they sign opens what `require_signed` lists.
    #[serde(default)]
    pub devices: Vec<crate::signed::Device>,
    /// The workspace those devices sign for (pinned with the first of them).
    #[serde(default)]
    pub workspace: Option<String>,
    /// What needs a pinned device's signature: shell, session, keys, answer. Unset: shell, keys and
    /// answer once a device is pinned, nothing before.
    #[serde(default)]
    pub require_signed: Option<Vec<String>>,
    /// Whether permission rules a person granted an agent in the apps (core's create_permission) reach its
    /// runs here. On unless this file says `permission_grants = false`: the node has the last word.
    #[serde(default)]
    pub permission_grants: Option<bool>,
    #[serde(skip)]
    file: PathBuf,
}

impl Allow {
    /// The file as it is now (read for every wake, so an edit counts at once). A missing file is an
    /// empty allowlist; one that can't be read refuses everything.
    pub fn load(file: &Path) -> Result<Allow, String> {
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(format!("this node can't read its allowlist ({}): {e}", file.display())),
        };
        let mut allow: Allow = toml::from_str(&text)
            .map_err(|e| format!("this node's allowlist ({}) isn't valid: {e}", file.display()))?;
        allow.file = file.to_path_buf();
        Ok(allow)
    }

    /// The node's own permission mode and tools for a wake, whatever core sent: `auto` and the
    /// board's tools unless this file says otherwise (and then only from the allowed set).
    pub fn apply_to(&self, wake: &mut Wake) -> Result<(), String> {
        let mode = self.permission_mode.clone().unwrap_or_else(|| "auto".to_string());
        if !PERMISSION_MODES.contains(&mode.as_str()) {
            return Err(format!("permission_mode {mode:?} in {} isn't one this node runs", self.file.display()));
        }
        let tools = self.allowed_tools.clone().unwrap_or_else(|| vec!["mcp__message-board".to_string()]);
        if let Some(bad) = tools.iter().find(|t| !valid_tool(t)) {
            return Err(format!("{bad:?} in {} isn't a tool name", self.file.display()));
        }
        wake.permission_mode = mode;
        wake.allowed_tools = tools;
        if self.permission_grants != Some(false) {
            // rules a person granted this agent (create_permission), each checked again here
            for r in wake.permissions.iter().filter(|r| granted_rule_ok(r)) {
                if !wake.allowed_tools.contains(r) {
                    wake.allowed_tools.push(r.clone());
                }
            }
        }
        Ok(())
    }

    /// Whether `what` (shell, session, keys, answer) needs a pinned device's signature here.
    pub fn requires(&self, what: &str) -> bool {
        match &self.require_signed {
            Some(list) => list.iter().any(|w| w == what),
            None => !self.devices.is_empty() && crate::signed::DEFAULT_REQUIRED.contains(&what),
        }
    }
}

/// The folder an agent runs in (James, thread 649 [12181]: there's no list of folders): any absolute one, `~`
/// expanded, made when it isn't there yet, and resolved (symlinks). Looked at with a limit (guarded.rs, MB-612): one
/// macOS holds while it asks the screen (~/Documents) fails the spawn or wake in 3 s, saying how to fix it, rather than
/// waiting for someone to answer; its folders record says so on Needs you meanwhile.
pub fn agent_folder(folder: &str) -> Result<PathBuf, String> {
    let given = expand(folder);
    if !given.is_absolute() {
        return Err(format!("the folder {folder} isn't an absolute path"));
    }
    let (f, g) = (folder.to_string(), given.clone());
    crate::guarded::look(&format!("folder {}", given.display()), &given, crate::guarded::WAIT, move || made(&f, &g))
        .unwrap_or_else(|| Err(crate::guarded::not_answering(folder)))
}

fn made(folder: &str, given: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(given).map_err(|e| format!("making {folder}: {e}"))?;
    let real = given.canonicalize().map_err(|e| format!("the folder {folder}: {e}"))?;
    if !real.is_dir() {
        return Err(format!("{folder} isn't a folder"));
    }
    Ok(real)
}

/// Every node's own folder for agents (James, thread 1018 [6064]): made at its start, so a spawn always has
/// somewhere to go. It's core's default folder.
pub const AGENTS_HOME: &str = "~/agents";

/// Makes [`AGENTS_HOME`], if it isn't there yet.
pub fn ensure_agents_home() -> Result<(), String> {
    agent_folder(AGENTS_HOME).map(|_| ())
}

/// `pointman allow --questions on|off`: whether agents' questions go to the apps (MB-259). Returns it.
pub fn allow_questions(file: &Path, on: bool) -> Result<bool, String> {
    Allow::load(file)?;
    edit_allow(file, |t| {
        if on {
            t.insert("questions".into(), toml::Value::Boolean(true));
        } else {
            t.remove("questions");
        }
    })?;
    Ok(on)
}

fn devices_value(devices: &[crate::signed::Device]) -> Result<toml::Value, String> {
    toml::Value::try_from(devices).map_err(|e| e.to_string())
}

/// `pointman init`'s pin: pins a device (as core listed it for `workspace`), or
/// replaces one with its fingerprint. A workspace other than the one pinned already is refused.
/// Returns every device pinned.
pub fn pin_device(
    file: &Path,
    device: crate::signed::Device,
    workspace: &str,
) -> Result<Vec<crate::signed::Device>, String> {
    let allow = Allow::load(file)?;
    if let Some(ws) = allow.workspace.as_deref().filter(|w| *w != workspace) {
        return Err(format!("this machine's devices sign for workspace {ws}, not {workspace}"));
    }
    let mut devices = allow.devices;
    devices.retain(|d| crate::signed::normalize(&d.fingerprint) != crate::signed::normalize(&device.fingerprint));
    devices.push(device);
    let value = devices_value(&devices)?;
    edit_allow(file, |t| {
        t.insert("devices".into(), value);
        t.insert("workspace".into(), toml::Value::String(workspace.to_string()));
    })?;
    Ok(devices)
}

/// `pointman devices remove <fingerprint>`. Returns the devices left.
pub fn unpin_device(file: &Path, fingerprint: &str) -> Result<Vec<crate::signed::Device>, String> {
    let mut devices = Allow::load(file)?.devices;
    let before = devices.len();
    devices.retain(|d| crate::signed::normalize(&d.fingerprint) != crate::signed::normalize(fingerprint));
    if devices.len() == before {
        return Err(format!("no device {} is pinned here", crate::signed::normalize(fingerprint)));
    }
    let value = devices_value(&devices)?;
    edit_allow(file, |t| {
        if devices.is_empty() {
            t.remove("devices");
        } else {
            t.insert("devices".into(), value);
        }
    })?;
    Ok(devices)
}

/// `pointman allow --require-signed shell,keys,answer` (or `default`). Returns the list now.
pub fn set_require_signed(file: &Path, what: &[String]) -> Result<Option<Vec<String>>, String> {
    let mut want: Vec<String> = Vec::new();
    for w in what.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        if w == "default" {
            Allow::load(file)?;
            edit_allow(file, |t| {
                t.remove("require_signed");
            })?;
            return Ok(None);
        }
        if !crate::signed::SIGNABLE.contains(&w) {
            return Err(format!("{w:?} isn't something to sign: shell, session, keys, answer (or default)"));
        }
        if !want.iter().any(|x| x == w) {
            want.push(w.to_string());
        }
    }
    Allow::load(file)?;
    edit_allow(file, |t| {
        t.insert("require_signed".into(), toml::Value::Array(want.iter().map(|w| w.as_str().into()).collect()));
    })?;
    Ok(Some(want))
}

/// Rewrites the allowlist with `change` made to it, owner-only; every other setting in it stays.
#[cfg(unix)]
fn edit_allow(file: &Path, change: impl FnOnce(&mut toml::Table)) -> Result<(), String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let mut table: toml::Table =
        toml::from_str(&text).map_err(|e| format!("this node's allowlist ({}) isn't valid: {e}", file.display()))?;
    change(&mut table);
    let body = toml::to_string(&table).map_err(|e| e.to_string())?;
    let text = format!(
        "# How this node runs what core asks (docs/dev/sessions.md): its agents' permission mode and tools,\n\
         # their questions in the apps (MB-259), and the devices whose signatures it takes. Never from core.\n{body}"
    );
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(file)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(())
}

/// Windows: node-allow.toml is owner-only (0600), which isn't there yet (MB-361).
#[cfg(windows)]
fn edit_allow(file: &Path, _change: impl FnOnce(&mut toml::Table)) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {}", file.display())).to_string())
}

// ------------------------------------------------------------------------------- a wake's fields

/// The MCP servers a session gets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mcp {
    /// Only the board and the project's own servers (`--strict-mcp-config`).
    Board,
    /// Everything the user has, with the board through the node in place of theirs.
    All,
}

/// An `agent.wake`, checked field by field (its folder, made if need be, after).
#[derive(Debug, Clone, PartialEq)]
pub struct Wake {
    pub run_id: i64,
    pub handle: String,
    /// The channel of the post that woke it, for the run's record: the session is the agent's, not the channel's.
    pub channel: u64,
    /// The handle of the person whose post started the run, "" when none did: the run's `MB_RUN_PERSON` (MB-727).
    pub person: String,
    pub folder: String,
    pub harness: String,
    pub model: Option<String>,
    pub mcp: Mcp,
    pub permission_mode: String,
    pub allowed_tools: Vec<String>,
    pub session_id: String,
    pub resume: bool,
    pub prompt: String,
    /// The profile it was spawned from (AP1, MB-399): its persona goes ahead of the behaviours, and its rules
    /// into its runs' tools (profiles.rs).
    pub profile: Option<String>,
    /// Its profile's optional dependencies that aren't set up for it (AP4, MB-402): one line in the prompt says how
    /// to ask for each (profiles.rs).
    pub missing: Vec<crate::profiles::Missing>,
    /// The workspace's notes for it (AP6, MB-404), "" for none: under their own heading after the persona (profiles.rs).
    pub notes: String,
    /// Folders the session may read: its profile's skills, behaviours' files (`--add-dir`).
    pub add_dirs: Vec<PathBuf>,
    /// MCP servers granted to the agent (mcp_access.py): the claude.ai connectors it may load.
    pub mcp_servers: Vec<String>,
    /// The workspace's MCP servers that apply to it on this machine, from core (mcp_records.rs).
    pub mcp_records: Vec<crate::mcp_records::Record>,
    /// Claude Code permission rules a person granted it (agent_registry.rule_problem): its runs may do these.
    pub permissions: Vec<String>,
    /// A resident agent's session lives in a terminal the node runs; any other's runs as `claude -p` and ends with
    /// its turn (runs.rs). Cores before that only woke resident ones, so it's resident unless it says.
    pub resident: bool,
}

pub fn valid_uuid(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    parts.len() == 5
        && [8, 4, 4, 4, 12].iter().zip(&parts).all(|(n, p)| p.len() == *n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A tool name, or a pattern of them: `mcp__message-board`, `Read`, `mcp__github__*`. It starts with
/// a letter (so it's never read as a flag: `--dangerously-skip-permissions`, `-p`), and has no
/// spaces, commas, brackets or anything else a permission rule could carry.
pub fn valid_tool(s: &str) -> bool {
    s.len() <= 128
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '*' | '-'))
}

/// A model's name or alias, including OpenCode's `provider/model#variant`. Never a flag.
pub fn valid_model(s: &str) -> bool {
    s.len() <= 64
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':' | '[' | ']' | '/' | '#'))
}

/// An `agent.wake`'s params as today's JSON has them (a job's, or core's live route's answer): read through its
/// message, then checked field by field.
#[cfg(test)]
pub fn parse_wake(p: &Value) -> Result<Wake, String> {
    wake_of(jobparams::v1(p)?)
}

/// A person's handle as core gives it, "" for none.
fn person_of(m: Option<&MemberRef>) -> String {
    m.map(|m| m.name.clone()).unwrap_or_default()
}

/// What a run's environment says of who it is (MB-727): `MB_RUN_ID`, `MB_RUN_PERSON` (the handle of the person whose
/// post started it, empty when none did), `MB_RUN_PERSON_FILE` and `MB_RUN_HARNESS` (the agent's harness, `claude`,
/// `codex`…, for an extension that credits or tunes for it: the github extension's co-author, EXT-148). A resident
/// session's environment can't change after it starts, so that file is what it reads for the person of the turn it's
/// in: written at every wake and prompt (`Waker::note_person`); its harness never changes. Every place a run or session
/// is started takes all of them from here. `SPACESHEEP_AGENT_NAME` is the name a Spacesheep page shows for the agent
/// in place of its harness's (the CLI sends it with each call): Pointman's, not "Claude Code".
fn run_ids(w: &Wake, state_dir: &Path) -> [(String, String); 5] {
    [
        ("MB_RUN_ID".to_string(), w.run_id.to_string()),
        ("MB_RUN_PERSON".to_string(), w.person.clone()),
        ("MB_RUN_PERSON_FILE".to_string(), person_file(state_dir, &w.handle).to_string_lossy().into_owned()),
        ("MB_RUN_HARNESS".to_string(), w.harness.clone()),
        ("SPACESHEEP_AGENT_NAME".to_string(), "Pointman".to_string()),
    ]
}

/// Where an agent's current person is kept (MB-727): the handle, or nothing for no person.
pub fn person_file(state_dir: &Path, handle: &str) -> PathBuf {
    state_dir.join("run-person").join(handle)
}

/// A run's number, as core gives it.
fn run_number(r: Option<&RunRef>) -> Option<i64> {
    r.and_then(|r| jobs::id_number(&r.id))
}

/// An `agent.wake`'s message, checked field by field.
pub fn wake_of(p: AgentWakeParams) -> Result<Wake, String> {
    let run_id = run_number(p.run.as_option()).ok_or("no run")?;
    let handle = p.agent.name.clone();
    if !sessions::valid_handle(&handle) {
        return Err(format!("{handle:?} isn't a handle this node runs"));
    }
    let channel = p.channel.as_option().and_then(|c| jobs::id_number(&c.id));
    let channel = channel.and_then(|c| u64::try_from(c).ok()).ok_or("no channel")?;
    let person = person_of(p.person.as_option());
    let folder = p.folder.filter(|f| !f.is_empty()).ok_or("no folder")?;
    let harness = p.harness.clone().unwrap_or_else(|| crate::harnessspec::DEFAULT.to_string());
    let model = match p.model {
        None => None,
        Some(m) if valid_model(&m) => Some(m),
        Some(other) => return Err(format!("{other:?} isn't a model name")),
    };
    let mcp = match p.mcp.and_then(|m| m.as_known()) {
        Some(agent::Tools::TOOLS_ALL) => Mcp::All,
        _ => Mcp::Board,
    };
    let permission_mode = p.permission_mode.unwrap_or_else(|| "auto".into());
    if !PERMISSION_MODES.contains(&permission_mode.as_str()) {
        return Err(format!(
            "permission mode {permission_mode:?} isn't one this node allows ({})",
            PERMISSION_MODES.join(", ")
        ));
    }
    let allowed_tools = p.allowed_tools;
    if let Some(bad) = allowed_tools.iter().find(|t| !valid_tool(t)) {
        return Err(format!("{bad:?} isn't a tool name"));
    }
    let session = p.session.as_option().ok_or("no session")?;
    let session_id = session.id.clone();
    if !valid_uuid(&session_id) {
        return Err("the session id isn't a UUID".into());
    }
    let resume = session.how.and_then(|h| h.as_known()) == Some(agent_wake_params::session::How::HOW_RESUME);
    let prompt = Some(p.prompt).filter(|t| !t.trim().is_empty()).ok_or("no prompt")?;
    let profile = p.profile.as_option().map(|r| r.id.clone()).filter(|id| !id.is_empty());
    let (missing, left_out) = crate::profiles::missing_of(&p.missing);
    let notes = p.notes.unwrap_or_default();
    for why in left_out {
        warn!("agent.wake: @{handle}'s {why}: left out");
    }
    let (mcp_records, left_out) = crate::mcp_records::records(&p.mcp_records);
    for why in left_out {
        warn!("agent.wake: @{handle}'s {why}: left out");
    }
    Ok(Wake {
        run_id,
        handle,
        channel,
        person,
        folder,
        harness,
        model,
        mcp,
        permission_mode,
        allowed_tools,
        session_id,
        resume,
        prompt,
        profile,
        missing,
        notes,
        add_dirs: Vec::new(),
        mcp_servers: p.mcp_servers,
        mcp_records,
        permissions: p.permissions,
        resident: p.resident.unwrap_or(true),
    })
}

/// What core's live route answers (an `agent.wake`'s params, docs/dev/call.md "Live sessions"; VOICE-6), as a wake:
/// given no first message, never resident.
fn parse_live(answer: &Value) -> Result<Wake, String> {
    let mut p: AgentWakeParams = jobparams::v1(answer)?;
    // a live session's prompt is the call's primer (VOICE-49: the agent's newest posts, for its fresh session), which
    // start_live puts first in its system prompt; an older core gives none
    let primer = p.prompt.trim().to_string();
    p.prompt = "a voice call".into(); // a wake's must have one
    let mut wake = wake_of(p)?;
    wake.prompt = primer;
    wake.resident = false;
    Ok(wake)
}

/// An agent joining a voice call, as its extension asked (`agents.join`, VOICE-6): the call's pane and channel, what's
/// added after the session's system prompt, and its effort.
pub struct LiveJoin {
    pub agent: String,
    pub pane: String,
    pub channel: u64,
    /// The call: a hosted call's, beside its pane; alone, a call hosted on another machine (VOICE-23), whose
    /// session core's live route makes for the call instead of a pane.
    pub call: Option<String>,
    pub instructions: Option<String>,
    pub effort: Option<String>,
}

/// The efforts a live session may run at (Claude Code's `--effort`).
const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// A granted permission rule this node passes on (agent_registry.rule_problem, checked again here): a known
/// tool or an MCP server's, never one that's every command or every file, Pointman's own, or as another user.
pub fn granted_rule_ok(rule: &str) -> bool {
    // Tool, or Tool(what): the tool a name, what printable and without parentheses (one argument to
    // --allowedTools=, never a flag)
    let (tool, arg) = match rule.split_once('(') {
        Some((t, rest)) => match rest.strip_suffix(')') {
            Some(a)
                if !a.is_empty() && a.len() <= 200 && !a.chars().any(|c| c.is_control() || c == '(' || c == ')') =>
            {
                (t, a.trim())
            }
            _ => return false,
        },
        None => (rule, ""),
    };
    if !valid_tool(tool) || tool.contains('*') {
        return false;
    }
    if let Some(rest) = tool.strip_prefix("mcp__") {
        return !matches!(rest.split("__").next(), Some("pointman" | "message-board"));
    }
    const TOOLS: [&str; 10] =
        ["Bash", "Edit", "MultiEdit", "Write", "NotebookEdit", "Read", "Glob", "Grep", "WebFetch", "WebSearch"];
    if !TOOLS.contains(&tool) {
        return false;
    }
    let every = arg.chars().all(|c| "*: /~.".contains(c));
    if ["Bash", "Edit", "MultiEdit", "Write", "NotebookEdit"].contains(&tool) && every {
        return false;
    }
    if tool == "Bash" {
        let first = arg.split_whitespace().next().unwrap_or("").trim_end_matches([':', '*']);
        if ["pointman", "pm", "mb", "pointman-node", "pointman-node", "sudo", "su", "doas"].contains(&first) {
            return false;
        }
    }
    true
}

// ------------------------------------------------------------------------------- the board, as MCP

/// Where an agent's board token comes from (wake.py's `_board`): its token file (an agent spawned
/// from the board), else its project's `message-board` server in `~/.claude.json`, else the user's.
pub struct Board {
    pub claude_json: PathBuf,
    pub agents_dir: PathBuf,
}

/// The token in the board's server entry: the remote /mcp's Authorization header, or `pointman mcp`'s
/// MB_TOKEN (the Python `pointman mcp`'s MB_BOARD_TOKEN is gone, MB-379).
pub fn token_of(server: &Value) -> Option<String> {
    crate::cli::board::channel::board_of(server).map(|(_, t)| t)
}

impl Board {
    pub fn default_sources() -> Board {
        Board { claude_json: config::home().join(".claude.json"), agents_dir: config::agents_dir() }
    }

    /// The agent's token and its project's local-scope MCP servers.
    pub fn find(&self, handle: &str, folders: &[&Path]) -> (Option<String>, Map<String, Value>) {
        let d: Value =
            std::fs::read(&self.claude_json).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        let project = folders.iter().find_map(|f| d.get("projects").and_then(|p| p.get(f.to_string_lossy().as_ref())));
        let local: Map<String, Value> =
            project.and_then(|p| p.get("mcpServers")).and_then(Value::as_object).cloned().unwrap_or_default();
        let from_file = std::fs::read_to_string(self.agents_dir.join(format!("{handle}.token")))
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        // the board's entry under its new name or its old one (MB-115)
        let token = from_file
            .or_else(|| local.get("pointman").or_else(|| local.get("message-board")).and_then(token_of))
            .or_else(|| {
                d.pointer("/mcpServers/pointman").or_else(|| d.pointer("/mcpServers/message-board")).and_then(token_of)
            });
        (token, local)
    }
}

/// This node's relay, as a session's board: `pointman-node mcp --socket <this node's socket>`.
pub struct Relay {
    pub exe: PathBuf,
    pub socket: PathBuf,
    pub machine: String,
}

/// The `--mcp-config` for a wake: the board through the relay as the agent, plus (for `mcp =
/// "board"`) the project's own servers (its `.mcp.json`, then its local-scope ones), as wake.py's
/// `board_mcp_config` / `board_override` make them. True when it's the only config (strict).
pub fn mcp_config(
    wake: &Wake,
    token: &str,
    relay: &Relay,
    dot_mcp: Map<String, Value>,
    local: Map<String, Value>,
) -> (Value, bool) {
    let board = json!({"type": "stdio", "command": relay.exe, "args": ["mcp", "--socket", relay.socket],
                       "env": {"MB_TOKEN": token, "MB_SESSION": wake.session_id, "MB_MACHINE": relay.machine}});
    match wake.mcp {
        Mcp::All => (json!({"mcpServers": {"message-board": board}}), false),
        Mcp::Board => {
            // `pointman` (MB-115): strict, so this is the session's only config and the name is ours
            let mut servers = dot_mcp;
            servers.extend(local.into_iter().filter(|(k, _)| !BOARD_NAMES.contains(&k.as_str())));
            servers.insert("pointman".into(), board);
            (json!({"mcpServers": servers}), true)
        }
    }
}

/// The gateway's name in a session's MCP config: its tools are `mcp__pointman-tools__list_tools` and `…call_tool`.
pub const GATEWAY_NAME: &str = "pointman-tools";

/// The servers this node serves itself, an installed extension's MCP server each: every run gets them beside the
/// board's (James, thread 6914 [9828]: with Spacesheep installed, every agent uses it, and its instructions with it),
/// through the node as the agent: its person's sign-in, or a sign-in tool until there is one (MB-256; cairn, thread
/// 2800 [3711]). The workspace's own servers come from core's records (mcp_records.rs), never from this machine's
/// Claude Code config.
///
/// And the gateway (EXT-174), `pointman-tools`: the workspace's servers the agent is given, read at each call, so one
/// granted mid-turn works at once.
pub fn served_servers(token: &str, exe: &Path, (served, socket): &(Vec<String>, PathBuf)) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert(
        GATEWAY_NAME.into(),
        json!({"type": "stdio", "command": exe, "args": ["mcp", "--gateway", "--socket", socket],
               "env": {"MB_TOKEN": token}}),
    );
    for name in served {
        if !BOARD_NAMES.contains(&name.as_str()) {
            out.insert(
                name.clone(),
                json!({"type": "stdio", "command": exe, "args": ["mcp", "--server", name, "--socket", socket],
                       "env": {"MB_TOKEN": token}}),
            );
        }
    }
    out
}

/// The MCP servers this machine's own config gives a session in `folder`: user scope, the folder's local
/// scope and its `.mcp.json` (wake.py's `machine_servers`). A session is denied those it wasn't given.
pub fn machine_servers(claude_json: &Path, folder: &Path) -> Vec<String> {
    let d: Value = std::fs::read(claude_json).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let mut out: Vec<String> = Vec::new();
    let mut add = |m: Option<&serde_json::Map<String, Value>>| {
        for k in m.map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default() {
            if !out.contains(&k) {
                out.push(k);
            }
        }
    };
    add(d["mcpServers"].as_object());
    add(d["projects"][folder.to_string_lossy().as_ref()]["mcpServers"].as_object());
    add(Some(&dot_mcp(folder)));
    out
}

/// The project's `.mcp.json` servers.
pub fn dot_mcp(folder: &Path) -> Map<String, Value> {
    std::fs::read(folder.join(".mcp.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("mcpServers").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

/// The board's channel's MCP server name in a resident session. Not James's `pointman-channel` (his
/// `claude()` in ~/.zshrc, thread 1018 [5638]): a session keeps to its servers by name, so his user-scope
/// entry could load under ours and attach as him (patchbay, 1018 [5697]). His sees the flag doesn't name it.
pub const CHANNEL: &str = "pointman-agent-channel";

/// Claude Code's flag that loads a channel that isn't on its allowlist.
pub const DEV_CHANNELS: &str = "--dangerously-load-development-channels";

/// The board's channel for a resident session: `pointman channel` as the agent (its own token), so
/// core attaches it as the agent's member and its posts arrive in the session. It tells this node each post's
/// channel (`session.channel`, EXT-131): `--socket` names the node's socket when it isn't the default one, as the
/// hooks' command does ([`crate::hooks::named_socket`]).
pub fn channel_server(exe: &Path, socket: Option<&Path>, board_url: &str, token: &str) -> Value {
    let mut args = vec![json!("channel"), json!("--name"), json!(CHANNEL)];
    if let Some(socket) = socket {
        args.extend([json!("--socket"), json!(socket)]);
    }
    json!({"type": "stdio", "command": exe, "args": args,
           "env": {"POINTMAN_BOARD_URL": board_url, "POINTMAN_BOARD_TOKEN": token}})
}

/// Written owner-only (it holds the agent's token), one per agent.
#[cfg(unix)]
pub fn write_mcp_config(dir: &Path, handle: &str, config: &Value) -> Result<PathBuf, String> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{handle}.json"));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("writing the MCP config: {e}"))?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    f.write_all(config.to_string().as_bytes()).map_err(|e| format!("writing the MCP config: {e}"))?;
    Ok(path)
}

/// Windows: the MCP config holds the agent's token, owner-only, which isn't there yet (MB-361).
#[cfg(windows)]
pub fn write_mcp_config(dir: &Path, handle: &str, _config: &Value) -> Result<PathBuf, String> {
    Err(crate::compat::not_yet(&format!("writing {}", dir.join(format!("{handle}.json")).display())).to_string())
}

/// argv for a wake: the prompt first (`--mcp-config` takes several values and would swallow it),
/// then only flags built here.
/// Pointman's command line, which every Claude Code session the node starts may run with no prompt
/// (James, thread 2318 [3138], [3151]; as the Python node's wake.CLI_TOOLS): `pointman`'s commands but
/// those that act with your token (`secrets` but its `run` among them) or change what this node lets run,
/// and core's own server commands, which still ask. Each by its one name (James, thread 868 [5730]).
/// Checked with Claude Code: one `--allowedTools=` argument takes these rules, spaces and all.
pub const CLI_COMMANDS: [&str; 11] = [
    "post",
    "push",
    "projects",
    "secrets run",
    "mcp",
    "channel",
    "machine fingerprint",
    // not `allow` or `devices` (an agent would widen what its own node lets run, or pin a device; pm-cli,
    // 4555 [4714]), `node service`, `spawn` (a session as another agent), `run` (whose allowlist file an
    // agent could choose), nor init, add, upgrade or remove (with --nodes they act as the owner)
    "restart",
    // not `agents register`, which acts as the person (#board-eng [7940])
    "agents list",
    "list",
    "status",
];

/// Claude Code's flag that loads only the `--mcp-config` given, none of its own config's servers.
pub const STRICT: &str = "--strict-mcp-config";

/// The board's MCP server, by its new name and its old one (MB-115; James, thread 2650 [2703]).
pub const BOARD_NAMES: [&str; 2] = ["pointman", "message-board"];

/// The board's own tools under either name: woken runs call it `pointman`, a person's entry may not yet.
pub fn board_tools() -> Vec<String> {
    BOARD_NAMES.iter().map(|n| format!("mcp__{n}")).collect()
}

pub fn cli_tools() -> Vec<String> {
    CLI_COMMANDS.iter().map(|c| format!("Bash(pointman {c}:*)")).collect() // `mb` is gone (MB-232)
}

/// `settings`: the session's, its hooks and (when its servers are kept to its config) the rules that keep it to
/// them. `strict`: `--strict-mcp-config` too, so no other MCP config loads (`~/.claude.json`'s user scope among
/// them); not for a session granted a claude.ai connector, which strict mode would drop (connectors.rs), so its
/// settings keep it to its servers instead. `channel`: a resident session loads the board's channel
/// ([`CHANNEL`], in its MCP config).
pub fn argv(
    claude: &Path,
    wake: &Wake,
    mcp_file: &Path,
    settings: Option<&Value>,
    channel: bool,
    strict: bool,
) -> Vec<String> {
    // a prompt is never read as a flag
    let prompt = if wake.prompt.starts_with('-') { format!(" {}", wake.prompt) } else { wake.prompt.clone() };
    let mut a = vec![
        claude.to_string_lossy().into_owned(),
        prompt,
        "--permission-mode".into(),
        wake.permission_mode.clone(),
        "--name".into(),
        format!("board @{}", wake.handle),
    ];
    // one argument, so Claude Code's variadic option can't take in (or misread) what follows. Pointman's
    // own CLI is always allowed: the node adds it here, never core (James, thread 2318 [3138])
    let mut tools = wake.allowed_tools.clone();
    for t in board_tools().into_iter().chain(cli_tools()) {
        if !tools.contains(&t) {
            tools.push(t);
        }
    }
    a.push(format!("--allowedTools={}", tools.join(",")));
    a.push("--mcp-config".into());
    a.push(mcp_file.to_string_lossy().into_owned());
    if strict {
        a.push(STRICT.into());
    }
    if let Some(s) = settings {
        a.push("--settings".into());
        a.push(s.to_string());
    }
    if channel {
        a.push(DEV_CHANNELS.into());
        a.push(format!("server:{CHANNEL}"));
    }
    for d in &wake.add_dirs {
        // one argument each: --add-dir takes several values and would swallow what follows
        a.push(format!("--add-dir={}", d.display()));
    }
    a.push(if wake.resume { "--resume" } else { "--session-id" }.into());
    a.push(wake.session_id.clone());
    if let Some(m) = &wake.model {
        a.push("--model".into());
        a.push(m.clone());
    }
    a
}

/// This machine's `claude` (wake.py's `find_claude`): the person's own, else the node's copy (harnesses.rs).
pub fn find_claude() -> Option<PathBuf> {
    crate::harnesses::Search::here(None).find(claude::HARNESS.name)
}

// ------------------------------------------------------------------------------- runs

/// A run the node finishes: core made it before it sent the command. Its agent's session is what it watches.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct Run {
    run_id: i64,
    handle: String,
    started: f64,
    seen_working: bool,
}

/// How a run ends, from its session's state: done once idle after working (or after the grace),
/// failed if the session closed before it worked. None: not yet.
pub fn run_end(state: State, seen_working: bool, elapsed: f64) -> Option<(&'static str, Option<&'static str>)> {
    match state {
        State::Working | State::Blocked => None,
        State::Idle if seen_working || elapsed > GRACE_SECS => Some(("done", None)),
        State::Idle => None,
        State::Exited | State::Missing if elapsed > 5.0 => Some(if seen_working {
            ("done", None)
        } else {
            ("failed", Some("its session closed before it started work"))
        }),
        State::Exited | State::Missing => None,
    }
}

/// How long a working session may say nothing with no tool going before it's taken for hung (MB-941): 3× Claude
/// Code's own 10-minute request timeout, so no model call that's still answering lasts it. Each tool's start stops
/// the clock and its end starts it again. `POINTMAN_RUN_HUNG_AFTER` (seconds) for tests.
pub const HUNG_AFTER: f64 = 1800.0;

/// Whether a run's session is hung: working, and quiet since `quiet` (status.rs's `quiet_since`: None while a tool
/// is going, or for a session whose hooks never say one started; its run's start for one that never said anything,
/// status.rs's `silent`) for longer than [`HUNG_AFTER`].
pub fn hung(state: State, quiet: Option<f64>, now: f64) -> bool {
    let after = std::env::var("POINTMAN_RUN_HUNG_AFTER").ok().and_then(|v| v.parse().ok()).unwrap_or(HUNG_AFTER);
    state == State::Working && quiet.is_some_and(|at| now - at > after)
}

/// How Claude Code answers a prompt when its `--model` isn't one it can use (`sonnet-5.5`). The warning
/// it prints before that (`"x" isn't described by this version's model catalog`) is only a warning.
const MODEL_ERROR: &str = "There's an issue with the selected model";

/// Claude Code's model error as it says it, on one line, when it's the reply to the last prompt on a
/// session's screen. Prompts show as `❯ ` and the text, replies as `⏺ ` and lines indented under it;
/// older turns above the last prompt (a resumed session's) aren't this run's. Its advice to run
/// /model, which is a person's to take, is left off. None for any other reply.
pub fn model_error(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().collect();
    // the prompt box at the bottom, between the last two rules, isn't the conversation
    let rules: Vec<usize> = (0..lines.len()).filter(|&i| is_rule(lines[i])).collect();
    let end = match rules.as_slice() {
        [.., box_top, _] | [box_top] => *box_top,
        [] => lines.len(),
    };
    let talk = &lines[..end];
    let reply = &talk[talk.iter().rposition(|l| l.starts_with("❯ ")).map_or(0, |i| i + 1)..];
    let at = reply.iter().position(|l| l.strip_prefix("⏺ ").is_some_and(|r| r.starts_with(MODEL_ERROR)))?;
    let mut said = reply[at]["⏺ ".len()..].trim().to_string();
    for l in reply[at + 1..].iter().take_while(|l| l.starts_with("  ") && !l.trim().is_empty()) {
        said.push(' ');
        said.push_str(l.trim());
    }
    Some(said.split(" Run /model").next().unwrap_or_default().trim().to_string())
}

/// A rule across the screen, as Claude Code draws above and below its prompt box.
fn is_rule(line: &str) -> bool {
    let l = line.trim();
    l.chars().count() >= 10 && l.chars().all(|c| c == '─')
}

/// What `wakes.json` keeps. Per-thread sessions' entries from before one session per agent were under
/// `sessions` and `launched`: those are left unread, so none of them is resumed or moved.
#[derive(Serialize, Deserialize, Default)]
struct Kept {
    runs: Vec<Run>,
    /// The session id each agent was woken with, for reports when its hooks haven't said one.
    #[serde(default)]
    session_ids: BTreeMap<String, String>,
    /// How each resident session was started, to start it again on another account.
    #[serde(default)]
    residents: Vec<Launched>,
    /// Each agent's harness and its latest run's channel, for extensions' `agents.sessions`.
    #[serde(default)]
    latest: BTreeMap<String, Latest>,
}

/// What the node last started an agent's session for ([`Waker::agent_sessions`]): its harness, the channel of the
/// wake (0 for none: one moved in with no post waiting, or kept before the flatter board) and the folder it runs in
/// ("" from before folders were kept). A resident session's later posts come as `agent.prompt`, each naming its
/// channel, or through the board's channel, which tells the node theirs (`session.channel`): either moves `channel`
/// (EXT-131).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct Latest {
    harness: String,
    #[serde(default)]
    channel: u64,
    /// where an agent's review opens when it names no folder (docs/dev/review.md, "Opening one"; EXT-23)
    #[serde(default)]
    folder: String,
}

/// How a resident session was started (James, thread 1018 [5621]: a `/rota swap` left every resident
/// session on the old account): its command line to resume it (no first prompt, `--resume`), what the
/// hooks are asked, and the account they put it on. Its env here is the node's own (run id, PATH); the
/// hooks' (a token) is asked again each time and never kept.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
struct Launched {
    handle: String,
    argv: Vec<String>,
    folder: String,
    label: String,
    env: BTreeMap<String, String>,
    harness: String,
    model: Option<String>,
    connectors: Vec<String>,
    account: Option<String>,
    /// When it last moved, so a session doesn't move again at once.
    #[serde(default)]
    moved_at: f64,
    /// The build of the node that started it ([`build_of`]): "" for one from before builds were kept.
    #[serde(default)]
    build: String,
    /// `board` or `all`, as its wake said; None from before it was kept (its command line says).
    #[serde(default)]
    mcp: Option<String>,
    /// The workspace's MCP servers for it as core last gave them (mcp_records.rs): its MCP file and flags are
    /// made again from these whenever it starts again (a restart, or a move to another account).
    #[serde(default)]
    records: Vec<crate::mcp_records::Record>,
    /// Whether it was running when the node last saw it: false once it ended on its own (`/exit`), so the node
    /// doesn't bring it back at start ([`Waker::resume_at_start`]). Stopped, despawned or moved away, it isn't
    /// kept at all.
    #[serde(default = "yes")]
    running: bool,
    /// The profile it was spawned from, as its wake said: a restart's command line keeps its rules and skills.
    #[serde(default)]
    profile: Option<String>,
}

fn yes() -> bool {
    true
}

impl Launched {
    /// What the hooks are asked for it: the waker's fields, as for a run.
    fn info(&self) -> Value {
        json!({"handle": self.handle, "harness": self.harness, "folder": self.folder, "model": self.model,
               "connectors": self.connectors})
    }

    /// Its servers, as its wake said: `board` unless it said `all`. One kept from before this was kept says by its
    /// command line, whose `--settings` kept a `board` session to its servers.
    fn mcp(&self) -> Mcp {
        match self.mcp.as_deref() {
            Some("all") => Mcp::All,
            Some(_) => Mcp::Board,
            None => {
                let settings = self.argv.windows(2).find(|w| w[0] == "--settings").map(|w| w[1].as_str());
                let kept = settings
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .is_some_and(|s| s.get("allowedMcpServers").is_some());
                if kept {
                    Mcp::Board
                } else {
                    Mcp::All
                }
            }
        }
    }

    /// As a wake to resume it, for its MCP config: what it was started with, and core's records for it now.
    fn as_wake(&self, session_id: &str) -> Wake {
        Wake {
            run_id: 0,
            handle: self.handle.clone(),
            channel: 0,
            person: String::new(),
            folder: self.folder.clone(),
            harness: self.harness.clone(),
            model: self.model.clone(),
            mcp: self.mcp(),
            permission_mode: "auto".into(),
            allowed_tools: Vec::new(),
            session_id: session_id.to_string(),
            resume: true,
            prompt: "(restarted)".into(),
            profile: self.profile.clone(),
            missing: Vec::new(),
            notes: String::new(),
            add_dirs: Vec::new(),
            mcp_servers: self.connectors.clone(),
            mcp_records: self.records.clone(),
            permissions: Vec::new(),
            resident: true,
        }
    }
}

fn mcp_word(mcp: Mcp) -> String {
    if mcp == Mcp::All { "all" } else { "board" }.into()
}

/// A session as [`Waker::configure`] makes it: the wake as the node takes it, its folder resolved, its
/// command line and env, and its MCP servers by name.
struct Configured {
    wake: Wake,
    folder: PathBuf,
    argv: Vec<String>,
    env: Vec<(String, String)>,
    servers: Vec<String>,
    /// Its harness's.
    spec: &'static dyn crate::harnessspec::HarnessSpec,
    /// The node's guidance when its harness took it apart from the prompt (Claude Code's system prompt file), for
    /// a call's system file, which takes that file's place.
    apart: String,
}

/// A Claude Code session moved into the node (`pointman agents move`, MB-418): the agent, the folder it
/// runs in, its conversation, and its settings in core's registry (core's answer to registering it), so it
/// starts as core's later wakes start it.
#[derive(Debug, Clone, Default)]
pub struct MoveSpec {
    pub handle: String,
    pub folder: String,
    pub session_id: String,
    pub model: Option<String>,
    /// `board` or `all`, as the registry says
    pub mcp: String,
    pub mcp_servers: Vec<String>,
    /// The workspace's MCP servers for it on this machine, in core's answer (mcp_records.rs).
    pub mcp_records: Vec<crate::mcp_records::Record>,
    pub permissions: Vec<String>,
    /// A conversation that's never been: started with `--session-id`, not resumed.
    pub fresh: bool,
    /// Its board token comes later (core gives a moved agent one of its own when it moves): a check that
    /// changes nothing takes none here as fine.
    pub token_later: bool,
}

impl MoveSpec {
    /// As a wake to resume it, with no prompt: the node builds its config as it does a wake's.
    fn wake(&self) -> Result<Wake, String> {
        if !sessions::valid_handle(&self.handle) {
            return Err(format!("{:?} isn't a handle this node runs", self.handle));
        }
        if !valid_uuid(&self.session_id) {
            return Err("the session id isn't a UUID".into());
        }
        if let Some(m) = self.model.as_deref().filter(|m| !valid_model(m)) {
            return Err(format!("{m:?} isn't a model name"));
        }
        let mcp = match self.mcp.as_str() {
            "" | "board" => Mcp::Board,
            "all" => Mcp::All,
            other => return Err(format!("mcp {other:?}: board or all")),
        };
        Ok(Wake {
            run_id: 0,
            handle: self.handle.clone(),
            channel: 0,
            person: String::new(),
            folder: self.folder.clone(),
            harness: claude::HARNESS.name.into(),
            model: self.model.clone(),
            mcp,
            permission_mode: "auto".into(),
            allowed_tools: Vec::new(),
            session_id: self.session_id.clone(),
            resume: !self.fresh,
            // argv's first argument, which resume_argv drops: a moved session starts with no prompt
            prompt: "(moved)".into(),
            profile: None,
            missing: Vec::new(),
            notes: String::new(),
            add_dirs: Vec::new(),
            mcp_servers: self.mcp_servers.clone(),
            mcp_records: self.mcp_records.clone(),
            permissions: self.permissions.clone(),
            resident: true,
        })
    }
}

/// What a move's check found: where it would start, the MCP servers it would have, and those of this machine's
/// Claude Code config for its folder it wouldn't (it has what core granted it, as a woken one does).
#[derive(Debug, Clone, PartialEq)]
pub struct MovePlan {
    pub folder: PathBuf,
    pub servers: Vec<String>,
    pub left_out: Vec<String>,
}

/// The servers of this machine's config a session wouldn't have: neither its own nor the board's under any
/// name (a person's `pointman-channel` is the board's channel, which it has as [`CHANNEL`]).
fn left_out(machine: &[String], servers: &[String]) -> Vec<String> {
    machine
        .iter()
        .filter(|m| !servers.contains(m) && !BOARD_NAMES.contains(&m.as_str()) && !m.starts_with("pointman-"))
        .cloned()
        .collect()
}

/// A resident command line (`argv`, prompt first) to resume its session: the same, without the prompt,
/// `--resume` in place of `--session-id`.
fn resume_argv(argv: &[String]) -> Vec<String> {
    argv.iter()
        .enumerate()
        .filter(|(i, _)| *i != 1)
        .map(|(_, a)| if a == "--session-id" { "--resume".to_string() } else { a.clone() })
        .collect()
}

/// A kept command line with `settings` as its `--settings`, given what it had there (its servers' rules)
/// without the hooks: one from before the node gave its sessions settings gets them after `--mcp-config`,
/// where [`argv`] puts them.
fn with_settings(argv: &[String], settings: impl FnOnce(Option<Value>) -> Value) -> Vec<String> {
    let mut a = argv.to_vec();
    match a.iter().position(|x| x == "--settings").filter(|i| i + 1 < a.len()) {
        Some(i) => {
            let mut had = serde_json::from_str::<Value>(&a[i + 1]).ok().filter(Value::is_object);
            if let Some(m) = had.as_mut().and_then(Value::as_object_mut) {
                m.remove("hooks");
            }
            a[i + 1] = settings(had).to_string();
        }
        None => {
            let at = a.iter().position(|x| x == "--mcp-config").map_or(a.len(), |i| (i + 2).min(a.len()));
            a.splice(at..at, ["--settings".to_string(), settings(None).to_string()]);
        }
    }
    a
}

/// A kept command line with `settings` as its `--settings` and `--strict-mcp-config` after its `--mcp-config` when
/// `strict` (and nowhere when not).
fn with_mcp_flags(argv: &[String], settings: &Value, strict: bool) -> Vec<String> {
    let mut a: Vec<String> = with_settings(argv, |_| settings.clone()).into_iter().filter(|x| x != STRICT).collect();
    if strict {
        let at = a.iter().position(|x| x == "--mcp-config").map_or(a.len(), |i| (i + 2).min(a.len()));
        a.insert(at, STRICT.into());
    }
    a
}

/// Which build of the node a program file is: its inode, size and modification time, so an install (a new
/// file renamed over the old) or a build written in place is another. None when it can't be read.
#[cfg(unix)]
pub fn build_of(exe: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(exe).ok()?;
    Some(format!("{:x}-{:x}-{:x}.{:x}", m.ino(), m.size(), m.mtime(), m.mtime_nsec()))
}

/// Windows: its size and modification time (no inode there).
#[cfg(windows)]
pub fn build_of(exe: &Path) -> Option<String> {
    let m = std::fs::metadata(exe).ok()?;
    let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(format!("{:x}-{:x}.{:x}", m.len(), at.as_secs(), at.subsec_nanos()))
}

/// The account a session should move to: the hooks' pick when it isn't the one it's on. A session the
/// hooks never placed runs on the machine's own login (rota's `default`).
fn move_to(on: Option<&str>, pick: Option<&str>) -> Option<String> {
    let pick = pick?;
    (on.unwrap_or("default") != pick).then(|| pick.to_string())
}

/// How often idle resident sessions are checked against the hooks' pick, and how long one that moved stays.
const FOLLOW_EVERY: Duration = Duration::from_secs(30);
const MOVED_STAYS: f64 = 120.0;
/// How long a wake waits for the agent's run that's finished its turn to end, before it's refused.
const RUN_ENDING_WAIT: Duration = Duration::from_secs(20);
/// How long a prompt its run couldn't take waits for that run to end, so its refusal can say so ([`RUN_ENDED`]).
const PROMPT_ENDING_WAIT: Duration = Duration::from_secs(5);
/// A refused `agent.prompt`'s `result.reason` when the `claude -p` run it was for has ended here: core then wakes the
/// agent with those posts in a new run at once (MB-520). Before, they waited for its next new post, as the run's
/// end had reached core before the refusal did (upnode's AP6 end to end, thread 7431 [13486]).
pub const RUN_ENDED: &str = "run_ended";

/// An `agent.*` command's params, read through its kind's message.
enum Job {
    Wake(AgentWakeParams),
    Prompt(AgentPromptParams),
    Stop(AgentStopParams),
}

/// A wake's result: its session's state.
fn woke(state: &str) -> Value {
    jobparams::value(&AgentWakeResult { state: Some(state.into()), ..Default::default() })
}

/// A prompt's result: its session's state.
fn prompted(state: &str) -> Value {
    jobparams::value(&AgentPromptResult { state: Some(state.into()), ..Default::default() })
}

/// Why an `agent.*` command wasn't done, and for a prompt its run had ended for, [`RUN_ENDED`].
struct Refused {
    why: String,
    reason: Option<&'static str>,
}

impl From<String> for Refused {
    fn from(why: String) -> Refused {
        Refused { why, reason: None }
    }
}

impl From<&str> for Refused {
    fn from(why: &str) -> Refused {
        why.to_string().into()
    }
}
/// A wake this slow says where its time went.
const SLOW_WAKE: Duration = Duration::from_secs(1);
/// How long `/exit` has to end a session being restarted.
const RESTART_EXIT_WAIT: Duration = Duration::from_secs(30);
/// A subagent that ran a tool this lately may still be working in the background: its session isn't restarted.
const SUBAGENT_QUIET: f64 = 120.0;
/// The longest a wake or prompt waits on an `mcp.changed` for its agent: a restart's `/exit`, and its start.
const MCP_GATE_WAIT: Duration = Duration::from_secs(120);

/// Where a `claude -p` run's stream and errors are kept: the Python node's place on a Mac, so what reads
/// them (bench/wake_split.py) still finds them; the node's state elsewhere.
pub fn run_logs(state_dir: &Path) -> PathBuf {
    let mac = config::home().join("Library/Logs/message-board/runs");
    // only the node's own state dir: a node started elsewhere (a test's) keeps its runs to itself
    if state_dir == config::home().join(".local/state/message-board") && mac.parent().is_some_and(Path::is_dir) {
        mac
    } else {
        state_dir.join("runs")
    }
}

/// Where each agent's MCP config goes (`<handle>.json`, owner-only: it holds the agent's token).
pub fn mcp_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("agents-mcp")
}

pub struct Options {
    pub allow_file: PathBuf,
    /// Where a wake's harness is found (harnesses.rs): the claude `--claude-bin` names, the person's own, the node's copy.
    pub harnesses: crate::harnesses::Search,
    pub board: Board,
    pub relay: Relay,
    /// Where MCP configs and the runs file go.
    pub state_dir: PathBuf,
    /// Where extensions are installed: behaviours are read from there (agent.toml's `extensions_dir`).
    pub extensions_dir: PathBuf,
    /// The extensions' state folder, whose `enabled.json` says which are turned off.
    pub extension_state: PathBuf,
    pub poll: Duration,
    /// Core's URL (agent.toml's `server`), for the board's channel in resident sessions.
    pub board_url: String,
    /// This machine's vault, whose key opens the secrets core's MCP servers name (mcp_records.rs).
    pub vault: Option<Arc<crate::secrets::Vault>>,
}

/// A run in the list of those being started, until its wake is done.
struct Starting {
    runs: Arc<Mutex<HashMap<i64, usize>>>,
    run: i64,
}

impl Starting {
    fn new(runs: &Arc<Mutex<HashMap<i64, usize>>>, run: i64) -> Self {
        *runs.lock().unwrap().entry(run).or_default() += 1; // core may send one wake twice
        Starting { runs: runs.clone(), run }
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        let mut runs = self.runs.lock().unwrap();
        if let Some(n) = runs.get_mut(&self.run) {
            *n -= 1;
            if *n == 0 {
                runs.remove(&self.run);
            }
        }
    }
}

pub struct Waker {
    opts: Options,
    sessions: Arc<Sessions>,
    stream: Arc<Stream>,
    /// Runs of agents that aren't resident, as `claude -p` (runs.rs).
    pub runs: Arc<crate::runs::Runs>,
    live: Mutex<HashMap<i64, Run>>,
    /// The session id each agent was woken with.
    known: Mutex<HashMap<String, String>>,
    /// Each agent's harness and latest run's channel, by handle ([`Latest`]).
    latest: Mutex<HashMap<String, Latest>>,
    /// The MCP servers this node serves sessions itself ([`Waker::set_served`]).
    served: Mutex<Option<Served>>,
    /// How each resident session was started ([`Launched`]), by handle.
    launched: Mutex<HashMap<String, Launched>>,
    /// Held while a resident session moves to another account, so a prompt for it waits.
    moving: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    following: std::sync::atomic::AtomicBool,
    /// Runs being started: core sends their posts as prompts before the node has them going.
    starting: Arc<Mutex<HashMap<i64, usize>>>,
    /// Held by a wake through to its run's start, by handle.
    waking: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// By handle, agents being moved into the node (moves.rs): what core sent for one meanwhile, which goes
    /// into its session once it's here.
    held: Mutex<HashMap<String, Vec<Held>>>,
    /// What sessions' hooks say: told which agent each session it starts is.
    status: std::sync::OnceLock<Arc<crate::status::Status>>,
    /// By handle, held by an `mcp.changed` for the agent from the moment the node takes the job until its session has
    /// the new servers (or is left to restart when idle): a post core sent after it waits ([`Waker::hold_for_mcp`]).
    mcp_gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// This node's build ([`build_of`] its program as it started), kept with each session it starts.
    build: String,
    /// By handle: the profile its last wake asked for, if this node lacks it (node health says so).
    pub missing_profiles: Arc<Mutex<BTreeMap<String, String>>>,
}

/// How [`Waker::restart`] went.
#[derive(Debug, Clone, PartialEq)]
pub enum Restarted {
    /// Resumed in its pane with this build's settings.
    InPlace { pane: String },
    /// One this node doesn't remember starting (no command line kept): put away, for core to start at its
    /// next post as this build starts any.
    PutAway,
    /// Not now: what it's doing (working, blocked, answering a post, someone typing in it).
    NotNow(String),
    /// Its session isn't open (closed, or its program ended): core starts it at its next post.
    Closed,
}

/// A wake or prompt for an agent being moved into the node, kept until it's here.
enum Held {
    Wake(Box<Wake>),
    Prompt { run: Option<i64>, text: String, person: String },
}

/// The MCP servers running in this node's extensions (extensions/mcp.rs: Spacesheep), by name, and the
/// socket their sessions connect to.
pub type Served = Arc<dyn Fn() -> (Vec<String>, PathBuf) + Send + Sync>;

/// A session as a report says it: handle, state, session id.
type Said = (String, &'static str, Option<String>);

/// What the last report said, to send only changes.
#[derive(Default)]
struct Reported {
    sessions: Option<Vec<Said>>,
    generation: u64,
    told_404: bool,
}

impl Waker {
    /// The sessions this node started on another account than the machine's own login (rota's pick), by
    /// session id: what their channels' logs say is about that account's org (health/accounts.rs).
    pub fn sessions_on_other_accounts(&self) -> std::collections::HashSet<String> {
        let launched = self.launched.lock().unwrap();
        let known = self.known.lock().unwrap();
        launched
            .values()
            .filter(|l| l.account.as_deref().is_some_and(|a| a != "default"))
            .filter_map(|l| known.get(&l.handle).cloned())
            .collect()
    }

    /// Which of this node's agents each session is, by session id (the sessions report names them).
    pub fn agents_by_session(&self) -> HashMap<String, String> {
        self.known.lock().unwrap().iter().map(|(h, id)| (id.clone(), h.clone())).collect()
    }

    /// Extensions' `agents.sessions` (docs/dev/extensions.md; thread 6914 [15581]): each agent this machine wakes
    /// (wake.toml's and those with a token file here, as reports count them, and each resident session it started)
    /// that the node has woken, sorted. Its harness, the session id it resumes (in a Claude Code run,
    /// `$CLAUDE_CODE_SESSION_ID`), its latest run's channel and the folder that run started in (EXT-23). Harness, channel
    /// and folder are null for one not woken since the node began keeping them. Which of them an extension acts
    /// for is its own setting, never the node's (patchbay, thread 6914 [15598]). Each by its handle, its `agent` with
    /// both halves once the node has its id (members.rs).
    pub fn agent_sessions(&self, wake_toml: &Path) -> Vec<(String, AgentSessionOnMachine)> {
        let mut here = crate::reports::agents(wake_toml, &self.opts.board.agents_dir);
        // a resident whose token is the project's own (~/.claude.json), with no file here: shipwright on mac-m4, which
        // Spacesheep never listened for (EXT-72; talkext, thread 6914 [19482])
        here.extend(self.launched.lock().unwrap().keys().cloned());
        here.sort();
        here.dedup();
        let known = self.known.lock().unwrap().clone();
        let latest = self.latest.lock().unwrap().clone();
        here.iter()
            .filter_map(|handle| {
                let session_id = known.get(handle)?;
                let last = latest.get(handle);
                Some((handle.clone(), AgentSessionOnMachine {
                    agent: crate::members::member(handle).into(),
                    harness: last.map(|l| l.harness.clone()),
                    session_id: session_id.clone(),
                    channel: last.map(|l| l.channel).filter(|c| *c != 0).map(|c| wire::channel_id(c as i64)).into(),
                    folder: last.map(|l| l.folder.clone()).filter(|f| !f.is_empty()),
                    ..Default::default()
                }))
            })
            .collect()
    }

    /// Run `run`'s message for extensions' `agent.run` (EXT-198), as it starts: its agent (by handle) and session as
    /// `agents.sessions` names them, and the channel it was woken for. None for a run the node keeps no agent of.
    pub fn agent_run(&self, run: i64) -> Option<wire::AgentRunRequest> {
        let (handle, channel, session_id) = self.runs.who(run)?;
        let known = || self.known.lock().unwrap().get(&handle).cloned();
        Some(wire::AgentRunRequest {
            session_id: Some(session_id).filter(|s| !s.is_empty()).or_else(known)?,
            agent: MemberRef { name: handle, ..Default::default() }.into(),
            run: wire::run_id(run).into(),
            channel: (channel != 0).then(|| wire::channel_id(channel as i64)).into(),
            ..Default::default()
        })
    }

    /// An agent's own folders on this machine, as this node's own records have them, never as a job names them
    /// (MB-873): wake.toml's folder for it, the folder its latest session here started in and its resident one's
    /// (wakes.json), its private home (`<state>/homes/<harness>/<agent>`: an OpenCode agent's HOME) and its Claude Code
    /// scratch folder (`<claude_tmp>/<project>/<session id>`, footprint.rs). What a delivery or a share by it may
    /// send from here, besides the machine's own folders, but for one that is the home or holds it, and anything
    /// hidden under them (deliveries.rs's `sendable_from`). None for a handle this node has no record of.
    pub fn own_folders(&self, handle: &str, wake_toml: &Path, claude_tmp: &Path) -> Vec<PathBuf> {
        if !sessions::valid_handle(handle) {
            return vec![];
        }
        let mut out: Vec<PathBuf> = crate::cli::setup::load_wake(wake_toml, &crate::config::home())
            .ok()
            .and_then(|w| w.agent(handle).map(|a| a.dir.clone()))
            .into_iter()
            .collect();
        if let Some(last) = self.latest.lock().unwrap().get(handle) {
            out.push(PathBuf::from(&last.folder));
        }
        if let Some(l) = self.launched.lock().unwrap().get(handle) {
            out.push(PathBuf::from(&l.folder));
        }
        for harness in std::fs::read_dir(self.opts.state_dir.join("homes")).into_iter().flatten().flatten() {
            let home = harness.path().join(handle);
            if home.is_dir() {
                out.push(home);
            }
        }
        let session = self.known.lock().unwrap().get(handle).cloned();
        out.extend(session.and_then(|id| crate::footprint::scratch_of(claude_tmp, &id)));
        out.retain(|p| p.is_absolute());
        out.sort();
        out.dedup();
        out
    }

    /// An agent's session started here: the id it was woken with, its harness, the channel it was woken for (0:
    /// none, which keeps the one before) and its folder.
    fn started(&self, handle: &str, session_id: &str, harness: &str, channel: u64, folder: &Path) {
        self.known.lock().unwrap().insert(handle.into(), session_id.into());
        let mut latest = self.latest.lock().unwrap();
        let folder = folder.to_string_lossy().into_owned();
        let last =
            latest.entry(handle.into()).or_insert_with(|| Latest { harness: harness.into(), channel, folder: "".into() });
        last.harness = harness.into();
        last.folder = folder;
        if channel != 0 {
            last.channel = channel;
        }
    }

    /// New posts went into an agent's session or run: their channel is its latest from now on, so what it publishes
    /// next belongs there (`agents.sessions`; EXT-131). An agent this node hasn't started has no record to move, and
    /// a prompt that names no channel leaves it. Posts that come through the board's channel, not as a
    /// prompt, are told here by the channel (`session.channel` on the socket). Whether it moved.
    pub fn note_channel(&self, handle: &str, channel: Option<u64>) -> bool {
        let Some(channel) = channel.filter(|c| *c != 0) else {
            return false;
        };
        let moved = match self.latest.lock().unwrap().get_mut(handle) {
            Some(last) if last.channel != channel => {
                last.channel = channel;
                true
            }
            _ => false,
        };
        if moved {
            self.keep();
        }
        moved
    }

    pub fn new(opts: Options, sessions: Arc<Sessions>, stream: Arc<Stream>) -> Arc<Self> {
        let logs = run_logs(&opts.state_dir);
        let print = crate::runs::Runs::new(stream.clone(), logs);
        print.adopt(); // `claude -p` runs a previous node started: their keepers kept them going
        let build = build_of(&opts.relay.exe).unwrap_or_default();
        let w = Waker {
            build,
            opts,
            sessions,
            stream,
            runs: print,
            live: Mutex::default(),
            known: Mutex::default(),
            latest: Mutex::default(),
            served: Mutex::default(),
            starting: Arc::default(),
            waking: Mutex::default(),
            held: Mutex::default(),
            launched: Mutex::default(),
            moving: Mutex::default(),
            following: std::sync::atomic::AtomicBool::new(false),
            status: std::sync::OnceLock::new(),
            mcp_gates: Mutex::default(),
            missing_profiles: Arc::default(),
        };
        // the per-thread MCP configs from before one session per agent (`mcp/<handle>-<thread>.json`, each
        // with an agent's token): nothing starts from them any more
        let _ = std::fs::remove_dir_all(w.opts.state_dir.join("mcp"));
        // runs and sessions a previous run of the node was keeping
        if let Some(kept) = std::fs::read(w.kept_file()).ok().and_then(|b| serde_json::from_slice::<Kept>(&b).ok()) {
            if !kept.runs.is_empty() {
                info!("picking up {} run(s) the node was finishing", kept.runs.len());
            }
            w.live.lock().unwrap().extend(kept.runs.into_iter().map(|r| (r.run_id, r)));
            w.known.lock().unwrap().extend(kept.session_ids);
            w.latest.lock().unwrap().extend(kept.latest);
            w.launched.lock().unwrap().extend(kept.residents.into_iter().map(|l| (l.handle.clone(), l)));
        }
        Arc::new(w)
    }

    /// A run granted one of these MCP servers gets it through this node (MB-256), not as Claude Code's
    /// own entry, which may never have been signed in.
    pub fn set_served(&self, served: Served) {
        *self.served.lock().unwrap() = Some(served);
    }

    /// What sessions' hooks say: told now which agent each session the node knows is, and at each wake after.
    pub fn set_status(&self, status: Arc<crate::status::Status>) {
        let known = self.known.lock().unwrap().clone();
        let launched: Vec<String> = self.launched.lock().unwrap().keys().cloned().collect();
        for (handle, id) in &known {
            // a `claude -p` run going on is a run; anything else the node started for it, a session
            let resident = launched.contains(handle) || self.runs.has(handle).is_none();
            status.expect(id, handle, resident);
        }
        let _ = self.status.set(status);
    }

    /// The `--settings` of a Claude session the node starts: Claude Code's hooks always (hooks.rs), and what
    /// keeps it to its own servers when it's kept to them.
    fn session_settings(&self, servers: Option<Value>) -> Value {
        let mut settings = servers.filter(Value::is_object).unwrap_or_else(|| json!({}));
        let socket = crate::hooks::named_socket(&self.opts.relay.socket);
        settings["hooks"] = crate::hooks::settings(&crate::hooks::exe(), socket);
        settings
    }

    fn kept_file(&self) -> PathBuf {
        self.opts.state_dir.join("wakes.json")
    }

    fn keep(&self) {
        let kept = Kept {
            runs: self.live.lock().unwrap().values().cloned().collect(),
            session_ids: self.known.lock().unwrap().iter().map(|(h, id)| (h.clone(), id.clone())).collect(),
            residents: self.launched.lock().unwrap().values().cloned().collect(),
            latest: self.latest.lock().unwrap().iter().map(|(h, l)| (h.clone(), l.clone())).collect(),
        };
        let tmp = self.kept_file().with_extension("json.tmp");
        let wrote = std::fs::create_dir_all(&self.opts.state_dir)
            .and_then(|_| std::fs::write(&tmp, serde_json::to_vec(&kept).unwrap()))
            .and_then(|_| std::fs::rename(&tmp, self.kept_file()));
        if let Err(e) = wrote {
            warn!("keeping runs: {e}");
        }
    }

    fn track(&self, run_id: i64, handle: &str, working: bool) {
        self.live
            .lock()
            .unwrap()
            .insert(run_id, Run { run_id, handle: handle.into(), started: now(), seen_working: working });
        self.keep();
    }

    fn finish_run(&self, run_id: i64, status: &'static str, error: Option<String>) {
        self.finish(run_id, status, error, None, None, false)
    }

    /// A run's end to core: with `limit` when it stopped at its account's limit (limits.rs), and `context`, its
    /// session's size then and at its start (MB-897: core starts the next one fresh past 200k, as a `-p` run's, MB-684;
    /// or 200k past a start above that, MB-1135). `give_back`:
    /// its session never read what it was given (hung, MB-941), so core gives those posts back, as a refused wake's,
    /// and they wake the agent again.
    fn finish(
        &self,
        run_id: i64,
        status: &'static str,
        error: Option<String>,
        limit: Option<crate::limits::Limit>,
        context: Option<(u64, Option<u64>)>,
        give_back: bool,
    ) {
        self.live.lock().unwrap().remove(&run_id);
        self.keep();
        let mut body = json!({"status": status});
        if let Some(e) = &error {
            body["error"] = json!(e.chars().take(1000).collect::<String>());
        }
        if let Some(l) = &limit {
            body["limit"] = l.json();
        }
        if let Some((tokens, start)) = context {
            body["context_tokens"] = tokens.into();
            if let Some(start) = start {
                body["start_tokens"] = start.into();
            }
        }
        if give_back {
            body["give_back"] = true.into();
        }
        match &error {
            Some(e) => info!("run {run_id} {status}: {e}"),
            None => info!("run {run_id} {status}"),
        }
        let stream = self.stream.clone();
        tokio::spawn(async move {
            jobs::patch(&stream, &format!("/v1/node/runs/{run_id}"), &body, &format!("run {run_id}")).await
        });
    }

    /// An agent joins a voice call (docs/dev/call.md "Live sessions"; VOICE-6): core makes its run (`POST
    /// /v1/node/agents/{handle}/live`, which checks the pane is an open call here, that its person can see the
    /// thread, and that no run is going), answering what a wake carries, and its session starts as a run's: its
    /// own session resumed, given no first message, its words streaming to `out`. `{live, voice, voice_speed}`.
    pub async fn join_live(&self, j: LiveJoin, out: crate::runs::LiveOut) -> Result<AgentsJoinResponse, String> {
        let handle = j.agent.trim_start_matches('@').to_lowercase();
        if !sessions::valid_handle(&handle) {
            return Err(format!("{:?} isn't an agent's handle", j.agent));
        }
        if let Some(e) = j.effort.as_deref().filter(|e| !EFFORTS.contains(e)) {
            return Err(format!("effort {e:?}: one of {}", EFFORTS.join(", ")));
        }
        // one at a time per agent through to its run's start, as a wake; and one run per agent (pick 6)
        let lock = self.wake_lock(&handle);
        let _one = lock.lock().await;
        // core is asked even with a run going here: its refusal is what has the agent join once that ends (VOICE-39)
        let answer = self.live_run(&handle, &j).await?;
        let voice = answer["voice"].as_str().filter(|v| !v.is_empty()).map(str::to_string);
        let voice_speed = answer["voice_speed"].as_f64();
        let wake = parse_live(&answer)?;
        let run_id = wake.run_id;
        let started = match self.runs.has(&handle) {
            Some(run) => Err(format!("@{handle} has run {run} going: it can join once that ends")),
            None => self.start_live(wake, &j, out).await,
        };
        match started {
            Ok(()) => {
                Ok(AgentsJoinResponse { live: wire::run_id(run_id).into(), voice, voice_speed, ..Default::default() })
            }
            Err(why) => {
                self.finish_run(run_id, "failed", Some(why.clone()));
                Err(why)
            }
        }
    }

    /// Core's run for the agent's live session, and what a wake for it carries.
    async fn live_run(&self, handle: &str, j: &LiveJoin) -> Result<Value, String> {
        // a call hosted on another machine names the call alone (VOICE-23): a pane and a call together are refused
        let ask = match (&j.call, j.pane.is_empty()) {
            (Some(call), true) => json!({"call": call}),
            _ => json!({"pane": j.pane, "channel": j.channel}),
        };
        let body = serde_json::value::to_raw_value(&ask).expect("always encodes");
        let mut query = Map::new();
        query.insert("machine".into(), json!(self.opts.relay.machine));
        let path = format!("/v1/node/agents/{handle}/live");
        let r = self
            .stream
            .call("POST", &path, &query, &BTreeMap::new(), Some(&body))
            .await
            .map_err(|e| format!("asking core for @{handle}'s live session: {e}"))?;
        let v: Value = r.body.as_deref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        if r.status >= 300 {
            let said = v["error"]["message"].as_str().or(v["detail"].as_str()).map(str::to_string);
            return Err(said.unwrap_or_else(|| format!("core said {} to @{handle}'s live session", r.status)));
        }
        Ok(v)
    }

    /// A live session's start: configured as a wake's run is (its folder, harness, servers, hooks and account), with
    /// what the node adds to a run's first message (its persona, notes and behaviours) after its system prompt
    /// instead, then the call's instructions.
    /// The harness's sign-in files in step with the vault before it starts (AGC-93): one signed in on any machine is
    /// every machine's. Never stops the wake.
    async fn share_sign_in(&self, harness: &str) {
        let (Some(spec), Some(vault)) = (crate::harnessspec::named(harness), self.opts.vault.as_deref()) else {
            return;
        };
        if let Some((files, key)) = spec.shared_sign_in() {
            let home = crate::config::home();
            let machine = &self.opts.relay.machine;
            let state = &self.opts.state_dir;
            crate::signin_share::sync(&self.stream, vault, machine, &home, state, spec.harness().name, files, key).await;
        }
    }

    async fn start_live(&self, wake: Wake, j: &LiveJoin, out: crate::runs::LiveOut) -> Result<(), String> {
        let spec = crate::harnessspec::runnable(&wake.harness)?;
        if !spec.live() {
            let label = spec.harness().label;
            return Err(format!("@{}'s harness {label} can't join a call: it doesn't take words mid-turn", wake.handle));
        }
        self.mcp_settled(&wake.handle).await;
        self.share_sign_in(&wake.harness).await;
        let (wake, folder, argv, run_env, spec, apart) = crate::runs::off_runtime(|| -> Result<_, String> {
            let c = self.configure(wake, true, false)?;
            Ok((c.wake, c.folder, c.argv, c.env, c.spec, c.apart))
        })?;
        // never one conversation in two processes, as for a wake
        if wake.resume {
            let id = wake.session_id.clone();
            if let Some(pid) = crate::runs::off_runtime(|| spec.open_elsewhere(&id)) {
                if !self.open_here(&wake.handle).await {
                    let label = spec.harness().label;
                    return Err(format!(
                        "@{}'s conversation is open in another {label} process here (pid {pid})",
                        wake.handle
                    ));
                }
            }
        }
        if let (Some(status), true) = (self.status.get(), spec.hooks()) {
            status.started(&wake.session_id, &wake.handle, false);
        }
        // the primer, the node's guidance (in it, or apart in a file this one takes the place of), the call's own
        let mut system = wake.prompt.trim().to_string();
        if !apart.is_empty() {
            system.push_str("\n\n");
            system.push_str(&apart);
        }
        if let Some(i) = j.instructions.as_deref().map(str::trim).filter(|i| !i.is_empty()) {
            if !system.is_empty() {
                system.push_str("\n\n");
            }
            system.push_str(i);
        }
        let file = self.runs.system_file(wake.run_id);
        let argv =
            spec.live_argv(spec.run_argv(argv), Some(&file), j.effort.as_deref()).ok_or("it can't join a call")?;
        let mut env = run_ids(&wake, &self.opts.state_dir).to_vec();
        env.extend([
            ("PATH".to_string(), session_path()),
            ("CLAUDE_CODE_DISABLE_CRON".to_string(), "1".to_string()),
        ]);
        env.extend(run_env);
        env.extend(crate::otlp::env(&wake.harness, &wake.handle));
        let pid = self
            .runs
            .start(crate::runs::Start {
                run_id: wake.run_id,
                harness: &wake.harness,
                handle: &wake.handle,
                channel: wake.channel,
                session_id: &wake.session_id,
                connectors: wake.mcp_servers.iter().filter(|g| crate::connectors::is_connector(g)).cloned().collect(),
                model: wake.model.clone(),
                argv,
                env,
                folder: &folder,
                prompt: "",
                live: Some(out),
                system: Some(system),
                live_posts: false,
            })
            .await?;
        self.started(&wake.handle, &wake.session_id, &wake.harness, wake.channel, &folder);
        self.keep();
        let how = if wake.resume { "resumed" } else { "new" };
        let place = if j.pane.is_empty() { j.call.clone().unwrap_or_default() } else { j.pane.clone() };
        info!(
            "agents.join: @{} ({how}) joined the call in {place} as {}, pid {pid} (run {}, channel {})",
            wake.handle, wake.harness, wake.run_id, wake.channel
        );
        Ok(())
    }

    /// One `agent.*` command: done, or failed with why (the run too, when there is one).
    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let job = match cmd.kind.as_str() {
            "agent.wake" => jobparams::params(&cmd.params).map(Job::Wake),
            "agent.prompt" => jobparams::params(&cmd.params).map(Job::Prompt),
            _ => jobparams::params(&cmd.params).map(Job::Stop),
        };
        // its run, failed with it: as the params have it, even those that don't read whole
        let run_id = match &job {
            Ok(Job::Wake(p)) => run_number(p.run.as_option()),
            Ok(Job::Prompt(p)) => run_number(p.run.as_option()),
            Ok(Job::Stop(_)) => None,
            Err(_) => run_number(jobparams::params::<RunRef>(&cmd.params["run"]).ok().as_ref()),
        };
        let handle = match &job {
            Ok(Job::Wake(p)) => p.agent.name.clone(),
            Ok(Job::Prompt(p)) => p.agent.name.clone(),
            Ok(Job::Stop(p)) => p.agent.name.clone(),
            Err(_) => String::new(),
        };
        let out = match (cmd.machine.as_deref(), job) {
            (Some(m), _) if m != self.opts.relay.machine => {
                Err(format!("this command is for machine {m}; this node is on {}", self.opts.relay.machine).into())
            }
            (_, Err(e)) => Err(format!("{}'s params: {e}", cmd.kind).into()),
            (_, Ok(Job::Wake(p))) => self.wake(p).await.map_err(Refused::from),
            (_, Ok(Job::Prompt(p))) => self.prompt(&p).await,
            (_, Ok(Job::Stop(p))) => self.stop(&p).await.map_err(Refused::from),
        };
        match out {
            Ok((message, result)) => Outcome { status: "done", message, result: Some(result) },
            Err(Refused { why, reason }) => {
                warn!("{} refused or failed: {why}", cmd.kind);
                // a prompt's run that's still going here ends as it does and says so itself: a prompt it
                // couldn't take (its turn over) doesn't fail it (thread 6216 [6324]: run 1964 was failed
                // so while it ran on)
                let going = |run: i64| {
                    cmd.kind == "agent.prompt"
                        && (self.runs.ended_lately(run)
                            || self.starting.lock().unwrap().contains_key(&run)
                            || Self::handle_of(&handle).is_ok_and(|h| self.runs.has(&h) == Some(run)))
                };
                if let Some(run) = run_id.filter(|r| cmd.kind != "agent.stop" && !going(*r)) {
                    self.finish_run(run, "failed", Some(why.clone()));
                }
                let reason = reason.map(|r| AgentPromptResult { reason: Some(r.into()), ..Default::default() });
                Outcome { status: "failed", message: why, result: reason.as_ref().map(jobparams::value) }
            }
        }
    }

    /// Keeps who the turn now starting is for where its session reads it (`person_file`), before the posts reach
    /// it: a wake or prompt from no person's post empties it, so a session James started doesn't commit as him for
    /// work a schedule or an agent gave it (MB-727). If it can't be written, the old one is removed rather than left.
    fn note_person(&self, handle: &str, person: &str) {
        let file = person_file(&self.opts.state_dir, handle);
        let wrote = file
            .parent()
            .map(std::fs::create_dir_all)
            .unwrap_or(Ok(()))
            .and_then(|_| std::fs::write(file.with_extension("tmp"), person))
            .and_then(|_| std::fs::rename(file.with_extension("tmp"), &file));
        if let Err(e) = wrote {
            warn!("@{handle}: its person ({person:?}) isn't written: {e}");
            let _ = std::fs::remove_file(&file);
        }
    }

    async fn wake(&self, params: AgentWakeParams) -> Result<(String, Value), String> {
        let begun = std::time::Instant::now();
        let wake = wake_of(params)?;
        self.mcp_settled(&wake.handle).await;
        // an agent being moved into the node: this waits for it, and goes into its session once it's here (its
        // session elsewhere is still open: a wake now would run its conversation twice; thread 8162 [8297])
        if let Some(held) = self.held.lock().unwrap().get_mut(&wake.handle) {
            info!("agent.wake: @{} is being moved into the node: run {} waits for it", wake.handle, wake.run_id);
            let said = format!("@{} is being moved into the node: its posts go in once it's there", wake.handle);
            held.push(Held::Wake(Box::new(wake)));
            return Ok((said, woke("working")));
        }
        self.note_person(&wake.handle, &wake.person);
        // while it starts, a prompt core sends for it (its posts came meanwhile) is refused without failing it
        let _starting = Starting::new(&self.starting, wake.run_id);
        // one wake at a time per agent, through to its run's start: two waiting on one run's end would both
        // start, on one session
        let lock = self.wake_lock(&wake.handle);
        let _one = lock.lock().await;
        // one run at a time per agent: a second would take the same session. A wake for an agent whose run
        // is still going (core sends one when it takes that run for over) is that run's: while its turn is
        // open the posts go into it, and the wake's own run is done; one that's finished its turn is waited
        // for as it ends, then the wake starts, unless the agent was stopped meanwhile. Refused, the posts
        // went nowhere (thread 6216 [6333]: @patchbay's run 1964 refused every wake for two hours)
        if let Some(run) = self.runs.has(&wake.handle) {
            if run == wake.run_id {
                // the same wake again (core sent it twice): its run is going
                return Ok((format!("@{}'s run {run} is going", wake.handle), woke("working")));
            }
            let until = tokio::time::Instant::now() + RUN_ENDING_WAIT;
            loop {
                if let Ok(into) = self.runs.prompt(&wake.handle, &wake.prompt).await {
                    info!("agent.wake: @{}: into run {into}, which was going", wake.handle);
                    self.note_channel(&wake.handle, Some(wake.channel));
                    self.finish_run(wake.run_id, "done", None);
                    let into_run = RunRef { id: format!("run_{into}"), ..Default::default() };
                    let r = AgentWakeResult {
                        state: Some("working".into()),
                        into_run: into_run.into(),
                        ..Default::default()
                    };
                    return Ok((format!("gave @{}'s run {into} the posts", wake.handle), jobparams::value(&r)));
                }
                if self.runs.has(&wake.handle).is_none() {
                    break;
                }
                if tokio::time::Instant::now() >= until {
                    return Err(format!("@{} has run {run} going: posts go into it with agent.prompt", wake.handle));
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            if self.runs.stopped_since(&wake.handle, begun) {
                return Err(format!("@{}'s run {run} was stopped while this wake waited for it", wake.handle));
            }
        }
        // everything that reads the agent's folder, its files and the CLI's, off the runtime's threads: on
        // 8 Oct macOS's sandboxd hung, a `canonicalize` here waited 5 hours on it, and the node (then one
        // thread) stopped whole (thread 5179 [5323]); now only this wake waits
        self.share_sign_in(&wake.harness).await;
        let configuring = std::time::Instant::now();
        let (wake, folder, argv, run_env, spec) = crate::runs::off_runtime(|| -> Result<_, String> {
            let c = self.configure(wake, true, false)?;
            Ok((c.wake, c.folder, c.argv, c.env, c.spec))
        })?;
        let configured = configuring.elapsed();
        // never one conversation in two processes: one another Claude Code process here has open (a session
        // outside the node, or one whose move didn't end it) is woken once that's ended
        if wake.resume {
            let id = wake.session_id.clone();
            if let Some(pid) = crate::runs::off_runtime(|| spec.open_elsewhere(&id)) {
                if !self.open_here(&wake.handle).await {
                    return Err(format!(
                        "@{}'s conversation is open in another {} process here (pid {pid}): it's woken here once \
                         that's ended",
                        wake.handle,
                        spec.harness().label
                    ));
                }
            }
        }
        if let (Some(status), true) = (self.status.get(), spec.hooks()) {
            // its hooks report as this session id from its first moment
            status.started(&wake.session_id, &wake.handle, wake.resident);
        }
        if !wake.resident {
            // not resident: `claude -p`, which ends with its turn (runs.rs)
            let mut env = run_ids(&wake, &self.opts.state_dir).to_vec();
            env.extend([
                ("PATH".to_string(), session_path()),
                ("CLAUDE_CODE_DISABLE_CRON".to_string(), "1".to_string()),
            ]);
            env.extend(run_env);
            env.extend(crate::otlp::env(&wake.harness, &wake.handle)); // Claude Code's telemetry (otlp.rs)
            let pid = self
                .runs
                .start(crate::runs::Start {
                    run_id: wake.run_id,
                    harness: &wake.harness,
                    handle: &wake.handle,
                    channel: wake.channel,
                    session_id: &wake.session_id,
                    connectors: wake
                        .mcp_servers
                        .iter()
                        .filter(|g| crate::connectors::is_connector(g))
                        .cloned()
                        .collect(),
                    model: wake.model.clone(),
                    argv: spec.run_argv(argv),
                    env,
                    folder: &folder,
                    prompt: &wake.prompt,
                    live: None,
                    system: None,
                    // on unless it's set off; a node.toml that can't be read may say off, so it's off. Read each time,
                    // so a change takes effect at the next run
                    live_posts: crate::nodetoml::read(&crate::nodetoml::path())
                        .is_ok_and(|t| t.live_posts != Some(false)),
                })
                .await?;
            self.started(&wake.handle, &wake.session_id, &wake.harness, wake.channel, &folder);
            self.keep();
            let how = if wake.resume { "resumed" } else { "new" };
            info!(
                "agent.wake: @{} ({how}) as {}, pid {pid} (run {}, for channel {})",
                wake.handle, wake.harness, wake.run_id, wake.channel
            );
            if begun.elapsed() >= SLOW_WAKE {
                info!(
                    "agent.wake: @{} took {:.1} s: {:.1} s reading its config, {:.1} s starting its run",
                    wake.handle,
                    begun.elapsed().as_secs_f64(),
                    configured.as_secs_f64(),
                    configuring.elapsed().saturating_sub(configured).as_secs_f64()
                );
            }
            let r = AgentWakeResult { state: Some("working".into()), pid: Some(pid.into()), ..Default::default() };
            return Ok((format!("@{}'s run started ({how})", wake.handle), jobparams::value(&r)));
        }
        let mut base: BTreeMap<String, String> = run_ids(&wake, &self.opts.state_dir).into_iter().collect();
        base.insert("PATH".to_string(), session_path());
        let mut launched = Launched {
            handle: wake.handle.clone(),
            argv: resume_argv(&argv),
            folder: folder.to_string_lossy().into_owned(),
            label: sessions::session_label(&wake.handle),
            env: base.clone(),
            harness: wake.harness.clone(),
            model: wake.model.clone(),
            connectors: wake.mcp_servers.iter().filter(|g| crate::connectors::is_connector(g)).cloned().collect(),
            account: None,
            moved_at: 0.0,
            build: self.build.clone(),
            mcp: Some(mcp_word(wake.mcp)),
            records: wake.mcp_records.clone(),
            running: true,
            profile: wake.profile.clone(),
        };
        // the account it runs on (rota), as a run's: the hooks' env goes in the owner-only launch file; Claude
        // Code's telemetry (otlp.rs) is asked again at each start, never kept
        let mut env = base;
        env.extend(crate::otlp::env(&wake.harness, &wake.handle));
        let mut info = launched.info();
        info["run"] = json!(wake.run_id);
        if let Some(prepared) = self.runs.prepare(info).await {
            if let Some(error) = &prepared.error {
                return Err(error.clone());
            }
            env.extend(prepared.env);
            launched.account = prepared.account;
        }
        let start =
            |argv: Vec<String>| sessions::start_request(&wake.handle, &launched.folder, argv, &env, &launched.label);
        let answer = self.sessions.start_session(&start(argv.clone())).await?;
        let mut pane = answer.pane.clone();
        let mut state = answer.state.clone();
        if answer.existing == Some(true) {
            return Err(format!(
                "@{}'s session is already open ({state}): an open session gets agent.prompt",
                wake.handle
            ));
        }
        if wake.resume && state == "exited" && self.never_saved(&pane).await {
            // a resume of a session Claude Code never saved (its first run ended before it did) fails every
            // time: a new one under the same id, with this wake's prompt (onecore, thread 1018 [5688])
            warn!("agent.wake: @{}'s session was never saved, so it starts as a new one", wake.handle);
            let fresh = argv.iter().map(|a| if a == "--resume" { "--session-id".into() } else { a.clone() }).collect();
            let answer = self.sessions.start_session(&start(fresh)).await?;
            pane = answer.pane.clone();
            state = answer.state.clone();
        }
        if state == "exited" || state == "missing" {
            // its shell never started its program (MB-801): say what its terminal showed
            if let Some(why) = self.sessions.never_started(&wake.handle) {
                return Err(format!("@{}'s shell {why}", wake.handle));
            }
            return Err(format!("@{}'s session closed as it started", wake.handle));
        }
        if state == "blocked" && answer.hooked != Some(true) {
            // a question at start the node doesn't answer (trusting the folder, say): the session is
            // put away, so it doesn't sit there, and the run fails saying why. (One its hooks say is
            // blocked is past starting up, asking something in its first turn: a person answers that.)
            let what = answer.question.as_ref().map(|q| format!("\"{q}\"")).unwrap_or_else(|| "a question".into());
            let _ = self.sessions.stop_session(&wake.handle).await;
            return Err(format!(
                "@{}'s session asked {what} at start, which the node doesn't answer: run claude in {} once yourself, then wake it again",
                wake.handle,
                folder.display()
            ));
        }
        self.started(&wake.handle, &wake.session_id, &wake.harness, wake.channel, &folder);
        if spec.resident() {
            self.launched.lock().unwrap().insert(wake.handle.clone(), launched);
        }
        self.track(wake.run_id, &wake.handle, state == "working" || state == "blocked");
        let how = if wake.resume { "resumed" } else { "new" };
        info!(
            "agent.wake: @{} ({how}) in pane {pane}: {state} (run {}, for channel {})",
            wake.handle, wake.run_id, wake.channel
        );
        let r = AgentWakeResult { state: Some(state), pane: Some(pane.clone()), ..Default::default() };
        Ok((format!("@{}'s session started ({how}) in pane {pane}", wake.handle), jobparams::value(&r)))
    }

    /// A wake's session, as the node starts it: its folder (made if it isn't there), its harness, the node's own
    /// permission mode and tools, its behaviours added, its board token found, its MCP config (written
    /// owner-only when `write`; else only its path) and its command line. Reads files, so it runs off the
    /// runtime's threads.
    fn configure(&self, wake: Wake, write: bool, token_later: bool) -> Result<Configured, String> {
        let mut wake = wake;
        let allow = Allow::load(&self.opts.allow_file)?;
        let folder = agent_folder(&wake.folder)?;
        // any harness it has installed (harnesses.rs): the one the node was given, the person's own, or the node's copy,
        // installed first when the machine hasn't got it
        let (cli, _) = crate::harnesses::ensure(&self.opts.harnesses, &wake.harness, &self.opts.relay.machine)?;
        let spec = crate::harnessspec::runnable(&wake.harness)?;
        if !spec.resident() {
            // a run a turn at a time (Codex exec's), whatever core's registry entry says
            wake.resident = false;
        }
        allow.apply_to(&mut wake)?;
        // the prompt as core sent it: what the node adds after it is the harness's guidance (harnessspec.rs Session)
        let asked = wake.prompt.clone();
        // its profile's persona first (AP1, MB-399): the agent's own, so only its runs get it, and its rules; the run
        // goes ahead without one this node lacks
        let mut persona = crate::profiles::add(
            &wake.prompt,
            wake.profile.as_deref(),
            &self.opts.extensions_dir,
            &self.opts.extension_state,
        );
        // then the workspace's notes for it (AP6, MB-404), and its optional dependencies that aren't set up for it,
        // with how to ask (AP4, MB-402)
        crate::profiles::with_notes_and_missing(&mut persona.prompt, &wake.notes, &wake.missing);
        {
            let mut missing = self.missing_profiles.lock().unwrap();
            match &persona.missing {
                Some((id, why)) => {
                    warn!("agent.wake: @{} goes ahead without its profile: {why}", wake.handle);
                    missing.insert(wake.handle.clone(), id.clone());
                }
                None => {
                    missing.remove(&wake.handle);
                }
            }
        }
        // the extensions installed here are every agent's (James, thread 6914 [9835]): each behaviour's guidance
        // (MB-93) and each one's permission rules, whatever the agent's own settings
        let exts = crate::behaviors::installed(&self.opts.extensions_dir, &self.opts.extension_state);
        for r in persona.rules.iter().cloned().chain(crate::behaviors::rules(&exts)) {
            if !wake.allowed_tools.contains(&r) {
                wake.allowed_tools.push(r);
            }
        }
        let added = crate::behaviors::add(&persona.prompt, &wake.harness, &exts);
        wake.prompt = added.prompt;
        wake.add_dirs = persona.folders.into_iter().chain(added.folders).collect();
        let given = expand(&wake.folder);
        let (token, local) = self.opts.board.find(&wake.handle, &[given.as_path(), folder.as_path()]);
        let token = token.or_else(|| (token_later && !write).then(String::new)).ok_or_else(|| {
            format!(
                "no board token for @{}: its token file ({}), or message-board in {}",
                wake.handle,
                self.opts.board.agents_dir.join(format!("{}.token", wake.handle)).display(),
                self.opts.board.claude_json.display()
            )
        })?;
        let (config, kept) = self.session_config(&wake, &folder, &token, local);
        let servers: Vec<String> =
            config["mcpServers"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        // its MCP servers in the node's config file for it, or in its own home, which its spec writes
        let file = match spec.mcp() {
            McpVia::File if write => Some(write_mcp_config(&mcp_dir(&self.opts.state_dir), &wake.handle, &config)?),
            McpVia::File => Some(mcp_dir(&self.opts.state_dir).join(format!("{}.json", wake.handle))),
            McpVia::Home | McpVia::None => None,
        };
        let flags = spec.hooks().then(|| self.session_flags(&wake, &config, &folder, &cli, kept));
        let guidance = wake.prompt.strip_prefix(asked.as_str()).unwrap_or_default().trim().to_string();
        let line = spec.command(&crate::harnessspec::Session {
            wake: &wake,
            bin: &cli,
            state_dir: &self.opts.state_dir,
            servers: &config["mcpServers"],
            mcp_file: file.as_deref(),
            settings: flags.as_ref().map(|(settings, strict)| (settings, *strict)),
            asked: &asked,
            guidance: &guidance,
        })?;
        let apart = match line.prompt {
            Some(prompt) => {
                wake.prompt = prompt; // its instructions went elsewhere
                guidance
            }
            None => String::new(),
        };
        Ok(Configured { wake, folder, argv: line.argv, env: line.env, servers, spec, apart })
    }

    /// A session's MCP config: the board through the relay as the agent and (for `mcp = "board"`) the project's own
    /// servers and those this node serves; then core's records for it (mcp_records.rs), each one left out here
    /// warned of; and a resident one's channel. True when it's kept to these (`mcp = "board"`).
    fn session_config(&self, wake: &Wake, folder: &Path, token: &str, local: Map<String, Value>) -> (Value, bool) {
        let (mut config, kept) = mcp_config(wake, token, &self.opts.relay, dot_mcp(folder), local);
        let served = self.served.lock().unwrap().clone().map(|f| f());
        if let Some(m) = config["mcpServers"].as_object_mut() {
            if let Some(served) = served.as_ref().filter(|_| kept) {
                // what this node serves goes to every run
                m.extend(served_servers(token, &self.opts.relay.exe, served));
            }
            let here = crate::mcp_records::Here {
                vault: self.opts.vault.as_deref(),
                machine: &self.opts.relay.machine,
                exe: &self.opts.relay.exe,
                socket: served.as_ref().map(|(_, socket)| socket.as_path()),
                token,
            };
            for (name, why) in crate::mcp_records::add(m, &wake.mcp_records, &here) {
                warn!("@{}'s MCP server {name} is left out: {why}", wake.handle);
            }
            if wake.resident {
                // the board's channel, as the agent: in settings' allowedMcpServers with the rest of its own
                let socket = crate::hooks::named_socket(&self.opts.relay.socket);
                m.insert(CHANNEL.into(), channel_server(&self.opts.relay.exe, socket, &self.opts.board_url, token));
            }
        }
        (config, kept)
    }

    /// A session's `--settings` (its hooks, and when it's kept to its servers the rules that keep it to them) and
    /// whether it starts with `--strict-mcp-config`: every one kept to its servers that isn't granted a claude.ai
    /// connector, which strict mode would drop (connectors.rs). Asks Claude Code for the account's connectors when
    /// it's granted one, so it runs off the runtime.
    fn session_flags(&self, wake: &Wake, config: &Value, folder: &Path, cli: &Path, kept: bool) -> (Value, bool) {
        let wants = wake.mcp_servers.iter().any(|g| crate::connectors::is_connector(g));
        let rules = kept.then(|| {
            let servers: Vec<String> =
                config["mcpServers"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
            let machine = machine_servers(&self.opts.board.claude_json, folder);
            let account = if wants { crate::connectors::listed(cli) } else { Some(Vec::new()) };
            let urls: Vec<String> = config["mcpServers"]
                .as_object()
                .map(|m| m.values().filter_map(|v| v["url"].as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            crate::connectors::settings(&servers, &wake.mcp_servers, account.as_deref(), &machine, &urls)
        });
        (self.session_settings(rules), kept && !wants)
    }

    /// A kept session's command line to start it again, with its MCP file written again from its newest records and
    /// its flags to match: `--settings` (this build's hooks and its servers' rules) and `--strict-mcp-config`. Reads
    /// files, so it runs off the runtime's threads.
    fn rebuilt(&self, l: &Launched, session_id: &str) -> Result<Vec<String>, String> {
        let wake = l.as_wake(session_id);
        let folder = PathBuf::from(&l.folder);
        let (token, local) = self.opts.board.find(&l.handle, &[folder.as_path()]);
        let token = token.ok_or_else(|| {
            format!(
                "no board token for @{} (its token file, {})",
                l.handle,
                self.opts.board.agents_dir.join(format!("{}.token", l.handle)).display()
            )
        })?;
        let (config, kept) = self.session_config(&wake, &folder, &token, local);
        write_mcp_config(&mcp_dir(&self.opts.state_dir), &l.handle, &config)?;
        let cli = PathBuf::from(l.argv.first().cloned().unwrap_or_default());
        let (settings, strict) = self.session_flags(&wake, &config, &folder, &cli, kept);
        Ok(with_mcp_flags(&l.argv, &settings, strict))
    }

    /// Whether the session that just exited in this pane said Claude Code has no conversation to resume.
    async fn never_saved(&self, pane: &str) -> bool {
        let screen = self.sessions.screen(pane, false).await.unwrap_or_default();
        screen.contains("No conversation found with session ID")
    }

    /// The agent a command is for: its handle, whatever channel its posts are in.
    fn handle_of(handle: &str) -> Result<String, String> {
        if !sessions::valid_handle(handle) {
            return Err(format!("{handle:?} isn't a handle this node runs"));
        }
        Ok(handle.to_string())
    }

    async fn prompt(&self, params: &AgentPromptParams) -> Result<(String, Value), Refused> {
        let handle = Self::handle_of(&params.agent.name)?;
        self.mcp_settled(&handle).await;
        let channel = params.channel.as_option().and_then(|c| jobs::id_number(&c.id));
        self.note_channel(&handle, channel.and_then(|c| u64::try_from(c).ok()));
        if let Some(held) = self.held.lock().unwrap().get_mut(&handle) {
            let run = run_number(params.run.as_option());
            let text = params.text.clone();
            held.push(Held::Prompt { run, text, person: person_of(params.person.as_option()) });
            info!("agent.prompt: @{handle} is being moved into the node: this waits for it");
            return Ok((
                format!("@{handle} is being moved into the node: this goes in once it's there"),
                prompted("working"),
            ));
        }
        let run_id = run_number(params.run.as_option());
        let text = params.text.as_str();
        if text.chars().count() > 20_000 {
            return Err("the text is over 20,000 characters".into());
        }
        self.note_person(&handle, &person_of(params.person.as_option()));
        if let Some(call) = self.runs.live_session(&handle).filter(|call| run_id == Some(*call)) {
            // core names a call's own run only for a tag by someone in the call (VOICE-55): said to it as their words are
            if let Err(why) = self.runs.say(call, text, &[]).await {
                return Err(self.ending(&handle, call, why).await);
            }
            info!("agent.prompt: @{handle}: a tag, into its call (run {call})");
            return Ok((format!("told @{handle} in its call"), prompted("working")));
        }
        if let Some(going) = self.runs.has(&handle) {
            // a `claude -p` run going on: the posts reach it at its next step
            let run = match self.runs.prompt(&handle, text).await {
                Ok(run) => run,
                Err(why) => return Err(self.ending(&handle, going, why).await),
            };
            info!("agent.prompt: @{handle}: into run {run}");
            return Ok((format!("gave @{handle}'s run the posts"), prompted("working")));
        }
        if let Some(run) = run_id.filter(|r| self.runs.ended_lately(*r)) {
            // the `claude -p` run they were for ended before they came (MB-520)
            return Err(Refused { why: format!("@{handle}'s run {run} has ended"), reason: Some(RUN_ENDED) });
        }
        // on the account the hooks pick now: one that moved since it started is resumed there first
        let lock = self.move_lock(&handle);
        let _held = lock.lock().await;
        if let Err(e) = self.follow(&handle).await {
            warn!("agent.prompt: @{handle} stays on its account: {e}");
        }
        let answer = self.sessions.prompt_session(&handle, text).await?;
        let state = answer.state;
        if let Some(run) = run_id {
            // a run that's going on gets another turn: it's done when this one is
            self.track(run, &handle, state == "working" || state == "blocked");
        }
        info!("agent.prompt: @{handle}: {state}{}", run_id.map(|r| format!(" (run {r})")).unwrap_or_default());
        Ok((format!("typed into @{handle}'s session"), prompted(&state)))
    }

    /// A prompt the agent's `run` couldn't take (its turn over, its input gone): once that run has ended here, within
    /// [`PROMPT_ENDING_WAIT`], the refusal says [`RUN_ENDED`], so core wakes the agent with the posts in a new run. A
    /// run that lives on after its turn (its own tasks going) is refused as before: core gives the posts back, and the
    /// run's end wakes the agent for them.
    async fn ending(&self, handle: &str, run: i64, why: String) -> Refused {
        let until = tokio::time::Instant::now() + PROMPT_ENDING_WAIT;
        while self.runs.has(handle) == Some(run) && tokio::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Refused { why, reason: self.runs.ended_lately(run).then_some(RUN_ENDED) }
    }

    async fn stop(&self, params: &AgentStopParams) -> Result<(String, Value), String> {
        let handle = Self::handle_of(&params.agent.name)?;
        let what = self.close(&handle).await?.unwrap_or("session");
        Ok((format!("@{handle}'s {what} stopped"), jobparams::value(&AgentStopResult::default())))
    }

    /// Stops the agent's `claude -p` run, else closes its resident session and ends its runs: `agent.stop`,
    /// and a despawn (spawns.rs). Which it stopped, `run` or `session`; None when it had neither here.
    pub async fn close(&self, handle: &str) -> Result<Option<&'static str>, String> {
        if let Some(run) = self.runs.stop(handle) {
            info!("agent.stop: @{handle}: run {run} stopped");
            return Ok(Some("run"));
        }
        let answer = self.sessions.stop_session(handle).await?;
        if self.launched.lock().unwrap().remove(handle).is_some() {
            self.keep();
        }
        let ending: Vec<Run> = self.live.lock().unwrap().values().filter(|r| r.handle == handle).cloned().collect();
        for r in ending {
            let (status, error) = if r.seen_working {
                ("done", None)
            } else {
                ("failed", Some("its session was stopped before it started work".to_string()))
            };
            self.finish_run(r.run_id, status, error);
        }
        info!("agent.stop: @{handle}");
        Ok((answer.stopped == Some(true)).then_some("session"))
    }

    // ------------------------------------------------------------ sessions moved in (MB-418)

    /// Whether the agent has a session open in the node.
    async fn open_here(&self, handle: &str) -> bool {
        let state = self.sessions.session_status(handle).ok().map(|s| s.state);
        state.is_some_and(|s| !matches!(s.as_str(), "missing" | "exited"))
    }

    /// A move of the agent into the node starts: core's wakes and prompts for it wait ([`Waker::release`]).
    pub fn hold(&self, handle: &str) {
        self.held.lock().unwrap().entry(handle.to_string()).or_default();
    }

    /// Its move is over. Moved, what waited goes into its session, each run tracked from then on; not, those
    /// runs fail, their posts given back for its next wake.
    pub async fn release(&self, handle: &str, moved: bool) {
        let waited = self.held.lock().unwrap().remove(handle).unwrap_or_default();
        for h in waited {
            let (run, text, person) = match h {
                Held::Wake(w) => (Some(w.run_id), w.prompt, w.person),
                Held::Prompt { run, text, person } => (run, text, person),
            };
            if !moved {
                if let Some(r) = run {
                    let why = format!("@{handle} was being moved into the node and stayed where it was");
                    self.finish_run(r, "failed", Some(why));
                }
                continue;
            }
            self.note_person(handle, &person);
            match self.sessions.prompt_session(handle, &text).await {
                Ok(a) => {
                    info!("agent.prompt: @{handle}: what waited for its move went in");
                    if let Some(r) = run {
                        self.track(r, handle, a.state == "working" || a.state == "blocked");
                    }
                }
                Err(e) => {
                    if let Some(r) = run {
                        self.finish_run(r, "failed", Some(e));
                    }
                }
            }
        }
    }

    /// Whether a moved session could start here now: its folder, `claude`, its board token and MCP config, as a
    /// wake's; and the agent has no run or open session of the node's already.
    pub async fn plan_move(&self, spec: &MoveSpec) -> Result<MovePlan, String> {
        let wake = spec.wake()?;
        if let Some(run) = self.runs.has(&spec.handle) {
            return Err(format!("@{} has run {run} going on this node: move it once that's ended", spec.handle));
        }
        let status = self.sessions.session_status(&spec.handle)?;
        if let Some(state) = Some(status.state.as_str()).filter(|s| !matches!(*s, "missing" | "exited")) {
            return Err(format!(
                "@{} already has a session in the node ({state}, pane {})",
                spec.handle,
                status.pane.as_deref().unwrap_or("?")
            ));
        }
        self.share_sign_in(&wake.harness).await;
        let (c, machine) = crate::runs::off_runtime(|| {
            let c = self.configure(wake, false, spec.token_later)?;
            let machine = machine_servers(&self.opts.board.claude_json, &c.folder);
            Ok::<_, String>((c, machine))
        })?;
        let left_out = left_out(&machine, &c.servers);
        Ok(MovePlan { folder: c.folder, servers: c.servers, left_out })
    }

    /// Starts a moved session in the node as a resident one: `claude --resume <id>` with no
    /// prompt, built as a wake's (the board as the agent, its channel, rota's account) and kept as a session
    /// the node started, so it follows the account and core hears of it under its handle. Its pane and state;
    /// one core woke meanwhile counts. One that doesn't get going is put away again.
    pub async fn start_moved(&self, spec: &MoveSpec) -> Result<(String, String), String> {
        let lock = self.wake_lock(&spec.handle);
        let _one = lock.lock().await;
        // a wake core sent while it was moving is its first message, as a wake's prompt starts a resident
        // session: typed in later, a whole wake prompt reads as pasted text, which Claude Code asks about
        let first = self.take_held_wake(&spec.handle);
        let started = self.start_moved_with(spec, first.as_ref()).await;
        if let Some(w) = &first {
            match &started {
                Ok((_, state)) => self.track(w.run_id, &w.handle, state == "working" || state == "blocked"),
                Err(e) => {
                    self.finish_run(w.run_id, "failed", Some(format!("@{} didn't start in the node: {e}", w.handle)))
                }
            }
        }
        started
    }

    /// The first wake that waited for an agent's move, if one did.
    fn take_held_wake(&self, handle: &str) -> Option<Wake> {
        let mut held = self.held.lock().unwrap();
        let list = held.get_mut(handle)?;
        let at = list.iter().position(|h| matches!(h, Held::Wake(_)))?;
        match list.remove(at) {
            Held::Wake(w) => Some(*w),
            Held::Prompt { .. } => None,
        }
    }

    async fn start_moved_with(&self, spec: &MoveSpec, first: Option<&Wake>) -> Result<(String, String), String> {
        let mut wake = spec.wake()?;
        if let Some(w) = first {
            (wake.prompt, wake.run_id, wake.channel, wake.person) = (w.prompt.clone(), w.run_id, w.channel, w.person.clone());
        }
        self.note_person(&wake.handle, &wake.person);
        self.share_sign_in(&wake.harness).await;
        let c = crate::runs::off_runtime(|| self.configure(wake, true, false))?;
        // with no prompt, unless a wake waited for it; a new one starts under its id, and resumes as any other
        // from then on
        let resume = resume_argv(&c.argv);
        let argv: Vec<String> = if first.is_some() {
            c.argv.clone()
        } else if spec.fresh {
            c.argv.iter().enumerate().filter(|(i, _)| *i != 1).map(|(_, a)| a.clone()).collect()
        } else {
            resume.clone()
        };
        let mut base = BTreeMap::from([("PATH".to_string(), session_path())]);
        if let Some(w) = first {
            base.extend(run_ids(w, &self.opts.state_dir));
        }
        let mut launched = Launched {
            handle: spec.handle.clone(),
            argv: resume,
            folder: c.folder.to_string_lossy().into_owned(),
            label: sessions::session_label(&spec.handle),
            env: base.clone(),
            harness: claude::HARNESS.name.into(),
            model: c.wake.model.clone(),
            connectors: c.wake.mcp_servers.iter().filter(|g| crate::connectors::is_connector(g)).cloned().collect(),
            account: None,
            moved_at: 0.0,
            build: self.build.clone(),
            mcp: Some(mcp_word(c.wake.mcp)),
            records: c.wake.mcp_records.clone(),
            running: true,
            profile: None,
        };
        // the account it runs on (rota), as a wake's, and Claude Code's telemetry (otlp.rs)
        let mut env = base;
        env.extend(crate::otlp::env(claude::HARNESS.name, &spec.handle));
        let mut info = launched.info();
        if let Some(w) = first {
            info["run"] = json!(w.run_id);
        }
        if let Some(prepared) = self.runs.prepare(info).await {
            if let Some(error) = &prepared.error {
                return Err(error.clone());
            }
            env.extend(prepared.env);
            launched.account = prepared.account;
        }
        let answer = self
            .sessions
            .start_session(&sessions::start_request(&spec.handle, &launched.folder, argv, &env, &launched.label))
            .await?;
        let pane = answer.pane.clone();
        let state = answer.state.clone();
        if answer.existing == Some(true) {
            info!("session @{} was already open in the node (pane {pane}): core woke it meanwhile", spec.handle);
            return Ok((pane, state));
        }
        if matches!(state.as_str(), "exited" | "missing" | "blocked") {
            let why = if state == "blocked" {
                let q = answer.question.as_ref().map(|q| format!("\"{q}\"")).unwrap_or_else(|| "a question".into());
                format!("it asked {q} at start, which the node doesn't answer")
            } else if self.never_saved(&pane).await {
                "Claude Code has no conversation to resume under its id".to_string()
            } else {
                "it closed as it started".to_string()
            };
            let _ = self.sessions.stop_session(&spec.handle).await;
            return Err(why);
        }
        self.started(
            &spec.handle,
            &spec.session_id,
            &launched.harness,
            first.map_or(0, |w| w.channel),
            Path::new(&launched.folder),
        );
        self.launched.lock().unwrap().insert(spec.handle.clone(), launched);
        self.keep();
        info!("session @{} moved in: resumed in pane {pane} ({state})", spec.handle);
        Ok((pane, state))
    }

    // ------------------------------------------------------------ resident sessions follow the account

    fn wake_lock(&self, handle: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.waking.lock().unwrap().entry(handle.to_string()).or_default().clone()
    }

    fn move_lock(&self, handle: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.moving.lock().unwrap().entry(handle.to_string()).or_default().clone()
    }

    fn mcp_gate(&self, handle: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.mcp_gates.lock().unwrap().entry(handle.to_string()).or_default().clone()
    }

    /// Holds these agents' wakes and prompts until what's given back is dropped: an `mcp.changed` takes it as the
    /// node takes the job (jobs.rs), before any post core sent after it, so the post reaches the session once it has
    /// its new servers (mcpcore, thread 10562 [10619]). One another change holds already is left to that one.
    pub fn hold_for_mcp(&self, handles: &[String]) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
        handles.iter().filter_map(|h| self.mcp_gate(h).try_lock_owned().ok()).collect()
    }

    /// Waits while an `mcp.changed` holds the agent's posts, at most [`MCP_GATE_WAIT`].
    async fn mcp_settled(&self, handle: &str) {
        let gate = self.mcp_gate(handle);
        if gate.try_lock().is_ok() {
            return;
        }
        info!("@{handle}'s MCP servers are changing: this waits for its session to have them");
        if tokio::time::timeout(MCP_GATE_WAIT, gate.lock()).await.is_err() {
            warn!("@{handle}'s MCP servers took over {MCP_GATE_WAIT:?} to change: this goes on");
        }
    }

    /// An idle resident session the node started, on the account the hooks (rota) pick now: if that's
    /// another, it's stopped and resumed there, its conversation kept (`--resume`), unless it runs something
    /// in the background ([`Waker::in_background`]). Ok(None) when it stays. The caller holds the handle's move
    /// lock.
    async fn follow(&self, handle: &str) -> Result<Option<String>, String> {
        let Some(mut l) = self.launched.lock().unwrap().get(handle).cloned() else { return Ok(None) };
        if now() - l.moved_at < MOVED_STAYS {
            return Ok(None);
        }
        let status = self.sessions.session_status(handle)?;
        if status.state != "idle" {
            return Ok(None); // mid-turn or asking something: it moves once it's idle
        }
        // a command or subagent it left running in the background would end with it: it moves once there's
        // none, as a restart waits (thread 7940: shipwright's deploy ended with its session at 04:45 on 14 Oct)
        if let Some(on) = self.in_background(status.pane.as_deref().unwrap_or_default()).await {
            debug!("session @{handle} stays on its account for now: {on}");
            return Ok(None);
        }
        let Some(prepared) = self.runs.prepare(l.info()).await else { return Ok(None) };
        if let Some(error) = &prepared.error {
            return Err(error.clone());
        }
        let Some(to) = move_to(l.account.as_deref(), prepared.account.as_deref()) else { return Ok(None) };
        let from = l.account.clone().unwrap_or_else(|| "default".into());
        // resumed with this build's settings and its MCP servers as core gives them now, as a restart resumes it:
        // made before it's stopped, so one that can't be made leaves it going
        let id = self.session_of(&l).ok_or("no conversation kept for it")?;
        let argv = crate::runs::off_runtime(|| self.rebuilt(&l, &id))?;
        self.sessions.stop_session(handle).await?;
        let mut env = l.env.clone();
        env.extend(prepared.env);
        let answer = self
            .sessions
            .start_session(&sessions::start_request(handle, &l.folder, argv.clone(), &env, &l.label))
            .await;
        let state = answer.as_ref().ok().map(|a| a.state.as_str()).unwrap_or("missing").to_string();
        if answer.is_err() || matches!(state.as_str(), "exited" | "missing" | "blocked") {
            // stopped either way: core resumes it at the next post, through a wake (on the new account)
            self.launched.lock().unwrap().remove(handle);
            self.keep();
            return Err(format!(
                "resuming it on {to} didn't take ({}); core resumes it at its next post",
                answer.err().unwrap_or(state)
            ));
        }
        l.account = Some(to.clone());
        l.moved_at = now();
        (l.argv, l.build, l.running) = (argv, self.build.clone(), true);
        self.launched.lock().unwrap().insert(handle.to_string(), l);
        self.keep();
        info!("session @{handle} moved from {from} to {to} (resumed)");
        Ok(Some(to))
    }

    /// Every idle resident session onto the account the hooks pick now (a `/rota swap`, or rota moving
    /// runs off a full account). One the node didn't start or doesn't remember is put away instead when
    /// it would move: core resumes it at its next post, on the new account.
    async fn follow_all(self: Arc<Self>, views: Vec<sessions::View>) {
        let busy: Vec<String> = self.live.lock().unwrap().values().map(|r| r.handle.clone()).collect();
        for v in views.into_iter().filter(|v| v.state == State::Idle) {
            if busy.contains(&v.handle) || self.runs.has(&v.handle).is_some() {
                continue;
            }
            let lock = self.move_lock(&v.handle);
            let _held = lock.lock().await;
            if self.launched.lock().unwrap().contains_key(&v.handle) {
                if let Err(e) = self.follow(&v.handle).await {
                    warn!("session @{} didn't move: {e}", v.handle);
                }
                continue;
            }
            let info = json!({"handle": v.handle, "harness": claude::HARNESS.name});
            let Some(prepared) = self.runs.prepare(info).await else { return };
            if prepared.error.is_some() {
                continue;
            }
            if let Some(to) = move_to(None, prepared.account.as_deref()) {
                if let Some(on) = self.in_background(&v.pane).await {
                    debug!("session @{} isn't put away for now: {on}", v.handle);
                    continue;
                }
                let stopped = self.sessions.stop_session(&v.handle).await;
                match stopped {
                    Ok(_) => info!(
                        "session @{} put away: started without an account, runs start on {to} now; \
                         core resumes it at its next post",
                        v.handle
                    ),
                    Err(e) => warn!("session @{} couldn't be put away: {e}", v.handle),
                }
            }
        }
    }

    // ------------------------------------------------------------ restarts (restarts.rs)

    /// This node's build ([`build_of`] its program as it started).
    pub fn build(&self) -> &str {
        &self.build
    }

    /// The build of the node that started the agent's session, as it was kept ("" from before builds were);
    /// None when this node doesn't remember starting it.
    pub fn started_by(&self, handle: &str) -> Option<String> {
        self.launched.lock().unwrap().get(handle).map(|l| l.build.clone())
    }

    /// Whether the agent is answering a post: a run of core's going in its session, or a `claude -p` run of it.
    pub fn answering(&self, handle: &str) -> bool {
        self.live.lock().unwrap().values().any(|r| r.handle == handle) || self.runs.has(handle).is_some()
    }

    /// What an idle session still does in the background, which ending it would end without its agent ever
    /// hearing how it went: a command it left running, or a subagent that ran a tool lately.
    async fn in_background(&self, pane: &str) -> Option<String> {
        let lately = self.status.get().and_then(|s| s.subagent_at(pane)).is_some_and(|at| now() - at < SUBAGENT_QUIET);
        if lately {
            return Some("a subagent working in the background".into());
        }
        match self.sessions.commands(pane).await {
            Ok(0) => None,
            Ok(1) => Some("a command running in the background".into()),
            Ok(n) => Some(format!("{n} commands running in the background")),
            Err(e) => Some(format!("its commands couldn't be seen ({e})")),
        }
    }

    /// The context its session's last model call read, from its transcript (MB-897), and its first's (MB-1135): a
    /// Claude Code session's, which core rotates by. None when it can't tell (another harness, no transcript yet).
    fn context_of(&self, handle: &str, view: Option<&sessions::View>) -> Option<(u64, Option<u64>)> {
        let l = self.launched.lock().unwrap().get(handle).cloned();
        if l.as_ref().is_some_and(|l| l.harness != claude::HARNESS.name) {
            return None;
        }
        let id = view.and_then(|v| v.session_id.clone()).or_else(|| l.as_ref().and_then(|l| self.session_of(l)))?;
        let folder = l.map(|l| l.folder);
        crate::runs::off_runtime(move || {
            let t = crate::moves::transcript(&crate::moves::claude_dir(), folder.as_deref(), &id)?;
            Some((claude::last_context(&t)?, claude::first_context(&t)))
        })
    }

    /// The conversation a kept session resumes: the id it was woken with, else its command line's `--resume`.
    fn session_of(&self, l: &Launched) -> Option<String> {
        self.known.lock().unwrap().get(&l.handle).cloned().or_else(|| {
            l.argv.windows(2).find(|w| w[0] == "--resume").map(|w| w[1].clone()).filter(|id| valid_uuid(id))
        })
    }

    /// The agents whose sessions the node keeps (it started them, and they're open as far as it knows).
    pub fn kept_handles(&self) -> Vec<String> {
        let mut out: Vec<String> = self.launched.lock().unwrap().keys().cloned().collect();
        out.sort();
        out
    }

    /// Core's MCP servers for an agent now (mcp_records.rs): kept with its session, and its MCP file written again
    /// from them when they changed. Whether they changed; None when the node keeps no session of it.
    pub async fn set_records(&self, handle: &str, records: Vec<crate::mcp_records::Record>) -> Option<bool> {
        // after a restart or move that's going, which keeps the session as it started it
        let lock = self.move_lock(handle);
        let _held = lock.lock().await;
        let l = {
            let mut launched = self.launched.lock().unwrap();
            let l = launched.get_mut(handle)?;
            if l.records == records {
                return Some(false);
            }
            l.records = records;
            l.clone()
        };
        self.keep();
        if let Some(id) = self.session_of(&l) {
            // its file now; its flags change as it starts again
            if let Err(e) = crate::runs::off_runtime(|| self.rebuilt(&l, &id)) {
                warn!("@{handle}'s MCP file wasn't written again: {e}");
            }
        }
        Some(true)
    }

    /// An idle resident session started again in its own pane with this build's settings, its conversation
    /// resumed (`--resume`, the same id) on the account the hooks (rota) pick now. Only when it's idle, answers
    /// no post, has nothing in its prompt box and nothing in the background ([`Waker::in_background`]), twice a
    /// second apart; then `/exit` ends it there. One the node
    /// doesn't remember starting (no command line kept) is put away instead, for core to start at its next post
    /// as this build starts any. The agent's prompts and wakes wait meanwhile.
    pub async fn restart(&self, handle: &str) -> Result<Restarted, String> {
        let moving = self.move_lock(handle);
        let _moving = moving.lock().await;
        let waking = self.wake_lock(handle);
        let _waking = waking.lock().await;
        for look in 0..2 {
            if look > 0 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            if self.answering(handle) {
                return Ok(Restarted::NotNow("answering a post".into()));
            }
            let status = self.sessions.session_status(handle)?;
            match status.state.as_str() {
                "missing" | "exited" => return Ok(Restarted::Closed),
                "idle" => {}
                other => return Ok(Restarted::NotNow(other.to_string())),
            }
            let pane = status.pane.clone().unwrap_or_default();
            // with its colours: the next prompt Claude Code suggests, drawn grey, isn't typed
            let screen = self.sessions.screen(&pane, true).await.unwrap_or_default();
            match crate::moves::prompt_box(&crate::moves::without_ghosts(&screen)).as_deref() {
                Some("") => {}
                Some(_) => return Ok(Restarted::NotNow("text in its prompt box".into())),
                None => return Ok(Restarted::NotNow("no prompt box on its screen".into())),
            }
            if let Some(on) = self.in_background(&pane).await {
                return Ok(Restarted::NotNow(on));
            }
        }
        let Some(l) = self.launched.lock().unwrap().get(handle).cloned() else {
            self.sessions.stop_session(handle).await?;
            info!(
                "session @{handle} put away to restart: the node didn't start it, so core starts it at its next post"
            );
            return Ok(Restarted::PutAway);
        };
        let id = self.session_of(&l);
        // its MCP file and flags made again from its newest records (thread 9927 [10555]: a restart kept the old
        // list), before it's ended: one that can't be made leaves it going, and the restart fails saying why
        let argv = match &id {
            Some(id) => crate::runs::off_runtime(|| self.rebuilt(&l, id))
                .map_err(|e| format!("its MCP servers couldn't be set up again, so it goes on as it was: {e}"))?,
            None => return Err("no conversation kept for it, so it goes on as it was".into()),
        };
        // the account it goes on (rota), asked before it's ended
        let prepared = self.runs.prepare(l.info()).await;
        if let Some(error) = prepared.as_ref().and_then(|p| p.error.as_ref()) {
            return Err(error.clone());
        }
        self.sessions.end(handle, RESTART_EXIT_WAIT).await?;
        if let (Some(status), Some(id)) = (self.status.get(), &id) {
            status.started(id, handle, true);
        }
        let (pane, state) = self
            .start_again(l, argv, prepared)
            .await
            .map_err(|why| format!("it was ended, and didn't start again ({why}): core resumes it at its next post"))?;
        info!("session @{handle} restarted in {pane} ({state}) with this build's settings");
        Ok(Restarted::InPlace { pane })
    }

    /// A session the node keeps, started again from its own record with its conversation resumed (`argv`, made
    /// by [`Waker::rebuilt`]) on the account `prepared` says: after a restart ended it, or at start when it's gone
    /// ([`Waker::resume_at_start`]). One Claude Code never saved (no turn ever finished) starts afresh under the
    /// same id, as a wake starts it. Its pane and state; Err (and the node forgets it, for core to resume at its
    /// next post) when it didn't start.
    async fn start_again(
        &self,
        mut l: Launched,
        argv: Vec<String>,
        prepared: Option<crate::runs::Prepared>,
    ) -> Result<(String, String), String> {
        let handle = l.handle.clone();
        let mut env = l.env.clone();
        env.insert("PATH".into(), session_path());
        env.extend(crate::otlp::env(&l.harness, &handle));
        if let Some(p) = &prepared {
            if let Some(error) = &p.error {
                return Err(error.clone());
            }
            env.extend(p.env.clone());
        }
        let start = |argv: Vec<String>| sessions::start_request(&handle, &l.folder, argv, &env, &l.label);
        let mut answer = self.sessions.start_session(&start(argv.clone())).await;
        let pane_of = |a: &Result<SocketSessionStartAnswer, String>| a.as_ref().ok().map(|a| a.pane.clone());
        if answer.as_ref().is_ok_and(|a| a.state == "exited")
            && self.never_saved(&pane_of(&answer).unwrap_or_default()).await
        {
            let fresh = argv.iter().map(|a| if a == "--resume" { "--session-id".into() } else { a.clone() }).collect();
            answer = self.sessions.start_session(&start(fresh)).await;
        }
        let state = answer.as_ref().ok().map(|a| a.state.as_str()).unwrap_or("missing").to_string();
        let asked = state == "blocked" && answer.as_ref().is_ok_and(|a| a.hooked != Some(true));
        if answer.is_err() || matches!(state.as_str(), "exited" | "missing") || asked {
            if asked {
                // a question at start the node doesn't answer: put away, as a wake's would be
                let _ = self.sessions.stop_session(&handle).await;
            }
            self.launched.lock().unwrap().remove(&handle);
            self.keep();
            return Err(match answer {
                Err(e) => e,
                Ok(a) if asked => format!("it asked {} at start", a.question.as_deref().unwrap_or("a question")),
                Ok(_) => format!("it {state} as it started"),
            });
        }
        if let Some(a) = prepared.and_then(|p| p.account) {
            l.account = Some(a);
        }
        let pane = pane_of(&answer).unwrap_or_default();
        (l.argv, l.build, l.moved_at, l.running) = (argv, self.build.clone(), now(), true);
        self.launched.lock().unwrap().insert(handle, l);
        self.keep();
        Ok((pane, state))
    }

    /// The node starts: what ran here before and isn't running now (a reboot, a crash, a keeper gone past its
    /// time) is resumed by this node alone, from its own list, with no core (MB-461; James, #board-eng 7940
    /// [9720]). One whose conversation is open anywhere else is left as it is, never run twice; one that ended
    /// on its own (`/exit`) isn't brought back.
    pub async fn resume_at_start(self: &Arc<Self>) {
        let was: Vec<Launched> = self.launched.lock().unwrap().values().filter(|l| l.running).cloned().collect();
        let claude_dir = crate::moves::claude_dir();
        for l in was {
            let handle = l.handle.clone();
            let state = self.sessions.session_status(&handle).ok().map(|s| s.state);
            if !matches!(state.as_deref(), Some("missing" | "exited") | None) {
                continue; // carried on from the last node: it never stopped
            }
            let Some(id) = self.session_of(&l) else {
                warn!("session @{handle} isn't resumed at start: no conversation kept for it");
                continue;
            };
            let open = {
                let (dir, id) = (claude_dir.clone(), id.clone());
                crate::runs::off_runtime(move || crate::moves::running(&dir, &id))
            };
            if let Some(pid) = open {
                warn!("session @{handle} isn't resumed at start: its conversation is open in pid {pid}");
                continue;
            }
            let me = self.clone();
            // each on its own: one slow to start holds up none of the others
            tokio::spawn(async move {
                let lock = me.move_lock(&handle);
                let _moving = lock.lock().await;
                let waking = me.wake_lock(&handle);
                let _waking = waking.lock().await;
                let argv = match crate::runs::off_runtime(|| me.rebuilt(&l, &id)) {
                    Ok(a) => a,
                    Err(e) => {
                        warn!("session @{handle} isn't resumed at start: its MCP servers couldn't be set up ({e})");
                        return;
                    }
                };
                let prepared = me.runs.prepare(l.info()).await;
                if let Some(status) = me.status.get() {
                    status.started(&id, &handle, true);
                }
                match me.start_again(l, argv, prepared).await {
                    Ok((pane, state)) => {
                        info!("session @{handle} resumed in {pane} ({state}): it ran here before the node started")
                    }
                    Err(why) => {
                        warn!("session @{handle} isn't resumed at start ({why}): core resumes it at its next post")
                    }
                }
            });
        }
    }

    /// Watches the sessions: finishes runs, and tells core what its sessions are doing.
    pub async fn monitor(self: Arc<Self>) {
        let mut reported = Reported::default();
        let mut followed = std::time::Instant::now();
        loop {
            tokio::time::sleep(self.opts.poll).await;
            let views = match self.sessions.views().await {
                Ok(v) => v,
                Err(e) => {
                    debug!("resident sessions: {e}");
                    continue;
                }
            };
            // a session that ended on its own (`/exit`) isn't brought back at start (resume_at_start)
            let ended: Vec<&str> = views
                .iter()
                .filter(|v| v.state == State::Exited && self.sessions.ended_on_purpose(&v.handle))
                .map(|v| v.handle.as_str())
                .collect();
            let mut forgot = false;
            for h in ended {
                if let Some(l) = self.launched.lock().unwrap().get_mut(h).filter(|l| l.running) {
                    l.running = false;
                    forgot = true;
                }
            }
            if forgot {
                self.keep();
            }
            if let Some(status) = self.status.get() {
                // a session that closed waits on nobody, whatever its hooks said last
                status.seen(&views.iter().map(|v| (v.handle.clone(), v.state)).collect::<Vec<_>>());
            }
            self.reap(&views).await;
            if followed.elapsed() >= FOLLOW_EVERY && !self.following.swap(true, std::sync::atomic::Ordering::SeqCst) {
                followed = std::time::Instant::now();
                let (me, views) = (self.clone(), views.clone());
                tokio::spawn(async move {
                    me.clone().follow_all(views).await;
                    me.following.store(false, std::sync::atomic::Ordering::SeqCst);
                });
            }
            if self.stream.takes("agent.wake") {
                self.report(&views, &mut reported).await;
            }
        }
    }

    async fn reap(&self, views: &[sessions::View]) {
        let runs: Vec<Run> = self.live.lock().unwrap().values().cloned().collect();
        let mut changed = false;
        for r in runs {
            let view = views.iter().find(|v| v.handle == r.handle);
            let state = view.map_or(State::Missing, |v| v.state);
            // its shell never started its program (MB-801): the run fails saying what its terminal showed, though a
            // session that hadn't reported counted as working (starting), which would have ended it done
            if let Some(why) = view.and_then(|v| v.never_started.clone()) {
                self.finish(r.run_id, "failed", Some(format!("@{}'s shell {why}", r.handle)), None, None, false);
                continue;
            }
            if matches!(state, State::Working | State::Blocked) && !r.seen_working {
                if let Some(run) = self.live.lock().unwrap().get_mut(&r.run_id) {
                    run.seen_working = true;
                }
                changed = true;
                continue;
            }
            let quiet = view.and_then(|v| self.status.get()?.quiet_since(&v.pane));
            // started here and never heard from: it never took its prompt, and its clock is its run's
            let known = self.known.lock().unwrap().get(&r.handle).cloned();
            let silent = view
                .zip(known)
                .filter(|(v, id)| quiet.is_none() && self.status.get().is_some_and(|s| s.silent(&v.pane, id)))
                .map(|(v, _)| v.pane.clone());
            let quiet = quiet.or(silent.as_ref().map(|_| r.started));
            if hung(state, quiet, now()) {
                // put away first, so what core sends next isn't typed into it too (its next wake resumes its
                // conversation); then its run fails, and what it took and didn't answer wakes it again (MB-941)
                let shows = match &silent {
                    Some(pane) => Some(self.sessions.screen(pane, false).await.unwrap_or_default())
                        .map(|screen| sessions::last_shown(&screen).unwrap_or_default()),
                    None => None,
                };
                let put_away = self.sessions.stop_session(&r.handle).await.is_ok();
                if self.launched.lock().unwrap().remove(&r.handle).is_some() {
                    self.keep();
                }
                let mins = (now() - quiet.unwrap_or_default()) / 60.0;
                let why = match shows {
                    Some(shows) => format!(
                        "@{}'s session said nothing since it started {mins:.0} min ago; its terminal shows {shows:?}",
                        r.handle
                    ),
                    None => {
                        format!("@{}'s session said nothing for {mins:.0} min mid-turn, with no tool going", r.handle)
                    }
                };
                warn!("run {}: {why}: it's put away as hung", r.run_id);
                self.finish(r.run_id, "failed", Some(why), None, None, put_away);
                continue;
            }
            if let Some((mut status, error)) = run_end(state, r.seen_working, now() - r.started) {
                let mut error = error.map(str::to_string);
                // a usage limit stopped its turn (its StopFailure): idle as if done, it answered nothing
                let limit = (status == "done")
                    .then(|| self.status.get()?.limit_of(&r.handle))
                    .flatten()
                    .and_then(|said| crate::limits::of_run(claude::HARNESS.name, Some(&said), None, now() as i64));
                if let Some(l) = &limit {
                    (status, error) = ("failed", Some(l.message.clone()));
                }
                if let Some(v) = view.filter(|_| status == "done") {
                    // a model Claude Code can't use: it said so and went idle, as if the turn were done
                    let screen = self.sessions.screen(&v.pane, false).await.unwrap_or_default();
                    if let Some(said) = model_error(&screen) {
                        (status, error) = ("failed", Some(said));
                    }
                    if self.live.lock().unwrap().get(&r.run_id) != Some(&r) {
                        continue; // stopped, or given another turn, while its screen was read
                    }
                }
                let context = self.context_of(&r.handle, view);
                self.finish(r.run_id, status, error, limit, context, false);
            }
        }
        if changed {
            self.keep();
        }
    }

    async fn report(&self, views: &[sessions::View], last: &mut Reported) {
        let known = self.known.lock().unwrap().clone();
        let now_said: Vec<Said> = views
            .iter()
            .map(|v| {
                let id = v.session_id.clone().or_else(|| known.get(&v.handle).cloned());
                (v.handle.clone(), v.state.as_str(), id)
            })
            .collect();
        let generation = self.stream.generation();
        if last.sessions.as_ref() == Some(&now_said) && last.generation == generation {
            return;
        }
        if !self.stream.is_up() {
            return; // said when the stream is back
        }
        let sessions: Vec<Value> = views
            .iter()
            .zip(&now_said)
            .map(|(v, (_, state, id))| {
                json!({"handle": v.handle, "state": state, "session_id": id, "since": v.since,
                       "state_since": v.state_since.map(f64::floor)})
            })
            .collect();
        let body = serde_json::value::to_raw_value(&json!({"machine": self.opts.relay.machine, "sessions": sessions}))
            .expect("always encodes");
        match self.stream.call("POST", "/v1/node/agent/resident", &Map::new(), &BTreeMap::new(), Some(&body)).await {
            Ok(r) if r.status < 300 => {
                debug!("told core about {} resident session(s)", views.len());
            }
            Ok(r) if r.status == 404 => {
                if !last.told_404 {
                    info!("core doesn't take resident sessions' states yet (404): carrying on");
                    last.told_404 = true;
                }
            }
            Ok(r) => {
                warn!("telling core about resident sessions: {}", r.status);
                return;
            }
            Err(e) => {
                debug!("telling core about resident sessions: {e}");
                return;
            }
        }
        last.sessions = Some(now_said);
        last.generation = generation;
    }
}

/// The voice extension's live sessions, through the waker (VOICE-6).
impl crate::extensions::LiveCalls for Waker {
    fn join(
        &self,
        j: LiveJoin,
        out: crate::runs::LiveOut,
    ) -> crate::extensions::BoxFuture<'_, Result<AgentsJoinResponse, String>> {
        Box::pin(self.join_live(j, out))
    }

    fn say(
        &self,
        live: i64,
        text: String,
        shown: Vec<crate::types::pointman::v1::call_relay_frame::Shown>,
    ) -> crate::extensions::BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.runs.say(live, &text, &shown).await })
    }

    fn interrupt(&self, live: i64) -> crate::extensions::BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.runs.interrupt(live).await })
    }

    fn leave(&self, live: i64, why: String) -> crate::extensions::BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.runs.leave(live, &why).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wake_params() -> Value {
        json!({"run_id": 512, "handle": "scene", "channel": 1229, "folder": "/tmp", "harness": "claude",
               "model": null, "mcp": "board", "permission_mode": "auto", "allowed_tools": ["mcp__message-board"],
               "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
               "prompt": "You are @scene on the Message Board"})
    }

    fn with(k: &str, v: Value) -> Value {
        let mut p = wake_params();
        p[k] = v;
        p
    }

    #[test]
    fn a_run_knows_the_person_who_started_it() {
        let d = scratch("person-env");
        let env = |p: Value| run_ids(&parse_wake(&p).unwrap(), &d).into_iter().collect::<BTreeMap<_, _>>();
        // a person's post: their handle
        let james = env(with("person", json!("james")));
        assert_eq!((james["MB_RUN_ID"].as_str(), james["MB_RUN_PERSON"].as_str()), ("512", "james"));
        // an agent's mention, a schedule, a workflow: none, but the variable is there, empty
        let none = env(wake_params());
        assert_eq!(none["MB_RUN_PERSON"], "");
        // and the file a resident session reads for each turn's
        assert_eq!(james["MB_RUN_PERSON_FILE"], d.join("run-person/scene").to_string_lossy());
        // its harness, whoever started it (EXT-148)
        assert_eq!((james["MB_RUN_HARNESS"].as_str(), none["MB_RUN_HARNESS"].as_str()), ("claude", "claude"));
        assert_eq!(env(with("harness", json!("codex")))["MB_RUN_HARNESS"], "codex");
        // the name a Spacesheep page shows for it, whatever its harness
        assert_eq!(env(with("harness", json!("codex")))["SPACESHEEP_AGENT_NAME"], "Pointman");
    }

    #[tokio::test]
    async fn a_resident_session_is_told_each_turns_person() {
        // the session's environment can't change after it starts: every prompt writes the person of its posts
        let d = scratch("person-file");
        let waker = waker_in(&d);
        let file = person_file(&waker.opts.state_dir, "scene");
        let prompt = |person: Option<&str>| {
            let mut p = json!({"handle": "scene", "text": "[1] @x: hi"});
            if let Some(h) = person {
                p["person"] = json!(h);
            }
            jobparams::v1::<AgentPromptParams>(&p).unwrap()
        };
        // (no session to type into: the prompt is refused, after the person is kept)
        let _ = waker.prompt(&prompt(Some("james"))).await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "james");
        let _ = waker.prompt(&prompt(None)).await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "");
    }

    #[test]
    fn a_wake_is_read_field_by_field() {
        let w = parse_wake(&wake_params()).unwrap();
        assert_eq!((w.run_id, w.handle.as_str(), w.channel, w.resume), (512, "scene", 1229, false));
        assert_eq!((w.mcp, w.permission_mode.as_str(), w.model), (Mcp::Board, "auto", None));
        // what isn't allowed is refused, with why
        let refused = |p: Value| parse_wake(&p).unwrap_err();
        assert!(refused(with("permission_mode", json!("bypassPermissions"))).contains("permission mode"));
        assert!(refused(with("allowed_tools", json!(["Bash(rm -rf /)"]))).contains("isn't a tool name"));
        assert!(refused(with("allowed_tools", json!(["mcp__x", "--dangerously-skip-permissions x"]))).contains("tool"));
        assert!(refused(with("model", json!("--dangerously-skip-permissions"))).contains("model"));
        assert!(refused(with("model", json!("opus; rm -rf"))).contains("model"));
        assert!(refused(with("session", json!({"id": "not-a-uuid", "how": "new"}))).contains("UUID"));
        assert!(refused(with("session", json!({"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "fork"})))
            .contains("how"));
        assert!(refused(with("handle", json!("Scene"))).contains("handle"));
        assert!(refused(with("mcp", json!("none"))).contains("mcp"));
        assert!(refused(with("prompt", json!("  "))).contains("prompt"));
        // allowed values
        assert_eq!(parse_wake(&with("model", json!("opus[1m]"))).unwrap().model.as_deref(), Some("opus[1m]"));
        assert!(parse_wake(&with("model", json!("claude-sonnet-4-5-20250929"))).is_ok());
        assert!(parse_wake(&with("allowed_tools", json!(["mcp__github__*", "Read"]))).is_ok());
        for m in PERMISSION_MODES {
            assert!(parse_wake(&with("permission_mode", json!(m))).is_ok());
        }
    }

    #[test]
    fn permission_mode_and_tools_are_the_nodes_not_cores() {
        let d = scratch("perm");
        let file = d.join("allow.toml");
        std::fs::write(&file, "").unwrap();
        let mut w = parse_wake(&with("permission_mode", json!("acceptEdits"))).unwrap();
        w.allowed_tools = vec!["Read".into()];
        Allow::load(&file).unwrap().apply_to(&mut w).unwrap();
        assert_eq!(
            (w.permission_mode.as_str(), w.allowed_tools.clone()),
            ("auto", vec!["mcp__message-board".to_string()])
        );
        std::fs::write(&file, "permission_mode = \"plan\"\nallowed_tools = [\"mcp__message-board\", \"Read\"]\n")
            .unwrap();
        Allow::load(&file).unwrap().apply_to(&mut w).unwrap();
        assert_eq!(w.permission_mode, "plan");
        std::fs::write(&file, "permission_mode = \"bypassPermissions\"\n").unwrap();
        assert!(Allow::load(&file).unwrap().apply_to(&mut w).unwrap_err().contains("isn't one this node runs"));
        // a "tool" that's a flag is refused in the allow file too
        for flag in ["--dangerously-skip-permissions", "-p", "--permission-mode"] {
            std::fs::write(&file, format!("allowed_tools = [\"mcp__message-board\", \"{flag}\"]\n")).unwrap();
            assert!(Allow::load(&file).unwrap().apply_to(&mut w).unwrap_err().contains("isn't a tool name"), "{flag}");
        }
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn the_cli_but_its_admin_commands() {
        let t = cli_tools();
        for c in ["post", "secrets run", "projects", "machine fingerprint", "restart", "agents list", "list", "status"]
        {
            assert!(t.contains(&format!("Bash(pointman {c}:*)")) && !t.contains(&format!("Bash(mb {c}:*)")));
        }
        for c in [
            "member",
            "nodes",
            "integrations",
            "health",
            "machine",
            "token",
            "pair",
            "core",
            "serve",
            "launchd",
            "secrets",
            "secrets add",
            "secrets remove",
            "agent",
            "init",
            "add",
            "node",
            "allow",
            "devices",
            "spawn",
            "node service",
            "run",
            "upgrade",
            "remove",
            "agents",
            "agents register",
        ] {
            assert!(!t.contains(&format!("Bash(pointman {c}:*)")));
        }
        assert!(!t.iter().any(|x| x == "Bash(pointman:*)" || x == "Bash(mb:*)"));
    }

    #[test]
    fn a_moved_session_says_which_of_the_machines_servers_it_goes_without() {
        let machine: Vec<String> =
            ["google-workspace", "pointman", "pointman-channel", "spacesheep", "linear"].map(String::from).to_vec();
        let servers: Vec<String> = ["linear", "pointman", "pointman-agent-channel"].map(String::from).to_vec();
        assert_eq!(left_out(&machine, &servers), ["google-workspace", "spacesheep"]);
    }

    #[test]
    fn a_moved_session_resumes_as_a_resident_one_with_no_prompt() {
        let spec = MoveSpec {
            handle: "spark-triage".into(),
            folder: "/w/spark".into(),
            session_id: "14ccd2b8-af5c-45ec-94fa-803e8a4f1f81".into(),
            model: Some("opus".into()),
            mcp: "board".into(),
            mcp_servers: vec!["linear".into()],
            mcp_records: vec![],
            permissions: vec![],
            fresh: false,
            token_later: false,
        };
        let w = spec.wake().unwrap();
        assert!(w.resident && w.resume && w.harness == "claude" && w.mcp == Mcp::Board);
        assert_eq!((w.mcp_servers.clone(), w.model.clone()), (vec!["linear".to_string()], Some("opus".to_string())));
        let a =
            resume_argv(&argv(Path::new("/opt/homebrew/bin/claude"), &w, Path::new("/s/m.json"), None, true, false));
        assert_eq!(&a[..5], ["/opt/homebrew/bin/claude", "--permission-mode", "auto", "--name", "board @spark-triage"]);
        assert!(!a.contains(&w.prompt), "no prompt: it starts idle");
        assert!(a.windows(2).any(|p| p == ["--resume", "14ccd2b8-af5c-45ec-94fa-803e8a4f1f81"]));
        assert!(a.windows(2).any(|p| p == [DEV_CHANNELS, "server:pointman-agent-channel"]));
        // its fields are checked as a wake's are
        for bad in [
            MoveSpec { handle: "Spark".into(), ..spec.clone() },
            MoveSpec { session_id: "w9:p5".into(), ..spec.clone() },
            MoveSpec { model: Some("--dangerously-skip-permissions".into()), ..spec.clone() },
            MoveSpec { mcp: "every".into(), ..spec.clone() },
        ] {
            assert!(bad.wake().is_err(), "{bad:?}");
        }
        // core's registry says board when it has nothing else
        assert_eq!(MoveSpec { mcp: String::new(), ..spec.clone() }.wake().unwrap().mcp, Mcp::Board);
        // an agent with no conversation yet starts a new one under its id
        assert!(!MoveSpec { fresh: true, ..spec }.wake().unwrap().resume);
    }

    #[test]
    fn argv_has_the_prompt_first_and_only_built_flags() {
        let mut w = parse_wake(&with("model", json!("opus"))).unwrap();
        let kept = json!({"allowedMcpServers": [{"serverName": "pointman"}]});
        let a = argv(
            Path::new("/opt/homebrew/bin/claude"),
            &w,
            Path::new("/s/agents-mcp/scene.json"),
            Some(&kept),
            false,
            false,
        );
        assert_eq!(
            a,
            [
                "/opt/homebrew/bin/claude",
                "You are @scene on the Message Board",
                "--permission-mode",
                "auto",
                "--name",
                "board @scene",
                format!("--allowedTools=mcp__message-board,mcp__pointman,{}", cli_tools().join(",")).as_str(),
                "--mcp-config",
                "/s/agents-mcp/scene.json",
                "--settings",
                r#"{"allowedMcpServers":[{"serverName":"pointman"}]}"#,
                "--session-id",
                "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c",
                "--model",
                "opus"
            ]
        );
        // a resident session loads the board's channel, after its settings
        let r = argv(
            Path::new("/opt/homebrew/bin/claude"),
            &w,
            Path::new("/s/agents-mcp/scene.json"),
            Some(&kept),
            true,
            false,
        );
        let at = r.iter().position(|x| x == "--dangerously-load-development-channels").unwrap();
        assert_eq!((r[at - 2].as_str(), r[at + 1].as_str()), ("--settings", "server:pointman-agent-channel"));
        assert_eq!(r.len(), a.len() + 2);
        w.resume = true;
        w.prompt = "--dangerously-skip-permissions".into();
        w.allowed_tools.clear();
        let a = argv(Path::new("claude"), &w, Path::new("/m.json"), None, false, false);
        assert_eq!(a[1], " --dangerously-skip-permissions", "a prompt never reads as a flag");
        // with none configured, the board (under either name, MB-115) and Pointman's CLI are still allowed;
        // and only once when they're configured too
        assert!(a.contains(&format!("--allowedTools=mcp__pointman,mcp__message-board,{}", cli_tools().join(","))));
        assert!(!a.contains(&"--strict-mcp-config".to_string()) && !a.contains(&"--settings".to_string()));
        // the tools of the extensions running on the node (EXT-108) are served as the `pointman` server's, so this one
        // entry covers them all, whatever the agent's tools setting: no prompt for any
        let allowed = a.iter().find_map(|x| x.strip_prefix("--allowedTools=")).unwrap();
        assert!(allowed.split(',').any(|t| t == "mcp__pointman"), "{allowed}");
        w.allowed_tools = vec!["mcp__message-board".into(), "Read".into(), "Bash(mb post:*)".into()];
        let a = argv(Path::new("claude"), &w, Path::new("/m.json"), None, false, false);
        let tools = a.iter().find_map(|x| x.strip_prefix("--allowedTools=")).unwrap();
        assert!(tools.starts_with("mcp__message-board,Read,Bash(mb post:*),mcp__pointman,Bash(pointman post:*),"));
        assert_eq!(tools.matches("mcp__message-board,").count(), 1);
        assert_eq!(tools.matches("Bash(mb post:*)").count(), 1);
        assert!(a.windows(2).any(|p| p[0] == "--resume" && p[1] == w.session_id));
        // a behaviour's files: one argument each, so --add-dir can't take in the flags after it
        w.add_dirs = vec![PathBuf::from("/x/ext/youtube/0.1.0")];
        let a = argv(Path::new("claude"), &w, Path::new("/m.json"), None, false, false);
        let at = a.iter().position(|x| x == "--add-dir=/x/ext/youtube/0.1.0").unwrap();
        assert_eq!(a[at + 1], "--resume");
    }

    #[test]
    fn a_resident_session_resumes_on_another_account() {
        // its command line to resume it: the first prompt out, --resume in place of --session-id
        let w = parse_wake(&with("model", json!("opus"))).unwrap();
        let a =
            argv(Path::new("/opt/homebrew/bin/claude"), &w, Path::new("/s/agents-mcp/scene.json"), None, true, false);
        let r = resume_argv(&a);
        assert_eq!(r.len(), a.len() - 1);
        assert_eq!(r[0], "/opt/homebrew/bin/claude");
        assert!(!r.contains(&"You are @scene on the Message Board".to_string()));
        assert!(r.windows(2).any(|p| p[0] == "--resume" && p[1] == w.session_id));
        assert!(!r.contains(&"--session-id".to_string()));
        assert!(
            r.windows(2).any(|p| p[0] == DEV_CHANNELS && p[1] == "server:pointman-agent-channel"),
            "still the channel"
        );
        // it moves when the hooks pick another account; one they never placed is on the machine's own login
        assert_eq!(move_to(Some("example-team"), Some("hotmail-max")).as_deref(), Some("hotmail-max"));
        assert_eq!(move_to(Some("hotmail-max"), Some("hotmail-max")), None);
        assert_eq!(move_to(None, Some("default")), None);
        assert_eq!(move_to(None, Some("hotmail-max")).as_deref(), Some("hotmail-max"));
        assert_eq!(move_to(Some("work"), None), None); // no hooks' word: it stays

        // what the hooks are asked: a run's fields, its connectors kept on the machine's own login by rota
        let l = Launched {
            handle: "scene".into(),
            argv: r,
            folder: "/Users/x/scene".into(),
            label: "@scene".into(),
            env: BTreeMap::from([("PATH".to_string(), "/usr/bin".to_string())]),
            harness: "claude".into(),
            model: Some("opus".into()),
            connectors: vec!["claude.ai Google Drive".into()],
            account: Some("example-team".into()),
            moved_at: 0.0,
            build: "1a2b-3c-4d.0".into(),
            mcp: Some("board".into()),
            records: vec![],
            running: true,
            profile: None,
        };
        assert_eq!(
            l.info(),
            json!({"handle": "scene", "harness": "claude", "folder": "/Users/x/scene", "model": "opus",
                   "connectors": ["claude.ai Google Drive"]})
        );
        // kept across node restarts, with no token in it
        let kept: Kept = serde_json::from_value(json!({"runs": [], "residents": [l.clone()]})).unwrap();
        assert_eq!(kept.residents, vec![l.clone()]);
        let old: Kept = serde_json::from_value(json!({"runs": []})).unwrap();
        assert!(old.residents.is_empty());
        // what a node from before one session per agent kept: its runs still finish (their thread is no key
        // now), and its per-thread sessions are neither resumed nor moved
        let mut per_thread = serde_json::to_value(&l).unwrap();
        per_thread["thread"] = json!(1229);
        let before: Kept = serde_json::from_value(json!({
            "runs": [{"run_id": 7, "handle": "scene", "thread": 1229, "started": 1.0, "seen_working": true}],
            "sessions": [["scene", 1229, "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c"]],
            "launched": [per_thread]}))
        .unwrap();
        assert_eq!(before.runs.len(), 1);
        assert!(before.session_ids.is_empty() && before.residents.is_empty());
        // one an earlier node kept has no build: started by another as far as a restart goes
        let mut earlier = serde_json::to_value(&l).unwrap();
        earlier.as_object_mut().unwrap().remove("build");
        let kept: Kept = serde_json::from_value(json!({"runs": [], "residents": [earlier]})).unwrap();
        assert_eq!(kept.residents[0].build, "");
    }

    /// Thread 9927 [10555]: a restart kept the command line's old `--settings` and never wrote the MCP file again.
    /// Now its flags come from what its servers are now: `--strict-mcp-config` unless it's granted a connector.
    #[test]
    fn a_session_is_strict_unless_granted_a_connector_and_its_flags_follow_its_servers() {
        let w = parse_wake(&with("session", json!({"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "resume"})))
            .unwrap();
        let mcp = Path::new("/s/agents-mcp/scene.json");
        let a = argv(Path::new("/b/claude"), &w, mcp, None, true, true);
        let at = a.iter().position(|x| x == "--mcp-config").unwrap();
        assert_eq!((a[at + 1].as_str(), a[at + 2].as_str()), ("/s/agents-mcp/scene.json", STRICT));
        assert!(!argv(Path::new("/b/claude"), &w, mcp, None, true, false).contains(&STRICT.to_string()));

        let old_rules = json!({"allowedMcpServers": [{"serverName": "pointman"}, {"serverName": "figma"}]});
        let kept = resume_argv(&argv(Path::new("/b/claude"), &w, mcp, Some(&old_rules), true, false));
        let now = json!({"allowedMcpServers": [{"serverName": "pointman"}, {"serverName": "linear"}],
                         "hooks": {"Stop": "pointman hook Stop"}});
        let strict = with_mcp_flags(&kept, &now, true);
        let at = strict.iter().position(|x| x == "--settings").unwrap();
        assert_eq!(serde_json::from_str::<Value>(&strict[at + 1]).unwrap(), now, "its servers' rules as they are now");
        assert_eq!(strict.iter().filter(|x| *x == STRICT).count(), 1);
        assert_eq!(strict[strict.iter().position(|x| x == "--mcp-config").unwrap() + 2], STRICT);
        // granted a connector since: strict again goes, once
        let loose = with_mcp_flags(&with_mcp_flags(&strict, &now, true), &now, false);
        assert!(!loose.contains(&STRICT.to_string()));
        assert_eq!(loose.len(), kept.len());
        assert!(loose.windows(2).any(|p| p[0] == "--resume" && p[1] == w.session_id));

        // what a session kept from before its servers were kept says by its command line
        let l = Launched {
            handle: "scene".into(),
            argv: kept.clone(),
            folder: "/w/scene".into(),
            label: "@scene".into(),
            env: BTreeMap::new(),
            harness: "claude".into(),
            model: None,
            connectors: vec!["claude.ai Google Drive".into()],
            account: None,
            moved_at: 0.0,
            build: String::new(),
            mcp: None,
            records: vec![],
            running: true,
            profile: None,
        };
        assert_eq!(l.mcp(), Mcp::Board);
        let all =
            Launched { argv: resume_argv(&argv(Path::new("/b/claude"), &w, mcp, None, true, false)), ..l.clone() };
        assert_eq!(all.mcp(), Mcp::All);
        assert_eq!(Launched { mcp: Some("all".into()), ..l.clone() }.mcp(), Mcp::All);
        let mut earlier = serde_json::to_value(&l).unwrap();
        earlier.as_object_mut().unwrap().remove("records");
        earlier.as_object_mut().unwrap().remove("mcp");
        let kept: Kept = serde_json::from_value(json!({"runs": [], "residents": [earlier]})).unwrap();
        assert_eq!(kept.residents[0], l);
        let again = l.as_wake("3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c");
        assert_eq!((again.mcp, again.mcp_servers.clone(), again.resident), (Mcp::Board, l.connectors.clone(), true));
    }

    /// A resident session spawned from a profile (AP1, MB-399), kept and started again (a restart, or resumed at the
    /// node's start, MB-461): its command line keeps the profile's rules and skills, and what's kept names its profile;
    /// its conversation has the persona from its first prompt.
    #[test]
    fn a_kept_session_keeps_its_profile() {
        let mut w = parse_wake(&with("profile", json!("loupe"))).unwrap();
        // as configure leaves it: the profile's rule in its tools, its skills readable
        w.allowed_tools.push("Bash(xcodebuild:*)".into());
        w.add_dirs = vec![PathBuf::from("/x/ext/loupe/0.3.0/skills")];
        let kept =
            resume_argv(&argv(Path::new("/b/claude"), &w, Path::new("/s/agents-mcp/scene.json"), None, true, false));
        let again = with_mcp_flags(&kept, &json!({"hooks": {"Stop": "pointman hook Stop"}}), true);
        assert!(
            again.iter().any(|a| a.starts_with("--allowedTools=") && a.contains("Bash(xcodebuild:*)")),
            "{again:?}"
        );
        assert!(again.contains(&"--add-dir=/x/ext/loupe/0.3.0/skills".to_string()), "{again:?}");
        let l = Launched {
            handle: "scene".into(),
            argv: kept,
            folder: "/w/scene".into(),
            label: "@scene".into(),
            env: BTreeMap::new(),
            harness: "claude".into(),
            model: None,
            connectors: vec![],
            account: None,
            moved_at: 0.0,
            build: String::new(),
            mcp: Some("board".into()),
            records: vec![],
            running: true,
            profile: w.profile.clone(),
        };
        let kept: Kept =
            serde_json::from_value(json!({"runs": [], "residents": [serde_json::to_value(&l).unwrap()]})).unwrap();
        assert_eq!(kept.residents[0].as_wake(&w.session_id).profile.as_deref(), Some("loupe"));
        // one kept before profiles were: none
        let mut earlier = serde_json::to_value(&l).unwrap();
        earlier.as_object_mut().unwrap().remove("profile");
        let kept: Kept = serde_json::from_value(json!({"runs": [], "residents": [earlier]})).unwrap();
        assert_eq!(kept.residents[0].profile, None);
    }

    #[test]
    fn a_restart_resumes_with_this_builds_settings() {
        let hooks = |had: Option<Value>| {
            let mut s = had.unwrap_or_else(|| json!({}));
            s["hooks"] = json!({"Stop": "pointman hook Stop"});
            s
        };
        let w = parse_wake(&with("session", json!({"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "resume"})))
            .unwrap();
        let mcp = Path::new("/s/agents-mcp/scene.json");
        let settings_of = |a: &[String]| -> Value {
            let i = a.iter().position(|x| x == "--settings").expect("--settings");
            serde_json::from_str(&a[i + 1]).unwrap()
        };
        // started by a node with no hooks, but its servers' rules: those stay, this build's hooks go in
        let rules = json!({"allowedMcpServers": [{"serverName": "pointman"}], "hooks": {"Stop": "old"}});
        let old = resume_argv(&argv(Path::new("/b/claude"), &w, mcp, Some(&rules), true, false));
        let new = with_settings(&old, hooks);
        assert_eq!(new.len(), old.len(), "nothing else added or dropped");
        assert_eq!(
            settings_of(&new),
            json!({"allowedMcpServers": [{"serverName": "pointman"}], "hooks": {"Stop": "pointman hook Stop"}})
        );
        let others = |a: &[String]| a.iter().filter(|x| !x.starts_with('{')).cloned().collect::<Vec<_>>();
        assert_eq!(others(&new), others(&old), "the same conversation, flags and channel");
        assert!(new.windows(2).any(|p| p[0] == "--resume" && p[1] == w.session_id));
        // started with no --settings at all: they go in after its MCP config, where a wake's go
        let bare = resume_argv(&argv(Path::new("/b/claude"), &w, mcp, None, true, false));
        let new = with_settings(&bare, hooks);
        assert_eq!(new.len(), bare.len() + 2);
        let at = new.iter().position(|x| x == "--mcp-config").unwrap();
        assert_eq!(new[at + 2], "--settings");
        assert_eq!(settings_of(&new), json!({"hooks": {"Stop": "pointman hook Stop"}}));
        // a build is the program file: another file (an install renames a new one over it) is another build
        let d = scratch("build");
        let exe = d.join("pointman-node");
        std::fs::write(&exe, "one").unwrap();
        let first = build_of(&exe).unwrap();
        assert_eq!(build_of(&exe).as_deref(), Some(first.as_str()));
        std::fs::write(d.join("new"), "two").unwrap();
        std::fs::rename(d.join("new"), &exe).unwrap();
        assert_ne!(build_of(&exe).unwrap(), first);
        assert_eq!(build_of(&d.join("missing")), None);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_wake_carries_its_granted_servers_and_the_machines_are_found() {
        assert!(parse_wake(&wake_params()).unwrap().mcp_servers.is_empty());
        let w = parse_wake(&with("mcp_servers", json!(["claude.ai Google Drive"]))).unwrap();
        assert_eq!(w.mcp_servers, vec!["claude.ai Google Drive"]);
        assert!(parse_wake(&with("mcp_servers", json!("x"))).is_err());
        let d = scratch("machine-servers");
        let folder = d.join("scene");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(".mcp.json"), r#"{"mcpServers": {"blender": {}}}"#).unwrap();
        let cj = d.join("claude.json");
        let body = json!({"mcpServers": {"pointman": {}, "spacesheep": {}},
                          "projects": {folder.to_string_lossy(): {"mcpServers": {"figma": {}}}}});
        std::fs::write(&cj, body.to_string()).unwrap();
        assert_eq!(machine_servers(&cj, &folder), vec!["pointman", "spacesheep", "figma", "blender"]);
    }

    /// James, thread 6914 [9828]: an extension's MCP server this node serves (Spacesheep) goes to every run, granted
    /// or not. A name granted from Claude Code's own config no longer reaches it: core's records are the only source.
    #[test]
    fn every_run_gets_what_the_node_serves() {
        let (exe, socket) = (Path::new("/bin/pointman"), PathBuf::from("/s/node.sock"));
        let served = (vec!["spacesheep".to_string(), "pointman".to_string()], socket.clone());
        let got = served_servers("tok", exe, &served);
        // and the gateway (EXT-174), to the workspace's servers the agent is given, in every run
        let gateway = json!({"type": "stdio", "command": "/bin/pointman",
                             "args": ["mcp", "--gateway", "--socket", "/s/node.sock"], "env": {"MB_TOKEN": "tok"}});
        assert_eq!(
            Value::Object(got),
            json!({"spacesheep": {"type": "stdio", "command": "/bin/pointman",
                                  "args": ["mcp", "--server", "spacesheep", "--socket", "/s/node.sock"],
                                  "env": {"MB_TOKEN": "tok"}},
                   "pointman-tools": gateway})
        );
        assert_eq!(Value::Object(served_servers("tok", exe, &(vec![], socket))), json!({"pointman-tools": gateway}));
    }

    #[test]
    fn a_wake_carries_cores_records_for_it() {
        assert!(parse_wake(&wake_params()).unwrap().mcp_records.is_empty());
        let w = parse_wake(&with(
            "mcp_records",
            json!([{"name": "linear", "transport": "http", "url": "https://mcp.linear.app/mcp",
                    "headers": {"Authorization": "secret:LINEAR_KEY"}, "auth": "header", "secrets": {"LINEAR_KEY": null}},
                   {"name": "bad", "transport": "http", "url": "https://x", "headers": {"A": "plain"}}]),
        ))
        .unwrap();
        // one that doesn't check is left out, the wake isn't refused for it
        assert_eq!(w.mcp_records.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["linear"]);
        assert!(parse_wake(&with("mcp_records", json!("linear"))).is_err());
    }

    #[test]
    fn granted_rules_reach_the_runs_unless_the_node_says_no() {
        for ok in ["Bash(gh pr merge:*)", "Edit(src/**)", "mcp__linear__create_issue", "Read"] {
            assert!(granted_rule_ok(ok), "{ok}");
        }
        for bad in [
            "Bash",
            "Bash(*)",
            "Write",
            "Edit(/**)",
            "Bash(pointman token create:*)",
            "Bash(sudo ls)",
            "mcp__pointman__create_post",
            "Shell(ls)",
        ] {
            assert!(!granted_rule_ok(bad), "{bad}");
        }
        let mut w = parse_wake(&with("permissions", json!(["Bash(gh pr merge:*)", "Bash(*)"]))).unwrap();
        let allow: Allow = toml::from_str("").unwrap();
        allow.apply_to(&mut w).unwrap();
        assert!(w.allowed_tools.contains(&"Bash(gh pr merge:*)".to_string()));
        assert!(!w.allowed_tools.contains(&"Bash(*)".to_string()), "too broad: dropped here too");
        let mut w = parse_wake(&with("permissions", json!(["Bash(gh pr merge:*)"]))).unwrap();
        let off: Allow = toml::from_str("permission_grants = false").unwrap();
        off.apply_to(&mut w).unwrap();
        assert!(!w.allowed_tools.contains(&"Bash(gh pr merge:*)".to_string()), "this machine turned grants off");
    }

    #[test]
    fn the_nodes_extensions_not_the_agents_behaviours() {
        // core's list of an agent's behaviours goes unread: the node's own are every run's (thread 6914 [9835])
        assert!(parse_wake(&with("behaviors", json!(["karpathy", 3]))).is_ok());
    }

    #[test]
    fn a_wake_carries_what_its_profile_is_missing() {
        assert_eq!(parse_wake(&wake_params()).unwrap().missing, []);
        let w = parse_wake(&with(
            "missing",
            json!([{"id": "opendesign", "why": "makes the designs", "how": "ask an owner"}, {"id": "../x"}]),
        ))
        .unwrap();
        let want = crate::profiles::Missing {
            id: "opendesign".into(),
            why: "makes the designs".into(),
            how: "ask an owner".into(),
        };
        assert_eq!(w.missing, [want], "one that isn't an extension is left out, and the wake goes ahead");
        assert!(parse_wake(&with("missing", json!({"id": "x"}))).unwrap_err().contains("missing"));
    }

    #[test]
    fn a_wake_carries_its_profile() {
        assert_eq!(parse_wake(&wake_params()).unwrap().profile, None);
        assert_eq!(parse_wake(&with("profile", json!(null))).unwrap().profile, None);
        assert_eq!(parse_wake(&with("profile", json!(""))).unwrap().profile, None);
        assert_eq!(parse_wake(&with("profile", json!("loupe"))).unwrap().profile.as_deref(), Some("loupe"));
        assert!(parse_wake(&with("profile", json!(["loupe"]))).unwrap_err().contains("profile"));
    }

    /// The workspace's notes for it (AP6, MB-404): text, null from a core with none, nothing from one before them.
    #[test]
    fn a_wake_carries_its_notes() {
        assert_eq!(parse_wake(&wake_params()).unwrap().notes, "");
        assert_eq!(parse_wake(&with("notes", json!(null))).unwrap().notes, "");
        assert_eq!(parse_wake(&with("notes", json!("Ship on Fridays."))).unwrap().notes, "Ship on Fridays.");
        assert!(parse_wake(&with("notes", json!(4))).unwrap_err().contains("notes"));
    }

    #[test]
    fn uuids_tools_models() {
        assert!(valid_uuid("3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c"));
        assert!(!valid_uuid("3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2") && !valid_uuid("x") && !valid_uuid(""));
        assert!(valid_tool("mcp__message-board") && valid_tool("Read") && valid_tool("mcp__github__*"));
        assert!(!valid_tool("Bash(git *)") && !valid_tool("a b") && !valid_tool("") && !valid_tool("a:b"));
        // never a flag, never a list
        for flag in ["--dangerously-skip-permissions", "-p", "--permission-mode", "-", "_x", "*", "9x", "a,b"] {
            assert!(!valid_tool(flag), "{flag}");
        }
        assert!(valid_model("opus") && valid_model("claude-opus-4-5") && valid_model("opus[1m]"));
        assert!(valid_model("zai-coding-plan/glm-5.3") && valid_model("zai-coding-plan/glm-5.3#high"));
        assert!(!valid_model("-x") && !valid_model("a b") && !valid_model(""));
        for model in ["--model=bad", "provider/model;pwd", "provider/$(pwd)", "provider/model\n", "a\0b"] {
            assert!(!valid_model(model), "{model:?}");
        }
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-node-wakes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// A waker with everything in `d`, its stream down: nothing reaches core or a terminal.
    fn waker_in(d: &Path) -> Arc<Waker> {
        let stream = Stream::with_wait(Duration::from_millis(20), crate::proto::Offer::default());
        let sessions = Sessions::new(sessions::Options {
            state_dir: d.join("sessions"),
            exe: "pointman-node".into(),
            node_exe: "pointman-node".into(),
            shell: "/bin/sh".into(),
            settle: Duration::from_secs(1),
            alone: Duration::from_secs(5),
            starts_within: crate::sessions::STARTS_WITHIN,
        });
        let opts = Options {
            allow_file: d.join("allow.toml"),
            harnesses: crate::harnesses::Search::here(None),
            board: Board { claude_json: d.join("claude.json"), agents_dir: d.join("agents") },
            relay: Relay { exe: d.join("pointman-node"), socket: d.join("node.sock"), machine: "studio".into() },
            state_dir: d.to_path_buf(),
            extensions_dir: d.join("extensions"),
            extension_state: d.join("extension-state"),
            poll: Duration::from_millis(50),
            board_url: "http://127.0.0.1:9".into(),
            vault: None,
        };
        Waker::new(opts, sessions, stream)
    }

    /// MB-873: an agent's own folders, which a delivery or a share by it may send from, are this node's records of
    /// it: wake.toml's folder for it, the folder its latest session here started in, its private home and its Claude
    /// Code scratch. Never another agent's, and none for a handle the node has no record of or doesn't run.
    #[tokio::test]
    async fn an_agents_own_folders_are_the_nodes_records_of_it() {
        let d = scratch("own-folders");
        let (repo, other, home) = (d.join("repos/sheepglm"), d.join("repos/scene"), d.join("homes/opencode/sheepglm"));
        let (tmp, session) = (d.join("claude-tmp"), "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c");
        let scratchpad = tmp.join("-Users-j-repos-sheepglm").join(session);
        for dir in [&repo, &other, &home, &scratchpad] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let wake_toml = d.join("wake.toml");
        let maestro = d.join("maestro");
        std::fs::write(
            &wake_toml,
            format!("[[agents]]\nhandle = \"maestro\"\ndir = {:?}\n", maestro.to_string_lossy()),
        )
        .unwrap();
        let w = waker_in(&d);
        assert_eq!(w.own_folders("sheepglm", &wake_toml, &tmp), [home.clone()], "its home alone, before it's run here");
        w.started("sheepglm", session, "opencode", 19090, &repo);
        w.started("scene", "57eb8719-716c-59cb-ae63-4d9fcda6ba0a", "claude", 0, &other);
        let mut want = vec![home.clone(), repo.clone(), scratchpad.clone()];
        want.sort();
        assert_eq!(w.own_folders("sheepglm", &wake_toml, &tmp), want);
        assert_eq!(w.own_folders("scene", &wake_toml, &tmp), [other.clone()]);
        assert_eq!(w.own_folders("maestro", &wake_toml, &tmp), [maestro.clone()]);
        assert!(w.own_folders("nobody", &wake_toml, &tmp).is_empty());
        assert!(w.own_folders("../sheepglm", &wake_toml, &tmp).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// EXT-131: a post typed into an agent's session moves the channel `agents.sessions` says, so a resident session
    /// opened by a post in one channel and working in another says the other, after a node restart too. A prompt
    /// naming no channel leaves it, and one for an agent never started here makes no record.
    #[tokio::test]
    async fn a_prompt_moves_its_agents_channel() {
        fn channel_of(w: &Waker, wake_toml: &Path) -> Option<String> {
            let sessions = w.agent_sessions(wake_toml);
            let scene = sessions.into_iter().find(|(h, _)| h == "scene")?.1;
            scene.channel.as_option().map(|c| c.id.clone())
        }
        let prompt = |handle: &str, channel: Option<&str>| {
            let mut params = crate::jobs::fixture_params("agent.prompt");
            params["agent"]["name"] = json!(handle);
            match channel {
                Some(c) => params["channel"]["id"] = json!(c),
                None => drop(params.as_object_mut().unwrap().remove("channel")),
            }
            Command { id: 7, kind: "agent.prompt".into(), params, machine: None, created_at: None, created_by: None }
        };
        let d = scratch("prompt-channel");
        let wake_toml = d.join("wake.toml");
        std::fs::write(&wake_toml, format!("[[agents]]\nhandle = \"scene\"\ndir = {:?}\n", d.to_string_lossy()))
            .unwrap();
        let w = waker_in(&d);
        w.started("scene", "6f1c2a1e-8b0d-5c3e-9a4f-2d7e8b9c0a1b", "claude", 37227, &d);
        assert_eq!(channel_of(&w, &wake_toml).as_deref(), Some("ch_37227"));
        // waiting for a move, so nothing needs a session to type into
        w.hold("scene");
        w.hold("maestro");
        for (handle, channel) in [("scene", Some("ch_37225")), ("scene", None), ("maestro", Some("ch_37225"))] {
            let out = w.perform(&prompt(handle, channel)).await;
            assert_eq!(out.status, "done", "{handle}: {}", out.message);
        }
        assert_eq!(channel_of(&w, &wake_toml).as_deref(), Some("ch_37225"));
        assert!(!w.latest.lock().unwrap().contains_key("maestro"));
        assert_eq!(channel_of(&waker_in(&d), &wake_toml).as_deref(), Some("ch_37225"), "kept over a restart");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The fixtures' agent.* jobs, through their messages: the wake as parse_wake reads it (core's live answer too);
    /// as jobs, a wake and a prompt for an agent being moved into the node wait for it, read whole; and params that
    /// don't read fail the job, naming the field.
    #[tokio::test]
    async fn the_fixtures_wake_prompt_and_stop() {
        let job = crate::jobs::fixture;
        let w = parse_wake(&job("agent.wake")["params"]).unwrap();
        assert_eq!(
            (w.run_id, w.handle.as_str(), w.channel, w.folder.as_str(), w.harness.as_str()),
            (3301, "scene", 18120, "~/agents/scene", "claude")
        );
        assert_eq!((w.model.clone(), w.mcp, w.resume, w.resident), (None, Mcp::Board, true, true));
        assert_eq!(w.session_id, "6f1c2a1e-8b0d-5c3e-9a4f-2d7e8b9c0a1b");
        assert_eq!(
            (w.mcp_servers.as_slice(), w.permissions.as_slice()),
            (["claude.ai Linear".to_string()].as_slice(), ["Bash(git status:*)".to_string()].as_slice())
        );
        assert_eq!(w.mcp_records.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["docs"]);
        assert_eq!(w.mcp_records[0].secrets["docs_token"].as_ref().map(|s| s.secret_id), Some(77));
        assert_eq!((w.notes.as_str(), w.profile.as_deref()), ("Edits James's videos.", None));
        let resolve = crate::profiles::Missing { id: "resolve".into(), why: String::new(), how: "install".into() };
        assert_eq!(w.missing, [resolve]);
        assert!(w.prompt.starts_with("New posts for @scene in #video"), "{}", w.prompt);
        let d = scratch("fixtures");
        let waker = waker_in(&d);
        waker.hold("scene");
        let cmd = |kind: &str| Command {
            id: 7,
            kind: kind.into(),
            params: crate::jobs::fixture_params(kind),
            machine: None,
            created_at: None,
            created_by: None,
        };
        for kind in ["agent.wake", "agent.prompt"] {
            let out = waker.perform(&cmd(kind)).await;
            assert_eq!(
                (out.status, out.result),
                ("done", Some(json!({"state": "working"}))),
                "{kind}: {}",
                out.message
            );
        }
        match &waker.held.lock().unwrap()["scene"][..] {
            [Held::Wake(w), Held::Prompt { run, text, .. }] => {
                assert_eq!((w.run_id, *run, text.as_str()), (3301, Some(3302), "[19850] @james: and the outro"))
            }
            other => panic!("{} held", other.len()),
        }
        let out = waker.perform(&Command { machine: Some("laptop".into()), ..cmd("agent.stop") }).await;
        assert_eq!(out.message, "this command is for machine laptop; this node is on studio");
        let out = waker.perform(&Command { params: json!({"agent": 7}), ..cmd("agent.stop") }).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.starts_with("agent.stop's params: AgentStopParams: "), "{}", out.message);
        let mut bad = crate::jobs::fixture_params("agent.wake");
        bad["mcp"] = json!("TOOLS_NONE");
        let out = waker.perform(&Command { params: bad, ..cmd("agent.wake") }).await;
        assert!(out.message.starts_with("agent.wake's params: AgentWakeParams: "), "{}", out.message);
        std::fs::remove_dir_all(&d).ok();
    }

    /// James, thread 649 [12181]: no list of folders, terminals, extensions, upkeep or stdio servers. A file from
    /// before with them is read as it is, those keys ignored, and the rest of it counts.
    #[test]
    fn an_allowlist_from_before_still_reads_its_other_keys() {
        let d = scratch("allow");
        let file = d.join("node-allow.toml");
        let old = "folders = [\"/tmp\"]\nextensions = [\"karpathy\"]\nterminals = [\"shell\"]\nupkeep = [\"update\"]\n\
                   mcp_stdio = true\npermission_mode = \"plan\"\nquestions = true\n";
        std::fs::write(&file, old).unwrap();
        let a = Allow::load(&file).unwrap();
        assert_eq!((a.permission_mode.as_deref(), a.questions), (Some("plan"), true));
        // ~ is home
        assert_eq!(expand("~/x"), config::home().join("x"));
        std::fs::remove_dir_all(d).ok();
    }

    /// Any absolute folder, made when it isn't there yet, and resolved; never a relative one (thread 649 [12181]).
    #[cfg(unix)]
    #[test]
    fn an_agent_runs_in_any_absolute_folder() {
        let d = scratch("folders");
        std::fs::create_dir_all(d.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(d.join("elsewhere"), d.join("escape")).unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        assert_eq!(agent_folder(&s(&d.join("elsewhere"))).unwrap(), d.join("elsewhere"));
        assert_eq!(agent_folder(&s(&d.join("escape/x"))).unwrap(), d.join("elsewhere/x"));
        assert_eq!(agent_folder(&s(&d.join("new/scene"))).unwrap(), d.join("new/scene"));
        assert!(d.join("new/scene").is_dir());
        assert!(agent_folder("relative/x").unwrap_err().contains("absolute"));
        std::fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn questions_are_off_until_the_file_says_so() {
        let d = scratch("questions");
        let file = d.join("node-allow.toml");
        // the other settings stay when questions are switched on and off
        std::fs::write(&file, "permission_mode = \"plan\"\n").unwrap();
        assert!(!Allow::load(&file).unwrap().questions);
        assert!(allow_questions(&file, true).unwrap() && Allow::load(&file).unwrap().questions);
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!allow_questions(&file, false).unwrap() && !Allow::load(&file).unwrap().questions);
        assert_eq!(Allow::load(&file).unwrap().permission_mode.as_deref(), Some("plan"));
        std::fs::remove_dir_all(d).ok();
    }

    /// MB-269: devices pinned at the machine, the workspace they sign for, and what needs a signature.
    #[cfg(unix)]
    #[test]
    fn devices_are_pinned_here_and_decide_what_needs_signing() {
        let d = scratch("devices");
        let file = d.join("node-allow.toml");
        std::fs::write(&file, "questions = true\n").unwrap();
        let none = Allow::load(&file).unwrap();
        for w in ["shell", "session", "keys", "answer"] {
            assert!(!none.requires(w), "nothing's signed before a device is pinned ({w})");
        }
        let (_, phone) = crate::signed::tests::device(1);
        let (_, mac) = crate::signed::tests::device(2);
        assert_eq!(pin_device(&file, phone.clone(), "ws_1").unwrap().len(), 1);
        assert_eq!(pin_device(&file, mac.clone(), "ws_1").unwrap().len(), 2);
        assert_eq!(pin_device(&file, phone.clone(), "ws_1").unwrap().len(), 2, "pinned again: replaced");
        assert!(pin_device(&file, phone.clone(), "ws_2").unwrap_err().contains("workspace ws_1"));
        let a = Allow::load(&file).unwrap();
        assert_eq!((a.devices.len(), a.workspace.as_deref(), a.questions), (2, Some("ws_1"), true));
        assert_eq!(a.devices[0], mac, "as pinned");
        for (w, need) in [("shell", true), ("keys", true), ("answer", true), ("session", false)] {
            assert_eq!(a.requires(w), need, "{w}");
        }
        assert_eq!(
            set_require_signed(&file, &["session".into(), "shell".into()]).unwrap().unwrap(),
            ["session", "shell"]
        );
        let a = Allow::load(&file).unwrap();
        assert!(a.requires("session") && a.requires("shell") && !a.requires("keys"));
        assert!(set_require_signed(&file, &["root".into()]).unwrap_err().contains("isn't something to sign"));
        assert_eq!(set_require_signed(&file, &["default".into()]).unwrap(), None);
        assert!(Allow::load(&file).unwrap().requires("keys"));
        assert_eq!(unpin_device(&file, &phone.fingerprint.to_lowercase()).unwrap().len(), 1);
        assert!(unpin_device(&file, &phone.fingerprint).unwrap_err().contains("no device"));
        assert!(unpin_device(&file, &mac.fingerprint).unwrap().is_empty());
        assert!(!Allow::load(&file).unwrap().requires("shell"), "none pinned: nothing signed");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(d).ok();
    }

    #[cfg(unix)]
    #[test]
    fn the_board_token_and_mcp_config() {
        let d = scratch("board");
        let folder = d.join("scene");
        std::fs::create_dir_all(&folder).unwrap();
        let claude_json = d.join("claude.json");
        std::fs::write(
            &claude_json,
            json!({"mcpServers": {"message-board": {"type": "http", "url": "https://b/mcp",
                                                    "headers": {"Authorization": "Bearer user-token"}}},
                   "projects": {folder.to_string_lossy(): {"mcpServers": {
                       "message-board": {"type": "stdio", "command": "pointman", "args": ["mcp"],
                                         "env": {"MB_TOKEN": "project-token"}},
                       "local-one": {"type": "stdio", "command": "x"}}}}})
            .to_string(),
        )
        .unwrap();
        let board = Board { claude_json, agents_dir: d.join("agents") };
        // the project's, then the token file's over it, and the user's for anyone else
        assert_eq!(board.find("scene", &[&folder]).0.as_deref(), Some("project-token"));
        assert_eq!(board.find("other", &[&d]).0.as_deref(), Some("user-token"));
        std::fs::create_dir_all(d.join("agents")).unwrap();
        std::fs::write(d.join("agents/scene.token"), "file-token\n").unwrap();
        let (token, local) = board.find("scene", &[&folder]);
        assert_eq!(token.as_deref(), Some("file-token"));
        assert!(local.contains_key("local-one"));

        std::fs::write(folder.join(".mcp.json"), r#"{"mcpServers": {"proj": {"command": "p"}}}"#).unwrap();
        let w = parse_wake(&wake_params()).unwrap();
        let relay = Relay { exe: "/bin/pointman-node".into(), socket: "/s/node.sock".into(), machine: "studio".into() };
        let (cfg, strict) = mcp_config(&w, "file-token", &relay, dot_mcp(&folder), local);
        assert!(strict);
        let servers = cfg["mcpServers"].as_object().unwrap();
        let mut names: Vec<&String> = servers.keys().collect();
        names.sort();
        assert_eq!(names, ["local-one", "pointman", "proj"]); // the project's own board entry gives way
        assert_eq!(
            servers["pointman"],
            json!({"type": "stdio", "command": "/bin/pointman-node", "args": ["mcp", "--socket", "/s/node.sock"],
                   "env": {"MB_TOKEN": "file-token", "MB_SESSION": w.session_id, "MB_MACHINE": "studio"}})
        );
        let mut all = w.clone();
        all.mcp = Mcp::All;
        let (cfg, strict) = mcp_config(&all, "t", &relay, Map::new(), Map::new());
        assert!(!strict && cfg["mcpServers"].as_object().unwrap().len() == 1);
        let file = write_mcp_config(&mcp_dir(&d), "scene", &cfg).unwrap();
        assert_eq!(file, d.join("agents-mcp/scene.json"), "one per agent");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(mcp_dir(&d)).unwrap().permissions().mode() & 0o777, 0o700);
        // a resident session's channel: `pointman channel` as the agent, with core's URL
        let ch = channel_server(Path::new("/bin/pointman"), None, "https://board.example", "file-token");
        assert_eq!(
            ch,
            json!({"type": "stdio", "command": "/bin/pointman", "args": ["channel", "--name", "pointman-agent-channel"],
                   "env": {"POINTMAN_BOARD_URL": "https://board.example", "POINTMAN_BOARD_TOKEN": "file-token"}})
        );
        // a node on a socket of its own names it, so the channel tells that node each post's thread (EXT-131)
        let ch = channel_server(Path::new("/bin/pointman"), Some(Path::new("/s/node.sock")), "https://b", "t");
        assert_eq!(ch["args"], json!(["channel", "--name", "pointman-agent-channel", "--socket", "/s/node.sock"]));
        // in the settings' allowedMcpServers with the session's other own servers
        let own = vec!["pointman".to_string(), CHANNEL.to_string()];
        let settings = crate::connectors::settings(&own, &[], Some(&[]), &[], &[]);
        assert_eq!(
            settings["allowedMcpServers"],
            json!([{"serverName": "pointman"}, {"serverName": "pointman-agent-channel"}])
        );
        assert_eq!(token_of(&json!({"env": {"MB_TOKEN": "relay"}})).as_deref(), Some("relay"));
        assert_eq!(token_of(&json!({"headers": {"Authorization": "Basic x"}})), None);
        std::fs::remove_dir_all(d).ok();
    }

    #[test]
    fn runs_end_as_the_waker_ends_them() {
        assert_eq!(run_end(State::Working, false, 100.0), None);
        assert_eq!(run_end(State::Blocked, true, 100.0), None);
        assert_eq!(run_end(State::Idle, true, 1.0), Some(("done", None)));
        assert_eq!(run_end(State::Idle, false, 10.0), None);
        assert_eq!(run_end(State::Idle, false, 31.0), Some(("done", None)));
        assert_eq!(run_end(State::Exited, false, 2.0), None);
        assert_eq!(
            run_end(State::Exited, false, 6.0),
            Some(("failed", Some("its session closed before it started work")))
        );
        assert_eq!(run_end(State::Missing, true, 6.0), Some(("done", None)));
    }

    /// A session is hung only when it's working with no tool going and has said nothing for 30 minutes (MB-941). A
    /// tool going (one 31-minute call), a question to a person, or a session whose hooks never say a tool started
    /// (an older build's) has no quiet clock: status.rs's `quiet_since` is None for them.
    #[test]
    fn a_session_is_hung_after_30_quiet_minutes_between_tools() {
        let t = 1_000_000.0;
        assert!(!hung(State::Working, Some(t - 29.0 * 60.0), t));
        assert!(hung(State::Working, Some(t - 31.0 * 60.0), t));
        assert!(!hung(State::Working, None, t), "in a 31-minute tool call, or an older build's session");
        assert!(!hung(State::Blocked, Some(t - 31.0 * 60.0), t), "waiting on a person");
        assert!(!hung(State::Idle, Some(t - 31.0 * 60.0), t));
    }

    /// The top of a session's screen as Claude Code 2.1.284 drew it with `--model sonnet-5.5`.
    const TOP: &str = " ▐▛███▛█   Claude Code v2.1.284\n▝▜██████▀  sonnet-5.5 · Claude Max\n ▝▝   ▝▝   ~/agents/scout\n\n\
                       ▎ Channels (experimental) messages from server:pointman-channel inject directly in this session\n\n";
    const ERROR: &str = "⏺ There's an issue with the selected model (sonnet-5.5). It may not exist or you may not have access to it. Run\n  \
                         /model to pick a different model.\n\n✻ Brewed for 1s · done 2:21 PM\n";
    const SAID: &str =
        "There's an issue with the selected model (sonnet-5.5). It may not exist or you may not have access to it.";

    /// Its prompt box at the bottom, with `typed` in it.
    fn prompt_box(typed: &str) -> String {
        let rule = "─".repeat(60);
        format!("\n\n{rule}\n❯{typed}\n{rule}\n  -- INSERT -- ⏵⏵ auto mode on (shift+tab to cycle)\n")
    }

    #[test]
    fn a_model_claude_code_cant_use_fails_the_run() {
        // the reply to the wake's prompt, wrapped over two lines: one line, without the advice to run /model
        let screen = format!("{TOP}❯ say hi in one word\n\n{ERROR}{}", prompt_box(""));
        assert_eq!(model_error(&screen).as_deref(), Some(SAID));
        // a second turn's too: the last prompt's reply is the same error
        let again = format!("{TOP}❯ say hi in one word\n\n{ERROR}\n❯ and again\n\n{ERROR}{}", prompt_box(""));
        assert_eq!(model_error(&again).as_deref(), Some(SAID));
        // a long prompt run off the top of the screen: what's left is its reply
        assert_eq!(model_error(&format!("  …the prompt's last lines\n\n{ERROR}")).as_deref(), Some(SAID));
        // wrapped narrower, another model: still one line
        let narrow = "❯ hi\n\n⏺ There's an issue with the selected model\n  (claude-nope-9). It may not exist or you may\n  not have \
                      access to it. Run /model to pick a\n  different model.\n";
        assert_eq!(
            model_error(narrow).as_deref(),
            Some("There's an issue with the selected model (claude-nope-9). It may not exist or you may not have access to it.")
        );
    }

    #[test]
    fn only_this_runs_reply_counts() {
        // a resumed session: the error was an older turn's, above this run's prompt and its reply
        let resumed = format!("{TOP}❯ say hi in one word\n\n{ERROR}\n❯ the posts since\n\n⏺ Hi.\n{}", prompt_box(""));
        assert_eq!(model_error(&resumed), None);
        // nor before it has answered
        let waiting = format!("{TOP}❯ say hi in one word\n\n{ERROR}\n❯ the posts since\n{}", prompt_box(""));
        assert_eq!(model_error(&waiting), None);
        // the prompt box isn't a prompt it answered
        let typed = format!("{TOP}❯ say hi in one word\n\n{ERROR}{}", prompt_box(" something typed"));
        assert_eq!(model_error(&typed).as_deref(), Some(SAID));
        // the catalogue warning at start is only a warning; quoting the error isn't saying it
        let fine = format!(
            "\"sonnet-5.5\" isn't described by this version's model catalog; update Claude Code\n{TOP}❯ what does it say?\n\n\
             ⏺ It says: There's an issue with the selected model (sonnet-5.5).\n{}",
            prompt_box("")
        );
        assert_eq!(model_error(&fine), None);
        assert_eq!(model_error(""), None);
    }

    #[test]
    fn sessions_get_a_path_with_homebrew_and_local_bin() {
        let p = session_path();
        assert!(p.starts_with(&config::home().join(".local/bin").to_string_lossy().into_owned()));
        assert!(p.contains(":/opt/homebrew/bin:") && p.ends_with("/usr/sbin:/sbin"));
        // only folders that are there, and NixOS's when they are
        for d in ["/run/wrappers/bin", "/run/current-system/sw/bin"] {
            assert_eq!(p.split(':').any(|x| x == d), cfg!(target_os = "linux") && Path::new(d).is_dir(), "{d}");
        }
    }
}
