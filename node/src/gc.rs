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
//!   held about 130 GB of mac-m4's disk when it ran out), never in a repository's own checkout.
//!
//! "Untouched" is the newest change to the folder, its entries and theirs: a build writes there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use tracing::{info, warn};

use crate::footprint::Proc;

/// How long a process has after TERM before it's sent KILL.
pub const STOP_GRACE: Duration = Duration::from_secs(10);

/// A gone session's scratch folder is collected after this many days untouched.
pub const GONE_DAYS: u64 = 3;
/// Build output is collected after this many days untouched.
pub const BUILD_DAYS: u64 = 1;
/// How deep build output is looked for under /tmp and the scratch folders.
const BUILD_DEPTH: usize = 4;

/// What the collector would do with something, and why.
#[derive(Debug, Clone, PartialEq)]
pub enum Collect {
    Stop { pid: i32, name: String, mb: f64, why: String },
    Remove { path: PathBuf, why: String },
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

fn untouched_for(dir: &Path, days: u64, now: SystemTime) -> bool {
    touched(dir).is_some_and(|t| now.duration_since(t).unwrap_or_default() >= Duration::from_secs(days * 86_400))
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

/// The linked worktrees in `git worktree list --porcelain`'s answer: every one but the first, which is the
/// repository's own checkout.
pub fn linked_worktrees(porcelain: &str) -> Vec<PathBuf> {
    porcelain.lines().filter_map(|l| l.strip_prefix("worktree ")).skip(1).map(PathBuf::from).collect()
}

/// The repositories' own checkouts that `folders` (where agents run: a checkout, a folder inside one, or a linked
/// worktree) are in, each once: what [`worktree_roots`] looks in. There's no list of folders agents may run in
/// (James, thread 649 [12181]), so these are found from where they do.
pub fn checkouts(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for f in folders.iter().filter(|f| f.is_dir()) {
        let Ok(o) = std::process::Command::new("git")
            .args(["-C", &f.to_string_lossy(), "rev-parse", "--path-format=absolute", "--git-common-dir"])
            .stderr(std::process::Stdio::null())
            .output()
        else {
            continue;
        };
        let common = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
        // `<checkout>/.git`: a bare repository has no checkout
        let checkout = common.parent().filter(|_| o.status.success() && common.ends_with(".git"));
        if let Some(c) = checkout.filter(|c| !out.iter().any(|o| o == c)) {
            out.push(c.to_path_buf());
        }
    }
    out
}

/// Where agents' builds are kept outside the scratch folders: the linked worktrees of the git repositories
/// among `folders` (their own checkouts, [`checkouts`]; a repository's own checkout is never one), and the
/// `.noindex` folders beside those worktrees, where agents keep Xcode's builds for one.
pub fn worktree_roots(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = vec![];
    for f in folders {
        if !f.join(".git").is_dir() {
            continue; // not a repository's own checkout
        }
        let Ok(o) = std::process::Command::new("git")
            .args(["-C", &f.to_string_lossy(), "worktree", "list", "--porcelain"])
            .stderr(std::process::Stdio::null())
            .output()
        else {
            continue;
        };
        for w in linked_worktrees(&String::from_utf8_lossy(&o.stdout)) {
            if w.is_dir() && !out.contains(&w) {
                out.push(w);
            }
        }
    }
    let beside: HashSet<PathBuf> = out.iter().filter_map(|w| w.parent().map(Path::to_path_buf)).collect();
    for dir in beside {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            let real_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if real_dir && p.extension().is_some_and(|x| x == "noindex") && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// What would be collected now. `scratch_root` is Claude Code's (`/tmp/claude-<uid>`), `tmp` the other
/// places build output is looked for (/tmp), `worktrees` agents' worktrees and the folders beside them
/// ([`worktree_roots`]), `keep` the sessions that are open or are the node's agents'. In a worktree, no build
/// goes while any process works anywhere in it: a server started there runs from its `.venv` while its own
/// folder is the worktree's.
pub fn plan(
    procs: &[Proc],
    scratch_root: &Path,
    tmp: &[PathBuf],
    worktrees: &[PathBuf],
    keep: &HashSet<String>,
    now: SystemTime,
) -> Vec<Collect> {
    let mut out = vec![];
    // the scratch folders: <root>/<project>/<session id>
    let mut gone: Vec<PathBuf> = vec![];
    for project in std::fs::read_dir(scratch_root).into_iter().flatten().flatten() {
        if !project.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        for s in std::fs::read_dir(project.path()).into_iter().flatten().flatten() {
            let id = s.file_name().to_string_lossy().into_owned();
            if s.file_type().is_ok_and(|t| t.is_dir()) && looks_like_session(&id) && !keep.contains(&id) {
                gone.push(s.path());
            }
        }
    }
    let working: Vec<&Path> = procs.iter().filter_map(|p| p.cwd.as_deref()).collect();
    let in_use = |dir: &Path| working.iter().any(|c| c.starts_with(dir));
    for p in procs {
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
    let mut removed: Vec<PathBuf> = vec![];
    for g in &gone {
        if untouched_for(g, GONE_DAYS, now) && !in_use(g) {
            out.push(Collect::Remove { path: g.clone(), why: format!("a gone session's, untouched {GONE_DAYS} days") });
            removed.push(g.clone());
        }
    }
    let roots: Vec<PathBuf> =
        std::iter::once(scratch_root.to_path_buf()).chain(tmp.iter().cloned()).chain(worktrees.iter().cloned()).collect();
    let mut seen = HashSet::new();
    for root in &roots {
        if worktrees.contains(root) && in_use(root) {
            continue; // something runs in this worktree: its builds may be what it runs on
        }
        for b in build_output(root) {
            if removed.iter().any(|r| b.starts_with(r)) || !seen.insert(b.clone()) {
                continue;
            }
            if untouched_for(&b, BUILD_DAYS, now) && !in_use(&b) {
                out.push(Collect::Remove { path: b, why: format!("build output untouched {BUILD_DAYS} day") });
            }
        }
    }
    out
}

/// What [`act`] did.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    pub stopped: usize,
    pub stopped_mb: f64,
    pub removed: usize,
    pub removed_mb: f64,
}

/// Stops and removes what `plan` names, checking each again first: a process only while it's still that
/// one (the same pid, name and working folder, under launchd or init, among `now`, the processes read just
/// before); a folder only while it's a real one (not a link) inside one of `roots`, not a root itself.
/// Each is logged, done or not.
pub fn act(plan: &[Collect], now: &[Proc], roots: &[PathBuf]) -> Done {
    let mut done = Done::default();
    for c in plan {
        match c {
            Collect::Stop { pid, name, mb, why } => {
                let same = now.iter().any(|p| p.pid == *pid && p.name == *name && p.ppid == 1);
                if !same {
                    info!("gc: {name} ({pid}) has gone or changed, so it's left");
                    continue;
                }
                match stop(*pid) {
                    Ok(()) => {
                        (done.stopped, done.stopped_mb) = (done.stopped + 1, done.stopped_mb + mb);
                        info!("gc: stopped {name} ({pid}, {mb} MB): {why}");
                    }
                    Err(e) => warn!("gc: couldn't stop {name} ({pid}): {e}"),
                }
            }
            Collect::Remove { path, why } => match remove(path, roots) {
                Ok(mb) => {
                    (done.removed, done.removed_mb) = (done.removed + 1, done.removed_mb + mb);
                    info!("gc: removed {} ({mb} MB): {why}", path.display());
                }
                Err(e) => warn!("gc: left {}: {e}", path.display()),
            },
        }
    }
    done
}

fn alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

/// TERM, and KILL if it's still there after [`STOP_GRACE`].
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

/// Removes a folder only while it's a real one (never a link), inside one of `roots` and not a root itself;
/// returns its size in MB.
fn remove(path: &Path, roots: &[PathBuf]) -> Result<f64, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("not a folder of its own (a link, or a file)".into());
    }
    let real = path.canonicalize().map_err(|e| e.to_string())?;
    let inside = roots.iter().any(|r| {
        let r = r.canonicalize().unwrap_or_else(|_| r.clone());
        real != r && real.starts_with(&r)
    });
    if !inside {
        return Err("outside the folders collected from".into());
    }
    let (mb, _) = crate::footprint::size_mb(&real, crate::footprint::SIZE_CAP);
    std::fs::remove_dir_all(&real).map_err(|e| e.to_string())?;
    Ok(mb)
}

/// Claude Code's session ids are UUIDs: anything else in a project's folder is someone's own.
fn looks_like_session(id: &str) -> bool {
    id.len() == 36 && id.chars().enumerate().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: Duration = Duration::from_secs(5 * 86_400);
    const SID_GONE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const SID_OPEN: &str = "bbbbbbbb-0000-4000-8000-000000000002";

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

    #[test]
    fn what_a_gone_session_left_and_old_build_output_would_go_and_nothing_else() {
        let d = std::env::temp_dir().join(format!("mbn-gc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (root, tmp) = (d.join("claude-501"), d.join("tmp"));
        let gone = root.join("-Users-x-repo").join(SID_GONE);
        let open = root.join("-Users-x-repo").join(SID_OPEN);
        for dir in [gone.join("wt/src"), open.join("wt/target/debug"), open.join("fresh/target"), tmp.join("pb/target/debug"),
                    tmp.join("busy/target"), tmp.join("mine/src"), root.join("panefix/notes")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        for t in [open.join("wt/target"), open.join("fresh/target"), tmp.join("pb/target"), tmp.join("busy/target")] {
            std::fs::write(t.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
        }
        age_tree(&gone, OLD);
        age_tree(&open.join("wt/target"), OLD);
        age_tree(&tmp, OLD);
        let procs = vec![
            Proc { pid: 50, ppid: 1, kb: 2048, name: "postgres".into(), cwd: Some(gone.join("wt")) },
            Proc { pid: 51, ppid: 9, kb: 2048, name: "zsh".into(), cwd: Some(gone.clone()) }, // has a parent: not orphaned
            Proc { pid: 52, ppid: 1, kb: 1024, name: "cargo".into(), cwd: Some(tmp.join("busy/target/debug")) },
        ];
        let keep = HashSet::from([SID_OPEN.to_string()]);
        let got = plan(&procs, &root, std::slice::from_ref(&tmp), &[], &keep, SystemTime::now());
        assert_eq!(
            got,
            vec![
                Collect::Stop { pid: 50, name: "postgres".into(), mb: 2.0, why: "left running by a session that has gone".into() },
                Collect::Remove { path: open.join("wt/target"), why: "build output untouched 1 day".into() },
                Collect::Remove { path: tmp.join("pb/target"), why: "build output untouched 1 day".into() },
            ],
            "the gone session's folder stays while a process works in it; fresh and busy builds stay"
        );
        // once nothing works there, the gone session's folder goes too, and what's in it isn't listed again
        let got = plan(&procs[2..], &root, std::slice::from_ref(&tmp), &[], &keep, SystemTime::now());
        assert!(got.contains(&Collect::Remove { path: gone.clone(), why: "a gone session's, untouched 3 days".into() }), "{got:?}");
        assert!(!got.iter().any(|c| matches!(c, Collect::Remove { path, .. } if path.starts_with(&gone) && path != &gone)));
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// James, thread 4555 [10025]: agents' worktrees and the `.noindex` folders beside them, where their
    /// builds held about 130 GB, are collected from too; a repository's own checkout never is.
    #[test]
    fn builds_in_agents_worktrees_and_beside_them_go_and_the_checkouts_own_stay() {
        let d = std::env::temp_dir().join(format!("mbn-gc-wt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (repo, wt) = (d.join("docs/repo"), d.join("docs/mb-feature"));
        std::fs::create_dir_all(&repo).unwrap();
        let git = |dir: &Path, args: &[&str]| {
            let ok = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap().status.success();
            assert!(ok, "git {args:?}");
        };
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "--allow-empty", "-m", "x"]);
        git(&repo, &["worktree", "add", "-q", "-b", "feature", wt.to_str().unwrap()]);
        // the worktree's cargo build, the checkout's own, and Xcode's build for the worktree beside it
        for t in [wt.join("node/target"), repo.join("node/target")] {
            std::fs::create_dir_all(t.join("debug")).unwrap();
            std::fs::write(t.join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").unwrap();
        }
        let xcode = d.join("docs/mb-feature-dd.noindex/dd");
        std::fs::create_dir_all(xcode.join("Build/Intermediates.noindex")).unwrap();
        std::fs::write(xcode.join("info.plist"), "<plist/>").unwrap();
        std::fs::create_dir_all(d.join("docs/notes.noindex/keep")).unwrap(); // beside, but no build in it
        for dir in [wt.join("node/target"), repo.join("node/target"), d.join("docs/mb-feature-dd.noindex")] {
            age_tree(&dir, OLD);
        }

        let porcelain =
            "worktree /r/repo\nHEAD 1\nbranch refs/heads/main\n\nworktree /r/mb-x\nHEAD 2\nbranch refs/heads/x\n";
        assert_eq!(linked_worktrees(porcelain), vec![PathBuf::from("/r/mb-x")], "never the checkout itself");
        let wt = wt.canonicalize().unwrap();
        let docs = wt.parent().unwrap().to_path_buf();
        let roots = worktree_roots(&[repo.clone(), d.join("docs"), d.join("missing")]);
        assert_eq!(roots, vec![wt.clone(), docs.join("mb-feature-dd.noindex"), docs.join("notes.noindex")]);
        // where agents run (the worktree, a folder in the checkout, a folder in neither): the checkout, once
        std::fs::create_dir_all(repo.join("node")).unwrap();
        let found = checkouts(&[wt.clone(), repo.join("node"), d.join("docs"), d.join("missing")]);
        assert_eq!(found, vec![repo.canonicalize().unwrap()]);
        let got = plan(&[], &d.join("no-scratch"), &[], &roots, &HashSet::new(), SystemTime::now());
        let removes: Vec<&Path> = got
            .iter()
            .filter_map(|c| if let Collect::Remove { path, .. } = c { Some(path.as_path()) } else { None })
            .collect();
        assert_eq!(removes, vec![wt.join("node/target").as_path(), docs.join("mb-feature-dd.noindex/dd").as_path()]);
        // a process working anywhere in the worktree (a server started there, on its .venv): none of its builds
        // go, nor those in a .noindex folder something runs in (a test core's Postgres beside Xcode's build)
        let server = Proc { pid: 70, ppid: 1, kb: 1024, name: "uvicorn".into(), cwd: Some(wt.join("backend")) };
        let pg = Proc { pid: 71, ppid: 1, kb: 1024, name: "postgres".into(), cwd: Some(docs.join("mb-feature-dd.noindex/pg")) };
        let got = plan(&[server, pg], &d.join("no-scratch"), &[], &roots, &HashSet::new(), SystemTime::now());
        assert!(got.is_empty(), "{got:?}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn act_removes_only_real_folders_inside_its_roots_and_stops_only_the_same_process() {
        let d = std::env::temp_dir().join(format!("mbn-gc-act-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (root, outside) = (d.join("root"), d.join("outside"));
        std::fs::create_dir_all(root.join("build/target")).unwrap();
        std::fs::write(root.join("build/target/big"), vec![1u8; 1024 * 1024]).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        let rm = |p: PathBuf| Collect::Remove { path: p, why: "test".into() };
        let roots = [root.clone()];
        let done = act(&[rm(root.join("build/target")), rm(root.join("link")), rm(outside.clone()), rm(root.clone())], &[], &roots);
        assert_eq!(done.removed, 1, "{done:?}");
        assert!(done.removed_mb >= 1.0);
        assert!(!root.join("build/target").exists() && root.join("build").exists());
        assert!(outside.exists() && root.join("link").exists() && root.exists(), "a link, a folder outside and the root stay");

        // a process: stopped only while it's the one named, under launchd or init (here: its parent is us, so
        // it's checked as given)
        let mut child = std::process::Command::new("sleep").arg("300").spawn().unwrap();
        let pid = child.id() as i32;
        let reaper = std::thread::spawn(move || child.wait().unwrap());
        let me = |ppid: i32, name: &str| Proc { pid, ppid, kb: 1024, name: name.into(), cwd: None };
        let stop_it = Collect::Stop { pid, name: "sleep".into(), mb: 1.0, why: "test".into() };
        assert_eq!(act(std::slice::from_ref(&stop_it), &[me(1, "other")], &roots).stopped, 0, "another name: left");
        assert_eq!(act(std::slice::from_ref(&stop_it), &[me(77, "sleep")], &roots).stopped, 0, "a parent: left");
        assert!(alive(pid));
        assert_eq!(act(&[stop_it], &[me(1, "sleep")], &roots).stopped, 1);
        assert!(!reaper.join().unwrap().success(), "it was stopped by a signal");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_uuids_are_sessions() {
        assert!(looks_like_session(SID_GONE));
        assert!(!looks_like_session("panefix") && !looks_like_session("aaaaaaaa-0000-4000-8000-00000000000g"));
    }
}

