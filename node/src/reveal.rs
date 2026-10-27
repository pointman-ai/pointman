//! A secret shown to a person once (James, thread 7431 [13773]: "if a user clicks on the hidden item that can
//! actually send a request to core for the value"; loupe's shape in [13774], [13784]). A tap on a hidden
//! `pointman://secret/NAME` signs `secret.reveal {name, to}` on the person's device, `to` being a one-time X25519
//! key only that device holds. Core sends the job to a machine that holds the secret's seal, with that seal
//! (`sealed`, `secret`) and `signed`. This node:
//!
//! 1. checks the signature as it checks `permission.add` (signed.rs): a device pinned here or joined, this
//!    workspace, the time, the nonce once. A reveal may leave `machine` out, since the device can't know which
//!    machine core picks;
//! 2. opens its seal of the secret with this machine's key;
//! 3. seals what it holds to `to` (pointman-vault's `seal_reveal`, bound to the name and the signed nonce) and
//!    answers `{sealed}`, which core passes on and can't open.
//!
//! The value is never logged, reported or kept.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};
use tracing::{info, warn};
use zeroize::Zeroizing;

use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::secrets::Vault;
use crate::signed::{self, Here, Nonces};
use crate::types::pointman::v1::{SecretRevealParams, SecretRevealResult};
use crate::wakes::Allow;

/// The job kind.
pub const KIND: &str = "secret.reveal";

pub fn is_reveal_kind(kind: &str) -> bool {
    kind == KIND
}

pub struct Options {
    pub allow_file: PathBuf,
    /// This machine's name, as jobs name it.
    pub machine: String,
    pub vault: Arc<Vault>,
    /// Signed requests' nonces, shared with terminals, answers and permission rules.
    pub nonces: Arc<Nonces>,
    /// The devices that joined the network (joined.rs).
    pub joined: Arc<crate::joined::Joined>,
}

pub struct Reveals {
    opts: Options,
}

impl Reveals {
    pub fn new(opts: Options) -> Arc<Reveals> {
        Arc::new(Reveals { opts })
    }

    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let p = match jobparams::params::<SecretRevealParams>(&cmd.params) {
            Ok(p) => p,
            Err(why) => {
                warn!("{KIND} refused: {why}");
                return Outcome { status: "failed", message: why, result: None };
            }
        };
        // the signature as the device wrote it: {device, payload, signature}
        let signed = p.signed.as_option().map(jobparams::value);
        let allow = Allow::load(&self.opts.allow_file);
        // the devices a signature may come from: pinned here, and the signer if it joined
        let devices = match (&signed, &allow) {
            (Some(signed), Ok(allow)) => self.opts.joined.devices(signed, allow).await,
            (_, Ok(allow)) => allow.devices.clone(),
            _ => vec![],
        };
        let workspace = allow.ok().and_then(|a| a.workspace);
        match self.reveal(cmd, &p, signed.as_ref(), &devices, workspace.as_deref()) {
            Ok((message, result)) => Outcome { status: "done", message, result: Some(jobparams::value(&result)) },
            Err(why) => {
                warn!("{KIND} refused: {why}");
                Outcome { status: "failed", message: why, result: None }
            }
        }
    }

    fn reveal(
        &self,
        cmd: &Command,
        p: &SecretRevealParams,
        signed: Option<&Value>,
        devices: &[signed::Device],
        workspace: Option<&str>,
    ) -> Result<(String, SecretRevealResult), String> {
        let m = &self.opts.machine;
        if let Some(other) = cmd.machine.as_deref().filter(|x| x != m) {
            return Err(format!("this is for machine {other}; this node is on {m}"));
        }
        let name = Some(p.secret.name.as_str()).filter(|n| !n.is_empty()).ok_or("the job names no secret")?;
        let signed = signed.ok_or_else(|| format!("showing a secret has to be signed by a device {m} trusts"))?;
        let here = Here { machine: m, workspace, devices };
        let v = signed::verify_any_machine(signed, KIND, &here, &self.opts.nonces)?;
        v.matches(&[("name", json!(name))])?;
        let to = v.payload.get("to").and_then(Value::as_str).ok_or("what was signed has no key to seal it to (to)")?;
        let nonce = v.payload.get("nonce").and_then(Value::as_str).unwrap_or_default();
        let id = secret_id(&p.secret_version.id).ok_or("the job names no version of the secret (secret)")?;
        let sealed = p.sealed.as_deref().filter(|s| !s.is_empty());
        let sealed = sealed.ok_or("the job has no seal of the secret for this machine")?;
        let key = self.opts.vault.key()?;
        let payload = Zeroizing::new(pointman_vault::unseal(sealed, &key, id).map_err(|e| e.to_string())?);
        let out = pointman_vault::seal_reveal(&payload, to, name, nonce).map_err(|e| e.to_string())?;
        let by = &v.device;
        info!("{name} shown on {} ({}), sealed to its one-time key", by.name, by.fingerprint);
        let result = SecretRevealResult { sealed: out, device: by.fingerprint.clone(), ..Default::default() };
        Ok((format!("{name} sealed for {} on {m}", by.name), result))
    }
}

