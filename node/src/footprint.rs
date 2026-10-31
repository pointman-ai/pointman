//! What each agent's session uses on this machine (James, thread 6216 [7231], [7324]: measure first, then
//! garbage collection, then limits): the memory of its processes and the size of its scratch folder, sent
//! with the sessions report so core can show them per agent.
//!
//! - **Its processes:** the session's own (Claude Code's pid, from its registry) and everything under it,
//!   plus any process working in its scratch folder, with everything under that. A test database or dev
//!   server whose shell has gone is moved under launchd (or init), but it keeps its folder.
//! - **Memory:** each process's footprint as Activity Monitor counts it (macOS's `ri_phys_footprint`;
//!   Linux's proportional set size, else its resident set), so a simulator's shared caches aren't counted
//!   once per process. Only this user's processes are looked at.
//! - **Scratch:** Claude Code's folder for the session, `/tmp/claude-<uid>/<project>/<session id>`, sized
//!   in the background at most every [`SIZE_EVERY`], never following a link or leaving its disk.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How often a session's scratch folder is sized again.
pub const SIZE_EVERY: Duration = Duration::from_secs(15 * 60);
/// The most entries one sizing walks, so a huge folder can't hold it: past that, it's "at least".
pub const SIZE_CAP: usize = 2_000_000;
/// How many of a session's biggest processes are named.
pub const TOP: usize = 3;

/// One of this user's processes.
#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: i32,
    pub ppid: i32,
    /// Its footprint, in KiB.
    pub kb: u64,
    pub name: String,
    /// Its working folder, when the system says.
    pub cwd: Option<PathBuf>,
}

/// What a session's processes use.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Usage {
    pub ram_mb: f64,
    pub procs: usize,
    /// Its biggest, by name (a name's processes together), in MB, biggest first.
    pub top: Vec<(String, f64)>,
}

/// Where Claude Code keeps its sessions' scratch folders: `/tmp/claude-<uid>` (/private/tmp on a Mac).
#[cfg(unix)]
pub fn claude_tmp() -> PathBuf {
    let dir = PathBuf::from("/tmp").join(format!("claude-{}", unsafe { libc::getuid() }));
    dir.canonicalize().unwrap_or(dir)
}

/// Windows: Claude Code's scratch folders there aren't known yet (MB-358), so a folder of that name in the temp
/// folder, which is only read.
#[cfg(windows)]
pub fn claude_tmp() -> PathBuf {
    std::env::temp_dir().join("claude")
}

/// A session's scratch folder: `<root>/<project>/<session id>`, whichever project it's under.
pub fn scratch_of(root: &Path, session_id: &str) -> Option<PathBuf> {
    if session_id.is_empty() || session_id.contains('/') || session_id.starts_with('.') {
        return None;
    }
    std::fs::read_dir(root).ok()?.flatten().map(|e| e.path().join(session_id)).find(|p| p.is_dir())
}

#[cfg(target_os = "macos")]
fn c_text(chars: &[libc::c_char]) -> String {
    let bytes: Vec<u8> = chars.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// This user's processes, from the kernel (no `ps`: ~1,200 processes on the Mac).
#[cfg(target_os = "macos")]
pub fn processes() -> Vec<Proc> {
    let uid = unsafe { libc::getuid() };
    let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if n <= 0 {
        return vec![];
    }
    let mut pids = vec![0i32; n as usize + 256]; // room for those started meanwhile
    let bytes = (pids.len() * std::mem::size_of::<i32>()) as libc::c_int;
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(got.max(0) as usize);
    pids.into_iter().filter(|p| *p > 0).filter_map(|pid| mac_proc(pid, uid)).collect()
}

#[cfg(target_os = "macos")]
fn mac_proc(pid: i32, uid: libc::uid_t) -> Option<Proc> {
    let mut bsd: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut bsd as *mut libc::proc_bsdinfo).cast(), size) };
    if got != size || bsd.pbi_uid != uid {
        return None;
    }
    let mut ru: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    let kb = match unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&mut ru as *mut libc::rusage_info_v2).cast()) } {
        0 => ru.ri_phys_footprint / 1024,
        _ => 0,
    };
    let mut vp: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let vsize = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    let cwd = (unsafe {
        libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&mut vp as *mut libc::proc_vnodepathinfo).cast(), vsize)
    } == vsize)
        .then(|| c_text(vp.pvi_cdir.vip_path.as_flattened()))
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    let name = Some(c_text(&bsd.pbi_name)).filter(|n| !n.is_empty()).unwrap_or_else(|| c_text(&bsd.pbi_comm));
    Some(Proc { pid, ppid: bsd.pbi_ppid as i32, kb, name, cwd })
}

