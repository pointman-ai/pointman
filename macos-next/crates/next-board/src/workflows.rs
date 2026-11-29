//! The fixture's workflows (fixtures/workflows.json): the board's own on 7 Nov 2026, as ListWorkflows, GetWorkflow,
//! GetWorkflowLayout, ListWorkflowRuns, ListWorkflowEvents and GetWorkflowSchema answered them. Four have their graph,
//! runs and trigger events (canary, cve-scan-fix, keys-smoke-daily, release-push-checks); the rest are list rows only
//! (their files are made up from the rows, in workflow_writes.rs, so the editor opens any of them).
//! Made up on top: gtm-traffic-refresh has a draft waiting (revision 14 beside the live 13), with core's graph of it
//! and its diff against 13 (a step changed, one added, one removed), and 13's own graph kept; and keys-smoke-daily's
//! `broken` node has a place in its layout record. Read once; nothing here changes them.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Value, json};

use crate::pb::{GetWorkflowResponse, Workflow, WorkflowEvent, WorkflowLayout, WorkflowRun, WorkflowSchema};

const WORKFLOWS: &str = include_str!("../fixtures/workflows.json");

pub(crate) struct Flows {
    pub workflows: Vec<Workflow>,
    pub details: HashMap<String, GetWorkflowResponse>,
    pub layouts: HashMap<String, WorkflowLayout>,
    pub runs: HashMap<String, Vec<WorkflowRun>>,
    pub events: HashMap<String, Vec<WorkflowEvent>>,
    pub schema: WorkflowSchema,
    /// a kept revision's own graph, where it isn't the newest's (GetWorkflow {revision})
    pub kept: HashMap<(String, i32), crate::pb::WorkflowGraph>,
}

fn by_name<T: serde::de::DeserializeOwned>(v: &Value) -> HashMap<String, T> {
    v.as_object()
        .map(|o| o.iter().map(|(k, v)| (k.clone(), crate::from(v.clone()))).collect())
        .unwrap_or_default()
}

pub(crate) fn fixture() -> &'static Flows {
    static FLOWS: OnceLock<Flows> = OnceLock::new();
    FLOWS.get_or_init(|| {
        let v: Value = serde_json::from_str(WORKFLOWS).expect("fixtures/workflows.json is JSON");
        let (draft, live) = gtm_graphs();
        let mut details: HashMap<String, GetWorkflowResponse> = by_name(&v["details"]);
        details.insert(GTM.into(), crate::from(draft));
        Flows {
            workflows: crate::from(v["workflows"].clone()),
            details,
            layouts: by_name(&v["layouts"]),
            runs: by_name(&v["runs"]),
            events: by_name(&v["events"]),
            schema: crate::from(v["schema"].clone()),
            kept: HashMap::from([((GTM.to_string(), 13), crate::from(live))]),
        }
    })
}

const GTM: &str = "gtm-traffic-refresh";

/// gtm-traffic-refresh as core reads its files (workflow_writes.rs' GTM_LIVE and GTM_DRAFT): the draft's GetWorkflow
/// (its graph, and the diff against 13: `refresh` changed, `tell` added, `log` removed), and 13's graph.
fn gtm_graphs() -> (Value, Value) {
    let t = json!({"id": "t", "kind": "trigger.schedule", "with": {"cron": "0 6 * * 1"}});
    let refresh = |words: &str| json!({"id": "refresh", "kind": "wake", "with": {"agent": "gtm", "instructions": words}});
    let tell = json!({"id": "tell", "kind": "post", "with": {"channel": "#gtm", "thread": "Traffic", "text": "Last week's numbers are in."}});
    let log = json!({"id": "log", "kind": "post", "with": {"channel": "#gtm-log", "text": "Traffic refreshed."}});
    let wire = |from: &str, to: &str| json!({"from": from, "to": to});
    let (old, new) = (refresh("Refresh last week's traffic numbers."), refresh("Refresh last week's traffic numbers, and say what moved."));
    let draft = json!({
        "graph": {"nodes": [t, new, tell], "wires": [wire("t.fire", "refresh.in"), wire("refresh.done", "tell.in")]},
        "diff": {
            "against": 13,
            "nodesAdded": [tell], "nodesRemoved": [log], "nodesChanged": [new],
            "wiresAdded": [wire("refresh.done", "tell.in")], "wiresRemoved": [wire("refresh.done", "log.in")]
        }
    });
    let live = json!({"nodes": [t, old, log], "wires": [wire("t.fire", "refresh.in"), wire("refresh.done", "log.in")]});
    (draft, live)
}
