//! Images' copies at sizes on this Mac (`Board::media_sized`): what the server sends for `?w=`, kept as `<sha256>-<w>`
//! in `~/Library/Caches/Pointman Next/images`, as MediaCache.swift keeps them in `Caches/Pointman/images`.
//!
//! Swift's folder grows until the system or Settings › Storage clears it; this one has a cap (`CAP`), as the server's
//! own folder of copies has (renditions.py). Past it, the least recently used go first, down to four fifths of it, as
//! the server evicts; a copy's last use is its file's modified time, set as it's used, so the order holds from one run
//! to the next. Never one used in the last `RECENT`: the screens' asks are what use a copy, so one on screen, or on its
//! way there (handed out, its thumbnail not made yet), is one used a moment ago, as thumbs.rs never lets one on screen
//! go. The folder is read once, the first time a copy lands; a copy handed out and one let go are each under the lock,
//! so one can't be handed out as it goes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use crate::locks::Mutex;
use std::time::{Duration, SystemTime};

/// The most the copies may take on disk: 200 MB. A 160-pixel copy (a Files row's thumbnail) is a WebP of 5–10 KB, so
/// this holds every thumbnail of a board with 20,000 pictures or more, or about a thousand 1280-pixel copies if a
/// screen asks for those; it's Caches, which the system may clear, and the originals (Application Support's
/// `offline`) aren't counted. The server keeps 4 GB of them for every device; Swift doesn't limit its folder.
pub(crate) const CAP: u64 = 200 * 1000 * 1000;
/// A copy used this recently isn't let go, whatever the cap says: it's on screen, or about to be.
const RECENT: Duration = Duration::from_secs(30);
/// A copy's file's time is set again on a use at most this often (the order in memory is kept at every use).
const TOUCH_EVERY: Duration = Duration::from_secs(60);

pub(crate) struct Copies {
    state: Mutex<Kept>,
}

struct Kept {
    dir: PathBuf,
    cap: u64,
    recent: Duration,
    /// each copy here by name: its bytes, and when it was last used
    known: HashMap<String, (u64, SystemTime)>,
    /// their bytes in all
    bytes: u64,
    /// the folder has been read (the first time a copy landed), and is being read now
    scanned: bool,
    scanning: bool,
}

impl Default for Copies {
    fn default() -> Copies {
        Copies::new(default_dir())
    }
}

/// `~/Library/Caches/Pointman Next/images`: the app's own folder in Caches, as Swift's is `Caches/Pointman/images`.
fn default_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join("Library/Caches/Pointman Next/images")
}

impl Copies {
    pub(crate) fn new(dir: PathBuf) -> Copies {
        Copies {
            state: Mutex::new(Kept {
                dir,
                cap: CAP,
                recent: RECENT,
                known: HashMap::new(),
                bytes: 0,
                scanned: false,
                scanning: false,
            }),
        }
    }

    /// Keeps them in `dir` from now on (tests, and the folder read again).
    pub(crate) fn set_dir(&self, dir: PathBuf) {
        let mut k = self.state.lock().unwrap();
        k.dir = dir;
        k.known.clear();
        (k.bytes, k.scanned, k.scanning) = (0, false, false);
    }

    #[cfg(test)]
    pub(crate) fn set_cap(&self, cap: u64, recent: Duration) {
        let mut k = self.state.lock().unwrap();
        (k.cap, k.recent) = (cap, recent);
    }

    /// VEL-105 step 5: the folder they're kept in (Settings › Storage measures and clears it)
    pub(crate) fn dir(&self) -> PathBuf {
        self.state.lock().unwrap().dir.clone()
    }

    /// Settings › Storage emptied the folder: nothing's known here any more, and it's read again with the next copy.
    pub(crate) fn forget(&self) {
        let mut k = self.state.lock().unwrap();
        k.known.clear();
        (k.bytes, k.scanned) = (0, false);
    }

