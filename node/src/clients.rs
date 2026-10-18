//! The coding clients agents run on, as extensions (James, thread 10399 [10869]: "I don't see why we would have an
//! allow list … the clients should be treated as extensions, so `pm add codex` should be all we need there"):
//!
//! - **A node runs any client it has.** Its program is found where a person's own install puts it (PATH, Homebrew,
//!   ~/.local/bin, Claude's own installer), else in the node's own copy. node-allow.toml has no say: its old
//!   `clients = [...]` does nothing now, and the node says so when it starts.
//! - **The node's own copy** is what `pm add codex` installs where there's none: npm's package, with `npm install -g
//!   --prefix` into `~/.local/share/message-board/clients/<name>`, beside the node's extensions. Never npm's global
//!   folder: a Homebrew cask's link is there already on a Mac, it can need root, and NixOS's is the read-only store.
//!   The package is this table's, never core's word. `pm upgrade` moves that copy to npm's newest; `pm remove` takes
//!   that folder away and nothing else. A client the person installed themselves shows as installed, and is never
//!   updated or removed from here (health's update does it the way it was installed, when someone asks).
//! - **Core hears which** in the stream's hello and update (`clients`, each `{id, version, how}`), looked at again
//!   every [`EVERY`] and after an install or removal, so core refuses a spawn or wake for one the node doesn't have,
//!   saying `pm add <client> --nodes <machine>`. A wake or spawn that reaches the node anyway says the same.

use std::io::Read;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use tracing::{info, warn};

use crate::config;
use crate::proto::OfferChange;
use crate::stream::Stream;

/// A coding client: its name (the agent type, and its program's), npm's package for it, and what it's called.
pub struct Client {
    pub name: &'static str,
    pub npm: &'static str,
    pub label: &'static str,
}

/// Every client a node can have (each workspace's catalogue has one entry each, from pointman-ai/pointman-<name>;
/// tests/fixtures/extensions has a copy).
pub const CLIENTS: [Client; 3] = [
    Client { name: "claude", npm: "@anthropic-ai/claude-code", label: "Claude Code" },
    Client { name: "codex", npm: "@openai/codex", label: "Codex CLI" },
    Client { name: "gemini", npm: "@google/gemini-cli", label: "Gemini CLI" },
];

/// The clients a node runs agents on (wakes.rs, codex.rs): Gemini CLI's agents don't run on nodes yet.
pub const RUNS: [&str; 2] = ["claude", "codex"];

/// How often what's installed is looked at again, for a client installed or removed by hand (or by `pm add` here).
pub const EVERY: Duration = Duration::from_secs(10);

/// How long npm may take to install or update one.
const NPM_WAIT: Duration = Duration::from_secs(900);

pub fn named(name: &str) -> Option<&'static Client> {
    CLIENTS.iter().find(|c| c.name == name)
}

/// What a client is called: Codex CLI. Anything else as it is.
pub fn label(name: &str) -> &str {
    named(name).map_or(name, |c| c.label)
}

/// What `pm add` says to run where a client is missing.
pub fn add_hint(name: &str, machine: &str) -> String {
    format!("`pm add {name} --nodes {machine}` installs it")
}

/// Where the node keeps its own copies: `clients/` beside its extensions.
pub fn dir_in(home: &Path) -> PathBuf {
    home.join(".local/share/message-board/clients")
}

/// Where a client's program is looked for here.
#[derive(Clone, Debug)]
pub struct Search {
    /// PATH's folders, first.
    pub path: Vec<PathBuf>,
    /// Then Homebrew's and the usual ones, as health and wakes looked (find_cli, find_claude).
    pub usual: Vec<PathBuf>,
    pub home: PathBuf,
    /// claude, when the node was given one (`--claude-bin`): before anything else.
    pub claude: Option<PathBuf>,
    /// The node's own copies (`<dir>/<name>/bin/<name>`), after the person's own.
    pub dir: PathBuf,
}

