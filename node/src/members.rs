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
    /// The node's workspaces, as the last GetMe said (its token's, in GetMe's order).
    workspaces: Vec<String>,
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
        let kept = known().lock().unwrap().workspaces.clone();
        let workspaces = match kept {
            kept if !kept.is_empty() => kept,
            _ => match workspaces(c.as_ref()).await {
                Ok(all) => all,
                Err(why) => return warn!("asking for agents' ids: {why}"),
            },
        };
        futures_util::future::join_all(left.iter().map(|h| look_up(c.as_ref(), &workspaces, h))).await;
    };
    if tokio::time::timeout_at(deadline, ask).await.is_err() {
        debug!("agents' ids: core didn't answer for {} in {} s", left.join(", "), WAIT.as_secs());
    }
}

/// One handle's member id, asked of core (MemberService.GetMember by name) in each of the node's workspaces in turn,
/// the first that has it, and kept; one every workspace says isn't theirs (404) isn't asked for again for a while.
async fn look_up(c: &dyn Core, workspaces: &[String], handle: &str) {
    let mut everywhere_404 = true;
    for ws in workspaces {
        let req = json!({"workspace": {"id": ws}, "member": {"name": handle}});
        match c.call("MemberService.GetMember", req).await {
            Ok((status, got)) if status < 300 => {
                match got["member"]["id"].as_str().filter(|id| id.starts_with("mem_")) {
                    Some(id) => {
                        known().lock().unwrap().agents.insert(handle.to_string(), id.to_string());
                        return;
                    }
                    None => warn!("GetMember @{handle} in {ws}: no id in {got}"),
                }
                everywhere_404 = false;
            }
            Ok((404, _)) => {}
            Ok((status, got)) => {
                warn!("GetMember @{handle} in {ws}: {status} {got}");
                everywhere_404 = false;
            }
            Err(why) => {
                warn!("GetMember @{handle} in {ws}: {why}");
                everywhere_404 = false;
            }
        }
    }
    if everywhere_404 && !workspaces.is_empty() {
        known().lock().unwrap().not_members.insert(handle.to_string(), Instant::now());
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
        let mut going = Listing(true);
        match list(c.as_ref()).await {
            Ok(agents) => {
                debug!("{} agents' ids from core", agents.len());
                known().lock().unwrap().agents.extend(agents);
            }
            Err(why) => warn!("listing the agents' ids: {why}"),
        }
        going.0 = false;
    });
}

/// A list going: done, or dropped unfinished (its runtime gone), it's no longer listing; one that didn't finish
/// doesn't count as listed, so the next miss lists again.
struct Listing(bool);

impl Drop for Listing {
    fn drop(&mut self) {
        let mut k = known().lock().unwrap();
        k.listing = false;
        if self.0 {
            k.listed = None;
        }
    }
}

/// Core's agents (AgentService.ListAgents, every page) in every one of the node's workspaces (GetMe's, in its
/// order): each handle with its member id, a handle in two workspaces with the first one's. A workspace whose list
/// fails is said and skipped; only all of them failing is an error.
async fn list(c: &dyn Core) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = vec![];
    let mut failed = vec![];
    let all = workspaces(c).await?;
    for ws in &all {
        match list_in(c, ws).await {
            Ok(agents) => {
                for (handle, id) in agents {
                    if !out.iter().any(|(h, _)| *h == handle) {
                        out.push((handle, id));
                    }
                }
            }
            Err(why) => {
                warn!("listing the agents of {ws}: {why}");
                failed.push(why);
            }
        }
    }
    if !all.is_empty() && failed.len() == all.len() {
        return Err(failed.join("; "));
    }
    Ok(out)
}

/// One workspace's agents, every page.
async fn list_in(c: &dyn Core, ws: &str) -> Result<Vec<(String, String)>, String> {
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

/// The node's workspaces (its token's, from GetMe, in its order), kept.
async fn workspaces(c: &dyn Core) -> Result<Vec<String>, String> {
    let (status, me) = c.call("MeService.GetMe", json!({})).await?;
    let all: Vec<String> = me["me"]["workspaces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["id"].as_str().map(str::to_string))
        .collect();
    if status >= 300 || all.is_empty() {
        return Err(format!("GetMe {status}: no workspace"));
    }
    known().lock().unwrap().workspaces = all.clone();
    Ok(all)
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
        learn(&json!({"agentWake": {"agent": {"id": "mem_71", "name": "learnt"}, "channel": {"id": "ch_5"},
                                    "by": {"name": "nobody"}, "people": [{"id": "mem_72", "name": "other"}]}}));
        assert_eq!(member("learnt").map(|m| m.id), Some("mem_71".into()));
        assert_eq!(member("@other").map(|m| (m.id, m.name)), Some(("mem_72".into(), "other".into())));
        // a name alone, or a channel's id, isn't one
        assert!(member("nobody").is_none());
    }
}
