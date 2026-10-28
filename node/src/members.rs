//! The board's ids for the names this node holds (TYPES-20: an answer gives a reference's both halves, shipwright 24392
//! [24827], [24832]): each agent's member id by its handle, from core's agent list (on each welcome, and once more
//! when a handle isn't known), from every command whose params name one (core fills both halves there), and asked for
//! one by one (GetMember) when an answer is waiting on it; and this node's own machine, as core's welcome names it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tracing::{debug, warn};

use crate::calls::Core;
use crate::types::pointman::v1::{MachineRef, MemberRef};

/// A list asked for again at most this often, however many handles go unknown; and a handle core said isn't a
/// member isn't asked for again sooner.
const RELIST_AFTER: Duration = Duration::from_secs(30);

/// The longest an answer that names agents waits for their ids (an extension polling `agents.sessions` still has its
/// answer within a few seconds when core can't be reached: patchbay, 24392 [25111]).
pub const WAIT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Known {
    /// handle -> member id
    agents: HashMap<String, String>,
    machine: Option<MachineRef>,
    listed: Option<Instant>,
    listing: bool,
    /// The node's workspace, as the last list's GetMe said.
    workspace: Option<String>,
    /// handle -> when core last said it isn't a member
    not_members: HashMap<String, Instant>,
}

fn known() -> &'static Mutex<Known> {
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

fn core() -> &'static OnceLock<Arc<dyn Core>> {
    static CORE: OnceLock<Arc<dyn Core>> = OnceLock::new();
    &CORE
}

/// Where the lists come from: core, over the node's stream. Once, at start.
pub fn serve(c: Arc<dyn Core>) {
    let _ = core().set(c);
}

/// Core welcomed the node: its machine as the welcome names it, and the agents listed again.
pub fn welcomed(machine: Option<&MachineRef>) {
    if let Some(m) = machine.filter(|m| !m.id.is_empty() && !m.name.is_empty()) {
        known().lock().unwrap().machine = Some(m.clone());
    }
    relist(true);
}

/// This node's machine with both halves, once a welcome has named it.
pub fn machine() -> Option<MachineRef> {
    known().lock().unwrap().machine.clone()
}

/// A member (an agent, or a person a command named) by handle, with both halves; none for a handle core hasn't given
/// an id (the agents are listed again once, at most every 30 s, so one spawned or renamed since gets its id).
pub fn member(handle: &str) -> Option<MemberRef> {
    let handle = handle.trim_start_matches('@');
    let id = known().lock().unwrap().agents.get(handle).cloned();
    if id.is_none() && !handle.is_empty() {
        relist(false);
    }
    id.map(|id| MemberRef { id, name: handle.to_string(), ..Default::default() })
}

