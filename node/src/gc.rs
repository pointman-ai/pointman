//! Garbage collection of what agents leave behind (docs/dev/resources.md, step 2; James, thread 6216
//! [7324]). Every 6 hours the node works out what to collect ([`plan`]), checks each thing again just
//! before, and stops or removes it ([`act`]), saying what it did and why in its log.
//!
//! - **A gone session's leftover processes:** under launchd or init, working in the scratch folder of a
//!   session that isn't open and isn't one of the node's agents' (an agent's session is resumed with the
//!   same id, and its folder with it).
//! - **A gone session's scratch folder,** untouched for [`GONE_DAYS`].
//! - **Build output** (a folder with `CACHEDIR.TAG`, as Cargo's `target` and uv's `.venv` have, or Xcode's
//!   DerivedData) untouched for [`BUILD_DAYS`], unless a process works in it: in the scratch folders and /tmp,
//!   and in agents' git worktrees and the `.noindex` folders beside them (James, thread 4555 [10025]: they
//!   held about 130 GB of mac-m4's disk when it ran out), never in a repository's own checkout. Build folders
//!   right beside those worktrees too (a `CARGO_TARGET_DIR` kept there: 29 of the 32 GB cleared by hand on
//!   20 October, MB-408), and those whose name has a despawned agent's handle in it after [`DESPAWNED_HOURS`].
//! - **A despawned agent's worktrees** (MB-408): committed, pushed and untouched for [`DESPAWNED_HOURS`],
//!   with no process working in them, they go with `git worktree remove` (never forced), then `git worktree
//!   prune`. One with work in it stays, listed as kept with why.
//! - **A despawned agent's simulators** (macOS): shut down, with its handle as a whole word in their name.
//! - **uv's cache:** `uv cache prune` once a run, with the node's own uv ([`prune_uv`]).
//!
//! Who's despawned is core's to say (`GET /v1/node/agents`, [`Roster`]); while it can't, nothing goes for
//! being a despawned agent's. "Untouched" is the newest change to the folder, its entries and theirs: a build
//! writes there. Never anything under ~/Library/Containers.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use tracing::{info, warn};

use crate::footprint::Proc;

/// How long a process has after TERM before it's sent KILL.
pub const STOP_GRACE: Duration = Duration::from_secs(10);

/// A gone session's scratch folder is collected after this many days untouched.
pub const GONE_DAYS: u64 = 3;
/// Build output is collected after this many days untouched.
pub const BUILD_DAYS: u64 = 1;
/// A despawned agent's worktrees and builds are collected after this many hours untouched.
pub const DESPAWNED_HOURS: u64 = 2;
/// How deep build output is looked for under /tmp and the scratch folders.
const BUILD_DEPTH: usize = 4;
/// How long `uv cache prune` may wait for other uv processes to be done with the cache.
const UV_WAIT: Duration = Duration::from_secs(600);
/// How long `xcrun simctl` may take.
const SIMCTL_WAIT: Duration = Duration::from_secs(120);

/// What the collector would do with something, and why.
#[derive(Debug, Clone, PartialEq)]
pub enum Collect {
    /// A gone session's leftover process.
    Stop { pid: i32, name: String, mb: f64, why: String },
    /// A gone session's scratch folder.
    Scratch { path: PathBuf, why: String },
    /// Build output.
    Build { path: PathBuf, why: String },
    /// A despawned agent's worktree, removed with git from its repository's `checkout`.
    Worktree { path: PathBuf, checkout: PathBuf, why: String },
    /// A despawned agent's worktree that stays (work in it, or in use): listed, never touched.
    Keep { path: PathBuf, why: String },
    /// A despawned agent's simulator, shut down.
    Simulator { udid: String, name: String, mb: f64, why: String },
}

impl Collect {
    /// The kind it's counted under: `builds`, `worktrees`, `simulators`, `scratch` (sessions') or `processes`.
    pub fn kind(&self) -> &'static str {
        match self {
            Collect::Stop { .. } => "processes",
            Collect::Scratch { .. } => "scratch",
            Collect::Build { .. } => "builds",
            Collect::Worktree { .. } | Collect::Keep { .. } => "worktrees",
            Collect::Simulator { .. } => "simulators",
        }
    }
}

/// The workspace's agents by handle, as core says (`GET /v1/node/agents`): what a despawned one left goes, and
/// a live one's never does.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Roster {
    pub live: HashSet<String>,
    pub despawned: HashSet<String>,
}

impl Roster {
    /// Core's answer (`{"live": [handles], "despawned": [{"handle", "at"}]}`), with `local` (the node's own
    /// agents) live whatever it says; None when it isn't one.
    pub fn from_core(v: &Value, local: impl IntoIterator<Item = String>) -> Option<Roster> {
        let live = v["live"].as_array()?.iter().filter_map(|h| h.as_str());
        let despawned = v["despawned"].as_array()?.iter().filter_map(|d| d["handle"].as_str());
        let mut r = Roster {
            live: live.map(str::to_lowercase).chain(local.into_iter().map(|h| h.to_lowercase())).collect(),
            despawned: despawned.map(str::to_lowercase).collect(),
        };
        r.despawned.retain(|h| !r.live.contains(h));
        Some(r)
    }

    fn is_despawned(&self, handle: &str) -> bool {
        self.despawned.contains(handle) && !self.live.contains(handle)
    }

    /// The despawned agent whose handle is a whole word in `text`, unless a live one's is too, or it's one of
    /// `except`'s words (a simulator's device type: an agent called `pro` isn't every iPhone 17 Pro).
    fn named_in(&self, text: &str, except: &str) -> Option<&str> {
        if self.live.iter().any(|h| names(text, h) && !names(except, h)) {
            return None;
        }
        let mut found: Vec<&str> =
            self.despawned.iter().map(String::as_str).filter(|h| names(text, h) && !names(except, h)).collect();
        found.sort();
        found.first().copied()
    }
}

/// Whether `handle` is a whole word in `text` (between anything but letters and digits), ignoring case.
fn names(text: &str, handle: &str) -> bool {
    let (text, handle) = (text.to_lowercase(), handle.to_lowercase());
    !handle.is_empty()
        && text.match_indices(&handle).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + handle.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
}

/// The newest change to a folder, its entries and theirs (a build or a session writes there).
pub fn touched(dir: &Path) -> Option<SystemTime> {
    let mut newest = std::fs::symlink_metadata(dir).ok()?.modified().ok()?;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(m) = e.path().symlink_metadata() else { continue };
        newest = newest.max(m.modified().unwrap_or(newest));
        if m.is_dir() {
            for f in std::fs::read_dir(e.path()).into_iter().flatten().flatten().take(10_000) {
                if let Ok(t) = f.path().symlink_metadata().and_then(|m| m.modified()) {
                    newest = newest.max(t);
                }
            }
        }
    }
    Some(newest)
}

fn untouched_for(dir: &Path, by: Duration, now: SystemTime) -> bool {
    touched(dir).is_some_and(|t| now.duration_since(t).unwrap_or_default() >= by)
}

fn days(n: u64) -> Duration {
    Duration::from_secs(n * 86_400)
}

fn hours(n: u64) -> Duration {
    Duration::from_secs(n * 3600)
}

