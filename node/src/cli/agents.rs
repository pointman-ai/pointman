//! `pointman agents restart` and `pointman gc`: this node's agents' sessions restarted when they're next idle, and
//! what agents left behind collected, each asked of the node on its socket. Registering an agent and moving one
//! into a node are `pointman agents register|move`, the commands from the .proto files (typed.rs).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use crate::socketwire::{self, Wired};
use crate::types::pointman::node::v1::{
    SocketAgentRestartAnswer, SocketAgentRestartCancelAnswer, SocketAgentRestartCancelRequest,
    SocketAgentRestartRequest, SocketAgentRestartStatusAnswer, SocketGcItem, SocketNodeGcAnswer, SocketNodeGcRequest,
};

// ---------------------------------------------------------------- the node

/// The node, as these commands need it: a line on its socket, its answer back (a test's own stands in).
pub trait Node {
    fn ask(&self, line: &Value) -> Result<Value>;
}

/// This machine's node, on its socket.
pub struct Socket(pub PathBuf);

impl Node for Socket {
    fn ask(&self, line: &Value) -> Result<Value> {
        self.ask_within(line, Duration::from_secs(120))
    }
}

/// An op asked of the node as its message, its answer as the message the op has.
fn ask_op<A: Wired>(node: &dyn Node, op: &str, request: &impl Wired) -> Result<A> {
    let got = node.ask(&socketwire::request(Some(op), None, request).to_value())?;
    socketwire::read::<A>(&got.to_string()).map_err(|e| anyhow!("the node's answer: {e}"))
}

impl Socket {
    /// One line asked, its answer waited for at most `wait`.
    pub fn ask_within(&self, line: &Value, wait: Duration) -> Result<Value> {
        use std::io::{BufRead, BufReader};
        let mut s = crate::ipc::blocking::UnixStream::connect(&self.0)
            .with_context(|| format!("this machine's node isn't running (nothing on {})", self.0.display()))?;
        s.set_read_timeout(Some(wait))?;
        let mut l = line.clone();
        l["id"] = json!(1);
        writeln!(s, "{l}")?;
        let mut got = String::new();
        BufReader::new(&s).read_line(&mut got).context("the node's answer")?;
        let v: Value = serde_json::from_str(&got).context("the node's answer")?;
        if let Some(e) = v["error"].as_str() {
            bail!("{e}");
        }
        Ok(v)
    }
}

// ---------------------------------------------------------------- `gc`

/// A size in MB as a person reads it.
fn size(mb: f64) -> String {
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else {
        format!("{mb:.0} MB")
    }
}

/// The kinds gc collects, in the order they're said: (kind, heading, what one is).
const GC_KINDS: [(&str, &str, &str); 5] = [
    ("builds", "Builds", "build folder(s)"),
    ("worktrees", "Worktrees", "worktree(s)"),
    ("simulators", "Simulators", "simulator(s)"),
    ("scratch", "Sessions' scratch", "scratch folder(s)"),
    ("processes", "Processes", "process(es)"),
];

