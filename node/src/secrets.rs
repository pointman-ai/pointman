//! The vault's jobs (`secret_read`, `secret_save`, `secret_reseal`): share a file or some `.env`
//! variables, save one where a session asks, reseal one for machines that may now have it. The work
//! is pointman-vault's (`crates/pointman-vault`, the same formats and files as the Python node's); this plugs it
//! into the stream and runs it where blocking is fine.
//!
//! This machine's key is the Python node's own file (`<state>/secret.key`), so both open the same
//! seals. Its public half goes to core once (`PUT /v1/node/agent/machine-key`), and a person approves it
//! by its fingerprint. Nothing here logs or reports a value: pointman-vault's messages and errors never
//! hold one, and the key itself is never logged.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use pointman_vault::jobs::{self, Done};
use pointman_vault::MachineKey;
use serde_json::{json, value::to_raw_value, Map, Value};
use tracing::{info, warn};

use crate::config;
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::stream::Stream;
use crate::types::pointman::v1::{
    MachineRef, PostRef, SecretReadParams, SecretReadResult, SecretResealParams, SecretResealResult, SecretSaveParams,
    SecretSaveResult,
};

/// True for the kinds the vault does.
pub fn is_secret_kind(kind: &str) -> bool {
    jobs::KINDS.contains(&kind)
}

/// The number core gives an id (sec_412 is 412); none for one that has none.
fn number(id: &str) -> Option<i64> {
    id.rsplit_once('_').and_then(|(_, n)| n.parse().ok())
}

/// A vault job's params, read through its kind's message, as pointman-vault takes them.
fn vault_params(kind: &str, params: &Value) -> Result<jobs::Params, String> {
    let machines = |m: Vec<MachineRef>| -> Vec<String> { m.into_iter().map(|m| m.name).collect() };
    Ok(match kind {
        "secret_read" => {
            let p: SecretReadParams = jobparams::params(params)?;
            jobs::Params {
                secret_id: number(&p.secret_version.id),
                path: p.path,
                cwd: p.cwd,
                keys: p.keys,
                machines: machines(p.machines),
                overwrite: false,
            }
        }
        "secret_save" => {
            let p: SecretSaveParams = jobparams::params(params)?;
            jobs::Params {
                secret_id: number(&p.secret_version.id),
                path: p.path,
                cwd: p.cwd,
                overwrite: p.overwrite.unwrap_or(false),
                ..Default::default()
            }
        }
        "secret_reseal" => {
            let p: SecretResealParams = jobparams::params(params)?;
            jobs::Params { secret_id: number(&p.secret_version.id), machines: machines(p.machines), ..Default::default() }
        }
        other => return Err(format!("{other} isn't a vault job")),
    })
}

/// What a vault job gives back, as its kind's message.
fn vault_result(kind: &str, done: &Done) -> Value {
    match kind {
        "secret_read" => jobparams::value(&SecretReadResult {
            post: done.message_id.map(|n| PostRef { id: format!("post_{n}"), ..Default::default() }).into(),
            ..Default::default()
        }),
        "secret_save" => {
            jobparams::value(&SecretSaveResult { path: done.path.clone().unwrap_or_default(), ..Default::default() })
        }
        _ => jobparams::value(&SecretResealResult::default()),
    }
}

/// `$POINTMAN_AGENT_STATE/secret.key` (or `MB_`), else where the Python node keeps it (config.py's STATE_DIR):
/// `~/Library/Application Support/message-board/agent` on a Mac, `~/.local/state/message-board/agent`
/// elsewhere.
pub fn default_key_file() -> PathBuf {
    let state = config::env("AGENT_STATE").map(|p| config::expand(Path::new(&p))).unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            config::home().join("Library/Application Support/message-board/agent")
        } else {
            config::home().join(".local/state/message-board/agent")
        }
    });
    state.join("secret.key")
}

/// The vault's side of the node: where the key is, whose machine this is, and the home folder the
/// paths it reads and writes must stay under.
pub struct Vault {
    key_file: PathBuf,
    machine: String,
    home: PathBuf,
    key: OnceLock<Arc<MachineKey>>,
    announced: AtomicBool,
}

impl Vault {
    pub fn new(key_file: PathBuf, machine: String, home: PathBuf) -> Arc<Self> {
        Arc::new(Vault { key_file, machine, home, key: OnceLock::new(), announced: AtomicBool::new(false) })
    }

