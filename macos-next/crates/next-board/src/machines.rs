//! Machines (next-machines): what the Machines panel reads beside `nodes()` and `machine_keys()`, in core's shapes, and
//! the fixture's. Core's status (its time), agents' recent runs (those that failed today are a problem), every machine's
//! parts (`ListHealth`: what it runs, and what needs an update or a sign-in), a machine's permission rules and the agents
//! that arrived lately (`ListTelemetryEvents {events: "agents"}`). Fixes and checks: health_fix.rs (VEL-105 step 7).
//!
//! Swift: ios/MessageBoard/Support/MachineHealth.swift, MachineParts.swift, PermissionLists.swift, Charts/TelemetryView.swift.

use serde_json::json;

use crate::{from, pb};

/// This Mac's node as it says itself over its local API (MB-730; the Mac app's LocalNodeFacts): its machine, its
/// version, and whether its own stream to core is up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalFacts {
    pub machine: String,
    pub version: String,
    pub core_up: bool,
}

/// `nodes` with this Mac's node as it says itself (Nodes.swift's `with(local:)`): its stream node's row is online while
/// its stream to core is up (the node says so before core does, and knows better when core thinks it's away), with the
/// node's own version (none from it: core's). Another machine's, or the Python node's (via http), stays as core has it.
pub fn with_local(mut nodes: Vec<pb::Node>, local: Option<&LocalFacts>) -> Vec<pb::Node> {
    let Some(local) = local else { return nodes };
    for n in &mut nodes {
        let machine = n.machine.as_option().map(|m| m.name.clone()).filter(|m| !m.is_empty()).unwrap_or_else(|| n.name.clone());
        if machine != local.machine || n.via != pb::node::Via::VIA_STREAM {
            continue;
        }
        if !local.version.is_empty() {
            n.version = Some(local.version.clone());
        }
        n.online = local.core_up;
    }
    nodes
}

/// What a machine's permission rules came to (`ListPermissionRules {machine}`): its five lists, or why there are none,
/// as PermissionLists.swift words each answer.
#[derive(Clone, Debug, PartialEq)]
pub enum Rules {
    Lists(pb::ListPermissionRulesResponse),
    /// 404 or 409: its node doesn't share them
    NotShared,
    /// 504: it didn't answer in time
    TimedOut,
    /// anything else, in a few words
    Failed(String),
}

/// The fixture's Machines: made up, in the shapes core sends, beside `settings_fixture`'s nodes and keys.
#[derive(Clone, Debug)]
pub struct MachinesFixture {
    /// None: not read yet
    pub status: Option<pb::WorkspaceStatus>,
    /// newest first
    pub runs: Vec<pb::Run>,
    /// None: not read yet
    pub health: Option<Vec<pb::Health>>,
    /// by machine name; one not here hasn't been read
    pub rules: Vec<(String, Rules)>,
    /// `agents`' events for the days asked
    pub agent_events: Vec<pb::TelemetryEvent>,
}

/// core's time in the fixture: two minutes after mac-m4's node last checked in
pub const NOW: &str = "2026-11-07T08:12:00Z";

impl Default for MachinesFixture {
    fn default() -> MachinesFixture {
        MachinesFixture { status: Some(status()), runs: runs(), health: Some(health()), rules: rules(), agent_events: agent_events() }
    }
}

impl MachinesFixture {
    /// a board where nothing's wrong with the runs, parts or keys (nodes are `nodes()`'s own)
    pub fn quiet() -> MachinesFixture {
        let mut f = MachinesFixture::default();
        f.runs.retain(|r| r.state != pb::run::State::STATE_FAILED);
        for h in f.health.iter_mut().flatten() {
            for p in &mut h.parts {
                p.needs.clear();
                p.state = pb::health::part::State::STATE_OK.into();
            }
        }
        f
    }

    pub fn telemetry_events(&self, events: &str, _days: i32) -> Option<Vec<pb::TelemetryEvent>> {
        (events == "agents").then(|| self.agent_events.clone())
    }

