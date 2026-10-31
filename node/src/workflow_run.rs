//! A workflow's `run` step (FLOW-37; its contract in gtm thread 22216 [24226] [24227], the plan in thread 24228 [24263]):
//! a script as the workflow's robot, with only the secrets that robot is granted. Core sends `workflow.run` to the node
//! bound to the step's machine with the script, its shell, the names of the vault items it may have (never their
//! values), its input and its timeout. This node:
//!
//! 1. opens its secrets first, from the job's own route (`GET /v1/node/jobs/{id}/secrets`), which checks again that the
//!    robot is granted each one now and gives this machine's seals of them. One refused, or under 6 bytes (too short to
//!    mask), and the script never starts;
//! 2. runs it with `bash` from the node's PATH, or with `python3 -I` on the node's own Python (uv's 3.12, as a Python
//!    extension's: nixos has no python3, FLOW-53), from an empty folder made for it, with only PATH (the
//!    node's), HOME and POINTMAN_STATE_DIR (the workflow's folder, kept between runs), LANG, TZ=UTC, POINTMAN_WORKFLOW,
//!    POINTMAN_RUN and each secret as a variable of its name (never one that changes how its shell starts); its input
//!    as JSON on stdin;
//! 3. in a process group of its own, ended (SIGTERM, then SIGKILL 5 s later if it's still there) at its timeout, when
//!    the job is cancelled, and once it exits, and SIGKILLed when the node stops, so nothing it started outlives the
//!    step or the node;
//! 4. masks each secret's value, and its JSON-escaped forms, in stdout and stderr before anything leaves the node, and
//!    answers stdout as `answer` (a JSON object) or `text`, stderr's last 4 KB and the exit code.
//!
//! It isn't a sandbox (FLOW-38): the script has the node's power on this machine, running as the node's user, able to
//! read the node's own files, its token included. A value is never logged.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::ops::Range;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::time::Instant;
use zeroize::Zeroizing;

use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::secrets::Vault;
use crate::stream::Stream;
use crate::types::pointman::v1::{workflow_run_params::Shell, WorkflowRunParams, WorkflowRunResult};

/// The job kind.
pub const KIND: &str = "workflow.run";

pub fn is_run_step_kind(kind: &str) -> bool {
    kind == KIND
}

/// stdout past this fails the step (`too_long`), and `text` is its first 256 KB.
const MAX_STDOUT: usize = 256 * 1024;
/// The end of stderr that's sent.
const STDERR_TAIL: usize = 4096;
/// The longest script, and the most secrets, a step has (WorkflowRunParams).
const MAX_SCRIPT: usize = 48 * 1024;
const MAX_SECRETS: usize = 20;
const MAX_MINUTES: u32 = 24 * 60;
/// SIGTERM to the group, then SIGKILL this long after, if it's still there.
const KILL_AFTER: Duration = Duration::from_secs(5);
/// How often a group told to end is looked at, until it's gone or that SIGKILL.
const LOOK_EVERY: Duration = Duration::from_millis(50);
/// How long its pipes may stay open once it's gone (something escaped its group): then it's what it gave.
const GRACE: Duration = Duration::from_secs(1);
/// What a secret's value becomes.
const MASK: &[u8] = b"***";
/// A shorter value is refused: masking "1" would make `{"days": 1}` into `{"days": ***}`, and tell a script that echoes
/// its input whether a guess is right.
const MIN_SECRET: usize = 6;
/// `text`'s most as JSON, so the job's report fits the stream's 1 MB frame: only stdout of control characters (six
/// bytes each in JSON) comes near it.
const MAX_TEXT_JSON: usize = 640 * 1024;

pub struct Options {
    /// This machine's name, as jobs name it.
    pub machine: String,
    pub vault: Arc<Vault>,
    pub stream: Arc<Stream>,
    /// Each workflow's state folder is in here ([`state_root`]).
    pub state_root: PathBuf,
    /// Instead of each job's timeout_minutes: a test's.
    pub timeout: Option<Duration>,
    /// Instead of the node's own uv, which gives a python3 step its Python: a test's.
    pub uv: Option<PathBuf>,
}

/// The Python a python3 step runs on, as uv has it.
const PYTHON: &str = "3.12";

/// ~/.local/share/message-board/workflows: a folder per workflow (flow_5), kept between its runs.
pub fn state_root() -> PathBuf {
    crate::config::home().join(".local/share/message-board/workflows")
}

pub struct RunSteps {
    opts: Options,
    live: Live,
}

/// The process groups of the steps running now, and of ended ones not gone yet: SIGKILLed when the node stops
/// ([`RunSteps::stop`]), since nothing else would end them then (the SIGKILL threads die with the node, and systemd's
/// KillMode=process leaves a group alive).
type Live = Arc<Mutex<HashSet<libc::pid_t>>>;

/// A job checked and ready to run: nothing on disk yet.
struct Step {
    shell: PathBuf,
    /// Before the script's path: python3's -I (no PYTHON* variables, no user site-packages, not the script's folder).
    flags: &'static [&'static str],
    /// The script file's extension.
    ext: &'static str,
    state: PathBuf,
    /// Everything in its environment but its secrets.
    env: Vec<(String, OsString)>,
    input: String,
    timeout: Duration,
}

/// What the script did, before masking.
struct Ran {
    /// Its exit code, or 128 + the signal that ended it; none when it was killed at its timeout.
    code: Option<i32>,
    timed_out: bool,
    /// stdout's first bytes (256 KB and the longest secret's form past it), and how many it wrote in all.
    out: Zeroizing<Vec<u8>>,
    out_total: usize,
    /// stderr's last bytes (4 KB and the longest secret's form before them).
    err: Zeroizing<Vec<u8>>,
}

type Secrets = Vec<(String, Zeroizing<String>)>;

impl RunSteps {
    pub fn new(opts: Options) -> Arc<RunSteps> {
        Arc::new(RunSteps { opts, live: Live::default() })
    }

    /// The node is stopping: every step's group is SIGKILLed now, so no script outlives it. How many there were.
    pub fn stop(&self) -> usize {
        let groups: Vec<libc::pid_t> = self.live.lock().unwrap().drain().collect();
        groups.into_iter().filter(|&g| signal(g, libc::SIGKILL)).count()
    }