/// `pointman gc [--dry-run]` (James, thread 4555 [10021]): the node's garbage collection now, as it runs every
/// 6 hours (gc.rs): what agents left behind, despawned agents' worktrees, builds and simulators (MB-408), and
/// `uv cache prune`. With `dry_run`, what it would collect, per kind with how many and their size, then each with
/// why, and the worktrees it keeps.
pub fn gc(dry_run: bool, node: &dyn Node, out: &mut dyn Write) -> Result<()> {
    let v: SocketNodeGcAnswer = ask_op(node, "node.gc", &SocketNodeGcRequest { dry_run: Some(dry_run), ..Default::default() })
        .map_err(|e| match e.to_string() {
            s if s.contains("no op \"node.gc") => {
                anyhow!("this machine's node is older than this command (`pointman upgrade`, then try again)")
            }
            _ => e,
        })?;
    let plan = &v.plan;
    // (a node from before MB-408 says no kinds: its stops are processes, the rest builds)
    let kind = |c: &SocketGcItem| -> String {
        if !c.kind.is_empty() {
            c.kind.clone()
        } else if c.stop.is_some() {
            "processes".into()
        } else {
            "builds".into()
        }
    };
    let kept = plan.iter().filter(|c| c.keep.is_some()).count();
    if v.despawned_known == Some(false) {
        writeln!(out, "Core didn't say who's despawned, so nothing goes for being a despawned agent's.")?;
    }
    if dry_run {
        if plan.is_empty() {
            writeln!(out, "Nothing to collect.")?;
        } else {
            let mb: f64 = plan.iter().filter(|c| c.keep.is_none()).filter_map(|c| c.mb).sum();
            writeln!(out, "Would collect {} in all:", size(mb))?;
            for (k, _, what) in GC_KINDS {
                let of: Vec<&SocketGcItem> = plan.iter().filter(|c| kind(c) == k).collect();
                let going: Vec<&&SocketGcItem> = of.iter().filter(|c| c.keep.is_none()).collect();
                let kept = of.len() - going.len();
                if of.is_empty() {
                    continue;
                }
                let mb: f64 = going.iter().filter_map(|c| c.mb).sum();
                let kept = if kept > 0 { format!(", and {kept} kept") } else { String::new() };
                writeln!(out, "  {} {what}, {}{kept}", going.len(), size(mb))?;
            }
            for (k, heading, _) in GC_KINDS {
                let of: Vec<&SocketGcItem> = plan.iter().filter(|c| kind(c) == k).collect();
                if !of.is_empty() {
                    writeln!(out, "{heading}:")?;
                }
                for c in of {
                    let (why, mb) = (c.why.as_str(), size(c.mb.unwrap_or(0.0)));
                    if let Some(name) = &c.stop {
                        writeln!(out, "  stop {name} ({}, {mb}): {why}", c.pid.unwrap_or(0))?;
                    } else if let Some(path) = &c.keep {
                        writeln!(out, "  keep {path}: {why}")?;
                    } else if let Some(name) = &c.delete {
                        writeln!(out, "  delete {name} ({}, {mb}): {why}", c.udid.as_deref().unwrap_or_default())?;
                    } else {
                        writeln!(out, "  remove {} ({mb}): {why}", c.remove.as_deref().unwrap_or("?"))?;
                    }
                }
            }
        }
        if v.uv.is_some() {
            writeln!(out, "Then `uv cache prune`.")?;
        }
        writeln!(out, "Dry run: nothing changed.")?;
        return Ok(());
    }
    let (stopped, removed) = (u64::from(v.stopped), u64::from(v.removed));
    if plan.is_empty() {
        writeln!(out, "Nothing to collect.")?;
    } else if plan.iter().any(|c| !c.kind.is_empty()) {
        let mut parts = vec![];
        for (k, _, what) in GC_KINDS.iter().filter(|(k, ..)| *k != "processes") {
            if let Some(total) = v.kinds.get(*k) {
                parts.push(format!("{} {what} ({})", total.n, size(total.mb)));
            }
        }
        let removed = if parts.is_empty() { "nothing".to_string() } else { parts.join(", ") };
        writeln!(out, "Removed {removed}; stopped {stopped} process(es) ({}).", size(v.stopped_mb))?;
    } else {
        writeln!(
            out,
            "Stopped {stopped} process(es) ({}) and removed {removed} folder(s) ({}).",
            size(v.stopped_mb),
            size(v.removed_mb)
        )?;
    }
    if kept > 0 {
        writeln!(out, "{kept} worktree(s) kept, with work in them or in use: `pointman gc --dry-run` says why.")?;
    }
    let left = ((plan.len() - kept) as u64).saturating_sub(stopped + removed);
    if left > 0 {
        writeln!(out, "{left} left: in use or changed since it looked. The node's log says why.")?;
    }
    if let Some(uv) = &v.uv {
        writeln!(out, "uv cache prune: {uv}")?;
    }
    Ok(())
}

