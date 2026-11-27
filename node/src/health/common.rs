//! What node health's parts share (health.py's helpers): a part's shape, running a program with a time
//! limit, a registry's newest version, and where this machine keeps things. Checks are plain blocking
//! code: the report runs them on tokio's blocking pool, never on the node's own threads.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
#[cfg(test)]
use serde_json::json;
use serde_json::Value;

pub const STATES: [&str; 4] = ["ok", "failing", "stopped", "unknown"];
pub const ACTIONS: [&str; 3] = ["update", "auth", "restart"];
/// How long a registry's newest version is kept.
pub const LATEST_KEPT: Duration = Duration::from_secs(6 * 3600);

/// One part as core keeps it (node_health.py's FIELDS): `{id, kind, parent, name, version, latest,
/// state, needs, why, for}`, `want` when an extension is kept to a range, and the `node` part's `platform`.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Part {
    pub id: String,
    pub kind: String,
    pub name: Option<String>,
    pub parent: Option<String>,
    pub version: Option<String>,
    pub latest: Option<String>,
    pub state: String,
    pub needs: Vec<String>,
    pub why: Option<String>,
    #[serde(rename = "for")]
    pub person: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub want: Option<String>,
    /// The `node` part's: this machine as a manifest's `platforms` names it (`macos-arm64`), what core checks a
    /// dependency's platforms against (AP4, MB-402).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

impl Part {
    /// A part that's fine and needs nothing, until said otherwise.
    pub fn new(id: impl Into<String>, kind: &str) -> Part {
        Part {
            id: id.into(),
            kind: kind.into(),
            name: None,
            parent: None,
            version: None,
            latest: None,
            state: "ok".into(),
            needs: vec![],
            why: None,
            person: None,
            want: None,
            platform: None,
        }
    }

    pub fn name(mut self, v: impl Into<String>) -> Part {
        self.name = Some(v.into());
        self
    }

    pub fn version(mut self, v: Option<String>) -> Part {
        self.version = v;
        self
    }

    pub fn latest(mut self, v: Option<String>) -> Part {
        self.latest = v;
        self
    }

    /// One of STATES; anything else is `unknown`.
    pub fn state(mut self, v: &str) -> Part {
        self.state = if STATES.contains(&v) { v } else { "unknown" }.into();
        self
    }

    /// Kept in ACTIONS' order, each once; anything else is dropped (as health.py's `part`).
    pub fn needs(mut self, v: &[&str]) -> Part {
        self.needs = ACTIONS.iter().filter(|a| v.contains(a)).map(|a| a.to_string()).collect();
        self
    }

    pub fn why(mut self, v: Option<String>) -> Part {
        self.why = v.filter(|w| !w.is_empty());
        self
    }

    pub fn value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// What a fix did: what to say on the job, and its result (a link to open, a new version).
pub type Fixed = Result<(String, Option<Value>), String>;

// ------------------------------------------------------------------------------- running programs

/// A program's answer.
#[derive(Debug, Clone, Default)]
pub struct Ran {
    /// None: killed by a signal.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Ran {
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// The end of what it said, for a fix that failed: stderr, else stdout.
    pub fn tail(&self, n: usize) -> String {
        let text = if self.stderr.trim().is_empty() { &self.stdout } else { &self.stderr };
        let t = text.trim();
        let skip = t.chars().count().saturating_sub(n);
        t.chars().skip(skip).collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RunError {
    /// It didn't finish in time, and was killed.
    TimedOut,
    /// It couldn't be started (not there, not executable).
    Failed(String),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::TimedOut => write!(f, "it didn't finish in time"),
            RunError::Failed(e) => write!(f, "{e}"),
        }
    }
}

/// Runs a program (health.py's `_run`): tests give a stand-in, so no test runs the real claude, brew or npm.
pub trait Runner: Send + Sync {
    fn run(&self, argv: &[String], cwd: Option<&Path>, timeout: Duration) -> Result<Ran, RunError>;
}

/// The real one: stdin empty, its output read whole, killed once it's past its time.
pub struct System;

impl Runner for System {
    fn run(&self, argv: &[String], cwd: Option<&Path>, timeout: Duration) -> Result<Ran, RunError> {
        let Some((cmd, args)) = argv.split_first() else { return Err(RunError::Failed("nothing to run".into())) };
        let mut c = Command::new(cmd);
        c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if let Some(d) = cwd {
            c.current_dir(d);
        }
        let mut child = c.spawn().map_err(|e| RunError::Failed(format!("{cmd}: {e}")))?;
        let read = |mut r: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut b = Vec::new();
                let _ = r.read_to_end(&mut b);
                String::from_utf8_lossy(&b).into_owned()
            })
        };
        let out = child.stdout.take().map(|s| read(Box::new(s)));
        let err = child.stderr.take().map(|s| read(Box::new(s)));
        let end = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(RunError::TimedOut);
                }
                Err(e) => return Err(RunError::Failed(e.to_string())),
            }
        };
        let joined = |h: Option<std::thread::JoinHandle<String>>| h.and_then(|h| h.join().ok()).unwrap_or_default();
        Ok(Ran { code: status.code(), stdout: joined(out), stderr: joined(err) })
    }
}