impl Search {
    /// This machine's: its PATH, home and the node's own folder. With `$POINTMAN_CLIENTS_IN` (tests), that folder
    /// only, as `--health-tools` is for the node.
    pub fn here(claude: Option<PathBuf>) -> Search {
        if let Some(dir) = config::env("CLIENTS_IN") {
            return Search::only(config::expand(Path::new(&dir)), claude);
        }
        let home = config::home();
        let path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
        Search {
            path,
            usual: vec!["/opt/homebrew/bin".into(), home.join(".local/bin"), "/usr/local/bin".into()],
            dir: dir_in(&home),
            home,
            claude,
        }
    }

    /// The clients the node has its own copy of, by name.
    pub fn ours_here(&self) -> Vec<&'static str> {
        CLIENTS.iter().filter(|c| self.ours(c.name).is_file()).map(|c| c.name).collect()
    }

    /// Only programs in `dir` (`--health-tools`, tests): no PATH, no usual places, and the node's copies in
    /// `home`'s folder. The claude the node was given still counts.
    pub fn only(dir: PathBuf, claude: Option<PathBuf>) -> Search {
        let home = config::home();
        Search { path: vec![dir], usual: vec![], dir: dir_in(&home), home, claude }
    }

    /// The node's own copy of a client's program, whether or not it's there.
    pub fn ours(&self, name: &str) -> PathBuf {
        self.dir.join(name).join("bin").join(name)
    }

    /// A client's program here: the one the node was given, the person's own, else the node's copy.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let given = if name == "claude" { self.claude.clone() } else { None };
        let mut places: Vec<PathBuf> = given.into_iter().collect();
        places.extend(self.path.iter().chain(&self.usual).map(|d| d.join(name)));
        if name == "claude" {
            places.push(self.home.join(".claude/local/claude")); // Claude's own installer, before it moved
        }
        places.push(self.ours(name));
        places.into_iter().find(|p| p.is_file())
    }

    /// Whether a program found is the node's own copy.
    pub fn is_ours(&self, path: &Path) -> bool {
        path.starts_with(&self.dir)
    }

    /// npm, on PATH or in the usual places, or (with those) NixOS's profiles, as sessions' PATH has them.
    fn npm(&self) -> Option<PathBuf> {
        let nix: Vec<PathBuf> = if self.usual.is_empty() {
            vec![]
        } else {
            crate::wakes::session_path().split(':').map(PathBuf::from).collect()
        };
        self.path.iter().chain(&self.usual).chain(&nix).map(|d| d.join("npm")).find(|p| p.is_file())
    }
}

/// A client found here, as core hears of it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Installed {
    pub id: String,
    /// npm's version, read from its package.json without starting it; "" when it wasn't from npm.
    pub version: String,
    /// `pointman` for the node's own copy; else how the person installed it: npm, cask, formula, native, nix, other.
    pub how: String,
}

/// Every client this machine has.
pub fn installed(search: &Search) -> Vec<Installed> {
    CLIENTS
        .iter()
        .filter_map(|c| {
            let path = search.find(c.name)?;
            let how = if search.is_ours(&path) { "pointman" } else { crate::health::clients::installed_how(&path).0 };
            let version = crate::health::clients::npm_version(&path, c.npm).unwrap_or_default();
            Some(Installed { id: c.name.into(), version, how: how.into() })
        })
        .collect()
}

/// What a person's own install is, said: "a Homebrew cask".
pub fn how_said(how: &str) -> &'static str {
    match how {
        "cask" => "a Homebrew cask",
        "formula" => "Homebrew",
        "npm" => "npm's global folder",
        "native" => "Claude's own installer",
        "nix" => "nix",
        _ => "installed by hand",
    }
}

