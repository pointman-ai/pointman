//! The coding harnesses agents run on, as extensions (James, thread 10399 [10869]: "I don't see why we would have an
//! allow list … the harnesses should be treated as extensions, so `pm add codex` should be all we need there"):
//!
//! - **A node runs any harness it has.** Its program is found where a person's own install puts it (PATH, Homebrew,
//!   ~/.local/bin, Claude's own installer), else in the node's own copy.
//! - **The node installs one with nothing else on the machine** (James, thread 13661 [14112]: "everything should be
//!   fully installable without needing prerequisites"), each from its vendor and checked against the sha-256 they
//!   publish ([`Source`]): Claude Code is Anthropic's native build, set up by its own `claude install`; Codex CLI is
//!   OpenAI's release binary; Gemini CLI, only on npm, installs with the node's own Node.js (pinned here), never the
//!   machine's npm. The node's copies live in `~/.local/share/message-board/harnesses/<name>`, beside its extensions
//!   (Claude's in ~/.local/bin, where it updates itself, with a mark there that the node put it). `pm upgrade` moves
//!   one to its newest; `pm remove` takes away what the node put there and nothing else. A harness the person installed
//!   themselves shows as installed, and is never updated or removed from here (health's update does it the way it was
//!   installed, when someone asks).
//! - **On demand:** a spawn or wake for a harness the machine hasn't got installs it first ([`ensure`]), and the node
//!   says it does in its hello ([`INSTALL_KIND`]), so core lets those through rather than refusing them.
//! - **Core hears which** in the stream's hello and update (`harnesses`, each `{id, version, how}`), looked at again
//!   every [`EVERY`] and at once after an install or removal here, and node health reports again.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;
use tracing::{info, warn};

use crate::config;
use crate::fetch;
use crate::proto::OfferChange;
use crate::stream::Stream;

/// Where a harness comes from when the node installs it (a manifest's `[harness.install]`, harnessmanifest.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Anthropic's native build, its sha-256 from their manifest, set up by its own `claude install`: linked from
    /// ~/.local/bin/claude, and updating itself
    Native,
    /// the vendor's release binary on GitHub, checked against the sha-256 GitHub gives it, as the node's own copy: the
    /// latest release of `repo`, its `asset` with `{triple}` for this machine; `maker` says whose it is. `helpers` are
    /// more assets of the same release, each a program the first one runs, with where it looks for it from its own folder
    Release { repo: &'static str, asset: &'static str, helpers: &'static [Helper], maker: &'static str },
    /// npm's package, installed with the node's own Node.js, as the node's own copy
    Npm { package: &'static str },
    /// a download, `{platform}` in its url for this machine's, checked against the sha-256 given for that platform
    Binary { url: &'static str, sha256: &'static [(&'static str, &'static str)] },
    /// PyPI's package, installed by the node's own uv as a tool in the node's folder for it (Mistral Vibe's)
    Pypi { package: &'static str },
    /// its maker's update manifest (Antigravity CLI's): `url`, `{goplatform}` in it for this machine's, answers
    /// `{version, url, sha512}`, a .tar.gz checked against that sha-512, with its program `asset` in it
    Updater { url: &'static str, asset: &'static str },
}

/// A program a release's program runs: its `asset`, kept at `to` beside it; `linux` for one only Linux builds have.
#[derive(Debug, PartialEq, Eq)]
pub struct Helper {
    pub asset: &'static str,
    pub to: &'static str,
    pub linux: bool,
}

/// A coding harness: its name (the agent type), npm's package for it (its version's source for health and the
/// catalogue; "" for none), what it's called, where the node gets it and its program's names, looked for in this
/// order (the first is what the node installs it as). Each is its spec's (harnessspec.rs).
pub struct Harness {
    pub name: &'static str,
    pub npm: &'static str,
    pub label: &'static str,
    pub source: Source,
    pub binaries: &'static [&'static str],
}

/// Every harness a node can have, by its spec (harnessspec.rs; each workspace's catalogue has one entry each, from
/// pointman-ai/pointman-<name>; tests/fixtures/extensions has a copy).
pub fn all() -> impl Iterator<Item = &'static Harness> {
    crate::harnessspec::all().into_iter().map(|s| s.harness())
}

/// The harnesses a node runs agents on, as their specs say (Gemini CLI's agents don't run on nodes yet).
pub fn runs() -> Vec<&'static str> {
    crate::harnessspec::all().into_iter().filter(|s| s.runs()).map(|s| s.harness().name).collect()
}

/// The kind in the node's hello that says a spawn or wake for a harness it hasn't got installs it first ([`ensure`]):
/// no job of its own (as `agent.profile`).
pub const INSTALL_KIND: &str = "harness.install";

/// How often what's installed is looked at again, for a harness installed or removed by hand (or by `pm add` here).
pub const EVERY: Duration = Duration::from_secs(10);

/// How long npm, or Claude's own installer, may take to install or update one.
const NPM_WAIT: Duration = Duration::from_secs(900);

/// How long a vendor has to say what its newest is.
const ASK: Duration = Duration::from_secs(60);

/// Node.js for harnesses only on npm (Gemini CLI): this version's official build, each sha-256 from its SHASUMS256.txt.
const NODE_JS: &str = "v24.22.1";

/// The file in the node's copy that says the version of a release binary, and the mark in `harnesses/claude` that the
/// node ran Claude's own installer (its version).
const VERSION: &str = "version";
const NATIVE: &str = "native";

pub fn named(name: &str) -> Option<&'static Harness> {
    crate::harnessspec::named(name).map(|s| s.harness())
}

/// Whether `name` is a harness built into the node (claude, codex, gemini): one that's only its program, from its maker.
/// A harness an extension adds (zcode, grok…) is also that extension's package, and adding or upgrading it again
/// fetches core's newest package too, or its manifest stays the one first installed (AGC-86).
pub fn built_in(name: &str) -> bool {
    crate::harnessspec::BUILT_IN.iter().any(|s| s.harness().name == name)
}

/// What a harness is called: Codex CLI. Anything else as it is.
pub fn label(name: &str) -> &str {
    named(name).map_or(name, |c| c.label)
}

/// What `pm add` says to run where a harness is missing.
pub fn add_hint(name: &str, machine: &str) -> String {
    format!("`pm add {name} --nodes {machine}` installs it")
}

/// Where the node keeps its own copies: `harnesses/` beside its extensions.
pub fn dir_in(home: &Path) -> PathBuf {
    home.join(".local/share/message-board/harnesses")
}

/// Remove in 0.7. Move the installed programs once, without replacing an existing directory.
pub fn move_program_directory(home: &Path) -> std::io::Result<()> {
    let dest = dir_in(home);
    let old = dest.with_file_name("clients");
    if old.is_dir() && dest.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        std::fs::rename(old, dest)?;
    }
    Ok(())
}

/// This machine as Node.js names its builds: `darwin-arm64`.
fn node_platform() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", "x86_64") => "linux-x64",
        _ => return None,
    })
}

/// [`NODE_JS`]'s .tar.gz for this machine, and its sha-256.
fn node_js() -> Option<(String, &'static str)> {
    let platform = node_platform()?;
    let sha = match platform {
        "darwin-arm64" => "89c682593d76cd44233fa53b1563264e7de9cbb189cad169135c5b4fadfbc0a7",
        "darwin-x64" => "d132557e7ee2b85af08b0c8c34338e65c6430f2238d01f727728ef42dc83b035",
        "linux-arm64" => "33c37be234ba8bee041961047b19160f4d7d0f164e8e246f78bdd10feff148b3",
        _ => "eb6728e77c576a35162c122c45ccadf224d89ff00abc8dae46cc2897c6002d7c",
    };
    Some((format!("node-{NODE_JS}-{platform}.tar.gz"), sha))
}

/// This machine as Claude Code's native builds name it (`darwin-arm64`, `linux-x64-musl`), as its install.sh does.
pub fn claude_platform() -> Option<String> {
    let base = node_platform()?;
    let musl = Path::new("/lib/libc.musl-x86_64.so.1").exists() || Path::new("/lib/libc.musl-aarch64.so.1").exists();
    Some(if base.starts_with("linux") && musl { format!("{base}-musl") } else { base.to_string() })
}

/// This machine as release binaries on GitHub name it: musl's on Linux, which NixOS runs too.
pub fn release_triple() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "aarch64") => "aarch64-unknown-linux-musl",
        ("linux", "x86_64") => "x86_64-unknown-linux-musl",
        _ => return None,
    })
}

/// Where the node downloads harnesses from: each vendor's own, or stand-ins in a folder (tests).
#[derive(Clone, Debug, Default)]
pub struct Sources {
    /// Anthropic's releases of Claude Code's native build: `<claude>/latest`, `<claude>/<v>/manifest.json` and
    /// `<claude>/<v>/<platform>/claude`
    pub claude: String,
    /// Where a release binary's latest release is said, as GitHub's API gives it (its assets, each with its
    /// sha-256): `<releases>/<repo>/releases/latest`, or a stand-in's `<releases>/<harness>.json`
    pub releases: String,
    /// The node's own Node.js: its .tar.gz and the sha-256 it must have
    pub node: Option<(String, String)>,
}

