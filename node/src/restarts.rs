//! Restarting agents' sessions when each is next idle (James, thread 7940 [9454], [9457]): the node's half of
//! `pointman agents restart [name…]`, which `pointman upgrade` asks for once the node is upgraded. A resident
//! session keeps the command line it started with, so one an earlier build of the node started keeps that
//! build's settings until it starts again: before 3a4bc339, no Claude Code hooks, so no Needs you records from it.
//!
//! `agent.restart` marks the node's sessions (each in its own terminal, sessions.rs; `claude -p` runs end with their turn, so
//! they're left alone), every one, those named, or only those another build started (`outdated`). Each restarts
//! when it's next idle ([`Waker::restart`]): never while it works, asks something, answers a post, has text in
//! its prompt box or runs something in the background (a command, a subagent); then `/exit` in its pane, and
//! `claude --resume` with the same conversation there, on the account rota picks now, with this build's
//! `--settings`. One the node doesn't remember starting is put away, for core to start at its next post. `agent.restart.status` says how each went, `agent.restart.cancel` drops
//! those still waiting. Only the node's socket (this user's, 0600) takes these; a node that restarts forgets
//! what was waiting (`pointman upgrade` asks its new node again).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::{json, Value};
use tracing::{info, warn};

use crate::sessions::{self, Sessions, State};
use crate::wakes::{Restarted, Waker};

/// The socket ops this module answers.
pub const OPS: [&str; 3] = ["agent.restart", "agent.restart.status", "agent.restart.cancel"];

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// An `agent.restart` (or `.cancel`) as the CLI asks: the agents, none for every one.
#[derive(Deserialize, Debug, Default)]
struct Ask {
    #[serde(default)]
    handles: Vec<String>,
    /// Say what would restart, marking nothing.
    #[serde(default)]
    dry_run: bool,
    /// Only sessions another build of the node started (or one it doesn't remember starting).
    #[serde(default)]
    outdated: bool,
}

/// A session marked to restart: `waiting` (for it to be idle), `restarting`, then `restarted`, `put away`,
/// `closed`, `failed` or `cancelled`.
struct Restart {
    state: &'static str,
    /// While it waits: what it's doing (working, blocked, answering a post, text in its prompt box, something in
    /// the background).
    waiting_on: Option<String>,
    pane: Option<String>,
    why: Option<String>,
    asked: f64,
    at: Option<f64>,
}

impl Restart {
    fn view(&self, handle: &str) -> Value {
        json!({"handle": handle, "state": self.state, "waiting_on": self.waiting_on, "pane": self.pane,
               "why": self.why, "asked": self.asked, "at": self.at})
    }

    fn pending(&self) -> bool {
        matches!(self.state, "waiting" | "restarting")
    }
}

pub struct Restarts {
    waker: Arc<Waker>,
    sessions: Arc<Sessions>,
    list: Mutex<BTreeMap<String, Restart>>,
    /// The loop that restarts them is going.
    running: AtomicBool,
    poll: Duration,
}

type Answer = Result<Value, String>;

impl Restarts {
    pub fn new(waker: Arc<Waker>, sessions: Arc<Sessions>, poll: Duration) -> Arc<Restarts> {
        Arc::new(Restarts { waker, sessions, list: Mutex::default(), running: AtomicBool::new(false), poll })
    }

    /// One socket line whose op is one of [`OPS`].
    pub async fn answer(self: &Arc<Self>, op: &str, line: &str) -> Answer {
        let ask: Ask = serde_json::from_str(line).map_err(|e| format!("not a restart: {e}"))?;
        let handles: Vec<String> = ask.handles.iter().map(|h| h.trim_start_matches('@').to_lowercase()).collect();
        if let Some(h) = handles.iter().find(|h| !sessions::valid_handle(h)) {
            return Err(format!("{h:?}: an agent's name on the board, lowercase letters, digits, '-' and '_'"));
        }
        match op {
            "agent.restart" => self.mark(&handles, ask.dry_run, ask.outdated).await,
            "agent.restart.status" => Ok(self.status()),
            _ => Ok(self.cancel(&handles)),
        }
    }

    fn status(&self) -> Value {
        let list = self.list.lock().unwrap();
        let restarts: Vec<Value> = list.iter().map(|(h, r)| r.view(h)).collect();
        json!({"ok": true, "build": self.waker.build(), "restarts": restarts})
    }

