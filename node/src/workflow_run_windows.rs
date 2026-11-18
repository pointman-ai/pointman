//! workflow_run.rs on Windows (MB-359; Windows nodes, MB-358): a `run` step's script runs in a process group of its
//! own, which a Windows node can't make yet (MB-358's Job Objects), so a step there fails and says so. The same names
//! as workflow_run.rs's, for its callers.

use std::path::PathBuf;
use std::sync::Arc;

use crate::jobs::Outcome;
use crate::proto::Command;
use crate::secrets::Vault;
use crate::stream::Stream;

/// The job kind.
pub const KIND: &str = "workflow.run";

pub fn is_run_step_kind(kind: &str) -> bool {
    kind == KIND
}

pub struct Options {
    pub machine: String,
    pub vault: Arc<Vault>,
    pub stream: Arc<Stream>,
    pub state_root: PathBuf,
    pub timeout: Option<std::time::Duration>,
    pub uv: Option<PathBuf>,
}

/// ~/.local/share/message-board/workflows (workflow_run.rs's).
pub fn state_root() -> PathBuf {
    crate::config::home().join(".local/share/message-board/workflows")
}

pub struct RunSteps {
    _opts: Options,
}

impl RunSteps {
    pub fn new(opts: Options) -> Arc<RunSteps> {
        Arc::new(RunSteps { _opts: opts })
    }

    /// No steps run, so none to stop.
    pub fn stop(&self) -> usize {
        0
    }

    pub async fn perform(&self, _cmd: &Command) -> Outcome {
        Outcome { status: "failed", message: crate::compat::not_yet("a workflow's run step").to_string(), result: None }
    }
}
