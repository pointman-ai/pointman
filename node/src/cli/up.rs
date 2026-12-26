//! `pointman up`, `pointman down` and `pointman core run` (MB-1011): a board on this machine alone, beside its node.
//!
//! - **`up`** unpacks the local core's bundle (checked against its .sha256) into
//!   `~/.local/share/message-board/core/<sha12>/` (`current` links to it). With no `--bundle` and none unpacked, it
//!   fetches this version's from the release ([`releases`]), used only when its sha256 is the one this build pins
//!   ([`PIN`], MB-1117). Python's core runs from the bundle's `python/` unless `--python` names a checkout. It picks
//!   two free ports, writes core.toml,
//!   starts the board once (`core run --once`: it seeds the board and makes the node's token), sets this machine's
//!   node up on it (`init`), and installs core's own service, which starts at login and again if it stops. Run again,
//!   it does what's missing: the board is seeded and the token made only once (the Rust core's `--node-token`).
//! - **A node on another board is left alone:** with agent.toml naming any other server, `up` stops and says so.
//!   Moving a node between boards is `pointman connect` and `pointman move to`.
//! - **`down`** stops core's service and removes it. The board's data, core.toml and the node stay.
//! - **`core run`** is what the service runs: the Rust core on the board's folder, then Python's core beside it
//!   (the node talks to Python, which still answers every call; Rust owns the schema and Postgres). Both listen on
//!   127.0.0.1 only. When either stops, so does the other, and it exits 1 for launchd or systemd to start both again.

use std::io::{BufRead, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use anyhow::{bail, Context, Result};

use super::setup::{self, Machine, Places, Plist};
use crate::config;

const LABEL: &str = "ai.pointman.core";
const UNIT: &str = "pointman-core";

/// core.toml: the local board, as `up` set it up and `core run` starts it.
#[derive(serde::Serialize, serde::Deserialize, Debug, PartialEq, Clone)]
pub struct CoreToml {
    /// The core this machine's node talks to (agent.toml's `server`): Python's for now, Rust's port when the last
    /// call moves to it. Only `up` copies it into agent.toml.
    pub server: String,
    pub python_port: u16,
    pub rust_port: u16,
    /// the board's folder (0700): its Postgres, secret, files and node-token
    pub data: PathBuf,
    /// the unpacked bundle: core/current
    pub bundle: PathBuf,
    /// the checkout Python's core runs from, with the node's uv
    pub python: PathBuf,
    pub owner: String,
    pub machine: String,
    /// NixOS's Postgres (its bundle has none)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub postgres_bin: Option<PathBuf>,
    /// The board's door to the Wi-Fi (`host:port`), open since `sudo pointman pair` opened it and until `pointman
    /// pair --close`: Python's core serves it over TLS with its own certificate (MB-1012)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan: Option<String>,
}

pub struct Up<'a> {
    pub bundle: Option<&'a Path>,
    pub python: Option<&'a Path>,
    pub owner: Option<&'a str>,
    pub postgres_bin: Option<&'a Path>,
    pub node: Option<&'a str>,
    pub root: Option<&'a str>,
    /// the first port tried for Python's core (8787); Rust's is the first free after it
    pub port: u16,
    /// where this version's bundle is fetched from, with no `--bundle`: [`releases`]
    pub releases: String,
    /// the sha256 a fetched bundle must have, a platform: [`PIN`]
    pub pin: Option<&'a str>,
}

/// The sha256 of each bundle this build is released with, `<platform>=<sha256>` and a space between (Linux's binary
/// runs on NixOS too, whose bundle is another): the release workflow builds the bundles first, then the node with it
/// set (MB-1117). A build of your own pins none, and takes `--bundle`.
pub const PIN: Option<&str> = option_env!("POINTMAN_BUNDLE_SHA256");

/// Where this version's bundle is fetched from: `$POINTMAN_RELEASES` (a release's downloads), else
/// pointman-releases' release of this version.
pub fn releases() -> String {
    let default = || format!("https://github.com/pointman-ai/pointman-releases/releases/download/pointman-{VERSION}");
    config::env("RELEASES").map_or_else(default, |r| r.to_string_lossy().trim_end_matches('/').to_string())
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The bundles' names for this machine, as scripts/local-bundle.sh makes them.
fn platform() -> Result<&'static str> {
    Ok(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64",
        ("linux", "x86_64") if Path::new("/etc/NIXOS").exists() => "nixos-x86_64",
        ("linux", "x86_64") => "linux-x86_64",
        (os, arch) => bail!("there's no local board for {os} on {arch} yet: macOS on Apple silicon and Linux x86_64"),
    })
}

/// This version's bundle from `releases`, unpacked only when its sha256 is `pin`: a hash fetched from beside it would
/// prove nothing. https only, but for http:// on this machine and file:// (tests); never with an `@`, whose
/// `http://127.0.0.1:80@example.com` is another host.
fn fetch(p: &Places, releases: &str, pin: Option<&str>) -> Result<PathBuf> {
    let platform = platform()?;
    let Some(pin) =
        pin.into_iter().flat_map(str::split_whitespace).find_map(|p| p.strip_prefix(platform)?.strip_prefix('='))
    else {
        bail!("this build pins no {platform} bundle (a build of your own?): pass --bundle <pointman-local-….tar.gz>, with its .sha256 beside it")
    };
    let here = releases.strip_prefix("http://").and_then(|r| r.split(['/', ':']).next());
    if releases.contains('@')
        || !(releases.starts_with("https://")
            || releases.starts_with("file://")
            || matches!(here, Some("127.0.0.1" | "localhost")))
    {
        bail!("$POINTMAN_RELEASES is {releases}: it must be https://, or http:// on this machine, with no @");
    }
    let url = format!("{releases}/pointman-local-{platform}-{VERSION}.tar.gz");
    let bytes = crate::fetch::get_checked(&url, pin, crate::fetch::WAIT).map_err(anyhow::Error::msg)?;
    place(p, &bytes, &crate::fetch::sha256_hex(&bytes))
}

fn share(p: &Places) -> PathBuf {
    p.home.join(".local/share/message-board")
}

pub fn core_toml_path(p: &Places) -> PathBuf {
    p.config_dir.join("core.toml")
}

