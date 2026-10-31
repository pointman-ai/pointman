//! What this node did without asking core, told afterwards (MB-730; docs/dev/node-local.md section 0, "The
//! journal"). Each record is a line in `<state>/journal/pending.jsonl`, written and fsynced before the thing it records
//! is done: `{key, kind, at, by, body}`, `key` this node's own so core takes each once. While the stream is up the node
//! sends them (POST /v1/node/journal, at most 256 at once), and core answers each `ok`, `dup` (taken before) or
//! `rejected` with why; a rejected one goes to `rejected.jsonl` and is said in the log, never dropped unseen.
//!
//! Past 64 MB of records not yet taken, `append` refuses, and whatever needed the record goes to core instead
//! (backpressure, never a silent drop). Today's one kind is `secret.used` (vault_cache.rs). A record holds names and
//! numbers only, never a value.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rand_core::{OsRng, RngCore};
use serde_json::{json, Map, Value};
use tokio::sync::{watch, Notify};
use tracing::{info, warn};

use crate::stream::Stream;

/// Records not yet taken by core, at most: past this a use that needs one goes to core.
pub const CAP: u64 = 64 << 20;
/// Records in one POST, as core takes them.
const BATCH: usize = 256;
/// A record waits this long for others to go with it: at most one send a minute, so the uses it records cost core
/// fewer calls than asking it did.
const GATHER: Duration = Duration::from_secs(60);
/// And a send that failed is tried again after this.
const AGAIN: Duration = Duration::from_secs(60);

pub struct Journal {
    dir: PathBuf,
    cap: u64,
    /// held while a line is written, and while `pending` becomes `sending`
    lock: Mutex<()>,
    added: Notify,
}

impl Journal {
    pub fn new(state_dir: &Path) -> Arc<Self> {
        Self::with_cap(state_dir, CAP)
    }

    pub fn with_cap(state_dir: &Path, cap: u64) -> Arc<Self> {
        Arc::new(Journal { dir: state_dir.join("journal"), cap, lock: Mutex::new(()), added: Notify::new() })
    }

    fn pending(&self) -> PathBuf {
        self.dir.join("pending.jsonl")
    }

    fn sending(&self) -> PathBuf {
        self.dir.join("sending.jsonl")
    }

    pub fn rejected(&self) -> PathBuf {
        self.dir.join("rejected.jsonl")
    }

    /// One record, on disk (fsynced) when this returns: its key. Err (why) when it can't be written or the journal is
    /// full, so what it was for isn't done this way.
    pub fn append(&self, kind: &str, by: &str, body: Value) -> Result<String, String> {
        let mut key = [0u8; 16];
        OsRng.fill_bytes(&mut key);
        let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let line = json!({"key": key, "kind": kind, "at": now(), "by": by, "body": body}).to_string() + "\n";
        let _held = self.lock.lock().unwrap();
        owner_only_dir(&self.dir).map_err(|e| format!("the journal's folder: {e}"))?;
        let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
        if size(&self.pending()) + size(&self.sending()) + line.len() as u64 > self.cap {
            return Err(format!("the journal is full ({} MB not yet taken by core)", self.cap >> 20));
        }
        let mut f = owner_only_file(&self.pending(), true).map_err(|e| format!("the journal: {e}"))?;
        f.write_all(line.as_bytes()).and_then(|()| f.sync_data()).map_err(|e| format!("the journal: {e}"))?;
        drop(_held);
        self.added.notify_one();
        Ok(key)
    }

    /// Sends what's waiting while the stream is up: a minute after a record (so those since go with it), on every
    /// connect, and again a minute after a send that failed. Ends when `stop` turns true.
    pub fn follow(self: &Arc<Self>, stream: Arc<Stream>, machine: String, mut stop: watch::Receiver<bool>) {
        let journal = self.clone();
        tokio::spawn(async move {
            let mut up = stream.watch_up();
            up.mark_changed();
            let mut owed = true;
            loop {
                let added = tokio::select! {
                    _ = stop.wait_for(|s| *s) => break,
                    () = journal.added.notified() => true,
                    Ok(()) = up.changed() => false,
                    () = tokio::time::sleep(AGAIN), if owed => false,
                };
                if added {
                    owed = true;
                    if tokio::time::timeout(GATHER, stop.wait_for(|s| *s)).await.is_ok() {
                        break;
                    }
                }
                if owed && stream.is_up() {
                    owed = !journal.flush(&stream, &machine).await;
                }
            }
        });
    }

