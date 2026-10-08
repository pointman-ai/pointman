//! `pointman`'s setup and session verbs (P2 of docs/dev/rust-cli-switch.md, MB-331; James, thread 4555
//! [4734]: all of `pointman` in Rust): `init`, `node service install|remove`, `agents`, `spawn`, `despawn`,
//! `status`, `restart` and `run`, with the Python CLI's arguments, help and printed lines (cli.py's
//! cmd_init, cmd_wake, cmd_spawn, cmd_status, …, launchd.py, and agent/wake.py's wake.toml).
//!
//! What these do to the machine beyond their own files (launchctl, systemctl, swiftc, codesign, a
//! question at the terminal, a wait) goes through [`Machine`], so tests fake every one: a test once
//! moved the Mac's running node onto a worktree (tests/conftest.py).

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};

use super::api::{self, Core};
use crate::{behaviors, config, connectors, wakes};

// ------------------------------------------------------------------------------- the machine

/// A program's result: whether it exited 0, and what it said.
pub struct Ran {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// What these commands do to the machine besides their own files. [`Real`] does it; tests fake it.
pub trait Machine {
    /// Runs a program to its end (its output captured); Err when it couldn't start.
    fn run(&mut self, argv: &[String]) -> std::io::Result<Ran>;
    /// Whether a person is at the terminal (stdin), as Python's `sys.stdin.isatty()`.
    fn tty(&self) -> bool;
    /// The line they type after `prompt` (Python's `input`), without its newline; None at the end of input.
    fn ask(&mut self, prompt: &str) -> Option<String>;
    fn sleep(&mut self, d: Duration);
}

pub struct Real;

impl Machine for Real {
    fn run(&mut self, argv: &[String]) -> std::io::Result<Ran> {
        let o = std::process::Command::new(&argv[0]).args(&argv[1..]).output()?;
        Ok(Ran {
            ok: o.status.success(),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        })
    }

    fn tty(&self) -> bool {
        // SAFETY: isatty only reads the descriptor's state
        unsafe { libc::isatty(0) == 1 }
    }

    fn ask(&mut self, prompt: &str) -> Option<String> {
        print!("{prompt}");
        std::io::stdout().flush().ok()?;
        let mut line = String::new();
        (std::io::stdin().read_line(&mut line).ok()? > 0).then(|| line.trim_end_matches(['\n', '\r']).to_string())
    }

    fn sleep(&mut self, d: Duration) {
        std::thread::sleep(d)
    }
}

/// Where these commands read and write: this machine's, or a test's own.
pub struct Places {
    pub home: PathBuf,
    pub agent_toml: PathBuf,
    pub wake_toml: PathBuf,
    pub allow_file: PathBuf,
    /// launchd's (a Mac), else systemd's
    pub mac: bool,
    pub uid: u32,
}

impl Places {
    pub fn here() -> Places {
        Places {
            home: config::home(),
            agent_toml: config::default_config_path(),
            wake_toml: wake_path(),
            allow_file: wakes::default_allow_file(),
            mac: cfg!(target_os = "macos"),
            // SAFETY: getuid has no preconditions and can't fail
            uid: unsafe { libc::getuid() },
        }
    }
}

/// wake.py's `WAKE_PATH`: `$POINTMAN_WAKE_CONFIG` (or `MB_`), else ~/.config/message-board/wake.toml.
pub fn wake_path() -> PathBuf {
    match config::env("WAKE_CONFIG") {
        Some(p) => config::expand(Path::new(&p)),
        None => config::home().join(".config/message-board/wake.toml"),
    }
}

fn stderr_tty() -> bool {
    // SAFETY: isatty only reads the descriptor's state
    unsafe { libc::isatty(2) == 1 }
}

// ------------------------------------------------------------------------------- old names, and the Python node's run

/// What `pointman` runs after [`argv`]: these arguments here, or the Python `pointman` with them.
pub enum Argv {
    Rust(Vec<OsString>),
    Python(Vec<String>),
}

/// Old names of these verbs (cli.py's MOVED), as `pointman <new>`.
const MOVED: [(&str, &str, &[&str]); 7] = [
    ("node", "setup", &["init", "--no-service"]),
    ("agent", "init", &["init", "--no-service"]),
    ("node", "run", &["run"]),
    ("node", "status", &["status"]),
    ("node", "restart", &["restart"]),
    ("node", "agents", &["agents"]),
    ("node", "open", &["spawn"]),
];

/// The Python node's own `run` flags: with any of them, `run` is the Python node (until MB-283 retires
/// it), as its launchd job and systemd unit still run it (`node run --takeover`).
const PYTHON_NODE_FLAGS: [&str; 6] = ["--once", "--no-dailies", "--takeover", "--since", "-v", "--verbose"];

/// Before clap reads the command line, as Python's main() does for these verbs: an old name becomes its
/// new one (and says so at a terminal, for now); `run` with the Python node's flags goes to the Python
/// `pointman` as it is; `run --node` must name this machine's node (`here` says which that is).
pub fn argv(mut args: Vec<OsString>, here: &dyn Fn() -> Result<String>, err: &mut dyn Write) -> Result<Argv> {
    let word = |args: &[OsString], i: usize| args.get(i).and_then(|a| a.to_str()).map(str::to_string);
    let (first, second) = (word(&args, 1), word(&args, 2));
    // `node service install|remove` with launchd's other options (the server's job): the Python one's
    if first.as_deref() == Some("node") && second.as_deref() == Some("service") && args.len() > 4 {
        return Ok(Argv::Python(lossy(&args[1..])));
    }
    if let (Some(a), Some(b)) = (&first, &second) {
        if let Some((_, _, new)) = MOVED.iter().find(|(x, y, _)| x == a && y == b) {
            if stderr_tty() {
                writeln!(err, "(`pointman {a} {b}` is now `pointman {}`; the old name keeps working for now)", new[0])?;
            }
            args.splice(1..3, new.iter().map(OsString::from));
        }
    }
    if first.as_deref() == Some("wake") && stderr_tty() {
        writeln!(err, "(`pointman wake` is now `pointman agents`; the old name keeps working)")?;
    }
    if word(&args, 1).as_deref() != Some("run") {
        return Ok(Argv::Rust(args));
    }
    let rest: Vec<String> = lossy(&args[2..]);
    if rest.iter().any(|a| PYTHON_NODE_FLAGS.contains(&a.as_str()) || a.starts_with("--since=")) {
        return Ok(Argv::Python(lossy(&args[1..])));
    }
    // `run --node X`: this machine's node only, so far (cli.py's here_only)
    let at = rest.iter().position(|a| a == "--node" || a.starts_with("--node="));
    if let Some(i) = at {
        let (node, n) = match rest[i].strip_prefix("--node=") {
            Some(v) => (v.to_string(), 1),
            None => (rest.get(i + 1).cloned().unwrap_or_default(), 2),
        };
        if !node.is_empty() {
            here_only(&here()?, &node, "run")?;
        }
        args.drain(2 + i..(2 + i + n).min(args.len()));
    }
    Ok(Argv::Rust(args))
}

fn lossy(args: &[OsString]) -> Vec<String> {
    args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
}

/// `--node` on a command that can only act on this machine's node so far.
fn here_only(here: &str, node: &str, what: &str) -> Result<()> {
    if node != here {
        bail!(
            "pointman {what} --node {node}: this machine's node is {here}, and {what} can't reach another node \
             from here yet"
        );
    }
    Ok(())
}

// ------------------------------------------------------------------------------- agent.toml

/// The keys of agent.toml these verbs read (config.py's).
#[derive(serde::Deserialize, Default)]
struct AgentToml {
    root: Option<String>,
    name: Option<String>,
    extensions_dir: Option<String>,
}

fn agent_toml(path: &Path) -> Result<AgentToml> {
    let text = std::fs::read_to_string(path).map_err(|_| {
        anyhow!("No agent config at {}. Run `pointman node setup` (or `pointman core setup-local`).", path.display())
    })?;
    toml::from_str(&text).with_context(|| format!("reading {}", path.display()))
}

/// This machine's node, as `--node` names it: agent.toml's `name`, else the computer's name.
pub fn node_here(path: &Path) -> Result<String> {
    Ok(agent_toml(path)?.name.unwrap_or_else(|| config::short_hostname().unwrap_or_default()))
}

/// A path as Python's `Path(p).expanduser()` makes it: `~` is home, and `//`, `/./` and a trailing `/` go.
fn py_path(p: &str, home: &Path) -> PathBuf {
    let p = if p == "~" {
        home.to_path_buf()
    } else if let Some(rest) = p.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(p)
    };
    let mut out = PathBuf::new();
    for c in p.components() {
        if c != Component::CurDir {
            out.push(c);
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Python's `Path.resolve()`: absolute, its symlinks followed as far as the path exists.
fn resolve(p: &Path) -> PathBuf {
    if let Ok(real) = p.canonicalize() {
        return real;
    }
    let abs = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir().unwrap_or_default().join(p) };
    match (abs.parent(), abs.file_name()) {
        (Some(parent), Some(name)) if parent != abs => resolve(parent).join(name),
        _ => abs,
    }
}

// ------------------------------------------------------------------------------- init

/// A node's name: letters, digits, - and _ (James, thread 2255 [3306]), so `--node` never needs quotes.
fn node_name(name: &str) -> Result<String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("a node's name is letters, digits, - and _ only, like mac or render-2: not {}", py_repr(name));
    }
    Ok(name.to_string())
}

/// Python's repr of a string, for messages that quote what was typed.
fn py_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::from(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c)
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

/// `pointman init`'s arguments.
pub struct Init<'a> {
    pub node: Option<&'a str>,
    pub server: Option<&'a str>,
    pub token: Option<&'a str>,
    pub root: Option<&'a str>,
    pub force: bool,
    pub no_service: bool,
    pub trust_device: &'a [String],
}

/// Where `init` asks core and the node: the owners' devices core lists for this machine (None when it
/// can't), and `pointman allow --device`, which prints what it did and says whether it pinned one.
pub struct Trust<'a> {
    pub listed: &'a mut dyn FnMut() -> Option<Vec<Value>>,
    pub pin: &'a mut dyn FnMut(&str) -> bool,
}

/// `pointman init [--node NAME]` (cmd_init): a new node here. Writes agent.toml (with its name), trusts
/// your devices (MB-324), then sets up its background service so it starts at login and again if it
/// stops: launchd's job on a Mac; on Linux, the systemd unit to use. One node per machine for now.
/// False when a device named with `--trust-device` wasn't trusted (then it stops there, and exits 1).
pub fn init(
    a: &Init,
    p: &Places,
    m: &mut dyn Machine,
    out: &mut dyn Write,
    trust: Trust,
    python_cli: Option<&Path>,
) -> Result<bool> {
    let name = a.node.map(node_name).transpose()?;
    if let Some(name) = &name {
        if p.agent_toml.exists() && !a.force {
            let have = node_here(&p.agent_toml)?;
            if &have != name {
                bail!(
                    "this machine already runs the node {have} ({}). One node per machine for now; --force \
                     replaces it",
                    p.agent_toml.display()
                );
            }
        }
    }
    // `agent init`'s part: agent.toml (with neither, it wrote `server = "None"`: thread 4740 [4785])
    let (Some(server), Some(token)) = (a.server.filter(|s| !s.is_empty()), a.token.filter(|t| !t.is_empty())) else {
        bail!("pointman init needs --server (your core's address) and --token (this node's token)")
    };
    if p.agent_toml.exists() && !a.force {
        bail!("{} exists; pass --force to overwrite", p.agent_toml.display());
    }
    let root = publish_root(a.root, &p.home, m)?;
    write_template(&p.agent_toml, server, token, &root)?;
    writeln!(out, "wrote {}", p.agent_toml.display())?;
    if let Some(name) = &name {
        set_name(&p.agent_toml, name)?;
    }
    if !trust_devices(a.trust_device, &p.allow_file, m, out, trust)? {
        return Ok(false);
    }
    if a.no_service {
        return Ok(true);
    }
    if p.mac {
        let root = agent_toml(&p.agent_toml)?.root.map(|r| py_path(&r, &p.home));
        service_install(p, m, out, python_cli, root.as_deref())?;
    } else {
        writeln!(out, "{}", systemd_unit(p, python_cli))?;
    }
    Ok(true)
}

/// agent.toml's `root`, the folder whose new work this machine publishes: asked for, never assumed.
fn publish_root(root: Option<&str>, home: &Path, m: &mut dyn Machine) -> Result<PathBuf> {
    let mut root = root.map(str::to_string);
    if root.is_none() && m.tty() {
        root = Some(m.ask("Which folder's work should this machine publish? ").unwrap_or_default().trim().to_string());
    }
    let Some(root) = root.filter(|r| !r.is_empty()) else {
        bail!("pass --root <folder>: the folder whose new work this machine publishes")
    };
    let path = py_path(&root, home);
    if !path.is_dir() {
        bail!("no folder at {}", path.display());
    }
    Ok(path)
}

/// config.py's TEMPLATE, as `write_template` fills it in.
fn template(server: &str, token: &str, root: &Path) -> String {
    format!(
        r#"# Message Board Mac agent: publishes new work under `root` to the board (the "dailies").
server = "{server}"
token = "{token}"
root = "{root}"

# A file is published once its size and modified time have held still this long
# (so OBS recordings and renders in progress are left alone until they finish).
stable_seconds = 20
# Full rescan interval in seconds. File system events catch most changes sooner.
scan_interval = 300

# Nothing publishes by itself: a folder or file someone syncs from the board posts
# when it changes, and `pointman push <path>` or share_file publishes one now. Video, images,
# audio, pages and 3D models can be published; of documents, only these extensions.
auto_documents = ["pdf"]

# Folder or file names to skip anywhere in the tree (shell-style patterns).
extra_ignore = []

# Comments from the app are written to <project>/{notes_file}
# so Claude sessions and you can read them. Set to "" to turn off.
notes_file = "review-notes.md"

# DaVinci Resolve: render a preview of the open timeline by itself once the edit
# has changed and nobody has touched the timeline or the Mac for this many
# minutes (so it never interrupts you mid-edit). 0 = only when asked from the app.
auto_render_idle_minutes = 0

# Video proxies: the short side is scaled down to `height`; HEVC via VideoToolbox.
[video]
height = 1080
bitrate = "4M"

# Raw camera footage is long and heavy: smaller proxies.
[[rules]]
match = "*/raw/*"
video = {{ height = 720, bitrate = "2500k" }}

# Stock library: uncomment so it never publishes, even in a synced folder.
# [[rules]]
# match = "assets/*"
# skip = true
"#,
        root = root.display(),
        notes_file = "review-notes.md"
    )
}

/// Owner-only (it holds the machine's token).
fn write_template(path: &Path, server: &str, token: &str, root: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("writing {}", path.display()))?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(template(server, token, root).as_bytes())?;
    Ok(())
}

