//! Agents spawned, renamed and despawned on the board (MB-349; the Python node's `handle_spawn`,
//! `handle_rename` and `handle_despawn`): the jobs `spawn`, `rename_agent` and `despawn`.
//!
//! - **spawn** (a /spawn post): the agent's folder, made inside a root this node allows (node-allow.toml,
//!   never core's word), and its own board token in `<agents_dir>/<handle>.token`, where wakes find it.
//!   Then core's `ready` says hello to it in the thread, and closes the job itself: the node doesn't
//!   report it again. Core keeps the agent's type, model and folder for its wakes, so there's no
//!   wake.toml here.
//! - **rename_agent** (its set_name): the token file follows it to the new name; its MCP configs go,
//!   made again under the new name at its next wake.
//! - **despawn** (a /despawn post): the agent's resident session closes (or its `claude -p` run stops),
//!   as `agent.stop` does, so it doesn't stay open in herdr or in Machines; then the token file goes
//!   (core has revoked it), and its MCP configs, which hold it. Its folder stays.
//!
//! What touches files runs through `runs::off_runtime`, as wakes do: a folder macOS makes wait (sandboxd
//! hung on 8 Oct) holds up only this job, never the runtime's other tasks.

use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value};
use tracing::info;

use crate::jobs::{Outcome, FINISHED_IN_CORE};
use crate::proto::Command;
use crate::runs::off_runtime;
use crate::sessions;
use crate::stream::Stream;
use crate::wakes::{find_claude, Allow, Waker, CLIENTS};

/// The job kinds this module answers.
pub const KINDS: [&str; 3] = ["spawn", "despawn", "rename_agent"];

