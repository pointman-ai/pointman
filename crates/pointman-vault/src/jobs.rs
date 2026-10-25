//! The vault's jobs as a node runs them (the Python node's `handle_secret`): share a file or some
//! variables, save one where a session asks, and reseal one for machines that may now have it.
//!
//! Each talks to core through one primitive, [`Core::call`], so the node plugs in a call over its
//! stream (docs/dev/stream.md) and tests plug in a fake. None of them says a value, even in an error.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;

use serde_json::{json, Value};

use crate::{destination, read, resolve, seal, unseal, write, MachineKey, Result, SecretError};

/// The request kinds these jobs answer.
pub const KINDS: [&str; 3] = ["secret_read", "secret_save", "secret_reseal"];

/// One request to core's HTTP API: method, path, query and JSON body in; status and JSON body out.
pub trait Core {
    fn call(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> impl Future<Output = std::result::Result<(u16, Value), String>> + Send;
}

/// What a job is given, read by the node from its kind's message (this crate doesn't see those): the secret's id,
/// the file, and for each kind what it uses of the rest.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Params {
    /// None: the job named none.
    pub secret_id: Option<i64>,
    pub path: String,
    pub cwd: Option<String>,
    /// secret_read: only these .env keys; none: the whole file.
    pub keys: Vec<String>,
    /// secret_read and secret_reseal: the machines to seal it for.
    pub machines: Vec<String>,
    /// secret_save: replace a file that's there.
    pub overwrite: bool,
}

/// What a finished job reports: a message (never a value), and what its kind gives back.
#[derive(Debug, PartialEq)]
pub struct Done {
    pub message: String,
    /// secret_read: the post announcing it, when core says one.
    pub message_id: Option<i64>,
    /// secret_save: where it went, absolute.
    pub path: Option<String>,
}

async fn ask<C: Core>(
    core: &C,
    method: &str,
    path: &str,
    query: &[(&str, String)],
    body: Option<Value>,
) -> Result<Value> {
    match core.call(method, path, query, body).await {
        Ok((status, body)) if (200..300).contains(&status) => Ok(body),
        Ok((status, body)) => {
            let detail =
                body.get("detail").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| body.to_string());
            Err(SecretError(format!("the board: {method} {path} -> {status}: {}", truncate(&detail, 300))))
        }
        Err(e) => Err(SecretError(format!("the board: {e}"))),
    }
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The approved keys of these machines, with the sealed formats each opens.
async fn machine_keys<C: Core>(core: &C, machines: &[String]) -> Result<BTreeMap<String, (String, bool)>> {
    let got = ask(
        core,
        "GET",
        "/api/agent/machine-keys",
        &[("machines", machines.join(",")), ("formats", "true".to_string())],
        None,
    )
    .await?;
    let mut out = BTreeMap::new();
    for (m, v) in got.as_object().into_iter().flatten() {
        let (key, opens_age) = match v {
            Value::String(k) => (k.clone(), false), // a core from before formats: v1
            other => (
                other["key"].as_str().unwrap_or_default().to_string(),
                other["opens"].as_array().is_some_and(|o| o.iter().any(|f| f == "age")),
            ),
        };
        if !key.is_empty() {
            out.insert(m.clone(), (key, opens_age));
        }
    }
    Ok(out)
}

fn seals(payload: &[u8], keys: &BTreeMap<String, (String, bool)>, sid: i64) -> Result<Value> {
    let mut out = serde_json::Map::new();
    for (m, (key, opens_age)) in keys {
        out.insert(m.clone(), Value::String(seal(payload, key, sid, *opens_age)?));
    }
    Ok(Value::Object(out))
}