/// config.py's `set_name`: agent.toml's top-level `name` (`init --node`), before its first table, where
/// TOML reads it as the file's own (a `name` already above it goes). Appended at the end it went under the
/// template's `[[rules]]`, and the node kept the computer's name (thread 4740 [4785]).
fn set_name(path: &Path, name: &str) -> Result<()> {
    let text = std::fs::read_to_string(path)?;
    let first_table =
        |lines: &[&str]| lines.iter().position(|l| l.trim_start().starts_with('[')).unwrap_or(lines.len());
    let named = |l: &str| l.trim_start().strip_prefix("name").is_some_and(|r| r.trim_start().starts_with('='));
    let mut lines: Vec<&str> = text.split_inclusive('\n').collect();
    let at = first_table(&lines);
    lines = lines.into_iter().enumerate().filter(|(i, l)| *i >= at || !named(l)).map(|(_, l)| l).collect();
    let at = first_table(&lines);
    let line = format!("name = \"{name}\"\n");
    lines.splice(at..at, ["# this node, as `--node` names it\n", line.as_str(), "\n"]);
    std::fs::write(path, lines.concat()).with_context(|| format!("writing {}", path.display()))
}

/// A fingerprint's hex digits alone, upper case, to compare two however they're written.
fn bare(fp: &str) -> String {
    fp.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_uppercase()
}

/// `pointman init`'s devices (MB-324; James, thread 4555 [4716]; cli.py's `_trust_devices`): a terminal
/// from the apps opens here only for a device this machine trusts, pinned on the machine itself so core
/// can't add one. Core lists the workspace owners' devices, and each one you say yes to, after comparing
/// its fingerprint with Settings › This device on it, is `pointman allow --device`. `--trust-device FP`
/// names them without asking. False when one named wasn't pinned.
fn trust_devices(
    named: &[String],
    allow_file: &Path,
    m: &mut dyn Machine,
    out: &mut dyn Write,
    trust: Trust,
) -> Result<bool> {
    if !named.is_empty() {
        // every one, even after one fails
        return Ok(named.iter().fold(true, |ok, fp| (trust.pin)(fp) && ok));
    }
    let Some(listed) = (trust.listed)() else {
        writeln!(out, "(core didn't list your devices: pointman allow --device <fingerprint> trusts one here later)")?;
        return Ok(true);
    };
    let pinned: Vec<String> = wakes::Allow::load(allow_file)
        .map(|a| a.devices.iter().map(|d| bare(&d.fingerprint)).collect())
        .unwrap_or_default();
    let new: Vec<(&str, &str)> = listed
        .iter()
        .filter_map(|d| {
            let fp = d["fingerprint"].as_str().filter(|f| !f.is_empty())?;
            (!pinned.contains(&bare(fp))).then(|| (fp, d["name"].as_str().unwrap_or("")))
        })
        .collect();
    if new.is_empty() {
        if pinned.is_empty() {
            writeln!(
                out,
                "No phone or Mac of yours has its app set up yet. Once one has: pointman allow --device \
                 <fingerprint> here (it's under Settings › This device)"
            )?;
        }
        return Ok(true);
    }
    if !m.tty() {
        writeln!(
            out,
            "Your devices can open terminals here once this machine trusts them. Compare each fingerprint with \
             Settings › This device on it, then: pointman allow --device <fingerprint>"
        )?;
        for (fp, name) in &new {
            writeln!(out, "  {fp}  {name}")?;
        }
        return Ok(true);
    }
    writeln!(
        out,
        "Terminals from the apps open here only from devices this machine trusts. Compare each fingerprint with \
         Settings › This device on that phone or Mac."
    )?;
    out.flush()?;
    for (fp, name) in &new {
        let name = if name.is_empty() { "a device" } else { name };
        let said = m.ask(&format!("Trust {name} ({fp}) here? [y/N] ")).unwrap_or_default();
        if matches!(said.trim().to_lowercase().as_str(), "y" | "yes") {
            (trust.pin)(fp);
        }
    }
    Ok(true)
}

// ------------------------------------------------------------------------------- the background service

const AGENT_LABEL: &str = "ai.aurelio.messageboard.agent";
const RUST_LABEL: &str = "ai.aurelio.messageboard.node";
const HELPER_ID: &str = "ai.aurelio.dailies.agent-helper";

fn launch_agents(p: &Places) -> PathBuf {
    p.home.join("Library/LaunchAgents")
}

fn log_dir(p: &Places) -> PathBuf {
    p.home.join("Library/Logs/message-board")
}

fn helper_app(p: &Places) -> PathBuf {
    p.home.join("Applications/Dailies Agent.app")
}

/// launchd.py's LAUNCHER_SWIFT: the helper app that starts the node, so macOS asks once whether "Dailies
/// Agent" may read ~/Documents, rather than about Python.
const LAUNCHER_SWIFT: &str = r#"
import Foundation

// Runs the Message Board Mac agent as a child process, so macOS privacy permissions
// (access to ~/Documents) belong to this app rather than to Python.
let args = Array(CommandLine.arguments.dropFirst())
guard !args.isEmpty else {
    FileHandle.standardError.write("usage: DailiesAgent <program> [args...]\n".data(using: .utf8)!)
    exit(64)
}
// touch the watched folder first, so a permission prompt names this app
if let root = ProcessInfo.processInfo.environment["DAILIES_ROOT"] {
    _ = try? FileManager.default.contentsOfDirectory(atPath: root)
}
let child = Process()
child.executableURL = URL(fileURLWithPath: args[0])
child.arguments = Array(args.dropFirst())
signal(SIGTERM, SIG_IGN)
signal(SIGINT, SIG_IGN)
let term = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
term.setEventHandler { child.terminate() }
term.resume()
let intr = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
intr.setEventHandler { child.interrupt() }
intr.resume()
child.terminationHandler = { exit($0.terminationStatus) }
do { try child.run() } catch {
    FileHandle.standardError.write("can't start \(args[0]): \(error)\n".data(using: .utf8)!)
    exit(1)
}
dispatchMain()
"#;

/// A property list's values, written as plistlib writes them (keys sorted, tabs).
enum Plist {
    Str(String),
    Bool(bool),
    Int(i64),
    Array(Vec<Plist>),
    Dict(Vec<(String, Plist)>),
}

fn plist_xml(top: Plist) -> String {
    fn esc(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }
    fn put(v: &Plist, depth: usize, out: &mut String) {
        let tab = "\t".repeat(depth);
        match v {
            Plist::Str(s) => out.push_str(&format!("{tab}<string>{}</string>\n", esc(s))),
            Plist::Bool(b) => out.push_str(&format!("{tab}<{}/>\n", if *b { "true" } else { "false" })),
            Plist::Int(i) => out.push_str(&format!("{tab}<integer>{i}</integer>\n")),
            Plist::Array(items) => {
                out.push_str(&format!("{tab}<array>\n"));
                for i in items {
                    put(i, depth + 1, out);
                }
                out.push_str(&format!("{tab}</array>\n"));
            }
            Plist::Dict(entries) => {
                let mut sorted: Vec<&(String, Plist)> = entries.iter().collect();
                sorted.sort_by(|a, b| a.0.cmp(&b.0));
                out.push_str(&format!("{tab}<dict>\n"));
                for (k, v) in sorted {
                    out.push_str(&format!("{tab}\t<key>{}</key>\n", esc(k)));
                    put(v, depth + 1, out);
                }
                out.push_str(&format!("{tab}</dict>\n"));
            }
        }
    }
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n",
    );
    put(&top, 0, &mut out);
    out.push_str("</plist>\n");
    out
}

/// launchd.py's `plist`: a job that starts at login and again whenever it stops.
fn job_plist(label: &str, argv: &[String], log: &Path, background: bool, env: &[(&str, String)]) -> String {
    let mut vars: Vec<(String, Plist)> = [
        ("PATH", "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"),
        ("PYTHONUNBUFFERED", "1"),
        ("PYTHONUTF8", "1"),
        ("LANG", "en_US.UTF-8"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), Plist::Str(v.to_string())))
    .collect();
    for (k, v) in env {
        vars.retain(|(have, _)| have != k);
        vars.push((k.to_string(), Plist::Str(v.clone())));
    }
    let log = log.to_string_lossy().into_owned();
    plist_xml(Plist::Dict(vec![
        ("Label".into(), Plist::Str(label.into())),
        ("ProgramArguments".into(), Plist::Array(argv.iter().map(|a| Plist::Str(a.clone())).collect())),
        ("RunAtLoad".into(), Plist::Bool(true)),
        ("KeepAlive".into(), Plist::Bool(true)),
        ("ThrottleInterval".into(), Plist::Int(10)),
        ("ProcessType".into(), Plist::Str(if background { "Background" } else { "Standard" }.into())),
        ("EnvironmentVariables".into(), Plist::Dict(vars)),
        ("StandardOutPath".into(), Plist::Str(log.clone())),
        ("StandardErrorPath".into(), Plist::Str(log)),
    ]))
}

fn helper_info_plist() -> String {
    let s = |v: &str| Plist::Str(v.into());
    plist_xml(Plist::Dict(vec![
        ("CFBundleIdentifier".into(), s(HELPER_ID)),
        ("CFBundleName".into(), s("Dailies Agent")),
        ("CFBundleDisplayName".into(), s("Dailies Agent")),
        ("CFBundleExecutable".into(), s("DailiesAgent")),
        ("CFBundlePackageType".into(), s("APPL")),
        ("CFBundleShortVersionString".into(), s("1.0")),
        ("CFBundleVersion".into(), s("1")),
        ("LSUIElement".into(), Plist::Bool(true)),
        ("LSBackgroundOnly".into(), Plist::Bool(true)),
        (
            "NSDocumentsFolderUsageDescription".into(),
            s("Message Board publishes new work from ~/Documents/youtube for review."),
        ),
    ]))
}

/// launchd.py's `mb_executable`: the Python `pointman` the job runs (its `node run` is the Python node),
/// never a copy inside ~/Documents, which launchd jobs can't read.
fn python_executable(p: &Places, found: Option<&Path>) -> Result<PathBuf> {
    let documents = p.home.join("Documents");
    let documents = documents.canonicalize().unwrap_or(documents);
    if let Some(c) =
        found.filter(|c| c.exists() && !c.canonicalize().unwrap_or(c.to_path_buf()).starts_with(&documents))
    {
        return Ok(c.to_path_buf());
    }
    bail!(
        "launchd can't run mb from inside ~/Documents (macOS privacy rules).\nInstall a copy first, then run this \
         again from it:\n\n  uv tool install --python 3.12 --with boto3 ~/Documents/message-board\n  \
         ~/.local/bin/pointman launchd install\n\nAfter changing the code: uv tool install --reinstall \
         ~/Documents/message-board"
    )
}

fn checked(m: &mut dyn Machine, argv: &[String]) -> Result<()> {
    let r = m.run(argv).with_context(|| format!("running {}", argv[0]))?;
    if !r.ok {
        bail!("{} failed: {}", argv[0], r.stderr.trim());
    }
    Ok(())
}

fn strings(v: &[&dyn AsRef<std::ffi::OsStr>]) -> Vec<String> {
    v.iter().map(|s| s.as_ref().to_string_lossy().into_owned()).collect()
}

/// launchd.py's `build_helper`: compiled and ad-hoc signed once (skipped when it's there, so macOS keeps
/// recognising it and the permission sticks).
fn build_helper(p: &Places, m: &mut dyn Machine) -> Result<PathBuf> {
    let app = helper_app(p);
    let exe = app.join("Contents/MacOS/DailiesAgent");
    if exe.exists() {
        return Ok(exe);
    }
    std::fs::create_dir_all(exe.parent().unwrap_or(&app))?;
    let src = app.parent().unwrap_or(&p.home).join(".dailies-agent-launcher.swift");
    std::fs::write(&src, LAUNCHER_SWIFT)?;
    let built = checked(m, &strings(&[&"swiftc", &"-O", &"-o", &exe, &src]));
    let _ = std::fs::remove_file(&src);
    built?;
    std::fs::write(app.join("Contents/Info.plist"), helper_info_plist())?;
    checked(m, &strings(&[&"codesign", &"--force", &"--sign", &"-", &"--identifier", &HELPER_ID, &app]))?;
    Ok(exe)
}

/// launchd.py's `_bootout`: the job stopped, and launchd really done with it (up to 5 s).
fn bootout(p: &Places, m: &mut dyn Machine, label: &str) {
    let target = format!("gui/{}/{label}", p.uid);
    let _ = m.run(&strings(&[&"launchctl", &"bootout", &target]));
    for _ in 0..20 {
        match m.run(&strings(&[&"launchctl", &"print", &target])) {
            Ok(r) if r.ok => m.sleep(Duration::from_millis(250)),
            _ => return,
        }
    }
}

/// `pointman node service install` on a Mac (launchd.py's `install`, the agent's job): the node starts at
/// login and again if it stops, through the helper app, with the folder it publishes as DAILIES_ROOT.
pub fn service_install(
    p: &Places,
    m: &mut dyn Machine,
    out: &mut dyn Write,
    python_cli: Option<&Path>,
    root: Option<&Path>,
) -> Result<()> {
    let exe = python_executable(p, python_cli)?;
    std::fs::create_dir_all(launch_agents(p))?;
    std::fs::create_dir_all(log_dir(p))?;
    let helper = build_helper(p, m)?;
    let env: Vec<(&str, String)> =
        root.map(|r| vec![("DAILIES_ROOT", r.to_string_lossy().into_owned())]).unwrap_or_default();
    let argv = strings(&[&helper, &exe, &"node", &"run", &"--takeover"]);
    let path = launch_agents(p).join(format!("{AGENT_LABEL}.plist"));
    bootout(p, m, AGENT_LABEL);
    // at normal priority, not launchd's Background: it answers session lookups and wakes, and in the
    // background tier a busy Mac starved it for minutes (8 Oct)
    std::fs::write(&path, job_plist(AGENT_LABEL, &argv, &log_dir(p).join("agent.log"), false, &env))?;
    let (mut started, mut failed) = (false, String::new());
    let bootstrap = strings(&[&"launchctl", &"bootstrap", &format!("gui/{}", p.uid), &path]);
    for _ in 0..3 {
        match m.run(&bootstrap) {
            Ok(r) if r.ok => {
                started = true;
                break;
            }
            Ok(r) => failed = r.stderr.trim().to_string(),
            Err(e) => failed = e.to_string(),
        }
        // "Input/output error" while the old job is still shutting down
        m.sleep(Duration::from_secs(2));
    }
    writeln!(out, "{AGENT_LABEL}: {}", if started { "started".to_string() } else { format!("failed: {failed}") })?;
    writeln!(out, "logs: {}", log_dir(p).display())?;
    writeln!(
        out,
        "\nThe agent reads ~/Documents, so macOS may ask whether \"Dailies Agent\" can access it: allow it.\nIf the \
         agent log shows 'Operation not permitted', add {} under\nSystem Settings > Privacy & Security > Full Disk \
         Access, then: pointman node service install",
        helper_app(p).display()
    )?;
    Ok(())
}