pub fn is_spawn_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// What the agent types are called (wake.py's AGENT_TYPES).
fn label(kind: &str) -> &str {
    match kind {
        "claude" => "Claude Code",
        "codex" => "Codex CLI",
        "gemini" => "Gemini CLI",
        other => other,
    }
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
    /// node-allow.toml: the roots a spawned agent's folder must be inside, and the clients.
    pub allow_file: PathBuf,
    /// `claude`, if not the one on PATH.
    pub claude: Option<PathBuf>,
    /// Where agents' token files are (the waker's `agents_dir`).
    pub agents_dir: PathBuf,
    /// Where wakes write each agent's MCP config, `<handle>.json`.
    pub mcp_dir: PathBuf,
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
        let p = &cmd.params;
        let field = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        match cmd.kind.as_str() {
            "spawn" => self.spawn(cmd.id, &field("handle"), p.get("type").and_then(Value::as_str), &field("dir")).await,
            "despawn" => self.despawn(&field("handle")).await,
            "rename_agent" => off_runtime(|| self.rename(&field("old"), &field("new"))),
            other => failed(format!("this node doesn't do {other} jobs")),
        }
    }

    async fn spawn(&self, id: i64, handle: &str, kind: Option<&str>, dir: &str) -> Outcome {
        if !sessions::valid_handle(handle) {
            return failed(format!("{handle:?} isn't a handle this node runs"));
        }
        let kind = kind.unwrap_or("claude");
        if !CLIENTS.contains(&kind) {
            return failed(format!("{} agents don't run on this node: it runs {}", label(kind), CLIENTS.join(", ")));
        }
        let folder = match off_runtime(|| self.make_folder(kind, dir)) {
            Ok(f) => f,
            Err(e) => {
                // only outside the folders allowed here: core asks a person, else starts it in ~/agents
                let outside = off_runtime(|| {
                    Allow::load(&self.opts.allow_file).map(|a| a.outside_roots(dir)).unwrap_or(false)
                });
                let result = outside.then(|| serde_json::json!({"folder_not_allowed": dir}));
                return Outcome { status: "failed", message: e, result };
            }
        };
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
        info!("spawn: @{handle}, {} in {}", label(kind), folder.display());
        // core's `ready` has closed the job, saying so
        Outcome { status: FINISHED_IN_CORE, message: format!("@{handle} is ready"), result: None }
    }

    /// The agent's folder, made where this node allows one, once the node can run its kind here.
    fn make_folder(&self, kind: &str, dir: &str) -> Result<PathBuf, String> {
        let allow = Allow::load(&self.opts.allow_file)?;
        allow.check_client(kind)?;
        let cli = if kind == "codex" { crate::codex::find() } else { self.opts.claude.clone().or_else(find_claude) };
        if !cli.is_some_and(|c| c.is_file()) {
            return Err(format!("{} isn't installed on this machine", label(kind)));
        }
        if dir.trim().is_empty() {
            return Err("the spawn doesn't say which folder".into());
        }
        let folder = allow.check_new_folder(dir)?;
        std::fs::create_dir_all(&folder).map_err(|e| format!("making {}: {e}", folder.display()))?;
        // made: now the check every wake makes
        allow.check_folder(dir)?;
        Ok(folder)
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
            let root = self.opts.mcp_dir.parent().unwrap_or(&self.opts.mcp_dir).join("codex");
            let from = root.join(old);
            let to = root.join(new);
            if from.is_dir() && !to.exists() {
                match std::fs::rename(&from, &to) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(to.join("config.toml"));
                    }
                    Err(e) => tracing::warn!("rename: couldn't keep @{old}'s Codex history as @{new}: {e}"),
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
        // its session first, as agent.stop closes it (a name herdr can't have never had one here)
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
        // Codex sessions stay for a respawn; its config, which holds the board token, goes.
        let home = self.opts.mcp_dir.parent().unwrap_or(&self.opts.mcp_dir).join("codex").join(handle);
        let _ = std::fs::remove_file(home.join("config.toml"));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-spawns-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn allow(d: &Path, roots: &[&Path]) -> Allow {
        let file = d.join("node-allow.toml");
        let folders: Vec<String> = roots.iter().map(|r| format!("{:?}", r.to_string_lossy())).collect();
        std::fs::write(&file, format!("folders = [{}]\nclients = [\"claude\"]\n", folders.join(", "))).unwrap();
        Allow::load(&file).unwrap()
    }

    #[test]
    fn a_new_folder_is_checked_at_its_nearest_ancestor() {
        let d = scratch("new");
        let root = d.join("agents");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(d.join("outside")).unwrap();
        std::os::unix::fs::symlink(d.join("outside"), root.join("link")).unwrap();
        let a = allow(&d, &[&root]);
        let s = |p: &Path| p.to_string_lossy().into_owned();
        // inside, two levels that don't exist yet
        assert_eq!(a.check_new_folder(&s(&root.join("scout/work"))).unwrap(), root.join("scout/work"));
        // the root itself
        assert_eq!(a.check_new_folder(&s(&root)).unwrap(), root);
        // outside: named with what to run
        let e = a.check_new_folder(&s(&d.join("elsewhere/x"))).unwrap_err();
        assert!(e.contains("isn't inside a folder this node allows") && e.contains("pointman allow --folder"), "{e}");
        // through a symlink out of the root
        let e = a.check_new_folder(&s(&root.join("link/x"))).unwrap_err();
        assert!(e.contains("resolves to") && e.contains("outside"), "{e}");
        // climbing out below what exists
        let e = a.check_new_folder(&s(&root.join("new/../../outside/x"))).unwrap_err();
        assert!(e.contains("climbs out"), "{e}");
        // relative
        assert!(a.check_new_folder("agents/x").unwrap_err().contains("isn't an absolute path"));
        // what core asks a person about: only outside the roots, never a bad path
        assert!(a.outside_roots(&s(&d.join("elsewhere/x"))) && a.outside_roots(&s(&root.join("link/x"))));
        assert!(!a.outside_roots(&s(&root.join("scout/work"))) && !a.outside_roots("agents/x"));
        assert!(!a.outside_roots(&s(&root.join("new/../../outside/x"))));
        // no roots at all
        let none = Allow::load(&d.join("missing.toml")).unwrap();
        assert!(none.check_new_folder(&s(&root.join("x"))).unwrap_err().starts_with("this node allows no folders"));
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
                allow_file: d.join("node-allow.toml"),
                claude: None,
                agents_dir: d.join("agents"),
                mcp_dir: mcp.clone(),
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

    #[test]
    fn labels_say_what_the_python_node_says() {
        assert_eq!(label("claude"), "Claude Code");
        assert_eq!(label("codex"), "Codex CLI");
    }
}