    /// Where a copy goes.
    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.state.lock().unwrap().dir.join(name)
    }

    /// The copy, if it's here: used now.
    pub(crate) fn hit(&self, name: &str) -> Option<PathBuf> {
        let mut k = self.state.lock().unwrap();
        let path = k.dir.join(name);
        let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
        let now = SystemTime::now();
        let touched = k.known.get(name).map(|(_, at)| *at);
        if touched.is_none_or(|at| now.duration_since(at).unwrap_or_default() >= TOUCH_EVERY) {
            touch(&path, now);
        }
        let len = meta.len();
        let was = k.known.insert(name.to_string(), (len, now)).map(|(b, _)| b);
        // the folder not read yet: it's counted then
        if k.scanned {
            k.bytes = (k.bytes + len).saturating_sub(was.unwrap_or(0));
        }
        Some(path)
    }

    /// A copy that has just landed (its bytes `len`): counted and used now, then the folder kept under its cap.
    pub(crate) fn landed(&self, name: &str, len: u64) {
        {
            let mut k = self.state.lock().unwrap();
            let was = k.known.insert(name.to_string(), (len, SystemTime::now())).map(|(b, _)| b);
            if k.scanned {
                k.bytes = (k.bytes + len).saturating_sub(was.unwrap_or(0));
            }
        }
        self.trim();
    }

    /// Past the cap: the least recently used go, down to four fifths of it, never one used in the last `recent`. The
    /// folder is read first, the first time (not under the lock: a screen's ask doesn't wait for it).
    fn trim(&self) {
        let read = {
            let mut k = self.state.lock().unwrap();
            if k.scanned || k.scanning {
                None
            } else {
                k.scanning = true;
                Some(k.dir.clone())
            }
        };
        if let Some(dir) = read {
            let found = scan(&dir);
            let mut k = self.state.lock().unwrap();
            for (name, (len, at)) in found {
                let e = k.known.entry(name).or_insert((len, at));
                // used since it was read: that use stands
                if e.1 < at {
                    *e = (len, at);
                }
            }
            k.bytes = k.known.values().map(|(len, _)| len).sum();
            (k.scanned, k.scanning) = (true, false);
        }
        let mut k = self.state.lock().unwrap();
        if !k.scanned || k.bytes <= k.cap {
            return;
        }
        let keep_from = SystemTime::now().checked_sub(k.recent).unwrap_or(SystemTime::UNIX_EPOCH);
        let mut oldest: Vec<(SystemTime, String)> =
            k.known.iter().filter(|(_, (_, at))| *at < keep_from).map(|(n, (_, at))| (*at, n.clone())).collect();
        oldest.sort();
        let target = k.cap / 5 * 4;
        for (_, name) in oldest {
            if k.bytes <= target {
                break;
            }
            let path = k.dir.join(&name);
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                // can't go (its folder's locked, say): kept, and counted
                Err(_) => continue,
            }
            if let Some((len, _)) = k.known.remove(&name) {
                k.bytes -= len;
            }
        }
    }

    /// The copies counted and their bytes (tests).
    #[cfg(test)]
    pub(crate) fn counted(&self) -> (usize, u64) {
        let k = self.state.lock().unwrap();
        (k.known.len(), k.bytes)
    }
}

/// The copies in the folder: each one's bytes and modified time (its last use). Files written aside (`.<name>.part-…`)
/// aren't copies.
fn scan(dir: &Path) -> HashMap<String, (u64, SystemTime)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return HashMap::new() };
    entries
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().to_string_lossy().to_string();
            let meta = e.metadata().ok().filter(|m| m.is_file() && !name.starts_with('.'))?;
            Some((name, (meta.len(), meta.modified().unwrap_or(SystemTime::UNIX_EPOCH))))
        })
        .collect()
}

/// Its file's modified time set to `at`: its last use, for the next run's order.
fn touch(path: &Path, at: SystemTime) {
    if let Ok(f) = std::fs::File::options().append(true).open(path) {
        let _ = f.set_modified(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("next-live-copies-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A copy of `len` bytes in `dir`, last used `ago`.
    fn copy(dir: &Path, name: &str, len: usize, ago: Duration) {
        let path = dir.join(name);
        std::fs::write(&path, vec![b'x'; len]).unwrap();
        touch(&path, SystemTime::now() - ago);
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut n: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        n.sort();
        n
    }

    const MIN: Duration = Duration::from_secs(60);

    #[test]
    fn the_folder_is_read_once_and_the_least_recently_used_go_first_down_to_four_fifths() {
        let dir = folder("order");
        // a, the oldest, … e; and a copy being written aside, which isn't one
        for (i, n) in ["a", "b", "c", "d", "e"].into_iter().enumerate() {
            copy(&dir, n, 100, MIN * (10 - i as u32));
        }
        copy(&dir, ".f.part-1-0", 5000, MIN * 20);
        let copies = Copies::new(dir.clone());
        copies.set_cap(450, Duration::from_secs(10));
        // b used now (a row on screen): it isn't the second to go any more
        assert_eq!(copies.hit("b"), Some(dir.join("b")));
        assert_eq!(copies.hit("nope"), None);
        copy(&dir, "f", 100, Duration::ZERO);
        copies.landed("f", 100);
        // 600 past 450: down to 360, a then c then d going (b used a moment ago, e and f newer)
        assert_eq!(names(&dir), [".f.part-1-0", "b", "e", "f"]);
        assert_eq!(copies.counted(), (3, 300), "the part file isn't counted");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_copys_use_is_its_files_time_so_the_order_holds_from_one_run_to_the_next() {
        let dir = folder("runs");
        for (i, n) in ["a", "b", "c"].into_iter().enumerate() {
            copy(&dir, n, 100, MIN * (10 - i as u32));
        }
        // this run: a, the oldest, used
        let run = Copies::new(dir.clone());
        assert!(run.hit("a").is_some());
        let at = std::fs::metadata(dir.join("a")).unwrap().modified().unwrap();
        assert!(SystemTime::now().duration_since(at).unwrap() < Duration::from_secs(5), "its time set as it's used");
        // the next run: b is the least recently used (400 past 375: down to 300, one going)
        let next = Copies::new(dir.clone());
        next.set_cap(375, Duration::ZERO);
        copy(&dir, "d", 100, Duration::ZERO);
        next.landed("d", 100);
        assert_eq!(names(&dir), ["a", "c", "d"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn none_used_a_moment_ago_goes_whatever_the_cap() {
        let dir = folder("recent");
        for n in ["a", "b", "c"] {
            copy(&dir, n, 100, Duration::from_secs(1));
        }
        let copies = Copies::new(dir.clone());
        copies.set_cap(100, Duration::from_secs(30));
        copy(&dir, "d", 100, Duration::ZERO);
        copies.landed("d", 100);
        assert_eq!(names(&dir), ["a", "b", "c", "d"], "all on screen, or about to be");
        assert_eq!(copies.counted(), (4, 400));
        std::fs::remove_dir_all(&dir).ok();
    }
}
