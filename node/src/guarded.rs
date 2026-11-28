//! Reads that may not come back, each made with a limit (MB-612; James, thread 1018 [18726]: "pointman can run
//! headless without anyone needing to give permissions all the time"). macOS holds a program's first read of
//! ~/Documents, ~/Desktop, ~/Downloads, iCloud Drive or another volume while it asks the person at the screen, and a
//! network mount that has gone holds one the same way. On 22 Oct mac-m4's node waited 4 h 47 min before its socket,
//! on one extension linked into ~/Documents (its harness manifest, harnessmanifest.rs), with nobody at the Mac.
//!
//! - **[`look`]** makes a read on a thread of its own and waits up to [`WAIT`] for it. One that hasn't answered is
//!   left out, and nothing looks at the same key again until it has, so nothing piles up behind it. The
//!   extensions' own start keeps the same rule (extensions/mod.rs, `looked_up`).
//! - **[`Watch`]** makes the folders still out a Needs you record for the machine's person, `health/folders`: which
//!   folders, and the fix (on a Mac, pointman-node's switch for that folder in Files & Folders, the narrow grant;
//!   Full Disk Access only as a last resort: patchbay, thread 1018 [18801]). It clears when the last one answers; part `folders` is
//!   failing meanwhile.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use tracing::{info, warn};

use crate::health::common::{tilde, Part};
use crate::needlink::{clean, NeedRecord, NeedSink};

/// The longest a look is waited for.
pub const WAIT: Duration = Duration::from_secs(3);
/// How often the watch reads what's out.
pub const EVERY: Duration = Duration::from_secs(15);
/// Its record, under the machine.
pub const KEY: &str = "health/folders";
pub const PART: &str = "folders";

/// The looks still out, by key: the folder each reads, and since when.
static OUT: LazyLock<Mutex<BTreeMap<String, (PathBuf, Instant)>>> = LazyLock::new(Default::default);

/// Takes a look's key off [`OUT`] when its read returns, or panics.
struct Back(String, Duration);

impl Drop for Back {
    fn drop(&mut self) {
        if let Some((what, since)) = OUT.lock().unwrap().remove(&self.0) {
            if since.elapsed() >= self.1 {
                info!("folders: {} answered after {:.0?}", what.display(), since.elapsed());
            }
        }
    }
}

/// `read` on a thread of its own, waited for up to `wait`: its answer, or None when it hasn't answered by then or
/// the last look with this `key` is still out. `what` is the folder it reads, as the record says it.
pub fn look<T: Send + 'static>(
    key: &str,
    what: &Path,
    wait: Duration,
    read: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    {
        let mut out = OUT.lock().unwrap();
        if out.contains_key(key) {
            return None; // its last look hasn't come back
        }
        out.insert(key.to_string(), (what.to_path_buf(), Instant::now()));
    }
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let back = Back(key.to_string(), wait);
    let spawned = std::thread::Builder::new().name("pointman-look".into()).spawn(move || {
        let _back = back;
        let _ = tx.send(read());
    });
    if let Err(e) = spawned {
        OUT.lock().unwrap().remove(key);
        warn!("folders: no thread to read {} on: {e}", what.display());
        return None;
    }
    match rx.recv_timeout(wait) {
        Ok(got) => Some(got),
        Err(_) => {
            warn!(
                "folders: {} didn't answer in {wait:?} (macOS asking whether the node may open it?): left out until \
                 it does",
                what.display()
            );
            None
        }
    }
}

/// The folders whose looks have been out for `longer` than this, each once, oldest first.
pub fn waiting(longer: Duration) -> Vec<PathBuf> {
    let out = OUT.lock().unwrap();
    let mut old: Vec<(Instant, PathBuf)> =
        out.values().filter(|(_, since)| since.elapsed() >= longer).map(|(w, s)| (*s, w.clone())).collect();
    old.sort();
    let mut said: Vec<PathBuf> = vec![];
    for (_, w) in old {
        if !said.contains(&w) {
            said.push(w);
        }
    }
    said
}

/// The folder macOS guards that `path` is in, as people say it (`~/Documents`, iCloud Drive), on a Mac; None
/// elsewhere, or for a path outside them.
pub fn guarded_folder(path: &Path, home: &Path) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let at_home = [
        ("Documents", "~/Documents"),
        ("Desktop", "~/Desktop"),
        ("Downloads", "~/Downloads"),
        ("Library/Mobile Documents", "iCloud Drive"),
        ("Library/CloudStorage", "a cloud drive"),
    ];
    let found = at_home.iter().find(|(rel, _)| path.starts_with(home.join(rel))).map(|(_, said)| said.to_string());
    found.or_else(|| path.starts_with("/Volumes").then(|| "another volume".to_string()))
}