/// argv from words, for a Runner.
pub fn argv(path: &Path, rest: &[&str]) -> Vec<String> {
    std::iter::once(path.to_string_lossy().into_owned()).chain(rest.iter().map(|s| s.to_string())).collect()
}

// ------------------------------------------------------------------------------- registries

/// A JSON GET (200's body, else None): the web, or a test's table.
pub type Get = Arc<dyn Fn(&str) -> Option<Value> + Send + Sync>;

/// When a registry was asked, and what it said.
type Kept = (Instant, Option<String>);

/// Finds a program by name (find_cli, or a test's table).
pub type Find = Arc<dyn Fn(&str) -> Option<PathBuf> + Send + Sync>;

/// The newest version of a package, from npm, PyPI or Homebrew, kept a few hours (health.py's Registry).
pub struct Registry {
    get: Get,
    kept: Mutex<HashMap<(String, String), Kept>>,
}

impl Registry {
    pub fn new(get: Get) -> Registry {
        Registry { get, kept: Mutex::new(HashMap::new()) }
    }

    /// Asking the registries themselves, on the node's TLS.
    pub fn web() -> Registry {
        let agent: Option<ureq::Agent> = crate::cli::api::tls().ok().map(|tls| {
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(Duration::from_secs(15)))
                .user_agent(format!("pointman/{}", env!("CARGO_PKG_VERSION")))
                .tls_config(tls)
                .build()
                .new_agent()
        });
        Registry::new(Arc::new(move |url: &str| {
            let mut r = agent.as_ref()?.get(url).call().ok()?;
            if r.status().as_u16() != 200 {
                return None;
            }
            let text = r.body_mut().with_config().limit(16 << 20).read_to_string().ok()?;
            serde_json::from_str(&text).ok()
        }))
    }

    /// `where_`: npm, pypi, cask or formula. None when it can't say.
    pub fn latest(&self, where_: &str, name: &str) -> Option<String> {
        let url = match where_ {
            "npm" => format!("https://registry.npmjs.org/{name}/latest"),
            "pypi" => format!("https://pypi.org/pypi/{name}/json"),
            "cask" => format!("https://formulae.brew.sh/api/cask/{name}.json"),
            "formula" => format!("https://formulae.brew.sh/api/formula/{name}.json"),
            _ => return None,
        };
        if name.is_empty() {
            return None;
        }
        let key = (where_.to_string(), name.to_string());
        if let Some((at, v)) = self.kept.lock().unwrap().get(&key) {
            if at.elapsed() < LATEST_KEPT {
                return v.clone();
            }
        }
        let d = (self.get)(&url).unwrap_or(Value::Null);
        let v = match where_ {
            "npm" => d["version"].as_str().map(str::to_string),
            "pypi" => d["info"]["version"].as_str().map(str::to_string),
            "cask" => d["version"].as_str().map(|v| v.split(',').next().unwrap_or("").to_string()),
            _ => d["versions"]["stable"].as_str().map(str::to_string),
        }
        .filter(|v| !v.is_empty());
        self.kept.lock().unwrap().insert(key, (Instant::now(), v.clone()));
        v
    }
}

// ------------------------------------------------------------------------------- versions and words

/// The first version-looking run of digits and dots (`\d+(\.\d+)+`) in a program's `--version` line.
pub fn version_in(text: &str) -> Option<String> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .map(|w| w.trim_matches('.'))
        .find(|w| w.contains('.') && w.split('.').all(|x| !x.is_empty()))
        .map(str::to_string)
}

