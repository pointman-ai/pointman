//! What this node keeps of the vault (MB-730, item 2; docs/dev/node-local.md section 1, with shipwright's conditions
//! from thread 26805 [27624]). A seal core gave for an extension and marked `cacheable` is kept as core gave it, still
//! sealed to the machine key (nothing in plain text on disk), in `<state>/vault-cache/`, and a use opens it again
//! without asking core: about 235 ms less each time. Core still owns every grant, version and revoke, so a kept seal is
//! used only
//! - for the same item, extension and caller core gave it for (another misses and asks core);
//! - within an hour of when core gave it, whether the stream is up or not;
//! - once core has vouched for it since the stream last came up and since its last `vault` frame: a frame stops every
//!   use until POST /v1/node/vault/sync has said which are stale, and those are deleted;
//! - with the stream down, until `local.vault_offline_minutes` (10) after it went;
//! - and when the use is in the journal first (journal.rs: `secret.used`, which core logs late).
//!
//! The folder is 0700 and each file 0600, it's kept out of Time Machine, and it's emptied when the machine key or the
//! node token changes. A file that can't be read is deleted and missed; one that can't be written is simply not kept.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tracing::{debug, warn};

use crate::journal::{owner_only_dir, write_owner_only, Journal};

/// How long a kept seal is used at most from when core gave it (shipwright's condition 3).
pub const TTL: Duration = Duration::from_secs(3600);
/// How long kept seals are still used once the stream is down, unless agent.toml says (`local.vault_offline_minutes`).
pub const OFFLINE_KEEP: Duration = Duration::from_secs(600);

/// A seal as core gave it, and for whom.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Kept {
    pub name: String,
    /// the extension it was given for
    pub extension: String,
    /// whom core granted it to: `robot` (the extension's robot, for a named item) or `node` (an extension's own item)
    pub caller: String,
    /// the version's id, which the seal is bound to
    pub secret: i64,
    pub version: Option<i64>,
    pub sealed: String,
    /// when core gave it (Unix seconds)
    pub fetched_at: f64,
}

/// What a look in the cache found.
#[derive(Debug)]
pub enum Lookup {
    Hit(Kept),
    /// one is kept but can't be used now, and why: core must be asked
    Held(&'static str),
    Miss,
}

pub type Clock = Arc<dyn Fn() -> f64 + Send + Sync>;

pub struct VaultCache {
    dir: PathBuf,
    journal: Arc<Journal>,
    offline: Duration,
    clock: Clock,
    st: Mutex<St>,
}

#[derive(Default)]
struct St {
    /// whom the folder's seals are for (the machine key and node token, hashed), once it's been checked
    owner: Option<String>,
    /// when core last vouched for each kept seal (it gave it, or a sync kept it), by file: since this node started
    checked: HashMap<String, f64>,
    /// a seal core vouched for before this isn't used until it has again (a `vault` frame, the stream coming up)
    since: f64,
    /// when the stream went down; None while it's up
    down: Option<f64>,
}

impl VaultCache {
    pub fn new(state_dir: &Path, journal: Arc<Journal>, offline: Duration) -> Arc<Self> {
        Self::with_clock(state_dir, journal, offline, Arc::new(wall_clock))
    }

    pub fn with_clock(state_dir: &Path, journal: Arc<Journal>, offline: Duration, clock: Clock) -> Arc<Self> {
        let since = clock();
        // nothing kept is used until core has vouched for it since this start; the stream isn't up yet
        let st = St { since, down: Some(since), ..St::default() };
        Arc::new(VaultCache { dir: state_dir.join("vault-cache"), journal, offline, clock, st: Mutex::new(st) })
    }

    fn file(name: &str, extension: &str, caller: &str) -> String {
        let h = Sha256::digest(format!("{name}\0{extension}\0{caller}").as_bytes());
        h.iter().take(16).map(|b| format!("{b:02x}")).collect::<String>() + ".json"
    }

