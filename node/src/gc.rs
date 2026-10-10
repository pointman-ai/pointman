//! Garbage collection of what agents leave behind (docs/dev/resources.md, step 2; James, thread 6216
//! [7324]). For now it only **reports**: every few hours, and when the disk is low, the node logs what it
//! would stop and remove, and why, so the rules can be checked against a real machine before it deletes
//! anything.
//!
//! - **A gone session's leftover processes:** under launchd or init, working in the scratch folder of a
//!   session that isn't open and isn't one of the node's agents' (an agent's session is resumed with the
//!   same id, and its folder with it).
//! - **A gone session's scratch folder,** untouched for [`GONE_DAYS`].
//! - **Build output** (a folder with `CACHEDIR.TAG`, as Cargo's `target` and uv's `.venv` have) untouched
//!   for [`BUILD_DAYS`], in the scratch folders and /tmp, unless a process works in it.
//!
//! "Untouched" is the newest change to the folder, its entries and theirs: a build writes there.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::footprint::Proc;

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

/// The folders with `CACHEDIR.TAG` under `root`, at most [`BUILD_DEPTH`] down, not looking inside one
/// found, through a link, or into a git folder.
pub fn build_output(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut stack = vec![(root.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        if d.join("CACHEDIR.TAG").is_file() && d != root {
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

/// What would be collected now. `scratch_root` is Claude Code's (`/tmp/claude-<uid>`), `tmp` the other
/// places build output is looked for, `keep` the sessions that are open or are the node's agents'.
pub fn plan(procs: &[Proc], scratch_root: &Path, tmp: &[PathBuf], keep: &HashSet<String>, now: SystemTime) -> Vec<Collect> {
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
    let roots: Vec<PathBuf> = std::iter::once(scratch_root.to_path_buf()).chain(tmp.iter().cloned()).collect();
    let mut seen = HashSet::new();
    for root in &roots {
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
        let got = plan(&procs, &root, std::slice::from_ref(&tmp), &keep, SystemTime::now());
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
        let got = plan(&procs[2..], &root, std::slice::from_ref(&tmp), &keep, SystemTime::now());
        assert!(got.contains(&Collect::Remove { path: gone.clone(), why: "a gone session's, untouched 3 days".into() }), "{got:?}");
        assert!(!got.iter().any(|c| matches!(c, Collect::Remove { path, .. } if path.starts_with(&gone) && path != &gone)));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn only_uuids_are_sessions() {
        assert!(looks_like_session(SID_GONE));
        assert!(!looks_like_session("panefix") && !looks_like_session("aaaaaaaa-0000-4000-8000-00000000000g"));
    }
}