    pub fn permission_rules(&self, machine: &str) -> Option<Rules> {
        self.rules.iter().find(|(m, _)| m == machine).map(|(_, r)| r.clone())
    }
}

fn status() -> pb::WorkspaceStatus {
    from(json!({"version": "0.9.3", "api": "1", "storage": "STORAGE_LOCAL", "database": "DATABASE_SQLITE", "time": NOW,
        "counts": {"files": 412, "versions": 977, "openNotes": 3, "openJobs": 2, "bytesStored": "18253611008"}}))
}

fn runs() -> Vec<pb::Run> {
    let run = |id: &str, who: &str, state: &str, thread: &str, trigger: &str, started: &str, finished: Option<&str>, error: Option<&str>| -> pb::Run {
        let mut v = json!({"id": id, "agent": {"id": format!("mem_{}", 21000 + who.len()), "name": who}, "state": state,
            "channel": {"id": "ch_2"}, "thread": {"id": thread}, "trigger": {"id": trigger}, "startedAt": started, "steps": 12});
        if let Some(f) = finished {
            v["finishedAt"] = json!(f);
        }
        if let Some(e) = error {
            v["error"] = json!(e);
        }
        from(v)
    };
    vec![
        run("run_9312", "vel29-term2", "STATE_RUNNING", "thr_28818", "post_42415", "2026-11-07T08:05:00Z", None, None),
        run("run_9309", "vel29-trace", "STATE_FAILED", "thr_28818", "post_42380", "2026-11-07T07:01:00Z", Some("2026-11-07T07:12:00Z"),
            Some("the session ended: out of context")),
        run("run_9301", "vel29-settings", "STATE_DONE", "thr_28818", "post_42260", "2026-11-07T05:40:00Z", Some("2026-11-07T06:20:00Z"), None),
        run("run_9288", "airlane", "STATE_FAILED", "thr_17421", "post_42011", "2026-11-07T02:10:00Z", Some("2026-11-07T02:11:00Z"),
            Some("node mac-m4 didn't answer")),
        // yesterday's, past the day Machines looks at
        run("run_9120", "vel29-term", "STATE_FAILED", "thr_28818", "post_41800", "2026-11-06T06:00:00Z", Some("2026-11-06T06:30:00Z"),
            Some("cancelled by the node")),
    ]
}

