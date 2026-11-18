//! The disk home is on, watched (MB-746; cairn, thread 25476 [28364]): mac-m4 filled its disk again and again in
//! October (19, 20, 21, 22, 25 and twice on 30 Oct: MB-597, MB-634, MB-732, MB-744), and each time nobody knew until
//! builds, renders and push checks died. On 30 Oct it went from 96 GB free at 05:42 UTC to none at 13:27.
//!
//! - **A reading every minute:** the room this user has left on home's volume (`statvfs`'s `f_bavail`; on a Mac,
//!   /System/Volumes/Data), kept for an hour, so the part says how fast it's going.
//! - **GB are decimal** (10⁹ bytes), as core's node list (reports.rs's `disk_free_gb`) and Finder count them: the part
//!   once said GiB as "GB", so nixos's said 48 GB beside the node list's 51.7 (MB-773; shipwright, [29549]).
//! - **Part `disk`:** "45 GB free, −12 GB in the last hour", and `failing` under 20 GB. While the record is up it
//!   names the line too ("48.1 GB free, under the 50 GB warning line"): the part stays `ok` until it fails, and
//!   "48 GB free, ok" beside a 50 GB line read as a broken warning (MB-773).
//! - **A Needs you record,** `health/disk`, for the machine's person while it's under 50 GB: core's part states have
//!   no warning, so the card is the warning. It clears 2 GB over the line, so a reading near it doesn't flap. Its
//!   words change only by a whole GB or a new measure, never with the minute's readings: core keeps a new version
//!   of a record whose words change, and Dismiss hides only the one it was pressed on (MB-616; cairn's review,
//!   [28549]). The GB it says moves only once a reading is clear of it, so a disk at 19.0 GB with swap and temp
//!   files coming and going doesn't say 19, 18, 19 ([`shown`]; cairn, [28597]). 50 and 20 because one node test
//!   build takes 15–22 GB: at 50 there's still room for two and a render (cairn, [28377]).
//! - **The lines are node settings,** `node.disk_warn_gb` and `node.disk_fail_gb` (nodetoml.rs), read again at
//!   each reading, so a small disk (the Air) sets its own, and a line set over the room left shows it working.
//! - **What grew:** `du -skx` of each folder in home, ~/Library/Developer, ~/Library/Caches (Go's build cache,
//!   Playwright's browsers, Homebrew, pip) and the temp folders: the blocks each holds, since a sparse file's length
//!   lies. At background priority (`taskpolicy -b` on a Mac, `ionice -c 3` on Linux), as du's work is metadata
//!   reads, which `nice` alone doesn't slow. Every [`MEASURE_EVERY`] under the warning, and every
//!   [`MEASURE_NEAR_EVERY`] in the 20 GB over it, so there's one to compare with when the warning comes. Under the
//!   warning, the three that grew most since the measure before are named in the part and the record, and so is
//!   how much of the drop isn't in the folders measured (simulator runtimes, swap, snapshots, the rest of ~/Library).
//! - **Two measures are compared only where du ran the same way** both times: the same exit and the same number of
//!   lines on stderr. A locked screen fails ~/Documents' reads with EPERM for minutes, and a total from then is low.
//! - **Left out, as reading them can ask the person at the screen or hang on sandboxd:** the rest of ~/Library
//!   (other apps' containers, iCloud, Mail), ~/Pictures, ~/Music, ~/Movies and the Trash; and ~/Documents,
//!   ~/Desktop and ~/Downloads unless an agent works in one, since the node reads it already then. On mac-m4 on
//!   30 Oct: du took 134 s over ~/Documents (1.2 TB), 31 s over the temp folders and ~/Library/Developer, and 37 s
//!   over ~/Library/Caches (31 GB, 2,996 "not permitted" lines and no prompt).
//! - A change (the record up or down, failing or not) sends the health report at once.

use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::{info, warn};

use super::common::{tilde, Part, Runner, System};
use crate::needlink::{clean, NeedRecord, NeedSink};

/// How often it's read.
pub const EVERY: Duration = Duration::from_secs(60);
/// How often, at most, what the folders hold is measured under the warning…
pub const MEASURE_EVERY: Duration = Duration::from_secs(15 * 60);
/// …and in the [`NEAR_GB`] over it.
pub const MEASURE_NEAR_EVERY: Duration = Duration::from_secs(60 * 60);
const NEAR_GB: f64 = 20.0;
/// How far back its readings go, for the change it names.
const KEPT: Duration = Duration::from_secs(60 * 60);
/// The longest one folder's `du` may take.
const DU_FOR: Duration = Duration::from_secs(10 * 60);
/// Decimal, as the node list and Finder count (MB-773).
const GB: u64 = 1_000_000_000;
/// Under this (GB) its record is raised, and under this it fails, unless node.toml says otherwise.
pub const WARN_GB: f64 = 50.0;
pub const FAIL_GB: f64 = 20.0;
/// Back over the warning by this much (GB), the record clears.
const CLEAR_MARGIN_GB: f64 = 2.0;
/// How far a reading must be past the whole GB the record says, either way, before it says another.
const SHOWN_MARGIN: u64 = GB / 4;
/// Growth under this (KiB, 100 MB) isn't worth naming.
const GREW_AT_LEAST_KB: u64 = GB / 10 / 1024;
/// Its record, under the machine.
pub const KEY: &str = "health/disk";
pub const PART: &str = "disk";
/// Folders in home that aren't measured (see the module's notes).
const LEFT_OUT: [&str; 5] = ["Library", "Pictures", "Music", "Movies", ".Trash"];

/// Where the record goes up and the part fails, in bytes free.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lines {
    pub warn: u64,
    pub fail: u64,
}

impl Lines {
    /// A warning line under the failing one is taken as that one, so a failing disk always has its card.
    pub fn gb(warn: f64, fail: f64) -> Lines {
        let (warn, fail) = ((warn * GB as f64) as u64, (fail * GB as f64) as u64);
        Lines { warn: warn.max(fail), fail }
    }