/// [`gc`] on this machine's node, waiting as long as removing takes.
pub fn gc_here(dry_run: bool) -> Result<()> {
    struct Waiting(Socket);
    impl Node for Waiting {
        fn ask(&self, line: &Value) -> Result<Value> {
            self.0.ask_within(line, Duration::from_secs(1800))
        }
    }
    gc(dry_run, &Waiting(Socket(crate::config::default_socket())), &mut std::io::stdout())
}

// ---------------------------------------------------------------- `agents restart`

/// What `agents restart` was given.
pub struct Restart<'a> {
    pub names: &'a [String],
    pub dry_run: bool,
    pub status: bool,
    pub cancel: bool,
    /// Only those another build of the node started.
    pub outdated: bool,
}

/// A node from before restarts takes their ops as session ops it doesn't know.
fn older(e: anyhow::Error) -> anyhow::Error {
    match e.to_string() {
        s if s.contains("no op \"agent.restart") => {
            anyhow!("this machine's node is older than this command (`pointman upgrade`, then try again)")
        }
        _ => e,
    }
}

/// `@handle` padded, so what's said of each lines up.
/// An agent as its line starts: its name; one the node had no id for in time (TYPES-20: never named by half) by its
/// pane, and said so.
fn who(agent: &crate::types::pointman::v1::MemberRef, pane: Option<&str>) -> String {
    match (agent.name.as_str(), pane.filter(|p| !p.is_empty())) {
        ("", Some(p)) => format!("the agent in pane {p} (core didn't name it in time): "),
        ("", None) => "an agent core didn't name in time: ".into(),
        (name, _) => format!("@{name:<14}"),
    }
}

/// Agents by handle, as the socket takes them (TYPES-20: a MemberRef's name).
fn refs(handles: &[String]) -> Vec<crate::types::pointman::v1::MemberRef> {
    handles.iter().map(|h| crate::types::pointman::v1::MemberRef { name: h.clone(), ..Default::default() }).collect()
}