fn health() -> Vec<pb::Health> {
    vec![
        from(json!({"machine": {"id": "machine_1", "name": "mac-m4"}, "reportedAt": "2026-11-07T08:00:00Z", "stale": false,
            "summary": "2 need you", "parts": [
                {"id": "node", "kind": "node", "name": "Pointman node", "version": "0.4.12", "latest": "0.4.12", "state": "STATE_OK"},
                {"id": "client/claude", "kind": "client", "name": "Claude Code", "version": "2.4.1", "latest": "2.4.3",
                 "state": "STATE_OK", "needs": ["ACTION_UPDATE"]},
                {"id": "extension/desktop", "kind": "extension", "name": "desktop", "version": "0.9.1", "latest": "0.9.1", "state": "STATE_OK"},
                {"id": "extension/resolve", "kind": "extension", "name": "resolve", "version": "0.12.0", "state": "STATE_FAILING",
                 "why": "DaVinci Resolve isn't running"},
                {"id": "extension/rota", "kind": "extension", "name": "rota", "version": "0.3.0", "want": "rota==0.3.0", "state": "STATE_OK"},
                {"id": "extension/rota/work", "kind": "credential", "parent": "extension/rota", "name": "rota.work", "state": "STATE_OK"},
                // VEL-105 step 7 (dd-machines): a credential its node still needs, as a node reports one
                // (node/src/extensions/mod.rs's credentials): its Add opens ext_forms' rota form
                {"id": "extension/rota/account", "kind": "credential", "parent": "extension/rota", "name": "rota: Claude account",
                 "state": "STATE_STOPPED", "needs": ["ACTION_AUTH"], "why": "No Claude account yet: /rota add in any thread"},
                {"id": "behavior/cve", "kind": "behavior", "name": "CVE findings", "version": "0.14.1", "state": "STATE_OK"},
                {"id": "profile/reviewer", "kind": "profile", "name": "Reviewer", "version": "1.2.0", "pending": "1.3.0", "state": "STATE_OK"},
                {"id": "mcp/linear", "kind": "mcp", "name": "Linear", "state": "STATE_OK", "needs": ["ACTION_AUTH"],
                 "person": {"id": "mem_2", "name": "james"}}]})),
        from(json!({"machine": {"id": "machine_16530", "name": "jamess-macbook-air"}, "reportedAt": "2026-11-07T08:01:00Z",
            "stale": false, "summary": "All good", "parts": [
                {"id": "node", "kind": "node", "name": "Pointman node", "version": "0.4.12", "latest": "0.4.12", "state": "STATE_OK"},
                {"id": "extension/desktop", "kind": "extension", "name": "desktop", "version": "0.9.1", "state": "STATE_OK"}]})),
        from(json!({"machine": {"id": "machine_3", "name": "nixos"}, "reportedAt": "2026-11-06T22:00:00Z", "stale": true,
            "summary": "Not heard from in 10 h", "parts": [
                {"id": "node", "kind": "node", "name": "Pointman node", "version": "0.4.11", "latest": "0.4.12", "state": "STATE_OK",
                 "needs": ["ACTION_UPDATE", "ACTION_RESTART"]},
                {"id": "client/claude", "kind": "client", "name": "Claude Code", "version": "2.4.0", "state": "STATE_OK"},
                {"id": "extension/browser", "kind": "extension", "name": "browser", "version": "0.6.0", "state": "STATE_STOPPED"}]})),
    ]
}

fn rules() -> Vec<(String, Rules)> {
    let rule = |list: &str, rule: &str| json!({"list": list, "rule": rule});
    let m4: pb::ListPermissionRulesResponse = from(json!({"machine": {"id": "machine_1", "name": "mac-m4"}, "file": "~/.claude/settings.json",
        "permissionRules": [
            rule("PERMISSION_LIST_ALLOW", "$defaults"),
            rule("PERMISSION_LIST_ALLOW", "Bash(cargo test:*)"),
            rule("PERMISSION_LIST_ALLOW", "Bash(git push -u origin vel29/*)"),
            rule("PERMISSION_LIST_ASK", "Bash(gh pr merge:*)"),
            rule("PERMISSION_LIST_DENY", "Bash(git push --force:*)"),
            rule("PERMISSION_LIST_AUTO_MODE_ALLOW", "Building and testing Pointman's crates"),
        ]}));
    vec![("mac-m4".into(), Rules::Lists(m4)), ("jamess-macbook-air".into(), Rules::NotShared), ("nixos".into(), Rules::TimedOut)]
}

