//! What a machine's node tells core on its own, as the Python node did (James, thread 649 [4328]:
//! Rust-only): on with `run --reports`, which the switch sets once the Python node is gone, so two nodes
//! on one machine never send these over each other.
//!
//! - **Heartbeat** (`/v1/node/agent/heartbeat`, within 10 s of a change, else every 30 s: VEL-9): that this
//!   machine's node is up ("online" is seen in the last 90 s), with its version, platform and free disk, its
//!   extensions (the host's status) and those it could add (`detected`), its agents and runs, and the devices
//!   it trusts. The dailies extension's folder status goes where the Python node's own publishing was
//!   (`root`, `queue`, `failures`), so the Machines page still shows it.
//! - **Sessions** (`/v1/node/agent/sessions`, within seconds of a change, else each minute): the Claude
//!   Code sessions open here, from Claude Code's own registry (~/.claude/sessions/<pid>.json), each
//!   with the hash of the board token it's set up with, so core knows whose it is without the token.
//! - **Metrics** (`/v1/node/agent/metrics`, each minute): CPU, memory, GPU, temperature and load, for the
//!   telemetry board, from the tools the system ships (agent/machine.py's readings).
//! - **What each session uses** goes with the sessions it reports (James, thread 6216 [7324]: measure
//!   first): `ram_mb`, `procs` and its biggest processes (`top`), worked out when a report goes, and
//!   `scratch_mb` (`scratch_partial` when the walk stopped short), sized in the background every 15
//!   minutes (footprint.rs).
//! - **Garbage collection** every 6 hours (gc.rs): what agents left behind, stopped or removed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tracing::{debug, info, warn};

use crate::stream::Stream;
use crate::socketwire::{self, Line};
use crate::types::pointman::node::v1::{SocketGcItem, SocketGcTotal, SocketNodeGcAnswer, SocketNodeGcPlanAnswer};

/// What garbage collection did, or in a dry run would.
pub enum Collected {
    Plan(SocketNodeGcPlanAnswer),
    Done(SocketNodeGcAnswer),
}

impl Collected {
    /// As the socket says it.
    pub fn line(&self) -> Line {
        match self {
            Collected::Plan(p) => socketwire::answer(p, &["uv"]),
            Collected::Done(d) => socketwire::answer(d, &["uv"]),
        }
    }
}

/// The extensions' status for the heartbeat (the extension host's, when it's there).
pub type Status = Arc<dyn Fn() -> Value + Send + Sync>;

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

async fn post(stream: &Stream, path: &str, body: &Value) -> Result<u16, String> {
    let raw = serde_json::value::to_raw_value(body).map_err(|e| e.to_string())?;
    stream
        .call("POST", path, &Map::new(), &BTreeMap::new(), Some(&raw))
        .await
        .map(|r| r.status)
        .map_err(|e| format!("{e:?}"))
}

// ------------------------------------------------------------------------------- sessions

#[cfg(unix)]
fn alive(pid: i64) -> bool {
    if pid <= 0 || pid > i32::MAX as i64 {
        return false;
    }
    let r = unsafe { libc::kill(pid as i32, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(windows)]
fn alive(pid: i64) -> bool {
    u32::try_from(pid).is_ok_and(crate::compat::alive)
}

fn token_hash(server: &Value) -> Option<String> {
    crate::wakes::token_of(server).map(|t| format!("{:x}", Sha256::digest(t.as_bytes())))
}

fn board_entry(servers: &Value) -> Option<&Value> {
    crate::wakes::BOARD_NAMES.iter().find_map(|n| servers.get(*n))
}

/// Whether an open session is one for the board to know about: not one in a temporary folder (a test's
/// scratch board) or an extension's own (wake.py's `_board_session`).
pub fn board_session(cwd: &str, skip: &[PathBuf]) -> bool {
    let p = Path::new(cwd);
    let real = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    !skip.iter().any(|s| {
        let s = s.canonicalize().unwrap_or_else(|_| s.clone());
        real.starts_with(&s)
    })
}

/// The open sessions in Claude Code's registry, each with its board token's hash (sessions.py's
/// `live_sessions`), sorted by session id.
pub fn live_sessions(registry: &Path, claude_json: &Path, skip: &[PathBuf]) -> Vec<Value> {
    let d: Value = std::fs::read(claude_json).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let user = board_entry(&d["mcpServers"]).and_then(token_hash);
    let mut out: Vec<Value> = Vec::new();
    for entry in std::fs::read_dir(registry).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(s) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
            continue;
        };
        let (Some(pid), Some(sid)) = (s["pid"].as_i64(), s["sessionId"].as_str()) else { continue };
        if sid.is_empty() || !alive(pid) {
            continue;
        }
        let cwd = s["cwd"].as_str().unwrap_or_default();
        if !cwd.is_empty() && !board_session(cwd, skip) {
            continue;
        }
        let local = d["projects"].get(cwd).and_then(|p| board_entry(&p["mcpServers"])).and_then(token_hash);
        let started = s["startedAt"].as_f64().map(|ms| ms / 1000.0).filter(|t| *t > 0.0);
        out.push(json!({"session_id": sid, "name": s["name"], "cwd": s["cwd"], "pid": pid, "status": s["status"],
                        "kind": s["kind"], "version": s["version"], "started_at": started,
                        "token_hash": local.or_else(|| user.clone())}));
    }
    out.sort_by(|a, b| a["session_id"].as_str().cmp(&b["session_id"].as_str()));
    out
}