    pub async fn perform(&self, cmd: &Command) -> Outcome {
        let failed = |message: String| Outcome { status: "failed", message, result: None };
        let p = match jobparams::params::<WorkflowRunParams>(&cmd.params) {
            Ok(p) => p,
            Err(why) => return failed(why),
        };
        let mut step = match self.step(cmd, &p) {
            Ok(step) => step,
            Err(why) => return failed(why),
        };
        step.shell = match self.shell(step.ext).await {
            Ok(shell) => shell,
            Err(why) => return failed(why),
        };
        // its secrets before anything runs: one refused (not granted now, no seal here) and the script never starts
        let secrets = match self.secrets(cmd.id, &p.secrets).await {
            Ok(secrets) => secrets,
            Err(why) => return failed(why),
        };
        let forms = forms(secrets.iter().map(|(_, v)| v.as_str()));
        let margin = forms.first().map_or(0, |f| f.len());
        let mut env = step.env.clone();
        env.extend(secrets.iter().map(|(name, v)| (name.clone(), OsString::from(v.as_str()))));
        drop(secrets);
        let ran = match execute(cmd.id, &p.script, &step, env, margin, &self.live).await {
            Ok(ran) => ran,
            Err(why) => return failed(why),
        };
        outcome(result(&ran, &forms), step.timeout)
    }

    /// The job's params checked (each before it's used: the workflow's id before it's a path), and what it runs with.
    fn step(&self, cmd: &Command, p: &WorkflowRunParams) -> Result<Step, String> {
        let m = &self.opts.machine;
        match cmd.machine.as_deref() {
            Some(x) if x == m => {}
            Some(other) => return Err(format!("this is for machine {other}; this node is on {m}")),
            None => return Err(format!("it names no machine; a run step runs only on the one it names ({m} here)")),
        }
        let workflow = p.workflow.id.as_str();
        if !numbered(workflow, "flow_") {
            return Err(format!("{workflow:?} isn't a workflow's id"));
        }
        let (flags, ext): (&[&str], _) = match p.shell.as_known() {
            Some(Shell::SHELL_BASH) => (&[], "sh"),
            Some(Shell::SHELL_PYTHON3) => (&["-I"], "py"),
            _ => return Err("its shell is bash or python3".into()),
        };
        if p.script.is_empty() || p.script.len() > MAX_SCRIPT {
            return Err(format!("its script is 1 byte to {} KB", MAX_SCRIPT / 1024));
        }
        if !(1..=MAX_MINUTES).contains(&p.timeout_minutes) {
            return Err(format!("its timeout_minutes is 1 to {MAX_MINUTES}"));
        }
        if p.secrets.len() > MAX_SECRETS {
            return Err(format!("a step has at most {MAX_SECRETS} secrets"));
        }
        let mut seen = HashSet::new();
        for n in &p.secrets {
            if !env_name(n) || reserved(n) {
                return Err(format!(
                    "{n:?} can't be a secret here: A-Z, 0-9 and _, and never PATH, HOME, LANG, TZ, POINTMAN_* or one \
                     that changes how bash or python3 starts (BASH_ENV, ENV, SHELLOPTS, BASHOPTS, PS4, PYTHON*, LD_*, \
                     DYLD_*)"
                ));
            }
            if !seen.insert(n) {
                return Err(format!("it names {n} twice"));
            }
        }
        let path = std::env::var_os("PATH");
        let state = self.opts.state_root.join(workflow);
        let lang = std::env::var_os("LANG").filter(|l| !l.is_empty()).unwrap_or_else(|| "C.UTF-8".into());
        let mut env: Vec<(String, OsString)> = path.into_iter().map(|p| ("PATH".to_string(), p)).collect();
        env.extend([
            ("HOME".to_string(), state.clone().into_os_string()),
            ("POINTMAN_STATE_DIR".to_string(), state.clone().into_os_string()),
            ("LANG".to_string(), lang),
            ("TZ".to_string(), "UTC".into()),
            ("POINTMAN_WORKFLOW".to_string(), workflow.into()),
            ("POINTMAN_RUN".to_string(), p.run.id.as_str().into()),
        ]);
        // today's JSON: a whole number is 30, not 30.0
        let input = match jobparams::value(p).get("input") {
            Some(v @ Value::Object(_)) => v.to_string(),
            _ => "{}".to_string(),
        };
        let timeout = self.opts.timeout.unwrap_or(Duration::from_secs(u64::from(p.timeout_minutes) * 60));
        Ok(Step { shell: PathBuf::new(), flags, ext, state, env, input, timeout })
    }

    /// What runs a step's script (`sh` or `py`, its file's extension): bash from the node's PATH; python3 is the node's
    /// own Python, uv's 3.12, installed by uv the first time, so a script never depends on what a machine happens to
    /// have: nixos has no python3, and gtm-traffic-refresh never ran there (FLOW-53).
    async fn shell(&self, ext: &str) -> Result<PathBuf, String> {
        let m = &self.opts.machine;
        if ext != "py" {
            return on_path("bash", std::env::var_os("PATH").as_deref())
                .ok_or_else(|| format!("{m} has no bash on its PATH"));
        }
        let uv = self.opts.uv.clone().or_else(crate::config::find_uv);
        let uv = uv.ok_or_else(|| format!("{m}'s node has no uv yet, which gives a python3 step its Python"))?;
        let scratch = self.opts.state_root.clone();
        private_dir(&scratch)?;
        tokio::task::spawn_blocking(move || crate::extensions::pyenv::find(&uv, PYTHON, &scratch))
            .await
            .map_err(|e| format!("{m}'s Python: {e}"))?
            .map_err(|e| format!("{m}'s Python for python3 steps: {e}"))
    }

    /// Each secret the step names, opened here, in its order: core's route says which seal of each is this machine's,
    /// once it has checked them all again. No names, no call.
    async fn secrets(&self, job: i64, names: &[String]) -> Result<Secrets, String> {
        if names.is_empty() {
            return Ok(vec![]);
        }
        let m = &self.opts.machine;
        let query = Map::from_iter([("machine".to_string(), json!(m))]);
        let path = format!("/v1/node/jobs/{job}/secrets");
        let reply = self
            .opts
            .stream
            .call("GET", &path, &query, &BTreeMap::new(), None)
            .await
            .map_err(|e| format!("its secrets: core didn't answer ({e})"))?;
        let body: Value = reply.body.and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        if reply.status != 200 {
            let said = body["error"]["message"].as_str().filter(|s| !s.is_empty());
            return Err(said.map_or_else(|| format!("its secrets: core answered {}", reply.status), str::to_string));
        }
        let given = body["secrets"].as_array().map(Vec::as_slice).unwrap_or_default();
        let key = self.opts.vault.key().map_err(|e| format!("{m}'s key for secrets: {e}"))?;
        let mut out = Vec::with_capacity(names.len());
        for name in names {
            let s = given
                .iter()
                .find(|s| s["name"].as_str() == Some(name.as_str()))
                .ok_or_else(|| format!("core gave no seal of {name} for {m}"))?;
            let id = s["secret"].as_i64().or_else(|| s["secret"].as_str().and_then(crate::jobs::id_number));
            let id = id.ok_or_else(|| format!("core didn't say which version of {name} its seal is"))?;
            let sealed = s["sealed"].as_str().ok_or_else(|| format!("core gave no seal of {name} for {m}"))?;
            let payload = Zeroizing::new(
                pointman_vault::unseal(sealed, &key, id).map_err(|e| format!("{name} won't open on {m}: {e}"))?,
            );
            let value = Zeroizing::new(
                crate::mcp_records::value_of(name, &payload).map_err(|e| format!("its secret {name}: {e}"))?,
            );
            if value.len() < MIN_SECRET {
                return Err(format!(
                    "its secret {name}: it's under {MIN_SECRET} bytes, too short to mask in what the script prints"
                ));
            }
            out.push((name.clone(), value));
        }
        Ok(out)
    }
}

