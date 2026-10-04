//! The vault's jobs (`secret_read`, `secret_save`, `secret_reseal`): share a file or some `.env`
//! variables, save one where a session asks, reseal one for machines that may now have it. The work
//! is mb-vault's (`crates/mb-vault`, the same formats and files as the Python node's); this plugs it
//! into the stream and runs it where blocking is fine.
//!
//! This machine's key is the Python node's own file (`<state>/secret.key`), so both open the same
//! seals. Its public half goes to core once (`PUT /v1/node/agent/machine-key`), and a person approves it
//! by its fingerprint. Nothing here logs or reports a value: mb-vault's messages and errors never
//! hold one, and the key itself is never logged.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use mb_vault::jobs::{self, Done};
use mb_vault::MachineKey;
use serde_json::{json, value::to_raw_value, Map, Value};
use tracing::{info, warn};

use crate::config;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::stream::Stream;

/// True for the kinds the vault does.
pub fn is_secret_kind(kind: &str) -> bool {
    jobs::KINDS.contains(&kind)
}

/// `$MB_AGENT_STATE/secret.key`, else where the Python node keeps it (config.py's STATE_DIR):
/// `~/Library/Application Support/message-board/agent` on a Mac, `~/.local/state/message-board/agent`
/// elsewhere.
pub fn default_key_file() -> PathBuf {
    let state = std::env::var_os("MB_AGENT_STATE")
        .or_else(|| std::env::var_os("DAILIES_AGENT_STATE"))
        .map(|p| config::expand(Path::new(&p)))
        .unwrap_or_else(|| {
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
            let fp = mb_vault::fingerprint(&public).unwrap_or_else(|_| "?".into());
            info!("secrets: this machine's key {fp} (from {})", vault.key_file.display());
            let body = json!({"machine": vault.machine, "public_key": public, "opens": mb_vault::opens()});
            let body = to_raw_value(&body).expect("always encodes");
            for attempt in 0u32..40 {
                if attempt > 0 {
                    tokio::time::sleep(Duration::from_secs(1u64 << (attempt - 1).min(5)).min(Duration::from_secs(30)))
                        .await;
                }
                match stream.call("PUT", "/v1/node/agent/machine-key", &Map::new(), &BTreeMap::new(), Some(&body)).await {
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
        let vault = self.clone();
        let core = StreamCore(stream.clone());
        let (kind, params) = (cmd.kind.clone(), cmd.params.clone());
        let handle = tokio::runtime::Handle::current();
        let job = tokio::task::spawn_blocking(move || -> Result<Done, String> {
            let key = vault.key()?;
            handle
                .block_on(jobs::run(&core, &kind, &params, &vault.machine, &key, &vault.home))
                .map_err(|e| e.to_string())
        });
        match job.await {
            Ok(Ok(done)) => Outcome { status: "done", message: done.message, result: Some(done.result) },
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

/// mb-vault's one way to reach core: a call on the stream.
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

    #[test]
    fn the_key_is_made_once_owner_only_and_kept() {
        use std::os::unix::fs::PermissionsExt;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("mb-node-vault-{}-{nanos}", std::process::id()));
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