/// `~/x` for a path in the home folder.
fn tilde(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Whether a client a wake or spawn asks for runs here: one the node runs agents on, installed. Its program.
pub fn check(search: &Search, name: &str, machine: &str) -> Result<PathBuf, String> {
    if !RUNS.contains(&name) {
        return Err(format!("{} agents don't run on nodes yet: they run {}", label(name), RUNS.join(", ")));
    }
    search
        .find(name)
        .ok_or_else(|| format!("{} isn't installed on {machine}: {}", label(name), add_hint(name, machine)))
}

/// One install or removal at a time per client, the CLI's and the node's job alike: an exclusive lock on
/// `<dir>/.<name>.lock`, held until it's dropped.
struct Lock(std::fs::File);

impl Lock {
    fn take(dir: &Path, name: &str) -> Result<Lock, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
        let file = dir.join(format!(".{name}.lock"));
        let f = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&file)
            .map_err(|e| format!("{}: {e}", file.display()))?;
        // SAFETY: a file descriptor this File owns, for as long as it's open
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(format!("locking {}: {}", file.display(), std::io::Error::last_os_error()));
        }
        Ok(Lock(f))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: as above; closing the file would release it too
        unsafe { libc::flock(self.0.as_raw_fd(), libc::LOCK_UN) };
    }
}

/// npm's version of the node's own copy, if there is one.
fn our_version(search: &Search, c: &Client) -> Option<String> {
    let ours = search.ours(c.name);
    ours.is_file().then(|| crate::health::clients::npm_version(&ours, c.npm)).flatten()
}

/// `pm add <client>` on this machine, or core's `extension.install` of one: the node's own copy from npm (the newest),
/// unless the person has one of their own, which is left as it is. Installed again, it's updated. What to say.
pub fn install(search: &Search, name: &str, machine: &str) -> Result<String, String> {
    let c = named(name).ok_or_else(|| format!("no client {name:?}: claude, codex or gemini"))?;
    let _one = Lock::take(&search.dir, name)?;
    if let Some(theirs) = search.find(name).filter(|p| !search.is_ours(p)) {
        let how = crate::health::clients::installed_how(&theirs).0;
        return Ok(format!(
            "{} is on {machine} already ({}, {}): it's yours, so it's left as it is",
            c.label,
            how_said(how),
            tilde(&theirs, &search.home)
        ));
    }
    let npm = search.npm().ok_or_else(|| {
        format!(
            "{} installs with npm, and {machine} has no npm: install Node.js there, or {} yourself",
            c.label, c.label
        )
    })?;
    let before = our_version(search, c);
    let prefix = search.dir.join(name);
    let mut argv = vec![npm.to_string_lossy().into_owned()];
    argv.extend(["install", "--global", "--prefix"].map(String::from));
    argv.push(prefix.to_string_lossy().into_owned());
    argv.extend(["--no-fund", "--no-audit", "--loglevel=error"].map(String::from));
    argv.push(format!("{}@latest", c.npm));
    // npm's own folder first, so its `#!/usr/bin/env node` finds the node beside it
    let path = std::iter::once(npm.parent().unwrap_or(Path::new("/")).display().to_string())
        .chain(std::env::var("PATH").ok())
        .chain([crate::wakes::session_path()])
        .collect::<Vec<_>>()
        .join(":");
    run(&argv, &path, NPM_WAIT).map_err(|e| format!("`npm install {}` failed on {machine}: {e}", c.npm))?;
    let ours = search.ours(name);
    if !ours.is_file() {
        return Err(format!(
            "npm installed {} on {machine}, but there's no {} to run",
            c.npm,
            tilde(&ours, &search.home)
        ));
    }
    let v = |v: &Option<String>| v.clone().unwrap_or_else(|| "?".into());
    let after = our_version(search, c);
    Ok(match before {
        None => format!("{} {} installed on {machine}, in {}", c.label, v(&after), tilde(&prefix, &search.home)),
        Some(_) if before == after => format!("{} {} on {machine}: up to date", c.label, v(&after)),
        Some(_) => format!("{} {} → {} on {machine}", c.label, v(&before), v(&after)),
    })
}

/// `pm upgrade` of the node's own copy: npm's newest. One the person installed is theirs to update. What to say.
pub fn upgrade(search: &Search, name: &str, machine: &str) -> Result<String, String> {
    let c = named(name).ok_or_else(|| format!("no client {name:?}: claude, codex or gemini"))?;
    if !search.ours(name).is_file() {
        return match search.find(name) {
            Some(theirs) => Ok(format!(
                "{} on {machine} is yours ({}, {}): left as it is",
                c.label,
                how_said(crate::health::clients::installed_how(&theirs).0),
                tilde(&theirs, &search.home)
            )),
            None => Err(format!("{} isn't installed on {machine}: {}", c.label, add_hint(name, machine))),
        };
    }
    install(search, name, machine)
}

