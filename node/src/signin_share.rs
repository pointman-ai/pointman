//! A harness's sign-in, shared by every machine it's on (AGC-93; James, thread 73497 [75335]: "the sign in should be
//! shared across all nodes"). Before a wake of a harness whose manifest names `[harness.sign_in] files`, the node
//! compares each file in the machine's home with the vault's `<harness>.signin` (its `n`th file: `.signin.<n>`):
//!
//! - signed in here since it last looked (the file's sign-in changed), it stores the file as the next version,
//!   sealed to every machine the harness is on (core's POST /v1/node/signins);
//! - signed in on another machine (the vault's version is newer), it writes that version into the machine's home,
//!   owner-only, through a temp file and a rename, so a running harness never reads half a file;
//! - the same sign-in on both, it only notes so (the stop-gap copy a helper wrote; an access token refreshed).
//!
//! What counts as the sign-in is the manifest's `key`, a dotted JSON field (agy: `token.refresh_token`), so a token
//! refreshed every hour stores nothing; with none, any change does. Nothing here logs or posts a value: only
//! hashes of the key are kept, in `<state>/signins/<item>.json`.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tracing::{info, warn};

use crate::secrets::Vault;
use crate::stream::Stream;

/// What this machine last stored or wrote of one item: the vault's version, and its sign-in's hash.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub version: i64,
    pub key: String,
}

/// What to do with one sign-in file.
#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    /// The vault has none, or this machine's sign-in is newer: store it as the next version.
    Store,
    /// Another machine's sign-in is newer, or this one has none: write the vault's into the machine's home.
    Write,
    /// The same sign-in: remember the vault's version.
    Note,
}

/// The sign-in in a file: its `key` field (dotted), else the whole file, hashed.
pub fn key_of(text: &str, key: Option<&str>) -> String {
    let field = key.and_then(|k| {
        let v: Value = serde_json::from_str(text).ok()?;
        k.split('.').try_fold(v, |v, part| v.get(part).cloned()).and_then(|v| v.as_str().map(str::to_string))
    });
    let mut h = Sha256::new();
    h.update(field.as_deref().unwrap_or(text).as_bytes());
    format!("{:x}", h.finalize())
}

/// `local`: this machine's sign-in's hash, if it has the file; `vault`: the newest version and its sign-in's hash;
/// `seen`: what this machine last stored or wrote. A sign-in changed on both sides goes with this machine's: the
/// person signing in here is the latest thing to happen to it. One the vault no longer has (revoked) is stored again
/// only once it's a new sign-in, and core refuses even that while its owner's revoke stands.
pub fn decide(local: Option<&str>, vault: Option<(i64, &str)>, seen: Option<&Seen>) -> Option<Step> {
    match (local, vault) {
        (None, None) => None,
        // gone from the vault with the sign-in this machine last saw there: revoked, and the no holds here too
        (Some(l), None) => (seen.is_none_or(|s| s.key != l)).then_some(Step::Store),
        (None, Some(_)) => Some(Step::Write),
        (Some(l), Some((v, k))) if l == k => {
            (seen.map(|s| (s.version, s.key.as_str())) != Some((v, k))).then_some(Step::Note)
        }
        (Some(l), Some((v, _))) => {
            let changed_here = seen.is_none_or(|s| s.key != l);
            let newer_there = seen.is_none_or(|s| v > s.version);
            Some(if changed_here || !newer_there { Step::Store } else { Step::Write })
        }
    }
}

/// The vault item for a harness's `n`th sign-in file, as core names it.
pub fn item(harness: &str, n: usize) -> String {
    if n == 0 {
        format!("{harness}.signin")
    } else {
        format!("{harness}.signin.{n}")
    }
}

fn seen_file(state: &Path, item: &str) -> PathBuf {
    state.join("signins").join(format!("{item}.json"))
}

fn load(state: &Path, item: &str) -> Option<Seen> {
    serde_json::from_slice(&std::fs::read(seen_file(state, item)).ok()?).ok()
}

fn save(state: &Path, item: &str, seen: &Seen) -> Result<(), String> {
    let text = serde_json::to_string(seen).map_err(|e| e.to_string())?;
    replace(&seen_file(state, item), &text)
}

/// The file whole or not at all, owner-only: a temp file beside it, then a rename.
#[cfg(unix)]
pub fn replace(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let parent = path.parent().ok_or("no folder")?;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent).map_err(|e| e.to_string())?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("f"),
        std::process::id()
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Windows: owner-only files aren't there yet (MB-361).
#[cfg(windows)]
pub fn replace(path: &Path, _text: &str) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())).to_string())
}