impl Sources {
    /// The vendors'.
    pub fn vendors() -> Sources {
        Sources {
            claude: "https://downloads.claude.ai/claude-code-releases".into(),
            releases: "https://api.github.com/repos".into(),
            node: node_js().map(|(file, sha)| (format!("https://nodejs.org/dist/{NODE_JS}/{file}"), sha.into())),
        }
    }

    /// Stand-ins in `dir` (tests): `claude/` laid out as Anthropic's, `<harness>.json` as GitHub's answer for its
    /// latest release (`codex.json`), and `node.tar.gz` with its sha-256 in `node.tar.gz.sha256`.
    pub fn stand_ins(dir: &Path) -> Sources {
        let url = |p: &str| format!("file://{}", dir.join(p).display());
        let sha = std::fs::read_to_string(dir.join("node.tar.gz.sha256")).ok().map(|s| s.trim().to_string());
        Sources { claude: url("claude"), releases: url(""), node: sha.map(|s| (url("node.tar.gz"), s)) }
    }

    /// Where a harness's latest release on GitHub is said: "" when this node has nowhere to ask.
    fn release(&self, c: &Harness, repo: &str) -> String {
        let base = self.releases.trim_end_matches('/');
        match base {
            "" => String::new(),
            _ if base.starts_with("file://") => format!("{base}/{}.json", c.name),
            _ => format!("{base}/{repo}/releases/latest"),
        }
    }

    /// This node's: `$POINTMAN_HARNESS_SOURCES`'s stand-ins when it's set, else the vendors' unless `tests` (where
    /// harnesses are looked for only in a test's folder, and nothing is downloaded).
    fn here(tests: bool) -> Sources {
        match config::env("HARNESS_SOURCES") {
            Some(dir) => Sources::stand_ins(&config::expand(Path::new(&dir))),
            None if tests => Sources::default(),
            None => Sources::vendors(),
        }
    }
}

/// Where a harness's program is looked for here, and where it's installed from.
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
    /// Where the node downloads a harness it installs.
    pub sources: Sources,
}

impl Search {
    /// This machine's: its PATH, home and the node's own folder. With `$POINTMAN_HARNESSES_IN` (tests), that folder
    /// only, as `--health-tools` is for the node.
    pub fn here(claude: Option<PathBuf>) -> Search {
        if let Some(dir) = config::env("HARNESSES_IN") {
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
            sources: Sources::here(false),
        }
    }

    /// The harnesses the node has its own copy of, by name.
    pub fn ours_here(&self) -> Vec<&'static str> {
        let has = |c: &Harness| self.ours(c.name).is_file() || (c.source == Source::Native && self.native_ours());
        all().filter(|c| has(c)).map(|c| c.name).collect()
    }

    /// Only programs in `dir` (`--health-tools`, tests): no PATH, no usual places, and the node's copies in
    /// `home`'s folder. The claude the node was given still counts. Nothing is downloaded but from
    /// `$POINTMAN_HARNESS_SOURCES`'s stand-ins.
    pub fn only(dir: PathBuf, claude: Option<PathBuf>) -> Search {
        let home = config::home();
        Search { path: vec![dir], usual: vec![], dir: dir_in(&home), home, claude, sources: Sources::here(true) }
    }

    /// The node's own copy of a harness's program, whether or not it's there: its first program's name.
    pub fn ours(&self, name: &str) -> PathBuf {
        let program = named(name).and_then(|c| c.binaries.first().copied()).unwrap_or(name);
        self.dir.join(name).join("bin").join(program)
    }

    /// Where Claude's own installer links its native build.
    pub fn native_link(&self) -> PathBuf {
        self.home.join(".local/bin/claude")
    }

    /// Where Claude's own installer keeps its native builds.
    fn native_builds(&self) -> PathBuf {
        self.home.join(".local/share/claude")
    }

    /// The node's own Node.js and other runtimes: `runtimes/` beside its harnesses.
    pub fn runtimes(&self) -> PathBuf {
        self.dir.parent().unwrap_or(&self.dir).join("runtimes")
    }

    /// Whether the node ran Claude's own installer here (its mark), and its native build is still there.
    pub fn native_ours(&self) -> bool {
        self.dir.join("claude").join(NATIVE).is_file() && self.native_link().is_file()
    }

    /// A harness's program here: the one the node was given, the person's own (and where else its spec says), else
    /// the node's copy.
    pub fn find(&self, name: &str) -> Option<PathBuf> {
        let spec = crate::harnessspec::named(name);
        let programs = spec.map_or(&[][..], |s| s.harness().binaries);
        let programs: Vec<&str> = if programs.is_empty() { vec![name] } else { programs.to_vec() };
        let mut places: Vec<PathBuf> = spec.and_then(|s| s.given(self)).into_iter().collect();
        for program in &programs {
            places.extend(self.path.iter().chain(&self.usual).map(|d| d.join(program)));
        }
        places.extend(spec.map(|s| s.also_at(self)).unwrap_or_default());
        places.push(self.ours(name));
        places.into_iter().find(|p| p.is_file())
    }

    /// Whether a program found is the node's own copy: in its folder, or the native build of Claude's that it
    /// installed.
    pub fn is_ours(&self, path: &Path) -> bool {
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        if path.starts_with(&self.dir) || real(path).starts_with(real(&self.dir)) {
            return true;
        }
        self.native_ours() && real(path).starts_with(real(&self.native_builds()))
    }
}

/// A harness found here, as core hears of it.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Installed {
    pub id: String,
    /// Its version: the node's copy's, else npm's read from its package.json without starting it; "" when it can't
    /// be told that way.
    pub version: String,
    /// `pointman` for the node's own copy; else how the person installed it: npm, cask, formula, native, nix, other.
    pub how: String,
}