/// The sessions with what each uses: its processes' memory now, and its scratch folder's last size; and
/// which agent it is, when it's one of this node's.
pub fn with_usage(
    mut live: Vec<Value>,
    sizes: &crate::footprint::Sizes,
    agents: &std::collections::HashMap<String, String>,
) -> Vec<Value> {
    let root = crate::footprint::claude_tmp();
    let ids: Vec<(String, i32, Option<PathBuf>)> = live
        .iter()
        .filter_map(|s| {
            let sid = s["session_id"].as_str()?;
            Some((sid.to_string(), s["pid"].as_i64()? as i32, crate::footprint::scratch_of(&root, sid)))
        })
        .collect();
    let usage = crate::footprint::per_session(&crate::footprint::processes(), &ids);
    for s in &mut live {
        let sid = s["session_id"].as_str().unwrap_or_default().to_string();
        if let Some(handle) = agents.get(&sid) {
            s["handle"] = json!(handle);
        }
        if let Some(u) = usage.get(&sid) {
            s["ram_mb"] = json!(u.ram_mb);
            s["procs"] = json!(u.procs);
            s["top"] = json!(u.top);
        }
        if let Some((mb, all)) = sizes.get(&sid) {
            s["scratch_mb"] = json!(mb);
            if !all {
                s["scratch_partial"] = json!(true);
            }
        }
    }
    live
}

// ------------------------------------------------------------------------------- metrics

fn run(cmd: &str, args: &[&str]) -> String {
    std::process::Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn find_f64(text: &str, before: &str, after: &str) -> Option<f64> {
    let i = text.find(before)? + before.len();
    let rest = &text[i..];
    let rest = rest.trim_start_matches(after);
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// The CPUs' ticks (user, system, idle, nice), all cores together, as the kernel counts them for top.
/// Read straight from it, since `top -l 2` walks every process: 13–16 s and 2.4 s of CPU each minute
/// with ~1,150 processes on the Mac (9 Oct, thread 6216).
#[cfg(target_os = "macos")]
fn mac_cpu_ticks() -> Option<[u32; 4]> {
    static HOST: std::sync::OnceLock<libc::mach_port_t> = std::sync::OnceLock::new();
    // one send right, kept: libc points at the mach2 crate for this, which one call doesn't need
    #[allow(deprecated)]
    let host = *HOST.get_or_init(|| unsafe { libc::mach_host_self() });
    let mut info = libc::host_cpu_load_info { cpu_ticks: [0; libc::CPU_STATE_MAX as usize] };
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    let got = unsafe {
        libc::host_statistics(
            host,
            libc::HOST_CPU_LOAD_INFO,
            &mut info as *mut libc::host_cpu_load_info as libc::host_info_t,
            &mut count,
        )
    };
    (got == libc::KERN_SUCCESS).then_some(info.cpu_ticks)
}

#[cfg(not(target_os = "macos"))]
fn mac_cpu_ticks() -> Option<[u32; 4]> {
    None
}

/// The share of the ticks between two readings that weren't idle, in percent to one place. The counts
/// are 32-bit and all cores' together, so a Mac up for weeks wraps them: each is taken modulo.
fn busy_between(a: [u32; 4], b: [u32; 4]) -> Option<f64> {
    let d: Vec<u64> = a.iter().zip(b).map(|(x, y)| u64::from(y.wrapping_sub(*x))).collect();
    let total: u64 = d.iter().sum();
    let idle = d[2]; // CPU_STATE_IDLE
    (total > 0).then(|| ((total - idle) as f64 * 1000.0 / total as f64).round() / 10.0)
}

/// A Mac's: CPU over a second, memory as Activity Monitor counts it (active, wired and compressed pages),
/// GPU use, the battery's temperature, and the load.
pub fn mac_sample() -> Value {
    let first = mac_cpu_ticks();
    std::thread::sleep(Duration::from_secs(1));
    let cpu = first.zip(mac_cpu_ticks()).and_then(|(a, b)| busy_between(a, b));
    let total: Option<f64> = run("sysctl", &["-n", "hw.memsize"]).trim().parse().ok();
    let vm = run("vm_stat", &[]);
    let page = find_f64(&vm, "page size of ", "");
    let pages: f64 = ["Pages active:", "Pages wired down:", "Pages occupied by compressor:"]
        .iter()
        .filter_map(|k| find_f64(&vm, k, " ").map(|v| v.max(0.0)))
        .sum();
    let gb = 1024f64.powi(3);
    let used = page.filter(|_| pages > 0.0).map(|p| (pages * p / gb * 100.0).round() / 100.0);
    let gpu = find_f64(&run("ioreg", &["-r", "-d", "1", "-c", "IOAccelerator"]), "\"Device Utilization %\"=", "");
    let temp = find_f64(&run("ioreg", &["-r", "-n", "AppleSmartBattery"]), "\"Temperature\" = ", "")
        .map(|t| (t / 10.0).round() / 10.0);
    let load = find_f64(&run("sysctl", &["-n", "vm.loadavg"]), "{ ", "");
    json!({"t": now(), "cpu": cpu, "mem_used": used, "mem_total": total.map(|t| (t / gb * 10.0).round() / 10.0),
           "gpu": gpu, "temp": temp, "thermal": thermal(&run("pmset", &["-g", "therm"])), "load": load,
           "disk": disk()})
}

/// The home volume's space in use, in %, as `df` counts it (of what isn't kept back for root): for the telemetry
/// dashboard's machines (thread 15619).
#[cfg(unix)]
fn disk() -> Option<f64> {
    let home = std::ffi::CString::new(crate::config::home().into_os_string().into_encoded_bytes()).ok()?;
    // SAFETY: statvfs fills the struct it's given
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(home.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let used = s.f_blocks.saturating_sub(s.f_bfree) as f64;
    let room = used + s.f_bavail as f64;
    (room > 0.0).then(|| (used * 1000.0 / room).round() / 10.0)
}

/// Windows: the volume's use isn't read yet (MB-358).
#[cfg(windows)]
fn disk() -> Option<f64> {
    None
}

/// "nominal", or the warning level macOS has recorded (`pmset -g therm`); None when it can't say.
pub fn thermal(out: &str) -> Option<String> {
    if out.trim().is_empty() {
        return None;
    }
    let level = regex::Regex::new(r"(?im)thermal warning level.*?(\d+|[a-z]+)\s*$").expect("a valid pattern");
    match level.captures(out) {
        Some(c) if !out.contains("No thermal warning level has been recorded") => Some(format!("warning {}", &c[1])),
        _ => Some("nominal".into()),
    }
}

fn cpu_times() -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let line: Vec<u64> =
        stat.lines().next()?.split_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect();
    if line.len() < 5 {
        return None;
    }
    let total: u64 = line.iter().sum();
    Some((total - line[3] - line[4], total))
}

/// A Linux machine's: /proc for CPU, memory and load, nvidia-smi for an NVIDIA GPU.
pub fn linux_sample() -> Value {
    let first = cpu_times();
    std::thread::sleep(Duration::from_secs(1));
    let second = cpu_times();
    let cpu = match (first, second) {
        (Some(a), Some(b)) if b.1 > a.1 => Some(((b.0 - a.0) as f64 * 1000.0 / (b.1 - a.1) as f64).round() / 10.0),
        _ => None,
    };
    let mem = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let kb = |k: &str| find_f64(&mem, k, " ");
    let gb = 1024f64.powi(2);
    let total = kb("MemTotal:");
    let used = total.zip(kb("MemAvailable:")).map(|(t, a)| ((t - a) / gb * 100.0).round() / 100.0);
    let smi = run("nvidia-smi", &["--query-gpu=utilization.gpu,temperature.gpu", "--format=csv,noheader,nounits"]);
    let rows: Vec<(f64, f64)> = smi
        .lines()
        .filter_map(|l| {
            let mut it = l.split(',').map(|x| x.trim().parse::<f64>());
            Some((it.next()?.ok()?, it.next()?.ok()?))
        })
        .collect();
    let gpu =
        (!rows.is_empty()).then(|| (rows.iter().map(|r| r.0).sum::<f64>() / rows.len() as f64 * 10.0).round() / 10.0);
    let temp = rows.iter().map(|r| r.1).fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t))));
    let load =
        std::fs::read_to_string("/proc/loadavg").ok().and_then(|l| l.split_whitespace().next()?.parse::<f64>().ok());
    json!({"t": now(), "cpu": cpu, "mem_used": used, "mem_total": total.map(|t| (t / gb * 10.0).round() / 10.0),
           "gpu": gpu, "temp": temp, "thermal": Value::Null, "load": load, "disk": disk()})
}