/// Whether version a is newer than b, by their numbers only (2.1.10 > 2.1.9); false when either is
/// missing or has none.
pub fn newer(a: Option<&str>, b: Option<&str>) -> bool {
    let nums = |v: &str| -> Vec<u64> {
        version_in(v)
            .or_else(|| v.split(|c: char| !c.is_ascii_digit()).find(|w| !w.is_empty()).map(str::to_string))
            .map(|m| m.split('.').filter_map(|x| x.parse().ok()).collect())
            .unwrap_or_default()
    };
    match (a, b) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => nums(a) > nums(b),
        _ => false,
    }
}

/// `~/x` for a path in the home folder (health.py's `_tilde`).
pub fn tilde(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// A string or number, cut to n characters; None for anything else or "" (health.py's `_short`).
pub fn short(v: &Value, n: usize) -> Option<String> {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Number(x) => x.to_string(),
        _ => return None,
    };
    (!s.is_empty()).then(|| s.chars().take(n).collect())
}

/// A program on PATH, else in the usual places (wake.py's `find_cli`).
pub fn find_cli(name: &str, home: &Path) -> Option<PathBuf> {
    let on_path =
        std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|c| c.is_file()));
    on_path
        .into_iter()
        .chain([
            PathBuf::from(format!("/opt/homebrew/bin/{name}")),
            home.join(".local/bin").join(name),
            PathBuf::from(format!("/usr/local/bin/{name}")),
        ])
        .find(|p| p.exists())
}

// ------------------------------------------------------------------------------- the machine

/// Where things are on this machine, and how to run and look things up: one per check, so tests give
/// their own folders, programs and registry.
#[derive(Clone)]
pub struct Env {
    /// This machine, as the board names it (fixes' words say it).
    pub machine: String,
    pub home: PathBuf,
    /// This machine's claude (wakes::find_claude); None when it has none.
    pub claude: Option<PathBuf>,
    /// Finds codex, gemini, brew, npm (find_cli); a test's own table.
    pub cli: Find,
    /// ~/.claude.json
    pub claude_json: PathBuf,
    /// $CODEX_HOME/config.toml, else ~/.codex/config.toml
    pub codex_config: PathBuf,
    /// ~/.gemini/settings.json
    pub gemini_settings: PathBuf,
    /// The agents' folders (wake.toml's), whose project MCP servers count too.
    pub folders: Vec<PathBuf>,
    pub runner: Arc<dyn Runner>,
    pub registry: Arc<Registry>,
    /// Where the node's own copies of harnesses are, and where it downloads them from (harnesses.rs): an update of one
    /// goes there.
    pub harnesses: crate::harnesses::Search,
}

impl Env {
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        if name == "claude" {
            return self.claude.clone();
        }
        (self.cli)(name)
    }

    pub fn run(&self, argv: &[String], cwd: Option<&Path>, timeout: Duration) -> Result<Ran, RunError> {
        self.runner.run(argv, cwd, timeout)
    }

    pub fn tilde(&self, p: &Path) -> String {
        tilde(p, &self.home)
    }
}

/// A stand-in Runner for tests: each call's argv (joined by spaces, the program's file name first)
/// matched against `answers` by prefix, the longest first; calls kept in `calls`.
#[cfg(test)]
pub struct Fake {
    pub answers: Vec<(String, Result<Ran, RunError>)>,
    pub calls: Mutex<Vec<String>>,
}