/// Every harness this machine has.
pub fn installed(search: &Search) -> Vec<Installed> {
    all()
        .filter_map(|c| {
            let path = search.find(c.name)?;
            let (how, version) = if search.is_ours(&path) {
                ("pointman", our_version(search, c))
            } else {
                (crate::health::harnesses::installed_how(&path).0, crate::health::harnesses::npm_version(&path, c.npm))
            };
            Some(Installed { id: c.name.into(), version: version.unwrap_or_default(), how: how.into() })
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

/// Where the node's own copy of a harness came from, said: health shows it beside its version.
pub fn source_said(c: &Harness) -> String {
    match c.source {
        Source::Native => "Anthropic's native build, installed by the node".into(),
        Source::Release { maker, .. } => format!("{maker}'s release build, installed by the node"),
        Source::Npm { .. } => "npm on the node's own Node.js, installed by the node".into(),
        Source::Binary { .. } => "its maker's download, installed by the node".into(),
        Source::Pypi { .. } => "PyPI with the node's own uv, installed by the node".into(),
        Source::Updater { .. } => "its maker's update manifest, installed by the node".into(),
    }
}

/// `~/x` for a path in the home folder.
fn tilde(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Whether a harness a wake or spawn asks for runs here: one the node runs agents on, installed. Its program.
pub fn check(search: &Search, name: &str, machine: &str) -> Result<PathBuf, String> {
    crate::harnessspec::runnable(name)?;
    search
        .find(name)
        .ok_or_else(|| format!("{} isn't installed on {machine}: {}", label(name), add_hint(name, machine)))
}

/// A wake's or spawn's harness, installed first when the machine hasn't got it (James, thread 13661 [14112]; loupe's
/// [14113]: on demand, so nothing is downloaded that isn't used): its program, and what installing it said, if it
/// was. One at a time with any other install of it; one that came in the meantime is used.
pub fn ensure(search: &Search, name: &str, machine: &str) -> Result<(PathBuf, Option<String>), String> {
    let c = crate::harnessspec::runnable(name)?.harness();
    if let Some(p) = search.find(name) {
        return Ok((p, None));
    }
    let _one = Lock::take(&search.dir, name)?;
    if let Some(p) = search.find(name) {
        return Ok((p, None));
    }
    let said = install_locked(search, c, machine)?;
    let p = search.find(name).ok_or_else(|| format!("{said}, but the node doesn't find it"))?;
    info!("{said}: installed for an agent that runs on it");
    Ok((p, Some(said)))
}

/// One install or removal at a time per harness, the CLI's and the node's job alike: an exclusive lock on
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
        f.lock().map_err(|e| format!("locking {}: {e}", file.display()))?;
        Ok(Lock(f))
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // closing the file would release it too
        let _ = self.0.unlock();
    }
}

/// The version of the node's own copy, if there is one: a native build's from where its link goes
/// (`~/.local/share/claude/versions/2.1.303`), a release binary's from the file beside it, npm's from its package.json
/// (a copy from npm before the node had its own Node.js too).
fn our_version(search: &Search, c: &Harness) -> Option<String> {
    if c.source == Source::Native && search.native_ours() {
        let real = std::fs::canonicalize(search.native_link()).ok()?;
        return real.file_name().map(|v| v.to_string_lossy().into_owned());
    }
    let ours = search.ours(c.name);
    if !ours.is_file() {
        return None;
    }
    let written = std::fs::read_to_string(search.dir.join(c.name).join(VERSION)).ok();
    written.map(|v| v.trim().to_string()).or_else(|| crate::health::harnesses::npm_version(&ours, c.npm))
}

/// Whether a vendor's word for its newest is a version: `2.1.303`.
fn is_version(v: &str) -> bool {
    let mut parts = v.split('.');
    let num = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()));
    num(parts.next())
        && num(parts.next())
        && parts.next().is_some_and(|p| p.chars().next().is_some_and(|c| c.is_ascii_digit()))
        && v.len() <= 64
        && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

/// What an install says: installed, up to date, or from one version to another.
fn said(c: &Harness, machine: &str, before: Option<String>, after: Option<String>, from: &str) -> String {
    let v = |v: &Option<String>| v.clone().unwrap_or_else(|| "?".into());
    match before {
        None => format!("{} {} installed on {machine}, {from}", c.label, v(&after)),
        Some(_) if before == after => format!("{} {} on {machine}: up to date", c.label, v(&after)),
        Some(_) => format!("{} {} → {} on {machine}", c.label, v(&before), v(&after)),
    }
}

/// `pm add <harness>` on this machine, or core's `extension.install` of one: the node's own copy, the newest from its
/// vendor, unless the person has one of their own, which is left as it is. Installed again, it's updated. What to say.
pub fn install(search: &Search, name: &str, machine: &str) -> Result<String, String> {
    let c = crate::harnessspec::resolve(name)?.harness();
    let _one = Lock::take(&search.dir, name)?;
    install_locked(search, c, machine)
}

/// [`install`], its lock held.
fn install_locked(search: &Search, c: &Harness, machine: &str) -> Result<String, String> {
    if let Some(theirs) = search.find(c.name).filter(|p| !search.is_ours(p)) {
        let how = crate::health::harnesses::installed_how(&theirs).0;
        return Ok(format!(
            "{} is on {machine} already ({}, {}): it's yours, so it's left as it is",
            c.label,
            how_said(how),
            tilde(&theirs, &search.home)
        ));
    }
    let said = match c.source {
        Source::Native => native(search, c, machine),
        Source::Release { repo, asset, helpers, maker } => release(search, c, (repo, asset, helpers, maker), machine),
        Source::Npm { package } => npm(search, c, package, machine),
        Source::Binary { url, sha256 } => download(search, c, url, sha256, machine),
        Source::Pypi { package } => pypi(search, c, package, machine),
        Source::Updater { url, asset } => updater(search, c, url, asset, machine),
    }?;
    changed();
    Ok(said)
}

/// Claude Code's native build, as Anthropic's install.sh gets it: the newest version, its sha-256 from that version's
/// manifest, the build checked against it, then its own `claude install latest`, which puts it in
/// ~/.local/share/claude and links ~/.local/bin/claude (and keeps it up to date from then on).
fn native(search: &Search, c: &Harness, machine: &str) -> Result<String, String> {
    let cant = |e: String| format!("{} couldn't be downloaded on {machine}: {e}", c.label);
    let platform =
        claude_platform().ok_or_else(|| cant("Anthropic has no build of it for this kind of machine".into()))?;
    let base = search.sources.claude.trim_end_matches('/');
    if base.is_empty() {
        return Err(cant("this node has nowhere to download it from".into()));
    }
    let latest = fetch::get(&format!("{base}/latest"), ASK).map_err(cant)?;
    let latest = String::from_utf8_lossy(&latest).trim().to_string();
    if !is_version(&latest) {
        return Err(cant(format!("{base}/latest didn't say a version")));
    }
    let before = our_version(search, c);
    let link = search.native_link();
    if before.as_deref() == Some(latest.as_str()) {
        return Ok(said(c, machine, before.clone(), before, ""));
    }
    let manifest = fetch::get(&format!("{base}/{latest}/manifest.json"), ASK).map_err(cant)?;
    let manifest: Value = serde_json::from_slice(&manifest).map_err(|e| cant(format!("its manifest: {e}")))?;
    let sha = manifest["platforms"][&platform]["checksum"]
        .as_str()
        .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| cant(format!("its manifest has no sha-256 for {platform}")))?;
    let folder = search.dir.join(c.name);
    let build = folder.join(format!("claude-{latest}-{platform}"));
    fetch::save_checked(&format!("{base}/{latest}/{platform}/claude"), sha, &build, fetch::WAIT).map_err(cant)?;
    let argv = [build.to_string_lossy().into_owned(), "install".into(), "latest".into()];
    let ran = run(&argv, &run_path(None), search, NPM_WAIT);
    let _ = std::fs::remove_file(&build);
    ran.map_err(|e| format!("Claude Code's installer (`claude install`) failed on {machine}: {e}"))?;
    if !link.is_file() {
        return Err(format!(
            "Claude Code's installer ran on {machine}, but there's no {} to run",
            tilde(&link, &search.home)
        ));
    }
    std::fs::write(folder.join(NATIVE), &latest).map_err(|e| format!("marking it as the node's: {e}"))?;
    let after = our_version(search, c);
    Ok(said(c, machine, before, after, &format!("Anthropic's native build, in {}", tilde(&link, &search.home))))
}

/// A release binary from GitHub (Codex CLI's): the latest release's asset (`codex-<triple>.tar.gz`), checked against
/// the sha-256 GitHub gives it, its program as the node's copy and its version beside it. Its helpers go beside the
/// program the same way, under their names without the triple.
fn release(
    search: &Search,
    c: &Harness,
    (repo, asset, helpers, maker): (&str, &str, &[Helper], &str),
    machine: &str,
) -> Result<String, String> {
    let cant = |e: String| format!("{} couldn't be downloaded on {machine}: {e}", c.label);
    let triple =
        release_triple().ok_or_else(|| cant("its vendor has no build of it for this kind of machine".into()))?;
    let latest = search.sources.release(c, repo);
    if latest.is_empty() {
        return Err(cant("this node has nowhere to download it from".into()));
    }
    let answer = fetch::get(&latest, ASK).map_err(cant)?;
    let answer: Value = serde_json::from_slice(&answer).map_err(|e| cant(format!("GitHub's answer: {e}")))?;
    let tag = answer["tag_name"].as_str().unwrap_or_default();
    let version = tag.rsplit_once('v').map_or(tag, |(_, v)| v); // rust-v0.163.0
    if !is_version(version) {
        return Err(cant(format!("its latest release ({tag:?}) doesn't name a version")));
    }
    let before = our_version(search, c);
    let ours = search.ours(c.name);
    let beside = |helper: &Helper| ours.with_file_name(helper.to);
    let helpers: Vec<&Helper> = helpers.iter().filter(|h| !h.linux || triple.contains("linux")).collect();
    // a copy that lacks a helper is installed again, the same version or not
    if before.as_deref() == Some(version) && ours.is_file() && helpers.iter().all(|&h| beside(h).is_file()) {
        return Ok(said(c, machine, before.clone(), before, ""));
    }
    let get = |template: &str| -> Result<(String, Vec<u8>), String> {
        let file = template.replace("{triple}", triple).replace("{platform}", node_platform().unwrap_or_default());
        let asset = answer["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["name"] == file.as_str())
            .ok_or_else(|| cant(format!("its release {tag} has no {file}")))?;
        let url =
            asset["browser_download_url"].as_str().ok_or_else(|| cant(format!("GitHub gives no link to {file}")))?;
        let sha = asset["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .ok_or_else(|| cant(format!("GitHub gives no sha-256 for {file}, so it isn't used")))?;
        let tgz = fetch::get_checked(url, sha, fetch::WAIT).map_err(cant)?;
        Ok((file.trim_end_matches(".tar.gz").to_string(), tgz))
    };
    // the helpers first: the program is never replaced by one that's left without them
    let (program, tgz) = get(asset)?;
    for helper in helpers {
        let (name, tgz) = get(helper.asset)?;
        fetch::unpack_file(&tgz, &name, &beside(helper)).map_err(cant)?;
    }
    fetch::unpack_file(&tgz, &program, &ours).map_err(cant)?;
    std::fs::write(search.dir.join(c.name).join(VERSION), version).map_err(|e| format!("its version: {e}"))?;
    let after = our_version(search, c);
    let at = tilde(&search.dir.join(c.name), &search.home);
    Ok(said(c, machine, before, after, &format!("{maker}'s release build, in {at}")))
}

/// A download (a manifest's `binary`): this machine's platform's, checked against the sha-256 given for it, as the
/// node's copy. Its version is the one it says it is, when it says.
fn download(
    search: &Search,
    c: &Harness,
    url: &str,
    sha256: &[(&str, &str)],
    machine: &str,
) -> Result<String, String> {
    let cant = |e: String| format!("{} couldn't be downloaded on {machine}: {e}", c.label);
    let platform = node_platform().ok_or_else(|| cant("there's no build of it for this kind of machine".into()))?;
    let sha = sha256
        .iter()
        .find(|(p, _)| *p == platform)
        .map(|(_, s)| *s)
        .ok_or_else(|| cant(format!("its manifest has no build for {platform}")))?;
    let before = our_version(search, c);
    let ours = search.ours(c.name);
    fetch::save_checked(&url.replace("{platform}", platform), sha, &ours, fetch::WAIT).map_err(cant)?;
    crate::compat::set_mode(&ours, 0o755).map_err(|e| cant(e.to_string()))?;
    let after = our_version(search, c);
    let at = tilde(&search.dir.join(c.name), &search.home);
    Ok(said(c, machine, before, after, &format!("its maker's download, in {at}")))
}

/// This machine as Go names its builds (`darwin_arm64`), the names an update manifest's url takes.
fn go_platform() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin_arm64",
        ("macos", "x86_64") => "darwin_amd64",
        ("linux", "aarch64") => "linux_arm64",
        ("linux", "x86_64") => "linux_amd64",
        _ => return None,
    })
}

