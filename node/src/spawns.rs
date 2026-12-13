//! Agents spawned, renamed and despawned on the board (MB-349; the Python node's `handle_spawn`,
//! `handle_rename` and `handle_despawn`): the jobs `spawn`, `rename_agent` and `despawn`.
//!
//! - **spawn** (a /spawn post): the agent's folder, any absolute one, made if it isn't there (James, thread 649
//!   [12181]: no list of folders), and its own board token in `<agents_dir>/<handle>.token`, where wakes find it.
//!   Then core's `ready` says hello to it in the thread, and closes the job itself: the node doesn't
//!   report it again. Core keeps the agent's harness, model and folder for its wakes, so there's no
//!   wake.toml here. One from a profile (AP1, MB-399) needs it installed here, as its wakes read it
//!   (profiles.rs); otherwise it fails before the folder is made (`profile_missing`).
//! - **rename_agent** (its update_me handle): the token file follows it to the new name; its MCP configs go,
//!   made again under the new name at its next wake.
//! - **despawn** (a /despawn post): the agent's resident session closes (or its `claude -p` run stops),
//!   as `agent.stop` does, so it doesn't stay open in the node or in Machines; then the token file goes
//!   (core has revoked it), and its MCP configs, which hold it. Its folder stays.
//!
//! What touches files runs through `runs::off_runtime`, as wakes do: a folder macOS makes wait (sandboxd
//! hung on 8 Oct) holds up only this job, never the runtime's other tasks.

use std::io::Write as _;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value};
use tracing::info;

use crate::harnesses::{self, label};
use crate::jobparams;
use crate::jobs::{Outcome, FINISHED_IN_CORE};
use crate::proto::Command;
use crate::runs::off_runtime;
use crate::sessions;
use crate::stream::Stream;
use crate::types::pointman::v1::{DespawnParams, RenameAgentParams, SpawnParams, SpawnResult};
use crate::wakes::Waker;

/// The job kinds this module answers.
pub const KINDS: [&str; 3] = ["spawn", "despawn", "rename_agent"];