/// This user's processes, from /proc.
#[cfg(target_os = "linux")]
pub fn processes() -> Vec<Proc> {
    use std::os::unix::fs::MetadataExt;
    let uid = unsafe { libc::getuid() };
    let page_kb = (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) / 1024) as u64;
    let mut out = vec![];
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        let dir = e.path();
        if std::fs::metadata(&dir).ok().map(|m| m.uid()) != Some(uid) {
            continue;
        }
        let Some((name, ppid)) = std::fs::read_to_string(dir.join("stat")).ok().and_then(|s| linux_stat(&s)) else {
            continue;
        };
        let kb = std::fs::read_to_string(dir.join("smaps_rollup"))
            .ok()
            .and_then(|s| field_kb(&s, "Pss:"))
            .or_else(|| {
                let statm = std::fs::read_to_string(dir.join("statm")).ok()?;
                statm.split_whitespace().nth(1)?.parse::<u64>().ok().map(|p| p * page_kb)
            })
            .unwrap_or(0);
        out.push(Proc { pid, ppid, kb, name, cwd: std::fs::read_link(dir.join("cwd")).ok() });
    }
    out
}

/// `/proc/<pid>/stat`'s name and parent: the name is in brackets and can hold anything, so the rest is
/// read from after the last `)`.
#[cfg(any(target_os = "linux", test))]
fn linux_stat(stat: &str) -> Option<(String, i32)> {
    let (open, close) = (stat.find('(')?, stat.rfind(')')?);
    let mut rest = stat.get(close + 1..)?.split_whitespace();
    let _state = rest.next()?;
    Some((stat.get(open + 1..close)?.to_string(), rest.next()?.parse().ok()?))
}