    /// node.toml's `disk_warn_gb` and `disk_fail_gb`, each [`WARN_GB`] and [`FAIL_GB`] when unset.
    pub fn of(t: &crate::nodetoml::NodeToml) -> Lines {
        Lines::gb(t.disk_warn_gb.unwrap_or(WARN_GB), t.disk_fail_gb.unwrap_or(FAIL_GB))
    }

    /// The file's, or the defaults when it can't be read (node health's `node/awake` says why).
    pub fn read(file: &Path) -> Lines {
        crate::nodetoml::read(file).map(|t| Lines::of(&t)).unwrap_or_default()
    }

    fn clear(&self) -> u64 {
        self.warn + (CLEAR_MARGIN_GB * GB as f64) as u64
    }

    /// Under this, the folders are measured, so there's one to compare with once it's under the warning.
    fn measure(&self) -> u64 {
        self.warn + (NEAR_GB * GB as f64) as u64
    }
}

impl Default for Lines {
    fn default() -> Lines {
        Lines::gb(WARN_GB, FAIL_GB)
    }
}

/// The room this user has left on the volume `path` is on, in bytes.
#[cfg(unix)]
pub fn free(path: &Path) -> Result<u64, String> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| "a path with a NUL in it".to_string())?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: a NUL-terminated path and a statvfs to fill
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return Err(format!("statvfs {}: {}", path.display(), std::io::Error::last_os_error()));
    }
    Ok(s.f_bavail as u64 * s.f_frsize as u64)
}

#[cfg(windows)]
pub fn free(path: &Path) -> Result<u64, String> {
    crate::compat::free_bytes(path).map_err(|e| format!("free space on {}: {e}", path.display()))
}

/// Bytes as people read them: whole GB from 10 GB, else to a tenth.
fn size(b: u64) -> String {
    let g = b as f64 / GB as f64;
    if g >= 9.95 {
        format!("{g:.0} GB")
    } else {
        format!("{g:.1} GB")
    }
}

/// Bytes to a tenth of a GB, rounded down: the room left while the record is up, so it never reads as the line it's
/// under ("19.9 GB free, under the 20 GB warning line", where [`size`] says 20).
fn tenths_down(b: u64) -> String {
    format!("{:.1} GB", (b / (GB / 10)) as f64 / 10.0)
}

/// A change in bytes, signed: "−12 GB", "+0.4 GB".
fn change(d: i64) -> String {
    format!("{}{}", if d < 0 { "−" } else { "+" }, size(d.unsigned_abs()))
}

/// The whole GB free the record says, with `was` said before: it moves only once `free` is clear of it, under it by
/// [`SHOWN_MARGIN`] or over the next GB by as much, so readings a few hundred MB either side of a GB leave it.
fn shown(was: Option<u64>, free: u64) -> u64 {
    match was {
        Some(g) if free + SHOWN_MARGIN >= g * GB && free < (g + 1) * GB + SHOWN_MARGIN => g,
        _ => free / GB,
    }
}

/// "in the last hour", or "in the last 25 min" when the readings don't go back that far.
fn over(took: Duration) -> String {
    match took.as_secs() / 60 {
        m if m >= 55 => "in the last hour".into(),
        m => format!("in the last {m} min"),
    }
}

/// One folder's du: what it holds (KiB), and how du ran: its exit, and how many lines it said on stderr (what it
/// couldn't read).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Du {
    pub kb: u64,
    pub code: Option<i32>,
    pub errors: usize,
}

impl Du {
    /// A du that read everything: the tests' way to make one.
    #[cfg(test)]
    pub fn clean(kb: u64) -> Du {
        Du { kb, code: Some(0), errors: 0 }
    }

    /// Whether two of a folder's measures can be compared: du ran the same way both times.
    fn same_way(&self, other: &Du) -> bool {
        (self.code, self.errors) == (other.code, other.errors)
    }
}

/// A measure of the folders: when, the room left then (the reading before it ended), and each folder's du.
#[derive(Debug, Clone, PartialEq)]
pub struct Measure {
    pub at: Instant,
    pub free: Option<u64>,
    pub du: BTreeMap<PathBuf, Du>,
}

/// `du -sk`'s total: the first word of its last line. du says what it couldn't read on stderr and exits 1, and its
/// total still counts the rest.
fn parse_du(out: &str) -> Option<u64> {
    out.lines().rev().find(|l| !l.trim().is_empty())?.split_whitespace().next()?.parse().ok()
}

/// What du runs under, so it slows nothing else: `taskpolicy -b` on a Mac (background I/O and CPU), `ionice -c 3`
/// and `nice` on Linux where ionice is there, else `nice` alone.
pub fn background() -> Vec<String> {
    let on_path = |name: &str| {
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
    };
    let words: &[&str] = if cfg!(target_os = "macos") && Path::new("/usr/sbin/taskpolicy").is_file() {
        &["/usr/sbin/taskpolicy", "-b"]
    } else if on_path("ionice") {
        &["ionice", "-c", "3", "nice", "-n", "15"]
    } else {
        &["nice", "-n", "15"]
    };
    words.iter().map(|w| w.to_string()).collect()
}

/// Each folder's du, `du -skx` under `slow` ([`background`]): the blocks it holds and how du ran. One du can't
/// finish, or that prints no total, is left out.
pub fn measure(runner: &dyn Runner, slow: &[String], folders: &[PathBuf]) -> BTreeMap<PathBuf, Du> {
    let mut out = BTreeMap::new();
    for f in folders {
        let argv: Vec<String> =
            slow.iter().cloned().chain(["du".into(), "-skx".into(), f.display().to_string()]).collect();
        match runner.run(&argv, None, DU_FOR) {
            Ok(r) => match parse_du(&r.stdout) {
                Some(kb) => {
                    let errors = r.stderr.lines().filter(|l| !l.trim().is_empty()).count();
                    out.insert(f.clone(), Du { kb, code: r.code, errors });
                }
                None => warn!("disk: du {} said {:?}", f.display(), r.tail(200)),
            },
            Err(e) => warn!("disk: du {} didn't finish: {e}", f.display()),
        }
    }
    out
}