pub(crate) fn read_core_toml(p: &Places) -> Result<Option<CoreToml>> {
    let path = core_toml_path(p);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(Some(toml::from_str(&text).with_context(|| format!("reading {}", path.display()))?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Whether `server` is this local board: either of its cores, by 127.0.0.1 or localhost.
pub(crate) fn is_this_board(server: &str, c: &CoreToml) -> bool {
    let s = server.trim().trim_end_matches('/');
    [c.python_port, c.rust_port]
        .iter()
        .any(|port| ["127.0.0.1", "localhost"].iter().any(|h| s == format!("http://{h}:{port}")))
}

/// Whether `server` is a board `pointman up` made on this machine (its core.toml names it): a card here may be
/// approved at the machine (`sudo pointman approve`, MB-1107).
pub fn is_local_board(server: &str) -> bool {
    matches!(read_core_toml(&Places::here()), Ok(Some(c)) if is_this_board(server, &c))
}

fn free(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()
}

fn first_free(from: u16) -> Result<u16> {
    (from..from.saturating_add(100)).find(|p| free(*p)).with_context(|| format!("no free port from {from}"))
}

/// db.owner_handle's rule: the first word of this account's full name, lower case, else `me`.
fn owner_here() -> String {
    // SAFETY: getpwuid's record is read at once, before anything else calls it
    let gecos = unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() || (*pw).pw_gecos.is_null() {
            String::new()
        } else {
            std::ffi::CStr::from_ptr((*pw).pw_gecos).to_string_lossy().into_owned()
        }
    };
    owner_from(&gecos)
}

fn owner_from(gecos: &str) -> String {
    let first = gecos.split(',').next().unwrap_or("").split_whitespace().next().unwrap_or("").to_lowercase();
    let handle: String = first.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    if handle.is_empty() {
        "me".into()
    } else {
        handle
    }
}

/// The bundle checked against the .sha256 beside it and unpacked once into core/<sha12>, `current` pointed at it.
fn unpack(p: &Places, tarball: &Path) -> Result<PathBuf> {
    let bytes = std::fs::read(tarball).with_context(|| format!("reading {}", tarball.display()))?;
    let sums = PathBuf::from(format!("{}.sha256", tarball.display()));
    let want = std::fs::read_to_string(&sums).with_context(|| format!("no {} beside the bundle", sums.display()))?;
    let got = crate::fetch::sha256_hex(&bytes);
    if want.split_whitespace().next() != Some(got.as_str()) {
        bail!("{} isn't the bundle {} names (its sha256 is {got})", tarball.display(), sums.display());
    }
    place(p, &bytes, &got)
}

/// A checked bundle unpacked once into core/<sha12>, `current` pointed at it.
fn place(p: &Places, bytes: &[u8], got: &str) -> Result<PathBuf> {
    let core = share(p).join("core");
    let dir = core.join(&got[..12]);
    if !dir.join("pointman-core-rs").is_file() {
        let part = core.join(format!(".{}.part", &got[..12]));
        let _ = std::fs::remove_dir_all(&part);
        crate::fetch::unpack_all(bytes, &part, 0).map_err(anyhow::Error::msg)?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&part, &dir)?;
    }
    let current = core.join("current");
    let link = core.join(".current.part");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&got[..12], &link)?;
    std::fs::rename(&link, &current)?;
    Ok(current)
}

/// `pointman up`.
pub fn up(a: &Up, p: &Places, m: &mut dyn Machine, out: &mut dyn Write, trust: setup::Trust) -> Result<()> {
    let have = read_core_toml(p)?;
    let node = p.agent_toml.exists().then(|| setup::agent_toml(&p.agent_toml)).transpose()?;
    if let Some(server) = node.as_ref().and_then(|n| n.server.as_deref()).filter(|s| !s.trim().is_empty()) {
        if !have.as_ref().is_some_and(|c| is_this_board(server, c)) {
            bail!(
                "this machine's node is on {server} ({}), not a board here. `pointman up` sets up a local board only \
                 for a node with none; to move this node, use `pointman connect` or `pointman move to`",
                p.agent_toml.display()
            );
        }
    }
    let bundle = match (a.bundle, &have) {
        (Some(t), _) => unpack(p, t)?,
        (None, Some(c)) => c.bundle.clone(),
        (None, None) => fetch(p, &a.releases, a.pin)?,
    };
    // core.toml, agent.toml and the services keep absolute paths: launchd and systemd start them in `/`
    let python = a.python.map(absolute).transpose()?;
    let postgres_bin = a.postgres_bin.map(absolute).transpose()?;
    let root = match a.root {
        Some(r) if !r.starts_with('~') => Some(std::path::absolute(r)?.to_string_lossy().into_owned()), // init checks it
        r => r.map(str::to_string),
    };
    let python = python.or_else(|| have.as_ref().map(|c| c.python.clone()));
    let python = python.unwrap_or_else(|| bundle.join("python"));
    if !python.join("pyproject.toml").is_file() {
        bail!("{} has no Python core (no pyproject.toml): pass --python <a checkout of Pointman>", python.display());
    }
    let postgres_bin = postgres_bin.or_else(|| have.as_ref()?.postgres_bin.clone());
    if postgres_bin.is_none() && !bundle.join("postgres/bin/postgres").is_file() {
        bail!("this bundle has no Postgres (NixOS's): pass --postgres-bin <postgresql_16's bin folder>");
    }
    let machine = a
        .node
        .map(str::to_string)
        .or_else(|| node.as_ref()?.name.clone())
        .or_else(|| have.as_ref().map(|c| c.machine.clone()))
        .or_else(config::short_hostname)
        .context("no name for this machine: pass --node <name>")?;
    let (python_port, rust_port) = match &have {
        Some(c) => (c.python_port, c.rust_port),
        None => {
            let py = first_free(a.port)?;
            (py, first_free(py + 1)?)
        }
    };
    let c = CoreToml {
        server: have.as_ref().map_or_else(|| format!("http://127.0.0.1:{python_port}"), |c| c.server.clone()),
        python_port,
        rust_port,
        data: share(p).join("board"),
        bundle,
        python,
        owner: a
            .owner
            .map(str::to_string)
            .or_else(|| have.as_ref().map(|c| c.owner.clone()))
            .unwrap_or_else(owner_here),
        machine,
        postgres_bin,
        lan: have.as_ref().and_then(|c| c.lan.clone()),
    };
    if have.as_ref() != Some(&c) {
        write_private(&core_toml_path(p), &core_toml_text(&c)?)?;
        writeln!(out, "wrote {}", core_toml_path(p).display())?;
    }
    // the node's program, where its services run it: a copy of this one when it isn't there (Homebrew's)
    let bin = setup::node_bin(p);
    if bin.symlink_metadata().is_err() {
        std::fs::create_dir_all(bin.parent().unwrap_or(&p.home))?;
        std::fs::copy(std::env::current_exe()?, &bin)
            .with_context(|| format!("copying this program to {}", bin.display()))?;
        writeln!(out, "copied this program to {}", bin.display())?;
    }
    // the node's token: made on the board's first start, and until the node is on the board, checked again (the
    // core makes it again when the board doesn't know it: a first start cut short). `--once` needs core's service off.
    let token_file = c.data.join("node-token");
    let fresh = !token_file.exists();
    if fresh || node.is_none() {
        if unit_file(p).exists() {
            stop_core(p, m);
        }
        let exe = setup::node_bin(p).to_string_lossy().into_owned();
        setup::checked(m, &[exe, "core".into(), "run".into(), "--once".into()])?;
        if fresh {
            writeln!(out, "made the board in {}", c.data.display())?;
        }
    }
    // the node's own uv, which runs Python's core (init places it too, after the service has started)
    let exe = std::env::current_exe().ok();
    writeln!(out, "{}", crate::uv::place(&p.uv, &p.home, exe.as_deref()).unwrap_or_else(|line| line))?;
    install(p, m, &c, out)?;
    wait_for_board(p, m, &c, out)?;
    if node.is_some() {
        writeln!(out, "this machine's node is on this board already ({})", p.agent_toml.display())?;
    } else {
        let token = std::fs::read_to_string(&token_file)
            .with_context(|| {
                format!(
                    "no {}: the board makes a node's token only for a machine it hasn't got, and it has {} \
                     already. Pass --node <another name>",
                    token_file.display(),
                    c.machine
                )
            })?;
        let init = setup::Init {
            node: Some(&c.machine),
            server: Some(&c.server),
            token: Some(token.trim()),
            root: root.as_deref(),
            force: false,
            no_service: false,
            trust_device: &[],
            pin: None,
        };
        if !setup::init(&init, p, m, out, trust)? {
            bail!("the node is set up, but a device wasn't trusted");
        }
    }
    writeln!(out, "the board is running (its data: {}); `pointman down` stops it", c.data.display())?;
    writeln!(out, "the CLI and the apps reach it at {}: there is no web page to open there", c.server)?;
    Ok(())
}