    /// The folder, for `owner` (the machine key and node token): emptied first if it held another's seals, made 0700
    /// and out of Time Machine if it's new.
    fn own(&self, st: &mut St, owner: &str) -> std::io::Result<()> {
        let owner = hex(&Sha256::digest(owner.as_bytes()));
        if st.owner.as_deref() == Some(owner.as_str()) {
            return Ok(());
        }
        let stamp = self.dir.join("owner");
        let new = !self.dir.exists();
        if std::fs::read_to_string(&stamp).ok().as_deref() != Some(owner.as_str()) {
            if self.dir.exists() {
                debug!("vault cache: the machine key or node token changed; its seals are deleted");
                std::fs::remove_dir_all(&self.dir)?;
            }
            st.checked.clear();
            owner_only_dir(&self.dir)?;
            write_owner_only(&stamp, owner.as_bytes())?;
        }
        owner_only_dir(&self.dir)?;
        if new {
            // once, when it's made: tmutil can take seconds, and a use mustn't wait for it
            let dir = self.dir.clone();
            std::thread::spawn(move || exclude_from_backups(&dir));
        }
        st.owner = Some(owner);
        Ok(())
    }

    /// The time by this cache's clock (Unix seconds).
    pub fn now(&self) -> f64 {
        (self.clock)()
    }

    /// The seal kept for this item, extension and caller, if it may be used now.
    pub fn lookup(&self, owner: &str, name: &str, extension: &str, caller: &str) -> Lookup {
        let mut st = self.st.lock().unwrap();
        // nothing kept yet: nothing to make on disk either
        if !self.dir.exists() || self.own(&mut st, owner).is_err() {
            return Lookup::Miss;
        }
        let file = Self::file(name, extension, caller);
        let path = self.dir.join(&file);
        let kept = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Kept>(&bytes).ok(),
            Err(_) => return Lookup::Miss,
        };
        let Some(kept) = kept.filter(|k| k.name == name && k.extension == extension && k.caller == caller) else {
            warn!("vault cache: a kept seal of {name} couldn't be read; deleted");
            let _ = std::fs::remove_file(&path);
            st.checked.remove(&file);
            return Lookup::Miss;
        };
        let now = (self.clock)();
        if now < kept.fetched_at || now - kept.fetched_at >= TTL.as_secs_f64() {
            let _ = std::fs::remove_file(&path);
            st.checked.remove(&file);
            return Lookup::Held("kept an hour, the most it's kept");
        }
        match st.checked.get(&file) {
            None => return Lookup::Held("not checked with core since this node started"),
            Some(at) if *at < st.since => return Lookup::Held("core said the vault changed, or the stream came back"),
            Some(_) => {}
        }
        if st.down.is_some_and(|d| now - d >= self.offline.as_secs_f64()) {
            return Lookup::Held("core has been unreachable longer than kept seals are used");
        }
        Lookup::Hit(kept)
    }

    /// A use of a kept seal, journalled before it's made: Err (why) when it can't be, and then core is asked instead.
    /// It's by whom core granted it to, as core logs a use it gives out: the extension whose robot has the grant, or for
    /// an extension's own `<extension>.<label>` item, that extension (whichever extension it was opened for).
    pub fn used(&self, k: &Kept) -> Result<(), String> {
        let named = k.caller == "robot";
        let by = if named { k.extension.as_str() } else { k.name.split('.').next().unwrap_or_default() };
        let body = json!({"name": k.name, "secret": k.secret, "extension": named.then_some(k.extension.as_str())});
        self.journal.append("secret.used", by, body).map(|_| ())
    }

    /// A seal core just gave and marked cacheable, kept for next time. One that can't be written isn't kept.
    pub fn keep(&self, owner: &str, k: &Kept) {
        let mut st = self.st.lock().unwrap();
        let file = Self::file(&k.name, &k.extension, &k.caller);
        let written = self.own(&mut st, owner).and_then(|()| {
            let bytes = serde_json::to_vec(k).expect("encodes");
            write_owner_only(&self.dir.join(&file), &bytes)
        });
        match written {
            Ok(()) => {
                st.checked.insert(file, k.fetched_at);
            }
            Err(e) => debug!("vault cache: {} not kept ({e})", k.name),
        }
    }

    /// Never use this one again (it wouldn't open).
    pub fn forget(&self, name: &str, extension: &str, caller: &str) {
        let file = Self::file(name, extension, caller);
        let _ = std::fs::remove_file(self.dir.join(&file));
        self.st.lock().unwrap().checked.remove(&file);
    }