/// `pm remove <client>`, or core's `extension.remove` of one: the node's own copy taken away, its whole folder. One
/// the person installed stays. What to say.
pub fn remove(search: &Search, name: &str, machine: &str) -> Result<String, String> {
    let c = named(name).ok_or_else(|| format!("no client {name:?}: claude, codex or gemini"))?;
    let _one = Lock::take(&search.dir, name)?;
    let folder = search.dir.join(name);
    let had = folder.exists();
    if had {
        std::fs::remove_dir_all(&folder).map_err(|e| format!("removing {}: {e}", folder.display()))?;
    }
    let theirs = search.find(name).map(|p| {
        let how = how_said(crate::health::clients::installed_how(&p).0);
        format!("{how}, {}", tilde(&p, &search.home))
    });
    Ok(match (had, theirs) {
        (true, None) => format!("{} is gone from {machine}", c.label),
        (true, Some(t)) => format!("{}'s copy from `pm add` is gone from {machine}; your own stays ({t})", c.label),
        (false, Some(t)) => format!("{} on {machine} is yours ({t}): `pm add` didn't install it, so it stays", c.label),
        (false, None) => format!("{} isn't on {machine}", c.label),
    })
}

/// Tells core what's installed now, when that's changed since it last heard (looked at off the runtime's threads).
/// Whether it changed.
pub async fn refresh(stream: &Stream, search: &Search) -> bool {
    let s = search.clone();
    let now = match tokio::task::spawn_blocking(move || installed(&s)).await {
        Ok(now) => now,
        Err(e) => {
            warn!("looking for clients stopped: {e}");
            return false;
        }
    };
    if now == stream.clients() {
        return false;
    }
    let names: Vec<&str> = now.iter().map(|c| c.id.as_str()).collect();
    info!("clients here now: {}", if names.is_empty() { "none".into() } else { names.join(", ") });
    stream.change_offer(OfferChange { clients: Some(now), ..Default::default() });
    true
}

/// Looks again every [`EVERY`] for as long as the node runs, for a client installed or removed by hand.
pub fn follow(stream: std::sync::Arc<Stream>, search: Search) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(EVERY).await;
            refresh(&stream, &search).await;
        }
    });
}

