//! Panics leave a trace (VEL-87). Next opened from the Finder or the Dock has its stderr on /dev/null, so a panic on a
//! background thread (a loader, the events, a terminal's hub) said nothing anywhere. At launch, [`install`]:
//! - puts a panic hook in, which writes the panic's message, where it was, its thread's name and the backtrace to
//!   `~/Library/Logs/Pointman Next/panic-<time>.log` (one file each), then does what Rust's own hook does;
//! - sends stderr (Rust's own panic line, every `eprintln!`) to `next.log` there instead of /dev/null, kept under about
//!   10 MB: past that it becomes `next.log.1` (the one before goes) and a new one starts. A stderr that goes somewhere
//!   already (a terminal, a test's pipe) is left as it is.
//!
//! `POINTMAN_NEXT_LOGS=<dir>` puts them in `dir` (a soak, a test).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The logs' folder in place of `~/Library/Logs/Pointman Next`.
pub const LOGS_VAR: &str = "POINTMAN_NEXT_LOGS";
/// The stderr log, and the size it's kept under.
pub const STDERR_LOG: &str = "next.log";
pub const MOST_BYTES: u64 = 10 << 20;
/// How often its size is looked at.
const EVERY: Duration = Duration::from_secs(60);

/// Where the logs go: `POINTMAN_NEXT_LOGS`, else `~/Library/Logs/Pointman Next`.
pub fn dir() -> PathBuf {
    match std::env::var(LOGS_VAR).ok().filter(|d| !d.trim().is_empty()) {
        Some(d) => PathBuf::from(d),
        None => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Logs/Pointman Next"),
    }
}

/// The panic hook, and stderr to `dir`'s `next.log` when it was going nowhere. First thing at launch.
pub fn install(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    let theirs = std::panic::take_hook();
    let at = dir.to_path_buf();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let report = Report {
            thread: thread.name().unwrap_or("unnamed").to_string(),
            message: message(info.payload()),
            place: info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_default(),
            backtrace: std::backtrace::Backtrace::force_capture().to_string(),
        };
        let _ = report.write_in(&at);
        theirs(info);
    }));
    #[cfg(target_os = "macos")]
    if stderr_is_dev_null() {
        let log = dir.join(STDERR_LOG);
        let _ = keep_under(&log, MOST_BYTES, libc::STDERR_FILENO);
        if point(libc::STDERR_FILENO, &log).is_ok() {
            std::thread::Builder::new()
                .name("next-log".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(EVERY);
                        let _ = keep_under(&log, MOST_BYTES, libc::STDERR_FILENO);
                    }
                })
                .ok();
        }
    }
}

/// A panic's words: its `&str` or `String`, else that it had none.
fn message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(a panic with no message)".into())
}

/// What a panic log says.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub thread: String,
    pub message: String,
    /// file:line:column
    pub place: String,
    pub backtrace: String,
}

impl Report {
    /// Its words, as the file has them.
    pub fn text(&self, when: &str) -> String {
        format!(
            "Pointman Next {} (pid {}) at {when}\nthread '{}' panicked at {}:\n{}\n\nbacktrace:\n{}\n",
            env!("CARGO_PKG_VERSION"),
            std::process::id(),
            self.thread,
            self.place,
            self.message,
            self.backtrace
        )
    }

    /// `panic-<time>.log` in `dir`, the time in UTC to the millisecond; the file.
    pub fn write_in(&self, dir: &Path) -> std::io::Result<PathBuf> {
        let now = jiff::Timestamp::now();
        let stamp = now.strftime("%Y-%m-%dT%H-%M-%S%.3fZ").to_string();
        let mut path = dir.join(format!("panic-{stamp}.log"));
        // (two in the same millisecond, on two threads: the second its own file)
        let mut n = 1;
        while path.exists() {
            n += 1;
            path = dir.join(format!("panic-{stamp}-{n}.log"));
        }
        let mut f = std::fs::OpenOptions::new().create_new(true).write(true).open(&path)?;
        f.write_all(self.text(&now.to_string()).as_bytes())?;
        Ok(path)
    }
}

/// Whether this process's stderr goes to /dev/null (as an app opened from the Finder's does).
#[cfg(target_os = "macos")]
fn stderr_is_dev_null() -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(null) = std::fs::metadata("/dev/null") else { return false };
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(libc::STDERR_FILENO, &mut st) } != 0 {
        return false;
    }
    st.st_rdev as u64 == null.rdev() && (st.st_mode & libc::S_IFMT) == libc::S_IFCHR
}