/// How long ago, as a person says it.
fn ago(at: f64, now: f64) -> String {
    match (now - at).max(0.0) as u64 {
        s if s < 10 => "just now".into(),
        s if s < 60 => format!("{s} s ago"),
        s if s < 3600 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

/// `pointman agents restart [name…]` (James, thread 7940 [9454]): every agent session in this machine's node, or
/// those named, restarted when each is next idle, its conversation resumed in its pane with the node's settings
/// as they are now (restarts.rs). `--outdated`: only those an earlier build of the node started. `--dry-run`
/// says which would, `--status` how each went, `--cancel` drops those still waiting.
pub fn restart_agents(a: &Restart, node: &dyn Node, out: &mut dyn Write) -> Result<()> {
    let handles: Vec<String> = a.names.iter().map(|h| h.trim_start_matches('@').to_lowercase()).collect();
    if a.status {
        let s: SocketAgentRestartStatusAnswer =
            ask_op(node, "agent.restart.status", &crate::types::pointman::node::v1::SocketEmptyRequest::default())
                .map_err(older)?;
        let list: Vec<_> =
            s.restarts.iter().filter(|r| handles.is_empty() || handles.contains(&r.agent.name)).collect();
        if list.is_empty() {
            writeln!(out, "This node hasn't restarted any agent's session since it started.")?;
            return Ok(());
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        writeln!(out, "Restarts since the node started:")?;
        for r in list {
            let when = r.at.map(|t| ago(t, now)).unwrap_or_default();
            let said = match if r.state.is_empty() { "?" } else { r.state.as_str() } {
                "waiting" => match &r.waiting_on {
                    Some(on) => format!("waiting: {on}"),
                    None => "waiting".into(),
                },
                "restarting" => "restarting now".into(),
                "restarted" => format!("restarted {when}, in pane {}", r.pane.as_deref().unwrap_or_default()),
                "cancelled" => format!("cancelled {when}"),
                state => format!("{state} {when}: {}", r.why.as_deref().unwrap_or_default()),
            };
            writeln!(out, "  {}{said}", who(&r.agent, r.pane.as_deref()))?;
        }
        return Ok(());
    }
    if a.cancel {
        let s: SocketAgentRestartCancelAnswer = ask_op(
            node,
            "agent.restart.cancel",
            &SocketAgentRestartCancelRequest { agents: refs(&handles), ..Default::default() },
        )
        .map_err(older)?;
        let gone: Vec<String> = s.cancelled.iter().map(|h| format!("@{h}")).collect();
        if gone.is_empty() {
            writeln!(out, "Nothing was waiting to restart.")?;
        } else {
            writeln!(out, "Not restarting {}: nothing else changed.", gone.join(", "))?;
        }
        return Ok(());
    }
    // the names are sent even when there are none: that is every session
    let ask = SocketAgentRestartRequest {
        agents: refs(&handles),
        dry_run: Some(a.dry_run),
        outdated: Some(a.outdated),
        ..Default::default()
    };
    let line = socketwire::request_keeping(Some("agent.restart"), None, &ask, &["agents"]).to_value();
    let s: SocketAgentRestartAnswer = node
        .ask(&line)
        .and_then(|got| socketwire::read(&got.to_string()).map_err(|e| anyhow!("the node's answer: {e}")))
        .map_err(older)?;
    let (going, left): (Vec<_>, Vec<_>) = s.sessions.iter().partition(|x| x.will != "none");
    for x in left.iter().filter(|x| x.state == "missing") {
        writeln!(out, "@{} has no session in this node.", x.agent.name)?;
    }
    if going.is_empty() {
        let said = if !handles.is_empty() {
            "Nothing to restart."
        } else if a.outdated {
            "Every agent session in this node runs its settings as they are now."
        } else {
            "No agent sessions in this node to restart."
        };
        writeln!(out, "{said}")?;
        if !handles.is_empty() && left.iter().any(|x| x.state == "missing") {
            bail!("no session in this node to restart");
        }
        return Ok(());
    }
    if a.dry_run {
        writeln!(out, "Would restart, each when it's next idle, with the node's settings as they are now:")?;
    } else {
        writeln!(
            out,
            "Restarting {} when each is next idle: its conversation resumed in its pane, with the node's settings \
             as they are now.",
            if going.len() == 1 { "1 session".to_string() } else { format!("{} sessions", going.len()) }
        )?;
    }
    for x in &going {
        let state = x.state.clone();
        let said = match (x.will.as_str(), state.as_str()) {
            ("put away", _) => format!(
                "{state}: put away once it's idle (the node didn't start it), then core starts it at its next post"
            ),
            (_, "idle") if a.dry_run => "idle".into(),
            (_, "idle") => "idle: now".into(),
            (_, _) if a.dry_run => state,
            _ => format!("{state}: once it's idle"),
        };
        writeln!(out, "  {}{said}", who(&x.agent, x.pane.as_deref()))?;
    }
    if a.dry_run {
        writeln!(out, "Dry run: nothing changed.")?;
    } else {
        writeln!(out, "`pointman agents restart --status` says how each went.")?;
    }
    Ok(())
}

pub fn restart_here(a: &Restart, socket: Option<&Path>) -> Result<()> {
    let socket = socket.map(crate::config::expand).unwrap_or_else(crate::config::default_socket);
    restart_agents(a, &Socket(socket), &mut std::io::stdout())
}

/// `pointman upgrade`'s last step, once the node is upgraded (James, thread 7940 [9457]): the agent sessions an
/// earlier build of the node started restart when each is next idle, so they take this build's settings.
/// `build`: the build just installed, when the node restarts onto it: until the node that answers is that
/// build (it's back in about 10 s), nothing is asked of it, for at most `wait`. Says what it did, in a line.
pub fn restart_after_upgrade(
    node: &dyn Node,
    build: Option<&str>,
    wait: Duration,
    poll: Duration,
    out: &mut dyn Write,
) -> Result<()> {
    let until = std::time::Instant::now() + wait;
    let look = SocketAgentRestartRequest { outdated: Some(true), dry_run: Some(true), ..Default::default() };
    loop {
        let why = match ask_op::<SocketAgentRestartAnswer>(node, "agent.restart", &look) {
            Ok(v) if build.is_none_or(|b| v.build == b) => break,
            Ok(_) => "the node isn't back on its new build yet".to_string(),
            Err(e) => format!("{:#}", older(e)),
        };
        if std::time::Instant::now() >= until || build.is_none() {
            writeln!(
                out,
                "  Agents' sessions weren't restarted ({why}): `pointman agents restart --outdated` restarts those an \
                 earlier build started, when each is next idle."
            )?;
            return Ok(());
        }
        std::thread::sleep(poll);
    }
    let v: SocketAgentRestartAnswer = ask_op(
        node,
        "agent.restart",
        &SocketAgentRestartRequest { outdated: Some(true), ..Default::default() },
    )
    .map_err(older)?;
    let going: Vec<String> = v.sessions.iter().filter(|x| x.will != "none").map(|x| format!("@{}", x.agent.name)).collect();
    if going.is_empty() {
        writeln!(out, "  Agents' sessions: every one runs this build's settings.")?;
    } else {
        writeln!(
            out,
            "  Agents' sessions an earlier build started restart when each is next idle, with this build's settings: \
             {}. `pointman agents restart --status` says how; `--cancel` stops it, and `pointman upgrade \
             --keep-sessions` doesn't do it.",
            going.join(", ")
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    // ------------------------------------------------------------ gc

    struct Collector(Value);
    impl Node for Collector {
        fn ask(&self, line: &Value) -> Result<Value> {
            assert_eq!(line["op"], "node.gc");
            let mut v = self.0.clone();
            v["dry_run"] = line["dry_run"].clone();
            Ok(v)
        }
    }

    #[test]
    fn gc_says_what_it_would_collect_and_what_it_did() {
        let plan = json!([
            {"kind": "processes", "stop": "postgres", "pid": 50, "mb": 2.0, "why": "left running by a session that has gone"},
            {"kind": "worktrees", "remove": "/Users/j/Documents/mb-helper", "mb": 1024.0,
             "why": "@helper's, despawned: committed and pushed, untouched 2 h"},
            {"kind": "worktrees", "keep": "/Users/j/Documents/mb-dirty", "why": "@dirty's, despawned, but uncommitted work"},
            {"kind": "builds", "remove": "/Users/j/Documents/mb-x/node/target", "mb": 9216.0, "why": "build output untouched 1 day"},
            {"kind": "simulators", "delete": "helper iPhone 17 Pro", "udid": "U1", "mb": 2048.0,
             "why": "@helper's, despawned, shut down"},
            {"kind": "scratch", "remove": "/tmp/claude-501/p/aaaa", "mb": 3.0, "why": "a gone session's, untouched 3 days"},
        ]);
        let n = Collector(json!({"ok": true, "plan": plan, "despawned_known": true, "stopped": 1, "stopped_mb": 2.0,
                                 "removed": 3, "removed_mb": 12288.0, "uv": "Removed 12 files (1.0MiB)",
                                 "kinds": {"builds": {"n": 1, "mb": 9216.0}, "worktrees": {"n": 1, "mb": 1024.0},
                                           "simulators": {"n": 1, "mb": 2048.0}, "processes": {"n": 1, "mb": 2.0}}}));
        let run = |dry: bool, n: &Collector| {
            let mut out = Vec::new();
            gc(dry, n, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        let mut dry = n.0.clone();
        dry["uv"] = json!("uv cache prune");
        assert_eq!(
            run(true, &Collector(dry)),
            "Would collect 12.0 GB in all:\n  1 build folder(s), 9.0 GB\n  1 worktree(s), 1.0 GB, and 1 kept\n  \
             1 simulator(s), 2.0 GB\n  1 scratch folder(s), 3 MB\n  1 process(es), 2 MB\nBuilds:\n  \
             remove /Users/j/Documents/mb-x/node/target (9.0 GB): build output untouched 1 day\nWorktrees:\n  \
             remove /Users/j/Documents/mb-helper (1.0 GB): @helper's, despawned: committed and pushed, untouched 2 h\n  \
             keep /Users/j/Documents/mb-dirty: @dirty's, despawned, but uncommitted work\nSimulators:\n  \
             delete helper iPhone 17 Pro (U1, 2.0 GB): @helper's, despawned, shut down\nSessions' scratch:\n  \
             remove /tmp/claude-501/p/aaaa (3 MB): a gone session's, untouched 3 days\nProcesses:\n  \
             stop postgres (50, 2 MB): left running by a session that has gone\nThen `uv cache prune`.\n\
             Dry run: nothing changed.\n"
        );
        // the scratch folder was in use by the time it was removed: said, with where to look
        assert_eq!(
            run(false, &n),
            "Removed 1 build folder(s) (9.0 GB), 1 worktree(s) (1.0 GB), 1 simulator(s) (2.0 GB); stopped 1 process(es) \
             (2 MB).\n1 worktree(s) kept, with work in them or in use: `pointman gc --dry-run` says why.\n1 left: in use \
             or changed since it looked. The node's log says why.\nuv cache prune: Removed 12 files (1.0MiB)\n"
        );
        let none = Collector(json!({"ok": true, "plan": [], "stopped": 0, "removed": 0, "despawned_known": false}));
        let unknown = "Core didn't say who's despawned, so nothing goes for being a despawned agent's.\n";
        assert_eq!(run(true, &none), format!("{unknown}Nothing to collect.\nDry run: nothing changed.\n"));
        assert_eq!(run(false, &none), format!("{unknown}Nothing to collect.\n"));
        // a node from before MB-408: no kinds, its stops processes and the rest builds
        let old = Collector(json!({"ok": true, "stopped": 0, "removed": 1, "removed_mb": 9216.0, "plan": [
            {"remove": "/Users/j/Documents/mb-x/node/target", "mb": 9216.0, "why": "build output untouched 1 day"}]}));
        assert!(run(true, &old).starts_with("Would collect 9.0 GB in all:\n  1 build folder(s), 9.0 GB\nBuilds:\n"));
        assert_eq!(run(false, &old), "Stopped 0 process(es) (0 MB) and removed 1 folder(s) (9.0 GB).\n");
    }

    // ------------------------------------------------------------ agents restart

    /// The node's restart ops: its sessions (each `(handle, state, started by this build)`), what it was asked,
    /// and the build it answers as (another, `looks` times, as an old node does until the new one is back).
    struct Restarter {
        sessions: Vec<(&'static str, &'static str, Option<bool>)>,
        asked: RefCell<Vec<Value>>,
        old_for: RefCell<usize>,
        older: bool,
    }

    impl Node for Restarter {
        fn ask(&self, line: &Value) -> Result<Value> {
            self.asked.borrow_mut().push(line.clone());
            if self.older {
                bail!("no op \"{}\"", line["op"].as_str().unwrap());
            }
            let build = if *self.old_for.borrow() > 0 {
                *self.old_for.borrow_mut() -= 1;
                "old"
            } else {
                "new"
            };
            match line["op"].as_str().unwrap() {
                "agent.restart" => {
                    // the agents asked for by handle (TYPES-20: MemberRefs by name); answered with both halves
                    let named: Vec<String> = line["agents"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|a| a["name"].as_str().map(str::to_string))
                        .collect();
                    let agent = |h: &str| json!({"id": format!("mem_{}", h.len()), "name": h});
                    let mut out: Vec<Value> = self
                        .sessions
                        .iter()
                        .filter(|(h, ..)| named.is_empty() || named.contains(&h.to_string()))
                        .map(|(h, state, current)| {
                            let will = match current {
                                _ if *state == "exited" => "none",
                                Some(true) if line["outdated"] == true => "none",
                                None => "put away",
                                _ => "restart",
                            };
                            json!({"agent": agent(h), "pane": "w1:p1", "state": state, "will": will,
                                   "current": current == &Some(true)})
                        })
                        .collect();
                    for h in named.iter().filter(|h| !self.sessions.iter().any(|(s, ..)| s == h)) {
                        out.push(json!({"agent": agent(h), "state": "missing", "will": "none", "why": "no session in this node"}));
                    }
                    Ok(json!({"ok": true, "build": build, "sessions": out}))
                }
                "agent.restart.status" => Ok(json!({"ok": true, "build": build, "restarts": [
                    {"agent": {"id": "mem_7", "name": "loupe"}, "state": "restarted", "pane": "w1H:p1", "at": 1.0},
                    {"agent": {"id": "mem_8", "name": "shipwright"}, "state": "waiting", "waiting_on": "working"},
                    {"agent": {"id": "mem_9", "name": "scout"}, "state": "failed", "at": 1.0, "why": "it was ended, and didn't start again (x)"},
                ]})),
                "agent.restart.cancel" => Ok(json!({"ok": true, "cancelled": ["shipwright"]})),
                other => bail!("no op {other}"),
            }
        }
    }

    fn restarter(sessions: Vec<(&'static str, &'static str, Option<bool>)>) -> Restarter {
        Restarter { sessions, asked: RefCell::default(), old_for: RefCell::new(0), older: false }
    }

    fn restarting(names: &[String]) -> Restart<'_> {
        Restart { names, dry_run: false, status: false, cancel: false, outdated: false }
    }

    fn run_restart(a: &Restart, n: &Restarter) -> (Result<()>, String) {
        let mut out = Vec::new();
        let r = restart_agents(a, n, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn every_session_restarts_when_it_is_next_idle_and_a_dry_run_only_says_so() {
        let n = restarter(vec![("loupe", "blocked", Some(false)), ("shipwright", "working", Some(true)), ("scout", "idle", None)]);
        let (r, said) = run_restart(&Restart { dry_run: true, ..restarting(&[]) }, &n);
        assert!(r.is_ok(), "{said}");
        assert_eq!(
            said,
            "Would restart, each when it's next idle, with the node's settings as they are now:\n  @loupe         blocked\n  \
             @shipwright    working\n  @scout         idle: put away once it's idle (the node didn't start it), then core \
             starts it at its next post\nDry run: nothing changed.\n"
        );
        assert_eq!(n.asked.borrow()[0], json!({"op": "agent.restart", "agents": [], "dry_run": true, "outdated": false}));
        let (r, said) = run_restart(&restarting(&[]), &n);
        assert!(r.is_ok());
        assert!(said.starts_with("Restarting 3 sessions when each is next idle: its conversation resumed in its pane"), "{said}");
        assert!(said.contains("  @loupe         blocked: once it's idle\n"), "{said}");
        assert!(said.ends_with("`pointman agents restart --status` says how each went.\n"), "{said}");
        // only another build's: one this build started is left
        let (_, said) = run_restart(&Restart { outdated: true, ..restarting(&[]) }, &n);
        assert!(said.starts_with("Restarting 2 sessions") && !said.contains("@shipwright"), "{said}");
        let n = restarter(vec![("shipwright", "idle", Some(true))]);
        let (r, said) = run_restart(&Restart { outdated: true, ..restarting(&[]) }, &n);
        assert!(r.is_ok());
        assert_eq!(said, "Every agent session in this node runs its settings as they are now.\n");
        let (_, said) = run_restart(&restarting(&[]), &restarter(vec![]));
        assert_eq!(said, "No agent sessions in this node to restart.\n");
    }

    #[test]
    fn named_ones_only_and_one_with_no_session_is_said() {
        let n = restarter(vec![("loupe", "idle", Some(false)), ("shipwright", "working", Some(false))]);
        let names = ["@Loupe".to_string(), "ghost".to_string()];
        let (r, said) = run_restart(&restarting(&names), &n);
        assert!(r.is_ok(), "{said}");
        assert_eq!(n.asked.borrow()[0]["agents"], json!([{"name": "loupe"}, {"name": "ghost"}]));
        assert!(said.starts_with("@ghost has no session in this node.\nRestarting 1 session when"), "{said}");
        assert!(said.contains("  @loupe         idle: now\n") && !said.contains("shipwright"), "{said}");
        // nothing to restart among those named: the command fails
        let names = ["ghost".to_string()];
        let (r, said) = run_restart(&restarting(&names), &n);
        assert_eq!(r.unwrap_err().to_string(), "no session in this node to restart");
        assert_eq!(said, "@ghost has no session in this node.\nNothing to restart.\n");
    }

    #[test]
    fn status_cancel_and_an_older_node() {
        let n = restarter(vec![]);
        let (r, said) = run_restart(&Restart { status: true, ..restarting(&[]) }, &n);
        assert!(r.is_ok());
        assert!(said.starts_with("Restarts since the node started:\n  @loupe         restarted "), "{said}");
        assert!(said.contains(" ago, in pane w1H:p1\n  @shipwright    waiting: working\n"), "{said}");
        assert!(said.contains("  @scout         failed ") && said.ends_with(": it was ended, and didn't start again (x)\n"));
        let (r, said) = run_restart(&Restart { cancel: true, ..restarting(&[]) }, &n);
        assert!(r.is_ok());
        assert_eq!(said, "Not restarting @shipwright: nothing else changed.\n");
        assert_eq!(
            n.asked.borrow().iter().map(|l| l["op"].clone()).collect::<Vec<_>>(),
            [json!("agent.restart.status"), json!("agent.restart.cancel")]
        );
        let old = Restarter { older: true, ..restarter(vec![]) };
        let (r, _) = run_restart(&restarting(&[]), &old);
        assert!(r.unwrap_err().to_string().contains("this machine's node is older than this command"));
    }

    #[test]
    fn an_upgrade_restarts_another_builds_sessions_once_the_new_node_answers() {
        let up = |n: &Restarter, build: Option<&str>| {
            let mut out = Vec::new();
            restart_after_upgrade(n, build, Duration::from_millis(200), Duration::from_millis(1), &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        // the old node answers for a moment as it restarts: nothing is asked of it but a look
        let n = restarter(vec![("loupe", "blocked", Some(false)), ("shipwright", "working", None), ("scout", "idle", Some(true))]);
        *n.old_for.borrow_mut() = 3;
        let said = up(&n, Some("new"));
        assert_eq!(
            said,
            "  Agents' sessions an earlier build started restart when each is next idle, with this build's settings: \
             @loupe, @shipwright. `pointman agents restart --status` says how; `--cancel` stops it, and `pointman \
             upgrade --keep-sessions` doesn't do it.\n"
        );
        let asked = n.asked.borrow();
        assert!(asked[..4].iter().all(|l| l["dry_run"] == true && l["outdated"] == true), "{asked:?}");
        assert_eq!(asked[4], json!({"op": "agent.restart", "outdated": true}));
        // the node wasn't restarted: whichever build it is, at once
        let n = restarter(vec![("scout", "idle", Some(true))]);
        assert_eq!(up(&n, None), "  Agents' sessions: every one runs this build's settings.\n");
        assert_eq!(n.asked.borrow().len(), 2);
        // never back on the new build, or a node from before restarts: said, nothing asked
        let n = restarter(vec![("loupe", "idle", Some(false))]);
        *n.old_for.borrow_mut() = usize::MAX;
        assert!(up(&n, Some("new")).starts_with("  Agents' sessions weren't restarted (the node isn't back on its new build yet)"));
        assert!(n.asked.borrow().iter().all(|l| l["dry_run"] == true));
        let old = Restarter { older: true, ..restarter(vec![]) };
        assert!(up(&old, None).contains("this machine's node is older than this command"));
    }
}