/// A program run with `path` as its PATH, its output kept, for at most `timeout`. Its last lines when it fails.
fn run(argv: &[String], path: &str, timeout: Duration) -> Result<(), String> {
    let (program, args) = argv.split_first().ok_or("nothing to run")?;
    let mut child = Command::new(program)
        .args(args)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    let read = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut b);
            }
            String::from_utf8_lossy(&b).into_owned()
        })
    };
    let out = read(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let err = read(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let end = Instant::now() + timeout;
    let status = loop {
        match child.try_wait().map_err(|e| e.to_string())? {
            Some(s) => break s,
            None if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("it didn't finish in {} s", timeout.as_secs()));
            }
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        return Ok(());
    }
    let said = if err.trim().is_empty() { out } else { err };
    let said: Vec<&str> = said.trim().lines().collect();
    Err(said[said.len().saturating_sub(3)..].join(" ").chars().take(400).collect())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A scratch home with nothing on PATH, and a fake npm that installs a package as npm would: its package.json
    /// (with the version in `<home>/npm-version`) and its program linked into `<prefix>/bin`.
    fn scratch(tag: &str) -> Search {
        let home = std::env::temp_dir().join(format!("mbn-clients-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("npmbin")).unwrap();
        let npm = home.join("npmbin/npm");
        std::fs::write(
            &npm,
            r#"#!/bin/sh
# install --global --prefix <prefix> ... <pkg>@latest
echo "$@" >> "$(dirname "$0")/calls"
prefix="$4"; for a in "$@"; do pkg="$a"; done; pkg="${pkg%@latest}"
[ -f "$(dirname "$0")/fail" ] && { echo "npm ERR! 404 Not Found - $pkg" >&2; exit 1; }
name=$(cat "$(dirname "$0")/bin-name")
mkdir -p "$prefix/lib/node_modules/$pkg" "$prefix/bin"
printf '{"version": "%s"}' "$(cat "$(dirname "$0")/version")" > "$prefix/lib/node_modules/$pkg/package.json"
printf '#!/bin/sh\necho fake\n' > "$prefix/lib/node_modules/$pkg/cli.js"
chmod +x "$prefix/lib/node_modules/$pkg/cli.js"
ln -sf "../lib/node_modules/$pkg/cli.js" "$prefix/bin/$name"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&npm, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(home.join("npmbin/version"), "0.150.0").unwrap();
        std::fs::write(home.join("npmbin/bin-name"), "codex").unwrap();
        Search {
            path: vec![home.join("bin")],
            usual: vec![home.join("npmbin")],
            dir: dir_in(&home),
            home,
            claude: None,
        }
    }

    /// A person's own install: `bin/<name>` linked to a Homebrew cask's program.
    fn theirs(s: &Search, name: &str) -> PathBuf {
        let real = s.home.join(format!("opt/homebrew/Caskroom/{name}/0.154.0/{name}"));
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "").unwrap();
        std::fs::create_dir_all(s.home.join("bin")).unwrap();
        let at = s.home.join("bin").join(name);
        std::os::unix::fs::symlink(&real, &at).unwrap();
        at
    }

    fn calls(s: &Search) -> String {
        std::fs::read_to_string(s.home.join("npmbin/calls")).unwrap_or_default()
    }

    #[test]
    fn the_node_installs_its_own_copy_from_npm_and_reports_it() {
        let s = scratch("install");
        assert_eq!(installed(&s), [], "nothing here yet");
        assert_eq!(
            check(&s, "codex", "nixos").unwrap_err(),
            "Codex CLI isn't installed on nixos: `pm add codex --nodes nixos` installs it"
        );
        let said = install(&s, "codex", "nixos").unwrap();
        assert_eq!(said, "Codex CLI 0.150.0 installed on nixos, in ~/.local/share/message-board/clients/codex");
        let prefix = s.dir.join("codex");
        assert_eq!(
            calls(&s).trim(),
            format!(
                "install --global --prefix {} --no-fund --no-audit --loglevel=error @openai/codex@latest",
                prefix.display()
            )
        );
        // found, and core hears it's the node's own, with npm's version
        assert_eq!(check(&s, "codex", "nixos").unwrap(), s.ours("codex"));
        assert_eq!(
            installed(&s),
            [Installed { id: "codex".into(), version: "0.150.0".into(), how: "pointman".into() }]
        );
        // again: npm's newest, said as a move
        std::fs::write(s.home.join("npmbin/version"), "0.154.0").unwrap();
        assert_eq!(upgrade(&s, "codex", "nixos").unwrap(), "Codex CLI 0.150.0 → 0.154.0 on nixos");
        assert_eq!(install(&s, "codex", "nixos").unwrap(), "Codex CLI 0.154.0 on nixos: up to date");
        // removed: its whole folder, and nothing else
        assert_eq!(remove(&s, "codex", "nixos").unwrap(), "Codex CLI is gone from nixos");
        assert!(!prefix.exists());
        assert!(s.dir.is_dir(), "the clients folder stays");
        assert_eq!(remove(&s, "codex", "nixos").unwrap(), "Codex CLI isn't on nixos");
        assert_eq!(installed(&s), []);
    }

    #[test]
    fn a_client_the_person_installed_is_theirs() {
        let s = scratch("theirs");
        let at = theirs(&s, "codex");
        assert_eq!(installed(&s), [Installed { id: "codex".into(), version: "".into(), how: "cask".into() }]);
        assert_eq!(check(&s, "codex", "mac-m4").unwrap(), at);
        // nothing installed over it, updated or removed
        assert_eq!(
            install(&s, "codex", "mac-m4").unwrap(),
            "Codex CLI is on mac-m4 already (a Homebrew cask, ~/bin/codex): it's yours, so it's left as it is"
        );
        assert_eq!(
            upgrade(&s, "codex", "mac-m4").unwrap(),
            "Codex CLI on mac-m4 is yours (a Homebrew cask, ~/bin/codex): left as it is"
        );
        assert_eq!(
            remove(&s, "codex", "mac-m4").unwrap(),
            "Codex CLI on mac-m4 is yours (a Homebrew cask, ~/bin/codex): `pm add` didn't install it, so it stays"
        );
        assert!(at.is_file());
        assert_eq!(calls(&s), "", "npm never ran");
    }

    #[test]
    fn a_person_s_own_is_found_before_the_node_s_and_removing_ours_leaves_it() {
        let s = scratch("both");
        install(&s, "codex", "studio").unwrap();
        let at = theirs(&s, "codex");
        assert_eq!(s.find("codex").unwrap(), at, "theirs first");
        assert_eq!(installed(&s)[0].how, "cask");
        assert_eq!(
            remove(&s, "codex", "studio").unwrap(),
            "Codex CLI's copy from `pm add` is gone from studio; your own stays (a Homebrew cask, ~/bin/codex)"
        );
        assert!(at.is_file());
    }

    #[test]
    fn what_can_t_be_installed_or_run_says_why() {
        let s = scratch("errors");
        std::fs::write(s.home.join("npmbin/fail"), "").unwrap();
        assert_eq!(
            install(&s, "codex", "nixos").unwrap_err(),
            "`npm install @openai/codex` failed on nixos: npm ERR! 404 Not Found - @openai/codex"
        );
        assert!(installed(&s).is_empty(), "a failed install isn't a client");
        assert_eq!(install(&s, "aider", "nixos").unwrap_err(), "no client \"aider\": claude, codex or gemini");
        assert_eq!(
            upgrade(&s, "codex", "nixos").unwrap_err(),
            "Codex CLI isn't installed on nixos: `pm add codex --nodes nixos` installs it"
        );
        // npm that installs no program
        std::fs::remove_file(s.home.join("npmbin/fail")).unwrap();
        std::fs::write(s.home.join("npmbin/bin-name"), "elsewhere").unwrap();
        assert!(install(&s, "codex", "nixos")
            .unwrap_err()
            .starts_with("npm installed @openai/codex on nixos, but there's no"));
        // gemini installs, but its agents don't run on nodes
        theirs(&s, "gemini");
        assert_eq!(
            check(&s, "gemini", "nixos").unwrap_err(),
            "Gemini CLI agents don't run on nodes yet: they run claude, codex"
        );
    }

    #[test]
    fn claude_is_the_one_the_node_was_given_then_claude_s_own_installer() {
        let mut s = scratch("claude");
        let local = s.home.join(".claude/local/claude");
        std::fs::create_dir_all(local.parent().unwrap()).unwrap();
        std::fs::write(&local, "").unwrap();
        assert_eq!(s.find("claude").unwrap(), local);
        let given = s.home.join("given-claude");
        std::fs::write(&given, "").unwrap();
        s.claude = Some(given.clone());
        assert_eq!(s.find("claude").unwrap(), given);
        assert_eq!(s.find("codex"), None, "the node's claude is only claude");
    }

    #[test]
    fn the_catalogue_s_entries_name_the_same_packages() {
        // each workspace's catalogue entry (pointman-ai/pointman-<name>'s extension.toml, copied in
        // tests/fixtures/extensions) and this table agree, so the apps show what's installed
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/extensions");
        for c in &CLIENTS {
            let text = std::fs::read_to_string(root.join(c.name).join("extension.toml")).unwrap();
            let t: toml::Table = text.parse().unwrap();
            assert_eq!(t["extension"]["id"].as_str(), Some(c.name));
            assert_eq!(t["extension"]["name"].as_str(), Some(c.label));
            assert_eq!(t["client"]["npm"].as_str(), Some(c.npm), "{}", c.name);
        }
    }
}