/// `fd` writing to the end of `log` from now on.
#[cfg(target_os = "macos")]
fn point(fd: libc::c_int, log: &Path) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let f = std::fs::OpenOptions::new().create(true).append(true).open(log)?;
    if unsafe { libc::dup2(f.as_raw_fd(), fd) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// `log` past `most` bytes: it becomes `<log>.1` (the one before goes), and `fd` writes to a new one. Whether it did.
#[cfg(target_os = "macos")]
pub fn keep_under(log: &Path, most: u64, fd: libc::c_int) -> std::io::Result<bool> {
    match std::fs::metadata(log) {
        Ok(m) if m.len() > most => {}
        _ => return Ok(false),
    }
    let mut old = log.as_os_str().to_owned();
    old.push(".1");
    std::fs::rename(log, PathBuf::from(old))?;
    point(fd, log)?;
    Ok(true)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("next-crashlog-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// The child's half of the test below: run on its own, in a process of its own, by it.
    #[test]
    #[ignore]
    fn child_panics_on_a_named_thread() {
        let Ok(dir) = std::env::var(LOGS_VAR) else { return };
        install(Path::new(&dir));
        eprintln!("crashlog-test: before the panic");
        let _ = std::thread::Builder::new().name("live-loader".into()).spawn(|| panic!("the loader lost its place: {}", 42)).unwrap().join();
    }

    #[test]
    fn a_panic_on_a_background_thread_writes_its_log_and_stderr_goes_to_next_log() {
        let dir = scratch("child");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crashlog::tests::child_panics_on_a_named_thread", "--ignored", "--test-threads=1", "--nocapture"])
            .env(LOGS_VAR, &dir)
            .env("RUST_BACKTRACE", "0")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(out.success(), "the child test ran: {out:?}");
        let logs: Vec<PathBuf> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("panic-"))
            .collect();
        assert_eq!(logs.len(), 1, "{logs:?}");
        let name = logs[0].file_name().unwrap().to_string_lossy().to_string();
        assert!(name.ends_with("Z.log") && name.len() == "panic-2026-11-10T15-30-02.123Z.log".len(), "{name}");
        let text = std::fs::read_to_string(&logs[0]).unwrap();
        assert!(text.contains("thread 'live-loader' panicked at"), "{text}");
        assert!(text.contains("the loader lost its place: 42"), "{text}");
        assert!(text.contains("crashlog.rs:"), "where: {text}");
        assert!(text.contains("backtrace:\n") && text.contains("child_panics_on_a_named_thread"), "a backtrace even with RUST_BACKTRACE=0: {text}");
        // its stderr was /dev/null: it went to next.log instead, Rust's own panic line with it
        let err = std::fs::read_to_string(dir.join(STDERR_LOG)).expect("next.log");
        assert!(err.contains("crashlog-test: before the panic"), "{err}");
        assert!(err.contains("panicked at") && err.contains("the loader lost its place"), "{err}");
    }

    #[test]
    fn a_stderr_that_goes_somewhere_is_left_there() {
        // this test's own stderr is the harness's pipe or a terminal, never /dev/null
        let dir = scratch("kept");
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crashlog::tests::child_panics_on_a_named_thread", "--ignored", "--test-threads=1", "--nocapture"])
            .env(LOGS_VAR, &dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output()
            .unwrap();
        assert!(String::from_utf8_lossy(&out.stderr).contains("crashlog-test: before the panic"));
        assert!(!dir.join(STDERR_LOG).exists());
    }

    #[test]
    fn next_log_past_its_size_becomes_next_log_1_and_a_new_one_starts() {
        use std::os::fd::AsRawFd;
        let dir = scratch("rotate");
        let log = dir.join(STDERR_LOG);
        // a stand-in for stderr: an fd of its own, pointed at next.log
        let fd = std::fs::File::open("/dev/null").unwrap();
        point(fd.as_raw_fd(), &log).unwrap();
        let mut w = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(libc::dup(fd.as_raw_fd())) };
        w.write_all(&[b'a'; 100]).unwrap();
        assert!(!keep_under(&log, 100, fd.as_raw_fd()).unwrap(), "at the size: kept");
        w.write_all(b"b").unwrap();
        assert!(keep_under(&log, 100, fd.as_raw_fd()).unwrap());
        assert_eq!(std::fs::metadata(dir.join("next.log.1")).unwrap().len(), 101);
        // what's written after goes to the new one
        let mut after = unsafe { <std::fs::File as std::os::fd::FromRawFd>::from_raw_fd(libc::dup(fd.as_raw_fd())) };
        after.write_all(b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "new");
        // and a second time, the one before goes
        after.write_all(&[b'c'; 200]).unwrap();
        assert!(keep_under(&log, 100, fd.as_raw_fd()).unwrap());
        assert!(std::fs::read_to_string(dir.join("next.log.1")).unwrap().starts_with("new"));
    }

    #[test]
    fn a_report_says_who_where_what_and_the_backtrace() {
        let dir = scratch("report");
        let r = Report { thread: "live-events".into(), message: "boom".into(), place: "a.rs:1:2".into(), backtrace: "0: main".into() };
        let one = r.write_in(&dir).unwrap();
        let two = r.write_in(&dir).unwrap();
        assert_ne!(one, two, "two at once: two files");
        let text = std::fs::read_to_string(one).unwrap();
        assert!(text.contains("thread 'live-events' panicked at a.rs:1:2:\nboom\n\nbacktrace:\n0: main"), "{text}");
        assert_eq!(message(&"words" as &(dyn std::any::Any + Send)), "words");
        assert_eq!(message(&String::from("owned") as &(dyn std::any::Any + Send)), "owned");
        assert_eq!(message(&7_u8 as &(dyn std::any::Any + Send)), "(a panic with no message)");
    }
}