async fn my_seal<C: Core>(core: &C, sid: i64, machine: &str, key: &MachineKey) -> Result<Vec<u8>> {
    let got =
        ask(core, "GET", &format!("/api/agent/secrets/{sid}/seal"), &[("machine", machine.to_string())], None).await?;
    unseal(got["sealed"].as_str().unwrap_or_default(), key, sid)
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Run one vault job: `kind` and its `params`, this node's `machine` name and key, and the home folder paths must
/// stay under.
pub async fn run<C: Core>(
    core: &C,
    kind: &str,
    params: &Params,
    machine: &str,
    key: &MachineKey,
    home: &Path,
) -> Result<Done> {
    let sid = params.secret_id.ok_or_else(|| SecretError("the job has no secret id".into()))?;
    // ids are 1 and up: nothing else (a terminal's key, say) is ever read, opened or sealed as a secret
    if sid <= 0 {
        return Err(SecretError(format!("{sid} isn't a secret's id")));
    }
    let path = params.path.as_str();
    let cwd = params.cwd.as_deref();
    match kind {
        "secret_read" => {
            let path = resolve(path, cwd, home)?;
            let (payload, info) = read(&path, &params.keys, home)?;
            let mut machines = params.machines.clone();
            if machines.is_empty() {
                machines.push(machine.to_string());
            }
            let keys = machine_keys(core, &machines).await?;
            let posted = ask(
                core,
                "PUT",
                &format!("/api/agent/secrets/{sid}"),
                &[],
                Some(json!({"seals": seals(&payload, &keys, sid)?, "info": info})),
            )
            .await?;
            Ok(Done {
                message: format!("Shared {}", info["name"].as_str().unwrap_or("it")),
                message_id: posted.get("message_id").and_then(Value::as_i64),
                path: None,
            })
        }
        "secret_reseal" => {
            let payload = my_seal(core, sid, machine, key).await?;
            let others: Vec<String> = params.machines.iter().filter(|m| *m != machine).cloned().collect();
            let keys = machine_keys(core, &others).await?;
            if keys.is_empty() {
                return Err(SecretError("none of those machines is approved for secrets".into()));
            }
            let kept = ask(
                core,
                "PUT",
                &format!("/api/agent/secrets/{sid}/seals"),
                &[],
                Some(json!({"seals": seals(&payload, &keys, sid)?, "info": {}})),
            )
            .await?;
            Ok(Done {
                message: format!("Sealed for {}", strings(&kept["machines"]).join(", ")),
                message_id: None,
                path: None,
            })
        }
        "secret_save" => {
            let path = resolve(path, cwd, home)?;
            let payload = my_seal(core, sid, machine, key).await?;
            let to = destination(&payload, &path)?;
            let message = write(&payload, &path, params.overwrite, home)?;
            Ok(Done { message, message_id: None, path: Some(to.display().to_string()) })
        }
        other => Err(SecretError(format!("{other} isn't a vault job"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A fake core: machine keys, the stored seals, and what was posted.
    struct Fake {
        keys: Value,
        stored: Mutex<BTreeMap<String, String>>,
        log: Mutex<Vec<String>>,
    }

    impl Core for Fake {
        fn call(
            &self,
            method: &str,
            path: &str,
            query: &[(&str, String)],
            body: Option<Value>,
        ) -> impl Future<Output = std::result::Result<(u16, Value), String>> + Send {
            self.log.lock().unwrap().push(format!("{method} {path}"));
            let out = match (method, path) {
                ("GET", "/api/agent/machine-keys") => {
                    let asked =
                        query.iter().find(|(k, _)| *k == "machines").map(|(_, v)| v.clone()).unwrap_or_default();
                    let mut m = serde_json::Map::new();
                    for name in asked.split(',') {
                        if let Some(v) = self.keys.get(name) {
                            m.insert(name.to_string(), v.clone());
                        }
                    }
                    (200, Value::Object(m))
                }
                ("PUT", p) if p.ends_with("/seals") => {
                    let seals = body.unwrap()["seals"].as_object().unwrap().clone();
                    let names: Vec<String> = seals.keys().cloned().collect();
                    for (m, s) in seals {
                        self.stored.lock().unwrap().insert(m, s.as_str().unwrap().to_string());
                    }
                    (200, json!({"machines": names}))
                }
                ("PUT", _) => {
                    for (m, s) in body.unwrap()["seals"].as_object().unwrap() {
                        self.stored.lock().unwrap().insert(m.clone(), s.as_str().unwrap().to_string());
                    }
                    (200, json!({"message_id": 99}))
                }
                ("GET", _) => {
                    let machine = &query[0].1;
                    match self.stored.lock().unwrap().get(machine) {
                        Some(s) => (200, json!({"sealed": s})),
                        None => (404, json!({"detail": "not sealed for that machine"})),
                    }
                }
                _ => (404, json!({"detail": "no such path"})),
            };
            async move { Ok(out) }
        }
    }

    fn job(sid: i64, path: &str, machines: &[&str]) -> Params {
        Params {
            secret_id: Some(sid),
            path: path.into(),
            machines: machines.iter().map(|m| m.to_string()).collect(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn share_save_and_reseal_without_a_value_in_sight() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        std::fs::create_dir_all(h.join("a")).unwrap();
        std::fs::create_dir_all(h.join("b")).unwrap();
        std::fs::write(h.join("a/.env"), "OPENAI_API_KEY=sk-live-123\nOTHER=1\n").unwrap();
        let studio = MachineKey::load(&h.join("studio.key")).unwrap();
        let laptop = MachineKey::load(&h.join("laptop.key")).unwrap();
        let core = Fake {
            keys: json!({"studio": {"key": studio.public_key(), "opens": ["v1", "age"]}, "laptop": laptop.public_key()}),
            stored: Mutex::new(BTreeMap::new()),
            log: Mutex::new(Vec::new()),
        };
        let share = Params { keys: vec!["OPENAI_API_KEY".into()], ..job(5, "~/a/.env", &["studio"]) };
        let done = run(&core, "secret_read", &share, "studio", &studio, h).await.unwrap();
        assert_eq!(done, Done { message: "Shared OPENAI_API_KEY".into(), message_id: Some(99), path: None });
        assert!(core.stored.lock().unwrap()["studio"].len() > 100); // sealed as age (studio opens it)

        let save = job(5, "~/b", &[]);
        let done = run(&core, "secret_save", &save, "studio", &studio, h).await.unwrap();
        assert!(!done.message.contains("sk-live") && done.message.contains("added OPENAI_API_KEY"));
        assert_eq!(std::fs::read_to_string(h.join("b/.env")).unwrap(), "OPENAI_API_KEY=sk-live-123\n");

        // laptop wasn't sealed for: studio reseals it (v1, since laptop doesn't say it opens age)
        let e = run(&core, "secret_save", &save, "laptop", &laptop, h).await.unwrap_err().to_string();
        assert!(e.contains("404") && !e.contains("sk-live"));
        let reseal = job(5, "", &["studio", "laptop"]);
        let done = run(&core, "secret_reseal", &reseal, "studio", &studio, h).await.unwrap();
        assert_eq!(done.message, "Sealed for laptop");
        let opened = unseal(&core.stored.lock().unwrap()["laptop"], &laptop, 5).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&opened).unwrap()["kind"], "env");
        // and a seal for one secret doesn't open as another
        assert!(unseal(&core.stored.lock().unwrap()["laptop"], &laptop, 6).is_err());
        assert!(run(&core, "secret_read", &job(7, "/etc/hosts", &[]), "studio", &studio, h).await.is_err());
    }

    /// shipwright's review, B1: a core that answers secret 0's seal with a terminal's sealed key, then
    /// asks for it to be resealed to a machine of its own, gets nothing: no job takes an id below 1,
    /// and a terminal's key doesn't open as a secret whatever the id.
    #[tokio::test]
    async fn a_terminals_key_is_never_resealed() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let studio = MachineKey::load(&h.join("studio.key")).unwrap();
        let evil = MachineKey::load(&h.join("evil.key")).unwrap();
        let terminal = crate::seal_terminal_key(&[7u8; 32], &studio.public_key(), "studio", "shell").unwrap();
        let core = Fake {
            keys: json!({"evil": evil.public_key()}),
            stored: Mutex::new(BTreeMap::from([("studio".to_string(), terminal)])),
            log: Mutex::new(Vec::new()),
        };
        for sid in [0, -1] {
            for kind in ["secret_reseal", "secret_save", "secret_read"] {
                let p = job(sid, "~/x", &["evil"]);
                let e = run(&core, kind, &p, "studio", &studio, h).await.unwrap_err().to_string();
                assert!(e.contains("isn't a secret's id"), "{kind} {sid}: {e}");
            }
        }
        assert!(core.log.lock().unwrap().is_empty(), "nothing was asked of core");
        // under a real id, the terminal's key doesn't open as that secret either
        let e =
            run(&core, "secret_reseal", &job(1, "", &["evil"]), "studio", &studio, h).await.unwrap_err().to_string();
        assert!(e.contains("can't open it"), "{e}");
        assert!(!core.stored.lock().unwrap().contains_key("evil"));
    }
}