/// Whether a folder is build output: it says so (`CACHEDIR.TAG`), or it's Xcode's DerivedData (its own
/// info.plist beside the build's intermediates, as `xcodebuild -derivedDataPath` makes it).
fn is_build(d: &Path) -> bool {
    d.join("CACHEDIR.TAG").is_file()
        || (d.join("info.plist").is_file() && d.join("Build/Intermediates.noindex").is_dir())
}

/// The build output under `root` ([`is_build`]), at most [`BUILD_DEPTH`] down, not looking inside one found,
/// through a link, or into a git folder.
pub fn build_output(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![(root.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        if d != root && is_build(&d) {
            out.push(d);
            continue;
        }
        if depth >= BUILD_DEPTH {
            continue;
        }
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) && p.file_name().is_some_and(|n| n != ".git") {
                stack.push((p, depth + 1));
            }
        }
    }
    out.sort();
    out
}

/// A linked worktree of a repository's own checkout.
#[derive(Debug, Clone, PartialEq)]
pub struct Worktree {
    pub path: PathBuf,
    /// The repository's own checkout, which git removes it from.
    pub checkout: PathBuf,
    /// Its branch (`relayguard/guards`); None when its HEAD is detached.
    pub branch: Option<String>,
    /// `git worktree lock`ed: never removed.
    pub locked: bool,
}

/// The linked worktrees in `checkout`'s `git worktree list --porcelain`: every one but the first, which is the
/// repository's own checkout.
pub fn linked_worktrees(porcelain: &str, checkout: &Path) -> Vec<Worktree> {
    let mut out = vec![];
    for block in porcelain.split("\n\n").skip(1) {
        let mut w = Worktree { path: PathBuf::new(), checkout: checkout.to_path_buf(), branch: None, locked: false };
        for l in block.lines() {
            if let Some(p) = l.strip_prefix("worktree ") {
                w.path = PathBuf::from(p);
            } else if let Some(b) = l.strip_prefix("branch ") {
                w.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
            } else if l == "locked" || l.starts_with("locked ") {
                w.locked = true;
            }
        }
        if !w.path.as_os_str().is_empty() {
            out.push(w);
        }
    }
    out
}

/// The repositories' own checkouts that `folders` (where agents run: a checkout, a folder inside one, or a linked
/// worktree) are in, each once: what [`places`] looks in. There's no list of folders agents may run in
/// (James, thread 649 [12181]), so these are found from where they do.
pub fn checkouts(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for f in folders.iter().filter(|f| f.is_dir()) {
        let Ok(o) = git(f, &["rev-parse", "--path-format=absolute", "--git-common-dir"]) else { continue };
        let common = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
        // `<checkout>/.git`: a bare repository has no checkout
        let checkout = common.parent().filter(|_| o.status.success() && common.ends_with(".git"));
        if let Some(c) = checkout.filter(|c| !out.iter().any(|o| o == c)) {
            out.push(c.to_path_buf());
        }
    }
    out
}

fn git(dir: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    // never git's optional locks: a look mustn't refresh a worktree's index, which would make it look touched
    Command::new("git").arg("--no-optional-locks").arg("-C").arg(dir).args(args).stdin(Stdio::null()).output()
}

/// Where agents' builds and worktrees are kept outside the scratch folders and /tmp ([`places`]).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Places {
    /// The linked worktrees of the git repositories agents run in (a repository's own checkout is never one).
    pub worktrees: Vec<Worktree>,
    /// Where build output is looked for: those worktrees, and the `.noindex` folders beside them, where agents
    /// keep Xcode's builds for one.
    pub roots: Vec<PathBuf>,
    /// Build folders right beside those worktrees: a `CARGO_TARGET_DIR` kept there, Xcode's DerivedData.
    pub beside: Vec<PathBuf>,
}

/// The [`Places`] of the repositories whose own checkouts are `checkouts` ([`checkouts`]).
pub fn places(checkouts: &[PathBuf]) -> Places {
    let (mut out, home) = (Places::default(), crate::config::home());
    for c in checkouts {
        if !c.join(".git").is_dir() {
            continue; // not a repository's own checkout
        }
        let Ok(o) = git(c, &["worktree", "list", "--porcelain"]) else { continue };
        for w in linked_worktrees(&String::from_utf8_lossy(&o.stdout), c) {
            if !apps_own(&w.path, &home) && w.path.is_dir() && !out.worktrees.iter().any(|o| o.path == w.path) {
                out.worktrees.push(w);
            }
        }
    }
    let paths: Vec<PathBuf> = out.worktrees.iter().map(|w| w.path.clone()).collect();
    out.roots = paths.clone();
    let beside: HashSet<PathBuf> = paths.iter().filter_map(|w| w.parent().map(Path::to_path_buf)).collect();
    for dir in beside {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if !e.file_type().is_ok_and(|t| t.is_dir()) || paths.contains(&p) {
                continue; // a link, a file, or a worktree itself
            }
            if is_build(&p) {
                out.beside.push(p);
            } else if p.extension().is_some_and(|x| x == "noindex") {
                out.roots.push(p);
            }
        }
    }
    out.worktrees.sort_by(|a, b| a.path.cmp(&b.path));
    out.roots.sort();
    out.beside.sort();
    out
}

/// One of the machine's simulators, as `xcrun simctl list devices -j` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Sim {
    pub udid: String,
    pub name: String,
    /// `Shutdown`, `Booted`, …
    pub state: String,
    /// Its device type (`com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro`).
    pub device: String,
    /// Its data, in MB.
    pub mb: f64,
}

/// The simulators in `xcrun simctl list devices -j`'s answer.
pub fn simulators_in(json: &str) -> Vec<Sim> {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    let mut out = vec![];
    for devices in v["devices"].as_object().into_iter().flat_map(|o| o.values()) {
        for d in devices.as_array().into_iter().flatten() {
            let s = |k: &str| d[k].as_str().unwrap_or_default().to_string();
            if s("udid").is_empty() {
                continue;
            }
            let mb = d["dataPathSize"].as_f64().unwrap_or(0.0) / 1_048_576.0;
            out.push(Sim { udid: s("udid"), name: s("name"), state: s("state"), device: s("deviceTypeIdentifier"),
                           mb: (mb * 10.0).round() / 10.0 });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.udid.cmp(&b.udid)));
    out
}

/// The machine's simulators, through `xcrun` (macOS); none where it can't say.
pub fn simulators(xcrun: &Path) -> Vec<Sim> {
    match run_within(Command::new(xcrun).args(["simctl", "list", "devices", "-j"]), SIMCTL_WAIT) {
        Ok(o) if o.status.success() => simulators_in(&String::from_utf8_lossy(&o.stdout)),
        _ => vec![],
    }
}

/// A command's output, or Err once it has run for `wait` (it's killed then).
fn run_within(cmd: &mut Command, wait: Duration) -> Result<std::process::Output, String> {
    // started again while Linux says the program is "Text file busy" (harnesses::start; MB-579)
    let child = crate::harnesses::start(cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()))
        .map_err(|e| e.to_string())?;
    let pid = child.id() as i32;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(wait) {
        Ok(o) => o.map_err(|e| e.to_string()),
        Err(_) => {
            let _ = crate::compat::end(pid as u32, true);
            Err(format!("still running after {} s, so it was stopped", wait.as_secs()))
        }
    }
}