pub fn is_spawn_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// A handle as core makes them (board.py's rename, spawning.py's HANDLE): `[a-z0-9][a-z0-9_-]{0,31}`.
/// Only such a name becomes part of a file's name here.
fn board_handle(h: &str) -> bool {
    let mut chars = h.chars();
    matches!(chars.next(), Some('a'..='z' | '0'..='9'))
        && h.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

pub struct Options {
    /// Where a spawn's harness is found (harnesses.rs), as wakes find it.
    pub harnesses: harnesses::Search,
    /// This machine, as `pm add <harness> --nodes` names it when its harness isn't installed.
    pub machine: String,
    /// Where agents' token files are (the waker's `agents_dir`).
    pub agents_dir: PathBuf,
    /// Where wakes write each agent's MCP config, `<handle>.json`.
    pub mcp_dir: PathBuf,
    /// Where extensions are installed: an agent's profile among them.
    pub extensions_dir: PathBuf,
    /// The extensions' state folder, whose `enabled.json` says which are turned off.
    pub extension_state: PathBuf,
}

pub struct Spawns {
    opts: Options,
    stream: Arc<Stream>,
    /// What closes a despawned agent's session.
    waker: Option<Arc<Waker>>,
}

fn failed(message: impl Into<String>) -> Outcome {
    Outcome { status: "failed", message: message.into(), result: None }
}

fn done(message: impl Into<String>) -> Outcome {
    Outcome { status: "done", message: message.into(), result: None }
}

impl Spawns {
    pub fn new(opts: Options, stream: Arc<Stream>, waker: Option<Arc<Waker>>) -> Arc<Spawns> {
        Arc::new(Spawns { opts, stream, waker })
    }

    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let read = |e: String| failed(format!("{}'s params: {e}", cmd.kind));
        match cmd.kind.as_str() {
            "spawn" => {
                let p: SpawnParams = match jobparams::params(&cmd.params) {
                    Ok(p) => p,
                    Err(e) => return read(e),
                };
                let profile = p.profile.as_option().map(|r| r.id.as_str()).filter(|id| !id.is_empty());
                let from = profile.map(|id| (id, p.profile_version.as_deref()));
                self.spawn(cmd.id, &p.agent.name, p.harness.as_deref(), &p.dir, from).await
            }
            "despawn" => match jobparams::params::<DespawnParams>(&cmd.params) {
                Ok(p) => self.despawn(&p.agent.name).await,
                Err(e) => read(e),
            },
            "rename_agent" => match jobparams::params::<RenameAgentParams>(&cmd.params) {
                Ok(p) => off_runtime(|| self.rename(&p.agent.name, &p.new)),
                Err(e) => read(e),
            },
            other => failed(format!("this node doesn't do {other} jobs")),
        }
    }

    /// `profile`: the profile it's spawned from and the version core picked, if it's from one.
    async fn spawn(
        &self,
        id: i64,
        handle: &str,
        kind: Option<&str>,
        dir: &str,
        profile: Option<(&str, Option<&str>)>,
    ) -> Outcome {
        if !sessions::valid_handle(handle) {
            return failed(format!("{handle:?} isn't a handle this node runs"));
        }
        let kind = kind.unwrap_or(crate::harnessspec::DEFAULT);
        if let Err(why) = crate::harnessspec::runnable(kind) {
            return failed(why);
        }
        // its profile, as its wakes will read it: none here, and nothing is made
        let from = match profile {
            None => String::new(),
            Some((name, asked)) => {
                let got =
                    off_runtime(|| crate::profiles::load(&self.opts.extensions_dir, &self.opts.extension_state, name));
                match got {
                    Ok(p) => {
                        let named = asked.filter(|v| *v != p.version).map(|v| format!(" (core named {v})"));
                        format!(", from profile {name} {}{}", p.version, named.unwrap_or_default())
                    }
                    Err(why) => {
                        let missing = SpawnResult { profile_missing: Some(name.to_string()), ..Default::default() };
                        return Outcome {
                            status: "failed",
                            message: format!("@{handle}'s profile isn't on this machine: {why}"),
                            result: Some(jobparams::value(&missing)),
                        };
                    }
                }
            }
        };
        let folder = match off_runtime(|| self.make_folder(kind, dir)) {
            Ok(f) => f,
            Err(e) => return failed(e),
        };
        if let Err(why) = off_runtime(|| self.signed_in(kind)) {
            return failed(why);
        }
        let (status, body) = match self.core(&format!("/v1/node/agent/spawns/{id}/token")).await {
            Ok(r) => r,
            Err(e) => return failed(e),
        };
        let token = body["token"].as_str().filter(|t| status < 300 && !t.trim().is_empty());
        let Some(token) = token else {
            return failed(format!("the board didn't give @{handle} a token: {status} {}", detail(&body)));
        };
        if let Err(e) = off_runtime(|| write_token(&self.opts.agents_dir, handle, token)) {
            return failed(e);
        }
        let (status, body) = match self.core(&format!("/v1/node/agent/spawns/{id}/ready")).await {
            Ok(r) => r,
            Err(e) => return failed(e),
        };
        if status >= 300 {
            return failed(format!("the board didn't take @{handle} as ready: {status} {}", detail(&body)));
        }
        info!("spawn: @{handle}, {} in {}{from}", label(kind), folder.display());
        // core's `ready` has closed the job, saying so
        Outcome { status: FINISHED_IN_CORE, message: format!("@{handle} is ready"), result: None }
    }

    /// Err, saying how to sign it in, when its harness says it isn't signed in on this machine (AGC-72: Codex's
    /// runs died with "exited 1" instead). Claude is left to its runs: Rota can sign them in with accounts of its own.
    fn signed_in(&self, kind: &str) -> Result<(), String> {
        let spec = crate::harnessspec::runnable(kind)?;
        let s = spec.sign_in();
        if matches!(s.check, crate::harnessspec::Check::ClaudeAuth) {
            return Ok(());
        }
        let (name, m) = (spec.harness().name, &self.opts.machine);
        let Some(bin) = self.opts.harnesses.find(name) else { return Ok(()) };
        match s.signed_in(&bin, &self.opts.harnesses.home) {
            Some(false) => Err(format!(
                "{} isn't signed in on {m}: /{name} add {m} in the app, or pointman {name} add on {m}",
                spec.harness().label
            )),
            _ => Ok(()),
        }
    }

    /// The agent's folder, made, once the node can run its kind here: its harness installed, by the node first when
    /// the machine hasn't got it (harnesses.rs, `ensure`).
    fn make_folder(&self, kind: &str, dir: &str) -> Result<PathBuf, String> {
        harnesses::ensure(&self.opts.harnesses, kind, &self.opts.machine)?;
        if dir.trim().is_empty() {
            return Err("the spawn doesn't say which folder".into());
        }
        crate::wakes::agent_folder(dir)
    }

    fn rename(&self, old: &str, new: &str) -> Outcome {
        if !board_handle(old) || !board_handle(new) {
            return failed(format!("@{old} -> @{new}: not handles"));
        }
        let (from, to) = (self.token_file(old), self.token_file(new));
        // a link then an unlink: never over a token file the new name already has
        let moved = from.exists()
            && match std::fs::hard_link(&from, &to) {
                Ok(()) => true,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => false,
                Err(e) => return failed(format!("moving {} to {}: {e}", from.display(), to.display())),
            };
        if moved {
            if let Err(e) = std::fs::remove_file(&from) {
                return failed(format!("removing {}: {e}", from.display()));
            }
        }
        if moved {
            // a harness's own home for the agent (Codex's) goes with it, without the files that hold its old token
            let state = self.opts.mcp_dir.parent().unwrap_or(&self.opts.mcp_dir);
            for spec in crate::harnessspec::all() {
                let (Some(from), Some(to)) = (spec.agent_home(state, old), spec.agent_home(state, new)) else {
                    continue;
                };
                if from.is_dir() && !to.exists() {
                    match std::fs::rename(&from, &to) {
                        Ok(()) => {
                            for f in spec.home_secrets() {
                                let _ = std::fs::remove_file(to.join(f));
                            }
                        }
                        Err(e) => tracing::warn!(
                            "rename: couldn't keep @{old}'s {} history as @{new}: {e}",
                            spec.harness().label
                        ),
                    }
                }
            }
        }
        self.drop_mcp_configs(old);
        info!("rename: @{old} -> @{new}");
        if moved {
            done(format!("@{old} is @{new} on this node"))
        } else if from.exists() {
            done(format!("@{new} already has a token file on this node, so @{old}'s stays"))
        } else {
            done(format!("no @{old} on this node"))
        }
    }

    async fn despawn(&self, handle: &str) -> Outcome {
        if !board_handle(handle) {
            return failed(format!("{handle:?} isn't a handle"));
        }
        // its session first, as agent.stop closes it (a name the node can't take never had one here)
        let closed = match &self.waker {
            Some(w) if sessions::valid_handle(handle) => w.close(handle).await,
            _ => Ok(None),
        };
        let had = match off_runtime(|| self.drop_token(handle)) {
            Ok(had) => had,
            Err(e) => return failed(e),
        };
        info!("despawn: @{handle}");
        let said = format!(
            "@{handle} despawned{}{}",
            closed.clone().ok().flatten().map(|what| format!("; its {what} stopped")).unwrap_or_default(),
            if had { "; its folder stays" } else { "" }
        );
        match closed {
            Ok(_) => done(said),
            Err(e) => failed(format!("{said}, but its session didn't close: {e}")),
        }
    }

    /// The agent's token file and MCP configs: whether it had a token file here.
    fn drop_token(&self, handle: &str) -> Result<bool, String> {
        let file = self.token_file(handle);
        let had = match std::fs::remove_file(&file) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(format!("removing {}: {e}", file.display())),
        };
        self.drop_mcp_configs(handle);
        Ok(had)
    }

    fn token_file(&self, handle: &str) -> PathBuf {
        self.opts.agents_dir.join(format!("{handle}.token"))
    }

    /// The agent's MCP config (`<handle>.json`), which holds its token. Another agent's whose name starts
    /// the same (`<handle>-x.json`) stays.
    fn drop_mcp_configs(&self, handle: &str) {
        let _ = std::fs::remove_file(self.opts.mcp_dir.join(format!("{handle}.json")));
        // a harness's own home for the agent (Codex's sessions) stays for a respawn; what holds the board token goes
        let state = self.opts.mcp_dir.parent().unwrap_or(&self.opts.mcp_dir);
        for spec in crate::harnessspec::all() {
            if let Some(home) = spec.agent_home(state, handle) {
                for f in spec.home_secrets() {
                    let _ = std::fs::remove_file(home.join(f));
                }
            }
        }
    }

    /// A POST to core with no body: its status and answer.
    async fn core(&self, path: &str) -> Result<(u16, Value), String> {
        let reply = self
            .stream
            .call("POST", path, &Map::new(), &Default::default(), None)
            .await
            .map_err(|e| format!("the board didn't answer POST {path}: {e}"))?;
        let body = reply.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        Ok((reply.status, body))
    }
}

