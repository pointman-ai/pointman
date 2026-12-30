//! `pointman`'s setup and session verbs (P2 of docs/dev/rust-cli-switch.md, MB-331; James, thread 4555
//! [4734]: all of `pointman` in Rust): `init`, `node service install|remove`, `agents`, `spawn`, `despawn`,
//! `status`, `restart` and `run`, with the Python CLI's arguments, help and printed lines (cli.py's
//! cmd_init, cmd_wake, cmd_spawn, cmd_status, …, and agent/wake.py's wake.toml). The service `init` and
//! `node service install` set up is the Rust node's, as node/packaging's installers write it with
//! `--alone`.
//!
//! What these do to the machine beyond their own files (launchctl, systemctl, scutil, loginctl, a
//! question at the terminal, a wait) goes through [`Machine`], so tests fake every one: a test once
//! moved the Mac's running node onto a worktree (tests/conftest.py).

use std::ffi::OsString;
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};

use super::api::{self, Core};
use super::nodes::Pick;
use crate::harnessspec::DEFAULT;
use crate::{behaviors, config, connectors, profiles, wakes};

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
    /// Whether `url` answers 200 within 2 s.
    fn answers(&mut self, url: &str) -> bool {
        crate::fetch::get(url, Duration::from_secs(2)).is_ok()
    }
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
    /// This machine's config folder (`~/.config/pointman`): `pointman open`'s MCP configs go in it
    pub config_dir: PathBuf,
    pub agent_toml: PathBuf,
    pub wake_toml: PathBuf,
    pub allow_file: PathBuf,
    /// launchd's (a Mac), else systemd's
    pub mac: bool,
    pub uid: u32,
    /// where the node's own uv comes from (uv.rs): this machine's pin, or a test's stand-in
    pub uv: Result<crate::uv::Source, String>,
}

impl Places {
    #[cfg(unix)]
    pub fn here() -> Places {
        Places {
            home: config::home(),
            config_dir: config::config_dir(),
            agent_toml: config::default_config_path(),
            wake_toml: wake_path(),
            allow_file: wakes::default_allow_file(),
            mac: cfg!(target_os = "macos"),
            // SAFETY: getuid has no preconditions and can't fail
            uid: unsafe { libc::getuid() },
            uv: crate::uv::Source::here(),
        }
    }

    /// Windows: no user id (launchd's `gui/<uid>` is a Mac's).
    #[cfg(windows)]
    pub fn here() -> Places {
        Places {
            home: config::home(),
            config_dir: config::config_dir(),
            agent_toml: config::default_config_path(),
            wake_toml: wake_path(),
            allow_file: wakes::default_allow_file(),
            mac: false,
            uid: 0,
            uv: crate::uv::Source::here(),
        }
    }
}

/// `$POINTMAN_WAKE_CONFIG` (or `MB_`), else wake.toml in this machine's config folder (`~/.config/pointman`).
pub fn wake_path() -> PathBuf {
    match config::env("WAKE_CONFIG") {
        Some(p) => config::expand(Path::new(&p)),
        None => config::config_dir().join("wake.toml"),
    }
}

// ------------------------------------------------------------------------------- run --node

/// Before clap reads the command line: `run --node` must name this machine's node (`here` says which that
/// is), and goes on as `run`. Nothing else is rewritten: every command has one name (James, thread 868
/// [5730]).
pub fn argv(mut args: Vec<OsString>, here: &dyn Fn() -> Result<String>) -> Result<Vec<OsString>> {
    let word = |args: &[OsString], i: usize| args.get(i).and_then(|a| a.to_str()).map(str::to_string);
    if word(&args, 1).as_deref() != Some("run") {
        return Ok(args);
    }
    let rest: Vec<String> = lossy(&args[2..]);
    // `run --node X`: this machine's node only, so far (cli.py's here_only)
    let at = rest.iter().position(|a| a == "--node" || a.starts_with("--node="));
    if let Some(i) = at {
        let (node, n) = match rest[i].strip_prefix("--node=") {
            Some(v) => (v.to_string(), 1),
            None => (rest.get(i + 1).cloned().unwrap_or_default(), 2),
        };
        if !node.is_empty() {
            here_only(&here()?, &node, "run --node")?;
        }
        args.drain(2 + i..(2 + i + n).min(args.len()));
    }
    Ok(args)
}

fn lossy(args: &[OsString]) -> Vec<String> {
    args.iter().map(|a| a.to_string_lossy().into_owned()).collect()
}

/// A node named on a command that can only act on this machine's node so far (`what`: the command and its flag).
fn here_only(here: &str, node: &str, what: &str) -> Result<()> {
    if node != here {
        let command = what.split(' ').next().unwrap_or(what);
        bail!(
            "pointman {what} {node}: this machine's node is {here}, and {command} can't reach another node from \
             here yet"
        );
    }
    Ok(())
}

// ------------------------------------------------------------------------------- agent.toml

/// The keys of agent.toml these verbs read (config.py's).
#[derive(serde::Deserialize, Default)]
pub(super) struct AgentToml {
    pub(super) name: Option<String>,
    extensions_dir: Option<String>,
    pub(super) server: Option<String>,
}

pub(super) fn agent_toml(path: &Path) -> Result<AgentToml> {
    let text = std::fs::read_to_string(path).map_err(|_| {
        anyhow!("No agent config at {}. Run `pointman init`, or `pointman up` for a board on this machine.", path.display())
    })?;
    toml::from_str(&text).with_context(|| format!("reading {}", path.display()))
}

/// This machine's node, as `--nodes` names it: agent.toml's `name`, else the computer's name.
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

/// A node's name: letters, digits, - and _ (James, thread 2255 [3306]), so `--nodes` never needs quotes.
/// `all` is taken: `--nodes all` is every node (James, thread 6914 [9881]).
pub(super) fn node_name(name: &str) -> Result<String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("a node's name is letters, digits, - and _ only, like mac or render-2: not {}", py_repr(name));
    }
    if name.eq_ignore_ascii_case(super::nodes::ALL) {
        bail!("a node can't be called {name}: --nodes all means every node");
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

/// `init --token -`: the token as the first line on stdin, where `ps` can't show it (platformer, thread 9927
/// [11833]: the Pointman app passes it there).
pub fn token_from(input: &mut dyn std::io::BufRead) -> Result<String> {
    let mut line = String::new();
    input.read_line(&mut line).context("reading the token from stdin")?;
    let token = line.trim();
    if token.is_empty() {
        bail!("--token -: no token on stdin");
    }
    Ok(token.to_string())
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
    /// A board on your Wi-Fi's key (`pointman join`), kept beside `server` ([`crate::pinned`]).
    pub pin: Option<&'a str>,
}

/// Where `init` asks core and the node: the owners' devices core lists for this machine (None when it
/// can't), and the pin, which prints what it did and says whether it pinned one.
pub struct Trust<'a> {
    pub listed: &'a mut dyn FnMut() -> Option<Vec<Value>>,
    pub pin: &'a mut dyn FnMut(&str) -> bool,
}

/// `pointman init [--node NAME]` (cmd_init): a new node here. Writes agent.toml (with its name), trusts
/// your devices (MB-324), fetches the node's own uv (uv.rs; the node tries again at its start when it couldn't),
/// then sets up the Rust node as its background service ([`service_install`]), so it starts at login and again
/// if it stops. One node per machine for now. False when a device named with `--trust-device` wasn't trusted
/// (then it stops there, and exits 1).
pub fn init(a: &Init, p: &Places, m: &mut dyn Machine, out: &mut dyn Write, trust: Trust) -> Result<bool> {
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
        bail!("pointman init needs --server (your core's address) and --token (this node's token). For a board on \
             this machine, run the install line or `pointman up` again: it sets the node up itself")
    };
    if p.agent_toml.exists() && !a.force {
        bail!("{} exists; pass --force to overwrite", p.agent_toml.display());
    }
    let root = publish_root(a.root, &p.home, m)?;
    write_template(&p.agent_toml, server, token, a.pin, &root)?;
    writeln!(out, "wrote {}", p.agent_toml.display())?;
    // a folder macOS guards asks the screen once (MB-612; James, thread 1018 [18726]): said now, while someone's here
    if let Some(guarded) = crate::guarded::guarded_folder(&root, &p.home) {
        writeln!(
            out,
            "note: {} is in {guarded}, which macOS guards. The first time pointman-node reads it, macOS asks on this \
             Mac's screen: answer Allow once (a signed node keeps it across upgrades), or turn on pointman-node's \
             switch in System Settings › Privacy & Security › Files & Folders. Until then the node leaves it out and \
             says so on Needs you.",
            root.display()
        )?;
    }
    if let Some(name) = &name {
        set_name(&p.agent_toml, name)?;
    }
    if !trust_devices(a.trust_device, &p.allow_file, m, out, trust)? {
        return Ok(false);
    }
    let exe = std::env::current_exe().ok();
    writeln!(out, "{}", crate::uv::place(&p.uv, &p.home, exe.as_deref()).unwrap_or_else(|line| line))?;
    if !a.no_service {
        service_install(p, m, out)?;
    }
    #[cfg(unix)]
    let sudo = super::approve::system_sudo(&super::approve::SUDO);
    #[cfg(windows)]
    let sudo = Err(crate::compat::not_yet("this machine's own key").to_string());
    machine_key(&std::env::current_exe()?, sudo, m, out)?;
    Ok(true)
}

/// agent.toml's `root`, the folder whose new work this machine publishes: asked for, never assumed.
pub(super) fn publish_root(root: Option<&str>, home: &Path, m: &mut dyn Machine) -> Result<PathBuf> {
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

/// config.py's TEMPLATE, as `write_template` fills it in: what the node and `pointman push` read. The
/// dailies' settings went with the dailies to their extension (`[extension_settings.dailies]`).
fn template(server: &str, token: &str, pin: Option<&str>, root: &Path) -> String {
    // a board on your Wi-Fi (`pointman join`): the one key its core is trusted by
    let pin = pin.map(|p| format!("pin = \"{p}\"\n")).unwrap_or_default();
    format!(
        r#"# This machine's node: core's address, its token, and the folder `pointman push` publishes from.
server = "{server}"
token = "{token}"
{pin}root = "{root}"

# Folder or file names to skip anywhere in the tree (shell-style patterns).
extra_ignore = []

# Video proxies: the short side is scaled down to `height`; HEVC via VideoToolbox.
[video]
height = 1080
bitrate = "4M"

# Raw camera footage is long and heavy: smaller proxies.
[[rules]]
match = "*/raw/*"
video = {{ height = 720, bitrate = "2500k" }}
"#,
        root = root.display(),
    )
}

/// Owner-only (it holds the machine's token).
#[cfg(unix)]
fn write_template(path: &Path, server: &str, token: &str, pin: Option<&str>, root: &Path) -> Result<()> {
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
    f.write_all(template(server, token, pin, root).as_bytes())?;
    Ok(())
}

/// Windows: agent.toml holds the machine's token, owner-only, which isn't there yet (MB-361).
#[cfg(windows)]
fn write_template(path: &Path, _server: &str, _token: &str, _pin: Option<&str>, _root: &Path) -> Result<()> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())).into())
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
    lines.splice(at..at, ["# this node, as `--nodes` names it\n", line.as_str(), "\n"]);
    std::fs::write(path, lines.concat()).with_context(|| format!("writing {}", path.display()))
}