/// What's looked at for [`plan`].
#[derive(Debug, Default)]
pub struct Look {
    /// The processes now.
    pub procs: Vec<Proc>,
    /// Claude Code's scratch folders (`/tmp/claude-<uid>`): `<root>/<project>/<session id>`.
    pub scratch: PathBuf,
    /// The other places build output is looked for (/tmp).
    pub tmp: Vec<PathBuf>,
    /// Agents' worktrees and the folders beside them ([`places`]).
    pub places: Places,
    /// The sessions that are open or are the node's agents'.
    pub keep: HashSet<String>,
    /// Who's live and who's despawned.
    pub roster: Roster,
    /// The machine's simulators ([`simulators`]).
    pub sims: Vec<Sim>,
}

/// What would be collected now. In a worktree, no build goes while any process works anywhere in it: a server
/// started there runs from its `.venv` while its own folder is the worktree's.
pub fn plan(look: &Look, now: SystemTime) -> Vec<Collect> {
    let mut out = vec![];
    let mut gone: Vec<PathBuf> = vec![];
    for project in std::fs::read_dir(&look.scratch).into_iter().flatten().flatten() {
        if !project.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        for s in std::fs::read_dir(project.path()).into_iter().flatten().flatten() {
            let id = s.file_name().to_string_lossy().into_owned();
            if s.file_type().is_ok_and(|t| t.is_dir()) && looks_like_session(&id) && !look.keep.contains(&id) {
                gone.push(s.path());
            }
        }
    }
    let busy = |dir: &Path| in_use(&look.procs, dir);
    for p in &look.procs {
        let Some(cwd) = p.cwd.as_deref() else { continue };
        if p.ppid == 1 && gone.iter().any(|g| cwd.starts_with(g)) {
            out.push(Collect::Stop {
                pid: p.pid,
                name: p.name.clone(),
                mb: (p.kb as f64 / 1024.0 * 10.0).round() / 10.0,
                why: "left running by a session that has gone".into(),
            });
        }
    }
    // what goes whole: what's in it isn't listed again
    let mut removed: Vec<PathBuf> = vec![];
    for w in &look.places.worktrees {
        let Some(handle) = despawned_owner(w, &look.roster) else { continue };
        match worktree_stays(w, &look.procs, now) {
            None => {
                out.push(Collect::Worktree {
                    path: w.path.clone(),
                    checkout: w.checkout.clone(),
                    why: format!("@{handle}'s, despawned: committed and pushed, untouched {DESPAWNED_HOURS} h"),
                });
                removed.push(w.path.clone());
            }
            Some(why) => out.push(Collect::Keep { path: w.path.clone(), why: format!("@{handle}'s, despawned, but {why}") }),
        }
    }
    for g in &gone {
        if untouched_for(g, days(GONE_DAYS), now) && !busy(g) {
            out.push(Collect::Scratch { path: g.clone(), why: format!("a gone session's, untouched {GONE_DAYS} days") });
            removed.push(g.clone());
        }
    }
    let worktrees = &look.places.roots;
    let roots: Vec<&PathBuf> = std::iter::once(&look.scratch).chain(&look.tmp).chain(worktrees).collect();
    let mut seen = HashSet::new();
    for root in roots {
        if worktrees.contains(root) && busy(root) {
            continue; // something runs in this worktree: its builds may be what it runs on
        }
        for b in build_output(root) {
            if removed.iter().any(|r| b.starts_with(r)) || !seen.insert(b.clone()) {
                continue;
            }
            if untouched_for(&b, days(BUILD_DAYS), now) && !busy(&b) {
                out.push(Collect::Build { path: b, why: format!("build output untouched {BUILD_DAYS} day") });
            }
        }
    }
    // beside the worktrees, by name: a build's own folder is its worktree, not its target
    for b in &look.places.beside {
        if !seen.insert(b.clone()) || busy(b) {
            continue;
        }
        let name = b.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let why = match look.roster.named_in(&name, "") {
            Some(h) if untouched_for(b, hours(DESPAWNED_HOURS), now) => {
                format!("build output of @{h}'s, despawned, untouched {DESPAWNED_HOURS} h")
            }
            _ if untouched_for(b, days(BUILD_DAYS), now) => format!("build output untouched {BUILD_DAYS} day"),
            _ => continue,
        };
        out.push(Collect::Build { path: b.clone(), why });
    }
    for s in look.sims.iter().filter(|s| s.state == "Shutdown") {
        let device = s.device.rsplit('.').next().unwrap_or_default();
        if let Some(h) = look.roster.named_in(&s.name, device) {
            let why = format!("@{h}'s, despawned, shut down");
            out.push(Collect::Simulator { udid: s.udid.clone(), name: s.name.clone(), mb: s.mb, why });
        }
    }
    out
}

fn in_use(procs: &[Proc], dir: &Path) -> bool {
    procs.iter().filter_map(|p| p.cwd.as_deref()).any(|c| c.starts_with(dir))
}

/// The despawned agent a worktree is: its branch's first part (`relayguard/guards`: relayguard), or else its
/// folder's name (`mb-<handle>`), whichever is an agent's. None when that's no despawned agent, or when either
/// is a live one's.
fn despawned_owner(w: &Worktree, r: &Roster) -> Option<String> {
    let branch = w.branch.as_deref().and_then(|b| b.split('/').next()).map(str::to_lowercase);
    let folder = w.path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_prefix("mb-")).map(str::to_lowercase);
    if [&branch, &folder].into_iter().flatten().any(|h| r.live.contains(h)) {
        return None;
    }
    let known = |h: &String| r.despawned.contains(h);
    let owner = branch.filter(known).or(folder.filter(known))?;
    r.is_despawned(&owner).then_some(owner)
}

/// Why a despawned agent's worktree stays, or None when it can go: locked, a process working in it, touched
/// in the last [`DESPAWNED_HOURS`] (its files or its git folder: a commit, a checkout), uncommitted work
/// (`git status --porcelain`, untracked files too), or a HEAD on no remote branch.
fn worktree_stays(w: &Worktree, procs: &[Proc], now: SystemTime) -> Option<String> {
    let mut why: Vec<String> = vec![];
    if w.locked {
        why.push("it's locked".into());
    }
    if in_use(procs, &w.path) {
        why.push("a process works in it".into());
    }
    let gitdir = git(&w.path, &["rev-parse", "--path-format=absolute", "--git-dir"])
        .ok()
        .filter(|o| o.status.success())
        .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()));
    let quiet = |d: &Path| untouched_for(d, hours(DESPAWNED_HOURS), now);
    // the git side by what a commit or a checkout there changes (its HEAD and index), not its folder's own times:
    // the repository's upkeep (an automatic `git gc` expiring every worktree's reflogs) touches every worktree's
    // git folder at once (20 Oct: 7 worktrees idle for days all kept as touched, thread 15864 [16157])
    let git_quiet = gitdir.as_deref().is_some_and(|g| {
        ["HEAD", "index"].iter().all(|f| match std::fs::symlink_metadata(g.join(f)).and_then(|m| m.modified()) {
            Ok(t) => now.duration_since(t).unwrap_or_default() >= hours(DESPAWNED_HOURS),
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        })
    });
    if !quiet(&w.path) || !git_quiet {
        why.push(format!("it was touched in the last {DESPAWNED_HOURS} h"));
    }
    match git(&w.path, &["status", "--porcelain"]) {
        Ok(o) if o.status.success() && o.stdout.iter().all(u8::is_ascii_whitespace) => {}
        Ok(o) if o.status.success() => why.push("uncommitted work".into()),
        _ => why.push("git couldn't say what's in it".into()),
    }
    match git(&w.path, &["branch", "-r", "--contains", "HEAD"]) {
        Ok(o) if o.status.success() && !o.stdout.iter().all(u8::is_ascii_whitespace) => {}
        Ok(o) if o.status.success() => why.push("commits on no remote branch (unpushed)".into()),
        _ => why.push("git couldn't say whether it's pushed".into()),
    }
    (!why.is_empty()).then(|| why.join(", "))
}