/// What's measured: each folder in `home` but those left out (see the module's notes), ~/Library/Developer and
/// ~/Library/Caches, and the temp folders. A guarded folder (~/Documents) is measured only with an agent's folder
/// in it.
pub fn folders(home: &Path, agents: &[PathBuf], temp: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = vec![];
    for e in std::fs::read_dir(home).into_iter().flatten().flatten() {
        // a folder, not a link to one (file_type doesn't follow links)
        if !e.file_type().is_ok_and(|t| t.is_dir()) || LEFT_OUT.contains(&&*e.file_name().to_string_lossy()) {
            continue;
        }
        let p = e.path();
        if crate::guarded::guarded_folder(&p, home).is_some() && !agents.iter().any(|a| a.starts_with(&p)) {
            continue;
        }
        out.push(p);
    }
    for lib in ["Library/Developer", "Library/Caches"].map(|l| home.join(l)) {
        if lib.is_dir() {
            out.push(lib);
        }
    }
    for t in temp {
        if t.is_dir() && !out.iter().any(|o| t.starts_with(o) || o.starts_with(t)) {
            out.push(t.clone());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// This machine's temp folders: the node's own (`TMPDIR`) and the shared one.
pub fn temp_folders() -> Vec<PathBuf> {
    let shared = if cfg!(target_os = "macos") { "/private/tmp" } else { "/tmp" };
    let mut out: Vec<PathBuf> =
        [std::env::temp_dir(), PathBuf::from(shared)].into_iter().map(|p| p.canonicalize().unwrap_or(p)).collect();
    out.dedup();
    out
}

/// Each folder's change from `before` to `now` (KiB): only those measured both times, by a du that ran the same
/// way. With `all`, whether every folder of both was.
fn changes(before: &BTreeMap<PathBuf, Du>, now: &BTreeMap<PathBuf, Du>) -> (Vec<(PathBuf, i64)>, bool) {
    let d: Vec<(PathBuf, i64)> = now
        .iter()
        .filter_map(|(p, n)| {
            let b = before.get(p).filter(|b| b.same_way(n))?;
            Some((p.clone(), n.kb as i64 - b.kb as i64))
        })
        .collect();
    let all = d.len() == now.len() && now.len() == before.len();
    (d, all)
}

/// The folders that grew most from `before` to `now`, most first, with by how much (KiB): three at most, each
/// measured both times by a du that ran the same way, and none that grew by less than 100 MB.
pub fn grew(before: &BTreeMap<PathBuf, Du>, now: &BTreeMap<PathBuf, Du>) -> Vec<(PathBuf, u64)> {
    let mut g: Vec<(PathBuf, u64)> = changes(before, now)
        .0
        .into_iter()
        .filter(|(_, d)| *d >= GREW_AT_LEAST_KB as i64)
        .map(|(p, d)| (p, d as u64))
        .collect();
    g.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    g.truncate(3);
    g
}

/// Agents' folders, which the node reads already.
pub type AgentFolders = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

pub struct Watch {
    machine: String,
    home: PathBuf,
    /// node.toml, read again at each reading; None keeps the lines it was made with (tests).
    settings: Option<PathBuf>,
    lines: Mutex<Lines>,
    sink: Arc<dyn NeedSink>,
    agents: AgentFolders,
    on_change: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    /// The last hour's readings: when, and the bytes free.
    readings: VecDeque<(Instant, u64)>,
    last: Option<Result<u64, String>>,
    /// Whether its record is up.
    raised: bool,
    /// While it's up, the whole GB free it says ([`shown`]).
    shown: Option<u64>,
    /// The newest measure, and the one before it.
    latest: Option<Measure>,
    before: Option<Measure>,
    measuring: bool,
}

impl Seen {
    fn failing(&self, lines: &Lines) -> bool {
        matches!(self.last, Some(Ok(free)) if free < lines.fail)
    }

    /// The change over the readings kept, and over how long: None with less than 5 minutes of them.
    fn trend(&self) -> Option<(i64, Duration)> {
        let (t1, f1) = *self.readings.back()?;
        let (t0, f0) = *self.readings.iter().find(|(t, _)| t1.duration_since(*t) <= KEPT)?;
        let took = t1.duration_since(t0);
        (took >= Duration::from_secs(5 * 60)).then_some((f1 as i64 - f0 as i64, took))
    }

    /// "grew most in the last 15 min: ~/Documents +14 GB, /private/tmp +3.1 GB; 9.0 GB of the drop isn't in the
    /// folders measured", once there are two measures. The second half only when every folder was compared and at
    /// least 1 GB of the drop is elsewhere.
    fn grew(&self, home: &Path) -> Option<String> {
        let (b, n) = (self.before.as_ref()?, self.latest.as_ref()?);
        let mut said = vec![];
        let g = grew(&b.du, &n.du);
        if !g.is_empty() {
            let each: Vec<String> =
                g.iter().map(|(p, kb)| format!("{} +{}", tilde(p, home), size(kb * 1024))).collect();
            said.push(format!("grew most {}: {}", over(n.at.duration_since(b.at)), each.join(", ")));
        }
        let (d, all) = changes(&b.du, &n.du);
        if let (true, Some(was), Some(now)) = (all, b.free, n.free) {
            let elsewhere = was as i64 - now as i64 - d.iter().map(|(_, kb)| kb * 1024).sum::<i64>();
            if elsewhere >= GB as i64 {
                said.push(format!("{} of the drop isn't in the folders measured", size(elsewhere as u64)));
            }
        }
        (!said.is_empty()).then(|| said.join("; "))
    }
}

impl Watch {
    pub fn new(
        machine: String,
        home: PathBuf,
        settings: Option<PathBuf>,
        sink: Arc<dyn NeedSink>,
        agents: AgentFolders,
    ) -> Arc<Watch> {
        let lines = Mutex::new(settings.as_deref().map(Lines::read).unwrap_or_default());
        Arc::new(Watch {
            machine,
            home,
            settings,
            lines,
            sink,
            agents,
            on_change: Mutex::default(),
            seen: Mutex::default(),
        })
    }

    /// The lines now.
    fn lines(&self) -> Lines {
        *self.lines.lock().unwrap()
    }

    /// New lines, from the next reading on.
    pub fn set_lines(&self, l: Lines) {
        *self.lines.lock().unwrap() = l;
    }

    /// Called after a reading that put its record up or down, or made it fail or not.
    pub fn on_change(&self, f: Arc<dyn Fn() + Send + Sync>) {
        *self.on_change.lock().unwrap() = Some(f);
    }

    /// Reads it now, then every [`EVERY`], off the runtime's threads; measures the folders while it's low.
    pub fn start(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let (home, file) = (me.home.clone(), me.settings.clone());
                let read = tokio::task::spawn_blocking(move || (free(&home), file.as_deref().map(Lines::read))).await;
                let (r, lines) = read.unwrap_or_else(|e| (Err(e.to_string()), None));
                if let Some(l) = lines {
                    me.set_lines(l);
                }
                me.take(r, Instant::now());
                if me.measure_due(Instant::now()) {
                    let m = me.clone();
                    tokio::task::spawn_blocking(move || {
                        let list = folders(&m.home, &(m.agents)(), &temp_folders());
                        let du = measure(&System, &background(), &list);
                        m.measured(Measure { at: Instant::now(), free: None, du });
                    });
                }
                tokio::time::sleep(EVERY).await;
            }
        });
    }

    /// A reading at `now`: under the warning its record is raised (kept current), at [`CLEAR_MARGIN_GB`] over it
    /// it's cleared, and between the two it stays as it was. No reading changes nothing.
    pub fn take(&self, r: Result<u64, String>, now: Instant) {
        let lines = self.lines();
        let mut seen = self.seen.lock().unwrap();
        let was = (seen.raised, seen.failing(&lines));
        match &r {
            Ok(free) => {
                seen.readings.push_back((now, *free));
                while seen.readings.front().is_some_and(|(t, _)| now.duration_since(*t) > KEPT + EVERY) {
                    seen.readings.pop_front();
                }
                if *free >= lines.measure() {
                    (seen.latest, seen.before) = (None, None); // a later low compares with its own measures
                }
                if *free < lines.warn && !seen.raised {
                    info!(
                        "disk: {} free, under {}: a Needs you record for {}'s person",
                        size(*free),
                        size(lines.warn),
                        self.machine
                    );
                    seen.raised = true;
                } else if *free >= lines.clear() && seen.raised {
                    info!("disk: {} free again: its record is cleared", size(*free));
                    seen.raised = false;
                    self.sink.clear(KEY);
                }
                seen.shown = seen.raised.then(|| shown(seen.shown, *free));
            }
            // said once, not at every reading
            Err(e) if !matches!(&seen.last, Some(Err(was)) if was == e) => warn!("disk: no reading: {e}"),
            Err(_) => {}
        }
        seen.last = Some(r);
        self.keep_record(&seen);
        let changed = (seen.raised, seen.failing(&lines)) != was;
        drop(seen);
        if changed {
            if let Some(f) = self.on_change.lock().unwrap().clone() {
                f();
            }
        }
    }

    /// Whether to measure the folders now: while it's under the warning or near it, none is going, and the last
    /// is [`MEASURE_EVERY`] old (under the warning) or [`MEASURE_NEAR_EVERY`] (near it).
    fn measure_due(&self, now: Instant) -> bool {
        let lines = self.lines();
        let mut seen = self.seen.lock().unwrap();
        let Some(Ok(free)) = seen.last else { return false };
        let every = if free < lines.warn { MEASURE_EVERY } else { MEASURE_NEAR_EVERY };
        let due = free < lines.measure()
            && !seen.measuring
            && seen.latest.as_ref().is_none_or(|m| now.duration_since(m.at) >= every);
        seen.measuring |= due;
        due
    }

    /// A measure of the folders, done: the one before it is what it's compared with.
    pub fn measured(&self, m: Measure) {
        let mut seen = self.seen.lock().unwrap();
        seen.measuring = false;
        if !matches!(seen.last, Some(Ok(free)) if free < self.lines().measure()) {
            return; // there's room again: kept for nothing
        }
        info!("disk: measured {} folders", m.du.len());
        let free = m.free.or(match &seen.last {
            Some(Ok(f)) => Some(*f),
            _ => None,
        });
        seen.before = seen.latest.replace(Measure { free, ..m });
        self.keep_record(&seen);
    }

    /// Its record, kept current while it's up.
    fn keep_record(&self, seen: &Seen) {
        if let (true, Some(Ok(_)), Some(g)) = (seen.raised, &seen.last, seen.shown) {
            self.sink.set(self.record(seen, g));
        }
    }

    /// Whole GB as the record says them: "19 GB", "under 1 GB".
    fn whole(g: u64) -> String {
        match g {
            0 => "under 1 GB".to_string(),
            g => format!("{g} GB"),
        }
    }

    /// "45 GB free, −12 GB in the last hour", and while its record is up, the line it's under (or where it clears, in
    /// the margin over it) and what grew most: the part's words. A failing part says only its room.
    fn words(&self, seen: &Seen, free: u64) -> String {
        let lines = self.lines();
        let named = seen.raised && free >= lines.fail;
        let mut w = format!("{} free", if named { tenths_down(free) } else { size(free) });
        if let Some((d, took)) = seen.trend() {
            w += &format!(", {} {}", change(d), over(took));
        }
        if named {
            w += &if free < lines.warn {
                format!(", under the {} warning line", size(lines.warn))
            } else {
                format!(", its warning clears at {} free", size(lines.clear()))
            };
        }
        if let Some(g) = seen.raised.then(|| seen.grew(&self.home)).flatten() {
            w += &format!("; {g}");
        }
        w
    }

    /// The record, with `g` whole GB free ([`shown`]): only what changes by a whole GB or with a new measure (see the
    /// module's notes).
    fn record(&self, seen: &Seen, g: u64) -> NeedRecord {
        let m = &self.machine;
        let whole = Watch::whole(g);
        let mut has = format!("{whole} free");
        if let Some(g) = seen.grew(&self.home) {
            has += &format!("; {g}");
        }
        let clears = size(self.lines().clear());
        NeedRecord {
            key: KEY.into(),
            state: "blocked",
            kind: Some("setup".into()),
            app: Some("disk".into()),
            title: clean(
                &format!("{m} has {whole} of disk left: builds, renders and test runs fail once it's full"),
                192,
            ),
            msg: Some(clean(
                &format!(
                    "{m}'s disk has {has}. Builds, renders, uploads and test runs fail once it's full. Free some \
                     room: build folders that are done with (`cargo clean`), worktrees no one uses, frame dumps, old \
                     simulators. This clears itself at {clears} free."
                ),
                2048,
            )),
        }
    }

    /// Part `disk`: its room and how fast it's going, failing under the lower line; None before the first reading.
    pub fn part(&self) -> Option<Part> {
        let seen = self.seen.lock().unwrap();
        let p = Part::new(PART, "service").name("disk");
        Some(match seen.last.as_ref()? {
            Ok(free) if *free < self.lines().fail => p.state("failing").why(Some(self.words(&seen, *free))),
            Ok(free) => p.why(Some(self.words(&seen, *free))),
            Err(e) => p.state("unknown").why(Some(format!("no reading: {e}"))),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::health::common::{Fake, Ran};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// What the watch asked of the registry: (key, the record) for a set, (prefix, None) for a clear.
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

    impl Calls {
        fn take(&self) -> Vec<(String, Option<NeedRecord>)> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    fn gb(g: f64) -> Result<u64, String> {
        Ok((g * GB as f64) as u64)
    }

    /// A watch with the lines at 20 and 10 GB, as these tests' numbers are.
    fn watch(calls: Arc<Calls>) -> Arc<Watch> {
        let w = Watch::new("mac-m4".into(), PathBuf::from("/Users/james"), None, calls, Arc::new(Vec::<PathBuf>::new));
        w.set_lines(Lines::gb(20.0, 10.0));
        w
    }

    #[test]
    fn under_20_gb_raises_the_record_under_10_fails_and_at_22_it_clears() {
        let calls = Arc::new(Calls::default());
        let w = watch(calls.clone());
        let kicks = Arc::new(AtomicUsize::new(0));
        let k = kicks.clone();
        w.on_change(Arc::new(move || {
            k.fetch_add(1, Ordering::SeqCst);
        }));
        assert_eq!(w.part(), None, "no part before the first reading");
        let t = Instant::now();
        w.take(gb(45.0), t);
        let ok = w.part().unwrap();
        assert_eq!((ok.id.as_str(), ok.kind.as_str(), ok.state.as_str()), ("disk", "service", "ok"));
        assert_eq!(ok.why.as_deref(), Some("45 GB free"));
        assert!(calls.take().is_empty() && kicks.load(Ordering::SeqCst) == 0);
        // under the warning: the record, for the setup it needs, and the report goes at once; the part stays ok
        w.take(gb(19.4), t);
        let got = calls.take();
        assert_eq!(got.len(), 1);
        let need = got[0].1.clone().unwrap();
        assert_eq!(
            (need.key.as_str(), need.state, need.kind.as_deref(), need.app.as_deref()),
            (KEY, "blocked", Some("setup"), Some("disk"))
        );
        assert_eq!(need.title, "mac-m4 has 19 GB of disk left: builds, renders and test runs fail once it's full");
        let msg = need.msg.unwrap();
        assert!(
            msg.starts_with("mac-m4's disk has 19 GB free.") && msg.contains("clears itself at 22 GB free"),
            "{msg}"
        );
        assert!(crate::needlink::valid_key(KEY));
        assert_eq!((w.part().unwrap().state.as_str(), kicks.load(Ordering::SeqCst)), ("ok", 1));
        // under 10: failing, and the report again
        w.take(gb(8.3), t);
        let failing = w.part().unwrap();
        assert_eq!((failing.state.as_str(), failing.why.as_deref()), ("failing", Some("8.3 GB free")));
        assert_eq!(calls.take()[0].1.as_ref().unwrap().title.split(':').next(), Some("mac-m4 has 8 GB of disk left"));
        assert_eq!(kicks.load(Ordering::SeqCst), 2);
        w.take(gb(0.3), t);
        assert!(calls.take()[0].1.as_ref().unwrap().title.starts_with("mac-m4 has under 1 GB of disk left"));
        // between the lines: the record stays; a failed reading changes nothing
        w.take(gb(21.0), t);
        assert_eq!(kicks.load(Ordering::SeqCst), 3, "not failing now");
        calls.take();
        w.take(Err("statvfs: no such file".into()), t);
        assert!(calls.take().is_empty());
        assert_eq!(w.part().unwrap().state, "unknown");
        // at 22: cleared, once
        w.take(gb(22.5), t);
        w.take(gb(30.0), t);
        assert_eq!(calls.take(), [(KEY.to_string(), None)]);
        assert_eq!(kicks.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn it_says_how_fast_it_s_going() {
        let w = watch(Arc::new(Calls::default()));
        let t = Instant::now();
        w.take(gb(60.0), t);
        assert_eq!(w.part().unwrap().why.as_deref(), Some("60 GB free"));
        w.take(gb(59.0), t + Duration::from_secs(4 * 60));
        assert_eq!(w.part().unwrap().why.as_deref(), Some("59 GB free"), "under 5 minutes of readings: no change yet");
        w.take(gb(54.0), t + Duration::from_secs(30 * 60));
        assert_eq!(w.part().unwrap().why.as_deref(), Some("54 GB free, −6.0 GB in the last 30 min"));
        w.take(gb(48.0), t + Duration::from_secs(60 * 60));
        assert_eq!(w.part().unwrap().why.as_deref(), Some("48 GB free, −12 GB in the last hour"));
        // the first reading is past the hour now: from the 4-minute one on
        w.take(gb(50.4), t + Duration::from_secs(64 * 60));
        assert_eq!(w.part().unwrap().why.as_deref(), Some("50 GB free, −8.6 GB in the last hour"));
    }

    #[test]
    fn under_the_warning_it_names_what_grew_most() {
        let calls = Arc::new(Calls::default());
        let w = watch(calls.clone());
        let t = Instant::now();
        let kb = |l: &[(&str, f64)]| -> BTreeMap<PathBuf, Du> {
            l.iter().map(|(p, g)| (PathBuf::from(p), Du::clean((g * GB as f64 / 1024.0) as u64))).collect()
        };
        // over 40: no measure is wanted
        w.take(gb(45.0), t);
        assert!(!w.measure_due(t));
        w.take(gb(35.0), t);
        assert!(w.measure_due(t), "within 20 GB of the warning");
        assert!(!w.measure_due(t), "one at a time");
        w.measured(Measure {
            at: t,
            free: None,
            du: kb(&[("/Users/james/Documents", 1200.0), ("/private/tmp", 14.0), ("/Users/james/.cache", 30.0)]),
        });
        assert!(!w.measure_due(t + MEASURE_EVERY), "near the warning: hourly");
        assert!(w.measure_due(t + MEASURE_NEAR_EVERY));
        let later = t + MEASURE_NEAR_EVERY;
        w.measured(Measure {
            at: later,
            free: None,
            du: kb(&[
                ("/Users/james/Documents", 1214.0),
                ("/private/tmp", 17.1),
                ("/Users/james/.cache", 30.05),
                ("/Users/james/new", 50.0),
            ]),
        });
        // over the warning: the part doesn't name them
        assert_eq!(w.part().unwrap().why.as_deref(), Some("35 GB free"));
        w.take(gb(18.0), later);
        let why = w.part().unwrap().why.unwrap();
        assert_eq!(
            why,
            "18.0 GB free, −27 GB in the last hour, under the 20 GB warning line; grew most in the last hour: \
             ~/Documents +14 GB, /private/tmp +3.1 GB"
        );
        let msg = calls.take().pop().unwrap().1.unwrap().msg.unwrap();
        assert!(msg.contains("grew most in the last hour: ~/Documents +14 GB, /private/tmp +3.1 GB."), "{msg}");
        // under the warning: every 15 minutes
        assert!(!w.measure_due(later + Duration::from_secs(60)) && w.measure_due(later + MEASURE_EVERY));
        // room again: the measures are dropped, and one that comes back then isn't kept
        w.take(gb(41.0), later);
        assert!(!w.measure_due(later));
        w.measured(Measure { at: later, free: None, du: BTreeMap::new() });
        w.take(gb(18.0), later);
        assert_eq!(
            w.part().unwrap().why.as_deref(),
            Some("18.0 GB free, −27 GB in the last hour, under the 20 GB warning line")
        );
    }

    #[test]
    fn growth_is_three_folders_measured_both_times_by_100_mb_or_more() {
        let m = |l: &[(&str, u64)]| -> BTreeMap<PathBuf, Du> {
            l.iter().map(|(p, k)| (PathBuf::from(p), Du::clean(*k))).collect()
        };
        let before = m(&[("/a", 1_000_000), ("/b", 0), ("/c", 50), ("/d", 10), ("/e", 99_999_999)]);
        let now = m(&[
            ("/a", 3_000_000),
            ("/b", 500_000),
            ("/c", 50 + 97_656),
            ("/d", 10 + 97_655),
            ("/e", 1),
            ("/f", 9_000_000),
        ]);
        assert_eq!(
            grew(&before, &now),
            [(PathBuf::from("/a"), 2_000_000), (PathBuf::from("/b"), 500_000), (PathBuf::from("/c"), 97_656)]
        );
    }

    /// cairn's review [28549]: a du that couldn't read part of a folder (a locked screen's EPERM in ~/Documents) is
    /// compared only with one that ran the same way, so its low total isn't a terabyte of growth next time.
    #[test]
    fn a_du_that_ran_another_way_isn_t_compared() {
        let at = |kb, code, errors| Du { kb, code: Some(code), errors };
        let before: BTreeMap<PathBuf, Du> = [
            (PathBuf::from("/Users/james/Documents"), at(200_000_000, 1, 2)),
            (PathBuf::from("/private/tmp"), at(1_000_000, 1, 3)),
            (PathBuf::from("/Users/james/.cache"), at(1_000_000, 0, 0)),
        ]
        .into();
        let now: BTreeMap<PathBuf, Du> = [
            (PathBuf::from("/Users/james/Documents"), at(1_300_000_000, 0, 0)),
            (PathBuf::from("/private/tmp"), at(4_000_000, 1, 3)),
            (PathBuf::from("/Users/james/.cache"), at(1_500_000, 1, 1)),
        ]
        .into();
        assert_eq!(grew(&before, &now), [(PathBuf::from("/private/tmp"), 3_000_000)]);
        assert!(!changes(&before, &now).1, "not every folder was compared");
    }

    /// The drop that isn't in the folders measured (simulator runtimes, swap, snapshots) is said, once every folder
    /// was compared and it's 1 GB or more.
    #[test]
    fn it_says_how_much_of_the_drop_is_elsewhere() {
        let w = watch(Arc::new(Calls::default()));
        let t = Instant::now();
        let du = |a: u64, b: u64| -> BTreeMap<PathBuf, Du> {
            [(PathBuf::from("/Users/james/a"), Du::clean(a)), (PathBuf::from("/Users/james/b"), Du::clean(b))].into()
        };
        let gb_kb = GB / 1024;
        w.take(gb(39.0), t);
        w.measured(Measure { at: t, free: Some(40 * GB), du: du(10 * gb_kb, 5 * gb_kb) });
        w.measured(Measure { at: t + MEASURE_EVERY, free: Some(29 * GB), du: du(12 * gb_kb, 5 * gb_kb) });
        w.take(gb(19.0), t + MEASURE_EVERY);
        let why = w.part().unwrap().why.unwrap();
        assert!(
            why.ends_with(
                "grew most in the last 15 min: ~/a +2.0 GB; 9.0 GB of the drop isn't in the folders measured"
            ),
            "{why}"
        );
        // all of it in the folders measured: nothing more said
        w.measured(Measure { at: t + 2 * MEASURE_EVERY, free: Some(27 * GB), du: du(14 * gb_kb, 5 * gb_kb) });
        let why = w.part().unwrap().why.unwrap();
        assert!(why.ends_with("grew most in the last 15 min: ~/a +2.0 GB"), "{why}");
    }

    /// cairn's review [28549]: the record keeps the same words over readings a few hundred MB apart, so Dismiss sticks
    /// (core versions a record whose words change); the part still says how fast it's going.
    #[test]
    fn the_record_doesn_t_change_with_the_minute_s_readings() {
        let calls = Arc::new(Calls::default());
        let w = watch(calls.clone());
        let t = Instant::now();
        w.take(gb(19.6), t);
        w.take(gb(19.3), t + Duration::from_secs(10 * 60));
        let got = calls.take();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], got[1], "the same record");
        assert_eq!(
            w.part().unwrap().why.as_deref(),
            Some("19.3 GB free, −0.3 GB in the last 10 min, under the 20 GB warning line")
        );
        w.take(gb(18.7), t + Duration::from_secs(11 * 60));
        assert_ne!(calls.take()[0].1, got[0].1, "a whole GB less: new words");
    }

    /// cairn's review [28597]: a disk sitting at a GB boundary, with swap and temp files coming and going, keeps one
    /// record; the GB it says moves once a reading is a quarter GB clear of it, down or up.
    #[test]
    fn a_reading_at_a_gb_boundary_keeps_one_record() {
        let calls = Arc::new(Calls::default());
        let w = watch(calls.clone());
        let t = Instant::now();
        let said = |readings: &[f64]| -> Vec<String> {
            for g in readings {
                w.take(gb(*g), t);
            }
            let records = calls.take().into_iter().filter_map(|(_, r)| r);
            records.map(|r| r.title.split(" of disk").next().unwrap().to_string()).collect()
        };
        w.take(gb(19.02), t);
        let first = calls.take();
        for g in [18.98, 19.03] {
            w.take(gb(g), t);
            assert_eq!(calls.take(), first, "one record at {g}");
        }
        assert_eq!(said(&[18.76]), ["mac-m4 has 19 GB"]);
        // a quarter GB under it: 18; back up, 18 until a quarter GB over 19
        assert_eq!(
            said(&[18.74, 19.1, 19.24, 19.25, 19.0]),
            ["mac-m4 has 18 GB", "mac-m4 has 18 GB", "mac-m4 has 18 GB", "mac-m4 has 19 GB", "mac-m4 has 19 GB"]
        );
        // a jump says where it is at once; under 1 GB until 1.25
        assert_eq!(
            said(&[12.4, 0.9, 1.2, 1.3]),
            ["mac-m4 has 12 GB", "mac-m4 has under 1 GB", "mac-m4 has under 1 GB", "mac-m4 has 1 GB"]
        );
        // cleared, then raised again: the reading's GB, not the one said before
        assert_eq!(said(&[30.0, 19.1]), ["mac-m4 has 19 GB"]);
    }

    /// MB-773: the part's state stays ok over the fail line, so while its record is up its words name the line, with
    /// the room to a tenth rounded down (never "20 GB free, under the 20 GB warning line"); in the margin over the
    /// line they say where the warning clears; failing, and once cleared, neither.
    #[test]
    fn while_its_record_is_up_the_part_names_the_line() {
        let w = watch(Arc::new(Calls::default()));
        let t = Instant::now();
        let said = |g: f64| {
            w.take(gb(g), t);
            let p = w.part().unwrap();
            (p.state, p.why.unwrap())
        };
        assert_eq!(said(25.0), ("ok".to_string(), "25 GB free".to_string()));
        assert_eq!(said(19.97), ("ok".to_string(), "19.9 GB free, under the 20 GB warning line".to_string()));
        assert_eq!(said(9.0), ("failing".to_string(), "9.0 GB free".to_string()));
        assert_eq!(said(21.0), ("ok".to_string(), "21.0 GB free, its warning clears at 22 GB free".to_string()));
        assert_eq!(said(23.0), ("ok".to_string(), "23 GB free".to_string()), "cleared");
        // what nixos said on 31 Oct, with the default lines: 51.7 GB was "48 GB" in GiB, under a 50 GiB line
        w.set_lines(Lines::default());
        assert_eq!(said(51.7).1, "52 GB free");
        assert_eq!(said(48.1).1, "48.1 GB free, under the 50 GB warning line");
    }

    #[test]
    fn a_warning_line_under_the_failing_one_is_the_failing_one() {
        assert_eq!(Lines::gb(10.0, 20.0), Lines::gb(20.0, 20.0));
        assert_eq!(Lines::gb(50.0, 20.0).warn, 50 * GB);
    }

    #[test]
    fn du_s_total_counts_even_when_it_couldn_t_read_everything() {
        let ran = |code: i32, out: &str, err: &str| {
            Ok(Ran { code: Some(code), stdout: out.to_string(), stderr: err.to_string() })
        };
        let r = Fake {
            answers: vec![
                (
                    "du -skx /Users/james/Documents".into(),
                    ran(
                        1,
                        "1294667292\t/Users/james/Documents\n",
                        "du: /Users/james/Documents/x: Operation not permitted\ndu: /Users/james/Documents/y: Permission denied\n",
                    ),
                ),
                ("du -skx /private/tmp".into(), ran(0, "15454104\t/private/tmp\n", "")),
                ("du -skx /gone".into(), ran(1, "", "du: /gone: No such file or directory\n")),
            ],
            calls: Mutex::new(vec![]),
        };
        let list: Vec<PathBuf> = ["/Users/james/Documents", "/private/tmp", "/gone", "/none"].map(PathBuf::from).into();
        let got = measure(&r, &[], &list);
        assert_eq!(
            got.into_iter().collect::<Vec<_>>(),
            [
                (PathBuf::from("/Users/james/Documents"), Du { kb: 1294667292, code: Some(1), errors: 2 }),
                (PathBuf::from("/private/tmp"), Du::clean(15454104))
            ]
        );
        assert_eq!(r.calls().len(), 4);
        assert_eq!(parse_du("du: ./x: Permission denied\n12\t.\n\n"), Some(12));
        // under what slows it: its words first
        let r = Fake::new(&[("taskpolicy -b du -skx /x", 0, "5\t/x\n")]);
        let slow = ["/usr/sbin/taskpolicy".to_string(), "-b".to_string()];
        assert_eq!(measure(&r, &slow, &[PathBuf::from("/x")])[Path::new("/x")], Du::clean(5));
    }

    /// du runs at background priority: taskpolicy on a Mac, ionice where Linux has it.
    #[test]
    fn du_runs_in_the_background() {
        let b = background();
        if cfg!(target_os = "macos") {
            assert_eq!(b, ["/usr/sbin/taskpolicy", "-b"]);
        } else {
            assert!(b.ends_with(&["nice".to_string(), "-n".to_string(), "15".to_string()]), "{b:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn what_s_measured_leaves_out_library_and_guarded_folders_without_an_agent() {
        let home = std::env::temp_dir().join(format!("mbn-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        for d in [
            "Documents/agents/scene",
            "Desktop",
            "Library/Developer",
            "Library/Caches/go-build",
            "Library/Containers",
            ".cache",
            "Pictures",
            "code",
        ] {
            std::fs::create_dir_all(home.join(d)).unwrap();
        }
        std::fs::write(home.join("notes.txt"), "").unwrap();
        std::os::unix::fs::symlink(home.join("code"), home.join("linked")).unwrap();
        let tmp = home.join("tmp-shared");
        std::fs::create_dir_all(&tmp).unwrap();
        let names = |agents: &[PathBuf]| -> Vec<String> {
            folders(&home, agents, &[tmp.clone(), home.join("code/inside")]).iter().map(|p| tilde(p, &home)).collect()
        };
        let guarded = cfg!(target_os = "macos");
        let mut none = vec!["~/.cache", "~/Library/Caches", "~/Library/Developer", "~/code", "~/tmp-shared"];
        if !guarded {
            none.insert(1, "~/Documents");
            none.insert(1, "~/Desktop");
        }
        assert_eq!(names(&[]), none);
        // an agent works in ~/Documents: the node reads it already, so it's measured; ~/Desktop still isn't
        let with = names(&[home.join("Documents/agents/scene")]);
        assert!(with.contains(&"~/Documents".to_string()) && with.contains(&"~/code".to_string()), "{with:?}");
        assert_eq!(with.contains(&"~/Desktop".to_string()), !guarded);
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// MB-746's check: a line set over the room left (`pointman config set node.disk_warn_gb 5000`) raises the card
    /// at the next reading, and unsetting it clears it; with no file, the lines are 50 and 20.
    #[test]
    fn the_lines_are_node_toml_s() {
        let dir = std::env::temp_dir().join(format!("mbn-disk-lines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join(crate::nodetoml::FILE);
        assert_eq!(Lines::read(&file), Lines::gb(50.0, 20.0));
        let calls = Arc::new(Calls::default());
        let w =
            Watch::new("mac-m4".into(), dir.clone(), Some(file.clone()), calls.clone(), Arc::new(Vec::<PathBuf>::new));
        let t = Instant::now();
        w.take(gb(300.0), t);
        assert!(calls.take().is_empty());
        crate::nodetoml::put(&file, "disk_warn_gb", Some("5000")).unwrap();
        crate::nodetoml::put(&file, "disk_fail_gb", Some("400")).unwrap();
        w.set_lines(Lines::read(&file));
        w.take(gb(300.0), t);
        assert_eq!(calls.take()[0].1.as_ref().unwrap().title.split(':').next(), Some("mac-m4 has 300 GB of disk left"));
        assert_eq!(w.part().unwrap().state, "failing");
        crate::nodetoml::put(&file, "disk_warn_gb", None).unwrap();
        crate::nodetoml::put(&file, "disk_fail_gb", None).unwrap();
        w.set_lines(Lines::read(&file));
        w.take(gb(300.0), t);
        assert_eq!(calls.take(), [(KEY.to_string(), None)]);
        assert_eq!(w.part().unwrap().state, "ok");
        // a file that can't be read: the defaults
        std::fs::write(&file, "disk_warn_gb = \"lots\"\n").unwrap();
        assert_eq!(Lines::read(&file), Lines::gb(50.0, 20.0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn this_machine_s_disk_is_read() {
        let free = free(&crate::config::home()).unwrap();
        assert!(free > 0);
        assert!(super::free(Path::new("/no/such/folder")).unwrap_err().starts_with("statvfs /no/such/folder"));
    }
}