/// `pointman node service remove` on a Mac (launchd.py's `uninstall`).
pub fn service_remove(p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    bootout(p, m, AGENT_LABEL);
    let _ = std::fs::remove_file(launch_agents(p).join(format!("{AGENT_LABEL}.plist")));
    writeln!(out, "{AGENT_LABEL}: removed")?;
    Ok(())
}

/// `pointman node service install | remove` (James, thread 2318 [3300]): launchd's job on a Mac; on
/// Linux, the systemd unit to write, as an error (cli.py's cmd_launchd).
pub fn service(
    action: &str,
    p: &Places,
    m: &mut dyn Machine,
    out: &mut dyn Write,
    python_cli: Option<&Path>,
) -> Result<()> {
    if !p.mac {
        bail!("launchd is the Mac's. {}", systemd_unit(p, python_cli));
    }
    if action == "remove" {
        return service_remove(p, m, out);
    }
    let root = agent_toml(&p.agent_toml)?.root.map(|r| py_path(&r, &p.home));
    service_install(p, m, out, python_cli, root.as_deref())
}

/// On Linux, how the node runs in the background: a systemd user unit, written by hand for now.
fn systemd_unit(p: &Places, python_cli: Option<&Path>) -> String {
    let pointman = python_cli.map(Path::to_path_buf).unwrap_or_else(|| p.home.join(".local/bin/pointman"));
    format!(
        "On Linux the node runs as a systemd user unit, ~/.config/systemd/user/pointman-node.service:\n\n[Unit]\n\
         Description=Pointman node\n\n[Service]\nExecStart={} run --takeover\nRestart=always\n\n[Install]\n\
         WantedBy=default.target\n\nthen: systemctl --user daemon-reload && systemctl --user enable --now \
         pointman-node",
        pointman.display()
    )
}

// ------------------------------------------------------------------------------- restart, status

/// cli.py's `_node_services`: the command that restarts each of this machine's node services, the
/// Python node's ("python") and the Rust node's ("rust"). On a Mac, a job is there when its plist is
/// (with neither, the Python one's, so its own error says so); elsewhere, systemd's user units.
fn node_services(p: &Places) -> Vec<(&'static str, Vec<String>)> {
    if p.mac {
        let kick = |label: &str| strings(&[&"launchctl", &"kickstart", &"-k", &format!("gui/{}/{label}", p.uid)]);
        let mut found: Vec<(&'static str, Vec<String>)> = [("python", AGENT_LABEL), ("rust", RUST_LABEL)]
            .into_iter()
            .filter(|(_, label)| std::fs::read(launch_agents(p).join(format!("{label}.plist"))).is_ok())
            .map(|(node, label)| (node, kick(label)))
            .collect();
        if found.is_empty() {
            found.push(("python", kick(AGENT_LABEL)));
        }
        return found;
    }
    let units = p.home.join(".config/systemd/user");
    // the unit `pointman init` describes, else nixos's hand-made one from before
    let python = if units.join("pointman-node.service").exists() { "pointman-node" } else { "mb-agent" };
    let mut found = vec![("python", strings(&[&"systemctl", &"--user", &"restart", &python]))];
    if std::fs::read_to_string(units.join("pointman-rust-node.service")).is_ok() {
        found.push(("rust", strings(&[&"systemctl", &"--user", &"restart", &"pointman-rust-node"])));
    }
    found
}

/// `pointman restart [--node NAME]` (cmd_restart): this machine's node services, Python's and Rust's,
/// each restarted by launchd or systemd; woken runs carry on through it.
pub fn restart(node: Option<&str>, p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    if let Some(node) = node.filter(|n| !n.is_empty()) {
        here_only(&node_here(&p.agent_toml)?, node, "restart")?;
    }
    for (_, argv) in node_services(p) {
        let r = m.run(&argv).map_err(|e| anyhow!("pointman restart: {e}"))?;
        if !r.ok {
            let said = if r.stderr.is_empty() { &r.stdout } else { &r.stderr };
            let said = said.trim();
            bail!("pointman restart: {}", if said.is_empty() { "it failed" } else { said });
        }
    }
    writeln!(out, "The node is restarting: it's back in about 10 s, and woken runs carry on.")?;
    Ok(())
}

/// `pointman status [--node NAME|all]` (cmd_status): core, and this machine's node unless `--node`
/// names another (or `all`). One that hasn't reported under its name: every one, as before.
pub fn status_lines(s: &Value, server: &str, here: &str, node: Option<&str>, now: f64) -> Result<Vec<String>> {
    let node = node.filter(|n| !n.is_empty());
    let want = node.unwrap_or(here);
    let every: Vec<Value> = s["agents"].as_array().cloned().unwrap_or_default();
    let mut agents: Vec<Value> =
        if want == "all" { every.clone() } else { every.iter().filter(|a| a["name"] == want).cloned().collect() };
    if agents.is_empty() && node.is_some() {
        let names: Vec<&str> = every.iter().filter_map(|a| a["name"].as_str()).collect();
        let names = if names.is_empty() { "none".to_string() } else { names.join(", ") };
        bail!("core has no node called {want} (it knows {names})");
    }
    if agents.is_empty() {
        agents = every;
    }
    let mut s = s.clone();
    s["agents"] = Value::Array(agents);
    Ok(super::node::lines(&s, server, now))
}

// ------------------------------------------------------------------------------- wake.toml

/// One agent this machine wakes (wake.py's WakeAgent).
#[derive(Debug, Clone, PartialEq)]
pub struct WakeAgent {
    pub handle: String,
    pub dir: PathBuf,
    pub model: Option<String>,
    pub mcp: String,
    pub kind: String,
    pub resident: bool,
    pub behaviors: Vec<String>,
    pub mcp_servers: Vec<String>,
}

impl WakeAgent {
    fn new(handle: &str, dir: PathBuf, model: Option<String>) -> WakeAgent {
        WakeAgent {
            handle: handle.into(),
            dir,
            model,
            mcp: "board".into(),
            kind: "claude".into(),
            resident: false,
            behaviors: vec![],
            mcp_servers: vec![],
        }
    }
}

/// wake.toml (wake.py's WakeConfig). Numbers keep the type the file gave them, so a save writes them
/// back as Python does.
#[derive(Debug, Clone)]
pub struct WakeConfig {
    pub claude: String,
    pub permission_mode: String,
    pub max_minutes: toml::Value,
    pub max_budget_usd: toml::Value,
    pub max_concurrent: toml::Value,
    pub max_runs_per_hour: toml::Value,
    pub model: Option<String>,
    pub prompt: String,
    pub allowed_tools: Vec<String>,
    pub live_runs: toml::Value,
    pub board_mcp: String,
    pub resident_idle_minutes: toml::Value,
    pub agents: Vec<WakeAgent>,
}

impl WakeConfig {
    /// wake.py's defaults, with this machine's `claude` (found by the caller).
    pub fn defaults(claude: &str) -> WakeConfig {
        WakeConfig {
            claude: claude.into(),
            permission_mode: "auto".into(),
            max_minutes: toml::Value::Integer(0),
            max_budget_usd: toml::Value::Float(0.0),
            max_concurrent: toml::Value::Integer(0),
            max_runs_per_hour: toml::Value::Integer(12),
            model: None,
            prompt: "v4".into(),
            allowed_tools: vec!["mcp__message-board".into()],
            live_runs: toml::Value::Boolean(true),
            board_mcp: "local".into(),
            resident_idle_minutes: toml::Value::Integer(30),
            agents: vec![],
        }
    }

    pub fn agent(&self, handle: &str) -> Option<&WakeAgent> {
        self.agents.iter().find(|a| a.handle == handle)
    }

    /// The file's text over the defaults (wake.py's `load`).
    pub fn parse(text: &str, claude: &str, home: &Path) -> Result<WakeConfig> {
        let d: toml::Table = toml::from_str(text)?;
        let mut cfg = WakeConfig::defaults(claude);
        let set = |k: &str| d.get(k).filter(|v| v.as_str() != Some(""));
        let as_text = |v: &toml::Value| v.as_str().map(str::to_string).unwrap_or_else(|| py_str(v));
        if let Some(v) = set("claude") {
            cfg.claude = as_text(v);
        }
        if let Some(v) = set("permission_mode") {
            cfg.permission_mode = as_text(v);
        }
        if let Some(v) = set("prompt") {
            cfg.prompt = as_text(v);
        }
        if let Some(v) = set("board_mcp") {
            cfg.board_mcp = as_text(v);
        }
        for (k, slot) in [
            ("max_minutes", &mut cfg.max_minutes),
            ("max_budget_usd", &mut cfg.max_budget_usd),
            ("max_concurrent", &mut cfg.max_concurrent),
            ("max_runs_per_hour", &mut cfg.max_runs_per_hour),
            ("live_runs", &mut cfg.live_runs),
            ("resident_idle_minutes", &mut cfg.resident_idle_minutes),
        ] {
            if let Some(v) = set(k) {
                *slot = v.clone();
            }
        }
        if let Some(v) = set("allowed_tools") {
            cfg.allowed_tools = v.as_array().map(|a| a.iter().map(as_text).collect()).unwrap_or_default();
        }
        cfg.model = d.get("model").and_then(|m| m.as_str()).filter(|m| !m.is_empty()).map(str::to_string);
        let list = |v: Option<&toml::Value>| -> Vec<String> {
            v.and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        };
        for a in d.get("agents").and_then(|a| a.as_array()).map(Vec::as_slice).unwrap_or_default() {
            let field = |k: &str| a.get(k).and_then(|v| v.as_str());
            let (Some(handle), Some(dir)) = (field("handle"), field("dir")) else {
                bail!("an [[agents]] entry needs its handle and dir");
            };
            cfg.agents.push(WakeAgent {
                handle: handle.trim_start_matches('@').to_lowercase(),
                dir: py_path(dir, home),
                model: field("model").filter(|m| !m.is_empty()).map(str::to_string),
                mcp: field("mcp").unwrap_or("board").into(),
                kind: field("type").unwrap_or("claude").into(),
                resident: a.get("resident").is_some_and(truthy),
                behaviors: list(a.get("behaviors")),
                mcp_servers: list(a.get("mcp_servers")),
            });
        }
        Ok(cfg)
    }

    /// The file, as wake.py's `save` writes it.
    pub fn text(&self) -> String {
        let q = |s: &str| py_json(&json!(s));
        let mut lines = vec![
            "# Agents the Mac starts a Claude Code session for when they're @mentioned, DMed,".to_string(),
            "# or replied to on Pointman. Managed with `pointman node agents add|remove|list`.".to_string(),
            format!("claude = {}", q(&self.claude)),
            format!("permission_mode = {}   # auto: Claude Code's safety checks, no prompts", q(&self.permission_mode)),
            format!(
                "max_minutes = {}             # stop a run after this long; 0: no limit",
                py_str(&self.max_minutes)
            ),
            format!(
                "max_budget_usd = {}         # per run; 0: no cap (the Claude Code subscription)",
                py_g(number(&self.max_budget_usd))
            ),
            format!("max_concurrent = {}          # runs at once; 0: no limit", py_str(&self.max_concurrent)),
            format!(
                "max_runs_per_hour = {}     # per agent: stops agents waking each other in a loop",
                py_str(&self.max_runs_per_hour)
            ),
            format!("model = {}              # empty: Claude Code's default", q(self.model.as_deref().unwrap_or(""))),
            format!("prompt = {}             # wake prompt version (bench/agents compares them)", q(&self.prompt)),
            format!("allowed_tools = {}   # skip the permission check for these", py_json(&json!(self.allowed_tools))),
            format!(
                "live_runs = {}   # a post in a running session's thread goes into it, not after it",
                py_str(&self.live_runs).to_lowercase()
            ),
            format!(
                "board_mcp = {}   # local: runs reach the board through `mb mcp`; node: through the Rust node's \
                 stream (`pointman-node mcp`, else `mb mcp`); remote: its /mcp",
                q(&self.board_mcp)
            ),
            format!(
                "resident_idle_minutes = {}   # a resident session idle this long is put away",
                py_str(&self.resident_idle_minutes)
            ),
            String::new(),
        ];
        for a in &self.agents {
            lines.push("[[agents]]".into());
            lines.push(format!("handle = {}", q(&a.handle)));
            lines.push(format!("dir = {}", q(&a.dir.to_string_lossy())));
            if let Some(m) = a.model.as_deref().filter(|m| !m.is_empty()) {
                lines.push(format!("model = {}", q(m)));
            }
            if a.mcp != "board" {
                lines.push(format!(
                    "mcp = {}   # all: every MCP server; board: the board + the project's own",
                    q(&a.mcp)
                ));
            }
            if a.kind != "claude" {
                let name = match a.kind.as_str() {
                    "claude" => "Claude Code",
                    "codex" => "Codex CLI",
                    "gemini" => "Gemini CLI",
                    other => other,
                };
                lines.push(format!("type = {}   # {name}", q(&a.kind)));
            }
            if a.resident {
                lines.push("resident = true   # lives in herdr through the Rust node (docs/dev/sessions.md)".into());
            }
            if !a.behaviors.is_empty() {
                lines.push(format!(
                    "behaviors = {}   # installed extensions whose guidance its wakes add",
                    py_json(&json!(a.behaviors))
                ));
            }
            if !a.mcp_servers.is_empty() {
                lines.push(format!(
                    "mcp_servers = {}   # from your Claude Code config, for its runs too",
                    py_json(&json!(a.mcp_servers))
                ));
            }
            lines.push(String::new());
        }
        lines.join("\n")
    }

    /// `pointman agents list`'s lines.
    pub fn list_lines(&self, path: &Path) -> Vec<String> {
        let mut head = format!("claude: {} · permission mode {} · ", self.claude, self.permission_mode);
        head += &if truthy(&self.max_minutes) {
            format!("max {} min, ", py_str(&self.max_minutes))
        } else {
            "no time limit, ".into()
        };
        head += &if number(&self.max_budget_usd) > 0.0 {
            format!("${} per run, ", py_g(number(&self.max_budget_usd)))
        } else {
            "no $ cap (subscription), ".into()
        };
        head += &format!("{}/hour per agent, ", py_str(&self.max_runs_per_hour));
        head += &if truthy(&self.max_concurrent) {
            format!("{} at once", py_str(&self.max_concurrent))
        } else {
            "no limit at once".into()
        };
        let mut out = vec![head];
        for a in &self.agents {
            let model =
                a.model.as_deref().filter(|m| !m.is_empty()).map(|m| format!("  (model {m})")).unwrap_or_default();
            out.push(format!("  @{:<12} {}{model}", a.handle, a.dir.display()));
        }
        if self.agents.is_empty() {
            out.push("  no agents wake yet: pointman node agents add <handle> --dir <folder>".into());
        }
        out.push(format!("config: {}", path.display()));
        out
    }
}

/// This machine's `claude`, as wake.py's `find_claude` names it ("claude" when it finds none).
fn claude_here() -> String {
    wakes::find_claude().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "claude".into())
}