/// What [`act`] did.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    pub stopped: usize,
    pub stopped_mb: f64,
    /// Folders, worktrees and simulators.
    pub removed: usize,
    pub removed_mb: f64,
    /// How many of each [`Collect::kind`], and their MB.
    pub kinds: BTreeMap<&'static str, (usize, f64)>,
}

impl Done {
    fn add(&mut self, kind: &'static str, mb: f64) {
        let k = self.kinds.entry(kind).or_default();
        (k.0, k.1) = (k.0 + 1, k.1 + mb);
        if kind == "processes" {
            (self.stopped, self.stopped_mb) = (self.stopped + 1, self.stopped_mb + mb);
        } else {
            (self.removed, self.removed_mb) = (self.removed + 1, self.removed_mb + mb);
        }
    }
}

/// Where [`act`] may remove things, checked again for each just before.
#[derive(Debug, Default, Clone)]
pub struct Bounds {
    /// Claude Code's scratch root: a gone session's folder must be in it.
    pub scratch: PathBuf,
    /// Build output must be in one of these (never one itself), and still build output.
    pub builds: Vec<PathBuf>,
    /// The `xcrun` that lists and deletes simulators.
    pub xcrun: PathBuf,
}

/// Stops and removes what `plan` names, checking each again first: a process only while it's still that
/// one (the same pid, name and working folder, under launchd or init, among `procs`, the processes read just
/// before); a folder only while it's a real one (not a link) inside its bounds, not a bound itself, and build
/// output still when it was; a worktree only while all that let it go still holds; a simulator only while
/// it's still that one, shut down. Each is logged, done or not.
pub fn act(plan: &[Collect], procs: &[Proc], bounds: &Bounds, now: SystemTime) -> Done {
    let mut done = Done::default();
    for c in plan {
        let (kind, what) = (c.kind(), what(c));
        let did = match c {
            Collect::Stop { pid, name, mb, .. } => {
                if procs.iter().any(|p| p.pid == *pid && p.name == *name && p.ppid == 1) {
                    stop(*pid).map(|()| *mb)
                } else {
                    Err("it has gone or changed".into())
                }
            }
            Collect::Scratch { path, .. } => remove(path, std::slice::from_ref(&bounds.scratch), false),
            Collect::Build { path, .. } => remove(path, &bounds.builds, true),
            Collect::Worktree { path, checkout, .. } => remove_worktree(path, checkout, procs, now),
            Collect::Simulator { udid, name, .. } => delete_simulator(&bounds.xcrun, udid, name),
            Collect::Keep { .. } => continue,
        };
        match did {
            Ok(mb) => {
                done.add(kind, mb);
                info!("gc: {} {what} ({mb:.1} MB): {}", if kind == "processes" { "stopped" } else { "removed" }, why(c));
            }
            Err(e) => warn!("gc: left {what}: {e}"),
        }
    }
    done
}

fn what(c: &Collect) -> String {
    match c {
        Collect::Stop { pid, name, .. } => format!("{name} ({pid})"),
        Collect::Scratch { path, .. } | Collect::Build { path, .. } | Collect::Worktree { path, .. }
        | Collect::Keep { path, .. } => path.display().to_string(),
        Collect::Simulator { udid, name, .. } => format!("the simulator {name} ({udid})"),
    }
}

fn why(c: &Collect) -> &str {
    match c {
        Collect::Stop { why, .. } | Collect::Scratch { why, .. } | Collect::Build { why, .. }
        | Collect::Worktree { why, .. } | Collect::Keep { why, .. } | Collect::Simulator { why, .. } => why,
    }
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(windows)]
fn alive(pid: i32) -> bool {
    crate::compat::alive(pid as u32)
}