/// Before an answer that names these handles, so it has their ids: when one isn't known, the agents listed again
/// (once, at most every 30 s) and a list in flight waited for, then each still unknown asked for by name
/// (GetMember), side by side; [`WAIT`] at most for all of it. One core says isn't a member, or that core didn't
/// answer for in time, stays without an id: its answer leaves it out or says so, never half a reference.
pub async fn settle(handles: &[&str]) {
    let deadline = tokio::time::Instant::now() + WAIT;
    let unknown = || -> Vec<String> {
        let k = known().lock().unwrap();
        let mut out: Vec<String> = handles
            .iter()
            .map(|h| h.trim_start_matches('@'))
            .filter(|h| !h.is_empty() && !k.agents.contains_key(*h))
            .filter(|h| k.not_members.get(*h).is_none_or(|t| t.elapsed() >= RELIST_AFTER))
            .map(str::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    };
    if unknown().is_empty() {
        return;
    }
    relist(false);
    while known().lock().unwrap().listing && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let left = unknown();
    let Some(c) = core().get().cloned().filter(|_| !left.is_empty()) else { return };
    let ask = async {
        let kept = known().lock().unwrap().workspace.clone();
        let ws = match kept {
            Some(ws) => ws,
            None => match workspace(c.as_ref()).await {
                Ok(ws) => ws,
                Err(why) => return warn!("asking for agents' ids: {why}"),
            },
        };
        futures_util::future::join_all(left.iter().map(|h| look_up(c.as_ref(), &ws, h))).await;
    };
    if tokio::time::timeout_at(deadline, ask).await.is_err() {
        debug!("agents' ids: core didn't answer for {} in {} s", left.join(", "), WAIT.as_secs());
    }
}

/// One handle's member id, asked of core (MemberService.GetMember by name) and kept.
async fn look_up(c: &dyn Core, ws: &str, handle: &str) {
    let req = json!({"workspace": {"id": ws}, "member": {"name": handle}});
    match c.call("MemberService.GetMember", req).await {
        Ok((status, got)) if status < 300 => match got["member"]["id"].as_str().filter(|id| id.starts_with("mem_")) {
            Some(id) => {
                known().lock().unwrap().agents.insert(handle.to_string(), id.to_string());
            }
            None => warn!("GetMember @{handle}: no id in {got}"),
        },
        Ok((404, _)) => {
            known().lock().unwrap().not_members.insert(handle.to_string(), Instant::now());
        }
        Ok((status, got)) => warn!("GetMember @{handle}: {status} {got}"),
        Err(why) => warn!("GetMember @{handle}: {why}"),
    }
}

/// Every member reference with both halves in a command's params (standard JSON), learned.
pub fn learn(params: &Value) {
    let mut found = vec![];
    walk(params, &mut found);
    if !found.is_empty() {
        known().lock().unwrap().agents.extend(found);
    }
}

fn walk(v: &Value, out: &mut Vec<(String, String)>) {
    match v {
        Value::Object(o) => {
            let half = |k: &str| o.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
            if let (2, Some(id), Some(name)) = (o.len(), half("id"), half("name")) {
                if id.starts_with("mem_") {
                    out.push((name.to_string(), id.to_string()));
                }
            }
            o.values().for_each(|x| walk(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        _ => {}
    }
}

/// The agents asked for again, in the background: always after a welcome, else when the last list is old enough.
fn relist(now: bool) {
    let Some(c) = core().get().cloned() else { return };
    {
        let mut k = known().lock().unwrap();
        if k.listing || (!now && k.listed.is_some_and(|t| t.elapsed() < RELIST_AFTER)) {
            return;
        }
        k.listing = true;
        k.listed = Some(Instant::now());
    }
    let Ok(rt) = tokio::runtime::Handle::try_current() else {
        known().lock().unwrap().listing = false;
        return;
    };
    rt.spawn(async move {
        match list(c.as_ref()).await {
            Ok(agents) => {
                debug!("{} agents' ids from core", agents.len());
                known().lock().unwrap().agents.extend(agents);
            }
            Err(why) => warn!("listing the agents' ids: {why}"),
        }
        known().lock().unwrap().listing = false;
    });
}

/// Core's agents (AgentService.ListAgents, every page) in the node's workspace (its token's first, from GetMe):
/// each handle with its member id.
async fn list(c: &dyn Core) -> Result<Vec<(String, String)>, String> {
    let ws = workspace(c).await?;
    let mut req = json!({"workspace": {"id": ws}, "page": {"limit": 200}});
    let mut out = vec![];
    loop {
        let (status, got) = c.call("AgentService.ListAgents", req.clone()).await?;
        if status >= 300 {
            return Err(format!("ListAgents {status}: {got}"));
        }
        for a in got["agents"].as_array().into_iter().flatten() {
            if let (Some(id), Some(handle)) = (a["id"].as_str(), a["handle"].as_str()) {
                out.push((handle.to_string(), id.to_string()));
            }
        }
        match got["page"]["next"].as_str() {
            Some(next) if req["page"]["after"] != next => req["page"]["after"] = json!(next),
            _ => return Ok(out),
        }
    }
}

/// The node's workspace (its token's first, from GetMe), kept.
async fn workspace(c: &dyn Core) -> Result<String, String> {
    let (status, me) = c.call("MeService.GetMe", json!({})).await?;
    let ws = me["me"]["workspaces"][0]["id"].as_str().filter(|_| status < 300).map(str::to_string);
    let ws = ws.ok_or_else(|| format!("GetMe {status}"))?;
    known().lock().unwrap().workspace = Some(ws.clone());
    Ok(ws)
}

#[cfg(test)]
pub(crate) fn know_for_test(handle: &str, id: &str) {
    known().lock().unwrap().agents.insert(handle.into(), id.into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commands_members_are_learned() {
        learn(&json!({"agentWake": {"agent": {"id": "mem_71", "name": "learnt"}, "thread": {"id": "thr_5"},
                                    "by": {"name": "nobody"}, "people": [{"id": "mem_72", "name": "other"}]}}));
        assert_eq!(member("learnt").map(|m| m.id), Some("mem_71".into()));
        assert_eq!(member("@other").map(|m| (m.id, m.name)), Some(("mem_72".into(), "other".into())));
        // a name alone, or a thread's id, isn't one
        assert!(member("nobody").is_none());
    }
}