/// wake.toml as it is (wake.py's defaults when there's none).
pub fn load_wake(path: &Path, home: &Path) -> Result<WakeConfig> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            WakeConfig::parse(&text, &claude_here(), home).with_context(|| format!("reading {}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WakeConfig::defaults(&claude_here())),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn save_wake(cfg: &WakeConfig, path: &Path) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, cfg.text()).with_context(|| format!("writing {}", path.display()))
}

/// Python's truthiness of a TOML value.
fn truthy(v: &toml::Value) -> bool {
    match v {
        toml::Value::Boolean(b) => *b,
        toml::Value::Integer(i) => *i != 0,
        toml::Value::Float(f) => *f != 0.0,
        toml::Value::String(s) => !s.is_empty(),
        toml::Value::Array(a) => !a.is_empty(),
        toml::Value::Table(t) => !t.is_empty(),
        toml::Value::Datetime(_) => true,
    }
}

fn number(v: &toml::Value) -> f64 {
    match v {
        toml::Value::Integer(i) => *i as f64,
        toml::Value::Float(f) => *f,
        toml::Value::Boolean(b) => f64::from(u8::from(*b)),
        _ => 0.0,
    }
}

/// Python's `str()` of a TOML value, as an f-string writes it.
fn py_str(v: &toml::Value) -> String {
    match v {
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => py_float(*f),
        toml::Value::Boolean(b) => if *b { "True" } else { "False" }.into(),
        toml::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Python's `repr()` of a float: the shortest that reads back, with `.0` on a whole number.
fn py_float(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    let s = format!("{f:?}");
    if f != 0.0 && (f.abs() >= 1e16 || f.abs() < 1e-4) {
        // Python switches to an exponent here: 1e+16, 1e-05
        let e = format!("{f:e}");
        let (m, x) = e.split_once('e').unwrap_or((&e, "0"));
        let x: i32 = x.parse().unwrap_or(0);
        return format!("{m}e{}{:02}", if x < 0 { '-' } else { '+' }, x.abs());
    }
    s
}

/// Python's `format(x, "g")`: six significant digits, no trailing zeros, an exponent when it's large or small.
fn py_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{x:.5e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let trim = |s: &str| -> String {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            s.to_string()
        }
    };
    if !(-4..6).contains(&exp) {
        format!("{}e{}{:02}", trim(mantissa), if exp < 0 { '-' } else { '+' }, exp.abs())
    } else {
        trim(&format!("{x:.*}", (5 - exp).max(0) as usize))
    }
}

/// Python's `json.dumps` (", " and ": " between items, non-ASCII escaped), which wake.toml's lists and
/// strings are written with. An astral character is one \U escape, which TOML reads (Python's pair of
/// surrogates it wouldn't).
fn py_json(v: &Value) -> String {
    match v {
        Value::String(s) => {
            let mut out = String::from("\"");
            for c in s.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '\u{8}' => out.push_str("\\b"),
                    '\u{c}' => out.push_str("\\f"),
                    c if (c as u32) < 0x20 || (c as u32) > 0x7e && (c as u32) <= 0xffff => {
                        out.push_str(&format!("\\u{:04x}", c as u32))
                    }
                    c if (c as u32) > 0xffff => out.push_str(&format!("\\U{:08x}", c as u32)),
                    c => out.push(c),
                }
            }
            out.push('"');
            out
        }
        Value::Array(items) => format!("[{}]", items.iter().map(py_json).collect::<Vec<_>>().join(", ")),
        Value::Object(m) => {
            format!(
                "{{{}}}",
                m.iter().map(|(k, v)| format!("{}: {}", py_json(&json!(k)), py_json(v))).collect::<Vec<_>>().join(", ")
            )
        }
        other => other.to_string(),
    }
}

/// `pointman agents`'s arguments (cmd_wake's).
pub struct Agents<'a> {
    pub action: &'a str,
    pub handle: Option<&'a str>,
    pub server: Option<&'a str>,
    pub dir: Option<&'a str>,
    pub model: Option<&'a str>,
}

/// `pointman agents add|list|remove|grant|revoke` (cmd_wake): which agents this machine starts a session
/// for when they're mentioned, in wake.toml.
pub fn agents(a: &Agents, path: &Path, home: &Path, out: &mut dyn Write) -> Result<()> {
    let mut cfg = load_wake(path, home)?;
    if a.action == "list" {
        for line in cfg.list_lines(path) {
            writeln!(out, "{line}")?;
        }
        return Ok(());
    }
    let Some(handle) = a.handle.filter(|h| !h.is_empty()) else {
        bail!("which agent? e.g. pointman node agents add scene --dir ~/Documents/youtube/scene")
    };
    let handle = handle.trim_start_matches('@').to_lowercase();
    let old = cfg.agent(&handle).cloned();
    if matches!(a.action, "grant" | "revoke") {
        // an MCP server from this machine's Claude Code config for its runs too (thread 2255 [2780]); this
        // file seeds core's registry, unless someone has edited it in the apps since (then change it there)
        if old.is_none() {
            bail!("@{handle} isn't in the wake list: pointman node agents add {handle} --dir <folder> first");
        }
        let Some(server) = a.server.filter(|s| !s.is_empty()) else {
            bail!("which server? e.g. pointman node agents {} {handle} spacesheep", a.action)
        };
        let grant = a.action == "grant";
        if let Some(agent) = cfg.agents.iter_mut().find(|x| x.handle == handle) {
            agent.mcp_servers.retain(|s| s != server);
            if grant {
                agent.mcp_servers.push(server.to_string());
            }
        }
        save_wake(&cfg, path)?;
        writeln!(
            out,
            "@{handle}'s runs {} {server}, from their next wake, resuming where they were.",
            if grant { "now get" } else { "no longer get" }
        )?;
        return Ok(());
    }
    cfg.agents.retain(|x| x.handle != handle);
    if a.action == "add" {
        let Some(dir) = a.dir.filter(|d| !d.is_empty()) else {
            bail!("--dir: the folder its sessions run in (its MCP identity must be set up there)")
        };
        let folder = resolve(&py_path(dir, home));
        if !folder.is_dir() {
            bail!("{} isn't a folder", folder.display());
        }
        let mut agent = WakeAgent::new(&handle, folder.clone(), a.model.map(str::to_string));
        if let Some(old) = old {
            // adding it again moves its folder (or model); it keeps its CLI, MCP servers and behaviours
            agent.model = a.model.filter(|m| !m.is_empty()).map(str::to_string).or(old.model);
            agent.mcp = old.mcp;
            agent.kind = old.kind;
            agent.resident = old.resident;
            agent.behaviors = old.behaviors;
            agent.mcp_servers = old.mcp_servers;
        }
        cfg.agents.push(agent);
        writeln!(out, "@{handle} now wakes in {} when it's mentioned, DMed or replied to.", folder.display())?;
    } else {
        writeln!(out, "@{handle} no longer wakes by itself.")?;
    }
    save_wake(&cfg, path)?;
    writeln!(out, "The Mac agent picks this up within a few seconds.")?;
    Ok(())
}

// ------------------------------------------------------------------------------- spawn, despawn

/// `pointman spawn`'s arguments.
pub struct Spawn<'a> {
    pub name: &'a str,
    pub rest: &'a [String],
    pub node: Option<&'a str>,
    pub no_open: bool,
}

/// What `spawn` needs besides the machine: whether the agent is in this node's wake.toml, the command
/// as you through core (`/spawn …`, its reply or core's error), and opening it here.
pub struct SpawnWith<'a> {
    pub here: &'a str,
    pub on_this_node: &'a dyn Fn() -> bool,
    pub run_command: &'a mut dyn FnMut(&str) -> Result<String>,
    pub open: &'a mut dyn FnMut(&str) -> Result<()>,
}

/// `pointman spawn <name> [claude|codex|gemini] [node] [~/folder]` (cmd_spawn; James, thread 2255
/// [3327]): the same as /spawn, as you. An agent that already runs on this node opens here, in its folder,
/// as it on the board, with its behaviours (what `node open` did); a new one, or one brought back, opens
/// here once this node has set it up. `--no-open` only spawns it.
pub fn spawn(a: &Spawn, w: SpawnWith, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    let handle = a.name.trim_start_matches('@').to_lowercase();
    // the words after the name, by what they look like, as /spawn reads them
    let folder = a.rest.iter().find(|w| w.starts_with('~') || w.starts_with('/'));
    // a type may name its model, `claude:haiku` (James, thread 2484 [4732])
    let kind = a.rest.iter().find(|w| {
        matches!(w.split(':').next().unwrap_or_default().to_lowercase().as_str(), "claude" | "codex" | "gemini")
    });
    let others: Vec<&String> = a.rest.iter().filter(|w| Some(*w) != folder && Some(*w) != kind).collect();
    if others.len() > 1 {
        bail!("pointman spawn <name> [claude|codex|gemini] [node] [~/folder]");
    }
    let node = a.node.filter(|n| !n.is_empty()).or(others.first().map(|s| s.as_str()));
    let here = node.is_none_or(|n| n == w.here);
    if here && (w.on_this_node)() {
        if a.no_open {
            bail!("@{handle} already runs on this node ({})", w.here);
        }
        return (w.open)(&handle);
    }
    let mut words: Vec<&str> = vec!["/spawn", &handle];
    words.extend(kind.map(String::as_str));
    words.push(node.unwrap_or(w.here));
    words.extend(folder.map(String::as_str));
    let said = match (w.run_command)(&words.join(" ")) {
        Ok(said) => said,
        // core knows this machine by another name: it picks, as /spawn does
        Err(e) if node.is_none() && e.to_string().contains("no machine called") => {
            let words: Vec<&str> = words.iter().copied().filter(|x| *x != w.here).collect();
            (w.run_command)(&words.join(" "))?
        }
        Err(e) => return Err(e),
    };
    writeln!(out, "{}", said.replace("**", ""))?;
    if !said.contains(&format!(" on {},", w.here)) || a.no_open || !m.tty() {
        return Ok(());
    }
    out.flush()?;
    for _ in 0..90 {
        // this node sets it up within seconds of hearing of it
        if (w.on_this_node)() {
            return (w.open)(&handle);
        }
        m.sleep(Duration::from_secs(1));
    }
    writeln!(out, "This node hasn't set @{handle} up yet: `pointman spawn {handle}` opens it once it has.")?;
    Ok(())
}

/// A command as the apps' composer runs it, unposted (/spawn, /despawn…), as you: its reply. What core
/// turns down reads as the Python command said it: `server: <why>`.
pub fn run_command(core: &Core, text: &str) -> Result<String> {
    let ws = api::workspace(core)?;
    let path = format!("/v1/workspaces/{ws}/commands/run");
    let got = core.post(&path, &json!({"text": text})).map_err(|e| {
        // api::Core's "POST <path>: <status> <why>"
        let said = e.to_string();
        match said.strip_prefix(&format!("POST {path}: ")).and_then(|r| r.split_once(' ')) {
            Some((status, why)) if status.len() == 3 && status.starts_with('4') => anyhow!("server: {why}"),
            _ => e,
        }
    })?;
    Ok(got["reply"].as_str().unwrap_or_default().to_string())
}

/// `pointman despawn <name>` (cmd_despawn): the same as /despawn, as you. Its posts stay.
pub fn despawn(core: &Core, name: &str) -> Result<String> {
    let said = run_command(core, &format!("/despawn {}", name.trim_start_matches('@').to_lowercase()))?;
    Ok(said.replace("**", ""))
}

// ------------------------------------------------------------------------------- opening an agent here

/// How a session opened here reaches the board on this machine (wake.py's `local_board`): the Rust
/// node's relay when wake.toml says `board_mcp = "node"` and the node runs here, else the Python
/// `pointman mcp`.
pub struct Relays {
    /// `pointman-node` (or `mb-node`), where it's installed
    pub node: Option<PathBuf>,
    pub socket: PathBuf,
    pub socket_up: bool,
    /// The Python `pointman`, whose `mcp` serves the board's tools
    pub python: String,
}

impl Relays {
    pub fn here(python_cli: Option<&Path>) -> Relays {
        let home = config::home();
        let on_path = |name: &str| {
            std::env::var_os("PATH")
                .and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|c| c.is_file()))
                .unwrap_or_else(|| home.join(".local/bin").join(name))
        };
        let node = ["pointman-node", "mb-node"].iter().map(|n| on_path(n)).find(|p| p.exists());
        let socket = config::default_socket();
        Relays {
            node,
            socket_up: socket.exists(),
            socket,
            python: python_cli
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| home.join(".local/bin/pointman").to_string_lossy().into_owned()),
        }
    }
}

/// What `open_command` reads: this machine's Claude Code config, and where the session's own MCP
/// config goes.
pub struct OpenFiles<'a> {
    pub claude_json: &'a Path,
    pub mcp_dir: &'a Path,
    pub extensions_dir: &'a Path,
    /// node-allow.toml's extensions: the behaviours this node may add
    pub allowed: &'a [String],
}

/// What opening an agent runs: argv, in its folder, and the behaviours this node lacks.
#[derive(Debug)]
pub struct Opened {
    pub argv: Vec<String>,
    pub folder: PathBuf,
    pub missing: Vec<String>,
}

/// The board's server among a config's mcpServers, under either name (sessions.py's `board_entry`).
fn board_entry(servers: &Value) -> Option<&Value> {
    ["message-board", "pointman"].iter().find_map(|n| servers.get(*n))
}

/// (board address, token) from a board server entry (sessions.py's `board_of`): the remote /mcp's url and
/// Authorization header, or `pointman mcp`'s MB_BOARD_URL and MB_BOARD_TOKEN. The address is "" when the
/// entry doesn't give one.
fn board_of(server: &Value) -> Option<(String, String)> {
    let trim = |u: &str| {
        let u = u.trim_end_matches('/');
        u.strip_suffix("/mcp").unwrap_or(u).to_string()
    };
    let auth = server.pointer("/headers/Authorization").and_then(Value::as_str).unwrap_or("");
    if auth.len() >= 7 && auth[..7].eq_ignore_ascii_case("bearer ") {
        let token = auth.split_once(' ').map(|(_, t)| t.trim()).unwrap_or("");
        return Some((trim(server["url"].as_str().unwrap_or("")), token.to_string()));
    }
    let token = server.pointer("/env/MB_BOARD_TOKEN").and_then(Value::as_str).filter(|t| !t.is_empty())?;
    Some((trim(server.pointer("/env/MB_BOARD_URL").and_then(Value::as_str).unwrap_or("")), token.to_string()))
}

