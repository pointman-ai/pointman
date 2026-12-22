//! Node health on the Rust node (MB-50; thread 2255, the shape agreed in [2271], [2272]): the parts
//! only this node can see, and the fixes it runs for them. With `run --reports` (MB-350) it reports the
//! machine's every part itself (report.rs), as the Python node did; until then, these:
//!
//! - **Parts:** `node/pointman-node` (this program and its version, under the machine's `node`) and
//!   `node/sessions` (the resident sessions it runs, each in a terminal of its own: how many). Each is
//!   `{id, kind, parent, name, version, latest, state, needs, why, for}`.
//! - **Reported through the Python node:** both nodes run on one machine with its one token, and core
//!   keeps one report per machine, so the Python node asks this one (`node.health` on the socket) and
//!   adds these parts to its own report. Fixes for them come back the same way (`node.fix`).
//! - **Fixes:** `restart` of `node/pointman-node` stops it so launchd or systemd starts it again (only when
//!   one of them runs it); its sessions' keepers keep them going meanwhile.

use std::time::Duration;

use crate::sessions::Sessions;
use crate::socketwire;
use crate::types::pointman::node::v1::{SocketHealthPart, SocketNodeFixAnswer, SocketNodeFixRequest, SocketNodeHealthAnswer};

pub const NODE_PART: &str = "node/pointman-node";
pub const SESSIONS_PART: &str = "node/sessions";

pub mod accounts;
pub mod appswap;
pub mod harnesses;
pub mod common;
pub mod disk; // MB-746
pub mod fseventsd;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))] // only a Linux node reports it
pub mod linger; // MB-1189
pub mod mcp;
pub mod report;

fn part(id: &str, kind: &str, name: &str, version: Option<String>, state: &str, why: Option<String>) -> SocketHealthPart {
    SocketHealthPart {
        id: id.into(),
        kind: kind.into(),
        parent: (id == NODE_PART || id == SESSIONS_PART).then(|| "node".to_string()),
        name: name.into(),
        version,
        state: state.into(),
        why,
        ..Default::default()
    }
}

/// The nothing a part says in `null`: the node's own say it for all but `parent`, which it fills when it has one.
pub const PART_NULLS: [&str; 5] = ["parent", "version", "latest", "why", "used_for"];

/// `node.health`: this node's parts.
pub async fn parts(sessions: &Sessions) -> SocketNodeHealthAnswer {
    let mut out =
        vec![part(NODE_PART, "node", "pointman-node", Some(env!("CARGO_PKG_VERSION").to_string()), "ok", None)];
    let (all, going) = sessions.counts();
    let why = match (all, going) {
        (0, _) => "none yet: each starts with its agent's first wake".to_string(),
        (n, g) if n == g => format!("{n} open"),
        (n, g) => format!("{g} open, {} ended", n - g),
    };
    out.push(part(SESSIONS_PART, "node", "resident sessions", None, "ok", Some(why)));
    SocketNodeHealthAnswer { ok: true, parts: out, ..Default::default() }
}

/// A part another module reports as JSON (an extension's: it goes to core's own report too), as the socket's part.
pub fn part_of(v: &serde_json::Value) -> Option<SocketHealthPart> {
    socketwire::read(&v.to_string()).ok()
}

/// A fix line's part and action, as `node.fix` sends them.
pub fn fix_part(line: &str) -> Option<(String, String)> {
    socketwire::read::<SocketNodeFixRequest>(line).ok().map(|f| (f.part, f.action))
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
#[cfg(unix)]
pub fn restart_soon() {
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        // SAFETY: signalling this process itself
        unsafe {
            libc::kill(libc::getpid(), libc::SIGTERM);
        }
    });
}

/// Windows: nothing starts the node again yet (MB-362's logon task), so it isn't stopped.
#[cfg(windows)]
pub fn restart_soon() {
    tracing::warn!("restarting: {}", crate::compat::not_yet("starting the node again"));
}

/// `node.fix {part, action}`: done (with what to say), or why not.
pub fn fix(line: &str, machine: &str) -> Result<SocketNodeFixAnswer, String> {
    let f = socketwire::read::<SocketNodeFixRequest>(line).map_err(|e| format!("not a fix: {e}"))?;
    match (f.part.as_str(), f.action.as_str()) {
        (NODE_PART, "restart") => {
            if !supervised() {
                return Err(format!("{machine}'s pointman-node isn't run by launchd or systemd, so it wouldn't come back"));
            }
            restart_soon();
            Ok(SocketNodeFixAnswer {
                ok: true,
                message: format!("{machine}'s pointman-node is restarting"),
                ..Default::default()
            })
        }
        (NODE_PART, "update") => Err(format!(
            "update pointman-node on {machine} from its release (node/packaging/install-macos.sh): core doesn't serve it yet"
        )),
        (NODE_PART | SESSIONS_PART, other) => Err(format!("nothing to {other} for {}", f.part)),
        (other, _) => Err(format!("pointman-node has no part {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixes_say_what_the_node_does_and_doesnt() {
        assert!(fix(r#"{"op":"node.fix","part":"node/sessions","action":"restart"}"#, "studio")
            .unwrap_err()
            .contains("nothing to restart for node/sessions"));
        assert!(fix(r#"{"op":"node.fix","part":"tmux","action":"restart"}"#, "studio")
            .unwrap_err()
            .contains("no part"));
        assert!(fix(r#"{"op":"node.fix","part":"node/pointman-node","action":"update"}"#, "studio")
            .unwrap_err()
            .contains("core doesn't serve it yet"));
        assert!(fix(r#"{"op":"node.fix","part":"node/pointman-node","action":"auth"}"#, "studio")
            .unwrap_err()
            .contains("nothing to auth"));
        assert!(fix(r#"{"op":"node.fix","part":"harness/claude","action":"update"}"#, "studio")
            .unwrap_err()
            .contains("no part"));
    }
}