    /// This machine's key, read (or made, owner-only) the first time it's needed.
    pub fn key(&self) -> Result<Arc<MachineKey>, String> {
        if let Some(k) = self.key.get() {
            return Ok(k.clone());
        }
        let k = Arc::new(MachineKey::load(&self.key_file).map_err(|e| e.to_string())?);
        Ok(self.key.get_or_init(|| k).clone())
    }

    /// Sends this machine's public key to core, once (as the Python node's `setup_secrets` does on
    /// start), trying again until core answers; logs its fingerprint and whether it's approved.
    pub fn announce(self: &Arc<Self>, stream: Arc<Stream>) {
        if self.announced.swap(true, Ordering::SeqCst) {
            return;
        }
        let vault = self.clone();
        tokio::spawn(async move {
            let key = match vault.key() {
                Ok(k) => k,
                Err(e) => {
                    warn!("secrets: this machine's key: {e}");
                    return;
                }
            };
            let public = key.public_key();
            let fp = pointman_vault::fingerprint(&public).unwrap_or_else(|_| "?".into());
            info!("secrets: this machine's key {fp} (from {})", vault.key_file.display());
            let body = json!({"machine": vault.machine, "public_key": public, "opens": pointman_vault::opens()});
            let body = to_raw_value(&body).expect("always encodes");
            for attempt in 0u32..40 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_secs(1u64 << (attempt - 1).min(5)).min(Duration::from_secs(30)))
                        .await;
                }
                match stream.call("PUT", "/v1/node/agent/machine-key", &Map::new(), &BTreeMap::new(), Some(&body)).await
                {
                    Ok(r) if (200..300).contains(&r.status) => {
                        let out: Value = r.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or_default();
                        if out["status"] == "approved" {
                            info!("secrets: this machine's key {fp} is approved");
                        } else {
                            warn!(
                                "secrets: this machine's key {fp} is waiting for approval: in the app (Settings → \
                                 Machines) or `mb machine approve \"{}\" --fingerprint {fp}`",
                                vault.machine
                            );
                        }
                        return;
                    }
                    Ok(r) if r.status < 500 => {
                        warn!("secrets: core refused this machine's key ({})", r.status);
                        return;
                    }
                    Ok(r) => warn!("secrets: sending this machine's key: core answered {}", r.status),
                    Err(e) => warn!("secrets: sending this machine's key: {e}"),
                }
            }
        });
    }

    /// Does one vault job. It reads and writes files and may run `git check-ignore`, so the whole
    /// job runs on a blocking thread; its calls to core still go over the stream, whose connection
    /// the runtime's own thread keeps driving.
    pub async fn run(self: &Arc<Self>, stream: &Arc<Stream>, cmd: &Command) -> Outcome {
        let params = match vault_params(&cmd.kind, &cmd.params) {
            Ok(p) => p,
            Err(e) => return Outcome { status: "failed", message: e, result: None },
        };
        let vault = self.clone();
        let core = StreamCore(stream.clone());
        let kind = cmd.kind.clone();
        let handle = tokio::runtime::Handle::current();
        let job = tokio::task::spawn_blocking(move || -> Result<Done, String> {
            let key = vault.key()?;
            handle
                .block_on(jobs::run(&core, &kind, &params, &vault.machine, &key, &vault.home))
                .map_err(|e| e.to_string())
        });
        match job.await {
            Ok(Ok(done)) => {
                Outcome { status: "done", result: Some(vault_result(&cmd.kind, &done)), message: done.message }
            }
            Ok(Err(e)) => Outcome { status: "failed", message: e, result: None },
            // a panic's text could hold part of a secret: say only that it failed
            Err(_) => Outcome {
                status: "failed",
                message: "couldn't handle the secret (the node's log has why)".into(),
                result: None,
            },
        }
    }
}

/// pointman-vault's one way to reach core: a call on the stream.
struct StreamCore(Arc<Stream>);