/// wake.py's `local_board`: the board as a server on this machine, with the same address and token.
fn local_board(board: &Value, session: &str, machine: &str, via: &str, r: &Relays) -> Option<Value> {
    let (url, token) = board_of(board).filter(|(u, _)| !u.is_empty())?;
    if via == "node" && r.socket_up {
        if let Some(node) = &r.node {
            let mut env = Map::new();
            env.insert("MB_TOKEN".into(), json!(token));
            put_session(&mut env, session, machine);
            // the socket by name: the session's relay must reach this node, whichever socket it listens on
            return Some(json!({"type": "stdio", "command": node, "args": ["mcp", "--socket", r.socket], "env": env}));
        }
    }
    let mut env = Map::new();
    env.insert("MB_BOARD_URL".into(), json!(url));
    env.insert("MB_BOARD_TOKEN".into(), json!(token));
    put_session(&mut env, session, machine);
    Some(json!({"type": "stdio", "command": r.python, "args": ["mcp"], "env": env}))
}

fn put_session(env: &mut Map<String, Value>, session: &str, machine: &str) {
    if !session.is_empty() {
        env.insert("MB_SESSION".into(), json!(session));
    }
    if !machine.is_empty() {
        env.insert("MB_MACHINE".into(), json!(machine));
    }
}

/// wake.py's `board_mcp_config` for a session opened by hand: the board as this agent (through this
/// machine when `local`), the project's own servers (its .mcp.json and local-scope ones) and those it's
/// been granted from the user's config. None when the agent's board connection can't be found.
fn board_mcp_config(
    agent: &WakeAgent,
    d: &Value,
    session: &str,
    machine: &str,
    local: bool,
    via: &str,
    r: &Relays,
) -> Option<Value> {
    let empty = Value::Object(Map::new());
    let local_servers = d
        .pointer("/projects")
        .and_then(|p| p.get(agent.dir.to_string_lossy().as_ref()))
        .and_then(|p| p.get("mcpServers"))
        .filter(|s| s.is_object())
        .unwrap_or(&empty);
    let board = board_entry(local_servers).or_else(|| board_entry(&d["mcpServers"]))?.clone();
    let mut servers = wakes::dot_mcp(&agent.dir);
    for (k, v) in local_servers.as_object().into_iter().flatten() {
        if !wakes::BOARD_NAMES.contains(&k.as_str()) {
            servers.insert(k.clone(), v.clone());
        }
    }
    let user = &d["mcpServers"];
    for name in &agent.mcp_servers {
        if name.starts_with(connectors::PREFIX) {
            continue; // a claude.ai connector: Claude Code loads it, the run's settings let it in
        }
        match user.get(name) {
            Some(s) if !wakes::BOARD_NAMES.contains(&name.as_str()) => {
                servers.insert(name.clone(), s.clone());
            }
            _ => eprintln!(
                "wake: @{} was granted MCP server {name}, which isn't in this machine's Claude Code config",
                agent.handle
            ),
        }
    }
    let found = board_of(&board);
    let remote = match &found {
        Some((url, token)) if !url.is_empty() => {
            let mut headers = Map::new();
            headers.insert("Authorization".into(), json!(format!("Bearer {token}")));
            if !session.is_empty() {
                headers.insert("X-MB-Session".into(), json!(session));
            }
            if !machine.is_empty() {
                headers.insert("X-MB-Machine".into(), json!(machine));
            }
            json!({"type": "http", "url": format!("{url}/mcp"), "headers": headers})
        }
        _ => board.clone(),
    };
    let board = local.then(|| local_board(&board, session, machine, via, r)).flatten().unwrap_or(remote);
    // `pointman` (MB-115): it takes the place of one of the same name in the machine's config
    servers.insert("pointman".into(), board);
    Some(json!({"mcpServers": servers}))
}

/// wake.py's `board_override`, for an agent with every MCP server (mcp = "all"): just the board, through
/// this machine, in place of the user's own entry of the same name.
fn board_override(d: &Value, agent: &WakeAgent, session: &str, machine: &str, via: &str, r: &Relays) -> Option<Value> {
    let empty = Value::Object(Map::new());
    let local_servers = d
        .pointer("/projects")
        .and_then(|p| p.get(agent.dir.to_string_lossy().as_ref()))
        .and_then(|p| p.get("mcpServers"))
        .unwrap_or(&empty);
    let board = board_entry(local_servers).or_else(|| board_entry(&d["mcpServers"]))?;
    let entry = local_board(board, session, machine, via, r)?;
    Some(json!({"mcpServers": {"message-board": entry}}))
}

/// A random (v4) UUID, for the session's id.
fn uuid4() -> String {
    let mut b = [0u8; 16];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        b = (t ^ (u128::from(std::process::id()) << 64)).to_le_bytes();
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}

/// A file only its owner can read, from the moment it exists.
fn write_private(path: &Path, text: &str) -> Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

/// `pointman spawn` of an agent this node runs (wake.py's `open_command`; MB-94, James, thread 2484
/// [2903]): a session opened by hand, but through the node. Claude Code in the agent's folder, as the
/// agent on the board (its own board connection, bound to a new session id, as a woken run's), with the
/// MCP servers its runs get and its behaviours in the system prompt, where they stay through compaction.
/// `wanted`: core's list of its behaviours, when core said (the apps switch them).
pub fn open_command(
    handle: &str,
    machine: &str,
    wanted: Option<&[String]>,
    cfg: &WakeConfig,
    wake_path: &Path,
    files: &OpenFiles,
    relays: &Relays,
) -> Result<Opened> {
    let Some(agent) = cfg.agent(handle) else {
        bail!("no agent @{handle} on this machine (its wake.toml: {})", wake_path.display())
    };
    if agent.kind != "claude" {
        bail!("@{handle} runs {}: only Claude Code agents open through the node so far", agent.kind);
    }
    let ids = wanted.map(<[String]>::to_vec).unwrap_or_else(|| agent.behaviors.clone());
    let added = behaviors::add("", &ids, "claude", files.extensions_dir, files.allowed);
    let session = uuid4();
    let mut argv: Vec<String> =
        vec![cfg.claude.clone(), "--name".into(), format!("@{handle}"), "--session-id".into(), session.clone()];
    argv.push("--allowedTools".into());
    let mut tools: Vec<String> = Vec::new();
    for t in cfg.allowed_tools.iter().cloned().chain(wakes::board_tools()).chain(wakes::cli_tools()) {
        if !tools.contains(&t) {
            tools.push(t);
        }
    }
    argv.extend(tools);
    let via = cfg.board_mcp.as_str();
    let local = matches!(via, "local" | "node");
    let d: Option<Value> =
        std::fs::read(files.claude_json).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object);
    let all = agent.mcp == "all";
    let mcp = d.as_ref().and_then(|d| {
        if !all {
            board_mcp_config(agent, d, &session, machine, local, via, relays)
        } else if local {
            board_override(d, agent, &session, machine, via, relays)
        } else {
            None
        }
    });
    if let Some(mcp) = mcp {
        // its own copy: a woken run of the same agent rewrites the shared one with its own session
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(files.mcp_dir)?;
        let own = files.mcp_dir.join(format!("{handle}-open-{}.json", &session[..8]));
        write_private(&own, &mcp.to_string())?;
        argv.push("--mcp-config".into());
        argv.push(own.to_string_lossy().into_owned());
        if !all {
            // kept to its own servers by settings, not --strict-mcp-config, which drops its granted
            // claude.ai connectors too (connectors.rs)
            let servers = mcp["mcpServers"].as_object().cloned().unwrap_or_default();
            let own_names: Vec<String> = servers.keys().cloned().collect();
            let urls: Vec<String> = servers.values().filter_map(|s| s["url"].as_str().map(str::to_string)).collect();
            let account = agent
                .mcp_servers
                .iter()
                .any(|c| connectors::is_connector(c))
                .then(|| connectors::listed(Path::new(&cfg.claude)))
                .flatten();
            let machine_servers = wakes::machine_servers(files.claude_json, &agent.dir);
            let settings =
                connectors::settings(&own_names, &agent.mcp_servers, account.as_deref(), &machine_servers, &urls);
            argv.push("--settings".into());
            argv.push(settings.to_string());
        }
    }
    let guidance = added.prompt.trim();
    if !guidance.is_empty() {
        argv.push("--append-system-prompt".into());
        argv.push(guidance.to_string());
    }
    for d in &added.folders {
        argv.push(format!("--add-dir={}", d.display()));
    }
    if let Some(m) = agent.model.as_deref().filter(|m| !m.is_empty()) {
        argv.push("--model".into());
        argv.push(m.to_string());
    }
    Ok(Opened { argv, folder: agent.dir.clone(), missing: added.missing })
}