/// A path as given, made absolute from where `up` runs (`.` and `..` resolved).
fn absolute(path: &Path) -> Result<PathBuf> {
    path.canonicalize().with_context(|| format!("no {}", path.display()))
}

/// How long `up` waits for a new board to answer: its first start installs Python's packages (about 45 s on an M4,
/// over 5 minutes under 3 Mbit/s: MB-1214).
const BOARD_WAIT: u32 = 900;

/// Back once the board answers (its `/v1/health`), or an error with its log after [`BOARD_WAIT`] seconds.
fn wait_for_board(p: &Places, m: &mut dyn Machine, c: &CoreToml, out: &mut dyn Write) -> Result<()> {
    let health = format!("{}/v1/health", c.server);
    for waited in 0..BOARD_WAIT {
        if m.answers(&health) {
            return Ok(());
        }
        if waited == 2 {
            writeln!(
                out,
                "waiting for the board (its first start installs Python's packages: about a minute, up to {} on a slow \
                 connection)",
                BOARD_WAIT / 60
            )?;
            out.flush()?;
        }
        m.sleep(Duration::from_secs(1));
    }
    let log = if p.mac { core_log(p).display().to_string() } else { format!("journalctl --user -u {UNIT}") };
    bail!(
        "the board didn't answer on {} in {} minutes; its log: {log}\nOn a slow connection it may still be installing: \
         run the same line again, and it carries on from here",
        c.server,
        BOARD_WAIT / 60
    )
}

pub(crate) fn core_toml_text(c: &CoreToml) -> Result<String> {
    Ok(format!(
        "# This machine's local board (`pointman up`): `pointman core run` starts it from here. `server` is the core\n\
         # this machine's node talks to.\n{}",
        toml::to_string(c)?
    ))
}

pub(crate) fn write_private(path: &Path, text: &str) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

fn core_log(p: &Places) -> PathBuf {
    p.home.join("Library/Logs/pointman-core.log")
}

fn unit_file(p: &Places) -> PathBuf {
    if p.mac {
        setup::launch_agents(p).join(format!("{LABEL}.plist"))
    } else {
        setup::systemd_units(p).join(format!("{UNIT}.service"))
    }
}