/// `pointman init`'s devices (MB-324; James, 1018 [8579], [8580], [8605]): your devices are one network, and a
/// machine trusts it through the one device it pins itself, your network's first device, so core can't add
/// one. Core lists the workspace owners' devices; init asks once to compare the first device's fingerprint
/// with Settings › This device on it, and pins it on a yes. While which is the first device isn't settled (no
/// device that's in without a join is pinned on every machine, or several are: shipwright, 8284 [8667]), it
/// says so and offers them in turn, never picking one itself. With none in yet, the devices are offered in
/// turn, and the one pinned becomes the first device. `--trust-device FP` names it without asking. False when
/// one named wasn't pinned.
fn trust_devices(
    named: &[String],
    allow_file: &Path,
    m: &mut dyn Machine,
    out: &mut dyn Write,
    trust: Trust,
) -> Result<bool> {
    use super::devices::{fingerprint_of, first_device, unsettled, First};
    if !named.is_empty() {
        // every one, even after one fails
        let pinned: Vec<bool> = named.iter().map(|fp| (trust.pin)(fp)).collect();
        return Ok(pinned.iter().all(|ok| *ok));
    }
    let Some(listed) = (trust.listed)() else {
        writeln!(
            out,
            "(core didn't list your devices: nothing from them opens here until init pins your first device)"
        )?;
        return Ok(true);
    };
    let pinned: Vec<String> = wakes::Allow::load(allow_file)
        .map(|a| a.devices.iter().map(|d| crate::signed::normalize(&d.fingerprint)).collect())
        .unwrap_or_default();
    let named_fp = |d: &Value| {
        let name = d["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("a device").to_string();
        fingerprint_of(d).map(|fp| (fp, name))
    };
    let (offered, intro, none) = match first_device(&listed) {
        First::Is(first) => {
            let Some((fp, name)) = named_fp(first) else { return Ok(true) };
            if pinned.contains(&fp) {
                return Ok(true);
            }
            if !m.tty() {
                writeln!(
                    out,
                    "Your devices work here once this machine trusts your network's first device, {name} ({fp}). \
                     Compare its fingerprint with Settings › This device on it, then: pointman init --trust-device \
                     {fp}"
                )?;
                return Ok(true);
            }
            writeln!(
                out,
                "Your devices work here once this machine trusts your network's first device. Compare this \
                 fingerprint with Settings › This device on {name}."
            )?;
            out.flush()?;
            let said = m.ask(&format!("Trust {name} ({fp}) here? [y/N] ")).unwrap_or_default();
            if !(matches!(said.trim().to_lowercase().as_str(), "y" | "yes") && (trust.pin)(&fp)) {
                writeln!(out, "Not pinned: nothing from your devices opens here until init pins {name}")?;
            }
            return Ok(true);
        }
        First::Unsettled { unjoined, everywhere } => {
            let candidates: Vec<(String, String)> = if everywhere.is_empty() { &unjoined } else { &everywhere }
                .iter()
                .filter_map(|d| named_fp(d))
                .collect();
            if candidates.iter().any(|(fp, _)| pinned.contains(fp)) {
                return Ok(true);
            }
            let intro = format!(
                "{}. Pin the one that is: compare its fingerprint with Settings › This device on it.",
                unsettled(&everywhere)
            );
            (candidates, intro, "None pinned: nothing from your devices opens here until init pins your first device")
        }
        First::NoneIn => {
            if !pinned.is_empty() {
                return Ok(true); // core hears of it in this node's next heartbeat
            }
            let devices: Vec<(String, String)> = listed.iter().filter_map(named_fp).collect();
            if devices.is_empty() {
                writeln!(
                    out,
                    "No phone or Mac of yours has its app set up yet. Once one has, pointman init --trust-device \
                     <fingerprint> pins it here (it's under Settings › This device)"
                )?;
                return Ok(true);
            }
            let intro = "None of your devices is in yet: the one you trust here becomes your network's first device, \
                         and the rest join from it. Compare the fingerprint with Settings › This device on that phone \
                         or Mac."
                .to_string();
            (devices, intro, "None pinned: nothing from your devices opens here until init pins one")
        }
    };
    if !m.tty() {
        writeln!(out, "{intro} Then: pointman init --trust-device <fingerprint>")?;
        for (fp, name) in &offered {
            writeln!(out, "  {fp}  {name}")?;
        }
        return Ok(true);
    }
    writeln!(out, "{intro}")?;
    out.flush()?;
    for (fp, name) in &offered {
        let said = m.ask(&format!("Trust {name} ({fp}) here? [y/N] ")).unwrap_or_default();
        if matches!(said.trim().to_lowercase().as_str(), "y" | "yes") && (trust.pin)(fp) {
            writeln!(
                out,
                "{name} is your network's first device: your others join from it (Settings › Devices › Let in)"
            )?;
            return Ok(true);
        }
    }
    writeln!(out, "{none}")?;
    Ok(true)
}

/// `pointman init`'s machine key (thread 8284 [8625]): `sudo pointman machine key` makes it, root's alone, and
/// registers it, to be let in like a device. sudo asks at the terminal; with nobody there, init says to run it.
/// `sudo` is one of root's at a fixed place ([`super::approve::SUDO`]), never PATH's: an agent running as you can
/// put a `sudo` of its own earlier there, and be handed your password. With none, init says to run it yourself.
fn machine_key(exe: &Path, sudo: Result<PathBuf, String>, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    let hint = super::sudo_line(Some(exe), std::env::var_os("HOME").map(PathBuf::from).as_deref(), "machine key");
    if !m.tty() {
        writeln!(out, "Then make this machine's key, to be let in like a device: {hint}")?;
        return Ok(());
    }
    let sudo = match sudo {
        Ok(sudo) => sudo,
        Err(why) => {
            writeln!(out, "Not making this machine's key here ({why}): run {hint} yourself")?;
            return Ok(());
        }
    };
    writeln!(out, "This machine's own key is root's: sudo asks for your password to make it.")?;
    out.flush()?;
    let argv: Vec<String> = vec![sudo.display().to_string(), exe.display().to_string(), "machine".into(), "key".into()];
    match m.run(&argv) {
        Ok(r) if r.ok => write!(out, "{}", r.stdout)?,
        Ok(r) => writeln!(out, "{hint} didn't: {} (run it yourself later)", r.stderr.trim())?,
        Err(e) => writeln!(out, "{hint} didn't start: {e} (run it yourself later)")?,
    }
    Ok(())
}

// ------------------------------------------------------------------------------- the background service

/// The Rust node's launchd job, and its systemd user unit off a Mac (node/packaging's installers').
pub(crate) const RUST_LABEL: &str = "ai.aurelio.messageboard.node";
pub(crate) const RUST_UNIT: &str = "pointman-rust-node";
/// The Pointman app's own node (James, thread 9927 [11581]): the app registers it with SMAppService from
/// Pointman.app/Contents/Library/LaunchAgents (macos/Node), so it's one Login Items switch, running the node
/// inside the app with `run --from-app`.
pub(crate) const APP_LABEL: &str = "ai.aurelio.pointman.node";

/// The jobs the Rust node takes when it runs the machine alone (install-macos.sh --alone's kinds, MB-283):
/// the vault's, wakes, terminals and agents' questions, devices and permissions, then spawning agents,
/// health checks and extension installs from the apps. `--kinds all` is these, so a build with a new kind
/// takes it once it runs, with no service file to change (thread 6653 [7761]).
pub(crate) const NODE_KINDS: [&str; 31] = [
    "node_ping",
    "secret_read",
    "secret_save",
    "secret_reseal",
    // a secret shown on a person's device (thread 7431 [13773])
    "secret.reveal",
    "agent.wake",
    "agent.prompt",
    "agent.stop",
    "agent.run",
    "terminal.open",
    "terminal.drive",
    "session.answer",
    "permission.add",
    "permission.list",
    "spawn",
    "despawn",
    "rename_agent",
    // no job: it tells core this node runs agent profiles (AP1, MB-399)
    "agent.profile",
    "health.check",
    "health.fix",
    "extension.install",
    "extension.remove",
    "agents.register",
    "agents.move",
    "mcp.changed",
    // deliveries: files node to node (docs/dev/deliveries.md)
    "file.offer",
    "file.fetch",
    "file.upload",
    // no job: it tells core this node runs relayed agents' sessions for calls hosted elsewhere (callrelay.rs, VOICE-27)
    "call.relay",
    // a workflow's `run` step, a script run as its robot (workflow_run.rs, FLOW-37)
    "workflow.run",
    // node.toml changed from the apps (nodesettings.rs, MB-782)
    "node.settings.update",
];

/// `--kinds` as given, with `all` as every kind this build takes ([`NODE_KINDS`]).
pub fn expand_kinds(kinds: Vec<String>) -> Vec<String> {
    kinds
        .into_iter()
        .flat_map(|k| if k.trim() == "all" { NODE_KINDS.map(String::from).to_vec() } else { vec![k] })
        .collect()
}

pub(super) fn launch_agents(p: &Places) -> PathBuf {
    p.home.join("Library/LaunchAgents")
}

pub(super) fn systemd_units(p: &Places) -> PathBuf {
    p.home.join(".config/systemd/user")
}

/// The Rust node, where `pointman upgrade` puts it (core's build for this machine).
pub(super) fn node_bin(p: &Places) -> PathBuf {
    p.home.join(".local/bin/pointman-node")
}

fn node_log(p: &Places) -> PathBuf {
    p.home.join("Library/Logs/message-board-node.log")
}

/// What the service runs after the node's program: every kind this build takes (`all`), the machine's
/// reports (heartbeat, sessions, metrics) and every extension.
fn node_args(name: &str) -> Vec<String> {
    let args = ["run", "--name", name, "--kinds", "all", "--reports", "--extensions"];
    args.map(String::from).to_vec()
}

/// The name the service runs it under, as the installers name it: the computer's, then `-rust` (on a Mac,
/// its LocalHostName).
fn service_node_name(p: &Places, m: &mut dyn Machine) -> String {
    let local = p.mac.then(|| m.run(&strings(&[&"scutil", &"--get", &"LocalHostName"])).ok()).flatten();
    let host = local.filter(|r| r.ok).map(|r| r.stdout.trim().to_string()).filter(|h| !h.is_empty());
    format!("{}-rust", host.or_else(config::short_hostname).unwrap_or_default())
}

/// A property list's values, written as plistlib writes them (keys sorted, tabs).
pub(super) enum Plist {
    Str(String),
    Bool(bool),
    Int(i64),
    Array(Vec<Plist>),
    Dict(Vec<(String, Plist)>),
}

pub(super) fn plist_xml(top: Plist) -> String {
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

/// install-macos.sh --alone's job: the node at login and again whenever it stops, logging to
/// ~/Library/Logs/message-board-node.log.
fn node_plist(p: &Places, name: &str) -> String {
    let s = |v: String| Plist::Str(v);
    let program = std::iter::once(node_bin(p).to_string_lossy().into_owned()).chain(node_args(name));
    // the node's own PATH, which its agents' sessions start from: claude, pointman and pointman-node must be on it
    let path =
        format!("{}/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin", p.home.display());
    let log = node_log(p).to_string_lossy().into_owned();
    plist_xml(Plist::Dict(vec![
        ("Label".into(), s(RUST_LABEL.into())),
        ("ProgramArguments".into(), Plist::Array(program.map(s).collect())),
        (
            "EnvironmentVariables".into(),
            Plist::Dict(vec![("MB_NODE_LOG".into(), s("info".into())), ("PATH".into(), s(path))]),
        ),
        // without it macOS runs the node as a daemon, and everything under it (agents, builds, calls) waits for CPU
        // while cores sit idle (VOICE-54)
        ("ProcessType".into(), s("Interactive".into())),
        ("RunAtLoad".into(), Plist::Bool(true)),
        ("KeepAlive".into(), Plist::Bool(true)),
        ("ThrottleInterval".into(), Plist::Int(5)),
        ("StandardErrorPath".into(), s(log.clone())),
        ("StandardOutPath".into(), s(log)),
    ]))
}

/// install-linux.sh --alone's unit. systemd's own PATH is bare: this one has the node's commands, and
/// NixOS's profiles before the usual places.
fn systemd_unit(name: &str) -> String {
    format!(
        "[Unit]\nDescription=Pointman node (Rust): one stream to core, terminals from the apps, resident \
         sessions\nAfter=network-online.target\n\n[Service]\nExecStart=%h/.local/bin/pointman-node {}\n\
         Environment=MB_NODE_LOG=info\nEnvironment=PATH=%h/.local/bin:/etc/profiles/per-user/%u/bin:\
         /run/current-system/sw/bin:/usr/local/bin:/usr/bin:/bin\nRestart=always\nRestartSec=5\n# only the \
         node: its sessions' keepers (resident sessions, terminals) outlive a restart, as they do on a Mac\n\
         KillMode=process\n# a browser or build killed for memory in here mustn't stop the node (systemd's \
         default does)\nOOMPolicy=continue\n\n[Install]\nWantedBy=default.target\n",
        node_args(name).join(" ")
    )
}

pub(super) fn checked(m: &mut dyn Machine, argv: &[String]) -> Result<()> {
    let r = m.run(argv).with_context(|| format!("running {}", argv[0]))?;
    if !r.ok {
        bail!("{} failed: {}", argv[0], r.stderr.trim());
    }
    Ok(())
}

pub(super) fn strings(v: &[&dyn AsRef<std::ffi::OsStr>]) -> Vec<String> {
    v.iter().map(|s| s.as_ref().to_string_lossy().into_owned()).collect()
}

/// The job stopped, and launchd really done with it (up to 10 s): bootout returns before launchd has let
/// go, and a bootstrap then fails with 37 ("Operation already in progress"), leaving no node (8 Oct).
pub(super) fn bootout(p: &Places, m: &mut dyn Machine, label: &str) {
    let target = format!("gui/{}/{label}", p.uid);
    let _ = m.run(&strings(&[&"launchctl", &"bootout", &target]));
    for _ in 0..50 {
        match m.run(&strings(&[&"launchctl", &"print", &target])) {
            Ok(r) if r.ok => m.sleep(Duration::from_millis(200)),
            _ => return,
        }
    }
}

/// Whether the Pointman app runs this Mac's node: its job is loaded.
pub fn app_runs_node(p: &Places, m: &mut dyn Machine) -> bool {
    p.mac && m.run(&strings(&[&"launchctl", &"print", &format!("gui/{}/{APP_LABEL}", p.uid)])).is_ok_and(|r| r.ok)
}

/// `run --from-app`'s first step: the node `pointman init` set up here stops for good, and its job's plist is
/// kept beside it as `.off` (as install-macos.sh --alone did with the Python node), so two nodes never run on
/// one agent.toml. A plist that's a link (home-manager, Nix) is someone else's: it's said, and left.
pub fn take_over(p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    let plist = launch_agents(p).join(format!("{RUST_LABEL}.plist"));
    if std::fs::symlink_metadata(&plist).is_ok_and(|meta| meta.file_type().is_symlink()) {
        writeln!(
            out,
            "{} is a link to a file managed elsewhere, so it's left: turn that node off there, or two nodes run here",
            plist.display()
        )?;
        return Ok(());
    }
    if !plist.exists() {
        return Ok(());
    }
    bootout(p, m, RUST_LABEL);
    let off = launch_agents(p).join(format!("{RUST_LABEL}.plist.off"));
    std::fs::rename(&plist, &off).with_context(|| format!("moving {} aside", plist.display()))?;
    writeln!(
        out,
        "the Pointman app's node took over from {RUST_LABEL}: it's stopped, and its plist is {}",
        off.display()
    )?;
    Ok(())
}

/// `pointman node service install`, and `init`'s last step: the Rust node as this machine's background
/// service (MB-283), set up as node/packaging's installers do with --alone. It starts at login and again
/// if it stops: launchd's job on a Mac, a systemd user unit on Linux. Not while the Pointman app runs this
/// Mac's node: two would run.
pub fn service_install(p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    let bin = node_bin(p);
    if !bin.is_file() {
        bail!("no {}: `pointman upgrade` puts the Rust node there, then run this again", bin.display());
    }
    if app_runs_node(p, m) {
        bail!(
            "the Pointman app runs this Mac's node ({APP_LABEL}): turn it off under Pointman's Settings › Agents & \
             Extensions › This Mac first, or two nodes would run"
        );
    }
    let name = service_node_name(p, m);
    // `pointman` is this build from now on, as the installers' --alone links it (MB-329)
    let bin_dir = bin.parent().unwrap_or(&p.home);
    let linked = super::extensions::is_rust_link(&bin_dir.join("pointman"));
    match super::extensions::link_rust_cli(bin_dir) {
        Ok(true) if !linked => writeln!(out, "`pointman` is the Rust build now")?,
        Ok(_) => {}
        Err(e) => writeln!(out, "`pointman` isn't linked to {}: {e}", bin.display())?,
    }
    let kinds = NODE_KINDS.join(",");
    if !p.mac {
        let units = systemd_units(p);
        std::fs::create_dir_all(&units)?;
        std::fs::write(units.join(format!("{RUST_UNIT}.service")), systemd_unit(&name))?;
        checked(m, &strings(&[&"systemctl", &"--user", &"daemon-reload"]))?;
        checked(m, &strings(&[&"systemctl", &"--user", &"enable", &RUST_UNIT]))?;
        checked(m, &strings(&[&"systemctl", &"--user", &"restart", &RUST_UNIT]))?;
        writeln!(
            out,
            "running {RUST_UNIT}: {}, taking {kinds}; log: journalctl --user -u {RUST_UNIT} -f",
            bin.display()
        )?;
        if let Some(said) = linger(p, m, crate::health::linger::nixos()) {
            writeln!(out, "{said}")?;
        }
        return Ok(());
    }
    std::fs::create_dir_all(launch_agents(p))?;
    std::fs::create_dir_all(node_log(p).parent().unwrap_or(&p.home))?;
    let plist = launch_agents(p).join(format!("{RUST_LABEL}.plist"));
    std::fs::write(&plist, node_plist(p, &name))?;
    load_job(p, m, &plist, RUST_LABEL)?;
    writeln!(out, "running {RUST_LABEL}: {}, taking {kinds}; log: {}", bin.display(), node_log(p).display())?;
    Ok(())
}

/// systemd's lingering for this user, turned on when it's off (MB-1189), so the node runs on after their last
/// session ends (21 Dec: the out-of-memory killer ended nixos's, and its node was down four hours): `loginctl
/// enable-linger`, never sudo, and never a password prompt. What happened, in a line; None when it was on already.
/// Refused (polkit wants an admin), it says what the person must do; NixOS declares it in its configuration.
pub fn linger(p: &Places, m: &mut dyn Machine, nixos: bool) -> Option<String> {
    use crate::health::linger::{fix, is_on};
    let uid = p.uid.to_string();
    let read = |m: &mut dyn Machine| {
        m.run(&strings(&[&"loginctl", &"show-user", &uid, &"-p", &"Linger", &"--value"]))
            .is_ok_and(|r| r.ok && is_on(&r.stdout))
    };
    if read(m) {
        return None;
    }
    let user = std::env::var("USER").unwrap_or_else(|_| uid.clone());
    let why = match m.run(&strings(&[&"loginctl", &"--no-ask-password", &"enable-linger", &uid])) {
        Ok(r) if r.ok && read(m) => {
            let keep = if nixos {
                format!("; declare users.users.{user}.linger = true; so a rebuild keeps it")
            } else {
                String::new()
            };
            return Some(format!(
                "lingering is on now (loginctl enable-linger): the node runs on after you log out{keep}"
            ));
        }
        Ok(r) if r.ok => "it's still off".to_string(),
        Ok(r) => r.stderr.lines().next().unwrap_or("refused").trim().to_string(),
        Err(e) => e.to_string(),
    };
    Some(format!(
        "lingering is off, so the node stops when you log out, and loginctl couldn't turn it on ({why}): {}",
        fix(&user, nixos)
    ))
}

/// launchd's job `label` from `plist`, in place of the one running (which stops first).
pub(super) fn load_job(p: &Places, m: &mut dyn Machine, plist: &Path, label: &str) -> Result<()> {
    bootout(p, m, label);
    let bootstrap = strings(&[&"launchctl", &"bootstrap", &format!("gui/{}", p.uid), &plist]);
    let mut failed = String::new();
    for _ in 0..3 {
        match m.run(&bootstrap) {
            Ok(r) if r.ok => return Ok(()),
            Ok(r) => failed = r.stderr.trim().to_string(),
            Err(e) => failed = e.to_string(),
        }
        // "Input/output error" while the old job is still shutting down
        m.sleep(Duration::from_secs(2));
    }
    bail!("{label} didn't start: launchctl bootstrap failed: {failed}")
}

/// The `--name` a service file gives the node: a launchd job's ProgramArguments, or a unit's ExecStart.
fn service_name_in(text: &str) -> Option<String> {
    let words: Vec<String> = if text.contains("<plist") {
        text.split("<string>")
            .skip(1)
            .filter_map(|s| s.split_once("</string>").map(|(v, _)| v))
            .map(|v| v.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
            .collect()
    } else {
        let exec = text.lines().find_map(|l| l.strip_prefix("ExecStart="))?;
        exec.split_whitespace().map(str::to_string).collect()
    };
    let at = words.iter().position(|w| w == "--name")?;
    words.get(at + 1).filter(|n| !n.is_empty()).cloned()
}

/// `pointman upgrade`'s look at the node's service file (thread 6653 [7761]): one that isn't what
/// `node service install` writes now (an older `--kinds` list, say) is written again, keeping the node's
/// `--name`, and loaded, which restarts the node. True when it did. A file that's a link (home-manager,
/// Nix) is someone else's, and is said and left as it is; one with no `--name` was made by hand, and is left.
pub fn refresh_service(p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<bool> {
    let file = if p.mac {
        launch_agents(p).join(format!("{RUST_LABEL}.plist"))
    } else {
        systemd_units(p).join(format!("{RUST_UNIT}.service"))
    };
    let Ok(now) = std::fs::read_to_string(&file) else { return Ok(false) };
    let Some(name) = service_name_in(&now) else { return Ok(false) };
    let want = if p.mac { node_plist(p, &name) } else { systemd_unit(&name) };
    if now == want {
        return Ok(false);
    }
    if std::fs::symlink_metadata(&file).is_ok_and(|m| m.file_type().is_symlink()) {
        writeln!(
            out,
            "  {} isn't what `pointman node service install` writes now (`--kinds all`), and it's a link to a file \
             managed elsewhere, so it's left as it is",
            file.display()
        )?;
        return Ok(false);
    }
    std::fs::write(&file, &want)?;
    if p.mac {
        load_job(p, m, &file, RUST_LABEL)?;
    } else {
        checked(m, &strings(&[&"systemctl", &"--user", &"daemon-reload"]))?;
        checked(m, &strings(&[&"systemctl", &"--user", &"restart", &RUST_UNIT]))?;
    }
    writeln!(out, "  {} is written as install writes it now (`--kinds all`), and the node took it", file.display())?;
    Ok(true)
}

/// `pointman node service remove` (the installers' --uninstall): the Rust node's service stopped and
/// removed; the binary stays.
pub fn service_remove(p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    let bin = node_bin(p);
    if p.mac {
        bootout(p, m, RUST_LABEL);
        let _ = std::fs::remove_file(launch_agents(p).join(format!("{RUST_LABEL}.plist")));
        writeln!(out, "stopped and removed {RUST_LABEL} ({} is left in place)", bin.display())?;
        return Ok(());
    }
    let _ = m.run(&strings(&[&"systemctl", &"--user", &"disable", &"--now", &RUST_UNIT]));
    let _ = std::fs::remove_file(systemd_units(p).join(format!("{RUST_UNIT}.service")));
    checked(m, &strings(&[&"systemctl", &"--user", &"daemon-reload"]))?;
    writeln!(out, "stopped and removed {RUST_UNIT} ({} is left in place)", bin.display())?;
    Ok(())
}

/// `pointman node service install | remove` (James, thread 2318 [3300]): the Rust node's background
/// service, launchd's job on a Mac and a systemd user unit on Linux. Installing needs agent.toml, which
/// the node runs on.
pub fn service(action: &str, p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    if action == "remove" {
        return service_remove(p, m, out);
    }
    agent_toml(&p.agent_toml)?;
    service_install(p, m, out)
}

// ------------------------------------------------------------------------------- the Pointman app's node

/// `run --from-app` (the app's job, macos/Node/ai.aurelio.pointman.node.plist), before the node starts. A job
/// the app ships can't name a home folder, so the node does what install-macos.sh's plist did with one: its log
/// is ~/Library/Logs/message-board-node.log, and ~/.local/bin leads its PATH (its agents' sessions start from
/// it). Then it takes over from a node `pointman init` set up here ([`take_over`]) and, with no
/// `pointman` in ~/.local/bin, links one to this build for agents and for you. Neither stops the node.
#[cfg(unix)]
pub fn from_app_here() -> Result<()> {
    use std::os::fd::AsRawFd;
    let p = Places::here();
    let log = node_log(&p);
    std::fs::create_dir_all(log.parent().unwrap_or(&p.home))?;
    let f = std::fs::OpenOptions::new().create(true).append(true).open(&log)?;
    // SAFETY: dup2 only points stdout and stderr at the log, before any thread or logger holds them
    unsafe {
        libc::dup2(f.as_raw_fd(), 1);
        libc::dup2(f.as_raw_fd(), 2);
    }
    let bin = p.home.join(".local/bin");
    let path = std::env::var_os("PATH").unwrap_or_default();
    if !std::env::split_paths(&path).any(|d| d == bin) {
        let dirs = std::iter::once(bin.clone()).chain(std::env::split_paths(&path)).collect::<Vec<_>>();
        std::env::set_var("PATH", std::env::join_paths(dirs)?);
    }
    let mut err = std::io::stderr();
    if let Err(e) = take_over(&p, &mut Real, &mut err) {
        writeln!(err, "the Pointman app's node couldn't take over from {RUST_LABEL}: {e:#}")?;
    }
    if let Err(e) = link_pointman(&bin, &std::env::current_exe()?, &path, &mut err) {
        writeln!(err, "`pointman` isn't linked to the app's node: {e:#}")?;
    }
    wait_for_setup(&p, &mut Real, &mut err)
}

/// Windows: there's no Pointman app's node there.
#[cfg(windows)]
pub fn from_app_here() -> Result<()> {
    bail!("{}", crate::compat::not_yet("the Pointman app's node"))
}

/// A Mac the app hasn't set up yet: the app registers this job first, and the node makes agent.toml's folder
/// (~/.config/pointman, and ~/.config on a new Mac), which the app's sandbox may write in but not make (platformer,
/// thread 9927 [11833]: its exception is that folder alone). Then it waits there for the app's `init`.
pub fn wait_for_setup(p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    if let Some(dir) = p.agent_toml.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    }
    if p.agent_toml.exists() {
        return Ok(());
    }
    writeln!(out, "waiting for Pointman to set this Mac up ({})", p.agent_toml.display())?;
    while !p.agent_toml.exists() {
        m.sleep(Duration::from_secs(2));
    }
    writeln!(out, "{} is there: the node starts", p.agent_toml.display())?;
    Ok(())
}

/// `pointman` in `bin` as a link to `exe`, the app's node, when there's none. A link to a build that's gone
/// (an app since moved) is replaced; any other `pointman` stays. And `pm`, its short name (`pm add codex`), as a
/// link to `pointman` beside it, unless there's a `pm` there or on `path` already (James, thread 4555 [17034]:
/// "zsh: command not found: pm" on a Mac the app set up).
#[cfg(unix)]
fn link_pointman(bin: &Path, exe: &Path, path: &std::ffi::OsStr, out: &mut dyn Write) -> Result<()> {
    let link = bin.join("pointman");
    if !link.exists() {
        std::fs::create_dir_all(bin)?;
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(exe, &link)?;
        writeln!(out, "`pointman` is {} now", exe.display())?;
    }
    let pm = bin.join("pm");
    if pm.symlink_metadata().is_err() && !std::env::split_paths(path).any(|d| d.join("pm").exists()) {
        std::os::unix::fs::symlink("pointman", &pm)?;
        writeln!(out, "`pm` is `pointman` now")?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------- restart, status

/// The command that restarts this machine's node: launchd's job on a Mac (the Pointman app's, when it runs
/// the node), else the systemd user unit (what `init` sets up; where it isn't, its own error says so).
fn restart_command(p: &Places, m: &mut dyn Machine) -> Vec<String> {
    if p.mac {
        let label = if app_runs_node(p, m) { APP_LABEL } else { RUST_LABEL };
        return strings(&[&"launchctl", &"kickstart", &"-k", &format!("gui/{}/{label}", p.uid)]);
    }
    strings(&[&"systemctl", &"--user", &"restart", &RUST_UNIT])
}

/// `pointman restart [--nodes NAME]` (cmd_restart): this machine's node, restarted by launchd or systemd;
/// woken runs carry on through it. It can't reach another node yet, so `--nodes` names this one or nothing.
pub fn restart(pick: &Pick, p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    match pick {
        Pick::Here => {}
        Pick::All => {
            bail!("pointman restart --nodes all: restart can't reach other nodes from here yet: run it on each")
        }
        Pick::Named(names) => {
            let here = node_here(&p.agent_toml)?;
            for node in names {
                here_only(&here, node, "restart --nodes")?;
            }
        }
    }
    let argv = restart_command(p, m);
    let r = m.run(&argv).map_err(|e| anyhow!("pointman restart: {e}"))?;
    if !r.ok {
        let said = if r.stderr.is_empty() { &r.stdout } else { &r.stderr };
        let said = said.trim();
        bail!("pointman restart: {}", if said.is_empty() { "it failed" } else { said });
    }
    writeln!(out, "The node is restarting: it's back in about 10 s, and woken runs carry on.")?;
    Ok(())
}

/// `pointman status [--nodes a,b|all]` (cmd_status): core, and this machine's node unless `--nodes` names
/// others (or `all`). One that hasn't reported under its name: every one, as before. A name core doesn't know
/// gets a line of its own after the rest.
pub fn status_lines(s: &Value, server: &str, here: &str, pick: &Pick, now: f64) -> Result<Vec<String>> {
    let every: Vec<Value> = s["agents"].as_array().cloned().unwrap_or_default();
    let named = |n: &str| every.iter().filter(|a| a["name"] == n).cloned().collect::<Vec<_>>();
    let (agents, unknown) = match pick {
        Pick::All => (every.clone(), vec![]),
        Pick::Here => {
            let mine = named(here);
            (if mine.is_empty() { every.clone() } else { mine }, vec![])
        }
        Pick::Named(names) => {
            let unknown: Vec<&String> = names.iter().filter(|n| named(n).is_empty()).collect();
            (names.iter().flat_map(|n| named(n)).collect(), unknown)
        }
    };
    if agents.is_empty() {
        let names: Vec<&str> = every.iter().filter_map(|a| a["name"].as_str()).collect();
        let names = if names.is_empty() { "none".to_string() } else { names.join(", ") };
        let asked: Vec<&str> = unknown.iter().map(|n| n.as_str()).collect();
        bail!("core has no node called {} (it knows {names})", asked.join(" or "));
    }
    let mut s = s.clone();
    s["agents"] = Value::Array(agents);
    let mut lines = super::node::lines(&s, server, now);
    lines.extend(unknown.iter().map(|n| format!("{n}: core knows no node called that")));
    Ok(lines)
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
    pub mcp_servers: Vec<String>,
}

impl WakeAgent {
    fn new(handle: &str, dir: PathBuf, model: Option<String>) -> WakeAgent {
        WakeAgent { handle: handle.into(), dir, model, mcp: "board".into(), kind: DEFAULT.into(), mcp_servers: vec![] }
    }
}

/// wake.toml (wake.py's WakeConfig): what opening an agent here uses. The rest wake.py had (limits, the
/// permission mode, the model, the prompt) went with it: core's wakes carry those, and an older file
/// that has them still reads.
#[derive(Debug, Clone)]
pub struct WakeConfig {
    pub claude: String,
    pub allowed_tools: Vec<String>,
    pub board_mcp: String,
    pub agents: Vec<WakeAgent>,
}

impl WakeConfig {
    /// wake.py's defaults, with this machine's `claude` (found by the caller).
    pub fn defaults(claude: &str) -> WakeConfig {
        WakeConfig {
            claude: claude.into(),
            allowed_tools: vec!["mcp__message-board".into()],
            board_mcp: "local".into(),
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
        if let Some(v) = set("board_mcp") {
            cfg.board_mcp = as_text(v);
        }
        if let Some(v) = set("allowed_tools") {
            cfg.allowed_tools = v.as_array().map(|a| a.iter().map(as_text).collect()).unwrap_or_default();
        }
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
                kind: field("type").unwrap_or(DEFAULT).into(),
                mcp_servers: list(a.get("mcp_servers")),
            });
        }
        Ok(cfg)
    }

    /// The file, as wake.py's `save` wrote it (the keys it still has).
    pub fn text(&self) -> String {
        let q = |s: &str| py_json(&json!(s));
        let mut lines = vec![
            "# Agents the Mac starts a Claude Code session for when they're @mentioned, DMed,".to_string(),
            "# or replied to on Pointman. Managed with `pointman agents add|remove`.".to_string(),
            format!("claude = {}", q(&self.claude)),
            format!("allowed_tools = {}   # skip the permission check for these", py_json(&json!(self.allowed_tools))),
            format!(
                "board_mcp = {}   # local or node: agents reach the board through this machine's node; remote: \
                 core's /mcp",
                q(&self.board_mcp)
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
            if a.kind != DEFAULT {
                let name = crate::harnesses::label(&a.kind);
                lines.push(format!("type = {}   # {name}", q(&a.kind)));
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
    pub dir: Option<&'a str>,
    pub model: Option<&'a str>,
}

/// `pointman agents add|remove` (cmd_wake): which agents this machine starts a session for when they're mentioned,
/// in wake.toml (`pointman status` shows this node's agents). What an agent gets is `pointman agent <name> add`
/// (thread 7431 [13773]).
pub fn agents(a: &Agents, path: &Path, home: &Path, out: &mut dyn Write) -> Result<()> {
    let mut cfg = load_wake(path, home)?;
    let Some(handle) = a.handle.filter(|h| !h.is_empty()) else {
        bail!("which agent? e.g. pointman agents add scene --dir ~/Documents/youtube/scene")
    };
    let handle = handle.trim_start_matches('@').to_lowercase();
    let old = cfg.agent(&handle).cloned();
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
            // adding it again moves its folder (or model); it keeps its CLI and MCP servers
            agent.model = a.model.filter(|m| !m.is_empty()).map(str::to_string).or(old.model);
            agent.mcp = old.mcp;
            agent.kind = old.kind;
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
    pub profile: Option<&'a str>,
    pub node: Option<&'a str>,
    pub no_open: bool,
    /// The channel its spawn card goes in (ch_N): core spawns in a channel only.
    pub channel: Option<&'a str>,
}

/// What `spawn` needs besides the machine: whether the agent is in this node's wake.toml, the command as you through
/// core (`/spawn …`, core's answer, [`command`], or its error), and opening it here.
pub struct SpawnWith<'a> {
    pub here: &'a str,
    /// The workspace catalogue's harness ids, including harnesses installed only on another node.
    pub harnesses: &'a [String],
    pub on_this_node: &'a dyn Fn() -> bool,
    pub run_command: &'a mut dyn FnMut(&str) -> Result<Value>,
    pub open: &'a mut dyn FnMut(&str) -> Result<()>,
}

/// `pointman spawn <name> [harness] [node] [~/folder] [--profile <id>]` (cmd_spawn; James, thread 2255
/// [3327]): the same as /spawn, as you. An agent that already runs on this node opens here, in its folder,
/// as it on the board, with its behaviours (what `node open` did); a new one, or one brought back, opens
/// here once this node has set it up. `--no-open` only spawns it. `--profile` (AP1, MB-399; a flag since thread 7431
/// [13557]) goes to /spawn as it is. One whose profile needs setting up first waits on its setup card (AP4, MB-402):
/// that's said, with who has the card, and nothing waits here. Core spawns in a channel only, so asking it needs
/// `--channel`, where its card goes.
pub fn spawn(a: &Spawn, w: SpawnWith, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    let handle = a.name.trim_start_matches('@').to_lowercase();
    // the words after the name, by what they look like, as /spawn reads them
    let folder = a.rest.iter().find(|w| w.starts_with('~') || w.starts_with('/'));
    // a harness may name its model, `claude:haiku` (James, thread 2484 [4732]); gemini goes to core as one too, which
    // says it can't run on a node yet (AGC-21)
    let is_harness = |word: &&String| {
        let id = word.split(':').next().unwrap_or_default().to_lowercase();
        w.harnesses.iter().any(|c| c == &id) || crate::harnesses::named(&id).is_some()
    };
    let kind = a.rest.iter().find(is_harness);
    let others: Vec<&String> = a.rest.iter().filter(|w| Some(*w) != folder && Some(*w) != kind).collect();
    if others.len() > 1 {
        bail!("pointman spawn <name> [harness] [node] [~/folder] [--profile <profile>]");
    }
    let node = a.node.filter(|n| !n.is_empty()).or(others.first().map(|s| s.as_str()));
    let here = node.is_none_or(|n| n == w.here);
    if here && (w.on_this_node)() {
        if a.no_open {
            bail!("@{handle} already runs on this node ({})", w.here);
        }
        return (w.open)(&handle);
    }
    if a.channel.is_none_or(|c| c.trim().is_empty()) {
        bail!("pointman spawn {handle}: --channel ch_N, the channel its spawn card goes in");
    }
    let mut words: Vec<String> = vec!["/spawn".into(), handle.clone()];
    words.extend(kind.cloned());
    words.push(node.unwrap_or(w.here).to_string());
    words.extend(folder.cloned());
    if let Some(p) = a.profile.filter(|p| !p.is_empty()) {
        words.extend(["--profile".to_string(), p.to_string()]);
    }
    let answer = match (w.run_command)(&words.join(" ")) {
        Ok(answer) => answer,
        // core knows this machine by another name: it picks, as /spawn does
        Err(e) if node.is_none() && e.to_string().contains("no machine called") => {
            let words: Vec<&str> = words.iter().map(String::as_str).filter(|x| *x != w.here).collect();
            (w.run_command)(&words.join(" "))?
        }
        Err(e) => return Err(e),
    };
    let said = answer["reply"].as_str().unwrap_or_default();
    writeln!(out, "{}", said.replace("**", ""))?;
    if answer["setup"].is_object() {
        // core holds it until an owner allows what its profile needs (thread 7431 [13370], [13381]), and its reply
        // says whose card it is ("First, its setup waits for @james to approve it: …"): nothing opens yet
        return Ok(());
    }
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
    Ok(command(core, text)?["reply"].as_str().unwrap_or_default().to_string())
}

/// [`run_command`], core's answer whole (RunCommandResponse): its `reply`, and a spawn's `setup` {approval, decides}
/// when it waits on its setup card (AP4, MB-402).
pub fn command(core: &Core, text: &str) -> Result<Value> {
    super::slash::send(core, text, None)
}

/// `pointman despawn <name>` (cmd_despawn): the same as /despawn, as you. Its posts stay.
pub fn despawn(core: &Core, name: &str) -> Result<String> {
    let said = run_command(core, &format!("/despawn {}", name.trim_start_matches('@').to_lowercase()))?;
    Ok(said.replace("**", ""))
}

// ------------------------------------------------------------------------------- opening an agent here

/// How a session opened here reaches the board on this machine (wake.py's `local_board`): the Rust
/// node's relay when the node runs here, else core's /mcp. The Python `pointman mcp` went with the
/// Python node (MB-283), so wake.toml's `board_mcp = "local"` means the node too.
pub struct Relays {
    /// `pointman-node` (or `mb-node`), where it's installed
    pub node: Option<PathBuf>,
    pub socket: PathBuf,
    pub socket_up: bool,
    /// this machine's core (agent.toml's server): a board entry that runs `pointman mcp` names none
    pub server: Option<String>,
}

impl Relays {
    pub fn here() -> Relays {
        let home = config::home();
        let on_path = |name: &str| {
            std::env::var_os("PATH")
                .and_then(|p| std::env::split_paths(&p).map(|d| d.join(name)).find(|c| c.is_file()))
                .unwrap_or_else(|| home.join(".local/bin").join(name))
        };
        let node = ["pointman-node", "mb-node"].iter().map(|n| on_path(n)).find(|p| p.exists());
        let socket = config::default_socket();
        let server = agent_toml(&config::default_config_path()).ok().and_then(|t| t.server);
        Relays { node, socket_up: socket.exists(), socket, server }
    }
}

/// What `open_command` reads: this machine's Claude Code config, and where the session's own MCP
/// config goes.
pub struct OpenFiles<'a> {
    pub claude_json: &'a Path,
    pub mcp_dir: &'a Path,
    pub extensions_dir: &'a Path,
    /// The extensions' state folder: those installed and not turned off there are every agent's here
    pub extension_state: &'a Path,
}

/// The workspace's MCP servers for the agent on this machine, as core has them (mcp_records.rs; thread 10562
/// [10738]: core is the only source, as for a woken run), and what makes their entries here.
pub struct Servers<'a> {
    pub records: &'a [crate::mcp_records::Record],
    /// This machine's vault, whose key opens their secrets; None when it has no key
    pub vault: Option<&'a crate::secrets::Vault>,
    /// The node's program, which serves an OAuth server to the session
    pub exe: &'a Path,
    /// The node's `mcp.sock`, where it serves OAuth servers; None when it isn't serving
    pub socket: Option<&'a Path>,
}

/// Core's records into a session's servers (over one of the same name), each left out said why on stderr, as a
/// woken run's are (wakes.rs's `session_config`). `token`: the agent's board token, whose session it is.
fn add_records(servers: &mut Map<String, Value>, handle: &str, token: &str, machine: &str, s: &Servers) {
    let here = crate::mcp_records::Here { vault: s.vault, machine, exe: s.exe, socket: s.socket, token };
    for (name, why) in crate::mcp_records::add(servers, s.records, &here) {
        eprintln!("@{handle}'s MCP server {name} is left out: {why}");
    }
}

/// What opening an agent runs: argv, in its folder.
#[derive(Debug)]
pub struct Opened {
    pub argv: Vec<String>,
    pub folder: PathBuf,
}

/// The board's server among a config's mcpServers, under either name (sessions.py's `board_entry`).
fn board_entry(servers: &Value) -> Option<&Value> {
    ["message-board", "pointman"].iter().find_map(|n| servers.get(*n))
}

/// (board address, token) from a board server entry, as the channel reads it: the remote /mcp's url and
/// Authorization header, or `pointman mcp`'s MB_TOKEN, for this machine's core (`r.server`).
fn board_of(server: &Value, r: &Relays) -> Option<(String, String)> {
    let (url, token) = super::board::channel::board_of(server)?;
    let url = if url.is_empty() { r.server.as_deref().unwrap_or("").trim_end_matches('/').to_string() } else { url };
    Some((url, token))
}

/// wake.py's `local_board`: the board as a server on this machine, with the same token, through the
/// node's relay. None when the node isn't running here: the session then goes to core's /mcp itself.
fn local_board(board: &Value, session: &str, machine: &str, r: &Relays) -> Option<Value> {
    let (_, token) = board_of(board, r)?;
    let node = r.node.as_ref().filter(|_| r.socket_up)?;
    let mut env = Map::new();
    env.insert("MB_TOKEN".into(), json!(token));
    put_session(&mut env, session, machine);
    // the socket by name: the session's relay must reach this node, whichever socket it listens on
    Some(json!({"type": "stdio", "command": node, "args": ["mcp", "--socket", r.socket], "env": env}))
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
/// machine when `local`), the project's own servers (its .mcp.json and local-scope ones) and the workspace's
/// that are for it (core's records). None when the agent's board connection can't be found.
fn board_mcp_config(
    agent: &WakeAgent,
    d: &Value,
    session: &str,
    machine: &str,
    local: bool,
    r: &Relays,
    workspace: &Servers,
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
    // the workspace's for it (a claude.ai connector it's granted isn't one: Claude Code loads it, and the run's
    // settings let it in)
    let found = board_of(&board, r);
    let token = found.as_ref().map(|(_, t)| t.as_str()).unwrap_or_default();
    add_records(&mut servers, &agent.handle, token, machine, workspace);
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
    let board = local.then(|| local_board(&board, session, machine, r)).flatten().unwrap_or(remote);
    // `pointman` (MB-115): it takes the place of one of the same name in the machine's config
    servers.insert("pointman".into(), board);
    Some(json!({"mcpServers": servers}))
}

/// wake.py's `board_override`, for an agent with every MCP server (mcp = "all"): just the board, through
/// this machine, in place of the user's own entry of the same name.
fn board_override(d: &Value, agent: &WakeAgent, session: &str, machine: &str, r: &Relays) -> Option<Value> {
    let empty = Value::Object(Map::new());
    let local_servers = d
        .pointer("/projects")
        .and_then(|p| p.get(agent.dir.to_string_lossy().as_ref()))
        .and_then(|p| p.get("mcpServers"))
        .unwrap_or(&empty);
    let board = board_entry(local_servers).or_else(|| board_entry(&d["mcpServers"]))?;
    let entry = local_board(board, session, machine, r)?;
    Some(json!({"mcpServers": {"message-board": entry}}))
}

/// A random (v4) UUID, for the session's id.
pub(crate) fn uuid4() -> String {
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

/// A folder only its owner opens, its parents made if need be.
#[cfg(unix)]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// Windows: owner-only folders aren't there yet (MB-361).
#[cfg(windows)]
fn private_dir(dir: &Path) -> std::io::Result<()> {
    Err(crate::compat::not_yet(&format!("making {} owner-only", dir.display())))
}

/// A file only its owner can read, from the moment it exists.
#[cfg(unix)]
fn write_private(path: &Path, text: &str) -> Result<()> {
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

/// Windows: owner-only files aren't there yet (MB-361).
#[cfg(windows)]
fn write_private(path: &Path, _text: &str) -> Result<()> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())).into())
}

/// `pointman spawn` of an agent this node runs (wake.py's `open_command`; MB-94, James, thread 2484
/// [2903]): a session opened by hand, but through the node. Claude Code in the agent's folder, as the
/// agent on the board (its own board connection, bound to a new session id, as a woken run's), with the
/// MCP servers its runs get, and as every run here: the behaviours installed here in the system prompt, where
/// they stay through compaction, and their extensions' permission rules (James, thread 6914 [9835]). `core`: the
/// profile core has it spawned from (AP1, MB-399), whose persona goes ahead of the behaviours, its skills folder
/// and rules with them, and the workspace's notes for it after that (AP6, MB-404), as a woken run has them.
#[allow(clippy::too_many_arguments)]
pub fn open_command(
    handle: &str,
    machine: &str,
    core: &FromCore,
    cfg: &WakeConfig,
    wake_path: &Path,
    files: &OpenFiles,
    relays: &Relays,
    workspace: &Servers,
) -> Result<Opened> {
    let Some(agent) = cfg.agent(handle) else {
        bail!("no agent @{handle} on this machine (its wake.toml: {})", wake_path.display())
    };
    if agent.kind != "claude" {
        bail!("@{handle} runs {}: only Claude Code agents open through the node so far", agent.kind);
    }
    let mut persona = profiles::add("", core.profile.as_deref(), files.extensions_dir, files.extension_state);
    if let Some((id, why)) = &persona.missing {
        eprintln!("@{handle}'s profile {id} is left out: {why}");
    }
    profiles::with_notes_and_missing(&mut persona.prompt, &core.notes, &[]);
    let exts = behaviors::installed(files.extensions_dir, files.extension_state);
    let added = behaviors::add(&persona.prompt, "claude", &exts);
    let session = uuid4();
    let mut argv: Vec<String> =
        vec![cfg.claude.clone(), "--name".into(), format!("@{handle}"), "--session-id".into(), session.clone()];
    argv.push("--allowedTools".into());
    let mut tools: Vec<String> = Vec::new();
    let tools_here = cfg.allowed_tools.iter().cloned().chain(wakes::board_tools()).chain(wakes::cli_tools());
    for t in tools_here.chain(persona.rules.iter().cloned()).chain(behaviors::rules(&exts)) {
        if !tools.contains(&t) {
            tools.push(t);
        }
    }
    argv.extend(tools);
    let local = matches!(cfg.board_mcp.as_str(), "local" | "node");
    let d: Option<Value> =
        std::fs::read(files.claude_json).ok().and_then(|b| serde_json::from_slice(&b).ok()).filter(Value::is_object);
    let all = agent.mcp == "all";
    let mcp = d.as_ref().and_then(|d| {
        if !all {
            return board_mcp_config(agent, d, &session, machine, local, relays, workspace);
        }
        // every server Claude Code has, and the workspace's for it too, as a woken run (mcpnode, 10562 [10587])
        let mut config = local.then(|| board_override(d, agent, &session, machine, relays)).flatten();
        if !workspace.records.is_empty() {
            let token = board_entry(&d["mcpServers"]).and_then(|b| board_of(b, relays)).map(|(_, t)| t);
            let c = config.get_or_insert_with(|| json!({"mcpServers": {}}));
            if let Some(m) = c["mcpServers"].as_object_mut() {
                add_records(m, handle, token.as_deref().unwrap_or_default(), machine, workspace);
            }
        }
        config
    });
    if let Some(mcp) = mcp {
        // its own copy: a woken run of the same agent rewrites the shared one with its own session
        private_dir(files.mcp_dir)?;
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
    for d in persona.folders.iter().chain(&added.folders) {
        argv.push(format!("--add-dir={}", d.display()));
    }
    if let Some(m) = agent.model.as_deref().filter(|m| !m.is_empty()) {
        argv.push("--model".into());
        argv.push(m.to_string());
    }
    Ok(Opened { argv, folder: agent.dir.clone() })
}

// ------------------------------------------------------------------------------- the commands, on this machine

/// `pointman init` here: core's list of devices with this machine's new token, and `pin` for each one
/// trusted (`devices::pin`). Exits 1 when a device named with --trust-device wasn't trusted.
pub fn init_here(a: &Init, pin: &mut dyn FnMut(&str) -> bool) -> Result<()> {
    let p = Places::here();
    let mut listed = || {
        let core = super::board().and_then(|b| b.core(None)).ok()?;
        core.get("/v1/node/devices").ok()?["devices"].as_array().cloned()
    };
    let mut out = std::io::stdout();
    let trust = Trust { listed: &mut listed, pin };
    if !init(a, &p, &mut Real, &mut out, trust)? {
        std::process::exit(1);
    }
    Ok(())
}

pub fn service_here(action: &str) -> Result<()> {
    service(action, &Places::here(), &mut Real, &mut std::io::stdout())
}

pub fn restart_here(nodes: &[String]) -> Result<()> {
    restart(&super::nodes::pick(nodes)?, &Places::here(), &mut Real, &mut std::io::stdout())
}

/// Where core has gone (X-MB-Moved-To, or `pointman connect <url>`; MB-1076): agent.toml's `server` becomes `to`, the rest
/// of the file as it was, once `to` takes this node's token (GET /v1/me answers there). Only https, or http on this
/// machine, so the token never goes out in the clear. The address it names now.
pub fn follow(agent_toml: &Path, to: &str, token: &str) -> Result<String> {
    let to = to.trim().trim_end_matches('/');
    let here = |host: &str| {
        !host.contains('@')
            && ["127.0.0.1", "localhost", "[::1]"].iter().any(|h| host == *h || host.starts_with(&format!("{h}:")))
    };
    if !(to.starts_with("https://") || to.strip_prefix("http://").is_some_and(|r| here(r.split('/').next().unwrap_or(""))))
    {
        bail!("{to:?} isn't https (nor http on this machine)");
    }
    Core::new(to, token)?.get("/v1/me").with_context(|| format!("{to} didn't take this node's token"))?;
    let text = std::fs::read_to_string(agent_toml).with_context(|| format!("reading {}", agent_toml.display()))?;
    let mut doc: toml_edit::DocumentMut = text.parse().with_context(|| format!("reading {}", agent_toml.display()))?;
    match doc.get_mut("server").and_then(toml_edit::Item::as_value_mut) {
        Some(v) => {
            let decor = v.decor().clone(); // (its comment stays)
            *v = to.into();
            *v.decor_mut() = decor;
        }
        None => doc["server"] = toml_edit::value(to),
    }
    // written whole beside it, with its mode, then renamed over it: a node that dies mid-write keeps its token
    let new = agent_toml.with_extension("toml.new");
    let write = || -> std::io::Result<()> {
        let mut f = std::fs::File::create(&new)?;
        f.set_permissions(std::fs::metadata(agent_toml)?.permissions())?;
        f.write_all(doc.to_string().as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&new, agent_toml)
    };
    write().with_context(|| format!("writing {}", agent_toml.display()))?;
    Ok(to.to_string())
}

/// `pointman connect <url>`: this node follows its core to `url` by hand, as it does by itself when core says the
/// board moved, then starts again there.
pub fn connect_here(url: &str) -> Result<()> {
    let p = Places::here();
    let to = follow(&p.agent_toml, url, &super::board()?.token)?;
    println!("This node's core is {to} now.");
    restart(&Pick::Here, &p, &mut Real, &mut std::io::stdout())
}

/// For tests: a core on 127.0.0.1 answering every request `status` (`{}`), keeping each request's head.
#[cfg(test)]
pub(crate) fn core_answering(status: u16) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let heads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = heads.clone();
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            let head: Vec<String> =
                BufReader::new(&conn).lines().map_while(|l| l.ok()).take_while(|l| !l.is_empty()).collect();
            kept.lock().unwrap().push(head.join("\n"));
            let answer = "Content-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
            let _ = write!(conn, "HTTP/1.1 {status} X\r\n{answer}");
        }
    });
    (url, heads)
}

