//! The fixture's workflows (fixtures/workflows.json): the board's own on 7 Nov 2026, as ListWorkflows, GetWorkflow,
//! GetWorkflowLayout, ListWorkflowRuns, ListWorkflowEvents and GetWorkflowSchema answered them. Four have their graph,
//! runs and trigger events (canary, cve-scan-fix, keys-smoke-daily, release-push-checks); the rest are list rows only
//! (their files are made up from the rows, in workflow_writes.rs, so the editor opens any of them).
//! Made up on top: gtm-traffic-refresh has a draft waiting (revision 14 beside the live 13), and keys-smoke-daily's
//! `broken` node has a place in its layout record. Read once; nothing here changes them.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

use crate::pb::{GetWorkflowResponse, Workflow, WorkflowEvent, WorkflowLayout, WorkflowRun, WorkflowSchema};

const WORKFLOWS: &str = include_str!("../fixtures/workflows.json");

pub(crate) struct Flows {
    pub workflows: Vec<Workflow>,
    pub details: HashMap<String, GetWorkflowResponse>,
    pub layouts: HashMap<String, WorkflowLayout>,
    pub runs: HashMap<String, Vec<WorkflowRun>>,
    pub events: HashMap<String, Vec<WorkflowEvent>>,
    pub schema: WorkflowSchema,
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
        Flows {
            workflows: crate::from(v["workflows"].clone()),
            details: by_name(&v["details"]),
            layouts: by_name(&v["layouts"]),
            runs: by_name(&v["runs"]),
            events: by_name(&v["events"]),
            schema: crate::from(v["schema"].clone()),
        }
    })
}