#[cfg(any(target_os = "linux", test))]
fn field_kb(text: &str, field: &str) -> Option<u64> {
    text.lines().find_map(|l| l.strip_prefix(field)).and_then(|v| v.split_whitespace().next()?.parse().ok())
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn processes() -> Vec<Proc> {
    vec![]
}

/// Each session's usage, by session id. A process is counted once: a session started inside another's
/// (a `claude -p` it ran) keeps its own, the deepest first.
pub fn per_session(procs: &[Proc], sessions: &[(String, i32, Option<PathBuf>)]) -> HashMap<String, Usage> {
    let parent: HashMap<i32, i32> = procs.iter().map(|p| (p.pid, p.ppid)).collect();
    let mut kids: HashMap<i32, Vec<usize>> = HashMap::new();
    for (i, p) in procs.iter().enumerate() {
        kids.entry(p.ppid).or_default().push(i);
    }
    let depth = |mut pid: i32| {
        let mut d = 0;
        while let Some(&up) = parent.get(&pid) {
            if up <= 1 || d > 512 {
                break;
            }
            (pid, d) = (up, d + 1);
        }
        d
    };
    let mut order: Vec<&(String, i32, Option<PathBuf>)> = sessions.iter().collect();
    order.sort_by_key(|(_, pid, _)| std::cmp::Reverse(depth(*pid)));
    let by_pid: HashMap<i32, usize> = procs.iter().enumerate().map(|(i, p)| (p.pid, i)).collect();
    let mut claimed: HashSet<i32> = HashSet::new();
    let mut out = HashMap::new();
    for (sid, pid, scratch) in order {
        let mut stack: Vec<usize> = by_pid.get(pid).copied().into_iter().collect();
        if let Some(dir) = scratch {
            stack.extend(procs.iter().enumerate().filter(|(_, p)| p.cwd.as_deref().is_some_and(|c| c.starts_with(dir))).map(|(i, _)| i));
        }
        let mut mine: Vec<usize> = vec![];
        while let Some(i) = stack.pop() {
            if !claimed.insert(procs[i].pid) {
                continue;
            }
            mine.push(i);
            stack.extend(kids.get(&procs[i].pid).into_iter().flatten().copied());
        }
        let mut names: HashMap<&str, u64> = HashMap::new();
        for &i in &mine {
            *names.entry(procs[i].name.as_str()).or_default() += procs[i].kb;
        }
        let mut top: Vec<(String, f64)> = names.into_iter().map(|(n, kb)| (n.to_string(), mb(kb))).collect();
        top.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top.truncate(TOP);
        let kb: u64 = mine.iter().map(|&i| procs[i].kb).sum();
        out.insert(sid.clone(), Usage { ram_mb: mb(kb), procs: mine.len(), top });
    }
    out
}

/// KiB to MB, to one place.
fn mb(kb: u64) -> f64 {
    (kb as f64 / 1024.0 * 10.0).round() / 10.0
}

/// The space a folder takes, in MB to one place, and whether all of it was walked (at most `cap` entries):
/// its files' blocks, a hard-linked file once, never following a link or crossing onto another disk.
#[cfg(unix)]
pub fn size_mb(dir: &Path, cap: usize) -> (f64, bool) {
    use std::os::unix::fs::MetadataExt;
    let Ok(top) = std::fs::symlink_metadata(dir) else { return (0.0, true) };
    let (dev, mut blocks, mut seen, mut links) = (top.dev(), 0u64, 0usize, HashSet::new());
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            seen += 1;
            if seen > cap {
                return (mb(blocks / 2), false);
            }
            let Ok(m) = e.path().symlink_metadata() else { continue };
            if m.dev() != dev {
                continue;
            }
            if m.is_dir() {
                stack.push(e.path());
            } else if m.nlink() <= 1 || links.insert((m.dev(), m.ino())) {
                blocks += m.blocks(); // 512-byte blocks
            }
        }
    }
    (mb(blocks / 2), true)
}

/// Windows: folders aren't sized yet (MB-358).
#[cfg(windows)]
pub fn size_mb(_dir: &Path, _cap: usize) -> (f64, bool) {
    (0.0, true)
}

/// The scratch folders' sizes, kept between sizings.
#[derive(Default)]
pub struct Sizes(Mutex<HashMap<String, (f64, bool, Instant)>>);

impl Sizes {
    /// A session's last size: MB, and whether all of it was walked.
    pub fn get(&self, session_id: &str) -> Option<(f64, bool)> {
        self.0.lock().unwrap().get(session_id).map(|(m, all, _)| (*m, *all))
    }