pub fn status_here(nodes: &[String]) -> Result<()> {
    let pick = super::nodes::pick(nodes)?;
    let board = super::board()?;
    let s = board.core(None)?.get("/v1/node/status")?;
    let here = node_here(&Places::here().agent_toml).unwrap_or_else(|_| board.name.clone());
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    for line in status_lines(&s, &board.server, &here, &pick, now)? {
        println!("{line}");
    }
    #[cfg(unix)]
    {
        if let Some(door) = super::pair::status_line(&Places::here()) {
            println!("{door}");
        }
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
    let channel = a.channel.map(super::slash::channel_ref).transpose()?;
    // you, approved on your device, only when core is asked: an agent that's here just opens
    let mut person: Option<Core> = None;
    let mut run = |text: &str| -> Result<Value> {
        if person.is_none() {
            // twice at most: once more without this machine's name, if core knows it by another
            let card =
                api::Card::new(format!("Run {}", text.trim()), 2).route("POST", &super::slash::run_route("spawn"));
            person = Some(board.as_person(card)?);
        }
        super::slash::send(person.as_ref().expect("set above"), text, channel.as_deref())
    };
    let mut open = |handle: &str| open_here(handle, &p, &here);
    // A harness on another machine needn't have a spec installed here. Read the workspace's catalogue with
    // this node's token when the words don't already name a locally known harness (or only a folder).
    let local_type = a
        .rest
        .iter()
        .any(|word| crate::harnesses::named(&word.split(':').next().unwrap_or_default().to_lowercase()).is_some());
    let needs_catalogue = !local_type && a.rest.iter().any(|word| !word.starts_with(['~', '/']));
    let harnesses = if needs_catalogue {
        let catalogue = super::mcp_servers::catalogue(&board.core(None)?, &board.workspace()?)?;
        catalogue
            .extensions
            .iter()
            .filter(|e| e["kind"] == "KIND_HARNESS")
            .filter_map(|e| e["id"].as_str().map(str::to_string))
            .collect()
    } else {
        Vec::new()
    };
    let with = SpawnWith {
        here: &here,
        harnesses: &harnesses,
        on_this_node: &on_this_node,
        run_command: &mut run,
        open: &mut open,
    };
    spawn(a, with, &mut Real, &mut std::io::stdout())
}

pub fn despawn_here(name: &str) -> Result<()> {
    let h = name.trim_start_matches('@').to_lowercase();
    let card = api::Card::new(format!("Run /despawn {h}"), 1).route("POST", &super::slash::run_route("despawn"));
    println!("{}", despawn(&super::board()?.as_person(card)?, name)?);
    Ok(())
}

/// The workspace's MCP servers for `handle` on `machine`, from core with this machine's node token, as the node
/// gets them (`GET /v1/node/agent/mcp-servers`); any core sent that don't check are left out, each said why.
fn records_for(core: &Core, machine: &str, handle: &str) -> Result<Vec<crate::mcp_records::Record>> {
    let path = format!("/v1/node/agent/mcp-servers{}", api::query(&[("machine", machine)]));
    let got = core.get(&path).map_err(|e| anyhow!("the workspace's MCP servers, from core: {e}"))?;
    let (listed, problems) = crate::mcp_records::parse_list(&got).map_err(|e| anyhow!("{e}"))?;
    for p in problems {
        eprintln!("{p}: left out");
    }
    Ok(listed.into_iter().filter(|l| l.agents.iter().any(|a| a == handle)).map(|l| l.record).collect())
}

/// What core has of an agent for `pointman spawn` (`GET /v1/node/agents/{handle}`): the profile it was spawned from
/// (AP1, MB-399), and the workspace's notes for it, "" for none (AP6, MB-404; a core from before them has none).
#[derive(Debug, Default, PartialEq)]
pub struct FromCore {
    pub profile: Option<String>,
    pub notes: String,
}

impl FromCore {
    fn read(got: &Value) -> Result<FromCore> {
        let notes = profiles::parse_notes(got.get("notes")).map_err(|e| anyhow!("core's agent: {e}"))?;
        Ok(FromCore { profile: got["profile"].as_str().filter(|p| !p.is_empty()).map(str::to_string), notes })
    }
}

/// The profile core has the agent spawned from (AP1, MB-399) and its notes, asked as the node with its token, for this
/// machine (thread 7431 [13122]). A 404 (not this machine's agent, or a core from before the route) is neither, said on
/// stderr.
fn agent_from_core(core: &Core, machine: &str, handle: &str) -> Result<FromCore> {
    let path = format!("/v1/node/agents/{handle}{}", api::query(&[("machine", machine)]));
    match core.request("GET", &path, None, &[])? {
        (200..=299, got) => FromCore::read(&got),
        (404, _) => {
            eprintln!("(core has no profile for @{handle} on {machine}, so it opens without one)");
            Ok(FromCore::default())
        }
        (status, err) => {
            bail!("@{handle}'s profile, from core: {status} {}", err["message"].as_str().unwrap_or_default())
        }
    }
}

/// Opens Claude Code as one of this machine's agents: this process becomes it, in the agent's folder.
#[cfg(unix)]
fn open_here(handle: &str, p: &Places, machine: &str) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let cfg = load_wake(&p.wake_toml, &p.home)?;
    let extensions_dir = agent_toml(&p.agent_toml)
        .ok()
        .and_then(|t| t.extensions_dir)
        .map(|d| py_path(&d, &p.home))
        .unwrap_or_else(behaviors::default_dir);
    let files = OpenFiles {
        claude_json: &p.home.join(".claude.json"),
        mcp_dir: &p.config_dir.join("wake-mcp"),
        extensions_dir: &extensions_dir,
        extension_state: &crate::extensions::default_state_dir().join("extensions"),
    };
    let relays = Relays::here();
    // the workspace's servers for it here, as this node's woken runs get them, and its profile: from core alone
    let core = super::board()?.core(None)?;
    let records = records_for(&core, machine, handle)?;
    let from_core = agent_from_core(&core, machine, handle)?;
    let key_file = crate::secrets::default_key_file();
    let vault = key_file.exists().then(|| crate::secrets::Vault::new(key_file, machine.to_string(), p.home.clone()));
    let exe = relays.node.clone().or_else(|| std::env::current_exe().ok()).unwrap_or_else(|| "pointman".into());
    let socket = Some(crate::mcp_bridge::default_socket()).filter(|s| s.exists());
    let workspace = Servers { records: &records, vault: vault.as_deref(), exe: &exe, socket: socket.as_deref() };
    let opened = open_command(handle, machine, &from_core, &cfg, &p.wake_toml, &files, &relays, &workspace)
        .map_err(|e| anyhow!("pointman spawn: {e}"))?;
    let err = std::process::Command::new(&opened.argv[0]).args(&opened.argv[1..]).current_dir(&opened.folder).exec();
    bail!("running {}: {err}", opened.argv[0])
}