#[cfg(test)]
impl Fake {
    pub fn new(answers: &[(&str, i32, &str)]) -> Fake {
        Fake {
            answers: answers
                .iter()
                .map(|(k, code, out)| {
                    (k.to_string(), Ok(Ran { code: Some(*code), stdout: out.to_string(), stderr: String::new() }))
                })
                .collect(),
            calls: Mutex::new(vec![]),
        }
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[cfg(test)]
impl Runner for Fake {
    fn run(&self, argv: &[String], _cwd: Option<&Path>, _timeout: Duration) -> Result<Ran, RunError> {
        let name = Path::new(&argv[0]).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let line = std::iter::once(name).chain(argv[1..].iter().cloned()).collect::<Vec<_>>().join(" ");
        self.calls.lock().unwrap().push(line.clone());
        let mut best: Option<&(String, Result<Ran, RunError>)> = None;
        for a in &self.answers {
            if line.starts_with(&a.0) && best.is_none_or(|b| a.0.len() > b.0.len()) {
                best = Some(a);
            }
        }
        best.map(|b| b.1.clone()).unwrap_or_else(|| Err(RunError::Failed(format!("no stand-in for {line:?}"))))
    }
}

/// An Env for tests: home in a scratch folder, no programs unless `tools` names them (each an empty file
/// there), a registry answering from `latest` ({url: json}).
#[cfg(test)]
pub fn test_env(tag: &str, runner: Arc<dyn Runner>, tools: &[&str], latest: Value) -> Env {
    let home = std::env::temp_dir().join(format!("mbn-health-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("bin")).unwrap();
    for t in tools {
        std::fs::write(home.join("bin").join(t), "").unwrap();
    }
    let bin = home.join("bin");
    let claude = tools.contains(&"claude").then(|| bin.join("claude"));
    let found = bin.clone();
    Env {
        machine: "studio".into(),
        claude,
        cli: Arc::new(move |n: &str| Some(found.join(n)).filter(|p| p.exists())),
        claude_json: home.join(".claude.json"),
        codex_config: home.join(".codex/config.toml"),
        gemini_settings: home.join(".gemini/settings.json"),
        folders: vec![],
        runner,
        registry: Arc::new(Registry::new(Arc::new(move |url: &str| latest.get(url).cloned()))),
        // the node's copies in this home, and nothing to download them from
        harnesses: crate::harnesses::Search {
            path: vec![],
            usual: vec![],
            dir: crate::harnesses::dir_in(&home),
            home: home.clone(),
            claude: None,
            sources: crate::harnesses::Sources::default(),
        },
        home,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_keeps_core_s_shape() {
        let p = Part::new("harness/claude", "harness")
            .name("claude")
            .version(Some("2.1.4".into()))
            .needs(&["auth", "update", "bogus", "update"])
            .state("odd")
            .why(Some(String::new()));
        assert_eq!(
            p.value(),
            json!({"id": "harness/claude", "kind": "harness", "name": "claude", "parent": null, "version": "2.1.4",
                   "latest": null, "state": "unknown", "needs": ["update", "auth"], "why": null, "for": null})
        );
        let mut kept = Part::new("extension/rota", "extension");
        kept.want = Some(">=0.7".into());
        assert_eq!(kept.value()["want"], ">=0.7");
    }

    #[test]
    fn versions_compare_by_their_numbers() {
        assert!(newer(Some("2.1.10"), Some("2.1.9")));
        assert!(!newer(Some("2.1.9"), Some("2.1.9 (Claude Code)")));
        assert!(!newer(None, Some("1.0")) && !newer(Some("1.0"), None));
        assert_eq!(version_in("codex-cli version v1.10.0-beta (abc)").as_deref(), Some("1.10.0"));
        assert_eq!(version_in("2.1.4 (Claude Code)").as_deref(), Some("2.1.4"));
        assert_eq!(version_in("codex-cli dev"), None);
    }

    #[test]
    fn a_registry_s_answer_is_kept() {
        let asked = Arc::new(Mutex::new(0));
        let n = asked.clone();
        let r = Registry::new(Arc::new(move |url: &str| {
            *n.lock().unwrap() += 1;
            match url {
                "https://registry.npmjs.org/@openai/codex/latest" => Some(json!({"version": "0.50.0"})),
                "https://formulae.brew.sh/api/cask/claude-code.json" => Some(json!({"version": "2.1.4,abc"})),
                "https://pypi.org/pypi/mcp-x/json" => Some(json!({"info": {"version": "1.2"}})),
                _ => None,
            }
        }));
        assert_eq!(r.latest("npm", "@openai/codex").as_deref(), Some("0.50.0"));
        assert_eq!(r.latest("npm", "@openai/codex").as_deref(), Some("0.50.0"));
        assert_eq!(r.latest("cask", "claude-code").as_deref(), Some("2.1.4"));
        assert_eq!(r.latest("pypi", "mcp-x").as_deref(), Some("1.2"));
        assert_eq!(r.latest("formula", "nope"), None);
        assert_eq!(r.latest("apt", "x"), None);
        assert_eq!(*asked.lock().unwrap(), 4, "the second npm ask was kept");
    }

    #[test]
    fn the_real_runner_answers_and_stops_on_time() {
        let sh = PathBuf::from("/bin/sh");
        let r = System.run(&argv(&sh, &["-c", "echo hi; echo no >&2; exit 3"]), None, Duration::from_secs(10)).unwrap();
        assert_eq!((r.code, r.stdout.trim(), r.tail(10).as_str()), (Some(3), "hi", "no"));
        assert_eq!(
            System.run(&argv(&sh, &["-c", "sleep 5"]), None, Duration::from_millis(200)).unwrap_err(),
            RunError::TimedOut
        );
        assert!(matches!(
            System.run(&["/nonexistent/x".into()], None, Duration::from_secs(1)),
            Err(RunError::Failed(_))
        ));
    }
}