/// Its maker's update manifest (a manifest's `updater`, Antigravity CLI's, as its install.sh reads it): this machine's
/// newest version, its .tar.gz checked against the sha-512 the manifest gives, the program `asset` in it as the node's
/// copy and its version beside it. The same version again is left as it is.
fn updater(search: &Search, c: &Harness, url: &str, asset: &str, machine: &str) -> Result<String, String> {
    let cant = |e: String| format!("{} couldn't be downloaded on {machine}: {e}", c.label);
    let platform = go_platform().ok_or_else(|| cant("its maker has no build of it for this kind of machine".into()))?;
    let answer = fetch::get(&url.replace("{goplatform}", platform), ASK).map_err(cant)?;
    let answer: Value = serde_json::from_slice(&answer).map_err(|e| cant(format!("its update manifest: {e}")))?;
    let field = |k: &str| answer[k].as_str().filter(|s| !s.is_empty());
    let version = field("version")
        .filter(|v| is_version(v))
        .ok_or_else(|| cant("its update manifest doesn't name a version".into()))?;
    let (Some(link), Some(sha512)) = (field("url"), field("sha512")) else {
        return Err(cant("its update manifest gives no link and sha-512 for it".into()));
    };
    let before = our_version(search, c);
    let ours = search.ours(c.name);
    if before.as_deref() == Some(version) && ours.is_file() {
        return Ok(said(c, machine, before.clone(), before, ""));
    }
    let tgz = fetch::get_checked_sha512(link, sha512, fetch::WAIT).map_err(cant)?;
    fetch::unpack_file(&tgz, asset, &ours).map_err(cant)?;
    std::fs::write(search.dir.join(c.name).join(VERSION), version).map_err(|e| format!("its version: {e}"))?;
    let after = our_version(search, c);
    let at = tilde(&search.dir.join(c.name), &search.home);
    Ok(said(c, machine, before, after, &format!("from its maker's update manifest, in {at}")))
}

/// The node's own Node.js ([`NODE_JS`]), for harnesses only on npm: downloaded and checked the first time one needs
/// it, into `runtimes/`. Its folder.
pub fn own_node(search: &Search) -> Result<PathBuf, String> {
    let (url, sha) = search.sources.node.clone().ok_or("this node has nowhere to download Node.js from")?;
    let name = url.rsplit('/').next().unwrap_or("node").trim_end_matches(".tar.gz").to_string();
    let (runtimes, at) = (search.runtimes(), search.runtimes().join(&name));
    if at.join("bin/node").is_file() && at.join("bin/npm").exists() {
        return Ok(at);
    }
    let tgz = fetch::get_checked(&url, &sha, fetch::WAIT)?;
    let new = runtimes.join(format!(".{name}.new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&new);
    let unpacked = fetch::unpack_all(&tgz, &new, 1).and_then(|()| {
        if new.join("bin/node").is_file() && new.join("bin/npm").exists() {
            Ok(())
        } else {
            Err(format!("{name}.tar.gz has no bin/node and bin/npm"))
        }
    });
    if let Err(e) = unpacked {
        let _ = std::fs::remove_dir_all(&new);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(&at);
    std::fs::rename(&new, &at).map_err(|e| format!("moving it to {}: {e}", at.display()))?;
    info!("Node.js {NODE_JS} is the node's own now, in {}", at.display());
    Ok(at)
}

/// npm's package (Gemini CLI's), the newest, with the node's own Node.js: `npm install -g --prefix` into the
/// node's folder, never npm's global one (a Homebrew cask's link is there already on a Mac, it can need root, and
/// NixOS's is the read-only store), and never the machine's own npm.
fn npm(search: &Search, c: &Harness, package: &str, machine: &str) -> Result<String, String> {
    let node = own_node(search)
        .map_err(|e| format!("{} needs Node.js, which the node brings, and it couldn't on {machine}: {e}", c.label))?;
    let bin = node.join("bin");
    let before = our_version(search, c);
    let prefix = search.dir.join(c.name);
    let mut argv = vec![bin.join("npm").to_string_lossy().into_owned()];
    argv.extend(["install", "--global", "--prefix"].map(String::from));
    argv.push(prefix.to_string_lossy().into_owned());
    argv.extend(["--no-fund", "--no-audit", "--loglevel=error"].map(String::from));
    argv.push(format!("{package}@latest"));
    // its own Node.js first, so npm's `#!/usr/bin/env node` and packages' scripts find it and no other
    run(&argv, &run_path(Some(&bin)), search, NPM_WAIT)
        .map_err(|e| format!("`npm install {package}` failed on {machine}: {e}"))?;
    let ours = search.ours(c.name);
    if !ours.is_file() {
        return Err(format!("npm installed {package} on {machine}, but there's no {} to run", tilde(&ours, &search.home)));
    }
    let _ = std::fs::remove_file(prefix.join(VERSION)); // npm's package.json says it
    let after = our_version(search, c);
    let at = tilde(&prefix, &search.home);
    Ok(said(c, machine, before, after, &format!("from npm with the node's own Node.js, in {at}")))
}

/// The Python a PyPI harness's tool runs on: uv's own, never the machine's (Mistral Vibe pins 3.12).
const PYPI_PYTHON: &str = "3.12";

/// A PyPI package (Mistral Vibe's), with the node's own uv: `uv tool install` into the harness's folder, its
/// environment in `tools/`, its programs linked in `bin/`, and uv's own Python and cache for it in `python/` and
/// `cache/`, so removing it takes everything with it. A person's uv tools, Python and cache are never touched.
/// Installed again, it's the newest. Its version is what `uv tool list` says.
fn pypi(search: &Search, c: &Harness, package: &str, machine: &str) -> Result<String, String> {
    let uv = config::find_uv()
        .ok_or_else(|| format!("{} needs uv, which the node brings, and there's none on {machine}", c.label))?;
    pypi_with(&uv, search, c, package, machine)
}

/// [`pypi`] with this uv.
fn pypi_with(uv: &Path, search: &Search, c: &Harness, package: &str, machine: &str) -> Result<String, String> {
    let uv = uv.to_string_lossy().into_owned();
    let before = our_version(search, c);
    let folder = search.dir.join(c.name);
    // uv runs in the harnesses' folder (as npm does), there before the lock that makes it when called on its own
    std::fs::create_dir_all(&folder).map_err(|e| format!("making {}: {e}", folder.display()))?;
    let env = [
        ("UV_TOOL_DIR", folder.join("tools")),
        ("UV_TOOL_BIN_DIR", folder.join("bin")),
        ("UV_PYTHON_INSTALL_DIR", folder.join("python")),
        ("UV_CACHE_DIR", folder.join("cache")),
    ];
    let mut argv = vec![uv.clone()];
    argv.extend(["tool", "install", "--force", "--managed-python", "--python", PYPI_PYTHON].map(String::from));
    argv.push(format!("{package}@latest"));
    run_env(&argv, &run_path(None), &env, search, NPM_WAIT)
        .map_err(|e| format!("`uv tool install {package}` failed on {machine}: {e}"))?;
    let ours = search.ours(c.name);
    if !ours.is_file() {
        return Err(format!(
            "uv installed {package} on {machine}, but there's no {} to run",
            tilde(&ours, &search.home)
        ));
    }
    let listed = run_env(&[uv, "tool".into(), "list".into()], &run_path(None), &env, search, ASK).unwrap_or_default();
    let version = listed.lines().find_map(|l| l.strip_prefix(&format!("{package} v"))).map(str::trim);
    match version.filter(|v| is_version(v)) {
        Some(v) => std::fs::write(folder.join(VERSION), v).map_err(|e| format!("its version: {e}"))?,
        None => {
            let _ = std::fs::remove_file(folder.join(VERSION));
        }
    }
    let after = our_version(search, c);
    let at = tilde(&folder, &search.home);
    Ok(said(c, machine, before, after, &format!("from PyPI with the node's own uv, in {at}")))
}

/// `pm upgrade` of the node's own copy: its vendor's newest. One the person installed is theirs to update. What to
/// say.
pub fn upgrade(search: &Search, name: &str, machine: &str) -> Result<String, String> {
    let c = crate::harnessspec::resolve(name)?.harness();
    match search.find(name) {
        Some(p) if search.is_ours(&p) => install(search, name, machine),
        Some(theirs) => Ok(format!(
            "{} on {machine} is yours ({}, {}): left as it is",
            c.label,
            how_said(crate::health::harnesses::installed_how(&theirs).0),
            tilde(&theirs, &search.home)
        )),
        None => Err(format!("{} isn't installed on {machine}: {}", c.label, add_hint(name, machine))),
    }
}

/// `pm remove <harness>`, or core's `extension.remove` of one: what the node put there taken away (its folder; for
/// Claude Code, the native build its installer linked, but never ~/.claude, its settings and sign-in). One the person
/// installed stays. What to say.
pub fn remove(search: &Search, name: &str, machine: &str) -> Result<String, String> {
    let c = crate::harnessspec::resolve(name)?.harness();
    let _one = Lock::take(&search.dir, name)?;
    let folder = search.dir.join(name);
    let mut had = folder.exists();
    if c.source == Source::Native && search.native_ours() {
        let link = search.native_link();
        std::fs::remove_file(&link).map_err(|e| format!("removing {}: {e}", link.display()))?;
        let builds = search.native_builds().join("versions");
        if builds.exists() {
            std::fs::remove_dir_all(&builds).map_err(|e| format!("removing {}: {e}", builds.display()))?;
        }
        had = true;
    }
    if folder.exists() {
        std::fs::remove_dir_all(&folder).map_err(|e| format!("removing {}: {e}", folder.display()))?;
    }
    if had {
        changed();
    }
    let theirs = search.find(name).map(|p| {
        let how = how_said(crate::health::harnesses::installed_how(&p).0);
        format!("{how}, {}", tilde(&p, &search.home))
    });
    Ok(match (had, theirs) {
        (true, None) => format!("{} is gone from {machine}", c.label),
        (true, Some(t)) => format!("{}'s copy from `pm add` is gone from {machine}; your own stays ({t})", c.label),
        (false, Some(t)) => format!("{} on {machine} is yours ({t}): `pm add` didn't install it, so it stays", c.label),
        (false, None) => format!("{} isn't on {machine}", c.label),
    })
}

/// Each install or removal here, counted: what's installed is looked at again at once ([`follow`]), and node health
/// reports again (health/report.rs).
fn installs() -> &'static tokio::sync::watch::Sender<u64> {
    static SENDER: OnceLock<tokio::sync::watch::Sender<u64>> = OnceLock::new();
    SENDER.get_or_init(|| tokio::sync::watch::channel(0).0)
}

pub(crate) fn changed() {
    installs().send_modify(|n| *n += 1);
}

/// What hears of each install or removal here.
pub fn watch_installs() -> tokio::sync::watch::Receiver<u64> {
    installs().subscribe()
}

/// Tells core what's installed now, when that's changed since it last heard (looked at off the runtime's threads).
/// Whether it changed.
pub async fn refresh(stream: &Stream, search: &Search) -> bool {
    let s = search.clone();
    let now = match tokio::task::spawn_blocking(move || installed(&s)).await {
        Ok(now) => now,
        Err(e) => {
            warn!("looking for harnesses stopped: {e}");
            return false;
        }
    };
    if now == stream.harnesses() {
        return false;
    }
    let names: Vec<&str> = now.iter().map(|c| c.id.as_str()).collect();
    info!("harnesses here now: {}", if names.is_empty() { "none".into() } else { names.join(", ") });
    stream.change_offer(OfferChange { harnesses: Some(now), ..Default::default() });
    true
}

/// Looks again every [`EVERY`] for as long as the node runs, for a harness installed or removed by hand, and at once
/// after one installed or removed here (a spawn's or wake's, [`ensure`]).
pub fn follow(stream: std::sync::Arc<Stream>, search: Search) {
    let mut installs = watch_installs();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(EVERY) => {}
                _ = installs.changed() => {}
            }
            refresh(&stream, &search).await;
        }
    });
}