/// core's service: `pointman-node core run` at login and again whenever it stops.
fn install(p: &Places, m: &mut dyn Machine, c: &CoreToml, out: &mut dyn Write) -> Result<()> {
    let exe = setup::node_bin(p).to_string_lossy().into_owned();
    let file = unit_file(p);
    std::fs::create_dir_all(file.parent().unwrap_or(&p.home))?;
    if p.mac {
        let log = core_log(p).to_string_lossy().into_owned();
        std::fs::create_dir_all(core_log(p).parent().unwrap_or(&p.home))?;
        let s = |v: &str| Plist::Str(v.into());
        let plist = setup::plist_xml(Plist::Dict(vec![
            ("Label".into(), s(LABEL)),
            ("ProgramArguments".into(), Plist::Array(vec![s(&exe), s("core"), s("run")])),
            ("ProcessType".into(), s("Interactive")), // as the node's (setup.rs)
            ("RunAtLoad".into(), Plist::Bool(true)),
            ("KeepAlive".into(), Plist::Bool(true)),
            ("ThrottleInterval".into(), Plist::Int(5)),
            ("StandardErrorPath".into(), s(&log)),
            ("StandardOutPath".into(), s(&log)),
        ]));
        let loaded = || setup::strings(&[&"launchctl", &"print", &format!("gui/{}/{LABEL}", p.uid)]);
        if std::fs::read_to_string(&file).is_ok_and(|was| was == plist) && m.run(&loaded()).is_ok_and(|r| r.ok) {
            writeln!(out, "{LABEL} runs already, as it should")?;
            return Ok(());
        }
        std::fs::write(&file, plist)?;
        setup::load_job(p, m, &file, LABEL)?;
        writeln!(out, "running {LABEL}: Rust on 127.0.0.1:{}, Python on {}; log: {log}", c.rust_port, c.server)?;
        return Ok(());
    }
    let unit = format!(
        "[Unit]\nDescription=Pointman's local board: the Rust core and Python's beside it\n\n[Service]\n\
         ExecStart={exe} core run\nRestart=always\nRestartSec=5\n\n[Install]\nWantedBy=default.target\n"
    );
    let active = setup::strings(&[&"systemctl", &"--user", &"is-active", &"--quiet", &UNIT]);
    if std::fs::read_to_string(&file).is_ok_and(|was| was == unit) && m.run(&active).is_ok_and(|r| r.ok) {
        writeln!(out, "{UNIT} runs already, as it should")?;
        return Ok(());
    }
    std::fs::write(&file, unit)?;
    setup::checked(m, &setup::strings(&[&"systemctl", &"--user", &"daemon-reload"]))?;
    setup::checked(m, &setup::strings(&[&"systemctl", &"--user", &"enable", &UNIT]))?;
    setup::checked(m, &setup::strings(&[&"systemctl", &"--user", &"restart", &UNIT]))?;
    writeln!(
        out,
        "running {UNIT}: Rust on 127.0.0.1:{}, Python on {}; log: journalctl --user -u {UNIT} -f",
        c.rust_port, c.server
    )?;
    Ok(())
}

/// core's service started again, so it reads core.toml anew: as its person, also under sudo (`pointman pair`).
pub(crate) fn restart_core(p: &Places, m: &mut dyn Machine) -> Result<()> {
    let user = std::env::var("SUDO_USER").ok().filter(|u| !u.is_empty() && u != "root");
    let uid = std::env::var("SUDO_UID").ok().and_then(|u| u.parse().ok());
    setup::checked(m, &restart_argv(p, user.as_deref().zip(uid)))
}

fn restart_argv(p: &Places, sudo: Option<(&str, u32)>) -> Vec<String> {
    if p.mac {
        let uid = sudo.map_or(p.uid, |(_, uid)| uid);
        setup::strings(&[&"launchctl", &"kickstart", &"-k", &format!("gui/{uid}/{LABEL}")])
    } else if let Some((user, _)) = sudo {
        setup::strings(&[&"systemctl", &"--user", &"-M", &format!("{user}@"), &"restart", &UNIT])
    } else {
        setup::strings(&[&"systemctl", &"--user", &"restart", &UNIT])
    }
}

fn stop_core(p: &Places, m: &mut dyn Machine) {
    if p.mac {
        setup::bootout(p, m, LABEL);
    } else {
        let _ = m.run(&setup::strings(&[&"systemctl", &"--user", &"stop", &UNIT]));
    }
}

/// `pointman down`: core's service stopped and removed. Nothing of the board is deleted.
pub fn down(p: &Places, m: &mut dyn Machine, out: &mut dyn Write) -> Result<()> {
    let Some(c) = read_core_toml(p)? else {
        bail!("no board here ({} isn't there): `pointman up` makes one", core_toml_path(p).display())
    };
    if p.mac {
        setup::bootout(p, m, LABEL);
    } else {
        let _ = m.run(&setup::strings(&[&"systemctl", &"--user", &"disable", &"--now", &UNIT]));
    }
    let _ = std::fs::remove_file(unit_file(p));
    if !p.mac {
        setup::checked(m, &setup::strings(&[&"systemctl", &"--user", &"daemon-reload"]))?;
    }
    writeln!(
        out,
        "stopped the board. Its data stays in {} and its settings in {}: `pointman up` starts it again. This \
         machine's node still runs, and waits for it.",
        c.data.display(),
        core_toml_path(p).display()
    )?;
    Ok(())
}