/// One call to core, its status and JSON answer.
async fn core(
    stream: &Stream,
    method: &str,
    path: &str,
    query: Map<String, Value>,
    body: Option<Value>,
) -> Result<(u16, Value), String> {
    let raw = body.map(|b| serde_json::value::to_raw_value(&b)).transpose().map_err(|e| e.to_string())?;
    let r = stream
        .call(method, path, &query, &Default::default(), raw.as_deref())
        .await
        .map_err(|e| format!("{method} {path}: {e:?}"))?;
    let v = r.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
    Ok((r.status, v))
}

/// Each of a harness's sign-in files, in step with the vault. Never fails a wake: what goes wrong is logged, and
/// the run goes ahead with what the machine has.
#[allow(clippy::too_many_arguments)]
pub async fn sync(
    stream: &Stream,
    vault: &Vault,
    machine: &str,
    home: &Path,
    state: &Path,
    harness: &str,
    files: &[String],
    key: Option<&str>,
) {
    // one at a time, so two wakes at once don't store one sign-in twice
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    for (n, file) in files.iter().enumerate() {
        let name = item(harness, n);
        if let Err(e) = sync_one(stream, vault, machine, &home.join(file), state, harness, n, &name, key).await {
            warn!("sign-in {name}: {e}");
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn sync_one(
    stream: &Stream,
    vault: &Vault,
    machine: &str,
    path: &Path,
    state: &Path,
    harness: &str,
    n: usize,
    name: &str,
    key: Option<&str>,
) -> Result<(), String> {
    let local = std::fs::read_to_string(path).ok();
    let mk = vault.key()?;
    let mut q = Map::new();
    q.insert("machine".into(), json!(machine));
    let (status, got) = core(stream, "GET", &format!("/v1/node/vault/{name}"), q, None).await?;
    let there = match status {
        200 => {
            let id = got.get("secret").and_then(Value::as_i64).ok_or("core gave no secret id")?;
            let sealed = got.get("sealed").and_then(Value::as_str).ok_or("core gave no seal")?;
            let bytes = pointman_vault::unseal(sealed, &mk, id).map_err(|e| format!("opening it: {e}"))?;
            // the vault's whole-file kind only: anything else (a value, as `secrets add` without --file keeps)
            // would overwrite the sign-in with something no harness reads
            let (_, data) = pointman_vault::file_bytes(&bytes)
                .map_err(|e| format!("the vault's isn't a whole file ({e}), so this machine's is left as it is"))?;
            let text = String::from_utf8(data).map_err(|_| "it isn't text".to_string())?;
            Some((got.get("version").and_then(Value::as_i64).unwrap_or(0), text))
        }
        404 => None,
        // 403: core doesn't have the harness here yet (node health), so it can't share it: nothing to do
        403 => return Ok(()),
        s => return Err(format!("core answered {s}")),
    };
    let lk = local.as_deref().map(|t| key_of(t, key));
    let vk = there.as_ref().map(|(v, t)| (*v, key_of(t, key)));
    let seen = load(state, name);
    match decide(lk.as_deref(), vk.as_ref().map(|(v, k)| (*v, k.as_str())), seen.as_ref()) {
        None => Ok(()),
        Some(Step::Note) => {
            let (v, k) = vk.unwrap();
            save(state, name, &Seen { version: v, key: k })
        }
        Some(Step::Write) => {
            let (v, text) = there.unwrap();
            replace(path, &text)?;
            info!("sign-in {name}: version {v} from the vault, into this machine's home");
            save(state, name, &Seen { version: v, key: key_of(&text, key) })
        }
        Some(Step::Store) => {
            let text = local.unwrap();
            let v = store(stream, machine, harness, n, path, &text).await?;
            info!("sign-in {name}: this machine's, stored as version {v}");
            save(state, name, &Seen { version: v, key: key_of(&text, key) })
        }
    }
}

/// The vault's whole-file payload, as `secrets add --file` and store_secret make it.
fn file_payload(path: &Path, text: &str) -> Vec<u8> {
    use base64::Engine;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let data = base64::engine::general_purpose::STANDARD.encode(text);
    json!({"kind": "file", "name": name, "data": data}).to_string().into_bytes()
}

/// This machine's sign-in file as the item's next version, sealed to each machine core names.
async fn store(stream: &Stream, machine: &str, harness: &str, n: usize, path: &Path, text: &str) -> Result<i64, String> {
    let body = json!({"machine": machine, "harness": harness, "file": n});
    let (status, made) = core(stream, "POST", "/v1/node/signins", Map::new(), Some(body)).await?;
    if status >= 300 {
        return Err(format!("core wouldn't store it ({status}): {}", made.get("detail").unwrap_or(&Value::Null)));
    }
    let id = made.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let number: i64 = id.rsplit('_').next().and_then(|n| n.parse().ok()).ok_or("core gave no secret id")?;
    let (payload, mut seals) = (file_payload(path, text), vec![]);
    for t in made.get("seal_to").and_then(Value::as_array).cloned().unwrap_or_default() {
        let (Some(m), Some(k)) = (t.get("machine").and_then(Value::as_str), t.get("key").and_then(Value::as_str))
        else {
            continue;
        };
        let sealed = pointman_vault::seal(&payload, k, number, false).map_err(|e| format!("sealing for {m}: {e}"))?;
        seals.push(json!({"machine": m, "sealed": sealed}));
    }
    let (status, _) =
        core(stream, "PUT", &format!("/v1/node/signins/{id}/seals"), Map::new(), Some(json!({"seals": seals}))).await?;
    if status >= 300 {
        return Err(format!("core wouldn't keep the seals ({status})"));
    }
    Ok(made.get("version").and_then(Value::as_i64).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGY: &str = r#"{"token":{"access_token":"a1","refresh_token":"r1","expiry":"x"},"auth_method":"oauth"}"#;

    #[test]
    fn the_sign_in_is_its_key_field_so_a_refreshed_access_token_is_the_same_one() {
        let k = Some("token.refresh_token");
        let refreshed = AGY.replace("a1", "a2").replace("\"x\"", "\"y\"");
        assert_eq!(key_of(AGY, k), key_of(&refreshed, k));
        assert_ne!(key_of(AGY, k), key_of(&AGY.replace("r1", "r2"), k));
        // no key, or a file without it: the whole file
        assert_ne!(key_of(AGY, None), key_of(&refreshed, None));
        assert_eq!(key_of("plain", Some("token.refresh_token")), key_of("plain", None));
    }

    #[test]
    fn each_side_of_a_sign_in_goes_where_it_is_newer() {
        let seen = |v, k: &str| Some(Seen { version: v, key: k.into() });
        // nothing anywhere; first sign-in here; another machine's, none here
        assert_eq!(decide(None, None, None), None);
        assert_eq!(decide(Some("a"), None, None), Some(Step::Store));
        assert_eq!(decide(None, Some((1, "a")), None), Some(Step::Write));
        // the stop-gap copy, the same as the vault's: only noted, then nothing
        assert_eq!(decide(Some("a"), Some((1, "a")), None), Some(Step::Note));
        assert_eq!(decide(Some("a"), Some((1, "a")), seen(1, "a").as_ref()), None);
        // another machine signed in again: written here
        assert_eq!(decide(Some("a"), Some((2, "b")), seen(1, "a").as_ref()), Some(Step::Write));
        // signed in again here: stored
        assert_eq!(decide(Some("c"), Some((1, "a")), seen(1, "a").as_ref()), Some(Step::Store));
        // both: this machine's, the latest
        assert_eq!(decide(Some("c"), Some((2, "b")), seen(1, "a").as_ref()), Some(Step::Store));
        // a machine that never looked, with another sign-in than the vault's: its own
        assert_eq!(decide(Some("c"), Some((2, "b")), None), Some(Step::Store));
        // revoked (gone from the vault) with the sign-in last seen there: left alone; a new sign-in goes to core
        assert_eq!(decide(Some("a"), None, seen(1, "a").as_ref()), None);
        assert_eq!(decide(Some("c"), None, seen(1, "a").as_ref()), Some(Step::Store));
    }

    #[test]
    fn a_written_sign_in_is_whole_and_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pm-signin-share-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(".gemini/antigravity-cli/antigravity-oauth-token");
        replace(&path, AGY).unwrap();
        replace(&path, &AGY.replace("r1", "r2")).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), AGY.replace("r1", "r2"));
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1); // no temp file left
        assert_eq!(item("antigravity", 0), "antigravity.signin");
        assert_eq!(item("antigravity", 1), "antigravity.signin.1");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Core's stand-in: answers each call the node makes with the next of `answers` (its method and path checked).
    /// The bodies it was sent.
    async fn core_says(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<String>,
        stream: &Stream,
        answers: Vec<(&str, &str, u16, Value)>,
    ) -> Vec<Value> {
        let mut sent = vec![];
        for (method, path, status, body) in answers {
            let wait = std::time::Duration::from_secs(2);
            let raw = tokio::time::timeout(wait, rx.recv()).await.expect("a call to core").unwrap();
            let f = Stream::today_for_test(&raw);
            assert_eq!((f["method"].as_str().unwrap(), f["path"].as_str().unwrap()), (method, path));
            assert!(stream.answer_for_test(f["id"].as_u64().unwrap(), status, &body));
            sent.push(f["body"].clone());
        }
        sent
    }

    /// A wake's sign-in sync, through core: this machine's first sign-in goes up, sealed; another machine's newer one
    /// comes down (core's `secret` is a number); a harness core hasn't here does nothing; and once its owner revokes it
    /// (gone from the vault, the same sign-in still here), nothing goes up again.
    #[tokio::test]
    async fn a_wake_stores_a_new_sign_in_takes_a_newer_one_and_keeps_to_a_revoke() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pm-signin-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (home, state) = (dir.join("home"), dir.join("state"));
        let stream = Stream::with_wait(std::time::Duration::from_millis(50), Default::default());
        let mut rx = stream.connect_for_test();
        let vault = Vault::new(dir.join("k"), "studio".into(), dir.clone());
        let mk = vault.key().unwrap();
        let file = ".gemini/antigravity-cli/antigravity-oauth-token";
        let (path, files, key) = (home.join(file), vec![file.to_string()], Some("token.refresh_token"));
        let get = "/v1/node/vault/antigravity.signin";
        macro_rules! wake {
            () => {
                sync(&stream, &vault, "studio", &home, &state, "antigravity", &files, key)
            };
        }
        let seen = || load(&state, "antigravity.signin");

        // 404, signed in here: stored, and sealed to each machine core names
        replace(&path, AGY).unwrap();
        let made = json!({"id": "sec_5", "item": "antigravity.signin", "version": 1,
                          "seal_to": [{"machine": "studio", "key": mk.public_key()}]});
        let calls = vec![
            ("GET", get, 404, json!({"detail": "none"})),
            ("POST", "/v1/node/signins", 201, made),
            ("PUT", "/v1/node/signins/sec_5/seals", 200, json!({"item": "antigravity.signin", "version": 1})),
        ];
        let ((), sent) = tokio::join!(wake!(), core_says(&mut rx, &stream, calls));
        assert_eq!(sent[1], json!({"machine": "studio", "harness": "antigravity", "file": 0}));
        let sealed = sent[2]["seals"][0]["sealed"].as_str().unwrap();
        assert_eq!(sent[2]["seals"][0]["machine"], "studio");
        let opened = pointman_vault::unseal(sealed, &mk, 5).unwrap();
        assert_eq!(pointman_vault::file_bytes(&opened).unwrap(), ("antigravity-oauth-token".into(), AGY.into()));
        assert_eq!(seen(), Some(Seen { version: 1, key: key_of(AGY, key) }));
        assert!(rx.try_recv().is_err());

        // 200, signed in again on another machine (or stored by hand with `secrets add --file`, whose payload
        // pointman_vault::read makes): the same bytes written here, owner-only
        let newer = AGY.replace("r1", "r2");
        let other = dir.join("other/antigravity-oauth-token");
        replace(&other, &newer).unwrap();
        let sealed_as = |payload: &[u8], id| pointman_vault::seal(payload, &mk.public_key(), id, false).unwrap();
        let (payload, _) = pointman_vault::read(&other, &[], &dir).unwrap();
        let there =
            json!({"name": "antigravity.signin", "secret": 17, "version": 2, "sealed": sealed_as(&payload[..], 17)});
        let ((), _) = tokio::join!(wake!(), core_says(&mut rx, &stream, vec![("GET", get, 200, there)]));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(seen(), Some(Seen { version: 2, key: key_of(&newer, key) }));
        assert!(rx.try_recv().is_err());

        // a value, not a file (`secrets add` without --file): never written over the sign-in
        let env = br#"{"kind":"env","vars":{"antigravity.signin":"x"}}"#;
        let there =
            json!({"name": "antigravity.signin", "secret": 18, "version": 3, "sealed": sealed_as(&env[..], 18)});
        let ((), _) = tokio::join!(wake!(), core_says(&mut rx, &stream, vec![("GET", get, 200, there)]));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        assert_eq!(seen(), Some(Seen { version: 2, key: key_of(&newer, key) }));
        assert!(rx.try_recv().is_err());

        // 403, core hasn't the harness here: nothing
        let ((), _) = tokio::join!(wake!(), core_says(&mut rx, &stream, vec![("GET", get, 403, json!({}))]));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
        assert!(rx.try_recv().is_err());

        // revoked: 404 with the sign-in last seen still here, so nothing goes up
        let ((), _) = tokio::join!(wake!(), core_says(&mut rx, &stream, vec![("GET", get, 404, json!({}))]));
        assert!(rx.try_recv().is_err(), "a revoked sign-in isn't stored again");
        assert_eq!(seen(), Some(Seen { version: 2, key: key_of(&newer, key) }));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
