//! `agents.register` (boardsmith, #board-eng [7940]): a person tapped Register on a Needs you record for
//! agents that post under a name nothing wakes (a session that chose its name, like shipwright). For each
//! handle the job names, the folder core suggested must be an absolute one, and is made if it isn't there (as a
//! wake's is: James, thread 649 [12181]); then core registers it (`PUT /v1/node/agents/{handle}/registration` with
//! the job's id, as the person who tapped), and from then on core wakes it here when it's mentioned.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Map, Value};
use tracing::info;

use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::runs::off_runtime;
use crate::stream::Stream;
use crate::types::pointman::v1::{AgentsRegisterParams, AgentsRegisterResult};

/// The job kind.
pub const KIND: &str = "agents.register";
/// The most agents one job registers.
const MOST: usize = 50;

pub fn is_register_kind(kind: &str) -> bool {
    kind == KIND
}

pub struct Register {
    /// This machine, as core names it (the job's machine, and the registration's).
    pub machine: String,
    pub stream: Arc<Stream>,
}

/// A handle as core makes them (board.py's rename): `[a-z0-9][a-z0-9_-]{0,31}`.
fn board_handle(h: &str) -> bool {
    let mut chars = h.chars();
    matches!(chars.next(), Some('a'..='z' | '0'..='9'))
        && h.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

impl Register {
    pub fn new(machine: String, stream: Arc<Stream>) -> Arc<Register> {
        Arc::new(Register { machine, stream })
    }

    /// `{handles: [...], folders: {handle: folder}}`: each registered, or why not.
    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let p: AgentsRegisterParams = match jobparams::params(&cmd.params) {
            Ok(p) => p,
            Err(e) => return failed(format!("{KIND}'s params: {e}")),
        };
        let handles: Vec<String> = p.agents.iter().map(|a| a.name.clone()).collect();
        if handles.is_empty() || handles.len() > MOST {
            return failed(format!("handles: 1 to {MOST} agents to register"));
        }
        let (mut registered, mut refused) = (vec![], BTreeMap::<String, String>::new());
        for h in &handles {
            match self.one(cmd.id, h, p.folders.get(h).map(String::as_str)).await {
                Ok(()) => registered.push(h.clone()),
                Err(why) => {
                    refused.insert(h.clone(), why);
                }
            }
        }
        let typed = AgentsRegisterResult {
            registered: registered.clone(),
            refused: refused.clone().into_iter().collect(),
            ..Default::default()
        };
        let result = Some(jobparams::value(&typed));
        let named = |hs: &[String]| hs.iter().map(|h| format!("@{h}")).collect::<Vec<_>>().join(", ");
        let why = refused.iter().map(|(h, w)| format!("@{h}: {w}")).collect::<Vec<_>>().join("; ");
        if registered.is_empty() {
            return Outcome { status: "failed", message: cut(why), result };
        }
        let them = if registered.len() == 1 { "it" } else { "them" };
        let mut message = format!("{} registered on {}: a mention wakes {them} here", named(&registered), self.machine);
        if !refused.is_empty() {
            message += &format!(" (not {why})");
        }
        info!("{KIND}: {message}");
        Outcome { status: "done", message: cut(message), result }
    }

    async fn one(&self, job: i64, handle: &str, folder: Option<&str>) -> Result<(), String> {
        if !board_handle(handle) {
            return Err("not a handle".into());
        }
        let folder = folder.filter(|f| !f.is_empty()).ok_or("core named no folder for it")?;
        off_runtime(|| crate::wakes::agent_folder(folder))?;
        let body = json!({"job": job, "machine": self.machine, "folder": folder});
        let raw = serde_json::value::to_raw_value(&body).map_err(|e| e.to_string())?;
        let path = format!("/v1/node/agents/{handle}/registration");
        let reply = self
            .stream
            .call("PUT", &path, &Map::new(), &BTreeMap::new(), Some(&raw))
            .await
            .map_err(|e| format!("the board didn't answer: {e:?}"))?;
        if reply.status >= 300 {
            let v: Value = reply.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
            let said = v["error"]["message"].as_str().or(v["detail"].as_str()).unwrap_or("");
            return Err(format!(
                "the board refused it ({}{})",
                reply.status,
                if said.is_empty() { String::new() } else { format!(": {said}") }
            ));
        }
        Ok(())
    }
}

fn failed(message: String) -> Outcome {
    Outcome { status: "failed", message, result: None }
}

fn cut(s: String) -> String {
    s.chars().take(480).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::Duration;

    fn register(tag: &str) -> (Arc<Register>, PathBuf) {
        let d = std::env::temp_dir().join(format!("mbn-register-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("agents/ok")).unwrap();
        // no stream: a call never gets through
        let stream = Stream::with_wait(Duration::from_millis(20), crate::proto::Offer::default());
        (Register::new("studio".into(), stream), d)
    }

    fn cmd(today: Value) -> Command {
        Command {
            id: 7,
            kind: KIND.into(),
            params: crate::jobs::wire(KIND, &today),
            machine: Some("studio".into()),
            created_at: None,
            created_by: Some("james".into()),
        }
    }

    /// James, thread 649 [12181]: any absolute folder, made if it isn't there; a relative one never reaches core.
    #[tokio::test]
    async fn only_relative_folders_never_reach_core() {
        let (r, d) = register("folders");
        let new = d.join("anywhere/new");
        let got = r
            .perform(&cmd(json!({"handles": ["shipwright", "spark-triage", "../x"],
                                 "folders": {"shipwright": "relative/x", "spark-triage": new}})))
            .await;
        assert_eq!(got.status, "failed");
        let refused = &got.result.as_ref().unwrap()["refused"];
        assert!(refused["shipwright"].as_str().unwrap().contains("isn't an absolute path"), "{refused}");
        // anywhere else: made, then core is asked (no stream here, so it didn't answer)
        assert!(refused["spark-triage"].as_str().unwrap().starts_with("the board didn't answer"), "{refused}");
        assert!(new.is_dir());
        assert_eq!(refused["../x"], "not a handle");
        assert!(got.message.contains("@shipwright: the folder"), "{}", got.message);
        std::fs::remove_dir_all(&d).ok();
    }

    /// The fixture's job, through its message, with its folders here: each one made, then core asked for each.
    #[tokio::test]
    async fn the_fixtures_job() {
        let (r, d) = register("fixture");
        let mut params = crate::jobs::fixture(KIND)["params"].clone();
        for h in ["scene", "loupe"] {
            params["folders"][h] = json!(d.join("agents").join(h));
        }
        let got = r.perform(&cmd(params)).await;
        assert_eq!(got.status, "failed");
        let result = got.result.unwrap();
        for h in ["scene", "loupe"] {
            assert!(d.join("agents").join(h).is_dir());
            assert!(result["refused"][h].as_str().unwrap().starts_with("the board didn't answer"), "{result}");
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[tokio::test]
    async fn a_job_names_its_agents_and_their_folders() {
        let (r, d) = register("names");
        assert_eq!(r.perform(&cmd(json!({}))).await.message, "handles: 1 to 50 agents to register");
        let got = r.perform(&cmd(json!({"handles": ["scout"]}))).await;
        assert_eq!(
            (got.status, got.result.unwrap()["refused"]["scout"].clone()),
            ("failed", json!("core named no folder for it"))
        );
        std::fs::remove_dir_all(&d).ok();
    }
}
