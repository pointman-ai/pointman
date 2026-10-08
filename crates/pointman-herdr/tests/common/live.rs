//! For the live tests: the isolated `pointman-herdr-test` session, never anyone else's.
//!
//! The server is started (unless it's already running) with a clean environment and a config of
//! its own (`/bin/sh` panes, no update checks, no agent resume), and stopped when the test ends,
//! even if it fails.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::time::Duration;

use pointman_herdr::{server, Client, ClientOptions, SocketTarget};

/// The only session the live tests touch.
pub const SESSION: &str = "pointman-herdr-test";

const CONFIG: &str = r#"onboarding = false

[terminal]
default_shell = "/bin/sh"
shell_mode = "non_login"

[update]
version_check = false
manifest_check = false

[session]
resume_agents_on_restore = false
"#;

/// The herdr binary: `MB_HERDR_BIN`, else `~/.local/bin/herdr` if it's there, else `herdr`.
pub fn herdr_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("MB_HERDR_BIN") {
        return bin.into();
    }
    let local = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/bin/herdr");
    if local.exists() {
        local
    } else {
        "herdr".into()
    }
}

/// The test session's target, after checking it resolves where it should.
pub fn target() -> SocketTarget {
    let target = SocketTarget::session(SESSION).unwrap();
    let path = target.resolve().unwrap();
    assert!(
        path.ends_with(format!("sessions/{SESSION}/herdr.sock")),
        "refusing to test against {}: not the {SESSION} session",
        path.display()
    );
    target
}

/// The running test server. Dropping it stops the server (through its socket) and reaps the
/// process if this test started it.
pub struct TestServer {
    pub client: Client,
    pub started_here: bool,
    child: Option<Child>,
    socket: PathBuf,
}

impl TestServer {
    pub async fn start() -> TestServer {
        let target = target();
        let socket = target.resolve().unwrap();
        let options = ClientOptions::default();
        if let Ok(client) = Client::connect_with(target.clone(), options.clone()).await {
            eprintln!("using the running {SESSION} server at {}", socket.display());
            return TestServer { client, started_here: false, child: None, socket };
        }
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
        let config = dir.join("pointman-herdr-test-config.toml");
        std::fs::write(&config, CONFIG).unwrap();
        let log = std::fs::File::create(dir.join("pointman-herdr-test-server.out")).unwrap();
        let mut cmd = server::headless_command(&herdr_bin(), SESSION, Some(&config)).unwrap();
        cmd.current_dir(&dir).stdin(Stdio::null()).stdout(log.try_clone().unwrap()).stderr(log);
        let child = cmd.spawn().expect("starting herdr (set MB_HERDR_BIN if it isn't at ~/.local/bin/herdr)");
        eprintln!("started a {SESSION} server, pid {}", child.id());
        let client =
            Client::connect_when_ready(target, options, Duration::from_secs(15)).await.expect("herdr didn't come up");
        TestServer { client, started_here: true, child: Some(child), socket }
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        // Synchronous, so it works while unwinding from a failed assertion.
        if let Ok(mut s) = std::os::unix::net::UnixStream::connect(&self.socket) {
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = s.write_all(b"{\"id\":\"pointman-herdr-test-stop\",\"method\":\"server.stop\",\"params\":{}}\n");
            let mut line = String::new();
            let _ = BufReader::new(&s).read_line(&mut line);
            eprintln!("stopped the {SESSION} server: {}", line.trim());
        }
        if let Some(child) = self.child.as_mut() {
            for _ in 0..50 {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Wait for an event (or notice) that `pick` accepts, up to `within`.
pub async fn wait_for<T>(
    watch: &mut pointman_herdr::Watch,
    within: Duration,
    mut pick: impl FnMut(&pointman_herdr::Notice) -> Option<T>,
) -> T {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        let notice = tokio::time::timeout_at(deadline, watch.next()).await.expect("no such notice in time");
        if let Some(t) = pick(&notice) {
            return t;
        }
    }
}

/// Microsecond timings: p50, p95, p99, max, mean.
pub fn summary(mut us: Vec<u128>) -> String {
    us.sort_unstable();
    let at = |q: f64| us[((us.len() as f64 - 1.0) * q).round() as usize];
    let mean = us.iter().sum::<u128>() / us.len() as u128;
    format!(
        "n={} p50={}µs p95={}µs p99={}µs max={}µs mean={}µs",
        us.len(),
        at(0.5),
        at(0.95),
        at(0.99),
        us[us.len() - 1],
        mean
    )
}