// ------------------------------------------------------------------------------- the heartbeat

/// The OS and its version, as Python's `platform.platform(terse=True)` says them: "macOS-26.5",
/// "Linux-6.6.52".
#[cfg(unix)]
pub fn platform() -> String {
    if cfg!(target_os = "macos") {
        let v = run("sw_vers", &["-productVersion"]);
        return if v.trim().is_empty() { "macOS".into() } else { format!("macOS-{}", v.trim()) };
    }
    // SAFETY: uname fills the struct it's given
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut u) } != 0 {
        return std::env::consts::OS.into();
    }
    let field = |f: &[libc::c_char]| {
        let bytes: Vec<u8> = f.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    };
    format!("{}-{}", field(&u.sysname), field(&u.release))
}

/// Windows: "Windows", as Python's `platform.platform(terse=True)` starts.
#[cfg(windows)]
pub fn platform() -> String {
    "Windows".into()
}

/// Free space where the node keeps its work, in GB to one place (the Python node's `disk_free_gb`).
#[cfg(unix)]
pub fn disk_free_gb(path: &Path) -> Option<f64> {
    let c = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: statvfs fills the struct it's given, from a NUL-terminated path
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let free = st.f_bavail as f64 * st.f_frsize as f64;
    Some((free / 1e8).round() / 10.0)
}

#[cfg(windows)]
pub fn disk_free_gb(path: &Path) -> Option<f64> {
    let free = crate::compat::free_bytes(path).ok()? as f64;
    Some((free / 1e8).round() / 10.0)
}

/// The extensions this machine could run, by core's detect paths for this platform: what the apps offer to add
/// (extensions.py's `detected`; no allowlist since James, thread 649 [12181]).
pub fn detected(table: &Value) -> Vec<String> {
    let os = if cfg!(target_os = "macos") { "macos" } else { std::env::consts::OS };
    let mut out: Vec<String> = table
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, d)| {
            d[os].as_array().into_iter().flatten().filter_map(Value::as_str).any(|p| Path::new(p).exists())
        })
        .map(|(id, _)| id.clone())
        .collect();
    out.sort();
    out
}

/// A page of ListPackages' answer as the detect table [`detected`] reads: each package's `detect`, by its id.
fn packages_detect(page: &Value) -> Map<String, Value> {
    let packages = page["packages"].as_array().into_iter().flatten();
    packages.filter_map(|p| Some((p["id"].as_str()?.to_string(), p["detect"].clone()))).collect()
}