/// A version's id as core sends it (`sec_412`, or 412: the typed message has it as `sec_412`).
fn secret_id(id: &str) -> Option<i64> {
    id.rsplit('_').next()?.parse().ok().filter(|n| *n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signed::tests::{device, sign};

    const VALUE: &str = "glc_shown-once-0123";

    struct Fixture {
        dir: PathBuf,
        reveals: Arc<Reveals>,
        machine_key: Arc<pointman_vault::MachineKey>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// This node, on `studio`, with `pinned` pinned for ws_1.
    fn fixture(tag: &str, pinned: &[signed::Device]) -> Fixture {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("pointman-reveal-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let allow = dir.join("node-allow.toml");
        for d in pinned {
            crate::wakes::pin_device(&allow, d.clone(), "ws_1").unwrap();
        }
        let vault = Vault::new(dir.join("secret.key"), "studio".into(), dir.clone());
        let machine_key = vault.key().unwrap();
        let reveals = Reveals::new(Options {
            allow_file: allow,
            machine: "studio".into(),
            vault,
            nonces: Arc::new(Nonces::default()),
            joined: crate::joined::Joined::none(),
        });
        Fixture { dir, reveals, machine_key }
    }

    fn now() -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
    }

    /// The device's one-time key, and what it signs to see `name`.
    fn asked(name: &str, nonce: u8, to: &pointman_vault::MachineKey) -> Value {
        json!({"op": KIND, "ws": "ws_1", "ts": now(), "nonce": format!("{nonce:032x}"), "name": name,
               "to": to.public_key()})
    }

    fn job(id: i64, name: &str, sealed: &str, signed: Value) -> Command {
        Command {
            id,
            kind: KIND.into(),
            params: crate::jobs::wire(
                KIND,
                &json!({"name": name, "secret": "sec_412", "version": 3, "sealed": sealed, "signed": signed}),
            ),
            machine: Some("studio".into()),
            created_at: None,
            created_by: None,
        }
    }

    fn env(name: &str) -> Vec<u8> {
        format!(r#"{{"kind":"env","vars":{{"{name}":"{VALUE}"}}}}"#).into_bytes()
    }

    #[tokio::test]
    async fn a_pinned_device_sees_it_sealed_to_its_key_once() {
        let (sk, d) = device(21);
        let f = fixture("good", &[d.clone()]);
        let sealed = pointman_vault::seal(&env("GRAFANA_API_KEY"), &f.machine_key.public_key(), 412, true).unwrap();
        let one_time = pointman_vault::MachineKey::from_bytes([9; 32]);
        let payload = asked("GRAFANA_API_KEY", 1, &one_time);
        let out = f.reveals.perform(&job(1, "GRAFANA_API_KEY", &sealed, sign(&sk, &d.fingerprint, &payload))).await;
        assert_eq!(out.status, "done", "{}", out.message);
        assert!(!out.message.contains(VALUE));
        let result = out.result.unwrap();
        assert_eq!(result["device"], json!(d.fingerprint));
        assert!(!result.to_string().contains(VALUE), "core gets it sealed, never the value");
        let opened = pointman_vault::open_reveal(
            result["sealed"].as_str().unwrap(),
            &one_time,
            "GRAFANA_API_KEY",
            payload["nonce"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(opened, env("GRAFANA_API_KEY"), "the payload as the vault holds it");
        // the same signature again: its nonce was used
        let again = f.reveals.perform(&job(2, "GRAFANA_API_KEY", &sealed, sign(&sk, &d.fingerprint, &payload))).await;
        assert_eq!(again.status, "failed");
        assert!(again.message.contains("used before"), "{}", again.message);
        assert!(again.result.is_none());
    }

    #[tokio::test]
    async fn refuses_unpinned_devices_other_secrets_and_bad_jobs() {
        let (sk, d) = device(22);
        let (other_sk, other) = device(23);
        let f = fixture("bad", &[d.clone()]);
        let sealed = pointman_vault::seal(&env("K"), &f.machine_key.public_key(), 412, false).unwrap();
        let to = pointman_vault::MachineKey::from_bytes([8; 32]);
        let refused = |out: Outcome| {
            assert_eq!(out.status, "failed");
            assert!(out.result.is_none() && !out.message.contains(VALUE));
            out.message
        };
        // a device that isn't pinned here, even with a good signature
        let signed = sign(&other_sk, &other.fingerprint, &asked("K", 1, &to));
        assert!(refused(f.reveals.perform(&job(1, "K", &sealed, signed)).await).contains("hasn't joined"));
        // signed for another secret than the job's
        let signed = sign(&sk, &d.fingerprint, &asked("OTHER", 2, &to));
        assert!(refused(f.reveals.perform(&job(2, "K", &sealed, signed)).await).contains("(name)"));
        // signed as something else
        let mut p = asked("K", 3, &to);
        p["op"] = json!("permission.add");
        let signed = sign(&sk, &d.fingerprint, &p);
        assert!(refused(f.reveals.perform(&job(3, "K", &sealed, signed)).await).contains("isn't a secret.reveal"));
        // for another machine
        let mut p = asked("K", 4, &to);
        p["machine"] = json!("laptop");
        let signed = sign(&sk, &d.fingerprint, &p);
        assert!(refused(f.reveals.perform(&job(4, "K", &sealed, signed)).await).contains("another machine"));
        // unsigned
        assert!(refused(f.reveals.perform(&job(5, "K", &sealed, Value::Null)).await).contains("has to be signed"));
        // a seal this machine's key can't open, or another version's
        let theirs = pointman_vault::MachineKey::from_bytes([7; 32]);
        let not_ours = pointman_vault::seal(&env("K"), &theirs.public_key(), 412, false).unwrap();
        let signed = sign(&sk, &d.fingerprint, &asked("K", 6, &to));
        assert!(refused(f.reveals.perform(&job(6, "K", &not_ours, signed)).await).contains("can't open"));
        let other_version = pointman_vault::seal(&env("K"), &f.machine_key.public_key(), 411, false).unwrap();
        let signed = sign(&sk, &d.fingerprint, &asked("K", 7, &to));
        assert!(!refused(f.reveals.perform(&job(7, "K", &other_version, signed)).await).is_empty());
        // no key to seal to
        let mut p = asked("K", 8, &to);
        p.as_object_mut().unwrap().remove("to");
        let signed = sign(&sk, &d.fingerprint, &p);
        assert!(refused(f.reveals.perform(&job(8, "K", &sealed, signed)).await).contains("(to)"));
        // a job for another machine
        let mut j = job(9, "K", &sealed, sign(&sk, &d.fingerprint, &asked("K", 9, &to)));
        j.machine = Some("laptop".into());
        assert!(refused(f.reveals.perform(&j).await).contains("this node is on studio"));
    }

    #[test]
    fn secret_ids_as_core_sends_them() {
        // through the job's message, as perform reads them
        let secret_id = |v: &str| {
            secret_id(&jobparams::params::<SecretRevealParams>(&json!({"secretVersion": {"id": v}})).unwrap().secret_version.id)
        };
        assert_eq!(secret_id("sec_412"), Some(412));
        assert_eq!(secret_id("sec_0"), None);
        assert_eq!(secret_id("sec_x"), None);
        assert_eq!(secret_id(""), None);
    }

    /// The fixture's job (core's, as the apps sign it) reaches the signature check: its fields read through
    /// SecretRevealParams, its signature passed on as the device wrote it.
    #[tokio::test]
    async fn the_fixtures_job_is_read_to_its_signature() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../proto/fixtures/jobs/secret.reveal.json");
        let job: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let p: SecretRevealParams = jobparams::params(&crate::jobs::fixture_params(KIND)).unwrap();
        assert_eq!((p.secret.name.as_str(), secret_id(&p.secret_version.id), p.version), ("openai_key", Some(415), Some(3)));
        assert_eq!(jobparams::value(p.signed.as_option().unwrap()), job["params"]["signed"]);
        let (_, d) = device(24);
        let f = fixture("fixture", &[d]);
        let cmd = Command {
            id: 1,
            kind: KIND.into(),
            params: crate::jobs::fixture_params(KIND),
            machine: None,
            created_at: None,
            created_by: None,
        };
        let out = f.reveals.perform(&cmd).await;
        assert_eq!(out.status, "failed");
        assert!(
            out.message.contains("1A2B-3C4D-5E6F-7A8B") && out.message.contains("hasn't joined"),
            "{}",
            out.message
        );
        // the result as today's JSON
        let r = SecretRevealResult {
            sealed: "cmV2ZWFsZWQtZm9yLXRoZS1hcHA=".into(),
            device: "1A2B-3C4D-5E6F-7A8B".into(),
            ..Default::default()
        };
        assert_eq!(jobparams::value(&r), job["result"]);
        // params of the wrong type fail the job, saying which
        let bad = Command { params: json!({"secret": 7}), ..cmd };
        let out = f.reveals.perform(&bad).await;
        assert_eq!(out.status, "failed");
        assert!(out.message.starts_with("SecretRevealParams: "), "{}", out.message);
    }
}