impl jobs::Core for StreamCore {
    fn call(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> impl Future<Output = Result<(u16, Value), String>> + Send {
        let stream = self.0.clone();
        let (method, path) = (method.to_string(), path.to_string());
        let query: Map<String, Value> = query.iter().map(|(k, v)| (k.to_string(), Value::String(v.clone()))).collect();
        async move {
            let body = match body {
                Some(b) => Some(to_raw_value(&b).map_err(|e| e.to_string())?),
                None => None,
            };
            let reply = stream
                .call(&method, &path, &query, &BTreeMap::new(), body.as_deref())
                .await
                .map_err(|e| e.message().to_string())?;
            let body = match reply.body {
                Some(b) => serde_json::from_str(b.get()).unwrap_or(Value::Null),
                None => Value::Null,
            };
            Ok((reply.status, body))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_and_key_file() {
        assert!(is_secret_kind("secret_save") && is_secret_kind("secret_read") && is_secret_kind("secret_reseal"));
        assert!(!is_secret_kind("node_ping"));
        assert!(default_key_file().ends_with("message-board/agent/secret.key"));
    }

    fn fixture(kind: &str) -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../proto/fixtures/jobs/{kind}.json"));
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Each kind's job as core sends it, read through its message into what pointman-vault takes; what it gives
    /// back, as today's JSON.
    #[test]
    fn the_fixtures_as_the_vault_takes_them() {
        let read = vault_params("secret_read", &crate::jobs::fixture_params("secret_read")).unwrap();
        let want = jobs::Params {
            secret_id: Some(412),
            path: ".env".into(),
            cwd: Some("/Users/james/agents/scene".into()),
            keys: vec!["OPENAI_API_KEY".into(), "ANTHROPIC_API_KEY".into()],
            machines: vec!["mac-m4".into(), "studio".into()],
            overwrite: false,
        };
        assert_eq!(read, want);
        let save = vault_params("secret_save", &crate::jobs::fixture_params("secret_save")).unwrap();
        let want = jobs::Params { secret_id: Some(413), path: "~/agents/scene/.env".into(), ..Default::default() };
        assert_eq!(save, want);
        let reseal = vault_params("secret_reseal", &crate::jobs::fixture_params("secret_reseal")).unwrap();
        let want = jobs::Params { secret_id: Some(414), machines: vec!["nixos".into()], ..Default::default() };
        assert_eq!(reseal, want);

        let done = |message_id, path: Option<&str>| Done {
            message: "Shared".into(),
            message_id,
            path: path.map(str::to_string),
        };
        assert_eq!(vault_result("secret_read", &done(Some(19846), None)), fixture("secret_read")["result"]);
        assert_eq!(vault_result("secret_read", &done(None, None)), json!({}));
        let saved = done(None, Some("/Users/james/agents/scene/.env"));
        assert_eq!(vault_result("secret_save", &saved), fixture("secret_save")["result"]);
        assert_eq!(vault_result("secret_reseal", &done(None, None)), fixture("secret_reseal")["result"]);
    }

    #[test]
    fn a_job_without_a_secret_or_of_the_wrong_shape() {
        // no id: the vault says so; an id that isn't a number (0, -1) reaches its check below 1
        let wire = |kind: &str, today: Value| vault_params(kind, &crate::jobs::wire(kind, &today));
        assert_eq!(wire("secret_save", json!({"path": "~/x"})).unwrap().secret_id, None);
        assert_eq!(wire("secret_save", json!({"secret_id": 0, "path": "~/x"})).unwrap().secret_id, Some(0));
        assert_eq!(wire("secret_reseal", json!({"secret_id": -1})).unwrap().secret_id, Some(-1));
        let e = vault_params("secret_read", &json!({"secretId": {"id": "sec_5"}, "path": "a", "keys": "OPENAI_API_KEY"}));
        assert!(e.unwrap_err().starts_with("SecretReadParams: "));
    }

    #[cfg(unix)]
    #[test]
    fn the_key_is_made_once_owner_only_and_kept() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("pointman-node-vault-{}-{nanos}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        let file = dir.join("state/secret.key");
        let v = Vault::new(file.clone(), "studio".into(), dir.clone());
        let a = v.key().unwrap().public_key();
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(v.key().unwrap().public_key(), a);
        // another process (the Python node, or this one restarted) reads the same key
        let again = Vault::new(file, "studio".into(), dir.clone());
        assert_eq!(again.key().unwrap().public_key(), a);
        std::fs::remove_dir_all(dir).ok();
    }
}