/// Core's reason, from an error's answer.
fn detail(body: &Value) -> String {
    match &body["detail"] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// `<agents_dir>/<handle>.token`, owner-only, written whole: to a file beside it, then renamed over it.
#[cfg(unix)]
pub(crate) fn write_token(agents_dir: &Path, handle: &str, token: &str) -> Result<(), String> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(agents_dir)
        .map_err(|e| format!("making {}: {e}", agents_dir.display()))?;
    let file = agents_dir.join(format!("{handle}.token"));
    let tmp = agents_dir.join(format!(".{handle}.token.{}.tmp", std::process::id()));
    let wrote = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(token.as_bytes())?;
            f.sync_all()
        })
        .and_then(|_| std::fs::rename(&tmp, &file));
    if let Err(e) = wrote {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("writing {}: {e}", file.display()));
    }
    Ok(())
}

/// Windows: an agent's token is owner-only, which isn't there yet (MB-361).
#[cfg(windows)]
pub(crate) fn write_token(agents_dir: &Path, handle: &str, _token: &str) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", agents_dir.join(format!("{handle}.token")).display()))
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-spawns-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// James, thread 649 [12181]: no list of folders. Any absolute folder, made if it isn't there, and through a
    /// symlink as it resolves; never a relative one.
    #[cfg(unix)]
    #[test]
    fn a_spawn_goes_in_any_absolute_folder_made_if_need_be() {
        let d = scratch("new");
        std::fs::create_dir_all(d.join("outside")).unwrap();
        std::os::unix::fs::symlink(d.join("outside"), d.join("link")).unwrap();
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let made = crate::wakes::agent_folder(&s(&d.join("elsewhere/scout/work"))).unwrap();
        assert_eq!(made, d.join("elsewhere/scout/work"));
        assert!(made.is_dir());
        assert_eq!(crate::wakes::agent_folder(&s(&d.join("link/x"))).unwrap(), d.join("outside/x"));
        assert!(crate::wakes::agent_folder("agents/x").unwrap_err().contains("isn't an absolute path"));
        std::fs::write(d.join("file"), "").unwrap();
        assert!(crate::wakes::agent_folder(&s(&d.join("file"))).is_err());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn handles_as_core_makes_them() {
        for ok in ["scout", "0x", "a-b_c", &"a".repeat(32)] {
            assert!(board_handle(ok), "{ok}");
        }
        for bad in ["", "../x", "a/b", ".", "..", "-a", "A", "a.b", &"a".repeat(33)] {
            assert!(!board_handle(bad), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_token_file_is_owner_only_and_written_whole() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch("token");
        let agents = d.join("agents");
        write_token(&agents, "scout", "tok-1").unwrap();
        write_token(&agents, "scout", "tok-2").unwrap();
        assert_eq!(std::fs::read_to_string(agents.join("scout.token")).unwrap(), "tok-2");
        assert_eq!(std::fs::metadata(agents.join("scout.token")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(&agents).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::read_dir(&agents).unwrap().count(), 1); // no temporary file left
        std::fs::remove_dir_all(&d).ok();
    }

    /// The fixtures' jobs, read through their messages: a spawn from a profile this machine hasn't got fails before
    /// anything's made, naming it; a despawn and a rename of an agent that has nothing here change nothing.
    #[tokio::test]
    async fn the_fixtures_jobs() {
        let d = scratch("fixtures");
        let s = Spawns::new(
            Options {
                harnesses: harnesses::Search::here(None),
                machine: "studio".into(),
                agents_dir: d.join("agents"),
                mcp_dir: d.join("mcp"),
                extensions_dir: d.join("extensions"),
                extension_state: d.join("state"),
            },
            Stream::with_wait(std::time::Duration::from_millis(10), Default::default()),
            None,
        );
        let job = |kind: &str| Command {
            id: 9,
            kind: kind.into(),
            params: crate::jobs::fixture_params(kind),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let out = s.perform(&job("spawn")).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.starts_with("@typesjobs's profile isn't on this machine"), "{}", out.message);
        assert_eq!(out.result, Some(serde_json::json!({"profile_missing": "shipwright"})));
        assert!(!d.join("agents").exists(), "nothing made");
        let out = s.perform(&job("despawn")).await;
        assert_eq!((out.status, out.message.as_str()), ("done", "@typesjobs despawned"));
        let out = s.perform(&job("rename_agent")).await;
        assert_eq!((out.status, out.message.as_str()), ("done", "no @typesjob on this node"));
        // a handle that isn't text isn't the kind's
        let bad = Command { params: serde_json::json!({"agent": 7}), ..job("despawn") };
        let message = s.perform(&bad).await.message;
        assert!(message.starts_with("despawn's params: DespawnParams: "), "{message}");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn only_the_agents_own_mcp_configs_go() {
        let d = scratch("mcp");
        let mcp = d.join("mcp");
        std::fs::create_dir_all(&mcp).unwrap();
        for f in ["scout.json", "scout-x.json", "scouts.json", "other.json"] {
            std::fs::write(mcp.join(f), "{}").unwrap();
        }
        let s = Spawns::new(
            Options {
                harnesses: harnesses::Search::here(None),
                machine: "studio".into(),
                agents_dir: d.join("agents"),
                mcp_dir: mcp.clone(),
                extensions_dir: d.join("extensions"),
                extension_state: d.join("state"),
            },
            Stream::with_wait(std::time::Duration::from_millis(10), Default::default()),
            None,
        );
        s.drop_mcp_configs("scout");
        let mut left: Vec<String> =
            std::fs::read_dir(&mcp).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["other.json", "scout-x.json", "scouts.json"]);
        std::fs::remove_dir_all(&d).ok();
    }

    /// AGC-72: a spawn on a machine whose Codex isn't signed in fails before it starts, saying how to sign it in,
    /// rather than its first run dying with "Codex exited 1".
    #[cfg(unix)]
    #[test]
    fn a_harness_not_signed_in_here_fails_the_spawn_saying_how_to_sign_in() {
        use std::os::unix::fs::PermissionsExt;
        let d = scratch("signin");
        let bin = d.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let codex = bin.join("codex");
        let fake = |code: u8| {
            std::fs::write(&codex, format!("#!/bin/sh\nexit {code}\n")).unwrap();
            std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let search = harnesses::Search {
            path: vec![bin.clone()],
            usual: vec![],
            home: d.clone(),
            claude: None,
            dir: d.join("ours"),
            ..harnesses::Search::here(None)
        };
        let s = Spawns::new(
            Options {
                harnesses: search,
                machine: "nixos".into(),
                agents_dir: d.join("agents"),
                mcp_dir: d.join("mcp"),
                extensions_dir: d.join("extensions"),
                extension_state: d.join("state"),
            },
            Stream::with_wait(std::time::Duration::from_millis(10), Default::default()),
            None,
        );
        fake(1);
        assert_eq!(
            s.signed_in("codex").unwrap_err(),
            "Codex CLI isn't signed in on nixos: /codex add nixos in the app, or pointman codex add on nixos"
        );
        fake(0);
        assert_eq!(s.signed_in("codex"), Ok(()));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn labels_say_what_the_python_node_says() {
        assert_eq!(label("claude"), "Claude Code");
        assert_eq!(label("codex"), "Codex CLI");
    }
}