/// The agents this machine wakes, by handle: wake.toml's and those with a token file here (an agent the
/// Rust node spawned has only that, MB-349), each once, sorted.
pub fn agents(wake_toml: &Path, agents_dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = crate::cli::setup::load_wake(wake_toml, &crate::config::home())
        .map(|w| w.agents.into_iter().map(|a| a.handle).collect())
        .unwrap_or_default();
    for e in std::fs::read_dir(agents_dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(handle) = name.strip_suffix(".token").filter(|h| !h.is_empty() && !h.starts_with('.')) {
            out.push(handle.to_string());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// What [`publishing`] copies to the heartbeat's top from the dailies' status event.
const PUBLISHING: [&str; 6] = ["root", "queue", "failures", "last_scan", "baseline", "last_error"];

/// The dailies' folder status (its `dailies.status` event) as the Python node's own publishing said it.
fn publishing(extensions: &Value) -> Option<Map<String, Value>> {
    let status = extensions.as_array()?.iter().find(|e| e["id"] == "dailies")?["events"].get("dailies.status")?;
    let mut out = Map::new();
    for k in PUBLISHING {
        if let Some(v) = status.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    out.insert("dailies".into(), json!(true));
    Some(out)
}

// ------------------------------------------------------------------------------- the heartbeat

/// How often the heartbeat's info is read: a change goes within this long.
const BEAT_TICK: Duration = Duration::from_secs(10);
/// The longest an unchanged heartbeat waits. Core stores an unchanged one at most every 30 s (app.py's
/// HEARTBEAT_WRITE_SECONDS) and calls a node online for 90 s, so the two in three sent every 10 s were thrown away
/// (VEL-9).
const BEAT_EVERY: Duration = Duration::from_secs(30);
/// Free disk moving less than this isn't a change: the next heartbeat, BEAT_EVERY at most, says it.
const DISK_STEP_GB: f64 = 1.0;

/// What core last took of the heartbeat, and when, so one that says nothing new waits.
#[derive(Default)]
struct Beat {
    took: Option<(Value, std::time::Instant)>,
}

impl Beat {
    /// Whether `info` goes now: core has none yet, BEAT_EVERY has passed, or it says something new.
    fn due(&self, info: &Value, now: std::time::Instant) -> bool {
        let Some((took, at)) = &self.took else { return true };
        now.duration_since(*at) >= BEAT_EVERY || says_new(took, info)
    }

    fn took(&mut self, info: Value, at: std::time::Instant) {
        self.took = Some((info, at));
    }
}

/// Whether `now` says more than `was` did: anything in it, but free disk only once it moved DISK_STEP_GB, and
/// extensions' events (with the dailies' status copied to the top) not at all. An extension whose events change
/// often, progress or counts, made every tick new (velocity, VEL-9): they go with the next heartbeat, BEAT_EVERY at
/// most, so a panel they refresh (rota's Accounts) goes stale up to 30 s after, not 10 s. Its state, error and
/// version still go at once.
fn says_new(was: &Value, now: &Value) -> bool {
    let disk = |i: &Value| i["disk_free_gb"].as_f64();
    let moved = match (disk(was), disk(now)) {
        (Some(a), Some(b)) => (a - b).abs() >= DISK_STEP_GB,
        (a, b) => a.is_some() != b.is_some(),
    };
    let rest = |i: &Value| {
        let mut i = i.clone();
        if let Some(o) = i.as_object_mut() {
            o.remove("disk_free_gb");
            for k in PUBLISHING.into_iter().chain(["dailies"]) {
                o.remove(k);
            }
        }
        if let Some(extensions) = i.get_mut("extensions").and_then(Value::as_array_mut) {
            for e in extensions.iter_mut().filter_map(Value::as_object_mut) {
                e.remove("events");
            }
        }
        i
    };
    moved || rest(was) != rest(now)
}

// ------------------------------------------------------------------------------- the loops

pub struct Reports {
    pub stream: Arc<Stream>,
    pub machine: String,
    pub claude_json: PathBuf,
    pub registry: PathBuf,
    /// Folders whose sessions aren't the board's: temporary ones and the extensions' own.
    pub skip: Vec<PathBuf>,
    pub runs: Arc<crate::runs::Runs>,
    pub extensions: Option<Status>,
    /// node-allow.toml: the devices this machine trusts go in the heartbeat, as fingerprints (D1 of
    /// "Approving a device", terminals-signing.md), so the apps know where each is trusted.
    pub allow_file: PathBuf,
    /// wake.toml: the agents this machine wakes, by handle.
    pub wake_toml: PathBuf,
    /// The agents' token files (`<handle>.token`): those the Rust node spawned are only there.
    pub agents_dir: PathBuf,
    /// Where free disk is measured (the node's cache).
    pub disk: PathBuf,
    /// The sessions' scratch folders' last sizes.
    pub sizes: Arc<crate::footprint::Sizes>,
    /// Which of this node's agents each session is, by session id.
    pub agents: Option<Agents>,
}

/// This node's agents by their session id.
pub type Agents = Arc<dyn Fn() -> std::collections::HashMap<String, String> + Send + Sync>;

impl Reports {
    pub fn default_skip(extensions_dir: &Path) -> Vec<PathBuf> {
        vec![
            std::env::temp_dir(),
            PathBuf::from("/tmp"),
            PathBuf::from("/var/tmp"),
            extensions_dir.to_path_buf(),
            // where extensions keep their work (Open Design's designs run Claude Code there)
            crate::extensions::default_state_dir().join("extensions"),
        ]
    }

    /// The loops, and the reports for whoever else asks (the socket's `node.gc`).
    pub fn start(self) -> Arc<Reports> {
        let me = Arc::new(self);
        let (a, b, c, d, e) = (me.clone(), me.clone(), me.clone(), me.clone(), me.clone());
        tokio::spawn(async move { a.heartbeat().await });
        tokio::spawn(async move { b.sessions().await });
        tokio::spawn(async move { c.metrics().await });
        tokio::spawn(async move { d.scratch().await });
        tokio::spawn(async move { e.collect().await });
        me
    }

    /// What the heartbeat says (the Python node's `info()`, less what moved: Resolve is an extension now).
    pub fn info(&self, platform: &str, detect: &Value) -> Value {
        let allow = crate::wakes::Allow::load(&self.allow_file).unwrap_or_default();
        let extensions = self.extensions.as_ref().map(|s| s()).unwrap_or_else(|| json!([]));
        let agents = agents(&self.wake_toml, &self.agents_dir);
        let disk = if self.disk.exists() { self.disk.clone() } else { crate::config::home() };
        let mut info = json!({"hostname": self.machine, "version": crate::proto::VERSION, "node": "rust",
                              "platform": platform, "disk_free_gb": disk_free_gb(&disk),
                              "detected": detected(detect),
                              "wake": {"agents": agents, "running": self.runs.running()},
                              "devices": allow.devices.into_iter().map(|d| d.fingerprint).collect::<Vec<_>>()});
        if let (Some(publishing), Some(i)) = (publishing(&extensions), info.as_object_mut()) {
            i.extend(publishing);
        }
        info["extensions"] = extensions;
        info
    }

    /// Core's detect paths for each extension, `{id: {macos: […], linux: […]}}`: each package's `detect`, as
    /// PackageService.ListPackages gives them (GET /v1/packages, every page); None when it can't say.
    async fn detect_table(&self) -> Option<Value> {
        let (mut table, mut query) = (Map::new(), Map::new());
        loop {
            let r = self.stream.call("GET", "/v1/packages", &query, &BTreeMap::new(), None).await.ok()?;
            let page = (r.status == 200).then(|| r.body.and_then(|b| serde_json::from_str::<Value>(b.get()).ok()));
            let page = page.flatten()?;
            table.extend(packages_detect(&page));
            match page["page"]["next"].as_str() {
                Some(next) if query.get("after").and_then(Value::as_str) != Some(next) => {
                    query.insert("after".into(), json!(next))
                }
                _ => return Some(Value::Object(table)),
            };
        }
    }

    async fn heartbeat(self: Arc<Self>) {
        let platform = tokio::task::spawn_blocking(platform).await.unwrap_or_else(|_| std::env::consts::OS.into());
        let (mut asked, mut table): (Option<std::time::Instant>, Value) = (None, Value::Null);
        let mut beat = Beat::default();
        loop {
            // asked once an hour; the last answer stands while core can't say
            if asked.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)) {
                asked = Some(std::time::Instant::now());
                if let Some(t) = self.detect_table().await {
                    table = t;
                }
            }
            // its files read off the runtime's threads (sandboxd's hang on 8 Oct)
            let (me, p, t) = (self.clone(), platform.clone(), table.clone());
            let info = tokio::task::spawn_blocking(move || me.info(&p, &t)).await.unwrap_or(Value::Null);
            if beat.due(&info, std::time::Instant::now()) {
                match post(&self.stream, "/v1/node/agent/heartbeat", &json!({"info": info})).await {
                    Ok(s) if s < 300 => beat.took(info, std::time::Instant::now()),
                    Ok(s) => debug!("heartbeat: core answered {s}"),
                    Err(e) => warn!("heartbeat: {e}"),
                }
            }
            tokio::time::sleep(BEAT_TICK).await;
        }
    }

    async fn sessions(self: Arc<Self>) {
        let (mut last, mut sent) = (String::new(), 0.0);
        loop {
            let (registry, claude_json, skip) = (self.registry.clone(), self.claude_json.clone(), self.skip.clone());
            let live = tokio::task::spawn_blocking(move || live_sessions(&registry, &claude_json, &skip))
                .await
                .unwrap_or_default();
            let key = serde_json::to_string(
                &live
                    .iter()
                    .map(|s| (&s["session_id"], &s["status"], &s["name"], &s["token_hash"]))
                    .collect::<Vec<_>>(),
            )
            .unwrap_or_default();
            if key != last || now() - sent > 60.0 {
                let (sizes, mut live) = (self.sizes.clone(), live);
                let agents = self.agents.as_ref().map(|a| a()).unwrap_or_default();
                live = tokio::task::spawn_blocking(move || with_usage(live, &sizes, &agents)).await.unwrap_or_default();
                let body = json!({"machine": self.machine, "sessions": live});
                match post(&self.stream, "/v1/node/agent/sessions", &body).await {
                    Ok(s) if s < 300 => (last, sent) = (key, now()),
                    Ok(s) => debug!("sessions: core answered {s}"),
                    Err(e) => warn!("sessions: {e}"),
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    }

    /// Sizes the open sessions' scratch folders, each at most every 15 minutes, one at a time.
    async fn scratch(self: Arc<Self>) {
        loop {
            let (registry, claude_json, skip, sizes) =
                (self.registry.clone(), self.claude_json.clone(), self.skip.clone(), self.sizes.clone());
            let _ = tokio::task::spawn_blocking(move || {
                let root = crate::footprint::claude_tmp();
                let live: Vec<(String, PathBuf)> = live_sessions(&registry, &claude_json, &skip)
                    .iter()
                    .filter_map(|s| {
                        let sid = s["session_id"].as_str()?;
                        Some((sid.to_string(), crate::footprint::scratch_of(&root, sid)?))
                    })
                    .collect();
                sizes.refresh(&live);
            })
            .await;
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }

    /// Garbage collection (gc.rs): 5 minutes after the node starts and every 6 hours after, what agents left
    /// behind is worked out, checked again, and stopped or removed, each logged with why.
    async fn collect(self: Arc<Self>) {
        tokio::time::sleep(Duration::from_secs(300)).await;
        loop {
            let (me, said) = (self.clone(), self.roster().await);
            let _ = tokio::task::spawn_blocking(move || me.gc(false, said)).await;
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    }

    /// Core's word on who's live and who's despawned in this machine's workspace (`GET /v1/node/agents`, MB-408),
    /// for [`Reports::gc`]; None while it can't say, and then nothing goes for being a despawned agent's.
    pub async fn roster(&self) -> Option<Value> {
        let (query, headers) = (Map::from_iter([("machine".to_string(), json!(self.machine))]), BTreeMap::new());
        let call = self.stream.call("GET", "/v1/node/agents", &query, &headers, None);
        match tokio::time::timeout(Duration::from_secs(30), call).await {
            Ok(Ok(r)) if r.status == 200 => r.body.and_then(|b| serde_json::from_str(b.get()).ok()),
            Ok(Ok(r)) => {
                warn!("gc: core answered {} when asked who's despawned", r.status);
                None
            }
            Ok(Err(e)) => {
                warn!("gc: core didn't say who's despawned: {e:?}");
                None
            }
            Err(_) => {
                warn!("gc: core didn't say who's despawned within 30 s");
                None
            }
        }
    }

    /// One garbage collection now, as the 6-hourly one (`pointman gc`): what it stopped and removed, or with
    /// `dry_run` what it would, each with its kind, size and why, and the worktrees it keeps. `said` is core's
    /// word on who's despawned ([`Reports::roster`]). Blocks: it reads the disk and the processes.
    pub fn gc(&self, dry_run: bool, said: Option<Value>) -> Collected {
        use crate::gc::{Collect, Look};
        let by_session = self.agents.as_ref().map(|a| a()).unwrap_or_default();
        let mut keep: std::collections::HashSet<String> = by_session.keys().cloned().collect();
        let live = live_sessions(&self.registry, &self.claude_json, &self.skip);
        keep.extend(live.iter().filter_map(|s| s["session_id"].as_str().map(String::from)));
        // this node's own agents are live whatever core says
        let local = agents(&self.wake_toml, &self.agents_dir).into_iter().chain(by_session.into_values());
        let roster = said.as_ref().and_then(|v| crate::gc::Roster::from_core(v, local));
        let told = roster.is_some();
        let roster = roster.unwrap_or_default();
        let tmp = PathBuf::from("/tmp").canonicalize().unwrap_or_else(|_| PathBuf::from("/tmp"));
        let scratch = crate::footprint::claude_tmp();
        // and agents' worktrees: in the repositories they run in (wake.toml's agents, the sessions open, ~/agents)
        let mut folders: Vec<PathBuf> = crate::cli::setup::load_wake(&self.wake_toml, &crate::config::home())
            .map(|w| w.agents.into_iter().map(|a| a.dir).collect())
            .unwrap_or_default();
        folders.extend(live.iter().filter_map(|s| s["cwd"].as_str()).map(PathBuf::from));
        folders.push(crate::config::expand(Path::new(crate::wakes::AGENTS_HOME)));
        let places = crate::gc::places(&crate::gc::checkouts(&folders));
        let xcrun = PathBuf::from("/usr/bin/xcrun");
        let sims = if cfg!(target_os = "macos") && !roster.despawned.is_empty() {
            crate::gc::simulators(&xcrun)
        } else {
            vec![]
        };
        // build output may go from the scratch folders, /tmp, agents' worktrees, and the folders beside them
        let mut builds: Vec<PathBuf> = vec![scratch.clone(), tmp.clone()];
        builds.extend(places.roots.iter().cloned());
        builds.extend(places.beside.iter().filter_map(|b| b.parent().map(Path::to_path_buf)));
        builds.sort();
        builds.dedup();
        let bounds = crate::gc::Bounds { scratch: scratch.clone(), builds, xcrun };
        let look = Look { procs: crate::footprint::processes(), scratch, tmp: vec![tmp], places, keep, roster, sims };
        let plan = crate::gc::plan(&look, SystemTime::now());
        // sizes when they're only said (removing measures them)
        let mb = |p: &Path| if dry_run { crate::footprint::size_mb(p, crate::footprint::SIZE_CAP).0 } else { 0.0 };
        let items: Vec<SocketGcItem> = plan
            .iter()
            .map(|c| {
                let mut item = match c {
                    Collect::Stop { pid, name, mb, why } => SocketGcItem {
                        stop: Some(name.clone()),
                        pid: Some(*pid),
                        mb: Some(*mb),
                        why: why.clone(),
                        ..Default::default()
                    },
                    Collect::Scratch { path, why } | Collect::Build { path, why } | Collect::Worktree { path, why, .. } => {
                        SocketGcItem {
                            remove: Some(path.to_string_lossy().into_owned()),
                            mb: Some(mb(path)),
                            why: why.clone(),
                            ..Default::default()
                        }
                    }
                    Collect::Keep { path, why } => SocketGcItem {
                        keep: Some(path.to_string_lossy().into_owned()),
                        why: why.clone(),
                        ..Default::default()
                    },
                    Collect::Simulator { udid, name, mb, why } => SocketGcItem {
                        delete: Some(name.clone()),
                        udid: Some(udid.clone()),
                        mb: Some(*mb),
                        why: why.clone(),
                        ..Default::default()
                    },
                };
                item.kind = c.kind().into();
                item
            })
            .collect();
        let uv = crate::config::find_uv();
        if dry_run {
            return Collected::Plan(SocketNodeGcPlanAnswer {
                ok: true,
                dry_run: true,
                plan: items,
                despawned_known: Some(told),
                uv: uv.map(|_| "uv cache prune".to_string()),
                ..Default::default()
            });
        }
        let done = crate::gc::act(&plan, &crate::footprint::processes(), &bounds, SystemTime::now());
        let pruned = uv.map(|uv| match crate::gc::prune_uv(&uv) {
            Ok(said) => said,
            Err(e) => {
                warn!("gc: uv cache prune: {e}");
                format!("failed: {e}")
            }
        });
        info!(
            "gc: stopped {} process(es) ({:.0} MB) and removed {} folder(s) and simulator(s) ({:.1} GB); uv: {}",
            done.stopped,
            done.stopped_mb,
            done.removed,
            done.removed_mb / 1024.0,
            pruned.as_deref().unwrap_or("there's no uv here")
        );
        let kinds = done
            .kinds
            .iter()
            .map(|(k, (n, mb))| (k.to_string(), SocketGcTotal { n: *n as u32, mb: *mb, ..Default::default() }))
            .collect();
        Collected::Done(SocketNodeGcAnswer {
            ok: true,
            dry_run: false,
            plan: items,
            despawned_known: Some(told),
            stopped: done.stopped as u32,
            stopped_mb: done.stopped_mb,
            removed: done.removed as u32,
            removed_mb: done.removed_mb,
            kinds,
            uv: pruned,
            ..Default::default()
        })
    }

    async fn metrics(self: Arc<Self>) {
        loop {
            let sample =
                tokio::task::spawn_blocking(|| if cfg!(target_os = "macos") { mac_sample() } else { linux_sample() })
                    .await
                    .unwrap_or(Value::Null);
            if sample.is_object() {
                let body = json!({"machine": self.machine, "samples": [sample]});
                if let Err(e) = post(&self.stream, "/v1/node/agent/metrics", &body).await {
                    warn!("metrics: {e}");
                }
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mbn-reports-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_session_goes_with_what_it_uses_and_whose_it_is() {
        let me = std::process::id() as i64;
        let live = vec![json!({"session_id": "s-me", "pid": me}), json!({"session_id": "s-gone", "pid": 999_999_999})];
        let agents = std::collections::HashMap::from([("s-me".to_string(), "loupe".to_string())]);
        let out = with_usage(live, &crate::footprint::Sizes::default(), &agents);
        assert_eq!(out[0]["handle"], "loupe");
        assert!(out[0]["ram_mb"].as_f64().is_some_and(|m| m > 0.0) && out[0]["procs"].as_u64() >= Some(1), "{}", out[0]);
        assert!(out[0]["top"][0][0].is_string(), "{}", out[0]);
        assert!(out[0].get("scratch_mb").is_none(), "not sized yet");
        assert_eq!((out[1].get("handle"), &out[1]["procs"]), (None, &json!(0)));
    }

    #[test]
    fn open_sessions_come_from_the_registry_with_their_tokens_hash() {
        let d = scratch("sessions");
        let reg = d.join("sessions");
        std::fs::create_dir_all(&reg).unwrap();
        let me = std::process::id();
        let project = "/Users/x/Documents/scene";
        std::fs::write(
            reg.join("1.json"),
            json!({"pid": me, "sessionId": "b-2", "name": "scene", "cwd": project,
                                                  "status": "busy", "startedAt": 1_700_000_000_000u64})
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            reg.join("2.json"),
            json!({"pid": me, "sessionId": "a-1", "cwd": "/Users/x/Documents"}).to_string(),
        )
        .unwrap();
        std::fs::write(reg.join("3.json"), json!({"pid": 999_999_999, "sessionId": "gone"}).to_string()).unwrap();
        std::fs::write(
            reg.join("4.json"),
            json!({"pid": me, "sessionId": "scratch", "cwd": d.to_string_lossy()}).to_string(),
        )
        .unwrap();
        let cj = d.join("claude.json");
        std::fs::write(
            &cj,
            json!({"mcpServers": {"pointman": {"env": {"MB_TOKEN": "user-token"}}},
                   "projects": {project: {"mcpServers": {"message-board": {"env": {"MB_TOKEN": "scene-token"}}}}}})
            .to_string(),
        )
        .unwrap();
        let got = live_sessions(&reg, &cj, std::slice::from_ref(&d));
        let ids: Vec<&str> = got.iter().map(|s| s["session_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a-1", "b-2"], "a dead pid and a temporary folder's session are left out");
        let hash = |t: &str| format!("{:x}", Sha256::digest(t.as_bytes()));
        assert_eq!(got[0]["token_hash"], hash("user-token"));
        assert_eq!(got[1]["token_hash"], hash("scene-token"));
        assert_eq!(got[1]["started_at"], 1_700_000_000.0);
        assert_eq!(got[1]["status"], "busy");
    }

    #[test]
    fn the_heartbeat_says_what_the_python_node_s_did() {
        let d = scratch("heartbeat");
        let page = json!({"packages": [
            {"id": "blender", "name": "Blender", "detect": {"macos": ["/"], "linux": ["/"]}},
            {"id": "resolve", "detect": {"macos": ["/nonexistent/x"]}},
            {"id": "rota", "name": "Rota"},
            {"id": "unlisted", "detect": {"macos": ["/"], "linux": ["/"]}}]});
        let table = Value::Object(packages_detect(&page));
        assert_eq!(detected(&table), ["blender", "unlisted"], "its detect path is here: no allowlist names it");
        assert!(detected(&Value::Null).is_empty());
        let p = platform();
        assert!(p.starts_with("macOS-") || p.starts_with("Linux-"), "{p}");
        assert!(disk_free_gb(&d).is_some_and(|g| g > 0.0));
        assert_eq!(disk_free_gb(&d.join("nope")), None);
        // wake.toml's agents and those the Rust node spawned (only a token file), each once
        std::fs::write(d.join("wake.toml"), "[[agents]]\nhandle = \"scene\"\ndir = \"/tmp/scene\"\n").unwrap();
        std::fs::create_dir_all(d.join("agents")).unwrap();
        for f in ["scene.token", "rsreports.token", ".tmp.token", "notes.txt"] {
            std::fs::write(d.join("agents").join(f), "t").unwrap();
        }
        assert_eq!(agents(&d.join("wake.toml"), &d.join("agents")), ["rsreports", "scene"]);
        assert!(agents(&d.join("none.toml"), &d.join("none")).is_empty());
        // the dailies' folder status, where the Machines page reads the Python node's publishing
        let status = json!({"root": "/Users/x/Dailies", "queue": {"waiting": 1, "queued": 2, "active": [],
                            "published": 9, "failed": 0}, "failures": [], "syncs": 1, "last_scan": 5.0,
                            "baseline": 1.0, "last_error": null});
        let exts = json!([{"id": "rota", "events": {}}, {"id": "dailies", "events": {"dailies.status": status}}]);
        let got = publishing(&exts).unwrap();
        assert_eq!(got["root"], "/Users/x/Dailies");
        assert_eq!(got["queue"]["published"], 9);
        assert_eq!(got["dailies"], true);
        assert!(!got.contains_key("syncs"));
        assert!(publishing(&json!([{"id": "rota", "events": {}}])).is_none());
    }

    #[test]
    fn a_macs_readings_parse_from_its_tools_output() {
        assert_eq!(
            find_f64("Mach Virtual Memory Statistics: (page size of 16384 bytes)", "page size of ", ""),
            Some(16384.0)
        );
        assert_eq!(find_f64("Pages active:                            123456.", "Pages active:", " "), Some(123456.0));
        assert_eq!(find_f64("{ 2.53 2.10 1.98 }", "{ ", ""), Some(2.53));
        assert_eq!(find_f64(r#""Device Utilization %"=37,"#, "\"Device Utilization %\"=", ""), Some(37.0));
        let none =
            "Note: No thermal warning level has been recorded\nNote: No performance warning level has been recorded";
        assert_eq!(thermal(none).as_deref(), Some("nominal"));
        assert_eq!(thermal("2026-10-10 Thermal Warning Level: 2\n").as_deref(), Some("warning 2"));
        assert_eq!(thermal(""), None);
        let s = if cfg!(target_os = "macos") { mac_sample() } else { linux_sample() };
        assert!(s["t"].as_f64().is_some() && s.get("cpu").is_some() && s.get("mem_total").is_some());
        if cfg!(target_os = "macos") {
            assert!(s["cpu"].as_f64().is_some_and(|c| (0.0..=100.0).contains(&c)), "{s}");
        }
        assert!(s["disk"].as_f64().is_some_and(|d| d > 0.0 && d <= 100.0), "the home volume in use: {s}");
    }

    #[test]
    fn a_macs_cpu_is_the_ticks_that_werent_idle_and_counts_that_wrapped_still_add_up() {
        assert_eq!(busy_between([100, 50, 800, 50], [130, 60, 850, 60]), Some(50.0));
        assert_eq!(busy_between([u32::MAX - 9, 0, u32::MAX - 29, 0], [10, 0, 10, 0]), Some(33.3));
        assert_eq!(busy_between([5, 5, 5, 5], [5, 5, 5, 5]), None, "no time passed");
    }

    #[test]
    fn a_heartbeat_goes_when_it_says_something_new_or_every_30_s() {
        let t0 = std::time::Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let info = json!({"version": "0.4.5", "disk_free_gb": 75.0, "wake": {"running": []}});
        let mut beat = Beat::default();
        assert!(beat.due(&info, at(0)), "core has none yet");
        beat.took(info.clone(), at(0));
        assert!(!beat.due(&info, at(10)) && !beat.due(&info, at(20)), "nothing new: it waits");
        assert!(beat.due(&info, at(30)), "30 s on, core stores it again");

        let running = json!({"version": "0.4.5", "disk_free_gb": 75.0,
                             "wake": {"running": [{"handle": "loupe", "run_id": 7, "channel": 1}]}});
        assert!(beat.due(&running, at(10)), "a run started: at once");
        assert!(beat.due(&json!({"version": "0.4.5", "wake": {"running": []}}), at(10)), "no disk any more");

        let disk = |gb: f64| json!({"version": "0.4.5", "disk_free_gb": gb, "wake": {"running": []}});
        assert!(!beat.due(&disk(74.1), at(10)) && !beat.due(&disk(75.9), at(10)), "under 1 GB: the next one says it");
        assert!(beat.due(&disk(74.0), at(10)) && beat.due(&disk(80.0), at(10)), "1 GB or more: at once");
    }

    #[test]
    fn an_extensions_events_wait_for_the_next_heartbeat_but_its_state_error_and_version_go_at_once() {
        // the info around its extensions as Reports::info makes it, the dailies' status copied to its top
        let info = |extensions: Value| {
            let mut info = json!({"version": "0.4.5", "wake": {"running": []}});
            if let (Some(publishing), Some(i)) = (publishing(&extensions), info.as_object_mut()) {
                i.extend(publishing);
            }
            info["extensions"] = extensions;
            info
        };
        let rota = |version: &str, state: &str, error: Value, accounts: u64| {
            info(json!([{"id": "rota", "version": version, "state": state, "error": error,
                         "events": {"rota.accounts": {"accounts": accounts}}}]))
        };
        let was = rota("0.17.0", "running", Value::Null, 1);
        assert!(!says_new(&was, &rota("0.17.0", "running", Value::Null, 2)), "only its events changed");
        assert!(says_new(&was, &rota("0.17.0", "failed", Value::Null, 1)), "its state changed");
        assert!(says_new(&was, &rota("0.17.0", "running", json!("it stopped"), 1)), "an error");
        assert!(says_new(&was, &rota("0.17.1", "running", Value::Null, 1)), "a new version");
        assert!(says_new(&was, &info(json!([]))), "it went");

        let t0 = std::time::Instant::now();
        let mut beat = Beat::default();
        beat.took(was, t0);
        let later = rota("0.17.0", "running", Value::Null, 2);
        assert!(!beat.due(&later, t0 + Duration::from_secs(10)), "new events wait");
        assert!(beat.due(&later, t0 + Duration::from_secs(30)), "and go with the next heartbeat");

        let dailies = |queued: u64| {
            info(json!([{"id": "dailies", "version": "0.3.0", "state": "running", "error": null,
                         "events": {"dailies.status": {"root": "/videos", "queue": {"queued": queued}}}}]))
        };
        assert_eq!(dailies(2)["queue"]["queued"], 2, "copied to the top, for the Machines page");
        assert!(!says_new(&dailies(1), &dailies(2)), "its copy waits too");
    }
}