/// `prefix` and a number from 1 (flow_5): the only form a workflow's id takes in a path.
fn numbered(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix)
        .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()) && n.bytes().next().is_some_and(|b| b != b'0'))
}

fn env_name(n: &str) -> bool {
    let mut bytes = n.bytes();
    n.len() <= 64
        && bytes.next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// The node's own names in a step's environment, and those that change how bash or python3 starts: a file it reads
/// first, its options, its trace prompt (run as it expands), python3's own and the libraries the loader takes.
fn reserved(n: &str) -> bool {
    ["PATH", "HOME", "LANG", "TZ", "BASH_ENV", "ENV", "SHELLOPTS", "BASHOPTS", "PS4"].contains(&n)
        || ["POINTMAN_", "PYTHON", "LD_", "DYLD_"].iter().any(|p| n.starts_with(p))
}

/// `program` in one of PATH's folders (only absolute ones), as a shell finds it.
fn on_path(program: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(program))
        .find(|p| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// Made owner-only (0700), with what's above it, and kept.
fn private_dir(dir: &Path) -> Result<(), String> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::set_permissions(dir, Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e}", dir.display()))
}

/// The script's file (0600) and its empty working folder (0700), side by side in a fresh owner-only folder: gone when
/// this is dropped, however the step ends.
struct Scratch {
    dir: PathBuf,
    script: PathBuf,
    work: PathBuf,
}

/// Each Scratch's number in this process: macOS's clock moves in microseconds, so two steps started in the same one
/// (tests' job 1s, run side by side) had the same folder, and one failed with "File exists".
static MADE: AtomicU64 = AtomicU64::new(0);

impl Scratch {
    fn new(job: i64, script: &str, ext: &str) -> Result<Scratch, String> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
        let n = MADE.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pointman-run-{job}-{}-{nanos}-{n}", std::process::id()));
        let fail = |what: &Path, e: std::io::Error| format!("{}: {e}", what.display());
        // never one that's there already
        DirBuilder::new().mode(0o700).create(&dir).map_err(|e| fail(&dir, e))?;
        let s = Scratch { script: dir.join(format!("step.{ext}")), work: dir.join("work"), dir };
        DirBuilder::new().mode(0o700).create(&s.work).map_err(|e| fail(&s.work, e))?;
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&s.script)
            .map_err(|e| fail(&s.script, e))?;
        f.write_all(script.as_bytes()).map_err(|e| fail(&s.script, e))?;
        Ok(s)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The script's process group: ended once (SIGTERM to all of it, then SIGKILL [`KILL_AFTER`] later to what's left),
/// whenever the step ends: at its timeout, after it exits, or when the job is cancelled and this is dropped. In
/// [`Live`] until it's gone.
struct Group {
    pgid: libc::pid_t,
    ended: bool,
    live: Live,
}

impl Group {
    fn new(pgid: libc::pid_t, live: &Live) -> Group {
        if pgid > 1 {
            live.lock().unwrap().insert(pgid);
        }
        Group { pgid, ended: false, live: live.clone() }
    }

    fn end(&mut self) {
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        let (pgid, live) = (self.pgid, self.live.clone());
        if !signal(pgid, libc::SIGTERM) {
            live.lock().unwrap().remove(&pgid);
            return; // nothing's left in it
        }
        std::thread::spawn(move || finish(pgid, &live, KILL_AFTER));
    }
}

/// SIGKILL to a group told to end, `after` later, only if it's still there: once it's gone, its id can be another
/// process's. Then it's out of `live`. True when it had to be killed.
fn finish(pgid: libc::pid_t, live: &Live, after: Duration) -> bool {
    let until = std::time::Instant::now() + after;
    let mut there = signal(pgid, 0);
    while there && std::time::Instant::now() < until {
        std::thread::sleep(LOOK_EVERY.min(until.saturating_duration_since(std::time::Instant::now())));
        there = signal(pgid, 0);
    }
    let killed = there && signal(pgid, libc::SIGKILL);
    live.lock().unwrap().remove(&pgid);
    killed
}

impl Drop for Group {
    fn drop(&mut self) {
        self.end();
    }
}

/// True when the group had anyone to signal (0: only whether it's there).
fn signal(pgid: libc::pid_t, sig: libc::c_int) -> bool {
    pgid > 1 && unsafe { libc::kill(-pgid, sig) } == 0
}

/// stdout's first `cap` bytes, and how many came in all: the rest is read and dropped, so the pipe never blocks.
struct Head {
    kept: Zeroizing<Vec<u8>>,
    cap: usize,
    total: usize,
}

impl Head {
    fn push(&mut self, b: &[u8]) {
        self.total += b.len();
        let room = self.cap.saturating_sub(self.kept.len());
        self.kept.extend_from_slice(&b[..b.len().min(room)]);
    }
}

/// stderr's last `cap` bytes.
struct Tail {
    kept: Zeroizing<Vec<u8>>,
    cap: usize,
}

impl Tail {
    fn push(&mut self, b: &[u8]) {
        self.kept.extend_from_slice(b);
        if self.kept.len() > 2 * self.cap {
            self.trim();
        }
    }

    fn trim(&mut self) {
        let cut = self.kept.len().saturating_sub(self.cap);
        self.kept.drain(..cut);
    }
}