/// Why a folder can't be used now, with the fix: what a spawn or wake into it says.
pub fn not_answering(folder: &str) -> String {
    if cfg!(target_os = "macos") {
        format!(
            "{folder} didn't answer in {}s: macOS is asking on this Mac's screen whether pointman-node may open it. \
             Allow it there, or turn on pointman-node's switch for that folder in System Settings › Privacy & Security \
             › Files & Folders, or use a folder outside Documents, Desktop and Downloads (agents start in ~/agents)",
            WAIT.as_secs()
        )
    } else {
        format!("{folder} didn't answer in {}s (a network mount that has gone?)", WAIT.as_secs())
    }
}

/// [`look`] at one extension's folder in `dir`, with `read(dir, id)`: every scan of that folder (its harness, its
/// behaviour, its health) shares the one key, so a single look at it is out at a time.
pub fn extension<T: Send + 'static>(
    dir: &Path,
    id: &str,
    read: impl FnOnce(&Path, &str) -> T + Send + 'static,
) -> Option<T> {
    let (d, of) = (dir.to_path_buf(), id.to_string());
    look(&format!("extension {}", dir.join(id).display()), &shown(dir, id), WAIT, move || read(&d, &of))
}

/// An extension's folder as a record should say it: where its link in `dir` points (reading the link itself, never
/// what's behind it), else the folder.
pub fn shown(dir: &Path, id: &str) -> PathBuf {
    let at = dir.join(id);
    match std::fs::read_link(&at) {
        Ok(to) if to.is_absolute() => to,
        Ok(to) => dir.join(to),
        Err(_) => at,
    }
}

/// [`waiting`], followed every [`EVERY`]: a Needs you record while any folder hasn't answered in [`WAIT`].
pub struct Watch {
    machine: String,
    exe: PathBuf,
    home: PathBuf,
    mac: bool,
    sink: Arc<dyn NeedSink>,
    seen: Mutex<Vec<PathBuf>>,
}