/// TERM, and KILL if it's still there after [`STOP_GRACE`].
#[cfg(unix)]
fn stop(pid: i32) -> Result<(), String> {
    if pid <= 1 {
        return Err("not a process to stop".into());
    }
    for (signal, wait) in [(libc::SIGTERM, STOP_GRACE), (libc::SIGKILL, Duration::from_secs(2))] {
        if unsafe { libc::kill(pid, signal) } != 0 {
            return if alive(pid) { Err(std::io::Error::last_os_error().to_string()) } else { Ok(()) };
        }
        let since = Instant::now();
        while since.elapsed() < wait {
            if !alive(pid) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Err("still running after KILL".into())
}

/// Windows: asking a process to stop isn't there yet (MB-358's Job Objects), so nothing is stopped.
#[cfg(windows)]
fn stop(_pid: i32) -> Result<(), String> {
    Err(crate::compat::not_yet("stopping a process").to_string())
}

/// A real folder of its own (never a link), canonical, and not apps' own ([`apps_own`]).
fn real_folder(path: &Path) -> Result<PathBuf, String> {
    let home = crate::config::home();
    if apps_own(path, &home) {
        return Err("it's in ~/Library/Containers, apps' own".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("not a folder of its own (a link, or a file)".into());
    }
    let real = path.canonicalize().map_err(|e| e.to_string())?;
    if apps_own(&real, &home) {
        return Err("it's in ~/Library/Containers, apps' own".into());
    }
    Ok(real)
}

/// Whether `path` is in ~/Library/Containers, apps' own: never touched, nor even looked at (a look there can
/// hang on macOS's privacy checks: thread 5179), so it's said from the path alone.
fn apps_own(path: &Path, home: &Path) -> bool {
    path.starts_with(home.join("Library/Containers"))
}

/// Removes a folder only while it's a real one ([`real_folder`]) inside one of `roots` and not a root itself,
/// and with `build`, only while it's still build output ([`is_build`]); returns its size in MB.
fn remove(path: &Path, roots: &[PathBuf], build: bool) -> Result<f64, String> {
    let real = real_folder(path)?;
    let inside = roots.iter().any(|r| {
        let r = r.canonicalize().unwrap_or_else(|_| r.clone());
        real != r && real.starts_with(&r)
    });
    if !inside {
        return Err("outside the folders collected from".into());
    }
    if build && !is_build(&real) {
        return Err("it isn't build output any more".into());
    }
    let (mb, _) = crate::footprint::size_mb(&real, crate::footprint::SIZE_CAP);
    std::fs::remove_dir_all(&real).map_err(|e| e.to_string())?;
    Ok(mb)
}

/// Removes a despawned agent's worktree with git (`git worktree remove`, never forced, then `git worktree
/// prune`), only while it's still a linked worktree of `checkout` that can go ([`worktree_stays`]).
fn remove_worktree(path: &Path, checkout: &Path, procs: &[Proc], now: SystemTime) -> Result<f64, String> {
    let real = real_folder(path)?;
    let listed = git(checkout, &["worktree", "list", "--porcelain"]).map_err(|e| e.to_string())?;
    let w = linked_worktrees(&String::from_utf8_lossy(&listed.stdout), checkout)
        .into_iter()
        .find(|w| w.path.canonicalize().is_ok_and(|p| p == real))
        .ok_or("it isn't one of the repository's linked worktrees any more")?;
    if let Some(why) = worktree_stays(&w, procs, now) {
        return Err(format!("it stays now: {why}"));
    }
    let (mb, _) = crate::footprint::size_mb(&real, crate::footprint::SIZE_CAP);
    let o = git(checkout, &["worktree", "remove", &w.path.to_string_lossy()]).map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!("git worktree remove: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    if let Ok(o) = git(checkout, &["worktree", "prune"]).map(|o| o.status) {
        if !o.success() {
            warn!("gc: git worktree prune in {} failed", checkout.display());
        }
    }
    Ok(mb)
}

/// Deletes a simulator (`xcrun simctl delete`) only while it's still the one named, shut down.
fn delete_simulator(xcrun: &Path, udid: &str, name: &str) -> Result<f64, String> {
    let s = simulators(xcrun)
        .into_iter()
        .find(|s| s.udid == udid && s.name == name)
        .ok_or("it has gone, or been renamed")?;
    if s.state != "Shutdown" {
        return Err(format!("it's {} now", s.state));
    }
    let o = run_within(Command::new(xcrun).args(["simctl", "delete", udid]), SIMCTL_WAIT)?;
    if !o.status.success() {
        return Err(format!("simctl delete: {}", String::from_utf8_lossy(&o.stderr).trim()));
    }
    Ok(s.mb)
}

/// `uv cache prune` with `uv` (the node's own, uv.rs), once a run: what it says it removed ("Removed 1204 files
/// (310.2MiB)"). It waits for other uv processes using the cache, at most [`UV_WAIT`].
pub fn prune_uv(uv: &Path) -> Result<String, String> {
    let o = run_within(Command::new(uv).args(["cache", "prune", "--no-progress", "--color", "never"]), UV_WAIT)?;
    let said = format!("{}{}", String::from_utf8_lossy(&o.stderr), String::from_utf8_lossy(&o.stdout));
    let last = said.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or_default().to_string();
    if o.status.success() {
        Ok(last)
    } else {
        Err(if last.is_empty() { format!("uv cache prune: {}", o.status) } else { last })
    }
}

/// Claude Code's session ids are UUIDs: anything else in a project's folder is someone's own.
fn looks_like_session(id: &str) -> bool {
    id.len() == 36 && id.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    const OLD: Duration = Duration::from_secs(5 * 86_400);
    const SID_GONE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const SID_OPEN: &str = "bbbbbbbb-0000-4000-8000-000000000002";
    const TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55";

    fn age(path: &Path, by: Duration) {
        let t = SystemTime::now() - by;
        let f = std::fs::File::options().read(true).open(path).unwrap();
        f.set_modified(t).unwrap();
    }

    fn age_tree(dir: &Path, by: Duration) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                age_tree(&e.path(), by);
            }
            age(&e.path(), by);
        }
        age(dir, by);
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-gc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// git in a throwaway repository, away from this machine's own git config (no signing, no hooks).
    fn sh_git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// A repository's own checkout in `<d>/docs/repo`, its main pushed to a bare `<d>/remote.git`.
    fn repo(d: &Path) -> PathBuf {
        let (remote, checkout) = (d.join("remote.git"), d.join("docs/repo"));
        std::fs::create_dir_all(&checkout).unwrap();
        sh_git(d, &["init", "-q", "--bare", "-b", "main", remote.to_str().unwrap()]);
        sh_git(&checkout, &["init", "-q", "-b", "main"]);
        std::fs::write(checkout.join("README"), "hi").unwrap();
        sh_git(&checkout, &["add", "README"]);
        sh_git(&checkout, &["commit", "-q", "-m", "first"]);
        sh_git(&checkout, &["remote", "add", "origin", remote.to_str().unwrap()]);
        sh_git(&checkout, &["push", "-q", "origin", "main"]);
        sh_git(&checkout, &["fetch", "-q", "origin"]);
        checkout
    }

    fn roster(live: &[&str], despawned: &[&str]) -> Roster {
        Roster {
            live: live.iter().map(|h| h.to_string()).collect(),
            despawned: despawned.iter().map(|h| h.to_string()).collect(),
        }
    }

    fn proc_in(pid: i32, cwd: &Path) -> Proc {
        Proc { pid, ppid: 1, kb: 1024, name: "cargo".into(), cwd: Some(cwd.to_path_buf()) }
    }

    fn executable(path: &Path, script: &str) {
        std::fs::write(path, script).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn what_a_gone_session_left_and_old_build_output_would_go_and_nothing_else() {
        let d = scratch("sessions");
        let (root, tmp) = (d.join("claude-501"), d.join("tmp"));
        let gone = root.join("-Users-x-repo").join(SID_GONE);
        let open = root.join("-Users-x-repo").join(SID_OPEN);
        for dir in [gone.join("wt/src"), open.join("wt/target/debug"), open.join("fresh/target"), tmp.join("pb/target/debug"),
                    tmp.join("busy/target"), tmp.join("mine/src"), root.join("panefix/notes")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for t in [open.join("wt/target"), open.join("fresh/target"), tmp.join("pb/target"), tmp.join("busy/target")] {
            std::fs::write(t.join("CACHEDIR.TAG"), TAG).unwrap();
        }
        age_tree(&gone, OLD);
        age_tree(&open.join("wt/target"), OLD);
        age_tree(&tmp, OLD);
        let procs = vec![
            Proc { pid: 50, ppid: 1, kb: 2048, name: "postgres".into(), cwd: Some(gone.join("wt")) },
            Proc { pid: 51, ppid: 9, kb: 2048, name: "zsh".into(), cwd: Some(gone.clone()) }, // has a parent: not orphaned
            Proc { pid: 52, ppid: 1, kb: 1024, name: "cargo".into(), cwd: Some(tmp.join("busy/target/debug")) },
        ];
        let mut look = Look { procs, scratch: root.clone(), tmp: vec![tmp.clone()], ..Default::default() };
        look.keep.insert(SID_OPEN.to_string());
        let got = plan(&look, SystemTime::now());
        assert_eq!(
            got,
            vec![
                Collect::Stop { pid: 50, name: "postgres".into(), mb: 2.0, why: "left running by a session that has gone".into() },
                Collect::Build { path: open.join("wt/target"), why: "build output untouched 1 day".into() },
                Collect::Build { path: tmp.join("pb/target"), why: "build output untouched 1 day".into() },
            ],
            "the gone session's folder stays while a process works in it; fresh and busy builds stay"
        );
        assert_eq!(got.iter().map(Collect::kind).collect::<Vec<_>>(), ["processes", "builds", "builds"]);
        // once nothing works there, the gone session's folder goes too, and what's in it isn't listed again
        look.procs.drain(..2);
        let got = plan(&look, SystemTime::now());
        assert!(got.contains(&Collect::Scratch { path: gone.clone(), why: "a gone session's, untouched 3 days".into() }), "{got:?}");
        assert!(!got.iter().any(|c| matches!(c, Collect::Build { path, .. } if path.starts_with(&gone))));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// James, thread 4555 [10025]: agents' worktrees and the `.noindex` folders beside them, where their
    /// builds held about 130 GB, are collected from too; a repository's own checkout never is.
    #[test]
    fn builds_in_agents_worktrees_and_beside_them_go_and_the_checkouts_own_stay() {
        let d = scratch("wt");
        let repo = repo(&d);
        let wt = d.join("docs/mb-feature");
        sh_git(&repo, &["worktree", "add", "-q", "-b", "feature", wt.to_str().unwrap()]);
        // the worktree's cargo build, the checkout's own, and Xcode's build for the worktree beside it
        for t in [wt.join("node/target"), repo.join("node/target")] {
            std::fs::create_dir_all(t.join("debug")).unwrap();
            std::fs::write(t.join("CACHEDIR.TAG"), TAG).unwrap();
        }
        let xcode = d.join("docs/mb-feature-dd.noindex/dd");
        std::fs::create_dir_all(xcode.join("Build/Intermediates.noindex")).unwrap();
        std::fs::write(xcode.join("info.plist"), "<plist/>").unwrap();
        std::fs::create_dir_all(d.join("docs/notes.noindex/keep")).unwrap(); // beside, but no build in it
        for dir in [wt.join("node/target"), repo.join("node/target"), d.join("docs/mb-feature-dd.noindex")] {
            age_tree(&dir, OLD);
        }

        let porcelain = "worktree /r/repo\nHEAD 1\nbranch refs/heads/main\n\nworktree /r/mb-x\nHEAD 2\nbranch refs/heads/x/y\n\n\
                         worktree /r/mb-z\nHEAD 3\ndetached\nlocked moving\n";
        let checkout = Path::new("/r/repo");
        assert_eq!(
            linked_worktrees(porcelain, checkout),
            vec![
                Worktree { path: "/r/mb-x".into(), checkout: checkout.into(), branch: Some("x/y".into()), locked: false },
                Worktree { path: "/r/mb-z".into(), checkout: checkout.into(), branch: None, locked: true },
            ],
            "never the checkout itself"
        );
        let docs = d.join("docs");
        let found = places(&[repo.clone(), docs.clone(), d.join("missing")]);
        assert_eq!(found.worktrees.iter().map(|w| w.path.clone()).collect::<Vec<_>>(), [wt.clone()]);
        assert_eq!(found.worktrees[0].branch.as_deref(), Some("feature"));
        assert_eq!(found.roots, vec![wt.clone(), docs.join("mb-feature-dd.noindex"), docs.join("notes.noindex")]);
        assert!(found.beside.is_empty());
        // where agents run (the worktree, a folder in the checkout, a folder in neither): the checkout, once
        std::fs::create_dir_all(repo.join("node")).unwrap();
        assert_eq!(checkouts(&[wt.clone(), repo.join("node"), docs.clone(), d.join("missing")]), vec![repo.clone()]);
        let look = Look { scratch: d.join("no-scratch"), places: found.clone(), ..Default::default() };
        let removes: Vec<PathBuf> = plan(&look, SystemTime::now())
            .into_iter()
            .filter_map(|c| if let Collect::Build { path, .. } = c { Some(path) } else { None })
            .collect();
        assert_eq!(removes, vec![wt.join("node/target"), docs.join("mb-feature-dd.noindex/dd")]);
        // a process working anywhere in the worktree (a server started there, on its .venv): none of its builds
        // go, nor those in a .noindex folder something runs in (a test core's Postgres beside Xcode's build)
        let server = Proc { pid: 70, ppid: 1, kb: 1024, name: "uvicorn".into(), cwd: Some(wt.join("backend")) };
        let pg = Proc { pid: 71, ppid: 1, kb: 1024, name: "postgres".into(), cwd: Some(docs.join("mb-feature-dd.noindex/pg")) };
        let look = Look { procs: vec![server, pg], ..look };
        let got = plan(&look, SystemTime::now());
        assert!(got.is_empty(), "{got:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// MB-408 (thread 15864): a build folder right beside agents' worktrees (a CARGO_TARGET_DIR, or Xcode's
    /// DerivedData as a `.noindex` folder itself) goes after a day untouched, or after 2 h when its name has a
    /// despawned agent's handle in it; and only while it's still build output when it goes.
    #[test]
    fn build_folders_beside_worktrees_go_after_a_day_or_2_h_when_a_despawned_agents() {
        let d = scratch("beside");
        let repo = repo(&d);
        let docs = d.join("docs");
        sh_git(&repo, &["worktree", "add", "-q", "-b", "nodemove/x", docs.join("mb-nodemove").to_str().unwrap()]);
        let three_h = Duration::from_secs(3 * 3600);
        let builds = [("mb-nodemove-target2", three_h), ("mb-loupe-target", three_h), ("mb-old-target", OLD),
                      ("mb-new-target", three_h), ("mb-nodemover-target", three_h)];
        for (name, by) in builds {
            std::fs::create_dir_all(docs.join(name).join("debug")).unwrap();
            std::fs::write(docs.join(name).join("CACHEDIR.TAG"), TAG).unwrap();
            age_tree(&docs.join(name), by);
        }
        let dd = docs.join("mb-ttyapp-dd.noindex"); // -derivedDataPath given the .noindex folder itself
        std::fs::create_dir_all(dd.join("Build/Intermediates.noindex")).unwrap();
        std::fs::write(dd.join("info.plist"), "<plist/>").unwrap();
        age_tree(&dd, OLD);
        std::fs::create_dir_all(docs.join("videos/raw")).unwrap(); // people's: never build output
        age_tree(&docs.join("videos"), OLD);

        let found = places(&[repo.clone()]);
        let mut beside = vec![dd.clone()];
        beside.extend(builds.iter().map(|(n, _)| docs.join(n)));
        beside.sort();
        assert_eq!(found.beside, beside);
        assert!(!found.roots.contains(&dd), "a build itself, not a place builds are in");
        let look = Look {
            scratch: d.join("no-scratch"),
            places: found,
            roster: roster(&["loupe"], &["nodemove", "ttyapp"]),
            ..Default::default()
        };
        let (got, kept): (Vec<Collect>, Vec<Collect>) =
            plan(&look, SystemTime::now()).into_iter().partition(|c| c.kind() == "builds");
        assert_eq!(
            got,
            vec![
                Collect::Build { path: docs.join("mb-nodemove-target2"), why: "build output of @nodemove's, despawned, untouched 2 h".into() },
                Collect::Build { path: docs.join("mb-old-target"), why: "build output untouched 1 day".into() },
                Collect::Build { path: dd.clone(), why: "build output of @ttyapp's, despawned, untouched 2 h".into() },
            ],
            "a live agent's, a fresh one, and one whose name only starts with a despawned handle stay for a day"
        );
        // (the despawned agent's worktree itself was touched just now: kept)
        assert_eq!(kept, vec![Collect::Keep { path: docs.join("mb-nodemove"),
                                              why: "@nodemove's, despawned, but it was touched in the last 2 h".into() }]);
        // checked again as it goes: still build output, inside the folders beside
        std::fs::remove_file(docs.join("mb-old-target/CACHEDIR.TAG")).unwrap();
        let bounds = Bounds { builds: vec![docs.clone()], ..Default::default() };
        let done = act(&got, &[], &bounds, SystemTime::now());
        assert_eq!((done.removed, done.kinds.get("builds").map(|k| k.0)), (2, Some(2)), "{done:?}");
        assert!(!dd.exists() && !docs.join("mb-nodemove-target2").exists());
        assert!(docs.join("mb-old-target").exists(), "no longer build output: left");
        assert!(docs.join("videos/raw").exists() && docs.join("mb-loupe-target").exists() && repo.exists());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// MB-408: a despawned agent's worktree goes only when it's committed, pushed, untouched for 2 h and nothing
    /// works in it; one with work in it stays, listed as kept with why; a live agent's is never looked at.
    #[test]
    fn a_despawned_agents_worktree_goes_only_committed_pushed_and_quiet() {
        let d = scratch("despawned");
        let repo = repo(&d);
        let docs = d.join("docs");
        let add = |dir: &str, args: &[&str]| {
            let path = docs.join(dir);
            let mut a = vec!["worktree", "add", "-q"];
            a.extend_from_slice(args);
            a.push(path.to_str().unwrap());
            if !args.contains(&"--detach") {
                a.push("main");
            } else {
                a.push("origin/main");
            }
            sh_git(&repo, &a);
            path
        };
        let pushed = add("mb-helper", &["-b", "helper/done"]);
        std::fs::write(pushed.join("work.txt"), "done").unwrap();
        sh_git(&pushed, &["add", "work.txt"]);
        sh_git(&pushed, &["commit", "-q", "-m", "work"]);
        sh_git(&pushed, &["push", "-q", "origin", "helper/done"]);
        let dirty = add("mb-dirty", &["-b", "dirty/x"]);
        std::fs::write(dirty.join("notes.txt"), "half done").unwrap(); // untracked counts as work
        let unpushed = add("mb-local", &["-b", "local/x"]);
        sh_git(&unpushed, &["commit", "-q", "--allow-empty", "-m", "mine"]);
        let detached = add("mb-old", &["--detach"]); // whose: its folder's name
        let live = add("mb-loupe", &["-b", "loupe/x"]);
        let lent = add("mb-helper2", &["-b", "loupe/y"]); // a live agent's branch in a despawned one's folder
        let busy = add("mb-busy", &["-b", "busy/x"]);
        let fresh = add("mb-fresh", &["-b", "fresh/x"]);
        // a build inside the one that goes isn't listed on its own
        std::fs::create_dir_all(pushed.join("target/debug")).unwrap();
        std::fs::write(pushed.join("target/CACHEDIR.TAG"), TAG).unwrap();
        std::fs::create_dir_all(repo.join(".git/info")).unwrap();
        std::fs::write(repo.join(".git/info/exclude"), "target/\n").unwrap();
        age_tree(&d, OLD);
        std::fs::write(fresh.join("README"), "edited, and committed").unwrap();
        sh_git(&fresh, &["commit", "-q", "-am", "edit"]);
        sh_git(&fresh, &["push", "-q", "origin", "fresh/x"]);
        // the repository's upkeep touches every worktree's git folder (a lock file made and gone, as `git gc`'s
        // reflog expiry does): that isn't the agent working there
        for w in ["mb-helper", "mb-old"] {
            for dir in [repo.join(".git/worktrees").join(w), repo.join(".git/worktrees").join(w).join("logs")] {
                assert!(dir.is_dir(), "{}", dir.display());
                std::fs::write(dir.join("HEAD.lock"), "").unwrap();
                std::fs::remove_file(dir.join("HEAD.lock")).unwrap();
            }
        }

        let found = places(&[repo.clone()]);
        assert_eq!(found.worktrees.len(), 8);
        let mut look = Look {
            procs: vec![proc_in(80, &busy.join("node"))],
            scratch: d.join("no-scratch"),
            places: found,
            roster: roster(&["loupe"], &["helper", "dirty", "local", "old", "helper2", "busy", "fresh"]),
            ..Default::default()
        };
        let got = plan(&look, SystemTime::now());
        let ok = "committed and pushed, untouched 2 h";
        let want = vec![
            Collect::Keep { path: busy.clone(), why: "@busy's, despawned, but a process works in it".into() },
            Collect::Keep { path: dirty.clone(), why: "@dirty's, despawned, but uncommitted work".into() },
            Collect::Keep { path: fresh.clone(), why: "@fresh's, despawned, but it was touched in the last 2 h".into() },
            Collect::Worktree { path: pushed.clone(), checkout: repo.clone(), why: format!("@helper's, despawned: {ok}") },
            Collect::Keep { path: unpushed.clone(), why: "@local's, despawned, but commits on no remote branch (unpushed)".into() },
            Collect::Worktree { path: detached.clone(), checkout: repo.clone(), why: format!("@old's, despawned: {ok}") },
        ];
        assert_eq!(got, want, "the live agent's, and the one on its branch, aren't looked at");

        // checked again as it goes: what changed since stays
        std::fs::write(detached.join("late.txt"), "a late note").unwrap();
        age_tree(&detached, OLD);
        let done = act(&got, &[], &Bounds::default(), SystemTime::now());
        assert_eq!((done.removed, done.kinds.get("worktrees").map(|k| k.0)), (1, Some(1)), "{done:?}");
        assert!(!pushed.exists() && detached.join("late.txt").exists());
        let listed = sh_git(&repo, &["worktree", "list", "--porcelain"]);
        assert!(!listed.contains("mb-helper\n") && listed.contains("mb-old"), "{listed}");
        assert!(sh_git(&repo, &["branch", "--list", "helper/done"]).contains("helper/done"), "its branch stays");
        for kept in [&dirty, &unpushed, &busy, &fresh, &live, &lent] {
            assert!(kept.exists(), "{}", kept.display());
        }
        assert!(dirty.join("notes.txt").exists() && repo.join("README").exists());

        // and when core can't say who's despawned, no worktree is
        look.roster = Roster::default();
        look.places = places(&[repo.clone()]);
        assert!(!plan(&look, SystemTime::now()).iter().any(|c| c.kind() == "worktrees"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// MB-408: a despawned agent's simulators go (`xcrun simctl delete`) when shut down and named for it, as a
    /// whole word; booted ones, a live agent's, and stock ones stay, whatever the despawned are called.
    #[test]
    fn a_despawned_agents_shut_down_simulators_go() {
        let d = scratch("sims");
        let dev = |udid: &str, name: &str, state: &str, kind: &str| {
            serde_json::json!({"udid": udid, "name": name, "state": state, "dataPathSize": 2_097_152,
                               "deviceTypeIdentifier": format!("com.apple.CoreSimulator.SimDeviceType.{kind}")})
        };
        let list = |helper_state: &str| {
            serde_json::json!({"devices": {
                "com.apple.CoreSimulator.SimRuntime.iOS-26-5": [
                    dev("U1", "helper iPhone 17 Pro", helper_state, "iPhone-17-Pro"),
                    dev("U2", "helper iPad", "Booted", "iPad-Pro-13-inch-M5"),
                    dev("U3", "loupe helper iPhone", "Shutdown", "iPhone-17-Pro"),
                    dev("U4", "iPhone 17 Pro", "Shutdown", "iPhone-17-Pro"),
                    dev("U5", "helperx iPhone", "Shutdown", "iPhone-17-Pro"),
                ],
                "com.apple.CoreSimulator.SimRuntime.watchOS-12-0": []}})
            .to_string()
        };
        let sims = simulators_in(&list("Shutdown"));
        assert_eq!(sims.len(), 5);
        assert_eq!(sims.iter().find(|s| s.udid == "U1").unwrap(), &Sim { udid: "U1".into(), name: "helper iPhone 17 Pro".into(), state: "Shutdown".into(),
                                   device: "com.apple.CoreSimulator.SimDeviceType.iPhone-17-Pro".into(), mb: 2.0 });
        let look = Look { sims, roster: roster(&["loupe"], &["helper", "pro", "iphone"]), ..Default::default() };
        let got = plan(&look, SystemTime::now());
        let want = Collect::Simulator { udid: "U1".into(), name: "helper iPhone 17 Pro".into(), mb: 2.0,
                                        why: "@helper's, despawned, shut down".into() };
        assert_eq!(got, vec![want.clone()]);

        // a stand-in xcrun: lists from a file, and notes what it's asked to delete
        let (json, log, xcrun) = (d.join("list.json"), d.join("deleted"), d.join("xcrun"));
        executable(&xcrun, &format!(
            "#!/bin/sh\n[ \"$1 $2\" = 'simctl list' ] && exec cat '{}'\n[ \"$1 $2\" = 'simctl delete' ] && echo \"$3\" >> '{}'\n",
            json.display(), log.display()));
        let bounds = Bounds { xcrun: xcrun.clone(), ..Default::default() };
        std::fs::write(&json, list("Booted")).unwrap(); // booted since it looked: left
        assert_eq!(act(std::slice::from_ref(&want), &[], &bounds, SystemTime::now()).removed, 0);
        assert!(!log.exists());
        std::fs::write(&json, list("Shutdown")).unwrap();
        let done = act(&[want], &[], &bounds, SystemTime::now());
        assert_eq!((done.removed, done.kinds.get("simulators").copied()), (1, Some((1, 2.0))));
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "U1\n");
        assert!(simulators(&d.join("no-xcrun")).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn uv_cache_prune_runs_with_the_nodes_uv_and_says_what_it_removed() {
        let d = scratch("uv");
        let (uv, args) = (d.join("uv"), d.join("args"));
        executable(&uv, &format!(
            "#!/bin/sh\necho \"$@\" > '{}'\necho 'Pruning cache at: /c' >&2\necho 'Removed 12 files (1.0MiB)' >&2\n",
            args.display()));
        assert_eq!(prune_uv(&uv).unwrap(), "Removed 12 files (1.0MiB)");
        assert_eq!(std::fs::read_to_string(&args).unwrap(), "cache prune --no-progress --color never\n");
        executable(&uv, "#!/bin/sh\necho 'error: the cache is broken' >&2\nexit 2\n");
        assert_eq!(prune_uv(&uv).unwrap_err(), "error: the cache is broken");
        assert!(prune_uv(&d.join("no-uv")).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn core_says_who_is_despawned_and_the_nodes_own_agents_are_live() {
        let v = serde_json::json!({"live": ["loupe", "Scene"], "despawned": [
            {"handle": "helper", "at": "2026-10-20T10:00:00.000Z"}, {"handle": "mine", "at": "2026-10-20T10:00:00.000Z"}]});
        let r = Roster::from_core(&v, ["mine".to_string()]).unwrap();
        assert_eq!(r, roster(&["loupe", "scene", "mine"], &["helper"]));
        assert!(Roster::from_core(&serde_json::json!({"error": {}}), []).is_none());
        // a whole word, whatever the case, between anything but letters and digits
        assert!(names("mb-helper-target", "helper") && names("Helper iPhone", "helper") && names("x_helper", "helper"));
        assert!(!names("mb-helpers-target", "helper") && !names("mb-ahelper", "helper") && !names("x", ""));
        assert!(names("mb-pm-cli-target", "pm-cli") && names("mb-pm-cli-target", "pm"));
        let r = roster(&["pm-cli"], &["pm"]);
        assert_eq!(r.named_in("mb-pm-cli-target", ""), None, "a live agent's name in it too: not the despawned one's");
        assert_eq!(r.named_in("mb-pm-target", ""), Some("pm"));
    }

    #[test]
    fn act_removes_only_real_folders_inside_its_bounds_and_stops_only_the_same_process() {
        let d = scratch("act");
        let (root, outside) = (d.join("root"), d.join("outside"));
        std::fs::create_dir_all(root.join("build/target")).unwrap();
        std::fs::write(root.join("build/target/big"), vec![1u8; 1024 * 1024]).unwrap();
        std::fs::write(root.join("build/target/CACHEDIR.TAG"), TAG).unwrap();
        std::fs::create_dir_all(root.join("session")).unwrap();
        let gone = d.join("scratch/-Users-x-repo").join(SID_GONE);
        std::fs::create_dir_all(gone.join("notes")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let build = |p: PathBuf| Collect::Build { path: p, why: "test".into() };
        let bounds = Bounds { scratch: d.join("scratch"), builds: vec![root.clone()], ..Default::default() };
        let plan = [build(root.join("build/target")), build(root.join("link")), build(outside.clone()), build(root.clone()),
                    Collect::Scratch { path: root.join("session"), why: "outside the scratch root".into() },
                    Collect::Scratch { path: gone.clone(), why: "a gone session's".into() },
                    Collect::Keep { path: root.join("build"), why: "listed only".into() }];
        let done = act(&plan, &[], &bounds, SystemTime::now());
        assert_eq!((done.removed, done.kinds.get("builds").map(|k| k.0), done.kinds.get("scratch").map(|k| k.0)),
                   (2, Some(1), Some(1)), "{done:?}");
        assert!(done.removed_mb >= 1.0);
        assert!(!root.join("build/target").exists() && root.join("build").exists() && root.join("session").exists());
        assert!(!gone.exists() && d.join("scratch/-Users-x-repo").exists());
        assert!(outside.exists() && root.join("link").exists() && root.exists(), "a link, a folder outside and the root stay");
        // never in ~/Library/Containers, said from the path alone (a look there can hang)
        let home = Path::new("/Users/j");
        assert!(apps_own(Path::new("/Users/j/Library/Containers/ai.x/Data/tmp/target"), home));
        assert!(!apps_own(Path::new("/Users/j/Library/Caches/target"), home) && !apps_own(&root, home));

        // a process: stopped only while it's the one named, under launchd or init (here: its parent is us, so
        // it's checked as given)
        let mut child = Command::new("sleep").arg("300").spawn().unwrap();
        let pid = child.id() as i32;
        let reaper = std::thread::spawn(move || child.wait().unwrap());
        let me = |ppid: i32, name: &str| Proc { pid, ppid, kb: 1024, name: name.into(), cwd: None };
        let stop_it = Collect::Stop { pid, name: "sleep".into(), mb: 1.0, why: "test".into() };
        let at = SystemTime::now();
        assert_eq!(act(std::slice::from_ref(&stop_it), &[me(1, "other")], &bounds, at).stopped, 0, "another name: left");
        assert_eq!(act(std::slice::from_ref(&stop_it), &[me(77, "sleep")], &bounds, at).stopped, 0, "a parent: left");
        assert!(alive(pid));
        assert_eq!(act(&[stop_it], &[me(1, "sleep")], &bounds, at).stopped, 1);
        assert!(!reaper.join().unwrap().success(), "it was stopped by a signal");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_uuids_are_sessions() {
        assert!(looks_like_session(SID_GONE));
        assert!(!looks_like_session("panefix") && !looks_like_session("aaaaaaaa-0000-4000-8000-00000000000g"));
    }
}