    /// Core refused this node's token (revoked, or it speaks for another machine): every kept seal is deleted at once,
    /// so none is used in the offline minutes either (shipwright's review, thread 28818 [28970]).
    pub fn refused(&self) {
        let mut st = self.st.lock().unwrap();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if is_entry(&e.path()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
        st.checked.clear();
    }

    /// Core said the vault changed (a `vault` frame): nothing kept is used until core has checked it.
    pub fn changed(&self) {
        let now = (self.clock)();
        let mut st = self.st.lock().unwrap();
        st.since = st.since.max(now);
    }

    /// The stream came up: what was kept is checked with core before it's used.
    pub fn up(&self) {
        self.changed();
        self.st.lock().unwrap().down = None;
    }

    /// The stream went down: kept seals are used a while longer at most (`offline`).
    pub fn down(&self) {
        let now = (self.clock)();
        let mut st = self.st.lock().unwrap();
        st.down.get_or_insert(now);
    }

    /// Whether anything is kept that core hasn't vouched for since the last change: a sync is owed.
    pub fn owed(&self) -> bool {
        let st = self.st.lock().unwrap();
        let since = st.since;
        let kept = std::fs::read_dir(&self.dir).map(|d| d.flatten().filter(|e| is_entry(&e.path())).count());
        kept.unwrap_or(0) > st.checked.values().filter(|at| **at >= since).count()
    }

    /// Everything kept, for core to check (POST /v1/node/vault/sync), and when it was looked at. One past the hour or
    /// unreadable is deleted here.
    pub fn held(&self) -> (f64, Vec<Kept>) {
        let now = (self.clock)();
        let mut out = Vec::new();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let path = e.path();
            if !is_entry(&path) {
                continue;
            }
            let kept = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Kept>(&b).ok());
            match kept {
                Some(k) if now >= k.fetched_at && now - k.fetched_at < TTL.as_secs_f64() => out.push(k),
                _ => {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        out.sort_by(|a, b| (&a.name, &a.extension).cmp(&(&b.name, &b.extension)));
        (now, out)
    }

    /// Core's answer to a sync sent at `asked`: the stale ones (by name, extension as sent, and version) are deleted,
    /// and the rest are vouched for as of `asked`, so a change core said after it still holds them.
    pub fn synced(&self, asked: f64, held: &[Kept], stale: &[(String, Option<String>, i64)]) {
        let mut st = self.st.lock().unwrap();
        for k in held {
            let file = Self::file(&k.name, &k.extension, &k.caller);
            let sent_as = (k.caller == "robot").then(|| k.extension.clone());
            if stale.iter().any(|(n, e, s)| *n == k.name && *e == sent_as && *s == k.secret) {
                let _ = std::fs::remove_file(self.dir.join(&file));
                st.checked.remove(&file);
            } else {
                st.checked.insert(file, asked);
            }
        }
    }
}

fn is_entry(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "json")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn wall_clock() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Out of Time Machine (shipwright's condition 7): `tmutil addexclusion` marks the folder itself, so it holds wherever
/// the folder is backed up from. Nothing to do off a Mac.
fn exclude_from_backups(dir: &Path) {
    if !cfg!(target_os = "macos") {
        return;
    }
    match std::process::Command::new("/usr/bin/tmutil").arg("addexclusion").arg(dir).output() {
        Ok(o) if o.status.success() => {}
        Ok(o) => warn!("vault cache: tmutil addexclusion said {}", String::from_utf8_lossy(&o.stderr).trim()),
        Err(e) => warn!("vault cache: tmutil addexclusion didn't run ({e})"),
    }
}

// Unix only: they check the cache's 0700/0600 modes, and on Windows the journal under it is refused (MB-361)
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Fixture {
        dir: PathBuf,
        cache: Arc<VaultCache>,
        journal: Arc<Journal>,
        at: Arc<AtomicU64>,
    }

    impl Fixture {
        fn new(name: &str) -> Fixture {
            Self::with_cap(name, crate::journal::CAP)
        }

        fn with_cap(name: &str, cap: u64) -> Fixture {
            let dir = std::env::temp_dir().join(format!("mbn-vcache-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let at = Arc::new(AtomicU64::new(1_800_000_000));
            let clock: Clock = {
                let at = at.clone();
                Arc::new(move || at.load(Ordering::Relaxed) as f64)
            };
            let journal = Journal::with_cap(&dir, cap);
            let cache = VaultCache::with_clock(&dir, journal.clone(), OFFLINE_KEEP, clock);
            cache.up();
            Fixture { dir, cache, journal, at }
        }

        fn later(&self, secs: u64) {
            self.at.fetch_add(secs, Ordering::Relaxed);
        }

        fn kept(&self, name: &str, ext: &str, caller: &str) -> Kept {
            Kept {
                name: name.into(),
                extension: ext.into(),
                caller: caller.into(),
                secret: 17,
                version: Some(2),
                sealed: "sealed-bytes".into(),
                fetched_at: self.at.load(Ordering::Relaxed) as f64,
            }
        }

        fn hit(&self, name: &str, ext: &str, caller: &str) -> bool {
            matches!(self.cache.lookup("key+token", name, ext, caller), Lookup::Hit(_))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_kept_seal_is_used_only_by_the_same_item_extension_and_caller() {
        let f = Fixture::new("key");
        f.cache.keep("key+token", &f.kept("MIXPANEL", "spacesheep", "robot"));
        assert!(f.hit("MIXPANEL", "spacesheep", "robot"));
        assert!(!f.hit("MIXPANEL", "rota", "robot"), "another extension misses");
        assert!(!f.hit("MIXPANEL", "spacesheep", "node"), "another caller misses");
        assert!(!f.hit("OTHER", "spacesheep", "robot"));
    }

    #[test]
    fn its_folder_is_owner_only_out_of_time_machine_and_holds_only_the_seal() {
        let f = Fixture::new("disk");
        f.cache.keep("key+token", &f.kept("rota.work", "rota", "node"));
        let dir = f.dir.join("vault-cache");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            assert_eq!(mode(&e.path()), 0o600, "{}", e.path().display());
        }
        let entry = std::fs::read_dir(&dir).unwrap().flatten().find(|e| is_entry(&e.path())).unwrap();
        let text = std::fs::read_to_string(entry.path()).unwrap();
        assert!(text.contains("sealed-bytes") && !text.contains("rota.work.json"), "{text}");
        if cfg!(target_os = "macos") {
            let excluded = || {
                let o = std::process::Command::new("/usr/bin/tmutil").arg("isexcluded").arg(&dir).output().unwrap();
                String::from_utf8_lossy(&o.stdout).contains("[Excluded]")
            };
            let until = std::time::Instant::now() + Duration::from_secs(20);
            while !excluded() && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(100));
            }
            assert!(excluded(), "{} isn't out of Time Machine", dir.display());
        }
    }

    #[test]
    fn a_new_machine_key_or_node_token_empties_it() {
        let f = Fixture::new("owner");
        f.cache.keep("key+token", &f.kept("rota.work", "rota", "node"));
        assert!(f.hit("rota.work", "rota", "node"));
        assert!(matches!(f.cache.lookup("key+other-token", "rota.work", "rota", "node"), Lookup::Miss));
        assert!(!f.hit("rota.work", "rota", "node"), "deleted, not just hidden");
        assert_eq!(
            std::fs::read_dir(f.dir.join("vault-cache")).unwrap().flatten().filter(|e| is_entry(&e.path())).count(),
            0
        );
    }

    #[test]
    fn an_hour_after_core_gave_it_its_never_used_stream_up_or_not() {
        let f = Fixture::new("ttl");
        f.cache.keep("key+token", &f.kept("rota.work", "rota", "node"));
        f.later(3599);
        assert!(f.hit("rota.work", "rota", "node"));
        let (asked, held) = f.cache.held();
        f.cache.synced(asked, &held, &[]); // a sync keeps it, but doesn't make it younger
        f.later(1);
        assert!(matches!(f.cache.lookup("key+token", "rota.work", "rota", "node"), Lookup::Held(_)));
        assert!(matches!(f.cache.lookup("key+token", "rota.work", "rota", "node"), Lookup::Miss), "and it's gone");
    }

    #[test]
    fn a_vault_frame_stops_every_use_until_core_has_checked_and_the_stale_go() {
        let f = Fixture::new("changed");
        f.cache.keep("key+token", &f.kept("rota.work", "rota", "node"));
        f.cache.keep("key+token", &f.kept("MIXPANEL", "spacesheep", "robot"));
        f.later(5);
        f.cache.changed();
        assert!(!f.hit("rota.work", "rota", "node") && !f.hit("MIXPANEL", "spacesheep", "robot"));
        assert!(f.cache.owed());
        let (asked, held) = f.cache.held();
        assert_eq!(held.len(), 2);
        f.cache.synced(asked, &held, &[("MIXPANEL".into(), Some("spacesheep".into()), 17)]);
        assert!(f.hit("rota.work", "rota", "node"), "core kept it");
        assert!(matches!(f.cache.lookup("key+token", "MIXPANEL", "spacesheep", "robot"), Lookup::Miss), "deleted");
        assert!(!f.cache.owed());
        // a frame while a sync is out: that sync's answer doesn't let them be used
        let (asked, held) = f.cache.held();
        f.later(1);
        f.cache.changed();
        f.cache.synced(asked, &held, &[]);
        assert!(!f.hit("rota.work", "rota", "node") && f.cache.owed());
    }

    #[test]
    fn with_the_stream_down_kept_seals_are_used_ten_minutes_then_held() {
        let f = Fixture::new("offline");
        f.cache.keep("key+token", &f.kept("rota.work", "rota", "node"));
        f.cache.down();
        f.later(599);
        assert!(f.hit("rota.work", "rota", "node"));
        f.later(1);
        assert!(
            matches!(f.cache.lookup("key+token", "rota.work", "rota", "node"), Lookup::Held(why) if why.contains("unreachable"))
        );
        // back: checked first, then used again
        f.cache.up();
        assert!(!f.hit("rota.work", "rota", "node"));
        let (asked, held) = f.cache.held();
        f.cache.synced(asked, &held, &[]);
        assert!(f.hit("rota.work", "rota", "node"));
    }

    #[test]
    fn a_refused_token_deletes_every_kept_seal_with_no_offline_minutes() {
        let f = Fixture::new("refused");
        f.cache.keep("key+token", &f.kept("rota.work", "rota", "node"));
        f.cache.keep("key+token", &f.kept("MIXPANEL", "spacesheep", "robot"));
        f.cache.down();
        assert!(f.hit("rota.work", "rota", "node"), "the offline minutes, before");
        f.cache.refused();
        assert!(matches!(f.cache.lookup("key+token", "rota.work", "rota", "node"), Lookup::Miss));
        assert!(matches!(f.cache.lookup("key+token", "MIXPANEL", "spacesheep", "robot"), Lookup::Miss));
        assert_eq!(f.cache.held().1.len(), 0, "deleted from disk");
    }

    #[test]
    fn after_a_restart_nothing_kept_is_used_until_core_has_checked_it() {
        let f = Fixture::new("restart");
        f.cache.keep("key+token", &f.kept("rota.work", "rota", "node"));
        let clock: Clock = {
            let at = f.at.clone();
            Arc::new(move || at.load(Ordering::Relaxed) as f64)
        };
        let again = VaultCache::with_clock(&f.dir, f.journal.clone(), OFFLINE_KEEP, clock);
        assert!(
            matches!(again.lookup("key+token", "rota.work", "rota", "node"), Lookup::Held(_)),
            "core down at start"
        );
        again.up();
        let (asked, held) = again.held();
        again.synced(asked, &held, &[]);
        assert!(matches!(again.lookup("key+token", "rota.work", "rota", "node"), Lookup::Hit(_)));
    }

    #[test]
    fn a_seal_that_cant_be_read_is_deleted_and_missed() {
        let f = Fixture::new("corrupt");
        f.cache.keep("key+token", &f.kept("rota.work", "rota", "node"));
        let path = f.dir.join("vault-cache").join(VaultCache::file("rota.work", "rota", "node"));
        std::fs::write(&path, b"{not json").unwrap();
        assert!(matches!(f.cache.lookup("key+token", "rota.work", "rota", "node"), Lookup::Miss));
        assert!(!path.exists());
    }

    #[test]
    fn each_use_is_journalled_with_names_and_numbers_never_a_value_and_a_full_journal_is_a_miss() {
        let f = Fixture::with_cap("journal", 400);
        let k = f.kept("MIXPANEL", "spacesheep", "robot");
        f.cache.used(&k).unwrap();
        let text = std::fs::read_to_string(f.dir.join("journal/pending.jsonl")).unwrap();
        let r: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
        assert_eq!((r["kind"].as_str(), r["by"].as_str()), (Some("secret.used"), Some("spacesheep")));
        assert_eq!(r["body"], json!({"name": "MIXPANEL", "secret": 17, "extension": "spacesheep"}));
        assert!(!text.contains("sealed-bytes"), "not even the seal");
        // an extension's own item, opened for another extension its permissions let read it: by the item's own
        let own = f.kept("rota.work", "spacesheep", "node");
        f.cache.used(&own).unwrap();
        let text = std::fs::read_to_string(f.dir.join("journal/pending.jsonl")).unwrap();
        let r: serde_json::Value = serde_json::from_str(text.lines().nth(1).unwrap()).unwrap();
        assert_eq!((r["by"].as_str(), &r["body"]["extension"]), (Some("rota"), &serde_json::Value::Null));
        assert!(f.cache.used(&own).unwrap_err().contains("full"), "past its cap a use goes to core");
    }
}