impl Watch {
    pub fn new(machine: String, exe: PathBuf, home: PathBuf, sink: Arc<dyn NeedSink>) -> Arc<Watch> {
        Arc::new(Watch { machine, exe, home, mac: cfg!(target_os = "macos"), sink, seen: Mutex::default() })
    }

    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                me.take(waiting(WAIT));
                tokio::time::sleep(EVERY).await;
            }
        });
    }

    /// The folders out now: the record is raised (or said again) when they change, and cleared when none are.
    pub fn take(&self, out: Vec<PathBuf>) {
        let mut seen = self.seen.lock().unwrap();
        if *seen == out {
            return;
        }
        if out.is_empty() {
            info!("folders: every one answers again: its record is cleared");
            self.sink.clear(KEY);
        } else {
            warn!("folders: {} not answering: a Needs you record for {}'s person", self.said(&out), self.machine);
            self.sink.set(self.record(&out));
        }
        *seen = out;
    }

    fn said(&self, out: &[PathBuf]) -> String {
        let names: Vec<String> = out.iter().map(|p| tilde(p, &self.home)).collect();
        match names.as_slice() {
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first} and {} more", rest.len()),
            [] => String::new(),
        }
    }

    fn record(&self, out: &[PathBuf]) -> NeedRecord {
        let (m, folders) = (&self.machine, self.said(out));
        let (title, msg) = if self.mac {
            (
                format!("{m}'s node is waiting for macOS to let it open {folders}"),
                format!(
                    "macOS is asking on {m}'s screen whether pointman-node may open {folders}, and nobody has answered. \
                     The node leaves out what's there and carries on. Click Allow there, or turn on pointman-node's \
                     switch for that folder in System Settings › Privacy & Security › Files & Folders, or move what's \
                     there out of the folder. A signed node build keeps the answer across upgrades. Full Disk Access \
                     ({}) works too, but it also opens Mail, Messages and Safari to every agent here: only as a last \
                     resort. This clears itself once the folder answers.",
                    tilde(&self.exe, &self.home)
                ),
            )
        } else {
            (
                format!("{m}'s node can't read {folders}"),
                format!(
                    "{folders} hasn't answered on {m} in over {WAIT:?} (a network mount that has gone?). The node \
                     leaves out what's there and carries on. This clears itself once it answers."
                ),
            )
        };
        NeedRecord {
            key: KEY.into(),
            state: "blocked",
            kind: Some("setup".into()),
            app: Some("pointman-node".into()),
            title: clean(&title, 192),
            msg: Some(clean(&msg, 2048)),
        }
    }

    /// Part `folders`: failing, naming them, while any is out; None otherwise.
    pub fn part(&self) -> Option<Part> {
        let seen = self.seen.lock().unwrap();
        (!seen.is_empty()).then(|| {
            Part::new(PART, "service").name("folders the node reads").state("failing").why(Some(format!(
                "{} not answering{}",
                self.said(&seen),
                if self.mac { ": pointman-node's switch in Files & Folders fixes it" } else { "" }
            )))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    /// A read that waits until the test answers it, as macOS holds one while it asks.
    fn held() -> (mpsc::Sender<()>, impl FnOnce() -> &'static str + Send + 'static) {
        let (tx, rx) = mpsc::channel::<()>();
        (tx, move || {
            let _ = rx.recv();
            "read"
        })
    }

    fn gone(key: &str) {
        let until = Instant::now() + Duration::from_secs(5);
        while OUT.lock().unwrap().contains_key(key) {
            assert!(Instant::now() < until, "{key}'s look never came back");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// James, thread 1018 [18726]: one folder that doesn't answer never holds up the node. Its look is left out after
    /// the wait, isn't made again while it's out, and the next look after it answers reads as usual.
    #[test]
    fn a_read_that_does_not_answer_is_left_out_and_not_made_again_until_it_does() {
        let at = Path::new("/Users/someone/Documents/ext");
        assert_eq!(look("test/quick", at, WAIT, || 7), Some(7));
        let (answer, read) = held();
        let t = Instant::now();
        assert_eq!(look("test/held", at, Duration::from_millis(100), read), None);
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        assert!(waiting(Duration::ZERO).contains(&at.to_path_buf()));
        let ran = Arc::new(AtomicBool::new(false));
        let r = ran.clone();
        let t = Instant::now();
        assert_eq!(look("test/held", at, WAIT, move || r.store(true, Ordering::SeqCst)), None);
        assert!(t.elapsed() < Duration::from_millis(50) && !ran.load(Ordering::SeqCst), "made again while out");
        answer.send(()).unwrap();
        gone("test/held");
        assert_eq!(look("test/held", at, WAIT, || "again"), Some("again"));
    }

    /// MB-612 (James, thread 1018 [18974]): a spawn or wake into a folder that doesn't answer fails at once, saying
    /// how to fix it, rather than waiting on macOS's question.
    #[test]
    fn an_agents_folder_that_does_not_answer_fails_its_spawn_with_the_fix() {
        let d = std::env::temp_dir().join(format!("mb-guarded-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let folder = d.join("Documents/agent");
        let (answer, read) = held();
        assert_eq!(look(&format!("folder {}", folder.display()), &folder, Duration::from_millis(10), read), None);
        let t = Instant::now();
        let e = crate::wakes::agent_folder(folder.to_str().unwrap()).unwrap_err();
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        assert!(e.contains("didn't answer") && e.contains(folder.to_str().unwrap()), "{e}");
        if cfg!(target_os = "macos") {
            assert!(e.contains("Files & Folders") && e.contains("~/agents"), "{e}");
        }
        answer.send(()).unwrap();
        gone(&format!("folder {}", folder.display()));
        assert!(crate::wakes::agent_folder(folder.to_str().unwrap()).unwrap().ends_with("Documents/agent"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_guarded_folder_is_named_as_people_say_it() {
        let home = Path::new("/Users/j");
        let said = |p: &str| guarded_folder(Path::new(p), home);
        if cfg!(target_os = "macos") {
            assert_eq!(said("/Users/j/Documents/youtube").as_deref(), Some("~/Documents"));
            assert_eq!(said("/Users/j/Library/Mobile Documents/x").as_deref(), Some("iCloud Drive"));
            assert_eq!(said("/Volumes/T7/media").as_deref(), Some("another volume"));
        }
        assert_eq!(said("/Users/j/agents/scout"), None);
        assert_eq!(said("/Users/j/.local/share/x"), None);
    }

    #[test]
    fn waiting_names_each_folder_once_and_only_after_the_wait() {
        let at = Path::new("/Volumes/gone/ext");
        let (a1, r1) = held();
        let (a2, r2) = held();
        assert_eq!(look("test/w1", at, Duration::from_millis(20), r1), None);
        assert_eq!(look("test/w2", at, Duration::from_millis(20), r2), None);
        assert_eq!(waiting(Duration::ZERO).iter().filter(|p| p.as_path() == at).count(), 1);
        assert!(!waiting(Duration::from_secs(3600)).contains(&at.to_path_buf()));
        a1.send(()).unwrap();
        a2.send(()).unwrap();
        gone("test/w1");
        gone("test/w2");
        assert!(!waiting(Duration::ZERO).contains(&at.to_path_buf()));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_is_shown_where_its_link_points_without_looking_behind_it() {
        let d = std::env::temp_dir().join(format!("mb-guarded-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("plain")).unwrap();
        std::os::unix::fs::symlink("/Users/someone/Documents/deploy/ext/od", d.join("od")).unwrap();
        std::os::unix::fs::symlink("plain", d.join("rel")).unwrap();
        assert_eq!(shown(&d, "od"), PathBuf::from("/Users/someone/Documents/deploy/ext/od"));
        assert_eq!(shown(&d, "rel"), d.join("plain"));
        assert_eq!(shown(&d, "plain"), d.join("plain"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[derive(Default)]
    struct Calls(Mutex<Vec<(String, Option<NeedRecord>)>>);

    impl NeedSink for Calls {
        fn set(&self, need: NeedRecord) {
            self.0.lock().unwrap().push((need.key.clone(), Some(need)));
        }
        fn clear(&self, prefix: &str) {
            self.0.lock().unwrap().push((prefix.into(), None));
        }
    }

    fn watch(mac: bool) -> (Arc<Calls>, Watch) {
        let calls = Arc::new(Calls::default());
        let w = Watch {
            machine: "mac-m4".into(),
            exe: "/Users/j/.local/bin/pointman-node".into(),
            home: "/Users/j".into(),
            mac,
            sink: calls.clone(),
            seen: Mutex::default(),
        };
        (calls, w)
    }

    /// The record names the folder and the one fix, is said again only when the folders change, and clears itself.
    #[test]
    fn a_folder_still_out_is_a_needs_you_record_until_it_answers() {
        let (calls, w) = watch(true);
        w.take(vec![]);
        assert!(calls.0.lock().unwrap().is_empty() && w.part().is_none(), "nothing out: nothing said");
        let docs = PathBuf::from("/Users/j/Documents/deploy/ext/od");
        w.take(vec![docs.clone()]);
        w.take(vec![docs.clone()]);
        {
            let got = calls.0.lock().unwrap();
            assert_eq!(got.len(), 1, "said once: {got:?}");
            let need = got[0].1.as_ref().unwrap();
            assert_eq!((need.key.as_str(), need.state), (KEY, "blocked"));
            assert_eq!(need.title, "mac-m4's node is waiting for macOS to let it open ~/Documents/deploy/ext/od");
            let msg = need.msg.as_deref().unwrap();
            // the narrow grant first; Full Disk Access opens Mail, Messages and Safari too (patchbay, 1018 [18801])
            let (narrow, broad) = (msg.find("Files & Folders").unwrap(), msg.find("Full Disk Access").unwrap());
            assert!(
                narrow < broad && msg.contains("last resort") && msg.contains("~/.local/bin/pointman-node"),
                "{msg}"
            );
            assert!(msg.contains("A signed node build keeps the answer"), "{msg}");
        }
        assert_eq!(w.part().unwrap().value()["state"], "failing");
        w.take(vec![docs, PathBuf::from("/Users/j/Desktop/x")]);
        assert!(calls.0.lock().unwrap()[1].1.as_ref().unwrap().title.ends_with("~/Documents/deploy/ext/od and 1 more"));
        w.take(vec![]);
        assert_eq!(calls.0.lock().unwrap()[2], (KEY.to_string(), None));
        assert!(w.part().is_none());
    }

    #[test]
    fn off_a_mac_the_record_says_the_folder_has_not_answered() {
        let (calls, w) = watch(false);
        w.take(vec![PathBuf::from("/mnt/share/ext")]);
        let need = calls.0.lock().unwrap()[0].1.clone().unwrap();
        assert_eq!(need.title, "mac-m4's node can't read /mnt/share/ext");
        assert!(!need.msg.unwrap().contains("Full Disk Access"));
    }
}