/// Runs the script in its scratch folder, until it and everything it started is gone, its timeout ends it, or this is
/// dropped (the job cancelled), which ends its group and removes the folder.
async fn execute(
    job: i64,
    script: &str,
    step: &Step,
    env: Vec<(String, OsString)>,
    margin: usize,
    live: &Live,
) -> Result<Ran, String> {
    private_dir(&step.state)?;
    let scratch = Scratch::new(job, script, step.ext)?;
    let mut c = std::process::Command::new(&step.shell);
    c.args(step.flags)
        .arg(&scratch.script)
        .current_dir(&scratch.work)
        .env_clear()
        .envs(env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child =
        tokio::process::Command::from(c).spawn().map_err(|e| format!("{} didn't start: {e}", step.shell.display()))?;
    // dropped before `scratch`: the group is told to end before its folder goes
    let mut group = Group::new(child.id().map_or(0, |id| id as libc::pid_t), live);
    if let Some(mut stdin) = child.stdin.take() {
        let input = step.input.clone().into_bytes();
        // then closed; a script that never reads it ends the write when it ends
        tokio::spawn(async move {
            let _ = stdin.write_all(&input).await;
        });
    }
    let (mut stdout, mut stderr) = match (child.stdout.take(), child.stderr.take()) {
        (Some(o), Some(e)) => (o, e),
        _ => return Err("its output wasn't there to read".into()),
    };
    let mut out = Head { kept: Zeroizing::new(Vec::new()), cap: MAX_STDOUT + margin, total: 0 };
    let mut err = Tail { kept: Zeroizing::new(Vec::new()), cap: STDERR_TAIL + margin };
    let (mut ob, mut eb) = (Zeroizing::new(vec![0u8; 16 * 1024]), Zeroizing::new(vec![0u8; 16 * 1024]));
    let (mut out_open, mut err_open) = (true, true);
    let mut status: Option<ExitStatus> = None;
    let mut timed_out = false;
    let mut deadline = Instant::now() + step.timeout;
    while status.is_none() || out_open || err_open {
        tokio::select! {
            n = stdout.read(&mut ob), if out_open => match n {
                Ok(n) if n > 0 => out.push(&ob[..n]),
                _ => out_open = false,
            },
            n = stderr.read(&mut eb), if err_open => match n {
                Ok(n) if n > 0 => err.push(&eb[..n]),
                _ => err_open = false,
            },
            s = child.wait(), if status.is_none() => {
                status = Some(s.map_err(|e| format!("waiting for it: {e}"))?);
                // what it left running goes too, and its pipes close with it
                group.end();
                deadline = deadline.min(Instant::now() + KILL_AFTER + GRACE);
            }
            _ = tokio::time::sleep_until(deadline) => {
                if status.is_some() || timed_out {
                    break; // its pipes outlived every kill: what came is what it gave
                }
                timed_out = true;
                group.end();
                deadline = Instant::now() + KILL_AFTER + GRACE;
            }
        }
    }
    err.trim();
    let code = status.filter(|_| !timed_out).and_then(|s| s.code().or_else(|| s.signal().map(|n| 128 + n)));
    Ok(Ran { code, timed_out, out: out.kept, out_total: out.total, err: err.kept })
}

/// Each secret's value as a script may print it: as it is, and inside a JSON string as most write it and as Python's
/// json.dumps does (non-ASCII as \uXXXX); longest first.
fn forms<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<Zeroizing<Vec<u8>>> {
    let mut out: Vec<Zeroizing<Vec<u8>>> = vec![];
    for v in values.into_iter().filter(|v| !v.is_empty()) {
        let quoted = Zeroizing::new(serde_json::to_string(v).unwrap_or_default());
        let json = &quoted[1..quoted.len() - 1];
        let mut ascii = Zeroizing::new(String::with_capacity(json.len()));
        for c in json.chars() {
            if c.is_ascii() {
                ascii.push(c);
            } else {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    ascii.push_str(&format!("\\u{unit:04x}"));
                }
            }
        }
        for form in [v, json, ascii.as_str()] {
            if !out.iter().any(|f| f.as_slice() == form.as_bytes()) {
                out.push(Zeroizing::new(form.as_bytes().to_vec()));
            }
        }
    }
    out.sort_by_key(|f| std::cmp::Reverse(f.len()));
    out
}

/// `raw[window]` with every place any of `forms` shows in all of `raw` as `***`: one that crosses the window's edge is
/// masked whole (the caller keeps the longest form's length past each cut), and ones that overlap as one, so no part of
/// a value shows around another.
fn masked(raw: &[u8], window: Range<usize>, forms: &[Zeroizing<Vec<u8>>]) -> Vec<u8> {
    let mut hidden = vec![false; raw.len()];
    for f in forms.iter().filter(|f| !f.is_empty() && f.len() <= raw.len()) {
        for i in 0..=raw.len() - f.len() {
            if raw[i] == f[0] && raw[i..i + f.len()] == f[..] {
                hidden[i..i + f.len()].fill(true);
            }
        }
    }
    let mut out = Vec::with_capacity(window.len());
    for i in window.clone() {
        if !hidden[i] {
            out.push(raw[i]);
        } else if i == window.start || !hidden[i - 1] {
            out.extend_from_slice(MASK);
        }
    }
    out
}

/// At most `max` bytes from the start, on a character's edge.
fn head(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut i = max;
        while !s.is_char_boundary(i) {
            i -= 1;
        }
        s.truncate(i);
    }
    s
}

/// At most `max` bytes from the end, on a character's edge.
fn tail(s: String, max: usize) -> String {
    if s.len() <= max {
        return s;
    }
    let mut i = s.len() - max;
    while !s.is_char_boundary(i) {
        i += 1;
    }
    s[i..].to_string()
}

/// Cut where its JSON would pass [`MAX_TEXT_JSON`].
fn fit_json(s: &mut String) {
    let mut size = 2;
    let cut = s.char_indices().find_map(|(i, c)| {
        size += match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            c if (c as u32) < 0x20 => 6,
            c => c.len_utf8(),
        };
        (size > MAX_TEXT_JSON).then_some(i)
    });
    if let Some(i) = cut {
        s.truncate(i);
    }
}

/// What leaves the node: everything it printed masked first, then cut.
fn result(ran: &Ran, forms: &[Zeroizing<Vec<u8>>]) -> WorkflowRunResult {
    let too_long = ran.out_total > MAX_STDOUT;
    let out = masked(&ran.out, 0..ran.out.len().min(MAX_STDOUT), forms);
    let mut text = head(String::from_utf8_lossy(&out).into_owned(), MAX_STDOUT);
    let err = masked(&ran.err, ran.err.len().saturating_sub(STDERR_TAIL)..ran.err.len(), forms);
    let stderr = tail(String::from_utf8_lossy(&err).into_owned(), STDERR_TAIL);
    let answer =
        (!too_long).then(|| serde_json::from_str::<Value>(text.trim()).ok()).flatten().filter(Value::is_object);
    let mut r = WorkflowRunResult {
        code: ran.code,
        stderr: Some(stderr).filter(|s| !s.is_empty()),
        timed_out: ran.timed_out.then_some(true),
        too_long: too_long.then_some(true),
        ..Default::default()
    };
    match answer {
        Some(a) => r.answer = crate::extensions::wire::to_struct(&a).into(),
        None => {
            fit_json(&mut text);
            r.text = Some(text);
        }
    }
    r
}