    fn cancel(&self, handles: &[String]) -> Value {
        let mut cancelled = Vec::new();
        for (h, r) in self.list.lock().unwrap().iter_mut() {
            if r.state == "waiting" && (handles.is_empty() || handles.contains(h)) {
                (r.state, r.at) = ("cancelled", Some(now()));
                cancelled.push(h.clone());
            }
        }
        json!({"ok": true, "cancelled": cancelled})
    }

    /// The workspace's MCP servers changed for these agents (core's `mcp.changed`, mcp_records.rs): each open
    /// session of them restarts, those idle now at once (core sends the post that told the agent after the change,
    /// which waits meanwhile: mcpcore, thread 10562 [10619]) and the others when each is next idle. How each went:
    /// `@h restarted`, `@h waits (working)`, and so on.
    pub async fn mark_changed(self: &Arc<Self>, handles: &[String]) -> Vec<String> {
        if handles.is_empty() {
            return vec![]; // none named isn't every one, as it is for `agent.restart`
        }
        let marked: Vec<String> = match self.mark(handles, false, false).await {
            Ok(said) => said["sessions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|s| s["will"] != "none")
                .filter_map(|s| s["handle"].as_str().map(str::to_string))
                .collect(),
            Err(e) => {
                warn!("restarting sessions for their MCP servers: {e}");
                vec![]
            }
        };
        if !marked.is_empty() {
            self.pass_over(Some(&marked)).await;
        }
        let list = self.list.lock().unwrap();
        marked
            .iter()
            .map(|h| match list.get(h) {
                Some(r) if r.state == "waiting" => {
                    format!("@{h} waits ({})", r.waiting_on.as_deref().unwrap_or("not idle yet"))
                }
                Some(r) => format!("@{h} {}", r.state),
                None => format!("@{h} waits"),
            })
            .collect()
    }

    /// The node's sessions (those named; with `outdated`, only another build's), each with what happens to it;
    /// marked to restart unless it's a dry run.
    async fn mark(self: &Arc<Self>, handles: &[String], dry_run: bool, outdated: bool) -> Answer {
        let views = self.sessions.views().await?;
        let own = self.waker.build().to_string();
        let mut out = Vec::new();
        let mut marked = Vec::new();
        for v in views.iter().filter(|v| handles.is_empty() || handles.contains(&v.handle)) {
            let started_by = self.waker.started_by(&v.handle);
            let current = started_by.as_deref().is_some_and(|b| !b.is_empty() && b == own);
            let (will, why) = if matches!(v.state, State::Exited | State::Missing) {
                ("none", Some("its program has ended: core starts it at its next post, with this build's settings"))
            } else if outdated && current {
                ("none", Some("this build started it"))
            } else if started_by.is_none() {
                (
                    "put away",
                    Some(
                        "the node didn't start it, so it's put away once it's idle and core starts it at its next post",
                    ),
                )
            } else {
                ("restart", None)
            };
            out.push(json!({"handle": v.handle, "pane": v.pane, "state": v.state.as_str(), "will": will,
                            "why": why, "current": current}));
            if will != "none" {
                marked.push(v.handle.clone());
            }
        }
        for h in handles.iter().filter(|h| !views.iter().any(|v| &v.handle == *h)) {
            out.push(json!({"handle": h, "pane": null, "state": "missing", "will": "none",
                            "why": "no session in this node", "current": false}));
        }
        if !dry_run && !marked.is_empty() {
            {
                let mut list = self.list.lock().unwrap();
                for h in &marked {
                    if list.get(h).is_some_and(Restart::pending) {
                        continue; // marked already: it keeps its place
                    }
                    let r =
                        Restart { state: "waiting", waiting_on: None, pane: None, why: None, asked: now(), at: None };
                    list.insert(h.clone(), r);
                }
            }
            info!("restarting {} session(s) when each is next idle: {}", marked.len(), marked.join(", "));
            self.go();
        }
        Ok(json!({"ok": true, "build": own, "dry_run": dry_run, "sessions": out}))
    }

    /// The loop that restarts the waiting ones, unless it's going: every poll, each one that's idle.
    fn go(self: &Arc<Self>) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(me.poll).await;
                if !me.pass().await {
                    me.running.store(false, Ordering::SeqCst);
                    // one marked as it stopped: going again, unless another loop took it
                    if !me.waiting().is_empty() && !me.running.swap(true, Ordering::SeqCst) {
                        continue;
                    }
                    return;
                }
            }
        });
    }

    fn waiting(&self) -> Vec<String> {
        self.list.lock().unwrap().iter().filter(|(_, r)| r.state == "waiting").map(|(h, _)| h.clone()).collect()
    }

    fn set(&self, handle: &str, change: impl FnOnce(&mut Restart)) {
        if let Some(r) = self.list.lock().unwrap().get_mut(handle) {
            change(r);
        }
    }

    /// One look at every waiting session, restarting those that are idle. Whether any still waits.
    async fn pass(&self) -> bool {
        self.pass_over(None).await
    }

    /// One look at the waiting sessions (`only` those, when it's given), restarting those that are idle. Whether any
    /// still waits.
    async fn pass_over(&self, only: Option<&[String]>) -> bool {
        let waiting: Vec<String> = self.waiting().into_iter().filter(|h| only.is_none_or(|o| o.contains(h))).collect();
        if waiting.is_empty() {
            return !self.waiting().is_empty();
        }
        let views = match self.sessions.views().await {
            Ok(v) => v,
            Err(e) => {
                warn!("restarts: the node's sessions: {e}");
                return true;
            }
        };
        for h in waiting {
            let state = views.iter().find(|v| v.handle == h).map_or(State::Missing, |v| v.state);
            let busy = match state {
                State::Idle if self.waker.answering(&h) => Some("answering a post".to_string()),
                State::Idle => None,
                State::Exited | State::Missing => {
                    self.set(&h, |r| {
                        (r.state, r.at) = ("closed", Some(now()));
                        r.why = Some("core starts it at its next post, with this build's settings".into());
                    });
                    continue;
                }
                other => Some(other.as_str().to_string()),
            };
            if let Some(on) = busy {
                self.set(&h, |r| r.waiting_on = Some(on));
                continue;
            }
            // cancelled since the list was read: left alone
            let mut go = false;
            self.set(&h, |r| {
                if r.state == "waiting" {
                    (r.state, go) = ("restarting", true);
                }
            });
            if !go {
                continue;
            }
            let out = self.waker.restart(&h).await;
            self.set(&h, |r| {
                r.at = Some(now());
                match out {
                    Ok(Restarted::InPlace { pane }) => {
                        (r.state, r.pane, r.waiting_on) = ("restarted", Some(pane), None);
                        r.why = Some("resumed in its pane with this build's settings".into());
                    }
                    Ok(Restarted::PutAway) => {
                        (r.state, r.waiting_on) = ("put away", None);
                        r.why = Some("the node didn't start it, so core starts it at its next post".into());
                    }
                    Ok(Restarted::Closed) => {
                        (r.state, r.waiting_on) = ("closed", None);
                        r.why = Some("core starts it at its next post, with this build's settings".into());
                    }
                    Ok(Restarted::NotNow(on)) => {
                        (r.state, r.waiting_on, r.at) = ("waiting", Some(on), None);
                    }
                    Err(e) => {
                        warn!("restarting @{h}: {e}");
                        (r.state, r.why, r.waiting_on) = ("failed", Some(e), None);
                    }
                }
            });
        }
        !self.waiting().is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_are_read_from_socket_lines() {
        let a: Ask = serde_json::from_str(r#"{"op":"agent.restart","handles":["loupe"],"dry_run":true}"#).unwrap();
        assert_eq!((a.handles, a.dry_run, a.outdated), (vec!["loupe".to_string()], true, false));
        let a: Ask = serde_json::from_str(r#"{"op":"agent.restart.status"}"#).unwrap();
        assert!(a.handles.is_empty() && !a.dry_run && !a.outdated);
    }

    #[test]
    fn only_waiting_and_restarting_ones_are_pending() {
        let r = |state| Restart { state, waiting_on: None, pane: None, why: None, asked: 1.0, at: None };
        assert!(r("waiting").pending() && r("restarting").pending());
        for done in ["restarted", "put away", "closed", "failed", "cancelled"] {
            assert!(!r(done).pending(), "{done}");
        }
        assert_eq!(r("waiting").view("loupe")["handle"], "loupe");
    }
}