static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_stop(_: libc::c_int) {
    STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// A child asked to stop (SIGTERM), and killed after `wait` if it hasn't.
fn stop(child: &mut Child, wait: Duration) {
    // SAFETY: kill(2) on our own child's pid
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let end = std::time::Instant::now() + wait;
    while std::time::Instant::now() < end {
        if child.try_wait().ok().flatten().is_some() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The Rust core on the board's folder, once it says it listens.
/// `vault`: a first start (`--once`), which makes the node's token and approves its key for secrets.
fn start_rust(c: &CoreToml, vault: Option<&str>) -> Result<Child> {
    let mut cmd = Command::new(c.bundle.join("pointman-core-rs"));
    cmd.arg("--data").arg(&c.data).arg("--listen").arg(format!("127.0.0.1:{}", c.rust_port));
    cmd.arg("--themes").arg(c.bundle.join("themes")).current_dir(&c.bundle);
    if let Some(key) = vault {
        cmd.args(["--node-token", &c.machine, "--vault-key", key]);
    }
    cmd.env("MB_OWNER", &c.owner).env("MB_PYTHON_URL", format!("http://127.0.0.1:{}", c.python_port));
    if let Some(bin) = &c.postgres_bin {
        cmd.env("MB_POSTGRES_BIN", bin);
    }
    let mut child = cmd.stdout(Stdio::piped()).spawn().with_context(|| format!("starting {}", c.bundle.display()))?;
    let mut lines = std::io::BufReader::new(child.stdout.take().expect("piped"));
    let mut line = String::new();
    lines.read_line(&mut line)?;
    if !line.starts_with("listening ") {
        let status = child.wait()?;
        bail!("the Rust core didn't start ({status})");
    }
    print!("{line}");
    // what it says after, passed on (a closed pipe would stop its next line)
    std::thread::spawn(move || std::io::copy(&mut lines, &mut std::io::stdout()));
    Ok(child)
}

/// Python's core beside it, from the checkout, with the node's uv: on the board's database and folder, with the
/// stream and waking on.
/// What Python's core is started with: on 127.0.0.1, and its door to the Wi-Fi when core.toml has one.
fn python_args(c: &CoreToml) -> Vec<String> {
    let mut args = setup::strings(&[&"python", &"-m", &"messageboard.cli", &"core", &"serve", &"--host", &"127.0.0.1"]);
    args.extend(["--port".into(), c.python_port.to_string(), "--data".into(), c.data.to_string_lossy().into_owned()]);
    if let Some(lan) = &c.lan {
        args.extend(["--lan".into(), lan.clone()]);
    }
    args
}

fn start_python(p: &Places, c: &CoreToml) -> Result<Child> {
    let url = std::fs::read_to_string(c.data.join("database-url"))?;
    let exe = std::env::current_exe().ok();
    let uv = crate::uv::find(exe.as_deref(), &p.home).context("no uv of the node's: `pointman up` places it")?;
    Command::new(uv)
        .args(["run", "--project"])
        .arg(&c.python)
        .args(python_args(c))
        .env("MB_DATABASE_URL", url.trim())
        .env("MB_DATA", &c.data)
        .env("MB_STREAM", "1")
        .env("MB_CORE_WAKES", "1")
        .env("MB_LOCAL_BOARD", "1") // its owner may approve at the machine, with sudo (MB-1107)
        .spawn()
        .context("starting Python's core")
}

/// `pointman core run [--once]`: the board's two cores until either stops (then both, and an error) or this is
/// asked to stop (both, Python first). `--once`: the Rust core starts (seeding the board and making the node's
/// token the first time) and stops again.
pub fn core_run(p: &Places, once: bool) -> Result<()> {
    let c =
        read_core_toml(p)?.with_context(|| format!("no {}: run `pointman up` first", core_toml_path(p).display()))?;
    // SAFETY: the handler only stores to an atomic
    unsafe {
        libc::signal(libc::SIGTERM, on_stop as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_stop as *const () as libc::sighandler_t);
    }
    // the board's first start approves the node's key for secrets with its token: the node opens the same file
    let vault = once
        .then(|| pointman_vault::MachineKey::load(&crate::secrets::default_key_file()).map(|k| k.public_key()))
        .transpose()
        .map_err(|e| anyhow::anyhow!("this machine's key for secrets: {e}"))?;
    let mut rust = start_rust(&c, vault.as_deref())?;
    if once {
        stop(&mut rust, Duration::from_secs(30));
        return Ok(());
    }
    let mut python = match start_python(p, &c) {
        Ok(child) => child,
        Err(e) => {
            stop(&mut rust, Duration::from_secs(30));
            return Err(e);
        }
    };
    let stopped = loop {
        if STOP.load(std::sync::atomic::Ordering::SeqCst) {
            break None;
        }
        if let Some(s) = python.try_wait()? {
            break Some(format!("Python's core stopped ({s})"));
        }
        if let Some(s) = rust.try_wait()? {
            break Some(format!("the Rust core stopped ({s})"));
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    stop(&mut python, Duration::from_secs(10));
    stop(&mut rust, Duration::from_secs(30));
    match stopped {
        Some(why) => bail!("{why}, so the board stopped"),
        None => Ok(()),
    }
}

pub fn up_here(a: &Up) -> Result<()> {
    let mut listed = || {
        let core = super::board().and_then(|b| b.core(None)).ok()?;
        core.get("/v1/node/devices").ok()?["devices"].as_array().cloned()
    };
    // a device named with init's --trust-device: none from `up`
    let mut pin = |_: &str| false;
    let trust = setup::Trust { listed: &mut listed, pin: &mut pin };
    up(a, &Places::here(), &mut setup::Real, &mut std::io::stdout(), trust)
}

pub fn down_here() -> Result<()> {
    down(&Places::here(), &mut setup::Real, &mut std::io::stdout())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::setup::Ran;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pointman-up-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join(".local/bin")).unwrap();
        std::fs::write(d.join(".local/bin/pointman-node"), "").unwrap();
        std::fs::create_dir_all(d.join("checkout")).unwrap();
        std::fs::write(d.join("checkout/pyproject.toml"), "").unwrap();
        d.canonicalize().unwrap()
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
            uv: Err("no uv in tests".into()),
        }
    }

    /// The machine, faked: programs are recorded, `launchctl print` finds no job, and `core run --once` makes the
    /// board's node-token as the Rust core's first start does.
    struct Fake {
        ran: Vec<Vec<String>>,
        data: PathBuf,
        /// whether `launchctl print` and `systemctl is-active` find core's job
        loaded: bool,
        /// how many times the board's health goes unanswered before it answers (u32::MAX: never)
        quiet: u32,
    }

    impl Machine for Fake {
        fn run(&mut self, argv: &[String]) -> std::io::Result<Ran> {
            self.ran.push(argv.to_vec());
            if argv[1..] == ["core", "run", "--once"] {
                std::fs::create_dir_all(&self.data)?;
                std::fs::write(self.data.join("node-token"), "mb_first\n")?;
            }
            let found = argv.iter().any(|a| a.ends_with(LABEL) || a == UNIT) && self.loaded;
            let asks = argv[..2] == ["launchctl", "print"] || argv.get(2).is_some_and(|a| a == "is-active");
            Ok(Ran { ok: !asks || found, stdout: String::new(), stderr: String::new() })
        }
        fn tty(&self) -> bool {
            false
        }
        fn ask(&mut self, _: &str) -> Option<String> {
            None
        }
        fn sleep(&mut self, _: Duration) {}
        fn answers(&mut self, url: &str) -> bool {
            self.ran.push(vec!["GET".into(), url.into()]);
            if self.quiet == 0 {
                return true;
            }
            if self.quiet != u32::MAX {
                self.quiet -= 1;
            }
            false
        }
    }

    /// A bundle and its .sha256, as scripts/local-bundle.sh makes them.
    fn bundle(home: &Path, postgres: bool) -> PathBuf {
        let mut files: Vec<(&str, &[u8], u32)> =
            vec![("./pointman-core-rs", b"#!/bin/sh\n", 0o755), ("./python/pyproject.toml", b"", 0o644)];
        if postgres {
            files.push(("./postgres/pgserver/pginstall/bin/postgres", b"", 0o755));
        }
        let links: &[(&str, &str)] = if postgres { &[("./postgres/bin", "pgserver/pginstall/bin")] } else { &[] };
        let tar = crate::fetch::tests::tar_gz(&files, links);
        let path = home.join("pointman-local-macos-arm64-0123456789ab.tar.gz");
        std::fs::write(&path, &tar).unwrap();
        let sum = crate::fetch::sha256_hex(&tar);
        std::fs::write(format!("{}.sha256", path.display()), format!("{sum}  {}\n", path.display())).unwrap();
        path
    }

    fn up_with(home: &Path, m: &mut Fake, a: &Up) -> Result<String> {
        let mut out = Vec::new();
        let (mut listed, mut pin) = (|| None, |_: &str| false);
        let trust = setup::Trust { listed: &mut listed, pin: &mut pin };
        up(a, &places(home, true), m, &mut out, trust)?;
        Ok(String::from_utf8(out).unwrap())
    }

    fn args<'a>(home: &'a Path, tarball: Option<&'a Path>, root: &'a str) -> Up<'a> {
        Up {
            bundle: tarball,
            python: Some(Box::leak(home.join("checkout").into_boxed_path())),
            owner: Some("ada"),
            postgres_bin: None,
            node: Some("box1"),
            root: Some(root),
            port: 18787,
            releases: "https://example.invalid".into(),
            pin: None,
        }
    }

    #[test]
    fn up_unpacks_starts_the_board_once_and_puts_this_node_on_it() {
        let home = scratch("fresh");
        let tarball = bundle(&home, true);
        let root = home.to_string_lossy().into_owned();
        let data = home.join(".local/share/message-board/board");
        let mut m = Fake { ran: vec![], data: data.clone(), loaded: false, quiet: 0 };
        let said = up_with(&home, &mut m, &args(&home, Some(&tarball), &root)).unwrap();

        let current = home.join(".local/share/message-board/core/current");
        assert!(current.join("pointman-core-rs").is_file() && current.join("postgres/bin/postgres").is_file());
        let c = read_core_toml(&places(&home, true)).unwrap().unwrap();
        assert_eq!(c.server, format!("http://127.0.0.1:{}", c.python_port));
        assert!(c.python_port >= 18787 && c.rust_port > c.python_port);
        assert_eq!(
            (c.data.as_path(), c.bundle.as_path(), c.owner.as_str(), c.machine.as_str()),
            (data.as_path(), current.as_path(), "ada", "box1")
        );
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&core_toml_path(&places(&home, true))), 0o600);
        // the board's first start, then core's job, then the node's
        let node = home.join(".local/bin/pointman-node").to_string_lossy().into_owned();
        assert_eq!(m.ran.iter().filter(|a| a[1..] == ["core", "run", "--once"]).count(), 1);
        assert_eq!(m.ran[0], [node.clone(), "core".into(), "run".into(), "--once".into()]);
        let plist = std::fs::read_to_string(home.join("Library/LaunchAgents/ai.pointman.core.plist")).unwrap();
        assert!(
            plist.contains(&format!("<string>{node}</string>\n\t\t<string>core</string>\n\t\t<string>run</string>"))
        );
        assert!(plist.contains("<key>KeepAlive</key>\n\t<true/>"));
        assert!(plist.contains("<key>ProcessType</key>\n\t<string>Interactive</string>"));
        let boots: Vec<&Vec<String>> = m.ran.iter().filter(|a| a[..2] == ["launchctl", "bootstrap"]).collect();
        assert!(
            boots[0][3].ends_with("ai.pointman.core.plist")
                && boots[1][3].ends_with("ai.aurelio.messageboard.node.plist")
        );
        let agent = std::fs::read_to_string(home.join(".config/pointman/agent.toml")).unwrap();
        assert!(
            agent.contains(&format!("server = \"{}\"", c.server)) && agent.contains("token = \"mb_first\""),
            "{agent}"
        );
        assert!(agent.contains("name = \"box1\""), "{agent}");
        assert!(said.contains(&format!("the board is running (its data: {})", data.display())), "{said}");
        // its address isn't a page to open, and the last line says so
        let last = format!("the CLI and the apps reach it at {}: there is no web page to open there\n", c.server);
        assert!(said.ends_with(&last), "{said}");

        // again, with nothing missing: the same ports and file, no second start, agent.toml as it was, and core's
        // job left running (Loaded: `launchctl print` finds it)
        let mut again = Fake { ran: vec![], data, loaded: true, quiet: 0 };
        up_with(&home, &mut again, &args(&home, None, &root)).unwrap();
        assert_eq!(read_core_toml(&places(&home, true)).unwrap().unwrap(), c);
        assert!(!again.ran.iter().any(|a| a[1..] == ["core", "run", "--once"]));
        assert!(!again.ran.iter().any(|a| a[..2] == ["launchctl", "bootstrap"] || a[..2] == ["launchctl", "bootout"]));
        assert_eq!(std::fs::read_to_string(home.join(".config/pointman/agent.toml")).unwrap(), agent);
    }

    #[test]
    fn until_the_node_is_on_the_board_up_has_the_core_check_its_token_again() {
        let home = scratch("orphan");
        let tarball = bundle(&home, true);
        let data = home.join(".local/share/message-board/board");
        let mut m = Fake { ran: vec![], data: data.clone(), loaded: false, quiet: 0 };
        // the node isn't set up (no such folder to publish), and the token file holds one the board never kept
        up_with(&home, &mut m, &args(&home, Some(&tarball), "/nowhere")).unwrap_err();
        std::fs::write(data.join("node-token"), "mb_orphan\n").unwrap();
        let mut again = Fake { ran: vec![], data, loaded: false, quiet: 0 };
        let root = home.to_string_lossy().into_owned();
        up_with(&home, &mut again, &args(&home, None, &root)).unwrap();
        // core's service stopped, the core checked the token (and made it again), core's service back, the node on it
        let at = |w: &[&str]| again.ran.iter().position(|a| a[..2] == w[..2] || a[1..] == w[..]).unwrap();
        assert!(at(&["launchctl", "bootout"]) < at(&["core", "run", "--once"]));
        assert!(at(&["core", "run", "--once"]) < at(&["launchctl", "bootstrap"]));
        let agent = std::fs::read_to_string(home.join(".config/pointman/agent.toml")).unwrap();
        assert!(agent.contains("token = \"mb_first\""), "{agent}");
    }

    #[test]
    fn up_leaves_a_node_that_is_on_another_board() {
        let home = scratch("other");
        let tarball = bundle(&home, true);
        let root = home.to_string_lossy().into_owned();
        let toml = home.join(".config/pointman/agent.toml");
        std::fs::create_dir_all(toml.parent().unwrap()).unwrap();
        let theirs = "server = \"https://delta.pointman.network\"\ntoken = \"mb_hosted\"\n";
        std::fs::write(&toml, theirs).unwrap();
        let mut m = Fake { ran: vec![], data: home.join("board"), loaded: false, quiet: 0 };
        let e = up_with(&home, &mut m, &args(&home, Some(&tarball), &root)).unwrap_err().to_string();
        assert!(e.contains("https://delta.pointman.network") && e.contains("pointman connect"), "{e}");
        assert_eq!(std::fs::read_to_string(&toml).unwrap(), theirs);
        assert!(m.ran.is_empty() && !core_toml_path(&places(&home, true)).exists());
        assert!(!home.join(".local/share/message-board").exists());
    }

    #[test]
    fn a_bundle_its_sha256_does_not_name_is_refused_and_nixos_names_its_postgres() {
        let home = scratch("sums");
        let tarball = bundle(&home, true);
        std::fs::write(format!("{}.sha256", tarball.display()), format!("{}  x\n", "0".repeat(64))).unwrap();
        let root = home.to_string_lossy().into_owned();
        let mut m = Fake { ran: vec![], data: home.join("board"), loaded: false, quiet: 0 };
        let e = up_with(&home, &mut m, &args(&home, Some(&tarball), &root)).unwrap_err().to_string();
        assert!(e.contains("isn't the bundle"), "{e}");

        let nixos = bundle(&home, false);
        let e = up_with(&home, &mut m, &args(&home, Some(&nixos), &root)).unwrap_err().to_string();
        assert!(e.contains("--postgres-bin"), "{e}");
        assert!(m.ran.is_empty());
    }

    #[test]
    fn up_fetches_this_versions_bundle_only_when_its_sha256_is_the_one_this_build_pins() {
        let home = scratch("fetch");
        let release = home.join("release");
        std::fs::create_dir_all(&release).unwrap();
        let tarball = release.join(format!("pointman-local-{}-{VERSION}.tar.gz", platform().unwrap()));
        std::fs::rename(bundle(&home, true), &tarball).unwrap();
        let sum = crate::fetch::sha256_hex(&std::fs::read(&tarball).unwrap());
        let root = home.to_string_lossy().into_owned();
        let data = home.join(".local/share/message-board/board");
        let mut m = Fake { ran: vec![], data, loaded: false, quiet: 0 };
        let mut a = args(&home, None, &root);
        a.python = None;
        a.releases = format!("file://{}", release.display());
        let current = home.join(".local/share/message-board/core/current");

        let e = up_with(&home, &mut m, &a).unwrap_err().to_string();
        assert!(e.contains("pins no ") && e.contains("--bundle"), "{e}");
        let (platform, other) = (platform().unwrap(), "plan9-x86_64=".to_string() + &sum);
        a.pin = Some(&other);
        let e = up_with(&home, &mut m, &a).unwrap_err().to_string();
        assert!(e.contains(&format!("pins no {platform} bundle")), "{e}");
        let wrong = format!("{other} {platform}={}", "0".repeat(64));
        a.pin = Some(&wrong);
        let e = up_with(&home, &mut m, &a).unwrap_err().to_string();
        assert!(e.contains(&format!("sha-256 is {sum}")) && e.contains("not used"), "{e}");
        let right = format!("{platform}={sum}");
        a.pin = Some(&right);
        for elsewhere in [
            "http://example.com/r",
            "http://127.0.0.1.example.com/r",
            "ftp://127.0.0.1/r",
            "http://127.0.0.1:80@example.com/r",
        ] {
            a.releases = elsewhere.into();
            let e = up_with(&home, &mut m, &a).unwrap_err().to_string();
            assert!(e.contains("must be https://"), "{elsewhere}: {e}");
        }
        assert!(!current.exists() && m.ran.is_empty(), "nothing unpacked or run before the bundle checks out");

        a.releases = format!("file://{}", release.display());
        up_with(&home, &mut m, &a).unwrap();
        assert!(current.join("pointman-core-rs").is_file());
        let c = read_core_toml(&places(&home, true)).unwrap().unwrap();
        assert_eq!((c.bundle.clone(), c.python), (current.clone(), current.join("python")));
    }

    #[test]
    fn down_stops_core_and_leaves_the_board_and_the_node() {
        let home = scratch("down");
        let tarball = bundle(&home, true);
        let root = home.to_string_lossy().into_owned();
        let data = home.join(".local/share/message-board/board");
        up_with(
            &home,
            &mut Fake { ran: vec![], data: data.clone(), loaded: false, quiet: 0 },
            &args(&home, Some(&tarball), &root),
        )
        .unwrap();
        let mut m = Fake { ran: vec![], data: data.clone(), loaded: false, quiet: 0 };
        let mut out = Vec::new();
        down(&places(&home, true), &mut m, &mut out).unwrap();
        assert!(m.ran.iter().any(|a| a[..2] == ["launchctl", "bootout"] && a[2] == "gui/501/ai.pointman.core"));
        assert!(!m.ran.iter().any(|a| a.iter().any(|w| w.contains("messageboard.node"))));
        assert!(!home.join("Library/LaunchAgents/ai.pointman.core.plist").exists());
        assert!(data.join("node-token").exists() && core_toml_path(&places(&home, true)).exists());
        assert!(home.join(".config/pointman/agent.toml").exists());
        let said = String::from_utf8(out).unwrap();
        assert!(said.contains(&format!("Its data stays in {}", data.display())), "{said}");
    }

    #[test]
    fn on_linux_core_is_a_systemd_user_unit() {
        let home = scratch("linux");
        let p = places(&home, false);
        let c = CoreToml {
            server: "http://127.0.0.1:18787".into(),
            python_port: 18787,
            rust_port: 18788,
            data: home.join("board"),
            bundle: home.join("core/current"),
            python: home.join("checkout"),
            owner: "ada".into(),
            machine: "box1".into(),
            postgres_bin: Some("/run/current-system/sw/bin".into()),
            lan: None,
        };
        let mut m = Fake { ran: vec![], data: home.join("board"), loaded: false, quiet: 0 };
        install(&p, &mut m, &c, &mut Vec::new()).unwrap();
        let unit = std::fs::read_to_string(home.join(".config/systemd/user/pointman-core.service")).unwrap();
        let exe = home.join(".local/bin/pointman-node");
        assert!(unit.contains(&format!("ExecStart={} core run\nRestart=always\n", exe.display())), "{unit}");
        let ran: Vec<String> = m.ran.iter().map(|a| a.join(" ")).collect();
        assert_eq!(
            ran,
            [
                "systemctl --user daemon-reload",
                "systemctl --user enable pointman-core",
                "systemctl --user restart pointman-core"
            ]
        );
        down(&p, &mut m, &mut Vec::new()).unwrap_err(); // no core.toml: nothing to stop
    }

    #[test]
    fn the_wifi_door_is_pythons_lan_and_stays_in_core_toml() {
        let home = scratch("lan");
        let mut c: CoreToml = toml::from_str(
            "server = \"http://127.0.0.1:18787\"\npython_port = 18787\nrust_port = 18788\ndata = \"/b\"\n\
             bundle = \"/c\"\npython = \"/p\"\nowner = \"ada\"\nmachine = \"box1\"\n",
        )
        .unwrap();
        assert_eq!(c.lan, None); // a core.toml from before the door: closed
        assert!(!python_args(&c).contains(&"--lan".to_string()));
        c.lan = Some("192.168.1.20:8443".into());
        let args = python_args(&c);
        assert_eq!(args[args.len() - 2..], ["--lan", "192.168.1.20:8443"]);
        assert!(args.windows(2).any(|w| w == ["--host", "127.0.0.1"])); // the plain listener stays on loopback
        let text = core_toml_text(&c).unwrap();
        assert!(text.contains("lan = \"192.168.1.20:8443\""), "{text}");
        let _ = home;
    }

    #[test]
    fn core_restarts_as_its_person_under_sudo() {
        let home = scratch("restart");
        let sudo = Some(("ada", 501));
        assert_eq!(restart_argv(&places(&home, true), sudo).join(" "), "launchctl kickstart -k gui/501/ai.pointman.core");
        assert_eq!(restart_argv(&places(&home, false), sudo).join(" "), "systemctl --user -M ada@ restart pointman-core");
        assert_eq!(restart_argv(&places(&home, false), None).join(" "), "systemctl --user restart pointman-core");
    }

    #[test]
    fn up_keeps_every_path_it_is_given_as_an_absolute_one() {
        // as README's `--python .`: cargo runs this in node/, so `..` is the checkout (Python's `.` was kept as given,
        // and launchd started it in `/`). launchd and systemd start the board and the node in `/`
        let home = scratch("relative");
        let tarball = bundle(&home, true);
        let data = home.join(".local/share/message-board/board");
        let mut m = Fake { ran: vec![], data, loaded: false, quiet: 0 };
        let a = Up {
            python: Some(Path::new("..")),
            postgres_bin: Some(Path::new("./src")),
            root: Some("."),
            ..args(&home, Some(&tarball), "")
        };
        up_with(&home, &mut m, &a).unwrap();
        let c = read_core_toml(&places(&home, true)).unwrap().unwrap();
        let here = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(c.python, here.parent().unwrap());
        assert_eq!(c.postgres_bin, Some(here.join("src")));
        let agent = std::fs::read_to_string(home.join(".config/pointman/agent.toml")).unwrap();
        assert!(agent.contains(&format!("root = \"{}\"", std::env::current_dir().unwrap().display())), "{agent}");
    }

    #[test]
    fn up_waits_for_the_board_to_answer_and_gives_up_with_its_log() {
        let home = scratch("wait");
        let tarball = bundle(&home, true);
        let root = home.to_string_lossy().into_owned();
        let data = home.join(".local/share/message-board/board");
        // its first start: Python's packages install, so the board answers on the 4th look, before the node goes on
        let mut m = Fake { ran: vec![], data: data.clone(), loaded: false, quiet: 3 };
        let said = up_with(&home, &mut m, &args(&home, Some(&tarball), &root)).unwrap();
        let c = read_core_toml(&places(&home, true)).unwrap().unwrap();
        let looks: Vec<usize> = (0..m.ran.len()).filter(|i| m.ran[*i][0] == "GET").collect();
        assert_eq!(looks.len(), 4);
        assert_eq!(m.ran[looks[0]][1], format!("{}/v1/health", c.server));
        let node_job = m.ran.iter().position(|a| a.iter().any(|w| w.ends_with("messageboard.node.plist"))).unwrap();
        assert!(looks[3] < node_job, "{:?}", m.ran);
        assert!(said.contains("waiting for the board (its first start"), "{said}");

        // a board that never answers: up stops after BOARD_WAIT looks, with where its log is
        let mut never = Fake { ran: vec![], data, loaded: true, quiet: u32::MAX };
        let e = up_with(&home, &mut never, &args(&home, None, &root)).unwrap_err().to_string();
        assert_eq!(never.ran.iter().filter(|a| a[0] == "GET").count(), BOARD_WAIT as usize);
        let log = home.join("Library/Logs/pointman-core.log");
        assert!(e.contains(&c.server) && e.contains(&log.display().to_string()), "{e}");
        // 15 minutes, for a slow connection, and the way out last (MB-1214)
        assert_eq!(BOARD_WAIT, 15 * 60);
        assert!(e.ends_with("run the same line again, and it carries on from here"), "{e}");
    }

    #[test]
    fn the_owner_is_the_first_word_of_the_full_name_as_python_takes_it() {
        assert_eq!(owner_from("Ada Lovelace,,,"), "ada");
        assert_eq!(owner_from("José Ñ"), "jos");
        assert_eq!(owner_from(""), "me");
    }
}