    /// Everything waiting, to core: true once none is left. A batch core didn't answer stays for the next time.
    pub async fn flush(&self, stream: &Stream, machine: &str) -> bool {
        {
            let _held = self.lock.lock().unwrap();
            let waiting = std::fs::metadata(self.pending()).map(|m| m.len() > 0).unwrap_or(false);
            if !self.sending().exists() && waiting {
                if let Err(e) = std::fs::rename(self.pending(), self.sending()) {
                    warn!("journal: couldn't take its records to send ({e})");
                    return false;
                }
            }
        }
        let text = match std::fs::read_to_string(self.sending()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
            Err(e) => {
                warn!("journal: couldn't read the records to send ({e})");
                return false;
            }
        };
        let mut records: Vec<Value> = Vec::new();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            match serde_json::from_str::<Value>(line) {
                Ok(v) if v.get("key").and_then(Value::as_str).is_some() => records.push(v),
                _ => self.reject(&json!({"line": line}), "not a record this node can read"),
            }
        }
        let mut sent = 0;
        let mut taken = 0;
        for batch in records.chunks(BATCH) {
            let body = json!({"machine": machine, "records": batch});
            let raw = serde_json::value::to_raw_value(&body).expect("encodes");
            let reply = stream.call("POST", "/v1/node/journal", &Map::new(), &Default::default(), Some(&raw)).await;
            let answered = match reply {
                Ok(r) if r.status == 200 => r.body.and_then(|b| serde_json::from_str::<Value>(b.get()).ok()),
                Ok(r) => {
                    warn!("journal: core answered {} for {} record(s); they wait", r.status, batch.len());
                    None
                }
                Err(_) => None,
            };
            let Some(answered) = answered else { break };
            let results = answered.get("records").and_then(Value::as_array).cloned().unwrap_or_default();
            for r in batch {
                let key = r["key"].as_str().unwrap_or_default();
                let said = results.iter().find(|x| x.get("key").and_then(Value::as_str) == Some(key));
                match said.and_then(|x| x.get("result")).and_then(Value::as_str) {
                    Some("ok") | Some("dup") => taken += 1,
                    Some("rejected") => {
                        let why = said.and_then(|x| x.get("why")).and_then(Value::as_str).unwrap_or("no reason given");
                        self.reject(r, why);
                    }
                    // a record core's answer didn't name: sent again with the next ones (its key makes that safe)
                    _ => {
                        let _ = self.append_raw(r);
                    }
                }
            }
            sent += batch.len();
        }
        let left = &records[sent..];
        let kept = if left.is_empty() {
            std::fs::remove_file(self.sending()).or_else(|e| match e.kind() {
                std::io::ErrorKind::NotFound => Ok(()),
                _ => Err(e),
            })
        } else {
            let text: String = left.iter().map(|r| r.to_string() + "\n").collect();
            write_owner_only(&self.sending(), text.as_bytes())
        };
        if let Err(e) = kept {
            warn!("journal: couldn't keep what's left to send ({e})");
        }
        if taken > 0 {
            info!("journal: core took {taken} record(s)");
        }
        left.is_empty()
    }

    /// A record core didn't take, kept aside with why, and said.
    fn reject(&self, record: &Value, why: &str) {
        warn!("journal: core didn't take {} ({why}); it's in {}", record["kind"], self.rejected().display());
        let line = json!({"record": record, "why": why, "at": now()}).to_string() + "\n";
        let _held = self.lock.lock().unwrap();
        let written = owner_only_file(&self.rejected(), true).and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = written {
            warn!("journal: couldn't keep a rejected record ({e})");
        }
    }

    /// A record as it was, at the end of what waits.
    fn append_raw(&self, record: &Value) -> std::io::Result<()> {
        let _held = self.lock.lock().unwrap();
        let mut f = owner_only_file(&self.pending(), true)?;
        f.write_all((record.to_string() + "\n").as_bytes())?;
        f.sync_data()
    }
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// `dir`, made if it's missing, with only its owner allowed in (0700).
#[cfg(unix)]
pub(crate) fn owner_only_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
}

/// Windows: owner-only folders aren't there yet (MB-361), so the journal is refused, never left open to others.
#[cfg(windows)]
pub(crate) fn owner_only_dir(dir: &Path) -> std::io::Result<()> {
    Err(crate::compat::not_yet(&format!("making {} owner-only", dir.display())))
}