fn agent_events() -> Vec<pb::TelemetryEvent> {
    let on = |m: &str| json!({"id": if m == "mac-m4" { "machine_1" } else { "machine_16530" }, "name": m});
    vec![
        from(json!({"at": "2026-11-07T07:58:00Z", "what": "WHAT_SPAWNED", "agent": "vel29-term2-machines", "by": "vel29-term2",
            "how": "/spawn", "machine": on("mac-m4"), "folder": "~/vel29", "thread": {"id": "thr_28818"}})),
        from(json!({"at": "2026-11-07T06:30:00Z", "what": "WHAT_DESPAWNED", "agent": "vel29-term2-look", "by": "vel29-term2",
            "how": "/despawn", "machine": on("mac-m4"), "thread": {"id": "thr_28818"}})),
        from(json!({"at": "2026-11-06T19:06:00Z", "what": "WHAT_JOINED", "agent": "airlane", "by": "airlane", "how": "session",
            "machine": on("jamess-macbook-air"), "folder": "~/lane"})),
        from(json!({"at": "2026-11-05T10:15:00Z", "what": "WHAT_RENAMED", "agent": "vel29-term2", "old": "vel29-term-b", "by": "james"})),
        from(json!({"at": "2026-11-05T09:00:00Z", "what": "WHAT_JOINED", "agent": "shipwright", "by": "james", "how": "member add"})),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// LocalNodeTests.swift's testThisMacsRowFollowsItsNode, on core's shapes.
    #[test]
    fn this_macs_row_follows_its_node() {
        let node = |machine: &str, online: bool, version: Option<&str>, via: &str| -> pb::Node {
            from(json!({"id": "node_1", "name": format!("node-{machine}"), "machine": {"name": machine}, "version": version, "online": online, "via": via}))
        };
        let facts = |machine: &str, version: &str, core_up: bool| LocalFacts { machine: machine.into(), version: version.into(), core_up };
        let list = vec![node("studio", true, Some("0.4.0"), "VIA_STREAM"), node("nixos", true, Some("0.4.0"), "VIA_STREAM")];
        // its link to core is down: the node says so before core does
        let down = with_local(list.clone(), Some(&facts("studio", "0.4.4", false)));
        assert_eq!(down.iter().map(|n| n.online).collect::<Vec<_>>(), [false, true]);
        assert_eq!(down[0].version.as_deref(), Some("0.4.4"));
        // core thinks it's away; the node, here, knows better
        let away = with_local(vec![node("studio", false, Some("0.4.0"), "VIA_STREAM")], Some(&facts("studio", "", true)));
        assert!(away[0].online);
        assert_eq!(away[0].version.as_deref(), Some("0.4.0"), "no version from the node leaves core's");
        // no local node, or another machine's: untouched
        assert_eq!(with_local(list.clone(), None), list);
        assert_eq!(with_local(list.clone(), Some(&facts("elsewhere", "9", false))), list);
        // the Python node (via http) isn't the stream node's row
        let python = vec![node("studio", true, Some("0.4.0"), "VIA_HTTP")];
        assert_eq!(with_local(python.clone(), Some(&facts("studio", "9", false))), python);
        assert!(with_local(vec![], Some(&facts("studio", "9", false))).is_empty());
    }

    #[test]
    fn the_machines_fixture_reads_through_the_api_types() {
        let f = MachinesFixture::default();
        assert!(f.status.as_ref().and_then(|s| s.time.as_option()).is_some(), "core's time");
        assert_eq!(f.runs.iter().filter(|r| r.state == pb::run::State::STATE_FAILED).count(), 3);
        let health = f.health.as_ref().unwrap();
        assert_eq!(health.len(), 3);
        let linear = health[0].parts.iter().find(|p| p.id == "mcp/linear").unwrap();
        assert!(linear.needs.len() == 1 && linear.needs[0] == pb::health::Action::ACTION_AUTH);
        assert_eq!(linear.person.as_option().unwrap().name, "james");
        assert!(health[2].stale);
        match f.permission_rules("mac-m4") {
            Some(Rules::Lists(l)) => {
                assert_eq!(l.file, "~/.claude/settings.json");
                assert!(l.permission_rules[3].list == pb::PermissionList::PERMISSION_LIST_ASK);
            }
            other => panic!("mac-m4's lists, not {other:?}"),
        }
        assert_eq!(f.permission_rules("nixos"), Some(Rules::TimedOut));
        assert_eq!(f.permission_rules("studio"), None, "not read");
        let events = f.telemetry_events("agents", 3).unwrap();
        assert!(events[0].what == pb::telemetry_event::What::WHAT_SPAWNED);
        assert_eq!(events[0].thread.as_option().unwrap().id, "thr_28818");
        assert!(f.telemetry_events("tokens", 3).is_none());
        let quiet = MachinesFixture::quiet();
        assert!(quiet.runs.iter().all(|r| r.state != pb::run::State::STATE_FAILED));
        assert!(quiet.health.unwrap().iter().flat_map(|h| h.parts.iter()).all(|p| p.needs.is_empty()));
    }
}
