//! Node health on the Rust node (MB-50; thread 2255, the shape agreed in [2271], [2272]): the parts
//! only this node can see, and the fixes it runs for them. With `run --reports` (MB-350) it reports the
//! machine's every part itself (report.rs), as the Python node did; until then, these:
//!
//! - **Parts:** `node/pointman-node` (this program and its version, under the machine's `node`) and
//!   `herdr` (the session host resident agents live in: its version, and whether the node's herdr
//!   session is running). Each is `{id, kind, parent, name, version, latest, state, needs, why, for}`.
//! - **Reported through the Python node:** both nodes run on one machine with its one token, and core
//!   keeps one report per machine, so the Python node asks this one (`node.health` on the socket) and
//!   adds these parts to its own report. Fixes for them come back the same way (`node.fix`).
//! - **Fixes:** `restart` of `node/pointman-node` stops it so launchd or systemd starts it again (only when
//!   one of them runs it). herdr keeps the resident sessions, so the node never restarts or updates it
//!   itself: the fix says so.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::sessions::Sessions;

pub const NODE_PART: &str = "node/pointman-node";
pub const HERDR_PART: &str = "herdr";

pub mod accounts;
pub mod clients;
pub mod common;
pub mod fseventsd;
pub mod mcp;
pub mod report;

pub use common::version_in;

fn part(id: &str, kind: &str, name: &str, version: Option<String>, state: &str, why: Option<String>) -> Value {
    json!({"id": id, "kind": kind, "parent": if id == NODE_PART { Some("node") } else { None },
           "name": name, "version": version, "latest": null, "state": state, "needs": [], "why": why, "for": null})
}

pub(crate) async fn herdr_version(bin: &Path) -> Result<Option<String>, String> {
    let run = tokio::process::Command::new(bin).arg("--version").kill_on_drop(true).output();
    match tokio::time::timeout(Duration::from_secs(10), run).await {
        Ok(Ok(out)) => Ok(version_in(&String::from_utf8_lossy(&out.stdout))),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Ok(None),
    }
}

/// `node.health`: this node's parts.
pub async fn parts(sessions: &Sessions) -> Value {
    let mut out =
        vec![part(NODE_PART, "node", "pointman-node", Some(env!("CARGO_PKG_VERSION").to_string()), "ok", None)];
    let herdr = match herdr_version(sessions.herdr_bin()).await {
        Err(e) => part(
            HERDR_PART,
            "client",
            "herdr",
            None,
            "failing",
            Some(format!("can't run {} ({e}): resident agents can't start", sessions.herdr_bin().display())),
        ),
        Ok(Some(v)) if !pointman_herdr::new_enough(&v) => {
            let (a, b, c) = pointman_herdr::MIN_VERSION;
            let why =
                format!("{} is {v}: resident agents need herdr {a}.{b}.{c} or newer", sessions.herdr_bin().display());
            part(HERDR_PART, "client", "herdr", Some(v), "failing", Some(why))
        }
        Ok(version) if !sessions.running().await => part(
            HERDR_PART,
            "client",
            "herdr",
            version,
            "ok",
            Some("its session for resident agents starts with the first one".into()),
        ),
        Ok(version) => match sessions.views().await {
            Ok(views) => part(
                HERDR_PART,
                "client",
                "herdr",
                version,
                "ok",
                Some(format!("{} resident session(s) open", views.len())),
            ),
            Err(e) => part(HERDR_PART, "client", "herdr", version, "failing", Some(e)),
        },
    };
    out.push(herdr);
    json!({"ok": true, "parts": out})
}

#[derive(Deserialize)]
struct FixLine {
    #[serde(default)]
    part: String,
    #[serde(default)]
    action: String,
}

/// A fix line's part and action, as `node.fix` sends them.
pub fn fix_part(line: &str) -> Option<(String, String)> {
    serde_json::from_str::<FixLine>(line).ok().map(|f| (f.part, f.action))
}

/// Whether launchd or systemd runs this node, so it comes back after it stops.
pub fn supervised() -> bool {
    if cfg!(test) {
        return false; // a test never stops its own process (they run from sessions launchd started)
    }
    std::env::var_os("INVOCATION_ID").is_some()
        || std::env::var("XPC_SERVICE_NAME").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// Stops this node in a moment, after the answer is out: the same way out as SIGTERM, then launchd or
/// systemd starts it again.
pub fn restart_soon() {
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        // SAFETY: signalling this process itself
        unsafe {
            libc::kill(libc::getpid(), libc::SIGTERM);
        }
    });
}

/// `node.fix {part, action}`: done (with what to say), or why not.
pub fn fix(line: &str, machine: &str) -> Result<Value, String> {
    let f: FixLine = serde_json::from_str(line).map_err(|e| format!("not a fix: {e}"))?;
    match (f.part.as_str(), f.action.as_str()) {
        (NODE_PART, "restart") => {
            if !supervised() {
                return Err(format!("{machine}'s pointman-node isn't run by launchd or systemd, so it wouldn't come back"));
            }
            restart_soon();
            Ok(json!({"ok": true, "message": format!("{machine}'s pointman-node is restarting")}))
        }
        (NODE_PART, "update") => Err(format!(
            "update pointman-node on {machine} from its release (node/packaging/install-macos.sh): core doesn't serve it yet"
        )),
        (HERDR_PART, "restart" | "update") => Err(format!(
            "herdr keeps the resident sessions on {machine}: {} it by hand when none of them is working",
            f.action
        )),
        (NODE_PART | HERDR_PART, other) => Err(format!("nothing to {other} for {}", f.part)),
        (other, _) => Err(format!("pointman-node has no part {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_from_version_lines() {
        assert_eq!(version_in("herdr 0.6.2\n").as_deref(), Some("0.6.2"));
        assert_eq!(version_in("herdr version v1.10.0-beta (abc)").as_deref(), Some("1.10.0"));
        assert_eq!(version_in("herdr dev"), None);
    }

    #[test]
    fn fixes_say_what_the_node_does_and_doesnt() {
        assert!(fix(r#"{"op":"node.fix","part":"herdr","action":"restart"}"#, "studio")
            .unwrap_err()
            .contains("herdr keeps the resident sessions on studio"));
        assert!(fix(r#"{"op":"node.fix","part":"node/pointman-node","action":"update"}"#, "studio")
            .unwrap_err()
            .contains("core doesn't serve it yet"));
        assert!(fix(r#"{"op":"node.fix","part":"node/pointman-node","action":"auth"}"#, "studio")
            .unwrap_err()
            .contains("nothing to auth"));
        assert!(fix(r#"{"op":"node.fix","part":"client/claude","action":"update"}"#, "studio")
            .unwrap_err()
            .contains("no part"));
    }
}