    /// Sizes the folders not sized in the last [`SIZE_EVERY`], one at a time, and forgets sessions that
    /// have gone. Blocking: run it off the runtime's threads.
    pub fn refresh(&self, live: &[(String, PathBuf)]) {
        {
            let keep: HashSet<&str> = live.iter().map(|(s, _)| s.as_str()).collect();
            self.0.lock().unwrap().retain(|s, _| keep.contains(s.as_str()));
        }
        for (sid, dir) in live {
            let due = self.0.lock().unwrap().get(sid).is_none_or(|(_, _, at)| at.elapsed() >= SIZE_EVERY);
            if due {
                let (m, all) = size_mb(dir, SIZE_CAP);
                self.0.lock().unwrap().insert(sid.clone(), (m, all, Instant::now()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: i32, ppid: i32, kb: u64, name: &str, cwd: Option<&str>) -> Proc {
        Proc { pid, ppid, kb, name: name.into(), cwd: cwd.map(PathBuf::from) }
    }

    #[test]
    fn a_session_counts_its_tree_and_whatever_works_in_its_scratch_folder_once() {
        let procs = [
            p(1, 0, 0, "launchd", None),
            p(100, 1, 300 * 1024, "claude", Some("/repo")),
            p(101, 100, 50 * 1024, "zsh", Some("/repo")),
            p(102, 101, 1024, "cargo", Some("/tmp/claude-501/x/s-a/wt")),
            // a test database its shell left behind, under launchd now, in the scratch folder
            p(200, 1, 2048, "postgres", Some("/tmp/claude-501/x/s-a/pg")),
            p(201, 200, 1024, "postgres", Some("/")),
            // another session started inside the first one's tree keeps its own
            p(300, 101, 100 * 1024, "claude", Some("/repo")),
            p(301, 300, 10 * 1024, "node", Some("/repo")),
            p(400, 1, 9999, "Opera", Some("/")),
        ];
        let sessions = [
            ("s-a".to_string(), 100, Some(PathBuf::from("/tmp/claude-501/x/s-a"))),
            ("s-b".to_string(), 300, None),
        ];
        let u = per_session(&procs, &sessions);
        assert_eq!(u["s-b"], Usage { ram_mb: 110.0, procs: 2, top: vec![("claude".into(), 100.0), ("node".into(), 10.0)] });
        let a = &u["s-a"];
        assert_eq!((a.ram_mb, a.procs), (354.0, 5), "{a:?}");
        assert_eq!(a.top, vec![("claude".into(), 300.0), ("zsh".into(), 50.0), ("postgres".into(), 3.0)]);
    }

    #[test]
    fn a_session_whose_process_has_gone_counts_nothing() {
        let u = per_session(&[p(5, 1, 1024, "x", None)], &[("s".into(), 77, None)]);
        assert_eq!(u["s"], Usage::default());
    }

    #[test]
    fn linux_stat_takes_the_name_in_brackets_whatever_is_in_it() {
        assert_eq!(linux_stat("42 (claude) S 7 42 42 0"), Some(("claude".into(), 7)));
        assert_eq!(linux_stat("43 (a ) b (c) R 1 0"), Some(("a ) b (c".into(), 1)));
        assert_eq!(field_kb("Rss:  2048 kB\nPss:    1536 kB\n", "Pss:"), Some(1536));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_is_sized_by_its_blocks_once_per_file_and_not_past_its_links() {
        let d = std::env::temp_dir().join(format!("mbn-footprint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::write(d.join("a/b/big"), vec![7u8; 3 * 1024 * 1024]).unwrap();
        std::fs::hard_link(d.join("a/b/big"), d.join("a/again")).unwrap();
        std::os::unix::fs::symlink("/", d.join("a/root")).unwrap();
        let (m, all) = size_mb(&d, SIZE_CAP);
        assert!(all && (3.0..3.3).contains(&m), "{m}");
        let (_, all) = size_mb(&d, 2);
        assert!(!all);
        let sizes = Sizes::default();
        sizes.refresh(&[("s".into(), d.clone())]);
        assert!(sizes.get("s").is_some_and(|(m, _)| m >= 3.0));
        sizes.refresh(&[]);
        assert_eq!(sizes.get("s"), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_scratch_folder_is_found_under_any_project_and_never_outside() {
        let d = std::env::temp_dir().join(format!("mbn-scratch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("-Users-x-repo/abc-123")).unwrap();
        assert_eq!(scratch_of(&d, "abc-123"), Some(d.join("-Users-x-repo/abc-123")));
        assert_eq!(scratch_of(&d, "nope"), None);
        assert_eq!(scratch_of(&d, "../etc"), None);
        assert_eq!(scratch_of(&d, ""), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn this_process_is_listed_with_a_footprint() {
        let me = std::process::id() as i32;
        let all = processes();
        let mine = all.iter().find(|p| p.pid == me).expect("this process");
        assert!(mine.kb > 0 && mine.ppid > 0 && !mine.name.is_empty(), "{mine:?}");
        assert!(mine.cwd.as_deref().is_some_and(|c| c.is_absolute()), "{mine:?}");
    }
}