/// The PATH an installer runs with: `first`, then the node's, then sessions'.
fn run_path(first: Option<&Path>) -> String {
    first
        .map(|p| p.display().to_string())
        .into_iter()
        .chain(std::env::var("PATH").ok())
        .chain([crate::wakes::session_path()])
        .collect::<Vec<_>>()
        .join(":")
}

/// An installer run with `path` as its PATH and `search`'s home as its HOME, in the node's own harnesses folder (never
/// the node's working folder, whose `.npmrc` npm would read, and which may be gone), its output kept, for at most
/// `timeout`. Its last lines when it fails.
fn run(argv: &[String], path: &str, search: &Search, timeout: Duration) -> Result<(), String> {
    run_env(argv, path, &[], search, timeout).map(|_| ())
}

/// [`run`] with these in its environment too: what it printed, when it worked.
fn run_env(
    argv: &[String],
    path: &str,
    env: &[(&str, PathBuf)],
    search: &Search,
    timeout: Duration,
) -> Result<String, String> {
    let (program, args) = argv.split_first().ok_or("nothing to run")?;
    let mut child = start(
        Command::new(program)
            .args(args)
            .envs(env.iter().map(|(k, v)| (*k, v.as_os_str())))
            .env("PATH", path)
            .env("HOME", &search.home)
            .current_dir(&search.dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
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
        return Ok(out);
    }
    let said = if err.trim().is_empty() { out } else { err };
    let said: Vec<&str> = said.trim().lines().collect();
    Err(said[said.len().saturating_sub(3)..].join(" ").chars().take(400).collect())
}

/// `cmd` started, tried again for up to about a second while its program is "Text file busy" (ETXTBSY). On Linux a
/// program the node has just written can't run while a child that another thread forked meanwhile still holds it
/// open for writing, until that child's exec closes it. Renaming it into place doesn't help: it's the same file.
pub(crate) fn start(cmd: &mut Command) -> std::io::Result<std::process::Child> {
    let mut wait = Duration::from_millis(5);
    loop {
        match cmd.spawn() {
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && wait < Duration::from_secs(1) => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            started => return started,
        }
    }
}

/// [`start`] for tokio's Command, waiting between tries without holding the runtime's thread (MB-580: docs_publish's
/// `spacesheep`, termkeep's keeper).
pub(crate) async fn start_async(cmd: &mut tokio::process::Command) -> std::io::Result<tokio::process::Child> {
    let mut wait = Duration::from_millis(5);
    loop {
        match cmd.spawn() {
            Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) && wait < Duration::from_secs(1) => {
                tokio::time::sleep(wait).await;
                wait *= 2;
            }
            started => return started,
        }
    }
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use crate::fetch::tests::tar_gz;

    /// npm as the node uses it, in the node's own Node.js: `install --global --prefix <prefix> ... <pkg>@latest` puts
    /// the package's package.json (with the version in `~/npm/version`) and its program linked into `<prefix>/bin`.
    /// Its calls, and which `node` it found, go in `~/npm/`.
    const NPM: &str = r#"#!/bin/sh
echo "$@" >> "$HOME/npm/calls"
command -v node >> "$HOME/npm/which-node"
prefix="$4"; for a in "$@"; do pkg="$a"; done; pkg="${pkg%@latest}"
[ -f "$HOME/npm/fail" ] && { echo "npm ERR! 404 Not Found - $pkg" >&2; exit 1; }
name=$(cat "$HOME/npm/bin-name")
mkdir -p "$prefix/lib/node_modules/$pkg" "$prefix/bin"
printf '{"version": "%s"}' "$(cat "$HOME/npm/version")" > "$prefix/lib/node_modules/$pkg/package.json"
printf '#!/bin/sh\necho fake\n' > "$prefix/lib/node_modules/$pkg/cli.js"
chmod +x "$prefix/lib/node_modules/$pkg/cli.js"
ln -sf "../lib/node_modules/$pkg/cli.js" "$prefix/bin/$name"
"#;

    /// Claude Code's native build as far as the node uses it: `install latest` puts it in
    /// `~/.local/share/claude/versions/<v>` and links `~/.local/bin/claude`, as its own installer does. Its calls go in
    /// `~/claude-calls`; with `~/claude-fails` it fails as an installer would.
    fn claude_build(version: &str) -> String {
        format!(
            r#"#!/bin/sh
echo "$@" >> "$HOME/claude-calls"
[ -f "$HOME/claude-fails" ] && {{ echo "Setting up Claude Code..."; echo "error: no space left on device" >&2; exit 1; }}
mkdir -p "$HOME/.local/share/claude/versions" "$HOME/.local/bin"
cp "$0" "$HOME/.local/share/claude/versions/{version}"
ln -sf "$HOME/.local/share/claude/versions/{version}" "$HOME/.local/bin/claude"
"#
        )
    }

    fn executable(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// A scratch home with nothing on PATH, and the vendors' downloads as stand-ins in `<home>/sources`: Codex CLI's
    /// release 0.150.0, Claude Code's native 2.1.300, and a Node.js whose npm is [`NPM`].
    fn scratch(tag: &str) -> Search {
        let home = std::env::temp_dir().join(format!("mbn-harnesses-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(home.join("npm")).unwrap();
        std::fs::write(home.join("npm/version"), "0.62.0").unwrap();
        std::fs::write(home.join("npm/bin-name"), "gemini").unwrap();
        let sources = home.join("sources");
        std::fs::create_dir_all(&sources).unwrap();
        let node =
            tar_gz(&[("node-v24/bin/node", b"#!/bin/sh\n", 0o755), ("node-v24/bin/npm", NPM.as_bytes(), 0o755)], &[]);
        std::fs::write(sources.join("node.tar.gz"), &node).unwrap();
        std::fs::write(sources.join("node.tar.gz.sha256"), fetch::sha256_hex(&node)).unwrap();
        let s = Search {
            path: vec![home.join("bin")],
            usual: vec![],
            dir: dir_in(&home),
            sources: Sources::stand_ins(&sources),
            home,
            claude: None,
        };
        codex_release(&s, "0.150.0");
        claude_release(&s, "2.1.300");
        s
    }

    /// Codex CLI's latest release on GitHub: `version`, its build for this machine, and GitHub's sha-256 of it.
    fn codex_release(s: &Search, version: &str) {
        let triple = release_triple().unwrap();
        let tgz = tar_gz(
            &[(&format!("codex-{triple}"), format!("#!/bin/sh\necho codex {version}\n").as_bytes(), 0o755)],
            &[],
        );
        let file = s.home.join(format!("sources/codex-{version}.tar.gz"));
        std::fs::write(&file, &tgz).unwrap();
        let answer = json!({"tag_name": format!("rust-v{version}"), "assets": [
            {"name": "codex-other.tar.gz", "browser_download_url": "file:///nowhere", "digest": "sha256:00"},
            {"name": format!("codex-{triple}.tar.gz"), "browser_download_url": format!("file://{}", file.display()),
             "digest": format!("sha256:{}", fetch::sha256_hex(&tgz))}]});
        let mut answer = answer;
        for kind in ["codex-code-mode-host", "bwrap"] {
            let helper = format!("{kind}-{triple}");
            let tgz = tar_gz(&[(&helper, format!("#!/bin/sh\necho {kind} {version}\n").as_bytes(), 0o755)], &[]);
            let file = s.home.join(format!("sources/{kind}-{version}.tar.gz"));
            std::fs::write(&file, &tgz).unwrap();
            answer["assets"].as_array_mut().unwrap().push(json!({"name": format!("{helper}.tar.gz"),
                "browser_download_url": format!("file://{}", file.display()),
                "digest": format!("sha256:{}", fetch::sha256_hex(&tgz))}));
        }
        std::fs::write(s.home.join("sources/codex.json"), answer.to_string()).unwrap();
    }

    /// Claude Code's newest native build, as Anthropic's releases folder has it: `latest`, its manifest with the
    /// sha-256s, and the build for this machine.
    fn claude_release(s: &Search, version: &str) {
        let platform = claude_platform().unwrap();
        let base = s.home.join("sources/claude");
        let build = claude_build(version);
        executable(&base.join(version).join(&platform).join("claude"), &build);
        let manifest = json!({"version": version, "platforms": {
            "win32-x64": {"checksum": "0".repeat(64)}, platform: {"checksum": fetch::sha256_hex(build.as_bytes())}}});
        std::fs::write(base.join(version).join("manifest.json"), manifest.to_string()).unwrap();
        std::fs::write(base.join("latest"), format!("{version}\n")).unwrap();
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

    fn read(s: &Search, file: &str) -> String {
        std::fs::read_to_string(s.home.join(file)).unwrap_or_default()
    }

    use serde_json::json;

    #[test]
    fn program_directory_moves_only_when_destination_is_absent() {
        let s = scratch("move-programs");
        let old = dir_in(&s.home).with_file_name("clients");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("program"), "old").unwrap();
        move_program_directory(&s.home).unwrap();
        let dest = dir_in(&s.home);
        assert!(!old.exists());
        assert_eq!(std::fs::read_to_string(dest.join("program")).unwrap(), "old");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("program"), "another").unwrap();
        move_program_directory(&s.home).unwrap();
        assert_eq!(std::fs::read_to_string(old.join("program")).unwrap(), "another");
        assert_eq!(std::fs::read_to_string(dest.join("program")).unwrap(), "old");
    }

    #[test]
    fn the_node_installs_codex_from_openai_s_release_and_reports_it() {
        let s = scratch("install");
        assert_eq!(installed(&s), [], "nothing here yet");
        assert_eq!(
            check(&s, "codex", "nixos").unwrap_err(),
            "Codex CLI isn't installed on nixos: `pm add codex --nodes nixos` installs it"
        );
        let said = install(&s, "codex", "nixos").unwrap();
        assert_eq!(
            said,
            "Codex CLI 0.150.0 installed on nixos, OpenAI's release build, in ~/.local/share/message-board/harnesses/codex"
        );
        // the release's program, as the node's own copy
        assert_eq!(std::fs::read_to_string(s.ours("codex")).unwrap(), "#!/bin/sh\necho codex 0.150.0\n");
        assert_eq!(check(&s, "codex", "nixos").unwrap(), s.ours("codex"));
        assert_eq!(
            installed(&s),
            [Installed { id: "codex".into(), version: "0.150.0".into(), how: "pointman".into() }]
        );
        assert_eq!(s.ours_here(), ["codex"]);
        // again: the newest release, said as a move
        codex_release(&s, "0.154.0");
        assert_eq!(upgrade(&s, "codex", "nixos").unwrap(), "Codex CLI 0.150.0 → 0.154.0 on nixos");
        // up to date: nothing downloaded (its build is gone, and isn't asked for)
        std::fs::remove_file(s.home.join("sources/codex-0.154.0.tar.gz")).unwrap();
        assert_eq!(install(&s, "codex", "nixos").unwrap(), "Codex CLI 0.154.0 on nixos: up to date");
        // removed: its whole folder, and nothing else
        assert_eq!(remove(&s, "codex", "nixos").unwrap(), "Codex CLI is gone from nixos");
        assert!(!s.dir.join("codex").exists());
        assert!(s.dir.is_dir(), "the harnesses folder stays");
        assert_eq!(remove(&s, "codex", "nixos").unwrap(), "Codex CLI isn't on nixos");
        assert_eq!(installed(&s), []);
    }

    #[test]
    fn claude_is_anthropic_s_native_build_set_up_by_its_own_installer() {
        let s = scratch("native");
        let said = install(&s, "claude", "air").unwrap();
        assert_eq!(said, "Claude Code 2.1.300 installed on air, Anthropic's native build, in ~/.local/bin/claude");
        // its own installer ran, in this home, and the build it was given is gone
        assert_eq!(read(&s, "claude-calls"), "install latest\n");
        let link = s.home.join(".local/bin/claude");
        assert_eq!(s.find("claude").unwrap(), link, "found where it put it, though PATH hasn't it");
        assert!(s.is_ours(&link));
        assert_eq!(
            installed(&s),
            [Installed { id: "claude".into(), version: "2.1.300".into(), how: "pointman".into() }]
        );
        assert_eq!(s.ours_here(), ["claude"]);
        assert_eq!(std::fs::read_dir(s.dir.join("claude")).unwrap().count(), 1, "only its mark: {:?}", s.dir);
        // up to date: nothing downloaded or run
        assert_eq!(upgrade(&s, "claude", "air").unwrap(), "Claude Code 2.1.300 on air: up to date");
        assert_eq!(read(&s, "claude-calls"), "install latest\n");
        claude_release(&s, "2.1.303");
        assert_eq!(upgrade(&s, "claude", "air").unwrap(), "Claude Code 2.1.300 → 2.1.303 on air");
        // removed: its link and builds, never ~/.claude (its settings and sign-in)
        std::fs::create_dir_all(s.home.join(".claude")).unwrap();
        std::fs::write(s.home.join(".claude/.credentials.json"), "{}").unwrap();
        assert_eq!(remove(&s, "claude", "air").unwrap(), "Claude Code is gone from air");
        assert!(std::fs::symlink_metadata(&link).is_err());
        assert!(!s.home.join(".local/share/claude/versions").exists());
        assert!(s.home.join(".claude/.credentials.json").is_file());
        assert_eq!(installed(&s), []);
    }

    #[test]
    fn a_native_claude_the_person_installed_is_theirs() {
        let mut s = scratch("native-theirs");
        s.usual = vec![s.home.join(".local/bin")];
        let real = s.home.join(".local/share/claude/versions/2.1.290");
        executable(&real, "#!/bin/sh\n");
        std::fs::create_dir_all(s.home.join(".local/bin")).unwrap();
        std::os::unix::fs::symlink(&real, s.home.join(".local/bin/claude")).unwrap();
        assert_eq!(installed(&s)[0].how, "native");
        assert_eq!(
            install(&s, "claude", "studio").unwrap(),
            "Claude Code is on studio already (Claude's own installer, ~/.local/bin/claude): it's yours, so it's left as it is"
        );
        assert_eq!(
            remove(&s, "claude", "studio").unwrap(),
            "Claude Code on studio is yours (Claude's own installer, ~/.local/bin/claude): `pm add` didn't install it, so it stays"
        );
        assert!(real.is_file());
        assert_eq!(read(&s, "claude-calls"), "", "its installer never ran");
    }

    #[test]
    fn gemini_installs_from_npm_with_the_node_s_own_node_js_never_the_machine_s() {
        let s = scratch("npm");
        // the machine's own npm, on PATH: never used
        executable(&s.home.join("bin/npm"), "#!/bin/sh\necho mine >> \"$HOME/machine-npm\"\nexit 1\n");
        let said = install(&s, "gemini", "nixos").unwrap();
        assert_eq!(
            said,
            "Gemini CLI 0.62.0 installed on nixos, from npm with the node's own Node.js, in ~/.local/share/message-board/harnesses/gemini"
        );
        let node = s.runtimes().join("node");
        let prefix = s.dir.join("gemini");
        assert_eq!(
            read(&s, "npm/calls").trim(),
            format!(
                "install --global --prefix {} --no-fund --no-audit --loglevel=error @google/gemini-cli@latest",
                prefix.display()
            )
        );
        assert_eq!(
            read(&s, "npm/which-node").trim(),
            node.join("bin/node").display().to_string(),
            "its own node first"
        );
        assert_eq!(read(&s, "machine-npm"), "");
        assert_eq!(
            installed(&s),
            [Installed { id: "gemini".into(), version: "0.62.0".into(), how: "pointman".into() }]
        );
        // its Node.js is kept: not downloaded again
        std::fs::remove_file(s.home.join("sources/node.tar.gz")).unwrap();
        std::fs::write(s.home.join("npm/version"), "0.63.0").unwrap();
        assert_eq!(upgrade(&s, "gemini", "nixos").unwrap(), "Gemini CLI 0.62.0 → 0.63.0 on nixos");
        assert_eq!(std::fs::read_dir(s.runtimes()).unwrap().count(), 1, "nothing half-unpacked beside it");
    }

    #[test]
    fn an_update_manifest_harness_is_its_newest_build_checked_against_its_sha512() {
        use sha2::{Digest, Sha512};
        let s = scratch("updater");
        let sources = s.home.join("sources");
        let c = Harness {
            name: "antigravity",
            npm: "",
            label: "Antigravity CLI",
            source: Source::Updater { url: "", asset: "antigravity" },
            binaries: &["agy"],
        };
        // its maker's manifest for this machine, and the .tar.gz it names
        let publish = |version: &str, body: &[u8], sha: Option<&str>| {
            let tgz = tar_gz(&[("antigravity", body, 0o755), ("README", b"no", 0o644)], &[]);
            let file = sources.join(format!("agy-{version}.tar.gz"));
            std::fs::write(&file, &tgz).unwrap();
            let sha = sha.map_or_else(|| format!("{:x}", Sha512::digest(&tgz)), String::from);
            let answer = json!({"version": version, "url": format!("file://{}", file.display()), "sha512": sha});
            std::fs::write(sources.join(format!("{}.json", go_platform().unwrap())), answer.to_string()).unwrap();
        };
        let url = format!("file://{}/{{goplatform}}.json", sources.display());
        publish("1.5.14", b"#!/bin/sh\necho one\n", None);
        let at = "~/.local/share/message-board/harnesses/antigravity";
        assert_eq!(
            updater(&s, &c, &url, "antigravity", "nixos").unwrap(),
            format!("Antigravity CLI 1.5.14 installed on nixos, from its maker's update manifest, in {at}")
        );
        assert_eq!(std::fs::read_to_string(s.ours("antigravity")).unwrap(), "#!/bin/sh\necho one\n");
        assert_eq!(
            updater(&s, &c, &url, "antigravity", "nixos").unwrap(),
            "Antigravity CLI 1.5.14 on nixos: up to date"
        );
        // a build whose sha-512 isn't the manifest's is never used
        publish("1.5.15", b"#!/bin/sh\necho two\n", Some(&"0".repeat(128)));
        assert!(updater(&s, &c, &url, "antigravity", "nixos").unwrap_err().contains("sha-512"));
        assert_eq!(std::fs::read_to_string(s.ours("antigravity")).unwrap(), "#!/bin/sh\necho one\n");
        publish("1.5.15", b"#!/bin/sh\necho two\n", None);
        assert_eq!(updater(&s, &c, &url, "antigravity", "nixos").unwrap(), "Antigravity CLI 1.5.14 → 1.5.15 on nixos");
        std::fs::write(sources.join(format!("{}.json", go_platform().unwrap())), r#"{"version":"1.5.16"}"#).unwrap();
        assert!(updater(&s, &c, &url, "antigravity", "nixos").unwrap_err().contains("no link and sha-512"));
    }

    #[test]
    fn a_pypi_harness_installs_with_the_node_s_uv_all_of_it_in_its_own_folder() {
        let s = scratch("pypi");
        let uv = s.home.join("node-uv/uv");
        // a stand-in uv: notes how it ran; `tool install` links the program, `tool list` says the version
        executable(
            &uv,
            "#!/bin/sh\nprintf '%s|%s|%s|%s|%s\\n' \"$*\" \"$UV_TOOL_DIR\" \"$UV_TOOL_BIN_DIR\" \"$UV_PYTHON_INSTALL_DIR\" \
             \"$UV_CACHE_DIR\" >> \"$HOME/uv-calls\"\n\
             case \"$2\" in\n  install) mkdir -p \"$UV_TOOL_BIN_DIR\" && printf '#!/bin/sh\\n' > \"$UV_TOOL_BIN_DIR/vibe\" \
             && chmod 755 \"$UV_TOOL_BIN_DIR/vibe\" ;;\n  list) printf 'mistral-vibe v%s\\n- vibe\\n' \"$(cat \"$HOME/uv-version\")\" ;;\nesac\n",
        );
        std::fs::write(s.home.join("uv-version"), "3.1.0").unwrap();
        let c = Harness {
            name: "vibe",
            npm: "",
            label: "Mistral Vibe",
            source: Source::Pypi { package: "mistral-vibe" },
            binaries: &["vibe"],
        };
        let said = pypi_with(&uv, &s, &c, "mistral-vibe", "studio").unwrap();
        assert_eq!(
            said,
            "Mistral Vibe 3.1.0 installed on studio, from PyPI with the node's own uv, in ~/.local/share/message-board/harnesses/vibe"
        );
        let folder = s.dir.join("vibe");
        let at = |d: &str| folder.join(d).display().to_string();
        let calls = read(&s, "uv-calls");
        let calls: Vec<&str> = calls.lines().collect();
        assert_eq!(
            calls[0],
            format!(
                "tool install --force --managed-python --python 3.12 mistral-vibe@latest|{}|{}|{}|{}",
                at("tools"),
                at("bin"),
                at("python"),
                at("cache")
            )
        );
        assert!(calls[1].starts_with("tool list|"));
        assert!(s.ours("vibe").is_file());
        assert_eq!(std::fs::read_to_string(folder.join(VERSION)).unwrap(), "3.1.0");
        assert!(
            !s.home.join(".local/share/uv").exists() && !s.home.join(".cache/uv").exists(),
            "the person's uv stays as it was"
        );
        // installed again, it's the newest
        std::fs::write(s.home.join("uv-version"), "3.2.0").unwrap();
        assert_eq!(pypi_with(&uv, &s, &c, "mistral-vibe", "studio").unwrap(), "Mistral Vibe 3.1.0 → 3.2.0 on studio");
        // a failed install says uv's last words
        executable(&uv, "#!/bin/sh\necho 'No solution found for mistral-vibe' >&2\nexit 1\n");
        assert!(pypi_with(&uv, &s, &c, "mistral-vibe", "studio").unwrap_err().contains("No solution found"));
        let _ = std::fs::remove_dir_all(&s.home);
    }

    #[test]
    fn a_harness_the_person_installed_is_theirs() {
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
        assert!(!s.dir.join("codex").exists(), "nothing downloaded");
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
    fn a_copy_from_npm_before_is_still_the_node_s_and_its_upgrade_is_the_release() {
        // `pm add codex` from before: npm's package in the node's folder
        let s = scratch("old-npm");
        let pkg = s.dir.join("codex/lib/node_modules/@openai/codex");
        executable(&pkg.join("bin/codex.js"), "#!/usr/bin/env node\n");
        std::fs::write(pkg.join("package.json"), r#"{"version": "0.140.0"}"#).unwrap();
        std::fs::create_dir_all(s.dir.join("codex/bin")).unwrap();
        std::os::unix::fs::symlink("../lib/node_modules/@openai/codex/bin/codex.js", s.ours("codex")).unwrap();
        assert_eq!(
            installed(&s),
            [Installed { id: "codex".into(), version: "0.140.0".into(), how: "pointman".into() }]
        );
        assert_eq!(upgrade(&s, "codex", "nixos").unwrap(), "Codex CLI 0.140.0 → 0.150.0 on nixos");
        assert!(
            !std::fs::symlink_metadata(s.ours("codex")).unwrap().file_type().is_symlink(),
            "the binary, not npm's link"
        );
    }

    #[test]
    fn an_installer_just_written_runs_once_nothing_holds_it_open_for_writing() {
        // a child another thread forks holds the node's new program open for writing until its own exec; on Linux
        // the program can't run until then ("Text file busy"), so it's started again a moment later
        let dir = std::env::temp_dir().join(format!("mbn-harnesses-{}-busy", std::process::id()));
        let program = dir.join("installer");
        executable(&program, "#!/bin/sh\nexit 0\n");
        let held = std::fs::OpenOptions::new().write(true).open(&program).unwrap();
        let closes = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            drop(held);
        });
        let status = start(Command::new(&program).stdout(Stdio::null())).unwrap().wait().unwrap();
        closes.join().unwrap();
        assert!(status.success());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_s_helpers_are_installed_beside_it_and_a_copy_without_one_gets_it() {
        let s = scratch("helper");
        install(&s, "codex", "nixos").unwrap();
        let helper = s.ours("codex").with_file_name("codex-code-mode-host");
        assert!(std::fs::read_to_string(&helper).unwrap().contains("codex-code-mode-host 0.150.0"));
        assert_eq!(s.ours("codex").with_file_name("codex-resources/bwrap").is_file(), cfg!(target_os = "linux"));
        std::fs::remove_file(&helper).unwrap();
        install(&s, "codex", "nixos").unwrap();
        assert!(helper.is_file(), "the same version, installed again for its helper");
    }

    #[test]
    fn what_can_t_be_installed_or_run_says_why() {
        let s = scratch("errors");
        let triple = release_triple().unwrap();
        // GitHub's sha-256 isn't the download's
        let mut answer: Value = serde_json::from_str(&read(&s, "sources/codex.json")).unwrap();
        answer["assets"][1]["digest"] = json!(format!("sha256:{}", "0".repeat(64)));
        std::fs::write(s.home.join("sources/codex.json"), answer.to_string()).unwrap();
        let err = install(&s, "codex", "nixos").unwrap_err();
        assert!(err.starts_with("Codex CLI couldn't be downloaded on nixos: file://"), "{err}");
        assert!(err.ends_with(&format!("not {}: not used", "0".repeat(64))), "{err}");
        assert!(installed(&s).is_empty(), "a failed install isn't a harness");
        // none for this machine, or no sha-256 at all
        answer["assets"][1]["name"] = json!("codex-elsewhere.tar.gz");
        std::fs::write(s.home.join("sources/codex.json"), answer.to_string()).unwrap();
        assert_eq!(
            install(&s, "codex", "nixos").unwrap_err(),
            format!(
                "Codex CLI couldn't be downloaded on nixos: its release rust-v0.150.0 has no codex-{triple}.tar.gz"
            )
        );
        codex_release(&s, "0.150.0");
        let mut answer: Value = serde_json::from_str(&read(&s, "sources/codex.json")).unwrap();
        answer["assets"][1].as_object_mut().unwrap().remove("digest");
        std::fs::write(s.home.join("sources/codex.json"), answer.to_string()).unwrap();
        assert_eq!(
            install(&s, "codex", "nixos").unwrap_err(),
            format!("Codex CLI couldn't be downloaded on nixos: GitHub gives no sha-256 for codex-{triple}.tar.gz, so it isn't used")
        );
        // Claude's installer failing: its own last words
        std::fs::write(s.home.join("claude-fails"), "").unwrap();
        assert_eq!(
            install(&s, "claude", "air").unwrap_err(),
            "Claude Code's installer (`claude install`) failed on air: error: no space left on device"
        );
        assert!(installed(&s).is_empty());
        assert!(!s.dir.join("claude").join(NATIVE).exists());
        assert_eq!(std::fs::read_dir(s.dir.join("claude")).unwrap().count(), 0, "its download is gone");
        // npm failing; and Node.js that isn't what was pinned
        std::fs::write(s.home.join("npm/fail"), "").unwrap();
        assert_eq!(
            install(&s, "gemini", "nixos").unwrap_err(),
            "`npm install @google/gemini-cli` failed on nixos: npm ERR! 404 Not Found - @google/gemini-cli"
        );
        let mut s2 = scratch("errors-node");
        s2.sources.node.as_mut().unwrap().1 = "1".repeat(64);
        let err = install(&s2, "gemini", "nixos").unwrap_err();
        assert!(
            err.starts_with("Gemini CLI needs Node.js, which the node brings, and it couldn't on nixos: "),
            "{err}"
        );
        assert!(err.ends_with("not used"), "{err}");
        assert!(!s2.runtimes().join("node").exists());
        // nowhere to download from (a test's node with no stand-ins)
        s2.sources = Sources::default();
        assert_eq!(
            install(&s2, "codex", "nixos").unwrap_err(),
            "Codex CLI couldn't be downloaded on nixos: this node has nowhere to download it from"
        );
        assert_eq!(install(&s, "aider", "nixos").unwrap_err(), "no harness called aider here: `pm add aider`");
        // Wakes and spawns reject an unknown extension before attempting any download.
        assert_eq!(check(&s, "aider", "nixos").unwrap_err(), "no harness called aider here: `pm add aider`");
        assert_eq!(ensure(&s, "aider", "nixos").unwrap_err(), "no harness called aider here: `pm add aider`");
        assert_eq!(
            upgrade(&s, "codex", "nixos").unwrap_err(),
            "Codex CLI isn't installed on nixos: `pm add codex --nodes nixos` installs it"
        );
        // gemini installs, but its agents don't run on nodes
        theirs(&s, "gemini");
        assert_eq!(
            check(&s, "gemini", "nixos").unwrap_err(),
            "Gemini CLI agents don't run on nodes yet: they run claude, codex"
        );
    }

    #[test]
    fn a_spawn_or_wake_installs_its_harness_first_once() {
        let s = scratch("ensure");
        let mut heard = watch_installs();
        heard.borrow_and_update();
        // two at once: one installs, the other uses it
        let (a, b) = std::thread::scope(|t| {
            let one = t.spawn(|| ensure(&s, "codex", "air"));
            let two = t.spawn(|| ensure(&s, "codex", "air"));
            (one.join().unwrap().unwrap(), two.join().unwrap().unwrap())
        });
        assert_eq!((a.0.clone(), b.0.clone()), (s.ours("codex"), s.ours("codex")));
        let installs: Vec<String> = [a.1, b.1].into_iter().flatten().collect();
        assert_eq!(
            installs,
            ["Codex CLI 0.150.0 installed on air, OpenAI's release build, in ~/.local/share/message-board/harnesses/codex"]
        );
        assert!(heard.has_changed().unwrap(), "what's installed is looked at again, and health reports");
        // there now: nothing downloaded
        std::fs::remove_file(s.home.join("sources/codex.json")).unwrap();
        assert_eq!(ensure(&s, "codex", "air").unwrap(), (s.ours("codex"), None));
        // one that can't be installed says why, and one agents don't run on isn't installed
        assert!(ensure(&s, "claude", "air").is_ok());
        let err = ensure(&s, "gemini", "air").unwrap_err();
        assert_eq!(err, "Gemini CLI agents don't run on nodes yet: they run claude, codex");
        assert!(!s.dir.join("gemini").exists());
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
    fn vendors_name_this_machine_s_builds() {
        assert!(is_version("2.1.303") && is_version("0.163.0") && is_version("1.2.3-beta.1"));
        assert!(!is_version("<html>") && !is_version("2.1") && !is_version("") && !is_version("2.1.3; rm -rf /"));
        let v = Sources::vendors();
        let codex = v.release(&crate::codex::HARNESS, "openai/codex");
        if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            assert_eq!(claude_platform().as_deref(), Some("darwin-arm64"));
            assert_eq!(release_triple(), Some("aarch64-apple-darwin"));
            let (url, sha) = v.node.unwrap();
            assert_eq!(url, "https://nodejs.org/dist/v24.22.1/node-v24.22.1-darwin-arm64.tar.gz");
            assert_eq!(sha, "89c682593d76cd44233fa53b1563264e7de9cbb189cad169135c5b4fadfbc0a7");
        }
        if cfg!(target_os = "linux") {
            assert!(release_triple().unwrap().ends_with("-unknown-linux-musl"), "musl's, which NixOS runs");
        }
        assert_eq!(v.claude, "https://downloads.claude.ai/claude-code-releases");
        assert_eq!(codex, "https://api.github.com/repos/openai/codex/releases/latest");
    }

    /// The vendors' real downloads (~400 MB), into a scratch home: their answers' shapes and sha-256s as this file reads
    /// them, Claude's own installer under another HOME, and Gemini CLI on the node's own Node.js. Run by hand:
    /// `cargo test --bin pointman harnesses::tests::the_vendors_real_builds -- --ignored --nocapture`.
    #[test]
    #[ignore = "downloads from Anthropic, GitHub, nodejs.org and npm"]
    fn the_vendors_real_builds_install_into_a_scratch_home() {
        let home = std::env::temp_dir().join(format!("mbn-harnesses-real-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let s = Search {
            path: vec![],
            usual: vec![],
            dir: dir_in(&home),
            sources: Sources::vendors(),
            home: home.clone(),
            claude: None,
        };
        for name in ["codex", "claude", "gemini"] {
            let started = Instant::now();
            let said = install(&s, name, "scratch").unwrap_or_else(|e| panic!("{name}: {e}"));
            eprintln!("{said} ({:.0} s)", started.elapsed().as_secs_f64());
            let program = s.find(name).unwrap();
            assert!(s.is_ours(&program), "{name}: {}", program.display());
            let mut cmd = Command::new(&program);
            cmd.arg("--version").env("HOME", &home);
            if name == "gemini" {
                // its `#!/usr/bin/env node`: the node's own Node.js
                cmd.env(
                    "PATH",
                    format!(
                        "{}:/usr/bin:/bin",
                        s.runtimes().join(format!("node-{NODE_JS}-{}", node_platform().unwrap())).join("bin").display()
                    ),
                );
            }
            let out = cmd.output().unwrap();
            eprintln!("  {} --version: {}", name, String::from_utf8_lossy(&out.stdout).trim());
            assert!(out.status.success(), "{name} --version: {}", String::from_utf8_lossy(&out.stderr));
        }
        let got = installed(&s);
        eprintln!("{got:?}");
        assert_eq!(got.len(), 3);
        assert!(got.iter().all(|c| c.how == "pointman" && is_version(&c.version)), "{got:?}");
        for name in ["codex", "claude", "gemini"] {
            eprintln!("{}", remove(&s, name, "scratch").unwrap());
        }
        assert_eq!(installed(&s), []);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_catalogue_s_entries_name_the_same_packages() {
        // each workspace's catalogue entry (pointman-ai/pointman-<name>'s extension.toml, copied in
        // tests/fixtures/extensions) and this table agree, so the apps show what's installed
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/extensions");
        for c in all() {
            let text = std::fs::read_to_string(root.join(c.name).join("extension.toml")).unwrap();
            let t: toml::Table = text.parse().unwrap();
            assert_eq!(t["extension"]["id"].as_str(), Some(c.name));
            assert_eq!(t["extension"]["name"].as_str(), Some(c.label));
            assert_eq!(t["harness"]["npm"].as_str(), Some(c.npm), "{}", c.name);
        }
    }
}