/// A file only its owner reads or writes (0600), for appending or from the start.
#[cfg(unix)]
pub(crate) fn owner_only_file(path: &Path, append: bool) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut o = std::fs::OpenOptions::new();
    o.create(true).mode(0o600);
    if append {
        o.append(true);
    } else {
        o.write(true).truncate(true);
    }
    o.open(path)
}

/// Windows: owner-only files aren't there yet (MB-361), as for the folder.
#[cfg(windows)]
pub(crate) fn owner_only_file(path: &Path, _append: bool) -> std::io::Result<std::fs::File> {
    Err(crate::compat::not_yet(&format!("making {} owner-only", path.display())))
}

/// `bytes` as the whole of `path` (0600), all or nothing: written beside it, fsynced, then moved over it.
pub(crate) fn write_owner_only(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = owner_only_file(&tmp, false)?;
    f.write_all(bytes)?;
    f.sync_data()?;
    std::fs::rename(&tmp, path)
}

// Unix only: they check the 0700/0600 modes, and on Windows the journal is refused (MB-361)
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-journal-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_record_is_on_disk_owner_only_before_append_returns() {
        let d = dir("disk");
        let j = Journal::new(&d);
        let key = j.append("secret.used", "rota", json!({"name": "rota.work", "secret": 7})).unwrap();
        let text = std::fs::read_to_string(j.pending()).unwrap();
        let r: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(r["key"], key);
        assert_eq!((r["kind"].as_str(), r["by"].as_str()), (Some("secret.used"), Some("rota")));
        assert!(r["at"].as_f64().unwrap() > 1.7e9);
        assert_eq!(key.len(), 32);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&d.join("journal")), mode(&j.pending())), (0o700, 0o600));
        assert_ne!(j.append("secret.used", "rota", json!({})).unwrap(), key, "each record its own key");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_full_journal_refuses_rather_than_drop() {
        let d = dir("full");
        let j = Journal::with_cap(&d, 400);
        let mut n = 0;
        while j.append("secret.used", "rota", json!({"name": "rota.work"})).is_ok() {
            n += 1;
        }
        let e = j.append("secret.used", "rota", json!({})).unwrap_err();
        assert!(e.contains("full"), "{e}");
        assert_eq!(std::fs::read_to_string(j.pending()).unwrap().lines().count(), n);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[tokio::test]
    async fn records_go_to_core_once_and_a_rejected_one_is_kept_aside() {
        let d = dir("flush");
        let j = Journal::new(&d);
        let stream = Stream::with_wait(Duration::from_millis(200), Default::default());
        let a = j.append("secret.used", "rota", json!({"name": "rota.work", "secret": 7})).unwrap();
        let b = j.append("secret.used", "rota", json!({"name": "rota.home", "secret": 8})).unwrap();
        // core away: nothing is lost, it waits
        assert!(!j.flush(&stream, "studio").await);
        assert_eq!(std::fs::read_to_string(j.sending()).unwrap().lines().count(), 2);
        let mut rx = stream.connect_for_test();
        let answer = async {
            let raw = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await.unwrap().unwrap();
            let f = Stream::today_for_test(&raw);
            assert_eq!((f["method"].as_str(), f["path"].as_str()), (Some("POST"), Some("/v1/node/journal")));
            assert_eq!(f["body"]["machine"], "studio");
            let keys: Vec<&str> =
                f["body"]["records"].as_array().unwrap().iter().map(|r| r["key"].as_str().unwrap()).collect();
            assert_eq!(keys, [a.as_str(), b.as_str()]);
            let said = json!({"records": [{"key": a, "result": "ok"}, {"key": b, "result": "rejected", "why": "no version 8"}]});
            assert!(stream.answer_for_test(f["id"].as_u64().unwrap(), 200, &said));
        };
        let (done, ()) = tokio::join!(j.flush(&stream, "studio"), answer);
        assert!(done);
        assert!(!j.sending().exists() && !j.pending().exists());
        let rejected = std::fs::read_to_string(j.rejected()).unwrap();
        assert!(rejected.contains(&b) && rejected.contains("no version 8") && !rejected.contains(&a));
        assert!(j.flush(&stream, "studio").await, "nothing left: nothing sent");
        assert!(rx.try_recv().is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