/// Windows: opening an agent here isn't there yet (MB-358).
#[cfg(windows)]
fn open_here(handle: &str, _p: &Places, _machine: &str) -> Result<()> {
    bail!("@{handle}: {}", crate::compat::not_yet("opening an agent here"))
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_a_moved_core_only_where_it_takes_the_token_over_https_or_here() {
        let toml = scratch("follow").join("agent.toml");
        let was = "# this node\nserver = \"https://old.example\" # core\ntoken = \"t\"\nname = \"studio\"\n";
        std::fs::write(&toml, was).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&toml, std::fs::Permissions::from_mode(0o600)).unwrap();
        let (refusing, _) = core_answering(401);
        let e = follow(&toml, &refusing, "t").unwrap_err();
        assert!(format!("{e:#}").contains("didn't take this node's token"), "{e:#}");
        for far in ["http://new.example", "http://localhost:1@evil.example", "ws://127.0.0.1:1", "new.example"] {
            assert!(follow(&toml, far, "t").unwrap_err().to_string().contains("isn't https"), "{far}");
        }
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), was, "nothing changed");
        let (new, heads) = core_answering(200);
        assert_eq!(follow(&toml, &format!("{new}/"), "t").unwrap(), new);
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), was.replace("https://old.example", &new));
        #[cfg(unix)]
        assert_eq!(std::fs::metadata(&toml).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!toml.with_extension("toml.new").exists());
        let head = heads.lock().unwrap()[0].to_lowercase();
        assert!(head.starts_with("get /v1/me ") && head.contains("authorization: bearer t"), "{head}");
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-setup-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    /// The machine, faked: nothing runs, every program it's asked to run is recorded. `launchctl print`
    /// says the job's gone; `fail` names programs (by their first two words) that fail, with what they say,
    /// and `said` what others print.
    #[derive(Default)]
    struct Fake {
        ran: Vec<Vec<String>>,
        fail: Vec<(String, String)>,
        tty: bool,
        typed: Vec<String>,
        asked: Vec<String>,
        slept: Duration,
        /// what programs say (by their first two words) when they succeed
        said: Vec<(String, String)>,
    }

    impl Machine for Fake {
        fn run(&mut self, argv: &[String]) -> std::io::Result<Ran> {
            self.ran.push(argv.to_vec());
            let two = argv.iter().take(2).cloned().collect::<Vec<_>>().join(" ");
            // `fail` keys are the first words of the command: two, or more where those aren't enough
            let all = argv.join(" ");
            let starts = |w: &str| all == w || all.starts_with(&format!("{w} "));
            if let Some((_, said)) = self.fail.iter().find(|(w, _)| starts(w)) {
                return Ok(Ran { ok: false, stdout: String::new(), stderr: said.clone() });
            }
            let stdout = self.said.iter().find(|(w, _)| *w == two).map(|(_, s)| s.clone()).unwrap_or_default();
            Ok(Ran { ok: two != "launchctl print", stdout, stderr: String::new() })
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

    /// The machine with the Pointman app's node loaded: `launchctl print` finds its job, and only its.
    #[derive(Default)]
    struct AppNode(Fake);

    impl Machine for AppNode {
        fn run(&mut self, argv: &[String]) -> std::io::Result<Ran> {
            let mut r = self.0.run(argv)?;
            if argv[..2] == ["launchctl", "print"] && argv[2].ends_with(APP_LABEL) {
                r.ok = true;
            }
            Ok(r)
        }
        fn tty(&self) -> bool {
            self.0.tty()
        }
        fn ask(&mut self, prompt: &str) -> Option<String> {
            self.0.ask(prompt)
        }
        fn sleep(&mut self, d: Duration) {
            self.0.sleep(d)
        }
    }

    /// A machine whose loginctl turns lingering on when asked: `show-user` says yes after `enable-linger`.
    #[derive(Default)]
    struct Lingers(Fake);

    impl Machine for Lingers {
        fn run(&mut self, argv: &[String]) -> std::io::Result<Ran> {
            let r = self.0.run(argv)?;
            if r.ok && argv.iter().any(|a| a == "enable-linger") {
                self.0.said.insert(0, ("loginctl show-user".into(), "yes\n".into()));
            }
            Ok(r)
        }
        fn tty(&self) -> bool {
            self.0.tty()
        }
        fn ask(&mut self, prompt: &str) -> Option<String> {
            self.0.ask(prompt)
        }
        fn sleep(&mut self, d: Duration) {
            self.0.sleep(d)
        }
    }

    /// MB-1189: lingering on is left alone; off, it's turned on with loginctl (never sudo, never a password
    /// prompt) and read again; refused or still off, it says what the person must do, on NixOS in its configuration.
    #[test]
    fn service_install_turns_lingering_on() {
        let p = places(&scratch("linger"), false);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let show = s(&["loginctl", "show-user", "501", "-p", "Linger", "--value"]);
        let enable = s(&["loginctl", "--no-ask-password", "enable-linger", "501"]);
        let user = std::env::var("USER").unwrap_or_else(|_| "501".into());

        // on already: read, and nothing said
        let mut m = Fake { said: vec![("loginctl show-user".into(), "yes\n".into())], ..Default::default() };
        assert_eq!(linger(&p, &mut m, false), None);
        assert_eq!(m.ran, [show.clone()]);

        // off, then turned on
        let mut m = Lingers(Fake { said: vec![("loginctl show-user".into(), "no\n".into())], ..Default::default() });
        assert_eq!(
            linger(&p, &mut m, false).unwrap(),
            "lingering is on now (loginctl enable-linger): the node runs on after you log out"
        );
        assert_eq!(m.0.ran, [show.clone(), enable.clone(), show.clone()]);
        // on NixOS, also how to keep it
        let mut m = Lingers(Fake { said: vec![("loginctl show-user".into(), "no\n".into())], ..Default::default() });
        assert!(linger(&p, &mut m, true)
            .unwrap()
            .ends_with(&format!("; declare users.users.{user}.linger = true; so a rebuild keeps it")));

        // refused by polkit: why, and what to do
        let fail = vec![("loginctl --no-ask-password".into(), "Could not enable linger: Access denied\n".into())];
        let mut m = Fake { fail, ..Default::default() };
        assert_eq!(
            linger(&p, &mut m, false).unwrap(),
            format!(
                "lingering is off, so the node stops when you log out, and loginctl couldn't turn it on (Could not \
                 enable linger: Access denied): run sudo loginctl enable-linger {user} once"
            )
        );
        assert_eq!(m.ran, [show.clone(), enable.clone()]);
        // it said yes, but it's still off (NixOS, where it's declared)
        let mut m = Fake::default();
        assert_eq!(
            linger(&p, &mut m, true).unwrap(),
            format!(
                "lingering is off, so the node stops when you log out, and loginctl couldn't turn it on (it's still \
                 off): set users.users.{user}.linger = true; in this machine's NixOS configuration, then sudo \
                 nixos-rebuild switch"
            )
        );
        assert_eq!(m.ran, [show.clone(), enable, show]);
    }

    fn places(home: &Path, mac: bool) -> Places {
        Places {
            home: home.to_path_buf(),
            config_dir: home.join(".config/pointman"),
            agent_toml: home.join(".config/pointman/agent.toml"),
            wake_toml: home.join(".config/pointman/wake.toml"),
            allow_file: home.join(".config/pointman/node-allow.toml"),
            mac,
            uid: 501,
            uv: Ok(uv_stand_in()),
        }
    }

    /// uv's archive as a `file://` stand-in, one for every test here: init never fetches Astral's in a test.
    fn uv_stand_in() -> crate::uv::Source {
        static SOURCE: std::sync::OnceLock<crate::uv::Source> = std::sync::OnceLock::new();
        SOURCE
            .get_or_init(|| {
                let file = std::env::temp_dir().join(format!("mbn-setup-uv-{}.tar.gz", std::process::id()));
                let body = b"#!/bin/sh\necho uv";
                let archive = crate::fetch::tests::tar_gz(&[("uv-aarch64-apple-darwin/uv", body, 0o755)], &[]);
                std::fs::write(&file, &archive).unwrap();
                let sha256 = crate::fetch::sha256_hex(&archive);
                crate::uv::Source { url: format!("file://{}", file.display()), sha256 }
            })
            .clone()
    }

    fn text(out: Vec<u8>) -> String {
        String::from_utf8(out).unwrap()
    }

    // wake.py's `save` of a config with two agents: the keys only wake.py used drop out of what's written
    const WAKE_PY_TOML: &str = "# Agents the Mac starts a Claude Code session for when they're @mentioned, DMed,\n# or replied to on Pointman. Managed with `pointman agents add|remove`.\nclaude = \"/opt/homebrew/bin/claude\"\npermission_mode = \"auto\"   # auto: Claude Code's safety checks, no prompts\nmax_minutes = 30             # stop a run after this long; 0: no limit\nmax_budget_usd = 2.5         # per run; 0: no cap (the Claude Code subscription)\nmax_concurrent = 3          # runs at once; 0: no limit\nmax_runs_per_hour = 12     # per agent: stops agents waking each other in a loop\nmodel = \"\"              # empty: Claude Code's default\nprompt = \"v4\"             # wake prompt version (bench/agents compares them)\nallowed_tools = [\"mcp__message-board\"]   # skip the permission check for these\nlive_runs = true   # a post in a running session's thread goes into it, not after it\nboard_mcp = \"local\"   # local: runs reach the board through `mb mcp`; node: through the Rust node's stream (`pointman-node mcp`, else `mb mcp`); remote: its /mcp\nresident_idle_minutes = 30   # a resident session idle this long is put away\n\n[[agents]]\nhandle = \"scene\"\ndir = \"/h/Documents/youtube/sc\\u00e8ne\"\nmodel = \"opus\"\n\n[[agents]]\nhandle = \"thumbs\"\ndir = \"/h/agents/thumbs\"\nmcp = \"all\"   # all: every MCP server; board: the board + the project's own\ntype = \"codex\"   # Codex CLI\nresident = true   # lives in the node (docs/dev/sessions.md)\nbehaviors = [\"karpathy\"]   # installed extensions whose guidance its wakes add\nmcp_servers = [\"spacesheep\", \"claude.ai Google Drive\"]   # from your Claude Code config, for its runs too\n";
    // what `pointman agents` writes of it
    const WAKE_TOML: &str = "# Agents the Mac starts a Claude Code session for when they're @mentioned, DMed,\n# or replied to on Pointman. Managed with `pointman agents add|remove`.\nclaude = \"/opt/homebrew/bin/claude\"\nallowed_tools = [\"mcp__message-board\"]   # skip the permission check for these\nboard_mcp = \"local\"   # local or node: agents reach the board through this machine's node; remote: core's /mcp\n\n[[agents]]\nhandle = \"scene\"\ndir = \"/h/Documents/youtube/sc\\u00e8ne\"\nmodel = \"opus\"\n\n[[agents]]\nhandle = \"thumbs\"\ndir = \"/h/agents/thumbs\"\nmcp = \"all\"   # all: every MCP server; board: the board + the project's own\ntype = \"codex\"   # Codex CLI\nmcp_servers = [\"spacesheep\", \"claude.ai Google Drive\"]   # from your Claude Code config, for its runs too\n";
    const WAKE_DEFAULTS: &str = "# Agents the Mac starts a Claude Code session for when they're @mentioned, DMed,\n# or replied to on Pointman. Managed with `pointman agents add|remove`.\nclaude = \"claude\"\nallowed_tools = [\"mcp__message-board\"]   # skip the permission check for these\nboard_mcp = \"local\"   # local or node: agents reach the board through this machine's node; remote: core's /mcp\n";
    #[test]
    fn wake_toml_reads_and_writes_as_wake_py() {
        let cfg = WakeConfig::parse(WAKE_TOML, "/elsewhere/claude", Path::new("/h")).unwrap();
        assert_eq!(cfg.text(), WAKE_TOML);
        let thumbs = cfg.agent("thumbs").unwrap();
        assert_eq!((thumbs.kind.as_str(), thumbs.mcp.as_str()), ("codex", "all"));
        assert_eq!(WakeConfig::parse(WAKE_PY_TOML, "/elsewhere/claude", Path::new("/h")).unwrap().text(), WAKE_TOML);
        let none = WakeConfig::defaults("claude");
        assert_eq!(none.text(), WAKE_DEFAULTS);
        // a hand-written file: `~`, an @ and capitals in the handle, the machine's claude when it names none
        let cfg =
            WakeConfig::parse("[[agents]]\nhandle = \"@Scene\"\ndir = \"~/x/\"\n", "/c", Path::new("/h")).unwrap();
        assert_eq!((cfg.claude.as_str(), cfg.agents[0].handle.as_str()), ("/c", "scene"));
        assert_eq!(cfg.agents[0].dir, PathBuf::from("/h/x"));
    }

    #[test]
    fn numbers_and_strings_as_python_writes_them() {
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
    fn agents_are_added_moved_and_removed() {
        let home = scratch("agents");
        let path = home.join("wake.toml");
        let (old, new) = (home.join("old"), home.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        let run = |action: &str, handle: Option<&str>, dir: Option<&str>, model: Option<&str>| {
            let mut out = Vec::new();
            agents(&Agents { action, handle, dir, model }, &path, &home, &mut out).map(|_| text(out))
        };
        let said = run("add", Some("@Thumbs"), Some(old.to_str().unwrap()), Some("opus")).unwrap();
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
        run("add", Some("scene"), Some("~/new"), None).unwrap();
        run("add", Some("thumbs"), Some(new.to_str().unwrap()), None).unwrap();
        let cfg = load_wake(&path, &home).unwrap();
        let t = cfg.agent("thumbs").unwrap();
        assert_eq!((&t.dir, t.model.as_deref(), t.mcp.as_str(), t.kind.as_str()), (&new, Some("opus"), "all", "codex"));
        assert_eq!(cfg.agents.iter().map(|a| a.handle.as_str()).collect::<Vec<_>>(), ["scene", "thumbs"]);
        let s = cfg.agent("scene").unwrap();
        assert_eq!((&s.dir, s.mcp.as_str(), s.kind.as_str()), (&new, "board", "claude"));

        let err = |r: Result<String>| r.unwrap_err().to_string();
        assert_eq!(
            err(run("add", None, None, None)),
            "which agent? e.g. pointman agents add scene --dir ~/Documents/youtube/scene"
        );
        assert!(err(run("add", Some("x"), None, None)).starts_with("--dir: the folder its sessions run in"));
        assert_eq!(
            err(run("add", Some("x"), Some(home.join("gone").to_str().unwrap()), None)),
            format!("{} isn't a folder", home.join("gone").display())
        );
        assert_eq!(
            run("remove", Some("scene"), None, None).unwrap(),
            "@scene no longer wakes by itself.\nThe Mac agent picks this up within a few seconds.\n"
        );
        let left = std::fs::read_to_string(&path).unwrap();
        assert!(left.contains("handle = \"thumbs\"") && !left.contains("handle = \"scene\""), "{left}");
    }

    // install-macos.sh --alone's job as plistlib writes it, and install-linux.sh --alone's unit
    const NODE_PLIST: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>EnvironmentVariables</key>\n\t<dict>\n\t\t<key>MB_NODE_LOG</key>\n\t\t<string>info</string>\n\t\t<key>PATH</key>\n\t\t<string>/h/.local/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>\n\t</dict>\n\t<key>KeepAlive</key>\n\t<true/>\n\t<key>Label</key>\n\t<string>ai.aurelio.messageboard.node</string>\n\t<key>ProcessType</key>\n\t<string>Interactive</string>\n\t<key>ProgramArguments</key>\n\t<array>\n\t\t<string>/h/.local/bin/pointman-node</string>\n\t\t<string>run</string>\n\t\t<string>--name</string>\n\t\t<string>studio-rust</string>\n\t\t<string>--kinds</string>\n\t\t<string>all</string>\n\t\t<string>--reports</string>\n\t\t<string>--extensions</string>\n\t</array>\n\t<key>RunAtLoad</key>\n\t<true/>\n\t<key>StandardErrorPath</key>\n\t<string>/h/Library/Logs/message-board-node.log</string>\n\t<key>StandardOutPath</key>\n\t<string>/h/Library/Logs/message-board-node.log</string>\n\t<key>ThrottleInterval</key>\n\t<integer>5</integer>\n</dict>\n</plist>\n";
    const NODE_UNIT: &str = "[Unit]\nDescription=Pointman node (Rust): one stream to core, terminals from the apps, resident sessions\nAfter=network-online.target\n\n[Service]\nExecStart=%h/.local/bin/pointman-node run --name nixos-rust --kinds all --reports --extensions\nEnvironment=MB_NODE_LOG=info\nEnvironment=PATH=%h/.local/bin:/etc/profiles/per-user/%u/bin:/run/current-system/sw/bin:/usr/local/bin:/usr/bin:/bin\nRestart=always\nRestartSec=5\n# only the node: its sessions' keepers (resident sessions, terminals) outlive a restart, as they do on a Mac\nKillMode=process\n# a browser or build killed for memory in here mustn't stop the node (systemd's default does)\nOOMPolicy=continue\n\n[Install]\nWantedBy=default.target\n";
    // config.py's write_template
    const AGENT_TOML_HEAD: &str = "# This machine's node: core's address, its token, and the folder `pointman push` publishes from.\nserver = \"https://core.example\"\ntoken = \"mbn_t\"\nroot = \"/h/work\"\n\n# Folder or file names to skip anywhere in the tree (shell-style patterns).\nextra_ignore = []\n";
    const AGENT_TOML_TAIL: &str = "# Raw camera footage is long and heavy: smaller proxies.\n[[rules]]\nmatch = \"*/raw/*\"\nvideo = { height = 720, bitrate = \"2500k\" }\n";

    /// `--kinds all` (thread 6653 [7761]): a build's own list, so a new kind reaches the node on its next
    /// start; and `upgrade` writes again a service file from before, keeping its name, and loads it.
    #[test]
    fn an_older_service_file_is_written_again_with_its_name_and_loaded() {
        let given = expand_kinds(vec!["all".into(), "extra".into()]);
        assert_eq!(given.len(), NODE_KINDS.len() + 1);
        assert!(given.contains(&"terminal.drive".to_string()) && given.last().unwrap() == "extra");
        assert!(given.contains(&"call.relay".to_string()), "a node says it takes relayed call sessions");
        assert_eq!(expand_kinds(vec!["node_ping".into()]), ["node_ping"]);
        assert_eq!(service_name_in(NODE_PLIST).as_deref(), Some("studio-rust"));
        assert_eq!(service_name_in(NODE_UNIT).as_deref(), Some("nixos-rust"));
        let old = NODE_KINDS[..NODE_KINDS.len() - 1].join(",");
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();

        // a Mac: install's job from before, with a name of its own
        let home = scratch("refresh-mac");
        let p = places(&home, true);
        let agents = home.join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents).unwrap();
        let plist = agents.join("ai.aurelio.messageboard.node.plist");
        let before = node_plist(&p, "my-mac").replace("<string>all</string>", &format!("<string>{old}</string>"));
        std::fs::write(&plist, &before).unwrap();
        let (mut m, mut out) = (Fake::default(), Vec::new());
        assert!(refresh_service(&p, &mut m, &mut out).unwrap());
        assert_eq!(std::fs::read_to_string(&plist).unwrap(), node_plist(&p, "my-mac"));
        let target = "gui/501/ai.aurelio.messageboard.node";
        assert_eq!(
            m.ran,
            [
                s(&["launchctl", "bootout", target]),
                s(&["launchctl", "print", target]),
                s(&["launchctl", "bootstrap", "gui/501", plist.to_str().unwrap()])
            ]
        );
        assert!(text(out).contains("is written as install writes it now (`--kinds all`)"));
        // as install writes it: nothing to do
        let mut m = Fake::default();
        assert!(!refresh_service(&p, &mut m, &mut Vec::new()).unwrap() && m.ran.is_empty());
        // a link (home-manager, Nix) is someone else's: said, and left
        let elsewhere = home.join("managed.plist");
        std::fs::write(&elsewhere, &before).unwrap();
        std::fs::remove_file(&plist).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &plist).unwrap();
        let (mut m, mut out) = (Fake::default(), Vec::new());
        assert!(!refresh_service(&p, &mut m, &mut out).unwrap() && m.ran.is_empty());
        assert!(text(out).contains("it's a link to a file managed elsewhere"));
        assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), before);
        // made by hand, with no --name: left, quietly
        std::fs::remove_file(&plist).unwrap();
        std::fs::write(&plist, "<plist><array><string>/x/pointman-node</string><string>run</string></array></plist>")
            .unwrap();
        let (mut m, mut out) = (Fake::default(), Vec::new());
        assert!(!refresh_service(&p, &mut m, &mut out).unwrap() && m.ran.is_empty() && out.is_empty());

        // Linux: the unit, reloaded and restarted
        let home = scratch("refresh-linux");
        let p = places(&home, false);
        let units = home.join(".config/systemd/user");
        std::fs::create_dir_all(&units).unwrap();
        let unit = units.join("pointman-rust-node.service");
        std::fs::write(&unit, systemd_unit("box").replace("--kinds all", &format!("--kinds {old}"))).unwrap();
        let mut m = Fake::default();
        assert!(refresh_service(&p, &mut m, &mut Vec::new()).unwrap());
        assert_eq!(std::fs::read_to_string(&unit).unwrap(), systemd_unit("box"));
        assert_eq!(
            m.ran,
            [
                s(&["systemctl", "--user", "daemon-reload"]),
                s(&["systemctl", "--user", "restart", "pointman-rust-node"])
            ]
        );
        // no service file at all: nothing
        let empty = scratch("refresh-none");
        assert!(!refresh_service(&places(&empty, true), &mut Fake::default(), &mut Vec::new()).unwrap());
    }

    #[test]
    fn service_files_as_the_installers_write_them() {
        assert_eq!(node_plist(&places(Path::new("/h"), true), "studio-rust"), NODE_PLIST);
        assert_eq!(systemd_unit("nixos-rust"), NODE_UNIT);
        // MB-1240: a test browser killed for memory must not stop the node, however the unit was written
        let script = include_str!("../../packaging/install-linux.sh");
        for unit in [NODE_UNIT, script] {
            assert!(unit.contains("\nOOMPolicy=continue\n"), "{unit}");
        }
        let escaped = plist_xml(Plist::Str("/h/work & <stuff>".into()));
        assert!(escaped.contains("<string>/h/work &amp; &lt;stuff&gt;</string>"), "{escaped}");
        let t = template("https://core.example", "mbn_t", None, Path::new("/h/work"));
        assert!(t.starts_with(AGENT_TOML_HEAD) && t.ends_with(AGENT_TOML_TAIL), "{t}");
        assert_eq!(t.len(), 508);
    }

    fn no_devices() -> (impl FnMut() -> Option<Vec<Value>>, impl FnMut(&str) -> bool) {
        (|| Some(vec![]), |_: &str| panic!("nothing to pin"))
    }

    #[test]
    fn init_writes_agent_toml_and_installs_the_rust_nodes_service() {
        let home = scratch("init");
        let p = places(&home, true);
        let work = home.join("work");
        std::fs::create_dir_all(&work).unwrap();
        let bin = home.join(".local/bin/pointman-node");
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "").unwrap();
        let agents = home.join("Library/LaunchAgents");
        let (mut listed, mut pin) = no_devices();
        let mut m = Fake { said: vec![("scutil --get".into(), "studio\n".into())], ..Default::default() };
        let mut out = Vec::new();
        let a = Init {
            node: Some("render-2"),
            server: Some("https://core.example"),
            token: Some("mbn_t"),
            root: Some("~/work/"),
            force: false,
            no_service: false,
            trust_device: &[],
            pin: None,
        };
        let trust = Trust { listed: &mut listed, pin: &mut pin };
        assert!(init(&a, &p, &mut m, &mut out, trust).unwrap());

        // the name before the first table, as config.py's set_name puts it
        let toml = std::fs::read_to_string(&p.agent_toml).unwrap();
        let want = template("https://core.example", "mbn_t", None, &work).replacen(
            "\n[video]\n",
            "\n# this node, as `--nodes` names it\nname = \"render-2\"\n\n[video]\n",
            1,
        );
        assert_eq!(toml, want);
        assert_eq!(std::fs::metadata(&p.agent_toml).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(node_here(&p.agent_toml).unwrap(), "render-2");

        // the Rust node's job, as the installers' --alone
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let rust = "gui/501/ai.aurelio.messageboard.node";
        let job = agents.join("ai.aurelio.messageboard.node.plist");
        assert_eq!(
            m.ran,
            [
                s(&["launchctl", "print", "gui/501/ai.aurelio.pointman.node"]),
                s(&["scutil", "--get", "LocalHostName"]),
                s(&["launchctl", "bootout", rust]),
                s(&["launchctl", "print", rust]),
                s(&["launchctl", "bootstrap", "gui/501", job.to_str().unwrap()]),
            ]
        );
        assert_eq!(std::fs::read_to_string(&job).unwrap(), node_plist(&p, "studio-rust"));
        assert!(super::super::extensions::is_rust_link(&bin.with_file_name("pointman")));
        assert!(home.join("Library/Logs").is_dir());
        assert_eq!(
            text(out),
            format!(
                "wrote {}\nNo phone or Mac of yours has its app set up yet. Once one has, pointman init \
                 --trust-device <fingerprint> pins it here (it's under Settings › This device)\nuv {} → {}\n\
                 `pointman` is the Rust build now\nrunning ai.aurelio.messageboard.node: {}, taking {}; log: {}\n\
                 Then make this machine's key, to be let in like a device: {}\n",
                p.agent_toml.display(),
                crate::uv::VERSION,
                home.join(".local/share/message-board/bin/uv").display(),
                bin.display(),
                NODE_KINDS.join(","),
                home.join("Library/Logs/message-board-node.log").display(),
                super::super::sudo_pointman("machine key")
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
            init(&a, &p, m, &mut Vec::new(), Trust { listed, pin }).map_err(|e| e.to_string())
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
            init(&a, &p, &mut m, &mut Vec::new(), Trust { listed: &mut listed, pin: &mut pin }).unwrap_err().to_string()
        };
        let needs = "pointman init needs --server (your core's address) and --token (this node's token). For a board on \
             this machine, run the install line or `pointman up` again: it sets the node up itself";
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
        // --no-service only writes agent.toml
        std::fs::remove_file(&job).unwrap();
        assert!(again(None, true, &mut m, &mut listed, &mut pin).unwrap());
        assert!(m.ran.is_empty() && node_here(&p.agent_toml).unwrap() == config::short_hostname().unwrap());
        assert!(!job.exists());
    }

    /// `pointman join` (MB-1012): agent.toml keeps the board's pin beside its server, owner-only, where the node's
    /// clients read it; without one, the file is as it always was.
    #[test]
    fn a_joined_boards_pin_is_kept_owner_only_beside_its_server() {
        use std::os::unix::fs::PermissionsExt;
        let home = scratch("joined");
        let path = home.join("agent.toml");
        let pin = crate::pinned::tests::PIN;
        write_template(&path, "https://192.168.1.20:8443", "mbn_t", Some(pin), Path::new("/h/work")).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let kept = crate::pinned::Pin::in_file(&path).unwrap().unwrap();
        assert_eq!((kept.server.as_str(), kept.pin.as_str()), ("https://192.168.1.20:8443", pin));
        assert!(super::super::board_from(&std::fs::read_to_string(&path).unwrap()).is_ok());
        let plain = template("https://core.example", "mbn_t", None, Path::new("/h/work"));
        assert!(!plain.contains("pin"));
    }

    #[test]
    fn init_asks_for_the_root_and_on_linux_installs_the_unit() {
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
            pin: None,
        };
        // nobody at the terminal: a root is needed
        let mut m = Fake::default();
        let r = init(&a, &p, &mut m, &mut Vec::new(), Trust { listed: &mut listed, pin: &mut pin });
        assert_eq!(
            r.unwrap_err().to_string(),
            "pass --root <folder>: the folder whose new work this machine publishes"
        );
        assert!(!p.agent_toml.exists());
        let mut m = Fake { tty: true, typed: vec!["  ~/gone ".into()], ..Default::default() };
        let r = init(&a, &p, &mut m, &mut Vec::new(), Trust { listed: &mut listed, pin: &mut pin });
        assert_eq!(r.unwrap_err().to_string(), format!("no folder at {}", home.join("gone").display()));
        assert_eq!(m.asked, ["Which folder's work should this machine publish? "]);

        // no Rust node yet: agent.toml's written, and it says where the node comes from
        let mut m = Fake { tty: true, typed: vec!["~/work".into()], ..Default::default() };
        let r = init(&a, &p, &mut m, &mut Vec::new(), Trust { listed: &mut listed, pin: &mut pin });
        let bin = home.join(".local/bin/pointman-node");
        let no_bin = format!("no {}: `pointman upgrade` puts the Rust node there, then run this again", bin.display());
        assert_eq!(r.unwrap_err().to_string(), no_bin);
        assert!(p.agent_toml.exists() && m.ran.is_empty());

        // with it: the Rust node's unit
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "").unwrap();
        let units = home.join(".config/systemd/user");
        let mut m = Fake { said: vec![("loginctl show-user".into(), "yes\n".into())], ..Default::default() };
        let mut out = Vec::new();
        let a = Init { force: true, root: Some("~/work"), ..a };
        assert!(init(&a, &p, &mut m, &mut out, Trust { listed: &mut listed, pin: &mut pin }).unwrap());
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            m.ran,
            [
                s(&["systemctl", "--user", "daemon-reload"]),
                s(&["systemctl", "--user", "enable", "pointman-rust-node"]),
                s(&["systemctl", "--user", "restart", "pointman-rust-node"]),
                s(&["loginctl", "show-user", "501", "-p", "Linger", "--value"]),
            ]
        );
        let name = format!("{}-rust", config::short_hostname().unwrap());
        assert_eq!(std::fs::read_to_string(units.join("pointman-rust-node.service")).unwrap(), systemd_unit(&name));
        assert!(text(out).ends_with(&format!(
            "running pointman-rust-node: {}, taking {}; log: journalctl --user -u pointman-rust-node -f\nThen make \
             this machine's key, to be let in like a device: {}\n",
            bin.display(),
            NODE_KINDS.join(","),
            super::super::sudo_pointman("machine key")
        )));

        // again, as `node service install`, with lingering off: turned on, and said
        let mut m = Lingers::default();
        let mut out = Vec::new();
        service("install", &p, &mut m, &mut out).unwrap();
        assert_eq!(m.0.ran.len(), 6);
        // (on NixOS, where the tests may run, the line says how to keep it too)
        let user = std::env::var("USER").unwrap_or_else(|_| "501".into());
        let keep = if crate::health::linger::nixos() {
            format!("; declare users.users.{user}.linger = true; so a rebuild keeps it")
        } else {
            String::new()
        };
        assert!(text(out).ends_with(&format!(
            "-f\nlingering is on now (loginctl enable-linger): the node runs on after you log out{keep}\n"
        )));
        // systemd that can't be reached says so
        let fail = vec![("systemctl --user".into(), "Failed to connect to bus: No medium found\n".into())];
        let mut m = Fake { fail, ..Default::default() };
        let err = service("install", &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert_eq!(err, "systemctl failed: Failed to connect to bus: No medium found");
    }

    /// A device as core lists it, with a real key: its fingerprint is worked out from that.
    fn listed_device(seed: u8, name: &str, state: &str, by: Option<&str>, on: &[&str]) -> (Value, String) {
        use base64::Engine;
        let sk = p256::ecdsa::SigningKey::from_slice(&[seed; 32]).unwrap();
        let key =
            base64::engine::general_purpose::STANDARD.encode(sk.verifying_key().to_sec1_point(false).as_bytes());
        let fp = crate::signed::fingerprint(&key).unwrap();
        let d = json!({"fingerprint": "0000-0000-0000-0000", "key": key, "name": name, "state": state,
                       "approved_by": by, "roots_on": on});
        (d, fp)
    }

    #[test]
    fn init_pins_your_networks_first_device() {
        let home = scratch("trust");
        let allow = home.join("node-allow.toml");
        // the first device: in, with no join, and pinned on every machine (core lists them oldest first)
        let (old, _) = listed_device(1, "Old iPad", "waiting", None, &[]);
        let (by_hand, by_hand_fp) = listed_device(4, "iPhone 2", "root", None, &["mac-m4"]);
        let (mac, mac_fp) = listed_device(2, "Mac", "root", None, &["nixos", "mac-m4"]);
        let (phone, _) = listed_device(3, "iPhone", "joined", Some(&mac_fp), &[]);
        let network = vec![old.clone(), by_hand.clone(), mac.clone(), phone];
        let pinned = std::cell::RefCell::new(Vec::<String>::new());
        let mut pin = |fp: &str| {
            pinned.borrow_mut().push(fp.to_string());
            !fp.starts_with('X')
        };
        // named: each is pinned without asking (all of them, even after one fails)
        let mut m = Fake::default();
        let named = ["XXXX".to_string(), mac_fp.clone()];
        let ok = trust_devices(&named, &allow, &mut m, &mut Vec::new(), Trust { listed: &mut || None, pin: &mut pin });
        assert!(!ok.unwrap());
        assert_eq!(*pinned.borrow(), named);
        pinned.borrow_mut().clear();

        // nobody at the terminal: the first device and how to pin it, none of the others
        let mut out = Vec::new();
        let mut l = || Some(network.clone());
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut l, pin: &mut pin }).unwrap());
        assert_eq!(
            text(out),
            format!(
                "Your devices work here once this machine trusts your network's first device, Mac ({mac_fp}). \
                 Compare its fingerprint with Settings › This device on it, then: pointman init --trust-device \
                 {mac_fp}\n"
            )
        );
        // at a terminal: asked once, about it alone
        let mut m = Fake { tty: true, typed: vec!["y".into()], ..Default::default() };
        let mut out = Vec::new();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut l, pin: &mut pin }).unwrap());
        assert_eq!(m.asked, [format!("Trust Mac ({mac_fp}) here? [y/N] ")]);
        assert_eq!(*pinned.borrow(), [mac_fp.as_str()]);
        assert!(text(out).starts_with("Your devices work here once this machine trusts your network's first device."));
        // a no: said what that means
        let mut m = Fake { tty: true, typed: vec!["n".into()], ..Default::default() };
        let mut out = Vec::new();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut l, pin: &mut pin }).unwrap());
        assert_eq!(m.asked.len(), 1);
        assert!(text(out).ends_with("Not pinned: nothing from your devices opens here until init pins Mac\n"));

        // two pinned on every machine with no join: not settled, so both are offered and neither picked
        let (both, both_fp) = listed_device(4, "iPhone 2", "root", None, &["mac-m4", "nixos"]);
        let mut two = || Some(vec![both.clone(), mac.clone()]);
        let mut m = Fake { tty: true, typed: vec!["n".into(), "y".into()], ..Default::default() };
        let mut out = Vec::new();
        pinned.borrow_mut().clear();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut two, pin: &mut pin }).unwrap());
        assert_eq!(
            m.asked,
            [format!("Trust iPhone 2 ({both_fp}) here? [y/N] "), format!("Trust Mac ({mac_fp}) here? [y/N] ")]
        );
        assert_eq!(*pinned.borrow(), [mac_fp.as_str()]);
        let said = text(out);
        assert!(
            said.starts_with(
                "iPhone 2 and Mac are each pinned on every machine without being let in, so your network's first \
                 device isn't settled. Pin the one that is: compare its fingerprint with Settings › This device on \
                 it.\n"
            ),
            "{said}"
        );
        // none pinned everywhere: each that's in without a join is offered; nobody there, listed
        let (apart, _) = listed_device(2, "Mac", "root", None, &["nixos"]);
        let mut split = || Some(vec![old.clone(), by_hand.clone(), apart.clone()]);
        let mut m = Fake::default();
        let mut out = Vec::new();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut split, pin: &mut pin }).unwrap());
        assert_eq!(
            text(out),
            format!(
                "No device of yours is pinned on every machine yet, so your network's first device isn't settled. \
                 Pin the one that is: compare its fingerprint with Settings › This device on it. Then: pointman \
                 init --trust-device <fingerprint>\n  {by_hand_fp}  iPhone 2\n  {mac_fp}  Mac\n"
            )
        );

        // none in yet: offered in turn until a yes, which becomes the first device
        let (a, _) = listed_device(5, "", "waiting", None, &[]);
        let (b, b_fp) = listed_device(6, "iPhone", "waiting", None, &[]);
        let mut fresh = || Some(vec![a.clone(), b.clone()]);
        let mut m = Fake { tty: true, typed: vec!["".into(), "yes".into()], ..Default::default() };
        let mut out = Vec::new();
        pinned.borrow_mut().clear();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut fresh, pin: &mut pin }).unwrap());
        assert_eq!(m.asked.len(), 2);
        assert!(m.asked[0].starts_with("Trust a device ("), "{:?}", m.asked);
        assert_eq!(*pinned.borrow(), [b_fp]);
        assert!(text(out).ends_with(
            "iPhone is your network's first device: your others join from it (Settings › Devices › Let in)\n"
        ));
        let mut m = Fake { tty: true, typed: vec![], ..Default::default() };
        let mut out = Vec::new();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut fresh, pin: &mut pin }).unwrap());
        assert!(text(out).ends_with("None pinned: nothing from your devices opens here until init pins one\n"));
        // core didn't answer; none set up yet
        let mut out = Vec::new();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut || None, pin: &mut pin }).unwrap());
        assert_eq!(
            text(out),
            "(core didn't list your devices: nothing from them opens here until init pins your first device)\n"
        );
        let mut out = Vec::new();
        assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut || Some(vec![]), pin: &mut pin })
            .unwrap());
        assert!(text(out).starts_with("No phone or Mac of yours has its app set up yet."));

        // the first device pinned here already: nothing to ask; nor while unsettled, with one of them pinned
        std::fs::write(
            &allow,
            format!(
                "workspace = \"ws_1\"\n[[devices]]\nname = \"Mac\"\nkey = \"{}\"\nfingerprint = \"{mac_fp}\"\n",
                mac["key"].as_str().unwrap()
            ),
        )
        .unwrap();
        for list in [network.clone(), vec![both.clone(), mac.clone()]] {
            let mut m = Fake { tty: true, typed: vec!["y".into()], ..Default::default() };
            let mut out = Vec::new();
            let mut l = || Some(list.clone());
            assert!(trust_devices(&[], &allow, &mut m, &mut out, Trust { listed: &mut l, pin: &mut pin }).unwrap());
            assert!(out.is_empty() && m.asked.is_empty());
        }
    }

    #[test]
    fn init_makes_the_machines_key_with_sudo() {
        let exe = Path::new("/home/j/.local/bin/pointman-node");
        let sudo = || Ok(PathBuf::from("/run/wrappers/bin/sudo"));
        // at a terminal: sudo at its fixed place runs it, and what it said is passed on
        let said =
            vec![("/run/wrappers/bin/sudo /home/j/.local/bin/pointman-node".into(), "Made studio's key\n".into())];
        let mut m = Fake { tty: true, said, ..Default::default() };
        let mut out = Vec::new();
        machine_key(exe, sudo(), &mut m, &mut out).unwrap();
        assert_eq!(m.ran, [vec!["/run/wrappers/bin/sudo", "/home/j/.local/bin/pointman-node", "machine", "key"]]);
        assert_eq!(
            text(out),
            "This machine's own key is root's: sudo asks for your password to make it.\nMade studio's key\n"
        );
        // sudo said no: how to do it later, and init goes on
        let fail = vec![("/run/wrappers/bin/sudo".into(), "sudo: 3 incorrect password attempts\n".into())];
        let mut m = Fake { tty: true, fail, ..Default::default() };
        let mut out = Vec::new();
        machine_key(exe, sudo(), &mut m, &mut out).unwrap();
        assert!(text(out).ends_with(
            "sudo /home/j/.local/bin/pointman-node machine key didn't: sudo: 3 incorrect password attempts (run it \
             yourself later)\n"
        ));
        // no sudo of root's at a fixed place: nothing run, and why
        let mut m = Fake { tty: true, ..Default::default() };
        let mut out = Vec::new();
        machine_key(exe, Err("no sudo of root's at /no/such/sudo".into()), &mut m, &mut out).unwrap();
        assert!(m.ran.is_empty());
        assert_eq!(
            text(out),
            "Not making this machine's key here (no sudo of root's at /no/such/sudo): run sudo \
             /home/j/.local/bin/pointman-node machine key yourself\n"
        );
        // nobody at the terminal: nothing run, what to run
        let mut m = Fake::default();
        let mut out = Vec::new();
        machine_key(exe, sudo(), &mut m, &mut out).unwrap();
        assert!(m.ran.is_empty());
        assert_eq!(
            text(out),
            "Then make this machine's key, to be let in like a device: sudo /home/j/.local/bin/pointman-node machine \
             key\n"
        );
    }

    /// A `sudo` earlier on PATH (an agent running as you can put one there) is never the one init runs.
    #[cfg(unix)]
    #[test]
    fn init_never_runs_a_sudo_on_path() {
        let dir = scratch("path-sudo");
        let fake = dir.join("sudo");
        std::fs::write(&fake, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut dirs = vec![dir.clone()];
        dirs.extend(std::env::split_paths(&path));
        std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
        let sudo = super::super::approve::system_sudo(&super::super::approve::SUDO);
        std::env::set_var("PATH", path);
        std::fs::remove_dir_all(&dir).unwrap();
        let mut m = Fake { tty: true, ..Default::default() };
        let mut out = Vec::new();
        machine_key(Path::new("/home/j/.local/bin/pointman-node"), sudo, &mut m, &mut out).unwrap();
        match m.ran.first() {
            Some(argv) => assert!(super::super::approve::SUDO.contains(&argv[0].as_str()), "{argv:?}"),
            None => assert!(text(out).contains("no sudo of root's at /usr/bin/sudo"), "nothing ran and no why"),
        }
    }

    #[test]
    fn the_service_is_installed_again_and_removed() {
        let home = scratch("remove");
        let mut p = places(&home, true);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let bin = home.join(".local/bin/pointman-node");
        // installing needs agent.toml, and the Rust node `pointman upgrade` puts in place
        let mut m = Fake::default();
        let err = service("install", &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert!(err.starts_with("No agent config at "), "{err}");
        std::fs::create_dir_all(p.agent_toml.parent().unwrap()).unwrap();
        std::fs::write(&p.agent_toml, "server = \"https://c\"\n\n[video]\nheight = 1080\n").unwrap();
        let err = service("install", &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert_eq!(
            err,
            format!("no {}: `pointman upgrade` puts the Rust node there, then run this again", bin.display())
        );
        assert!(m.ran.is_empty());
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "").unwrap();
        // the Python package's own `pointman`: it becomes this build
        std::fs::write(bin.with_file_name("pointman"), "#!python").unwrap();
        let mut out = Vec::new();
        service("install", &p, &mut m, &mut out).unwrap();
        assert_eq!(std::fs::read_link(bin.with_file_name("pointman")).unwrap(), Path::new("pointman-node"));
        let toml = std::fs::read_to_string(&p.agent_toml).unwrap();
        assert_eq!(toml, "server = \"https://c\"\n\n[video]\nheight = 1080\n");
        let plist = home.join("Library/LaunchAgents/ai.aurelio.messageboard.node.plist");
        let name = format!("{}-rust", config::short_hostname().unwrap());
        assert_eq!(std::fs::read_to_string(&plist).unwrap(), node_plist(&p, &name));
        assert_eq!(
            text(out),
            format!(
                "`pointman` is the Rust build now\nrunning ai.aurelio.messageboard.node: {}, taking {}; log: {}\n",
                bin.display(),
                NODE_KINDS.join(","),
                home.join("Library/Logs/message-board-node.log").display()
            )
        );
        // again: nothing more to move, and launchd still letting go of the old job is tried again
        let fail = "Bootstrap failed: 5: Input/output error\n";
        let mut m = Fake { fail: vec![("launchctl bootstrap".into(), fail.into())], ..Default::default() };
        let mut out = Vec::new();
        let err = service("install", &p, &mut m, &mut out).unwrap_err().to_string();
        assert_eq!(
            err,
            "ai.aurelio.messageboard.node didn't start: launchctl bootstrap failed: Bootstrap failed: 5: Input/output \
             error"
        );
        assert_eq!((m.ran.len(), m.slept, out.is_empty()), (7, Duration::from_secs(6), true));

        // removed: the job, never the binary
        let mut m = Fake::default();
        let mut out = Vec::new();
        service("remove", &p, &mut m, &mut out).unwrap();
        assert_eq!(
            text(out),
            format!("stopped and removed ai.aurelio.messageboard.node ({} is left in place)\n", bin.display())
        );
        assert!(!plist.exists() && bin.exists());
        let target = "gui/501/ai.aurelio.messageboard.node";
        assert_eq!(m.ran, [s(&["launchctl", "bootout", target]), s(&["launchctl", "print", target])]);
        // and off a Mac, the unit
        p.mac = false;
        let unit = home.join(".config/systemd/user/pointman-rust-node.service");
        std::fs::create_dir_all(unit.parent().unwrap()).unwrap();
        std::fs::write(&unit, "x").unwrap();
        let mut m = Fake::default();
        let mut out = Vec::new();
        service("remove", &p, &mut m, &mut out).unwrap();
        assert_eq!(text(out), format!("stopped and removed pointman-rust-node ({} is left in place)\n", bin.display()));
        assert!(!unit.exists());
        assert_eq!(
            m.ran,
            [
                s(&["systemctl", "--user", "disable", "--now", "pointman-rust-node"]),
                s(&["systemctl", "--user", "daemon-reload"])
            ]
        );
    }

    #[test]
    fn the_apps_node_takes_over_from_the_one_init_set_up() {
        let home = scratch("takeover");
        let p = places(&home, true);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let agents = home.join("Library/LaunchAgents");
        let plist = agents.join("ai.aurelio.messageboard.node.plist");
        // none set up: nothing to do
        let mut m = Fake::default();
        let mut out = Vec::new();
        take_over(&p, &mut m, &mut out).unwrap();
        assert!(m.ran.is_empty() && out.is_empty());
        // init's job: stopped for good, its plist kept as .off
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(&plist, node_plist(&p, "studio-rust")).unwrap();
        take_over(&p, &mut m, &mut out).unwrap();
        let rust = "gui/501/ai.aurelio.messageboard.node";
        assert_eq!(m.ran, [s(&["launchctl", "bootout", rust]), s(&["launchctl", "print", rust])]);
        let off = agents.join("ai.aurelio.messageboard.node.plist.off");
        assert!(!plist.exists() && std::fs::read_to_string(&off).unwrap() == node_plist(&p, "studio-rust"));
        assert_eq!(
            text(out),
            format!(
                "the Pointman app's node took over from ai.aurelio.messageboard.node: it's stopped, and its plist is {}\n",
                off.display()
            )
        );
        // a link (home-manager, Nix) is someone else's: said, and left running
        std::os::unix::fs::symlink(&off, &plist).unwrap();
        let mut m = Fake::default();
        let mut out = Vec::new();
        take_over(&p, &mut m, &mut out).unwrap();
        assert!(m.ran.is_empty() && std::fs::symlink_metadata(&plist).unwrap().file_type().is_symlink());
        assert!(text(out).ends_with(
            "is a link to a file managed elsewhere, so it's left: turn that node off there, or two nodes run here\n"
        ));
    }

    #[test]
    fn no_service_is_installed_while_the_app_runs_the_node() {
        let home = scratch("appnode");
        let p = places(&home, true);
        std::fs::create_dir_all(p.agent_toml.parent().unwrap()).unwrap();
        std::fs::write(&p.agent_toml, "server = \"https://c\"\n").unwrap();
        let bin = home.join(".local/bin/pointman-node");
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, "").unwrap();
        let mut m = AppNode::default();
        let err = service("install", &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert_eq!(
            err,
            "the Pointman app runs this Mac's node (ai.aurelio.pointman.node): turn it off under Pointman's Settings › \
             Agents & Extensions › This Mac first, or two nodes would run"
        );
        assert!(!home.join("Library/LaunchAgents/ai.aurelio.messageboard.node.plist").exists());
        assert_eq!(m.0.ran.len(), 1);
        // off a Mac there's no app to ask
        assert!(!app_runs_node(&places(&home, false), &mut AppNode::default()));
    }

    #[test]
    fn the_apps_node_makes_the_config_folder_and_waits_for_init() {
        // a new Mac: no ~/.config at all; the app's init writes agent.toml on the third look
        struct AppInit<'a>(&'a Path, u32);
        impl Machine for AppInit<'_> {
            fn run(&mut self, _: &[String]) -> std::io::Result<Ran> {
                unreachable!("waiting runs nothing")
            }
            fn tty(&self) -> bool {
                false
            }
            fn ask(&mut self, _: &str) -> Option<String> {
                None
            }
            fn sleep(&mut self, _: Duration) {
                self.1 += 1;
                if self.1 == 3 {
                    std::fs::write(self.0, "server = \"https://c\"\n").unwrap();
                }
            }
        }
        let home = scratch("appwait");
        let p = places(&home, true);
        assert!(!home.join(".config").exists());
        let mut m = AppInit(&p.agent_toml, 0);
        let mut out = Vec::new();
        wait_for_setup(&p, &mut m, &mut out).unwrap();
        assert_eq!(m.1, 3);
        assert!(home.join(".config/pointman").is_dir() && p.agent_toml.exists());
        let toml = p.agent_toml.display();
        assert_eq!(
            text(out),
            format!("waiting for Pointman to set this Mac up ({toml})\n{toml} is there: the node starts\n")
        );
        // set up already: straight on
        let mut out = Vec::new();
        wait_for_setup(&p, &mut AppInit(&p.agent_toml, 0), &mut out).unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn init_reads_its_token_from_stdin() {
        assert_eq!(token_from(&mut "mb_abc\n".as_bytes()).unwrap(), "mb_abc");
        assert_eq!(token_from(&mut "  mb_abc  \r\nmore\n".as_bytes()).unwrap(), "mb_abc");
        assert_eq!(token_from(&mut "".as_bytes()).unwrap_err().to_string(), "--token -: no token on stdin");
    }

    #[test]
    fn the_apps_node_links_pointman_only_where_there_is_none() {
        let home = scratch("applink");
        let bin = home.join(".local/bin");
        let exe = home.join("Pointman.app/Contents/MacOS/pointman-node");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(&exe, "").unwrap();
        let none = std::ffi::OsStr::new("");
        let mut out = Vec::new();
        link_pointman(&bin, &exe, none, &mut out).unwrap();
        assert_eq!(std::fs::read_link(bin.join("pointman")).unwrap(), exe);
        // and `pm`, its short name, beside it (James, thread 4555 [17034])
        assert_eq!(std::fs::read_link(bin.join("pm")).unwrap(), Path::new("pointman"));
        assert_eq!(text(out), format!("`pointman` is {} now\n`pm` is `pointman` now\n", exe.display()));
        // a link to an app since moved goes; a `pointman` that's there stays
        let moved = home.join("Moved.app/Contents/MacOS/pointman-node");
        std::fs::create_dir_all(moved.parent().unwrap()).unwrap();
        std::fs::write(&moved, "").unwrap();
        std::fs::remove_file(&exe).unwrap();
        link_pointman(&bin, &moved, none, &mut Vec::new()).unwrap();
        assert_eq!(std::fs::read_link(bin.join("pointman")).unwrap(), moved);
        std::fs::remove_file(bin.join("pointman")).unwrap();
        std::os::unix::fs::symlink("pointman-node", bin.join("pointman")).unwrap();
        std::fs::write(bin.join("pointman-node"), "").unwrap();
        let mut out = Vec::new();
        link_pointman(&bin, &moved, none, &mut out).unwrap();
        assert!(super::super::extensions::is_rust_link(&bin.join("pointman")) && out.is_empty());
        // another `pm` on the PATH stays the one people get: none is made
        std::fs::remove_file(bin.join("pm")).unwrap();
        let other = home.join("other-bin");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("pm"), "").unwrap();
        let mut out = Vec::new();
        link_pointman(&bin, &moved, other.as_os_str(), &mut out).unwrap();
        assert!(bin.join("pm").symlink_metadata().is_err() && out.is_empty());
    }

    #[test]
    fn restart_restarts_each_node_service() {
        let home = scratch("restart");
        let mut p = places(&home, true);
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // the Rust node's job (with none, what init sets up, so its own error says so)
        let mut m = Fake::default();
        let mut out = Vec::new();
        restart(&Pick::Here, &p, &mut m, &mut out).unwrap();
        let app = s(&["launchctl", "print", "gui/501/ai.aurelio.pointman.node"]);
        assert_eq!(m.ran, [app.clone(), s(&["launchctl", "kickstart", "-k", "gui/501/ai.aurelio.messageboard.node"])]);
        assert_eq!(text(out), "The node is restarting: it's back in about 10 s, and woken runs carry on.\n");
        let mut m = Fake {
            fail: vec![("launchctl kickstart".into(), "Could not find service\n".into())],
            ..Default::default()
        };
        let err = restart(&Pick::Here, &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert_eq!(err, "pointman restart: Could not find service");
        assert_eq!(m.ran.len(), 2);
        // the Pointman app's node, when the app runs it
        let mut m = AppNode::default();
        restart(&Pick::Here, &p, &mut m, &mut Vec::new()).unwrap();
        assert_eq!(m.0.ran, [app, s(&["launchctl", "kickstart", "-k", "gui/501/ai.aurelio.pointman.node"])]);

        p.mac = false;
        let mut m = Fake::default();
        restart(&Pick::Here, &p, &mut m, &mut Vec::new()).unwrap();
        assert_eq!(m.ran, [s(&["systemctl", "--user", "restart", "pointman-rust-node"])]);
        // another node: not from here, yet
        std::fs::create_dir_all(p.agent_toml.parent().unwrap()).unwrap();
        std::fs::write(&p.agent_toml, "name = \"mac\"\n").unwrap();
        let mut m = Fake::default();
        let named = |n: &[&str]| Pick::Named(n.iter().map(|x| x.to_string()).collect());
        let err = restart(&named(&["mac", "nixos"]), &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert_eq!(err, "pointman restart --nodes nixos: this machine's node is mac, and restart can't reach another node from here yet");
        let err = restart(&Pick::All, &p, &mut m, &mut Vec::new()).unwrap_err().to_string();
        assert_eq!(err, "pointman restart --nodes all: restart can't reach other nodes from here yet: run it on each");
        assert!(m.ran.is_empty());
        restart(&named(&["mac"]), &p, &mut m, &mut Vec::new()).unwrap();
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
        let named = |n: &[&str]| Pick::Named(n.iter().map(|x| x.to_string()).collect());
        assert_eq!(names(status_lines(&s, "https://b", "studio", &Pick::Here, 1000.0).unwrap()), ["studio"]);
        assert_eq!(names(status_lines(&s, "https://b", "studio", &named(&["nixos"]), 1000.0).unwrap()), ["nixos"]);
        assert_eq!(
            names(status_lines(&s, "https://b", "studio", &named(&["nixos", "studio"]), 1000.0).unwrap()),
            ["nixos", "studio"]
        );
        assert_eq!(names(status_lines(&s, "https://b", "studio", &Pick::All, 1000.0).unwrap()), ["studio", "nixos"]);
        // this one hasn't reported under its name: every one
        assert_eq!(names(status_lines(&s, "https://b", "laptop", &Pick::Here, 1000.0).unwrap()), ["studio", "nixos"]);
        // one core doesn't know: a line of its own, the rest shown
        let lines = status_lines(&s, "https://b", "studio", &named(&["render", "nixos"]), 1000.0).unwrap();
        assert_eq!(names(lines.clone()), ["nixos"]);
        assert_eq!(lines.last().unwrap(), "render: core knows no node called that");
        assert_eq!(
            status_lines(&s, "https://b", "studio", &named(&["render"]), 1000.0).unwrap_err().to_string(),
            "core has no node called render (it knows studio, nixos)"
        );
        assert_eq!(
            status_lines(&s, "https://b", "studio", &Pick::Here, 1000.0).unwrap()[0],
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
                reply(t).map(|r| json!({"reply": r, "setup": null}))
            };
            let mut open = |h: &str| {
                opened.borrow_mut().push(h.to_string());
                Ok(())
            };
            let mut out = Vec::new();
            let with =
                SpawnWith { here: "studio", harnesses: &[], on_this_node: &on, run_command: &mut run, open: &mut open };
            let r = spawn(&a, with, m, &mut out);
            r.map(|_| text(out)).map_err(|e| e.to_string())
        };
        let words = |v: &[&str]| v.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        let spawning =
            |_: &str| Ok("Spawning **thumbs**: Codex CLI on studio, working in `~/agents/thumbs`".to_string());
        let mut m = Fake::default();
        let a = |rest: &'static [&str]| words(rest);
        let rest = a(&["Codex"]);
        let said =
            go(Spawn { name: "@Thumbs", rest: &rest, profile: None, node: None, no_open: false, channel: Some("ch_5") }, &mut m, &spawning)
                .unwrap();
        assert_eq!(said, "Spawning thumbs: Codex CLI on studio, working in `~/agents/thumbs`\n");
        // nobody at the terminal: it's not opened
        assert_eq!(*commands.borrow(), ["/spawn thumbs Codex studio"]);
        assert!(opened.borrow().is_empty() && m.slept.is_zero());

        // at a terminal, it's opened once this node has set it up
        let mut m = Fake { tty: true, ..Default::default() };
        here_now.set(false);
        let rest = a(&["~/x", "codex:o4-mini"]);
        let r = go(Spawn { name: "thumbs", rest: &rest, profile: None, node: None, no_open: false, channel: Some("ch_5") }, &mut m, &|t| {
            here_now.set(true);
            spawning(t)
        });
        assert!(r.is_ok());
        assert_eq!(commands.borrow().last().unwrap(), "/spawn thumbs codex:o4-mini studio ~/x");
        assert_eq!(*opened.borrow(), ["thumbs"]);
        assert_eq!(m.slept, Duration::ZERO);
        // already here: it just opens; --no-open refuses
        let r = go(Spawn { name: "thumbs", rest: &[], profile: None, node: None, no_open: false, channel: Some("ch_5") }, &mut m, &spawning);
        assert!(r.is_ok() && opened.borrow().len() == 2 && commands.borrow().len() == 2);
        let r = go(
            Spawn { name: "thumbs", rest: &[], profile: None, node: Some("studio"), no_open: true, channel: Some("ch_5") },
            &mut m,
            &spawning,
        );
        assert_eq!(r.unwrap_err(), "@thumbs already runs on this node (studio)");
        // on another node: core's, and nothing opens here
        let rest = a(&["nixos"]);
        let mut m = Fake { tty: true, ..Default::default() };
        let r = go(Spawn { name: "docs", rest: &rest, profile: None, node: None, no_open: false, channel: Some("ch_5") }, &mut m, &|_| {
            Ok("Spawning **docs**: Claude Code on nixos, …".into())
        });
        assert!(r.is_ok() && commands.borrow().last().unwrap() == "/spawn docs nixos" && opened.borrow().len() == 2);
        // core knows this machine by another name: it picks
        here_now.set(false);
        let r = go(Spawn { name: "docs", rest: &[], profile: None, node: None, no_open: true, channel: Some("ch_5") }, &mut m, &|t| {
            if t.contains("studio") {
                Err(anyhow!("server: no machine called 'studio'"))
            } else {
                Ok("Spawning docs: Claude Code on mac".into())
            }
        });
        assert_eq!(r.unwrap(), "Spawning docs: Claude Code on mac\n");
        assert_eq!(commands.borrow()[commands.borrow().len() - 2..], ["/spawn docs studio", "/spawn docs"]);
        let r = go(
            Spawn { name: "more", rest: &a(&["nixos"]), profile: None, node: None, no_open: false, channel: Some("ch_5") },
            &mut m,
            &|_| Err(anyhow!("no machine called 'nixos'")),
        );
        assert_eq!(r.unwrap_err(), "no machine called 'nixos'");
        // core spawns in a channel only: none given, core isn't asked
        let asked = commands.borrow().len();
        let r = go(
            Spawn { name: "x", rest: &a(&["nixos"]), profile: None, node: None, no_open: false, channel: None },
            &mut m,
            &spawning,
        );
        assert_eq!(r.unwrap_err(), "pointman spawn x: --channel ch_N, the channel its spawn card goes in");
        assert_eq!(commands.borrow().len(), asked);
        let r = go(
            Spawn { name: "x", rest: &a(&["a", "b", "c"]), profile: None, node: None, no_open: false, channel: Some("ch_5") },
            &mut m,
            &spawning,
        );
        assert_eq!(r.unwrap_err(), "pointman spawn <name> [harness] [node] [~/folder] [--profile <profile>]");
        // gemini goes to core as a type, and core's words come back (AGC-21)
        let no = "gemini can't run on a node yet: it comes with the ACP host (AGC-35)";
        let r = go(
            Spawn { name: "gem", rest: &a(&["gemini:pro", "nixos", "~/w"]), profile: None, node: None, no_open: true, channel: Some("ch_5") },
            &mut m,
            &|_| Err(anyhow!(no)),
        );
        assert_eq!(r.unwrap_err(), no);
        assert_eq!(commands.borrow().last().unwrap(), "/spawn gem gemini:pro nixos ~/w");
        // from a profile (AP1, MB-399), with --profile (thread 7431 [13557]): the flag goes as it is, last, and the
        // other words as without it; a profile's id among them is a node's name, and core says if it isn't
        let mut m = Fake::default();
        for (rest, said) in [
            (&[][..], "/spawn ux2 studio --profile loupe"),
            (&["codex:o4-mini", "~/w"], "/spawn ux2 codex:o4-mini studio ~/w --profile loupe"),
            (&["nixos", "claude"], "/spawn ux2 claude nixos --profile loupe"),
            (&["cairn"], "/spawn ux2 cairn --profile loupe"),
        ] {
            let sp = Spawn { name: "ux2", rest: &words(rest), profile: Some("loupe"), node: None, no_open: true, channel: Some("ch_5") };
            let r = go(sp, &mut m, &spawning);
            assert!(r.is_ok(), "{rest:?}");
            assert_eq!(commands.borrow().last().unwrap(), said);
        }
        let r =
            go(Spawn { name: "ux2", rest: &a(&["loupe"]), profile: None, node: None, no_open: true, channel: Some("ch_5") }, &mut m, &|_| {
                Err(anyhow!("server: loupe is an agent profile: /spawn ux2 --profile loupe"))
            });
        assert_eq!(r.unwrap_err(), "server: loupe is an agent profile: /spawn ux2 --profile loupe");
        assert_eq!(commands.borrow().last().unwrap(), "/spawn ux2 loupe");
        // set up too slowly: it says how to open it later
        let mut m = Fake { tty: true, ..Default::default() };
        let r = go(Spawn { name: "slow", rest: &[], profile: None, node: None, no_open: false, channel: Some("ch_5") }, &mut m, &|_| {
            Ok("Spawning slow: Claude Code on studio, …".into())
        });
        assert!(r
            .unwrap()
            .ends_with("This node hasn't set @slow up yet: `pointman spawn slow` opens it once it has.\n"));
        assert_eq!(m.slept, Duration::from_secs(90));
    }

    #[test]
    fn spawn_recognizes_a_catalogue_harness_installed_only_on_another_node() {
        let harnesses = vec!["grok".to_string(), "a-custom-harness".to_string()];
        for id in ["grok", "grok:fast", "a-custom-harness"] {
            let rest = vec![id.to_string(), "nixos".into(), "~/work".into()];
            let a = Spawn { name: "scout", rest: &rest, profile: None, node: None, no_open: true, channel: Some("ch_5") };
            let mut command = String::new();
            let mut run = |text: &str| {
                command = text.to_string();
                Ok(json!({"reply": "Spawning scout", "setup": null}))
            };
            let mut open = |_: &str| -> Result<()> { panic!("a remote agent doesn't open here") };
            let with = SpawnWith {
                here: "studio",
                harnesses: &harnesses,
                on_this_node: &|| false,
                run_command: &mut run,
                open: &mut open,
            };
            let mut machine = Fake::default();
            spawn(&a, with, &mut machine, &mut Vec::new()).unwrap();
            assert_eq!(command, format!("/spawn scout {id} nixos ~/work"));
            assert_eq!(machine.slept, Duration::ZERO);
        }
    }

    /// A spawn from a profile that needs setting up first (AP4, MB-402): core holds it on its setup card, so the
    /// command says who has the card and ends, with nothing to wait for or open here.
    #[test]
    fn a_spawn_waiting_on_its_setup_card_says_so_and_opens_nothing() {
        let opened = std::cell::Cell::new(false);
        let go = |answer: Value| {
            let on = || false;
            let mut run = |_: &str| Ok(answer.clone());
            let mut open = |_: &str| {
                opened.set(true);
                Ok(())
            };
            let with =
                SpawnWith { here: "studio", harnesses: &[], on_this_node: &on, run_command: &mut run, open: &mut open };
            let (mut m, mut out) = (Fake { tty: true, ..Default::default() }, Vec::new());
            let a = Spawn { name: "ux2", rest: &[], profile: Some("loupe"), node: None, no_open: false, channel: Some("ch_5") };
            spawn(&a, with, &mut m, &mut out).unwrap();
            (text(out), m.slept)
        };
        // core's reply says whose card it is (spawning.from_terminal), and nothing opens yet
        let reply = "Spawning **ux2** from the loupe profile: Claude Code on studio, working in `~/agents/ux2`.\n\n\
                     First, its setup waits for @james and @ana to approve it: install opendesign on studio.";
        let setup = json!({"approval": {"id": "apr_3"}, "decides": [{"id": "mem_1"}, {"id": "mem_4"}]});
        let (said, slept) = go(json!({"reply": reply, "setup": setup}));
        assert_eq!(said, format!("{}\n", reply.replace("**", "")));
        assert_eq!((slept, opened.get()), (Duration::ZERO, false));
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
            "[extension]\nid = \"karpathy\"\nname = \"Karpathy rules\"\nversion = \"0.1.0\"\n\n[behavior]\nskill = \"SKILL.md\"\n\n\
             [permissions]\nrules = [\"Bash(sheep:*)\", \"Bash(*)\"]\n",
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
             mcp_servers = [\"spacesheep\"]\n",
            folder.display()
        );
        let cfg = WakeConfig::parse(&wake, "claude", &home).unwrap();
        let mcp_dir = home.join("wake-mcp");
        let state = home.join("ext-state");
        let files =
            OpenFiles { claude_json: &claude_json, mcp_dir: &mcp_dir, extensions_dir: &ext, extension_state: &state };
        let relays = Relays { node: None, socket: home.join("node.sock"), socket_up: false, server: None };
        // core's servers for @scene here, each secret sealed to this machine's key
        let vault = crate::secrets::Vault::new(home.join("secret.key"), "studio".into(), home.clone());
        let public = vault.key().unwrap().public_key();
        let sealed = |name: &str, value: &str, id: i64| {
            let payload = json!({"kind": "env", "vars": {name: value}}).to_string();
            let sealed = pointman_vault::seal(payload.as_bytes(), &public, id, false).unwrap();
            (name.to_string(), Some(crate::mcp_records::Sealed { secret_id: id, sealed }))
        };
        let records = vec![
            crate::mcp_records::Record {
                name: "linear".into(),
                transport: "http".into(),
                url: Some("https://mcp.linear.app/mcp".into()),
                headers: [("Authorization".to_string(), "secret:LINEAR_KEY".to_string())].into(),
                secrets: [sealed("LINEAR_KEY", "Bearer lin_1", 41)].into(),
                ..Default::default()
            },
            crate::mcp_records::Record {
                name: "grafana".into(),
                transport: "stdio".into(),
                command: Some("uvx".into()),
                args: vec!["mcp-grafana".into()],
                env: [("GRAFANA_API_KEY".to_string(), "secret:GK".to_string())].into(),
                secrets: [sealed("GK", "glsa_1", 42)].into(),
                ..Default::default()
            },
            crate::mcp_records::Record {
                name: "notion".into(),
                transport: "http".into(),
                url: Some("https://mcp.notion.com/mcp".into()),
                auth: "oauth".into(),
                ..Default::default()
            },
        ];
        let exe = PathBuf::from("/bin/pointman-node");
        let workspace = Servers { records: &records, vault: Some(&vault), exe: &exe, socket: None };
        let plain = FromCore::default(); // no profile or notes
        let o = open_command("scene", "studio", &plain, &cfg, Path::new("/w/wake.toml"), &files, &relays, &workspace)
            .unwrap();
        assert_eq!(o.folder, folder);
        let argv = &o.argv;
        assert_eq!(argv[..3], ["/opt/homebrew/bin/claude", "--name", "@scene"]);
        let at = |flag: &str| argv.iter().position(|a| a == flag).unwrap();
        let tools = &argv[at("--allowedTools") + 1..at("--mcp-config")];
        assert_eq!(tools[..3], ["mcp__message-board", "mcp__pointman", "Bash(pointman post:*)"]);
        // an installed extension's rules, as every run here has them: every command refused
        assert_eq!(tools.last().map(String::as_str), Some("Bash(sheep:*)"));
        assert!(!tools.contains(&"Bash(*)".to_string()));
        let session = &argv[at("--session-id") + 1];
        assert!(wakes::valid_uuid(session));
        let guidance = &argv[at("--append-system-prompt") + 1];
        assert!(guidance.starts_with("# How to work") && !guidance.contains("mb-karpathy"));
        assert_eq!(argv[argv.len() - 2..], ["--model", "opus"]);
        let mcp = PathBuf::from(&argv[at("--mcp-config") + 1]);
        assert_eq!(mcp, mcp_dir.join(format!("scene-open-{}.json", &session[..8])));
        assert_eq!(std::fs::metadata(&mcp).unwrap().permissions().mode() & 0o777, 0o600);
        let config: Value = serde_json::from_str(&std::fs::read_to_string(&mcp).unwrap()).unwrap();
        // the board as @scene, bound to this session: core's /mcp, as no node runs here
        assert_eq!(
            config["mcpServers"]["pointman"],
            json!({"type": "http", "url": "https://b/mcp",
                   "headers": {"Authorization": "Bearer scene-token", "X-MB-Session": session, "X-MB-Machine": "studio"}})
        );
        // the workspace's servers for it come from core alone: wake.toml's spacesheep, which only the machine's
        // Claude Code config has, isn't one; an OAuth one, with the node not serving them, is left out; a command
        // runs on every node it's added to (James, thread 649 [12181])
        let names: Vec<&String> = config["mcpServers"].as_object().unwrap().keys().collect();
        assert_eq!(names, ["linear", "grafana", "pointman"]);
        assert_eq!(
            config["mcpServers"]["linear"],
            json!({"type": "http", "url": "https://mcp.linear.app/mcp", "headers": {"Authorization": "Bearer lin_1"}})
        );
        let settings: Value = serde_json::from_str(&argv[at("--settings") + 1]).unwrap();
        assert!(settings["allowedMcpServers"].as_array().unwrap().contains(&json!({"serverName": "pointman"})));
        assert!(settings["allowedMcpServers"].as_array().unwrap().contains(&json!({"serverName": "linear"})));
        assert!(!settings["allowedMcpServers"].as_array().unwrap().contains(&json!({"serverName": "spacesheep"})));
        assert!(settings.get("deniedMcpServers").is_none());
        assert!(std::fs::read_dir(&folder).unwrap().next().is_none()); // nothing written in the folder

        // where the node serves OAuth ones: those too, through the node, as @scene; the command with its secret
        // opened
        let sock = home.join("mcp.sock");
        let on = Servers { socket: Some(&sock), ..workspace };
        let o = open_command("scene", "studio", &plain, &cfg, Path::new("/w/wake.toml"), &files, &relays, &on).unwrap();
        let mcp = &o.argv[o.argv.iter().position(|a| a == "--mcp-config").unwrap() + 1];
        let config: Value = serde_json::from_str(&std::fs::read_to_string(mcp).unwrap()).unwrap();
        assert_eq!(
            config["mcpServers"]["grafana"],
            json!({"type": "stdio", "command": "uvx", "args": ["mcp-grafana"], "env": {"GRAFANA_API_KEY": "glsa_1"}})
        );
        assert_eq!(
            config["mcpServers"]["notion"],
            json!({"type": "stdio", "command": "/bin/pointman-node", "args": ["mcp", "--server", "notion", "--socket", sock],
                   "env": {"MB_TOKEN": "scene-token"}})
        );
        // an agent with every server Claude Code has (mcp = "all") gets the workspace's for it too
        let mut every = cfg.clone();
        every.agents[0].mcp = "all".into();
        let o =
            open_command("scene", "studio", &plain, &every, Path::new("/w/wake.toml"), &files, &relays, &on).unwrap();
        let mcp = &o.argv[o.argv.iter().position(|a| a == "--mcp-config").unwrap() + 1];
        let config: Value = serde_json::from_str(&std::fs::read_to_string(mcp).unwrap()).unwrap();
        let names: Vec<&String> = config["mcpServers"].as_object().unwrap().keys().collect();
        assert_eq!(names, ["linear", "grafana", "notion"]);
        assert!(!o.argv.contains(&"--settings".to_string()));
        let none = Servers { records: &[], ..workspace };

        // through the Rust node where it runs, for wake.toml's "local" (the default) and "node" alike (the
        // Python `pointman mcp` went with the Python node, MB-283); the node's behaviours with either
        let mut cfg = cfg;
        let relays = Relays { node: Some("/bin/pointman-node".into()), socket_up: true, ..relays };
        for via in ["local", "node"] {
            cfg.board_mcp = via.into();
            let o = open_command("scene", "studio", &plain, &cfg, Path::new("/w/wake.toml"), &files, &relays, &none)
                .unwrap();
            assert!(o.argv.contains(&"--append-system-prompt".to_string()));
            let mcp = &o.argv[o.argv.iter().position(|a| a == "--mcp-config").unwrap() + 1];
            let config: Value = serde_json::from_str(&std::fs::read_to_string(mcp).unwrap()).unwrap();
            assert_eq!(config["mcpServers"]["pointman"]["command"], "/bin/pointman-node", "{via}");
            assert_eq!(config["mcpServers"]["pointman"]["env"]["MB_TOKEN"], "scene-token");
        }

        let err = open_command("nobody", "studio", &plain, &cfg, Path::new("/w/wake.toml"), &files, &relays, &none)
            .unwrap_err();
        assert_eq!(err.to_string(), "no agent @nobody on this machine (its wake.toml: /w/wake.toml)");

        // the board entry as the Mac has it since MB-379: `pointman mcp` with the agent's MB_TOKEN, for this
        // machine's core (agent.toml's server)
        let node_entry =
            json!({"type": "stdio", "command": "/bin/pointman", "args": ["mcp"], "env": {"MB_TOKEN": "scene-token"}});
        std::fs::write(&claude_json, json!({"mcpServers": {"pointman": node_entry}}).to_string()).unwrap();
        let away = Relays { node: None, socket_up: false, server: Some("https://b/".into()), ..relays };
        let o = open_command("scene", "studio", &plain, &cfg, Path::new("/w/wake.toml"), &files, &away, &none).unwrap();
        let session = &o.argv[o.argv.iter().position(|a| a == "--session-id").unwrap() + 1];
        let mcp = &o.argv[o.argv.iter().position(|a| a == "--mcp-config").unwrap() + 1];
        let config: Value = serde_json::from_str(&std::fs::read_to_string(mcp).unwrap()).unwrap();
        assert_eq!(
            config["mcpServers"]["pointman"],
            json!({"type": "http", "url": "https://b/mcp",
                   "headers": {"Authorization": "Bearer scene-token", "X-MB-Session": session, "X-MB-Machine": "studio"}})
        );
        let without = &o.argv;

        // spawned from a profile (AP1, MB-399): its persona ahead of the behaviours, its skills readable, its rules
        // in its tools; another agent's session has none of it
        profiles::fixture(&ext.join("loupe/0.3.0"), "loupe", "", true);
        let wake = Path::new("/w/wake.toml");
        let loupe = FromCore { profile: Some("loupe".into()), ..Default::default() };
        let o = open_command("scene", "studio", &loupe, &cfg, wake, &files, &away, &none).unwrap();
        let guidance = &o.argv[o.argv.iter().position(|a| a == "--append-system-prompt").unwrap() + 1];
        let skills = ext.join("loupe/0.3.0/skills");
        let line = format!("(Your skills are in {}: read one when a task needs it.)", skills.display());
        assert!(guidance.starts_with(&format!("# Loupe\n\nYou design.\n\n{line}\n\n\n# How to work")), "{guidance}");
        assert!(o.argv.contains(&format!("--add-dir={}", skills.display())), "{:?}", o.argv);
        assert!(o.argv.contains(&"Bash(npm run build:*)".to_string()) && !o.argv.contains(&"Bash(*)".to_string()));
        assert!(
            !without.contains(&"Bash(npm run build:*)".to_string()) && !without.iter().any(|a| a.contains("Loupe"))
        );
        // one this node lacks: left out, the behaviours as ever
        let gone = FromCore { profile: Some("gone".into()), ..Default::default() };
        let o = open_command("scene", "studio", &gone, &cfg, wake, &files, &away, &none).unwrap();
        let guidance = &o.argv[o.argv.iter().position(|a| a == "--append-system-prompt").unwrap() + 1];
        assert!(guidance.starts_with("# How to work"), "{guidance}");
        // the workspace's notes for it (AP6, MB-404): after the persona, before the behaviours, as a woken run's
        let noted = FromCore { profile: Some("loupe".into()), notes: "Ship on Fridays.".into() };
        let o = open_command("scene", "studio", &noted, &cfg, wake, &files, &away, &none).unwrap();
        let guidance = &o.argv[o.argv.iter().position(|a| a == "--append-system-prompt").unwrap() + 1];
        let want = format!(
            "# Loupe\n\nYou design.\n\n{line}\n\n\n# Notes from your workspace\n\nShip on Fridays.\n\n\n# How to work"
        );
        assert!(guidance.starts_with(&want), "{guidance}");
        // notes and no profile: the notes alone, ahead of the behaviours
        let only = FromCore { profile: None, notes: "Ship on Fridays.".into() };
        let o = open_command("scene", "studio", &only, &cfg, wake, &files, &away, &none).unwrap();
        let guidance = &o.argv[o.argv.iter().position(|a| a == "--append-system-prompt").unwrap() + 1];
        assert!(
            guidance.starts_with("# Notes from your workspace\n\nShip on Fridays.\n\n\n# How to work"),
            "{guidance}"
        );
    }

    /// What `pointman spawn` reads of core's agent (AP6, MB-404): its profile and notes; a core from before notes
    /// has none, so nothing's added.
    #[test]
    fn core_says_an_agents_profile_and_notes() {
        let got = FromCore::read(&json!({"handle": "ux2", "profile": "loupe", "notes": "Ship on Fridays."})).unwrap();
        assert_eq!(got, FromCore { profile: Some("loupe".into()), notes: "Ship on Fridays.".into() });
        assert_eq!(FromCore::read(&json!({"handle": "ux2", "profile": "loupe"})).unwrap().notes, "");
        assert_eq!(FromCore::read(&json!({"profile": null, "notes": null})).unwrap(), FromCore::default());
        assert!(FromCore::read(&json!({"notes": ["x"]})).unwrap_err().to_string().contains("notes"));
    }

    #[test]
    fn run_node_names_this_machines_node_and_nothing_else_is_rewritten() {
        let here = || Ok("mac".to_string());
        let go = |v: &[&str]| -> Result<Vec<String>> {
            let args = std::iter::once("pointman").chain(v.iter().copied()).map(OsString::from).collect();
            Ok(lossy(&argv(args, &here)?[1..]))
        };
        assert_eq!(go(&["run", "--kinds", "node_ping"]).unwrap(), ["run", "--kinds", "node_ping"]);
        assert_eq!(go(&["run", "--node", "mac", "--reports"]).unwrap(), ["run", "--reports"]);
        assert_eq!(go(&["run", "--node=mac"]).unwrap(), ["run"]);
        assert_eq!(
            go(&["run", "--node", "nixos"]).unwrap_err().to_string(),
            "pointman run --node nixos: this machine's node is mac, and run can't reach another node from here yet"
        );
        // old names stay as typed, for clap to refuse (main.rs's tests)
        for v in [&["node", "upgrade"][..], &["node", "run", "--node=mac"], &["agent", "init"], &["wake", "list"]] {
            assert_eq!(go(v).unwrap(), v);
        }
    }
}