/// The agent's behaviours as core has them (the apps switch them), or None when core can't say.
fn behaviors_from_core(core: &Core, handle: &str) -> Option<Vec<String>> {
    let ws = api::workspace(core).ok()?;
    let got = core.get(&format!("/v1/workspaces/{ws}/agents/{handle}")).ok()?;
    got["behaviors"].as_array().map(|b| b.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
}

// ------------------------------------------------------------------------------- the commands, on this machine

/// `pointman init` here: core's list of devices with this machine's new token, and `pin` for each one
/// trusted (main's `allow --device`). Exits 1 when a device named with --trust-device wasn't trusted.
pub fn init_here(a: &Init, pin: &mut dyn FnMut(&str) -> bool) -> Result<()> {
    let p = Places::here();
    let mut listed = || {
        let core = super::board().and_then(|b| b.core(None)).ok()?;
        core.get("/v1/node/devices").ok()?["devices"].as_array().cloned()
    };
    let mut out = std::io::stdout();
    let python = super::find_python_cli();
    let trust = Trust { listed: &mut listed, pin };
    if !init(a, &p, &mut Real, &mut out, trust, python.as_deref())? {
        std::process::exit(1);
    }
    Ok(())
}

pub fn service_here(action: &str) -> Result<()> {
    let python = super::find_python_cli();
    service(action, &Places::here(), &mut Real, &mut std::io::stdout(), python.as_deref())
}

pub fn restart_here(node: Option<&str>) -> Result<()> {
    restart(node, &Places::here(), &mut Real, &mut std::io::stdout())
}

pub fn status_here(node: Option<&str>) -> Result<()> {
    let board = super::board()?;
    let s = board.core(None)?.get("/v1/node/status")?;
    let here = node_here(&Places::here().agent_toml).unwrap_or_else(|_| board.name.clone());
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    for line in status_lines(&s, &board.server, &here, node, now)? {
        println!("{line}");
    }
    Ok(())
}

pub fn agents_here(a: &Agents) -> Result<()> {
    let p = Places::here();
    agents(a, &p.wake_toml, &p.home, &mut std::io::stdout())
}

pub fn spawn_here(a: &Spawn) -> Result<()> {
    let p = Places::here();
    let board = super::board()?;
    let here = node_here(&p.agent_toml).unwrap_or_else(|_| board.name.clone());
    let on_this_node = || {
        WakeConfig::parse(&std::fs::read_to_string(&p.wake_toml).unwrap_or_default(), "", &p.home)
            .is_ok_and(|c| c.agents.iter().any(|x| x.handle == a.name.trim_start_matches('@').to_lowercase()))
    };
    // your token only when core is asked: an agent that's here just opens
    let mut person: Option<Core> = None;
    let mut run = |text: &str| -> Result<String> {
        if person.is_none() {
            person = Some(board.as_person()?);
        }
        run_command(person.as_ref().expect("set above"), text)
    };
    let mut open = |handle: &str| open_here(handle, &p, &board, &here);
    let with = SpawnWith { here: &here, on_this_node: &on_this_node, run_command: &mut run, open: &mut open };
    spawn(a, with, &mut Real, &mut std::io::stdout())
}

pub fn despawn_here(name: &str) -> Result<()> {
    println!("{}", despawn(&super::board()?.as_person()?, name)?);
    Ok(())
}

/// Opens Claude Code as one of this machine's agents: this process becomes it, in the agent's folder.
fn open_here(handle: &str, p: &Places, board: &super::Board, machine: &str) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let cfg = load_wake(&p.wake_toml, &p.home)?;
    let extensions_dir = agent_toml(&p.agent_toml)
        .ok()
        .and_then(|t| t.extensions_dir)
        .map(|d| py_path(&d, &p.home))
        .unwrap_or_else(behaviors::default_dir);
    let allowed = wakes::Allow::load(&p.allow_file).map(|a| a.extensions).unwrap_or_default();
    let wanted = board.core(None).ok().and_then(|c| behaviors_from_core(&c, handle));
    let python = super::find_python_cli();
    let files = OpenFiles {
        claude_json: &p.home.join(".claude.json"),
        mcp_dir: &p.home.join(".config/message-board/wake-mcp"),
        extensions_dir: &extensions_dir,
        allowed: &allowed,
    };
    let opened =
        open_command(handle, machine, wanted.as_deref(), &cfg, &p.wake_toml, &files, &Relays::here(python.as_deref()))
            .map_err(|e| anyhow!("pointman node open: {e}"))?;
    if !opened.missing.is_empty() {
        eprintln!("(not on this machine, so left out: {})", opened.missing.join(", "));
    }
    let err = std::process::Command::new(&opened.argv[0]).args(&opened.argv[1..]).current_dir(&opened.folder).exec();
    bail!("running {}: {err}", opened.argv[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-setup-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// The machine, faked: nothing runs, every program it's asked to run is recorded. `launchctl print`
    /// says the job's gone; `fail` names programs (by their first two words) that fail, with what they say.
    #[derive(Default)]
    struct Fake {
        ran: Vec<Vec<String>>,
        fail: Vec<(String, String)>,
        tty: bool,
        typed: Vec<String>,
        asked: Vec<String>,
        slept: Duration,
    }

    impl Machine for Fake {
        fn run(&mut self, argv: &[String]) -> std::io::Result<Ran> {
            self.ran.push(argv.to_vec());
            let two = argv.iter().take(2).cloned().collect::<Vec<_>>().join(" ");
            if let Some((_, said)) = self.fail.iter().find(|(w, _)| *w == two) {
                return Ok(Ran { ok: false, stdout: String::new(), stderr: said.clone() });
            }
            Ok(Ran { ok: two != "launchctl print", stdout: String::new(), stderr: String::new() })
        }
        fn tty(&self) -> bool {
            self.tty
        }
        fn ask(&mut self, prompt: &str) -> Option<String> {
            self.asked.push(prompt.to_string());
            (!self.typed.is_empty()).then(|| self.typed.remove(0))
        }
        fn sleep(&mut self, d: Duration) {
            self.slept += d;
        }
    }

    fn places(home: &Path, mac: bool) -> Places {
        Places {
            home: home.to_path_buf(),
            agent_toml: home.join(".config/message-board/agent.toml"),
            wake_toml: home.join(".config/message-board/wake.toml"),
            allow_file: home.join(".config/message-board/node-allow.toml"),
            mac,
            uid: 501,
        }
    }

    fn text(out: Vec<u8>) -> String {
        String::from_utf8(out).unwrap()
    }

    // wake.py's `save` of a config with two agents, and `pointman agents list` of it (Python's own output)
    const WAKE_TOML: &str = "# Agents the Mac starts a Claude Code session for when they're @mentioned, DMed,\n# or replied to on Pointman. Managed with `pointman node agents add|remove|list`.\nclaude = \"/opt/homebrew/bin/claude\"\npermission_mode = \"auto\"   # auto: Claude Code's safety checks, no prompts\nmax_minutes = 30             # stop a run after this long; 0: no limit\nmax_budget_usd = 2.5         # per run; 0: no cap (the Claude Code subscription)\nmax_concurrent = 3          # runs at once; 0: no limit\nmax_runs_per_hour = 12     # per agent: stops agents waking each other in a loop\nmodel = \"\"              # empty: Claude Code's default\nprompt = \"v4\"             # wake prompt version (bench/agents compares them)\nallowed_tools = [\"mcp__message-board\"]   # skip the permission check for these\nlive_runs = true   # a post in a running session's thread goes into it, not after it\nboard_mcp = \"local\"   # local: runs reach the board through `mb mcp`; node: through the Rust node's stream (`pointman-node mcp`, else `mb mcp`); remote: its /mcp\nresident_idle_minutes = 30   # a resident session idle this long is put away\n\n[[agents]]\nhandle = \"scene\"\ndir = \"/h/Documents/youtube/sc\\u00e8ne\"\nmodel = \"opus\"\n\n[[agents]]\nhandle = \"thumbs\"\ndir = \"/h/agents/thumbs\"\nmcp = \"all\"   # all: every MCP server; board: the board + the project's own\ntype = \"codex\"   # Codex CLI\nresident = true   # lives in herdr through the Rust node (docs/dev/sessions.md)\nbehaviors = [\"karpathy\"]   # installed extensions whose guidance its wakes add\nmcp_servers = [\"spacesheep\", \"claude.ai Google Drive\"]   # from your Claude Code config, for its runs too\n";
    const WAKE_LIST: &str = "claude: /opt/homebrew/bin/claude · permission mode auto · max 30 min, $2.5 per run, 12/hour per agent, 3 at once\n  @scene        /h/Documents/youtube/scène  (model opus)\n  @thumbs       /h/agents/thumbs\nconfig: /tmp/wake.toml\n";
    const WAKE_DEFAULTS: &str = "# Agents the Mac starts a Claude Code session for when they're @mentioned, DMed,\n# or replied to on Pointman. Managed with `pointman node agents add|remove|list`.\nclaude = \"claude\"\npermission_mode = \"auto\"   # auto: Claude Code's safety checks, no prompts\nmax_minutes = 0             # stop a run after this long; 0: no limit\nmax_budget_usd = 0         # per run; 0: no cap (the Claude Code subscription)\nmax_concurrent = 0          # runs at once; 0: no limit\nmax_runs_per_hour = 12     # per agent: stops agents waking each other in a loop\nmodel = \"\"              # empty: Claude Code's default\nprompt = \"v4\"             # wake prompt version (bench/agents compares them)\nallowed_tools = [\"mcp__message-board\"]   # skip the permission check for these\nlive_runs = true   # a post in a running session's thread goes into it, not after it\nboard_mcp = \"local\"   # local: runs reach the board through `mb mcp`; node: through the Rust node's stream (`pointman-node mcp`, else `mb mcp`); remote: its /mcp\nresident_idle_minutes = 30   # a resident session idle this long is put away\n";
    const DEFAULTS_LIST: &str = "claude: claude · permission mode auto · no time limit, no $ cap (subscription), 12/hour per agent, no limit at once\n  no agents wake yet: pointman node agents add <handle> --dir <folder>\nconfig: /tmp/wake.toml\n";

    #[test]
    fn wake_toml_reads_and_writes_as_wake_py() {
        let cfg = WakeConfig::parse(WAKE_TOML, "/elsewhere/claude", Path::new("/h")).unwrap();
        assert_eq!(cfg.text(), WAKE_TOML);
        assert_eq!(cfg.list_lines(Path::new("/tmp/wake.toml")).join("\n") + "\n", WAKE_LIST);
        let thumbs = cfg.agent("thumbs").unwrap();
        assert_eq!((thumbs.kind.as_str(), thumbs.mcp.as_str(), thumbs.resident), ("codex", "all", true));
        let none = WakeConfig::defaults("claude");
        assert_eq!(none.text(), WAKE_DEFAULTS);
        assert_eq!(none.list_lines(Path::new("/tmp/wake.toml")).join("\n") + "\n", DEFAULTS_LIST);
        // a hand-written file: `~`, an @ and capitals in the handle, the machine's claude when it names none
        let cfg =
            WakeConfig::parse("[[agents]]\nhandle = \"@Scene\"\ndir = \"~/x/\"\n", "/c", Path::new("/h")).unwrap();
        assert_eq!((cfg.claude.as_str(), cfg.agents[0].handle.as_str()), ("/c", "scene"));
        assert_eq!(cfg.agents[0].dir, PathBuf::from("/h/x"));
    }

    #[test]
    fn numbers_and_strings_as_python_writes_them() {
        for (x, g) in [
            (0.0, "0"),
            (5.0, "5"),
            (2.5, "2.5"),
            (0.5, "0.5"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (1234567.0, "1.23457e+06"),
            (123456.0, "123456"),
            (99999.95, "99999.9"),
            (1e16, "1e+16"),
            (1.5e-7, "1.5e-07"),
            (100.0, "100"),
            (1.23456789, "1.23457"),
        ] {
            assert_eq!(py_g(x), g, "{x}");
        }
        for (x, r) in
            [(0.0, "0.0"), (5.0, "5.0"), (2.5, "2.5"), (0.00001, "1e-05"), (1e16, "1e+16"), (1.5e-7, "1.5e-07")]
        {
            assert_eq!(py_float(x), r, "{x}");
        }
        assert_eq!(py_json(&json!(["a", "b\"c"])), r#"["a", "b\"c"]"#);
        assert_eq!(py_json(&json!("sc\u{e8}ne \u{1f600}")), r#""sc\u00e8ne \U0001f600""#);
        assert_eq!(py_repr("M4 Max"), "'M4 Max'");
        assert_eq!(py_repr("it's"), "\"it's\"");
    }

    #[test]
    fn agents_are_added_moved_granted_and_removed() {
        let home = scratch("agents");
        let path = home.join("wake.toml");
        let (old, new) = (home.join("old"), home.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        let run = |action: &str, handle: Option<&str>, server: Option<&str>, dir: Option<&str>, model: Option<&str>| {
            let mut out = Vec::new();
            agents(&Agents { action, handle, server, dir, model }, &path, &home, &mut out).map(|_| text(out))
        };
        let said = run("add", Some("@Thumbs"), None, Some(old.to_str().unwrap()), Some("opus")).unwrap();
        assert_eq!(
            said,
            format!(
                "@thumbs now wakes in {} when it's mentioned, DMed or replied to.\nThe Mac agent picks this up within a \
                 few seconds.\n",
                old.display()
            )
        );
        // as a codex agent with every server, set up by hand: adding it again moves only its folder
        let mut cfg = load_wake(&path, &home).unwrap();
        cfg.agents[0].kind = "codex".into();
        cfg.agents[0].mcp = "all".into();
        save_wake(&cfg, &path).unwrap();
        run("add", Some("scene"), None, Some("~/new"), None).unwrap();
        run("add", Some("thumbs"), None, Some(new.to_str().unwrap()), None).unwrap();
        let cfg = load_wake(&path, &home).unwrap();
        let t = cfg.agent("thumbs").unwrap();
        assert_eq!((&t.dir, t.model.as_deref(), t.mcp.as_str(), t.kind.as_str()), (&new, Some("opus"), "all", "codex"));
        assert_eq!(cfg.agents.iter().map(|a| a.handle.as_str()).collect::<Vec<_>>(), ["scene", "thumbs"]);
        let s = cfg.agent("scene").unwrap();
        assert_eq!((&s.dir, s.mcp.as_str(), s.kind.as_str()), (&new, "board", "claude"));

        assert_eq!(
            run("grant", Some("scene"), Some("spacesheep"), None, None).unwrap(),
            "@scene's runs now get spacesheep, from their next wake, resuming where they were.\n"
        );
        run("grant", Some("scene"), Some("linear"), None, None).unwrap();
        run("grant", Some("scene"), Some("spacesheep"), None, None).unwrap();
        assert_eq!(load_wake(&path, &home).unwrap().agent("scene").unwrap().mcp_servers, ["linear", "spacesheep"]);
        assert_eq!(
            run("revoke", Some("scene"), Some("linear"), None, None).unwrap(),
            "@scene's runs no longer get linear, from their next wake, resuming where they were.\n"
        );
        assert_eq!(load_wake(&path, &home).unwrap().agent("scene").unwrap().mcp_servers, ["spacesheep"]);

        let err = |r: Result<String>| r.unwrap_err().to_string();
        assert_eq!(
            err(run("grant", Some("nobody"), Some("x"), None, None)),
            "@nobody isn't in the wake list: pointman node agents add nobody --dir <folder> first"
        );
        assert_eq!(
            err(run("revoke", Some("scene"), None, None, None)),
            "which server? e.g. pointman node agents revoke scene spacesheep"
        );
        assert_eq!(
            err(run("add", None, None, None, None)),
            "which agent? e.g. pointman node agents add scene --dir ~/Documents/youtube/scene"
        );
        assert!(err(run("add", Some("x"), None, None, None)).starts_with("--dir: the folder its sessions run in"));
        assert_eq!(
            err(run("add", Some("x"), None, Some(home.join("gone").to_str().unwrap()), None)),
            format!("{} isn't a folder", home.join("gone").display())
        );
        assert_eq!(
            run("remove", Some("scene"), None, None, None).unwrap(),
            "@scene no longer wakes by itself.\nThe Mac agent picks this up within a few seconds.\n"
        );
        let listed = run("list", None, None, None, None).unwrap();
        assert!(listed.contains("  @thumbs ") && !listed.contains("@scene"), "{listed}");
        assert!(listed.ends_with(&format!("config: {}\n", path.display())));
    }

    // launchd.py's `plist` and the helper's Info.plist, as plistlib writes them
    const JOB_PLIST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>DAILIES_ROOT</key>\n\t\t<string>/h/work &amp; &lt;stuff&gt;</string>\n\t\t<key>LANG</key>\n\t\t<string>en_US.UTF-8</string>\n\t\t<key>PATH</key>\n\t\t<string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>\n\t\t<key>PYTHONUNBUFFERED</key>\n\t\t<string>1</string>\n\t\t<key>PYTHONUTF8</key>\n\t\t<string>1</string>\n\t</dict>\n\t<key>KeepAlive</key>\n\t<true/>\n\t<key>Label</key>\n\t<string>ai.aurelio.messageboard.agent</string>\n\t<key>ProcessType</key>\n\t<string>Background</string>\n\t<key>ProgramArguments</key>\n\t<array>\n\t\t<string>/h/Applications/Dailies Agent.app/Contents/MacOS/DailiesAgent</string>\n\t\t<string>/h/.local/bin/pointman</string>\n\t\t<string>node</string>\n\t\t<string>run</string>\n\t\t<string>--takeover</string>\n\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n\t<key>StandardErrorPath</key>\n\t<string>/h/Library/Logs/message-board/agent.log</string>\n\t<key>StandardOutPath</key>\n\t<string>/h/Library/Logs/message-board/agent.log</string>\n\t<key>ThrottleInterval</key>\n\t<integer>10</integer>\n</dict>\n</plist>\n";
    const HELPER_PLIST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>CFBundleDisplayName</key>\n\t<string>Dailies Agent</string>\n\t<key>CFBundleExecutable</key>\n\t<string>DailiesAgent</string>\n\t<key>CFBundleIdentifier</key>\n\t<string>ai.aurelio.dailies.agent-helper</string>\n\t<key>CFBundleName</key>\n\t<string>Dailies Agent</string>\n\t<key>CFBundlePackageType</key>\n\t<string>APPL</string>\n\t<key>CFBundleShortVersionString</key>\n\t<string>1.0</string>\n\t<key>CFBundleVersion</key>\n\t<string>1</string>\n\t<key>LSBackgroundOnly</key>\n\t<true/>\n\t<key>LSUIElement</key>\n\t<true/>\n\t<key>NSDocumentsFolderUsageDescription</key>\n\t<string>Message Board publishes new work from ~/Documents/youtube for review.</string>\n</dict>\n</plist>\n";
    // config.py's write_template
    const AGENT_TOML_HEAD: &str = "# Message Board Mac agent: publishes new work under `root` to the board (the \"dailies\").\nserver = \"https://core.example\"\ntoken = \"mbn_t\"\nroot = \"/h/work\"\n\n# A file is published once its size and modified time have held still this long\n";
    const AGENT_TOML_TAIL: &str = "# Raw camera footage is long and heavy: smaller proxies.\n[[rules]]\nmatch = \"*/raw/*\"\nvideo = { height = 720, bitrate = \"2500k\" }\n\n# Stock library: uncomment so it never publishes, even in a synced folder.\n# [[rules]]\n# match = \"assets/*\"\n# skip = true\n";

    #[test]
    fn launchd_files_as_plistlib_writes_them() {
        let argv: Vec<String> = [
            "/h/Applications/Dailies Agent.app/Contents/MacOS/DailiesAgent",
            "/h/.local/bin/pointman",
            "node",
            "run",
            "--takeover",
        ]
        .map(String::from)
        .to_vec();
        let log = Path::new("/h/Library/Logs/message-board/agent.log");
        assert_eq!(
            job_plist(AGENT_LABEL, &argv, log, true, &[("DAILIES_ROOT", "/h/work & <stuff>".into())]),
            JOB_PLIST
        );
        assert_eq!(helper_info_plist(), HELPER_PLIST);
        let t = template("https://core.example", "mbn_t", Path::new("/h/work"));
        assert!(t.starts_with(AGENT_TOML_HEAD) && t.ends_with(AGENT_TOML_TAIL), "{t}");
        assert_eq!(t.len(), 1625);
    }

    fn no_devices() -> (impl FnMut() -> Option<Vec<Value>>, impl FnMut(&str) -> bool) {
        (|| Some(vec![]), |_: &str| panic!("nothing to pin"))
    }

    #[test]
    fn init_writes_agent_toml_and_installs_the_python_nodes_job() {
        let home = scratch("init");
        let p = places(&home, true);
        let work = home.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let python = home.join(".local/share/uv/tools/message-board/bin/pointman");
        std::fs::create_dir_all(python.parent().unwrap()).unwrap();
        std::fs::write(&python, "").unwrap();
        let (mut listed, mut pin) = no_devices();
        let mut m = Fake::default();
        let mut out = Vec::new();
        let a = Init {
            node: Some("render-2"),
            server: Some("https://core.example"),
            token: Some("mbn_t"),
            root: Some("~/work/"),
            force: false,
            no_service: false,
            trust_device: &[],
        };
        let trust = Trust { listed: &mut listed, pin: &mut pin };
        assert!(init(&a, &p, &mut m, &mut out, trust, Some(&python)).unwrap());

        // the name before the first table, as config.py's set_name puts it
        let toml = std::fs::read_to_string(&p.agent_toml).unwrap();
        let want = template("https://core.example", "mbn_t", &work).replacen(
            "\n[video]\n",
            "\n# this node, as `--node` names it\nname = \"render-2\"\n\n[video]\n",
            1,
        );
        assert_eq!(toml, want);
        assert_eq!(std::fs::metadata(&p.agent_toml).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(node_here(&p.agent_toml).unwrap(), "render-2");

        let app = home.join("Applications/Dailies Agent.app");
        let exe = app.join("Contents/MacOS/DailiesAgent");
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let target = "gui/501/ai.aurelio.messageboard.agent";
        let plist = home.join("Library/LaunchAgents/ai.aurelio.messageboard.agent.plist");
        let src = home.join("Applications/.dailies-agent-launcher.swift");
        assert_eq!(
            m.ran,
            [
                s(&["swiftc", "-O", "-o", exe.to_str().unwrap(), src.to_str().unwrap()]),
                s(&["codesign", "--force", "--sign", "-", "--identifier", HELPER_ID, app.to_str().unwrap()]),
                s(&["launchctl", "bootout", target]),
                s(&["launchctl", "print", target]),
                s(&["launchctl", "bootstrap", "gui/501", plist.to_str().unwrap()]),
            ]
        );
        assert!(!src.exists() && std::fs::read_to_string(app.join("Contents/Info.plist")).unwrap() == HELPER_PLIST);
        let job = std::fs::read_to_string(&plist).unwrap();
        let want = format!(
            "<array>\n\t\t<string>{}</string>\n\t\t<string>{}</string>\n\t\t<string>node</string>\n\t\t<string>run</string>\n\t\t<string>--takeover</string>\n\t</array>",
            exe.display(),
            python.display()
        );
        assert!(job.contains(&want) && job.contains(&format!("<string>{}</string>", work.display())), "{job}");
        assert!(job.contains("<key>ProcessType</key>\n\t<string>Standard</string>"), "{job}");
        let logs = home.join("Library/Logs/message-board");
        assert!(logs.is_dir());
        assert_eq!(
            text(out),
            format!(
                "wrote {}\nNo phone or Mac of yours has its app set up yet. Once one has: pointman allow --device \
                 <fingerprint> here (it's under Settings › This device)\nai.aurelio.messageboard.agent: started\nlogs: \
                 {}\n\nThe agent reads ~/Documents, so macOS may ask whether \"Dailies Agent\" can access it: allow \
                 it.\nIf the agent log shows 'Operation not permitted', add {} under\nSystem Settings > Privacy & \
                 Security > Full Disk Access, then: pointman node service install\n",
                p.agent_toml.display(),
                logs.display(),
                app.display()
            )
        );

        // again: one node per machine, and agent.toml is kept unless --force
        let mut m = Fake::default();
        let (mut listed, mut pin) = no_devices();
        let again = |node,
                     force,
                     m: &mut Fake,
                     listed: &mut dyn FnMut() -> Option<Vec<Value>>,
                     pin: &mut dyn FnMut(&str) -> bool| {
            let a = Init { node, force, no_service: true, ..Init { root: Some("~/work"), ..a } };
            init(&a, &p, m, &mut Vec::new(), Trust { listed, pin }, Some(&python)).map_err(|e| e.to_string())
        };
        assert_eq!(
            again(Some("mac"), false, &mut m, &mut listed, &mut pin).unwrap_err(),
            format!(
                "this machine already runs the node render-2 ({}). One node per machine for now; --force replaces it",
                p.agent_toml.display()
            )
        );
        assert_eq!(
            again(Some("render-2"), false, &mut m, &mut listed, &mut pin).unwrap_err(),
            format!("{} exists; pass --force to overwrite", p.agent_toml.display())
        );
        assert_eq!(
            again(Some("M4 Max"), true, &mut m, &mut listed, &mut pin).unwrap_err(),
            "a node's name is letters, digits, - and _ only, like mac or render-2: not 'M4 Max'"
        );
        // a server and a token, or nothing's written
        let mut no = |server, token| {
            let a = Init { server, token, force: true, no_service: true, ..Init { root: Some("~/work"), ..a } };
            init(&a, &p, &mut m, &mut Vec::new(), Trust { listed: &mut listed, pin: &mut pin }, Some(&python))
                .unwrap_err()
                .to_string()
        };
        let needs = "pointman init needs --server (your core's address) and --token (this node's token)";
        assert_eq!(no(None, Some("t")), needs);
        assert_eq!(no(Some("https://c"), Some("")), needs);
        assert_eq!(node_here(&p.agent_toml).unwrap(), "render-2");
        // again with --force and another name: one name, the new one
        assert!(again(Some("render-3"), true, &mut m, &mut listed, &mut pin).unwrap());
        let toml = std::fs::read_to_string(&p.agent_toml).unwrap();
        assert_eq!((node_here(&p.agent_toml).unwrap().as_str(), toml.matches("name =").count()), ("render-3", 1));
        set_name(&p.agent_toml, "render-4").unwrap();
        let toml = std::fs::read_to_string(&p.agent_toml).unwrap();
        assert_eq!((node_here(&p.agent_toml).unwrap().as_str(), toml.matches("name =").count()), ("render-4", 1));
        // --no-service only writes agent.toml (the helper's already built, so it's never built twice)
        assert!(again(None, true, &mut m, &mut listed, &mut pin).unwrap());
        assert!(m.ran.is_empty() && node_here(&p.agent_toml).unwrap() == config::short_hostname().unwrap());
    }

    #[test]
    fn init_asks_for_the_root_and_on_linux_prints_the_unit() {
        let home = scratch("init-linux");
        let p = places(&home, false);
        std::fs::create_dir_all(home.join("work")).unwrap();
        let (mut listed, mut pin) = no_devices();
        let a = Init {
            node: None,
            server: Some("https://core.example"),
            token: Some("t"),
            root: None,
            force: false,
            no_service: false,
            trust_device: &[],
        };
        // nobody at the terminal: a root is needed
        let mut m = Fake::default();
        let r = init(&a, &p, &mut m, &mut Vec::new(), Trust { listed: &mut listed, pin: &mut pin }, None);
        assert_eq!(
            r.unwrap_err().to_string(),
            "pass --root <folder>: the folder whose new work this machine publishes"
        );
        assert!(!p.agent_toml.exists());
        let mut m = Fake { tty: true, typed: vec!["  ~/gone ".into()], ..Default::default() };
        let r = init(&a, &p, &mut m, &mut Vec::new(), Trust { listed: &mut listed, pin: &mut pin }, None);
        assert_eq!(r.unwrap_err().to_string(), format!("no folder at {}", home.join("gone").display()));
        assert_eq!(m.asked, ["Which folder's work should this machine publish? "]);

        let mut m = Fake { tty: true, typed: vec!["~/work".into()], ..Default::default() };
        let mut out = Vec::new();
        let python = Path::new("/opt/pointman/bin/pointman");
        assert!(init(&a, &p, &mut m, &mut out, Trust { listed: &mut listed, pin: &mut pin }, Some(python)).unwrap());
        assert!(m.ran.is_empty());
        let out = text(out);
        assert!(out.ends_with(
            "On Linux the node runs as a systemd user unit, ~/.config/systemd/user/pointman-node.service:\n\n[Unit]\n\
             Description=Pointman node\n\n[Service]\nExecStart=/opt/pointman/bin/pointman run --takeover\n\
             Restart=always\n\n[Install]\nWantedBy=default.target\n\nthen: systemctl --user daemon-reload && \
             systemctl --user enable --now pointman-node\n"
        ));
        let mut m = Fake::default();
        let err = service("install", &p, &mut m, &mut Vec::new(), Some(python)).unwrap_err().to_string();
        assert!(err.starts_with("launchd is the Mac's. On Linux the node runs as a systemd user unit"), "{err}");
        assert!(m.ran.is_empty());
    }

    #[test]
    fn init_trusts_your_devices() {
        let home = scratch("trust");
        let allow = home.join("node-allow.toml");
        std::fs::write(
            &allow,
            "workspace = \"ws_1\"\n[[devices]]\nname = \"iPhone\"\nkey = \"k\"\nfingerprint = \"AAAA-BBBB-CCCC-DDDD\"\n",
        )
        .unwrap();
        let listed = || {
            Some(vec![
                json!({"fingerprint": "aaaa bbbb cccc dddd", "name": "iPhone", "key": "k"}),
                json!({"fingerprint": "1111-2222-3333-4444", "name": "Mac", "key": "k2"}),
                json!({"fingerprint": "5555-6666-7777-8888", "name": null, "key": "k3"}),
            ])
        };
        let pinned = std::cell::RefCell::new(Vec::<String>::new());
        let mut pin = |fp: &str| {
            pinned.borrow_mut().push(fp.to_string());
            !fp.starts_with('X')
        };
        // named: each is pinned without asking (all of them, even after one fails)
        let mut m = Fake::default();
        let named = ["XXXX".to_string(), "1111-2222-3333-4444".to_string()];
        let ok = trust_devices(&named, &allow, &mut m, &mut Vec::new(), Trust { listed: &mut || None, pin: &mut pin });
        assert!(!ok.unwrap());
        assert_eq!(*pinned.borrow(), named);
        pinned.borrow_mut().clear();
        // nobody at the terminal: the new ones, and the command
        let mut out = Vec::new();
        let mut l = listed;
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut l, pin: &mut pin }).unwrap());
        assert_eq!(
            text(out),
            "Your devices can open terminals here once this machine trusts them. Compare each fingerprint with \
             Settings › This device on it, then: pointman allow --device <fingerprint>\n  1111-2222-3333-4444  Mac\n  \
             5555-6666-7777-8888  \n"
        );
        // at a terminal: asked about each, pinned on a yes
        let mut m = Fake { tty: true, typed: vec!["Y".into(), "".into()], ..Default::default() };
        let mut out = Vec::new();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut l, pin: &mut pin }).unwrap());
        assert_eq!(
            m.asked,
            ["Trust Mac (1111-2222-3333-4444) here? [y/N] ", "Trust a device (5555-6666-7777-8888) here? [y/N] "]
        );
        assert_eq!(*pinned.borrow(), ["1111-2222-3333-4444"]);
        assert!(text(out).starts_with("Terminals from the apps open here only from devices this machine trusts."));
        // core didn't answer; nothing new
        let mut out = Vec::new();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut || None, pin: &mut pin }).unwrap());
        assert_eq!(
            text(out),
            "(core didn't list your devices: pointman allow --device <fingerprint> trusts one here later)\n"
        );
        let mut out = Vec::new();
        let mut one = || Some(vec![json!({"fingerprint": "AAAABBBBCCCCDDDD", "name": "iPhone"})]);
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut one, pin: &mut pin }).unwrap());
        assert!(out.is_empty());
    }

    #[test]
    fn the_service_is_removed() {
        let home = scratch("remove");
        let p = places(&home, true);
        let plist = home.join("Library/LaunchAgents/ai.aurelio.messageboard.agent.plist");
        std::fs::create_dir_all(plist.parent().unwrap()).unwrap();
        std::fs::write(&plist, "x").unwrap();
        // launchd takes a moment to let go of it
        let mut m = Fake::default();
        let mut out = Vec::new();
        service("remove", &p, &mut m, &mut out, None).unwrap();
        assert_eq!(text(out), "ai.aurelio.messageboard.agent: removed\n");
        assert!(!plist.exists());
        assert_eq!(m.ran.len(), 2);
        // and with no Python `pointman` outside ~/Documents, nothing's installed
        std::fs::create_dir_all(p.agent_toml.parent().unwrap()).unwrap();
        std::fs::write(&p.agent_toml, "root = \"/x\"\n").unwrap();
        let inside = home.join("Documents/message-board/.venv/bin/pointman");
        std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
        std::fs::write(&inside, "").unwrap();
        let err = service("install", &p, &mut m, &mut Vec::new(), Some(&inside)).unwrap_err().to_string();
        assert!(err.starts_with("launchd can't run mb from inside ~/Documents"), "{err}");
        assert_eq!(m.ran.len(), 2);
    }

    #[test]
    fn restart_restarts_each_node_service() {
        let home = scratch("restart");
        let mut p = places(&home, true);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // no job at all: the Python node's, so its own error says so
        let mut m = Fake::default();
        let mut out = Vec::new();
        restart(None, &p, &mut m, &mut out).unwrap();
        assert_eq!(m.ran, [s(&["launchctl", "kickstart", "-k", "gui/501/ai.aurelio.messageboard.agent"])]);
        assert_eq!(text(out), "The node is restarting: it's back in about 10 s, and woken runs carry on.\n");
        let agents = home.join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join("ai.aurelio.messageboard.node.plist"), "x").unwrap();
        let mut m = Fake::default();
        restart(None, &p, &mut m, &mut Vec::new()).unwrap();
        assert_eq!(m.ran, [s(&["launchctl", "kickstart", "-k", "gui/501/ai.aurelio.messageboard.node"])]);
        std::fs::write(agents.join("ai.aurelio.messageboard.agent.plist"), "x").unwrap();
        let mut m = Fake {
            fail: vec![("launchctl kickstart".into(), "Could not find service\n".into())],
            ..Default::default()
        };
        let err = restart(None, &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert_eq!(err, "pointman restart: Could not find service");
        assert_eq!(m.ran.len(), 1);

        p.mac = false;
        let mut m = Fake::default();
        restart(None, &p, &mut m, &mut Vec::new()).unwrap();
        assert_eq!(m.ran, [s(&["systemctl", "--user", "restart", "mb-agent"])]);
        let units = home.join(".config/systemd/user");
        std::fs::create_dir_all(&units).unwrap();
        std::fs::write(units.join("pointman-node.service"), "x").unwrap();
        std::fs::write(units.join("pointman-rust-node.service"), "x").unwrap();
        let mut m = Fake::default();
        restart(None, &p, &mut m, &mut Vec::new()).unwrap();
        assert_eq!(
            m.ran,
            [
                s(&["systemctl", "--user", "restart", "pointman-node"]),
                s(&["systemctl", "--user", "restart", "pointman-rust-node"])
            ]
        );
        // another node: not from here, yet
        std::fs::create_dir_all(p.agent_toml.parent().unwrap()).unwrap();
        std::fs::write(&p.agent_toml, "name = \"mac\"\n").unwrap();
        let mut m = Fake::default();
        let err = restart(Some("nixos"), &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert_eq!(err, "pointman restart --node nixos: this machine's node is mac, and restart can't reach another node from here yet");
        assert!(m.ran.is_empty());
        restart(Some("mac"), &p, &mut m, &mut Vec::new()).unwrap();
    }

    #[test]
    fn status_shows_this_node_unless_told_another() {
        let s = json!({
        "server": {"version": "0.1.0", "storage": "s3"},
        "counts": {"assets": 1, "versions": 2, "stored_bytes": 0, "open_notes": 0, "open_requests": 0},
        "agents": [
            {"name": "studio", "online": true, "last_seen": 990.0, "info": {}},
            {"name": "nixos", "online": false, "last_seen": 400.0, "info": {}}
        ]});
        let names = |lines: Vec<String>| {
            lines
                .iter()
                .filter(|l| l.starts_with("agent "))
                .map(|l| l[6..].split(':').next().unwrap().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(status_lines(&s, "https://b", "studio", None, 1000.0).unwrap()), ["studio"]);
        assert_eq!(names(status_lines(&s, "https://b", "studio", Some("nixos"), 1000.0).unwrap()), ["nixos"]);
        assert_eq!(names(status_lines(&s, "https://b", "studio", Some("all"), 1000.0).unwrap()), ["studio", "nixos"]);
        // this one hasn't reported under its name: every one
        assert_eq!(names(status_lines(&s, "https://b", "laptop", None, 1000.0).unwrap()), ["studio", "nixos"]);
        assert_eq!(
            status_lines(&s, "https://b", "studio", Some("render"), 1000.0).unwrap_err().to_string(),
            "core has no node called render (it knows studio, nixos)"
        );
        assert_eq!(
            status_lines(&s, "https://b", "studio", None, 1000.0).unwrap()[0],
            "server https://b  v0.1.0  storage=s3"
        );
    }

    #[test]
    fn spawn_asks_core_and_opens_what_runs_here() {
        let commands = std::cell::RefCell::new(Vec::<String>::new());
        let opened = std::cell::RefCell::new(Vec::<String>::new());
        let here_now = std::cell::Cell::new(false);
        let go = |a: Spawn, m: &mut Fake, reply: &dyn Fn(&str) -> Result<String>| {
            let on = || here_now.get();
            let mut run = |t: &str| {
                commands.borrow_mut().push(t.to_string());
                reply(t)
            };
            let mut open = |h: &str| {
                opened.borrow_mut().push(h.to_string());
                Ok(())
            };
            let mut out = Vec::new();
            let r = spawn(
                &a,
                SpawnWith { here: "studio", on_this_node: &on, run_command: &mut run, open: &mut open },
                m,
                &mut out,
            );
            r.map(|_| text(out)).map_err(|e| e.to_string())
        };
        let words = |v: &[&str]| v.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let spawning =
            |_: &str| Ok("Spawning **thumbs**: Codex CLI on studio, working in `~/agents/thumbs`".to_string());
        let mut m = Fake::default();
        let a = |rest: &'static [&str]| words(rest);
        let rest = a(&["Codex"]);
        let said = go(Spawn { name: "@Thumbs", rest: &rest, node: None, no_open: false }, &mut m, &spawning).unwrap();
        assert_eq!(said, "Spawning thumbs: Codex CLI on studio, working in `~/agents/thumbs`\n");
        // nobody at the terminal: it's not opened
        assert_eq!(*commands.borrow(), ["/spawn thumbs Codex studio"]);
        assert!(opened.borrow().is_empty() && m.slept.is_zero());

        // at a terminal, it's opened once this node has set it up
        let mut m = Fake { tty: true, ..Default::default() };
        here_now.set(false);
        let rest = a(&["~/x", "codex:o4-mini"]);
        let r = go(Spawn { name: "thumbs", rest: &rest, node: None, no_open: false }, &mut m, &|t| {
            here_now.set(true);
            spawning(t)
        });
        assert!(r.is_ok());
        assert_eq!(commands.borrow().last().unwrap(), "/spawn thumbs codex:o4-mini studio ~/x");
        assert_eq!(*opened.borrow(), ["thumbs"]);
        assert_eq!(m.slept, Duration::ZERO);
        // already here: it just opens; --no-open refuses
        let r = go(Spawn { name: "thumbs", rest: &[], node: None, no_open: false }, &mut m, &spawning);
        assert!(r.is_ok() && opened.borrow().len() == 2 && commands.borrow().len() == 2);
        let r = go(Spawn { name: "thumbs", rest: &[], node: Some("studio"), no_open: true }, &mut m, &spawning);
        assert_eq!(r.unwrap_err(), "@thumbs already runs on this node (studio)");
        // on another node: core's, and nothing opens here
        let rest = a(&["nixos"]);
        let mut m = Fake { tty: true, ..Default::default() };
        let r = go(Spawn { name: "docs", rest: &rest, node: None, no_open: false }, &mut m, &|_| {
            Ok("Spawning **docs**: Claude Code on nixos, …".into())
        });
        assert!(r.is_ok() && commands.borrow().last().unwrap() == "/spawn docs nixos" && opened.borrow().len() == 2);
        // core knows this machine by another name: it picks
        here_now.set(false);
        let r = go(Spawn { name: "docs", rest: &[], node: None, no_open: true }, &mut m, &|t| {
            if t.contains("studio") {
                Err(anyhow!("POST /v1/workspaces/ws_1/commands/run: 400 no machine called 'studio'"))
            } else {
                Ok("Spawning docs: Claude Code on mac".into())
            }
        });
        assert_eq!(r.unwrap(), "Spawning docs: Claude Code on mac\n");
        assert_eq!(commands.borrow()[commands.borrow().len() - 2..], ["/spawn docs studio", "/spawn docs"]);
        let r = go(Spawn { name: "more", rest: &a(&["nixos"]), node: None, no_open: false }, &mut m, &|_| {
            Err(anyhow!("no machine called 'nixos'"))
        });
        assert_eq!(r.unwrap_err(), "no machine called 'nixos'");
        let r = go(Spawn { name: "x", rest: &a(&["a", "b"]), node: None, no_open: false }, &mut m, &spawning);
        assert_eq!(r.unwrap_err(), "pointman spawn <name> [claude|codex|gemini] [node] [~/folder]");
        // set up too slowly: it says how to open it later
        let mut m = Fake { tty: true, ..Default::default() };
        let r = go(Spawn { name: "slow", rest: &[], node: None, no_open: false }, &mut m, &|_| {
            Ok("Spawning slow: Claude Code on studio, …".into())
        });
        assert!(r
            .unwrap()
            .ends_with("This node hasn't set @slow up yet: `pointman spawn slow` opens it once it has.\n"));
        assert_eq!(m.slept, Duration::from_secs(90));
    }

    #[test]
    fn an_agent_opens_here_through_the_node() {
        let home = scratch("open");
        let folder = home.join("scene-project");
        std::fs::create_dir_all(&folder).unwrap();
        let ext = home.join("ext");
        let k = ext.join("karpathy/0.1.0");
        std::fs::create_dir_all(&k).unwrap();
        std::fs::write(
            k.join("extension.toml"),
            "[extension]\nid = \"karpathy\"\nname = \"Karpathy rules\"\nversion = \"0.1.0\"\n\n[behavior]\nskill = \"SKILL.md\"\n",
        )
        .unwrap();
        std::fs::write(k.join("SKILL.md"), "---\nname: mb-karpathy\n---\n\n# How to work\n\n1. **Read.**\n").unwrap();
        let claude_json = home.join(".claude.json");
        std::fs::write(
            &claude_json,
            json!({"mcpServers": {"message-board": {"type": "http", "url": "https://b/mcp",
                                                    "headers": {"Authorization": "Bearer scene-token"}},
                                  "spacesheep": {"type": "http", "url": "https://s/mcp"}}})
            .to_string(),
        )
        .unwrap();
        let wake = format!(
            "claude = \"/opt/homebrew/bin/claude\"\n[[agents]]\nhandle = \"scene\"\ndir = \"{}\"\nmodel = \"opus\"\n\
             behaviors = [\"karpathy\", \"careful\"]\nmcp_servers = [\"spacesheep\"]\n",
            folder.display()
        );
        let cfg = WakeConfig::parse(&wake, "claude", &home).unwrap();
        let mcp_dir = home.join("wake-mcp");
        let allowed = vec!["karpathy".to_string()];
        let files = OpenFiles { claude_json: &claude_json, mcp_dir: &mcp_dir, extensions_dir: &ext, allowed: &allowed };
        let relays =
            Relays { node: None, socket: home.join("node.sock"), socket_up: false, python: "/py/pointman".into() };
        let o = open_command("scene", "studio", None, &cfg, Path::new("/w/wake.toml"), &files, &relays).unwrap();
        assert_eq!((&o.folder, o.missing.as_slice()), (&folder, &["careful".to_string()][..]));
        let argv = &o.argv;
        assert_eq!(argv[..3], ["/opt/homebrew/bin/claude", "--name", "@scene"]);
        let at = |flag: &str| argv.iter().position(|a| a == flag).unwrap();
        let tools = &argv[at("--allowedTools") + 1..at("--mcp-config")];
        assert_eq!(tools[..3], ["mcp__message-board", "mcp__pointman", "Bash(pointman post:*)"]);
        let session = &argv[at("--session-id") + 1];
        assert!(wakes::valid_uuid(session));
        let guidance = &argv[at("--append-system-prompt") + 1];
        assert!(guidance.starts_with("# How to work") && !guidance.contains("mb-karpathy"));
        assert_eq!(argv[argv.len() - 2..], ["--model", "opus"]);
        let mcp = PathBuf::from(&argv[at("--mcp-config") + 1]);
        assert_eq!(mcp, mcp_dir.join(format!("scene-open-{}.json", &session[..8])));
        assert_eq!(std::fs::metadata(&mcp).unwrap().permissions().mode() & 0o777, 0o600);
        let config: Value = serde_json::from_str(&std::fs::read_to_string(&mcp).unwrap()).unwrap();
        // the board as @scene through this machine's `pointman mcp`, bound to this session; its granted server
        assert_eq!(
            config["mcpServers"]["pointman"],
            json!({"type": "stdio", "command": "/py/pointman", "args": ["mcp"],
                   "env": {"MB_BOARD_URL": "https://b", "MB_BOARD_TOKEN": "scene-token", "MB_SESSION": session, "MB_MACHINE": "studio"}})
        );
        assert_eq!(config["mcpServers"]["spacesheep"]["url"], "https://s/mcp");
        let settings: Value = serde_json::from_str(&argv[at("--settings") + 1]).unwrap();
        assert!(settings["allowedMcpServers"].as_array().unwrap().contains(&json!({"serverName": "pointman"})));
        assert!(settings.get("deniedMcpServers").is_none());
        assert!(std::fs::read_dir(&folder).unwrap().next().is_none()); // nothing written in the folder

        // through the Rust node, where it runs and wake.toml says so; core's list of behaviours wins
        let mut cfg = cfg;
        cfg.board_mcp = "node".into();
        let relays = Relays { node: Some("/bin/pointman-node".into()), socket_up: true, ..relays };
        let o = open_command("scene", "studio", Some(&[]), &cfg, Path::new("/w/wake.toml"), &files, &relays).unwrap();
        assert!(!o.argv.contains(&"--append-system-prompt".to_string()));
        let mcp = &o.argv[o.argv.iter().position(|a| a == "--mcp-config").unwrap() + 1];
        let config: Value = serde_json::from_str(&std::fs::read_to_string(mcp).unwrap()).unwrap();
        assert_eq!(config["mcpServers"]["pointman"]["command"], "/bin/pointman-node");
        assert_eq!(config["mcpServers"]["pointman"]["env"]["MB_TOKEN"], "scene-token");

        let err = open_command("nobody", "studio", None, &cfg, Path::new("/w/wake.toml"), &files, &relays).unwrap_err();
        assert_eq!(err.to_string(), "no agent @nobody on this machine (its wake.toml: /w/wake.toml)");
    }

    #[test]
    fn old_names_and_the_python_nodes_run() {
        let here = || Ok("mac".to_string());
        let go = |v: &[&str]| -> Result<Argv> {
            let args = std::iter::once("pointman").chain(v.iter().copied()).map(OsString::from).collect();
            argv(args, &here, &mut Vec::new())
        };
        let rust = |v: &[&str]| match go(v).unwrap() {
            Argv::Rust(a) => a.iter().skip(1).map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            Argv::Python(a) => panic!("went to Python: {a:?}"),
        };
        let python = |v: &[&str]| match go(v).unwrap() {
            Argv::Python(a) => a,
            Argv::Rust(a) => panic!("stayed here: {a:?}"),
        };
        assert_eq!(rust(&["node", "setup", "--force"]), ["init", "--no-service", "--force"]);
        assert_eq!(rust(&["agent", "init"]), ["init", "--no-service"]);
        assert_eq!(rust(&["node", "open", "scene"]), ["spawn", "scene"]);
        assert_eq!(rust(&["node", "agents", "list"]), ["agents", "list"]);
        assert_eq!(rust(&["node", "status", "--node", "all"]), ["status", "--node", "all"]);
        assert_eq!(rust(&["wake", "list"]), ["wake", "list"]);
        assert_eq!(rust(&["node", "service", "remove"]), ["node", "service", "remove"]);
        assert_eq!(python(&["node", "service", "install", "--server"]), ["node", "service", "install", "--server"]);
        // the Python node, as its launchd job runs it (`pointman node run --takeover`)
        assert_eq!(python(&["node", "run", "--takeover"]), ["run", "--takeover"]);
        assert_eq!(python(&["run", "--once", "-v"]), ["run", "--once", "-v"]);
        assert_eq!(python(&["run", "--since=2d"]), ["run", "--since=2d"]);
        // the Rust node: --node only this machine's
        assert_eq!(rust(&["run", "--kinds", "node_ping"]), ["run", "--kinds", "node_ping"]);
        assert_eq!(rust(&["run", "--node", "mac", "--reports"]), ["run", "--reports"]);
        assert_eq!(rust(&["node", "run", "--node=mac"]), ["run"]);
        assert_eq!(
            go(&["run", "--node", "nixos"]).err().unwrap().to_string(),
            "pointman run --node nixos: this machine's node is mac, and run can't reach another node from here yet"
        );
        assert_eq!(rust(&["agent", "run"]), ["agent", "run"]); // the Python node by its old name: passed through
        assert_eq!(rust(&["post", "#general", "hi"]), ["post", "#general", "hi"]);
    }
}