/// Done only for exit 0 with all its output; otherwise failed, saying why, with what it gave.
fn outcome(r: WorkflowRunResult, timeout: Duration) -> Outcome {
    let mut why = vec![];
    if r.timed_out == Some(true) {
        why.push(format!("timed out after {}", took(timeout)));
    } else if r.code != Some(0) {
        why.push(r.code.map_or_else(|| "it didn't exit".to_string(), |c| format!("exit {c}")));
    }
    if r.too_long == Some(true) {
        why.push(format!("stdout over {} KB", MAX_STDOUT / 1024));
    }
    let result = Some(jobparams::value(&r));
    if why.is_empty() {
        Outcome { status: "done", message: "exit 0".into(), result }
    } else {
        Outcome { status: "failed", message: why.join("; "), result }
    }
}

fn took(d: Duration) -> String {
    match d.as_secs() {
        s if s >= 60 && s % 60 == 0 => format!("{} min", s / 60),
        _ => format!("{:.1} s", d.as_secs_f64()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "sa-user.7";
    /// A quote, a backslash and a non-ASCII letter: its JSON forms differ from it, and from each other.
    const SECRET: &str = "s3cr\"t\\vål-0123";

    struct Fixture {
        dir: PathBuf,
        steps: Arc<RunSteps>,
        key: Arc<pointman_vault::MachineKey>,
        stream: Arc<Stream>,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// This node, on `studio`.
    fn fixture(tag: &str, timeout: Option<Duration>) -> Fixture {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("pointman-workflow-run-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let vault = Vault::new(dir.join("secret.key"), "studio".into(), dir.clone());
        let key = vault.key().unwrap();
        let stream = Stream::with_wait(Duration::from_millis(100), Default::default());
        let steps = RunSteps::new(Options {
            machine: "studio".into(),
            vault,
            stream: stream.clone(),
            state_root: dir.join("workflows"),
            timeout,
            uv: None,
        });
        Fixture { dir, steps, key, stream }
    }

    impl Fixture {
        fn state(&self) -> PathBuf {
            self.dir.join("workflows/flow_5")
        }

        /// A version of a vault item named `name`, as `pointman secrets add` seals it, for this machine.
        fn seal(&self, id: i64, name: &str, value: &str) -> Value {
            let payload = json!({"kind": "env", "vars": {name: value}}).to_string();
            let sealed = pointman_vault::seal(payload.as_bytes(), &self.key.public_key(), id, true).unwrap();
            json!({"name": name, "secret": id, "version": 1, "sealed": sealed})
        }

        /// Core over the stream, answering the job's secrets route with `status` and `body`: the calls it had.
        fn core(&self, status: u16, body: Value) -> Arc<Mutex<Vec<Value>>> {
            let mut frames = self.stream.connect_for_test();
            let calls: Arc<Mutex<Vec<Value>>> = Arc::default();
            let (s, seen) = (self.stream.clone(), calls.clone());
            tokio::spawn(async move {
                while let Some(frame) = frames.recv().await {
                    let f = Stream::today_for_test(&frame);
                    if f["t"] == "call" {
                        seen.lock().unwrap().push(f.clone());
                        s.answer_for_test(f["id"].as_u64().unwrap(), status, &body);
                    }
                }
            });
            calls
        }

        fn granted(&self) -> Arc<Mutex<Vec<Value>>> {
            let secrets = [self.seal(41, "MIXPANEL_SA_USER", USER), self.seal(42, "MIXPANEL_SA_SECRET", SECRET)];
            self.core(200, json!({"secrets": secrets}))
        }
    }

    fn job(id: i64, shell: &str, script: &str, secrets: &[&str], input: Value) -> Command {
        Command {
            id,
            kind: KIND.into(),
            params: crate::jobs::wire(
                KIND,
                &json!({"workflow": "flow_5", "run": "flowrun_812", "node": "refresh", "shell": shell,
                        "script": script, "secrets": secrets, "input": input, "timeout_minutes": 10, "revision": 7}),
            ),
            machine: Some("studio".into()),
            created_at: None,
            created_by: None,
        }
    }

    fn bash(script: &str) -> Command {
        job(1, "bash", script, &[], json!({}))
    }

    /// Gone, and reaped by whoever was left its parent.
    async fn gone(pid: libc::pid_t) -> bool {
        for _ in 0..60 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// The fixture's job, as core sends it, reads as its step.
    #[test]
    fn the_fixtures_job_is_a_step() {
        let p: WorkflowRunParams = jobparams::params(&crate::jobs::fixture_params(KIND)).unwrap();
        assert_eq!((p.workflow.id.as_str(), p.run.id.as_str()), ("flow_5", "flowrun_812"));
        assert_eq!(p.shell.as_known(), Some(Shell::SHELL_BASH));
        assert_eq!(p.secrets, ["MIXPANEL_SA_USER", "MIXPANEL_SA_SECRET"]);
        assert_eq!(jobparams::value(&p)["input"], json!({"force": true, "days": 30}));
    }

    /// Only PATH, HOME, POINTMAN_STATE_DIR, LANG, TZ, POINTMAN_WORKFLOW, POINTMAN_RUN and its secrets; its input on
    /// stdin; run from an empty folder that's gone after; its state folder owner-only and kept.
    #[tokio::test]
    async fn its_environment_is_only_its_own_and_its_secrets() {
        let f = fixture("env", None);
        let calls = f.granted();
        // bash's own (PWD, SHLVL) aside
        let script = r#"
for n in $(compgen -e); do case $n in PWD|OLDPWD|SHLVL|_) ;; *) echo "$n" >&2;; esac; done
ls -A . >&2
input=$(cat)
printf '{"home": "%s", "state": "%s", "lang": "%s", "tz": "%s", "workflow": "%s", "run": "%s", "cwd": "%s", "user": "%s", "path": "%s", "input": %s}\n' \
  "$HOME" "$POINTMAN_STATE_DIR" "$LANG" "$TZ" "$POINTMAN_WORKFLOW" "$POINTMAN_RUN" "$PWD" "$MIXPANEL_SA_USER" "$PATH" "$input"
"#;
        let input = json!({"force": true, "days": 30});
        let out = f.steps.perform(&job(7, "bash", script, &["MIXPANEL_SA_USER", "MIXPANEL_SA_SECRET"], input)).await;
        assert_eq!((out.status, out.message.as_str()), ("done", "exit 0"), "{:?}", out.result);
        let r = out.result.unwrap();
        let mut names: Vec<&str> = r["stderr"].as_str().unwrap().lines().collect();
        names.sort();
        let want = [
            "HOME",
            "LANG",
            "MIXPANEL_SA_SECRET",
            "MIXPANEL_SA_USER",
            "PATH",
            "POINTMAN_RUN",
            "POINTMAN_STATE_DIR",
            "POINTMAN_WORKFLOW",
            "TZ",
        ];
        assert_eq!(names, want, "the environment, and nothing in its folder");
        let a = &r["answer"];
        let state = f.state().display().to_string();
        assert_eq!((a["home"].as_str(), a["state"].as_str()), (Some(state.as_str()), Some(state.as_str())));
        let lang = std::env::var("LANG").ok().filter(|l| !l.is_empty()).unwrap_or("C.UTF-8".into());
        assert_eq!((a["lang"].as_str(), a["tz"].as_str()), (Some(lang.as_str()), Some("UTC")));
        assert_eq!((a["workflow"].as_str(), a["run"].as_str()), (Some("flow_5"), Some("flowrun_812")));
        assert_eq!(a["path"].as_str(), std::env::var("PATH").ok().as_deref(), "the node's own PATH");
        assert_eq!(a["user"], "***", "a secret's value is masked");
        assert_eq!(a["input"], json!({"force": true, "days": 30}), "its input on stdin, whole numbers as they were");
        assert_eq!(r["code"], 0);
        assert!(r.get("text").is_none() && r.get("timed_out").is_none() && r.get("too_long").is_none(), "{r}");
        let cwd = PathBuf::from(a["cwd"].as_str().unwrap());
        assert!(cwd.ends_with("work") && !cwd.starts_with(&f.dir) && !cwd.exists(), "{cwd:?}: gone after");
        let mode = std::fs::metadata(f.state()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "its state folder is kept, owner-only");
        // one call: the job's own route, for this machine
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0]["method"].as_str(), calls[0]["path"].as_str()),
            (Some("GET"), Some("/v1/node/jobs/7/secrets"))
        );
        assert_eq!(calls[0]["query"]["machine"], "studio");
    }

    /// Masked as it is and as JSON writes it (serde's and Python's ASCII-only), in stdout and stderr.
    #[tokio::test]
    async fn secrets_are_masked_in_both_forms() {
        if !has_uv() {
            return;
        }
        let f = fixture("mask", None);
        f.granted();
        let script = r#"
import json, os, sys
v = os.environ["MIXPANEL_SA_SECRET"]
print(v)
print(json.dumps({"k": v}))
print(json.dumps({"k": v}, ensure_ascii=False))
print("x" + v + v + "y")
print(v, file=sys.stderr)
print(json.dumps(v), file=sys.stderr)
"#;
        let out = f.steps.perform(&job(1, "python3", script, &["MIXPANEL_SA_SECRET"], json!({}))).await;
        assert_eq!(out.status, "done", "{}", out.message);
        let r = out.result.unwrap();
        assert_eq!(r["text"], "***\n{\"k\": \"***\"}\n{\"k\": \"***\"}\nx***y\n");
        assert_eq!(r["stderr"], "***\n\"***\"\n");
        let all = r.to_string();
        for part in ["s3cr", "vål", "v\\u00e5l", "0123"] {
            assert!(!all.contains(part), "{part} in {all}");
        }
    }

    /// A value across the 256 KB cut, or stderr's 4 KB one, is masked whole: none of it shows.
    #[test]
    fn a_value_across_a_cut_never_half_shows() {
        let forms = forms([SECRET]);
        let margin = forms[0].len();
        let mut raw = vec![b'a'; MAX_STDOUT - 4];
        raw.extend_from_slice(SECRET.as_bytes());
        raw.resize(MAX_STDOUT + margin, b'b');
        let ran = Ran {
            code: Some(0),
            timed_out: false,
            out: Zeroizing::new(raw),
            out_total: MAX_STDOUT + 10_000,
            err: Zeroizing::new([SECRET.as_bytes(), &[b'e'; STDERR_TAIL - 3][..]].concat()),
        };
        let r = result(&ran, &forms);
        let text = r.text.unwrap();
        assert!(text.ends_with("aaaa***") && text.len() == MAX_STDOUT + 3 - 4, "{}", &text[text.len() - 10..]);
        let stderr = r.stderr.unwrap();
        assert!(stderr.starts_with("***eee") && stderr.len() == STDERR_TAIL, "{}", &stderr[..10]);
        assert_eq!((r.too_long, r.answer.as_option()), (Some(true), None));
        // overlapping values as one, and the forms longest first
        let two = super::forms(["abcd", "cdef"]);
        assert_eq!(masked(b"xabcdefx", 0..8, &two), b"x***x");
        assert!(super::forms(["é", "ab"]).windows(2).all(|w| w[0].len() >= w[1].len()));
    }

    /// Core refuses one: the job fails with core's words, and the script never starts.
    #[tokio::test]
    async fn a_refused_secret_never_starts_the_script() {
        let f = fixture("refused", None);
        let said = "MIXPANEL_SA_SECRET isn't granted to @gtm-robot now";
        f.core(403, json!({"error": {"code": "forbidden", "message": said}}));
        let touch = r#"touch "$HOME/started""#;
        let out = f.steps.perform(&job(1, "bash", touch, &["MIXPANEL_SA_SECRET"], json!({}))).await;
        assert_eq!((out.status, out.message.as_str(), out.result), ("failed", said, None));
        assert!(!f.state().join("started").exists());
        // nor when core gives no seal of one it names, or one this machine can't open
        let f = fixture("unsealed", None);
        f.core(200, json!({"secrets": [f.seal(41, "MIXPANEL_SA_USER", USER)]}));
        let out = f.steps.perform(&job(1, "bash", touch, &["MIXPANEL_SA_USER", "MIXPANEL_SA_SECRET"], json!({}))).await;
        assert_eq!(
            (out.status, out.message.as_str()),
            ("failed", "core gave no seal of MIXPANEL_SA_SECRET for studio")
        );
        let f = fixture("other-version", None);
        let mut s = f.seal(41, "MIXPANEL_SA_USER", USER);
        s["secret"] = json!(40);
        f.core(200, json!({"secrets": [s]}));
        let out = f.steps.perform(&job(1, "bash", touch, &["MIXPANEL_SA_USER"], json!({}))).await;
        assert!(
            out.status == "failed" && out.message.starts_with("MIXPANEL_SA_USER won't open on studio"),
            "{}",
            out.message
        );
        assert!(!out.message.contains(USER) && !f.state().join("started").exists());
        // nor with a value under 6 bytes: masking it would mangle what it prints, and tell a guess
        let f = fixture("short", None);
        f.core(200, json!({"secrets": [f.seal(41, "MIXPANEL_SA_USER", USER), f.seal(42, "MIXPANEL_DAYS", "30")]}));
        let out = f.steps.perform(&job(1, "bash", touch, &["MIXPANEL_SA_USER", "MIXPANEL_DAYS"], json!({}))).await;
        assert_eq!(
            (out.status, out.message.as_str()),
            ("failed", "its secret MIXPANEL_DAYS: it's under 6 bytes, too short to mask in what the script prints")
        );
        assert!(!f.state().join("started").exists());
    }

    /// No secrets named, no call to core: a stream that's down changes nothing.
    #[tokio::test]
    async fn no_secrets_no_call() {
        let f = fixture("none", None);
        let out = f.steps.perform(&bash("echo '{\"status\": \"ok\", \"days\": 30}'")).await;
        assert_eq!((out.status, out.message.as_str()), ("done", "exit 0"));
        assert_eq!(out.result.unwrap(), json!({"code": 0, "answer": {"status": "ok", "days": 30}}));
    }

    /// stdout that's a JSON object is its answer, anything else its text; a non-zero exit fails it and keeps both.
    #[tokio::test]
    async fn its_answer_text_and_code() {
        let f = fixture("outputs", None);
        let out = f.steps.perform(&bash("echo hello; echo oops >&2")).await;
        assert_eq!(out.status, "done");
        assert_eq!(out.result.unwrap(), json!({"code": 0, "text": "hello\n", "stderr": "oops\n"}));
        let out = f.steps.perform(&bash("echo '[1, 2]'")).await;
        assert_eq!(out.result.unwrap()["text"], "[1, 2]\n", "a list isn't an answer");
        let out = f.steps.perform(&bash("echo '{\"status\": \"partial\"}'; echo 'no data' >&2; exit 2")).await;
        assert_eq!((out.status, out.message.as_str()), ("failed", "exit 2"));
        assert_eq!(out.result.unwrap(), json!({"code": 2, "answer": {"status": "partial"}, "stderr": "no data\n"}));
        let out = f.steps.perform(&bash("kill -9 $$")).await;
        assert_eq!((out.status, out.message.as_str()), ("failed", "exit 137"));
        let out = f.steps.perform(&bash("true")).await;
        assert_eq!(out.result.unwrap(), json!({"code": 0, "text": ""}));
    }

    /// The node's own uv, which these need (and its Python 3.12, kept by uv): they say so and pass without, as pyenv's do.
    fn has_uv() -> bool {
        let uv = crate::config::find_uv();
        if uv.is_none() {
            eprintln!("no uv on this machine: skipped");
        }
        uv.is_some()
    }

    #[tokio::test]
    async fn python3_runs_it_too() {
        if !has_uv() {
            return;
        }
        let f = fixture("python", None);
        let script = "import json, sys\ni = json.load(sys.stdin)\n\
                      print(json.dumps({'days': i['days'] * 2, 'isolated': sys.flags.isolated, 'path0': sys.path[0]}))\n";
        let out = f.steps.perform(&job(1, "python3", script, &[], json!({"days": 30}))).await;
        assert_eq!(out.status, "done", "{}", out.message);
        let a = &out.result.unwrap()["answer"];
        assert_eq!((&a["days"], &a["isolated"]), (&json!(60), &json!(1)), "run with -I");
        assert!(!a["path0"].as_str().unwrap().ends_with("work"), "not its folder on sys.path: {a}");
    }

    /// FLOW-53: python3 is the node's own Python, uv's 3.12, never whatever python3 a machine's PATH has (nixos has
    /// none, so gtm-traffic-refresh failed every run with "nixos has no python3 on its PATH").
    #[tokio::test]
    async fn python3_is_the_nodes_own_python_not_paths() {
        if !has_uv() {
            return;
        }
        let f = fixture("ownpython", None);
        // a virtualenv above the folder uv looks from comes first unless it's skipped (shipwright, 24228 [26450])
        let uv = crate::config::find_uv().unwrap();
        let mut venv = std::process::Command::new(&uv);
        venv.args(["venv", "--quiet", "--python", PYTHON]).arg(f.dir.join(".venv")).current_dir(&f.dir);
        assert!(venv.status().unwrap().success());
        let script = "import json, sys\nprint(json.dumps({'exe': sys.executable, 'v': list(sys.version_info[:2])}))\n";
        let out = f.steps.perform(&job(1, "python3", script, &[], json!({}))).await;
        assert_eq!(out.status, "done", "{}", out.message);
        let a = &out.result.unwrap()["answer"];
        assert_eq!(a["v"], json!([3, 12]), "{a}");
        let own = crate::extensions::pyenv::find(&uv, PYTHON, &f.dir).unwrap();
        assert_eq!(a["exe"].as_str().map(PathBuf::from), Some(own), "uv's Python, not PATH's python3");
        let venv = f.dir.join(".venv").canonicalize().unwrap(); // /private/var/… on macOS, as uv answers
        assert!(!PathBuf::from(a["exe"].as_str().unwrap()).starts_with(&venv), "not the .venv above it: {a}");
    }

    /// Over 256 KB of stdout fails it, with its first 256 KB as text; the rest is read and dropped, so it never blocks.
    #[tokio::test]
    async fn too_long() {
        let f = fixture("long", None);
        let out = f.steps.perform(&bash("head -c 3000000 /dev/zero | tr '\\0' a; echo tail >&2")).await;
        assert_eq!((out.status, out.message.as_str()), ("failed", "stdout over 256 KB"));
        let r = out.result.unwrap();
        let text = r["text"].as_str().unwrap();
        assert!(text.len() == MAX_STDOUT && text.bytes().all(|b| b == b'a'));
        assert_eq!(
            (r["too_long"].clone(), r["code"].clone(), r["stderr"].clone()),
            (json!(true), json!(0), json!("tail\n"))
        );
        // stderr keeps its last 4 KB
        let out = f.steps.perform(&bash("head -c 10000 /dev/zero | tr '\\0' e >&2; echo END >&2")).await;
        let stderr = out.result.unwrap()["stderr"].as_str().unwrap().to_string();
        assert!(stderr.len() == STDERR_TAIL && stderr.ends_with("eeeEND\n"), "{}", &stderr[stderr.len() - 10..]);
    }

    /// At its timeout its whole group gets SIGTERM, a child it started too; it gives no code.
    #[tokio::test]
    async fn its_timeout_ends_its_group() {
        let f = fixture("timeout", Some(Duration::from_millis(500)));
        let out = f.steps.perform(&bash("sleep 30 & echo $!; sleep 30")).await;
        assert_eq!((out.status, out.message.as_str()), ("failed", "timed out after 0.5 s"));
        let r = out.result.unwrap();
        assert_eq!((r["timed_out"].clone(), r.get("code")), (json!(true), None));
        let child: libc::pid_t = r["text"].as_str().unwrap().trim().parse().unwrap();
        assert!(gone(child).await, "its child {child} is gone too");
        // gone at the SIGTERM: no SIGKILL waits for it
        for _ in 0..40 {
            if f.steps.live.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(f.steps.live.lock().unwrap().is_empty());
    }

    /// One that ignores SIGTERM gets SIGKILL 5 s later, with its children.
    #[tokio::test]
    async fn sigkill_five_seconds_after() {
        let f = fixture("kill", Some(Duration::from_millis(300)));
        let t = Instant::now();
        let out = f.steps.perform(&bash("trap '' TERM; sleep 30 & echo $!; sleep 30")).await;
        let took = t.elapsed();
        assert!(took >= Duration::from_millis(300) + KILL_AFTER && took < Duration::from_secs(10), "{took:?}");
        let r = out.result.unwrap();
        assert_eq!(r["timed_out"], true);
        assert!(gone(r["text"].as_str().unwrap().trim().parse().unwrap()).await);
    }

    /// The job cancelled (its future dropped) ends its group and removes its folder.
    #[tokio::test]
    async fn a_cancel_ends_it() {
        let f = fixture("cancel", None);
        let steps = f.steps.clone();
        let script = r#"sleep 30 & echo "$! $PWD" > "$HOME/started"; sleep 30"#;
        let task = tokio::spawn(async move { steps.perform(&bash(script)).await });
        let started = f.state().join("started");
        for _ in 0..100 {
            if std::fs::read_to_string(&started).is_ok_and(|s| s.ends_with('\n')) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let said = std::fs::read_to_string(&started).unwrap();
        let (pid, cwd) = said.trim().split_once(' ').unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(gone(pid.parse().unwrap()).await, "its child is gone");
        assert!(!Path::new(cwd).exists(), "its folder is gone");
    }

    /// The node stopping SIGKILLs every step's group at once, one that ignores SIGTERM too: its 5 s thread would die with
    /// the node, and systemd's KillMode=process leaves a group alive.
    #[tokio::test]
    async fn nothing_outlives_a_node_stop() {
        let f = fixture("stop", None);
        let steps = f.steps.clone();
        let script = r#"trap '' TERM; sleep 30 & echo "$!" > "$HOME/started"; sleep 30"#;
        let task = tokio::spawn(async move { steps.perform(&bash(script)).await });
        let started = f.state().join("started");
        for _ in 0..100 {
            if std::fs::read_to_string(&started).is_ok_and(|s| s.ends_with('\n')) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let child: libc::pid_t = std::fs::read_to_string(&started).unwrap().trim().parse().unwrap();
        let t = Instant::now();
        assert_eq!(f.steps.stop(), 1);
        let out = task.await.unwrap();
        assert_eq!((out.status, out.message.as_str()), ("failed", "exit 137"));
        assert!(gone(child).await, "its child {child} is gone");
        assert!(t.elapsed() < KILL_AFTER, "at once, not after {KILL_AFTER:?}: {:?}", t.elapsed());
        assert!(f.steps.live.lock().unwrap().is_empty());
        assert_eq!(f.steps.stop(), 0);
    }

    /// The SIGKILL after a SIGTERM goes only to a group that's still there: a gone one's id can be another's.
    #[test]
    fn the_later_sigkill_is_only_for_a_group_still_there() {
        let live = Live::default();
        let mut gone_one = std::process::Command::new("true").process_group(0).spawn().unwrap();
        let pgid = gone_one.id() as libc::pid_t;
        gone_one.wait().unwrap();
        live.lock().unwrap().insert(pgid);
        let t = std::time::Instant::now();
        assert!(!finish(pgid, &live, Duration::from_secs(5)), "not killed");
        assert!(t.elapsed() < Duration::from_secs(1) && live.lock().unwrap().is_empty(), "{:?}", t.elapsed());
        // one that ignores SIGTERM is killed when its time's up
        let mut stays =
            std::process::Command::new("sh").args(["-c", "trap '' TERM; sleep 30"]).process_group(0).spawn().unwrap();
        let pgid = stays.id() as libc::pid_t;
        live.lock().unwrap().insert(pgid);
        assert!(finish(pgid, &live, Duration::from_millis(200)));
        assert_eq!(stays.wait().unwrap().signal(), Some(libc::SIGKILL));
        assert!(live.lock().unwrap().is_empty());
    }

    /// What isn't a step's is refused before anything is made or fetched.
    #[tokio::test]
    async fn refused_before_anything() {
        let f = fixture("refusals", None);
        let mut bad = bash("touch \"$HOME/started\"");
        bad.params["workflow"] = json!({"id": "flow_../x"});
        assert_eq!(f.steps.perform(&bad).await.message, "\"flow_../x\" isn't a workflow's id");
        bad.params["workflow"] = json!({"id": "flow_05"});
        assert_eq!(f.steps.perform(&bad).await.status, "failed");
        let elsewhere = Command { machine: Some("nixos".into()), ..bash("true") };
        assert_eq!(f.steps.perform(&elsewhere).await.message, "this is for machine nixos; this node is on studio");
        let anywhere = Command { machine: None, ..bash("true") };
        assert_eq!(
            f.steps.perform(&anywhere).await.message,
            "it names no machine; a run step runs only on the one it names (studio here)"
        );
        // the node's own, and what changes how bash or python3 starts
        for name in [
            "PATH",
            "POINTMAN_TOKEN",
            "my.key",
            "BASH_ENV",
            "ENV",
            "SHELLOPTS",
            "BASHOPTS",
            "PS4",
            "PYTHONPATH",
            "PYTHONSTARTUP",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
        ] {
            let out = f.steps.perform(&job(1, "bash", "true", &[name], json!({}))).await;
            assert!(out.status == "failed" && out.message.starts_with(&format!("{name:?} can't be a secret")));
        }
        let mut unshelled = bash("true");
        unshelled.params.as_object_mut().unwrap().remove("shell");
        assert_eq!(f.steps.perform(&unshelled).await.message, "its shell is bash or python3");
        assert!(!f.dir.join("workflows").exists(), "no state folder made");
        assert_eq!(
            (took(Duration::from_secs(600)), took(Duration::from_millis(1500))),
            ("10 min".into(), "1.5 s".into())
        );
    }
}
