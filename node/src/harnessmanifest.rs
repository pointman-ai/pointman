//! Harnesses that ship as an extension (AGC-17, thread 16150): the extension's `[harness]` (manifest v2) says how the node
//! installs it, how it signs in, its command line, how MCP servers and instructions reach it and its words for a usage
//! limit, and [`ManifestHarness`] is its spec (harnessspec.rs) from that, so a new harness is an extension rather than a
//! node release. How its runs talk ([`Protocol`]) is code the node has; the rest is data.
//!
//! - **Which:** each extension installed here with a `[harness]` whose id isn't a built-in harness's (theirs is their
//!   spec's; tests/fixtures/extensions describes them in the same words, and a test checks they agree). Looked at again
//!   when asked, at most every [`AGAIN`].
//! - **Runs:** `text` (its answer is what it prints; the prompt an argument or its input) and `claude-stream` (Claude
//!   Code's stream-json in and out, so its steps show as Claude Code's do). `codex-exec` is Codex CLI's own, and `acp`
//!   waits for the node's ACP host (AGC-35): a harness on those is known here and installed, but not run.
//! - **Its own home** per agent (`home_env`), where its MCP config and instructions file go: in the node's state
//!   folder, `homes/<harness>/<agent>`. Its sign-in in that home is AGC-19's.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use regex::Regex;
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::harnesses::{Harness, Source};
use crate::harnessspec::{Check, HarnessSpec, CommandLine, Event, McpVia, Outcome, Protocol, Session, SignIn};

/// How long what's installed is taken as known before it's looked at again.
const AGAIN: Duration = Duration::from_secs(2);

mod opencode;
mod vibe;

/// The platforms a download names its builds by (harnesses.rs's `node_platform`).
const PLATFORMS: [&str; 4] = ["darwin-arm64", "darwin-x64", "linux-arm64", "linux-x64"];

/// The node's permission modes (wakes.rs PERMISSION_MODES).
const MODES: [&str; 4] = ["auto", "default", "acceptEdits", "plan"];

/// The placeholders an item of `run.args` may be, whole (and `{home}`, anywhere in one).
const PLACEHOLDERS: [&str; 7] = ["prompt", "permissions", "model", "add_dirs", "session", "mcp", "instructions"];

/// The placeholders in a word, as core finds them (manifest.py's PLACEHOLDER): braces round anything else (JSON) aren't.
fn placeholders(s: &str) -> Vec<String> {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{([a-z_]+)\}").unwrap()).captures_iter(s).map(|c| c[1].to_string()).collect()
}

/// An extension's `[harness]`, as docs/dev/extensions.md has it.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    #[serde(default)]
    pub npm: Option<String>,
    pub binaries: Vec<String>,
    pub protocol: Protocol,
    /// whether its agents can join a voice call ([`HarnessSpec::live`])
    #[serde(default)]
    pub live: bool,
    #[serde(default)]
    pub home_env: Option<String>,
    #[serde(default)]
    pub api_keys: Vec<String>,
    pub install: Install,
    #[serde(default)]
    pub key: Option<Key>,
    #[serde(default)]
    pub sign_in: Option<SignInTable>,
    #[serde(default)]
    pub run: Option<Run>,
    #[serde(default)]
    pub mcp: Option<Mcp>,
    #[serde(default)]
    pub instructions: Option<Instructions>,
    #[serde(default)]
    pub limits: Option<Limits>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum InstallFrom {
    Native,
    Release,
    Npm,
    Binary,
    /// PyPI's package, installed by the node's own uv as a tool of its own (Mistral Vibe's)
    Pypi,
    /// its maker's update manifest, `{version, url, sha512}`, at `url` (Antigravity CLI's)
    Updater,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Install {
    pub from: InstallFrom,
    #[serde(default)]
    pub package: Option<String>,
    #[serde(default)]
    pub repo: Option<String>,
    #[serde(default)]
    pub asset: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub sha256: BTreeMap<String, String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct SignInTable {
    pub how: String,
    #[serde(default)]
    pub check: Option<Vec<String>>,
    /// The machine's own sign-in files, by their path in its home: each run's agent home gets a copy (Antigravity's).
    #[serde(default)]
    pub files: Vec<String>,
    /// The JSON field, dotted, whose change in a file is a new sign-in (agy: `token.refresh_token`): only then is it
    /// shared with the harness's other machines (signin_share.rs). None: any change.
    #[serde(default)]
    pub key: Option<String>,
    /// What `pointman <harness> add` runs after its program to sign it in, in a terminal on the machine (AGC-65):
    /// `[]` is the program alone. None: it can't be signed in from one.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// What `/<harness> add` runs after its program instead, when it signs in by a device code: what it prints goes in
    /// the channel (AGC-104). None: a terminal on the machine, running `args`.
    #[serde(default)]
    pub device: Option<Vec<String>>,
    /// What to do in it to sign in again, when it's signed in already: `type /logout, then /login`.
    #[serde(default)]
    pub again: Option<String>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PromptVia {
    #[default]
    Arg,
    Stdin,
}

/// A harness-owned vault key, injected at run start rather than saved in launch metadata.
#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub secret: String,
    #[serde(default)]
    pub env: Option<String>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub env_file: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub settings: Map<String, Value>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Run {
    pub args: Vec<String>,
    #[serde(default)]
    pub prompt: PromptVia,
    #[serde(default)]
    pub model: Option<Vec<String>>,
    #[serde(default)]
    pub add_dir: Option<Vec<String>>,
    #[serde(default)]
    pub new_session: Option<Vec<String>>,
    #[serde(default)]
    pub resume: Option<Vec<String>>,
    #[serde(default)]
    pub permissions: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum McpWay {
    Flag,
    ConfigFile,
    None,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Mcp {
    pub via: McpWay,
    #[serde(default)]
    pub args: Option<Vec<String>>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub rename: BTreeMap<String, String>,
    #[serde(default)]
    pub drop: Vec<String>,
    /// Required harness settings beside its MCP table, merged into its private config.
    #[serde(default)]
    pub settings: Map<String, Value>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum InstructionsVia {
    #[default]
    Prompt,
    Flag,
    File,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Instructions {
    pub via: InstructionsVia,
    #[serde(default)]
    pub args: Option<Vec<String>>,
    #[serde(default)]
    pub file: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub words: Vec<String>,
}

fn matches(re: &str, s: &str) -> bool {
    Regex::new(re).is_ok_and(|r| r.is_match(s))
}

/// Words a placeholder becomes, as `run.model` and the rest are: `{value}` in them and no other placeholder (none at
/// all is none given, as core has it).
fn group(what: &str, g: &Option<Vec<String>>, max: usize) -> Result<(), String> {
    match g {
        Some(g) if g.len() > max => Err(format!("{what}: {max} words at most")),
        Some(g) if !g.is_empty() && g.iter().flat_map(|w| placeholders(w)).any(|p| p != "value") => {
            Err(format!("{what}: its words hold {{value}} and no other placeholder"))
        }
        Some(g) if !g.is_empty() && !g.iter().any(|w| w.contains("{value}")) => {
            Err(format!("{what}: its words hold {{value}}"))
        }
        _ => Ok(()),
    }
}

/// Words given: a group that's there and isn't empty.
fn given(g: &Option<Vec<String>>) -> Option<&Vec<String>> {
    g.as_ref().filter(|g| !g.is_empty())
}

/// A possessive repeat (`a*+`): Python's re (and so core) reads one as possessive, the node's regex as a repeat of a
/// repeat, so it's refused on both sides rather than matching two ways (cairn, thread 16150 [16430]).
fn possessive(re: &str) -> bool {
    let (mut escaped, mut before) = (false, None);
    for c in re.chars() {
        if escaped {
            (escaped, before) = (false, None);
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c == '+' && matches!(before, Some('*' | '+' | '?' | '}')) {
            return true;
        }
        before = Some(c);
    }
    false
}

/// A file in the harness's home: a path inside it, as manifest.py's `_inside` has it, never `..` or from the root.
fn inside(s: &str) -> bool {
    matches(r"^[A-Za-z0-9_./-]+$", s) && !s.split('/').any(|p| matches!(p, "" | "." | ".."))
}

impl Manifest {
    /// `[harness]` from an extension.toml's text, checked.
    pub fn parse(text: &str) -> Result<Manifest, String> {
        #[derive(Deserialize)]
        struct File {
            harness: Option<Manifest>,
        }
        let f: File = crate::extensions::manifest::parse_checked(text).map_err(|e| e.to_string())?;
        let m = f.harness.ok_or("no [harness]")?;
        m.check()?;
        Ok(m)
    }

    /// What docs/dev/extensions.md says of `[harness]`, each refused with why.
    pub fn check(&self) -> Result<(), String> {
        let env_name = |s: &str| matches(r"^[A-Z][A-Z0-9_]{0,63}$", s);
        let package = |s: &str| matches(r"^(@[a-z0-9][a-z0-9._-]*/)?[a-z0-9][a-z0-9._-]*$", s);
        if let Some(npm) = self.npm.as_deref().filter(|n| !package(n)) {
            return Err(format!("harness.npm: {npm:?} isn't an npm package"));
        }
        if self.binaries.is_empty() || self.binaries.len() > 4 {
            return Err("harness.binaries: 1 to 4 program names".into());
        }
        if let Some(b) = self.binaries.iter().find(|b| !matches(r"^[a-z0-9][a-z0-9._-]{0,63}$", b)) {
            return Err(format!("harness.binaries: {b:?} isn't a program's name"));
        }
        if let Some(h) = self.home_env.as_deref().filter(|h| !env_name(h)) {
            return Err(format!("harness.home_env: {h:?} isn't an environment variable's name"));
        }
        if self.protocol == Protocol::OpencodeStream && self.home_env.as_deref() != Some("HOME") {
            return Err("harness.home_env: opencode-stream requires an isolated HOME".into());
        }
        if self.live && self.protocol != Protocol::ClaudeStream {
            return Err("harness.live: a live session takes words mid-turn, as protocol = \"claude-stream\" does".into());
        }
        if self.api_keys.len() > 16 {
            return Err("harness.api_keys: 16 at most".into());
        }
        if let Some(k) = self.api_keys.iter().find(|k| !env_name(k)) {
            return Err(format!("harness.api_keys: {k:?} isn't an environment variable's name"));
        }
        let i = &self.install;
        let only = |what: &str, has: bool, wanted: bool| match (has, wanted) {
            (false, true) => Err(format!("harness.install.{what}: needed to install from {:?}", i.from)),
            (true, false) => Err(format!("harness.install.{what}: not for installs from {:?}", i.from)),
            _ => Ok(()),
        };
        only("package", i.package.is_some(), matches!(i.from, InstallFrom::Npm | InstallFrom::Pypi))?;
        only("repo", i.repo.is_some(), i.from == InstallFrom::Release)?;
        only("asset", i.asset.is_some(), matches!(i.from, InstallFrom::Release | InstallFrom::Updater))?;
        only("url", i.url.is_some(), matches!(i.from, InstallFrom::Binary | InstallFrom::Updater))?;
        only("sha256", !i.sha256.is_empty(), i.from == InstallFrom::Binary)?;
        if let Some(p) = i.package.as_deref().filter(|p| i.from == InstallFrom::Npm && !package(p)) {
            return Err(format!("harness.install.package: {p:?} isn't an npm package"));
        }
        if let Some(p) = i
            .package
            .as_deref()
            .filter(|p| i.from == InstallFrom::Pypi && !matches(r"^[A-Za-z0-9]([A-Za-z0-9._-]{0,98}[A-Za-z0-9])?$", p))
        {
            return Err(format!("harness.install.package: {p:?} isn't a PyPI package"));
        }
        if let Some(r) = i.repo.as_deref().filter(|r| !matches(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$", r)) {
            return Err(format!("harness.install.repo: {r:?} isn't owner/name"));
        }
        if let Some(a) = i.asset.as_deref().filter(|a| {
            a.contains('/') || (i.from == InstallFrom::Release && !a.contains("{triple}") && !a.contains("{platform}"))
        }) {
            return Err(format!("harness.install.asset: {a:?} names a file, with {{triple}} or {{platform}} in it"));
        }
        if let Some(a) =
            i.asset.as_deref().filter(|a| i.from == InstallFrom::Updater && !matches(r"^[A-Za-z0-9._-]{1,64}$", a))
        {
            return Err(format!("harness.install.asset: {a:?} is the program's name in the .tar.gz"));
        }
        // https from a catalogue; a file a development copy names, here
        let wanted = if i.from == InstallFrom::Updater { "{goplatform}" } else { "{platform}" };
        if let Some(u) = i.url.as_deref().filter(|u| {
            !u.contains(wanted) || !(u.starts_with("https://") || u.starts_with("file:///")) || u.contains(' ')
        }) {
            return Err(format!("harness.install.url: {u:?} is an https link with {wanted} in it"));
        }
        for (p, sha) in &i.sha256 {
            if !PLATFORMS.contains(&p.as_str()) {
                return Err(format!("harness.install.sha256: {p:?} isn't one of {}", PLATFORMS.join(", ")));
            }
            if !matches(r"^[0-9a-f]{64}$", sha) {
                return Err(format!("harness.install.sha256.{p}: 64 hex digits"));
            }
        }
        if let Some(s) = &self.sign_in {
            if s.how.trim().is_empty() || s.how.len() > 80 {
                return Err("harness.sign_in.how: what a person runs, 80 characters at most".into());
            }
            if s.check.as_ref().is_some_and(|c| c.len() > 8) {
                return Err("harness.sign_in.check: 8 arguments at most".into());
            }
            if s.files.iter().any(|f| !inside(f)) {
                return Err("harness.sign_in.files: paths inside its home".into());
            }
            if s.key.as_ref().is_some_and(|k| !matches(r"^[A-Za-z_][A-Za-z0-9_]*(\.[A-Za-z_][A-Za-z0-9_]*){0,7}$", k)) {
                return Err("harness.sign_in.key: a JSON field, dotted (token.refresh_token)".into());
            }
            if s.args.as_ref().is_some_and(|a| a.len() > 8) {
                return Err("harness.sign_in.args: 8 arguments at most".into());
            }
            if s.device.as_ref().is_some_and(|a| a.len() > 8) {
                return Err("harness.sign_in.device: 8 arguments at most".into());
            }
            if s.again.as_ref().is_some_and(|a| a.trim().is_empty() || a.len() > 80) {
                return Err("harness.sign_in.again: what a person does, 80 characters at most".into());
            }
        }
        if let Some(r) = &self.run {
            if r.args.len() > 32 {
                return Err("harness.run.args: 32 at most".into());
            }
            for a in &r.args {
                for name in placeholders(a) {
                    if PLACEHOLDERS.contains(&name.as_str()) && *a != format!("{{{name}}}") {
                        return Err(format!("harness.run.args: {{{name}}} is a whole item, not part of {a:?}"));
                    }
                    if !PLACEHOLDERS.contains(&name.as_str()) && name != "home" {
                        return Err(format!("harness.run.args: {a:?}: {{{name}}} isn't a placeholder"));
                    }
                }
            }
            if self.home_env.is_none() && r.args.iter().any(|a| a.contains("{home}")) {
                return Err("harness.run.args: {home} is its home: say which env var names it (home_env)".into());
            }
            if r.env.len() > 32 {
                return Err("harness.run.env: 32 at most".into());
            }
            for (key, value) in &r.env {
                if !env_name(key) || value.contains('\0') || placeholders(value).iter().any(|p| p != "home") {
                    return Err(
                        "harness.run.env: environment variable names and values with only {home}, without NUL".into()
                    );
                }
                if value.contains("{home}") && self.home_env.is_none() {
                    return Err("harness.run.env: {home} needs harness.home_env".into());
                }
            }
            for (what, g) in
                [("model", &r.model), ("add_dir", &r.add_dir), ("new_session", &r.new_session), ("resume", &r.resume)]
            {
                group(&format!("harness.run.{what}"), g, 4)?;
            }
            for (mode, words) in &r.permissions {
                if !MODES.contains(&mode.as_str()) {
                    return Err(format!("harness.run.permissions: {mode:?} isn't one of {}", MODES.join(", ")));
                }
                if words.len() > 8 {
                    return Err(format!("harness.run.permissions.{mode}: 8 words at most"));
                }
            }
            let prompt = r.args.iter().any(|a| a == "{prompt}");
            match (self.protocol, r.prompt) {
                (Protocol::ClaudeStream, _) if prompt => {
                    return Err("harness.run.args: claude-stream takes its prompt on its input, so no {prompt}".into())
                }
                (
                    Protocol::GrokStream
                    | Protocol::ZcodeStream
                    | Protocol::OpencodeStream
                    | Protocol::VibeStream
                    | Protocol::AgyStream,
                    PromptVia::Stdin,
                ) => {
                    return Err("harness.run.prompt: this stream harness takes its prompt in argv".into());
                }
                (
                    Protocol::Text
                    | Protocol::GrokStream
                    | Protocol::ZcodeStream
                    | Protocol::OpencodeStream
                    | Protocol::VibeStream
                    | Protocol::AgyStream,
                    PromptVia::Arg,
                ) if !prompt => return Err("harness.run.args: {prompt}, where the prompt goes".into()),
                (_, PromptVia::Stdin) if prompt => return Err("harness.run.args: no {prompt}: it goes on stdin".into()),
                _ => {}
            }
        }
        if let Some(k) = &self.key {
            if !matches!(
                self.protocol,
                Protocol::Text | Protocol::GrokStream | Protocol::ZcodeStream | Protocol::VibeStream
            ) {
                return Err("harness.key: only per-turn text/Grok/ZCode/Vibe protocols support vault delivery".into());
            }
            if !matches(r"^[a-z][a-z0-9_]{1,31}\.key$", &k.secret) {
                return Err("harness.key.secret: its own harness.key".into());
            }
            match (&k.env, &k.file, &k.env_file, &k.path) {
                (Some(env), None, None, None) if env_name(env) && k.settings.is_empty() => {}
                (None, Some(file), Some(env), Some(path))
                    if inside(file)
                        && file.ends_with(".json")
                        && env_name(env)
                        && path.starts_with('/')
                        && self.home_env.is_some() => {}
                _ => return Err("harness.key: env, or an isolated JSON file + env_file + JSON Pointer path".into()),
            }
        }
        let needs_home = |what: &str| match self.home_env {
            Some(_) => Ok(()),
            None => Err(format!("{what}: in its own home, so harness.home_env names it")),
        };
        if let Some(m) = &self.mcp {
            group("harness.mcp.args", &m.args, 4)?;
            let named = |via: McpWay| if via == McpWay::Flag { "flag" } else { "config-file" };
            let needs = |key: &str, has: bool, via: McpWay| match (m.via == via, has) {
                (true, false) => Err(format!("harness.mcp: via = \"{}\" needs {key}", named(via))),
                (false, true) => Err(format!("harness.mcp: {key} is only for via = \"{}\"", named(via))),
                _ => Ok(()),
            };
            needs("args", given(&m.args).is_some(), McpWay::Flag)?;
            needs("file", m.file.is_some(), McpWay::ConfigFile)?;
            needs("key", m.key.is_some(), McpWay::ConfigFile)?;
            if m.via == McpWay::ConfigFile {
                needs_home("harness.mcp.file")?;
                match m.file.as_deref() {
                    Some(f) if inside(f) && (f.ends_with(".json") || f.ends_with(".toml")) => {}
                    _ => return Err("harness.mcp.file: a .json or .toml in its home".into()),
                }
                if !m
                    .key
                    .as_deref()
                    .is_some_and(|k| (1..=64).contains(&k.len()) && k.split('.').all(|part| !part.is_empty()))
                {
                    return Err("harness.mcp.key: the table its servers go under, 64 characters at most".into());
                }
            }
            if !m.settings.is_empty() && m.via != McpWay::ConfigFile {
                return Err("harness.mcp.settings: only for via = \"config-file\"".into());
            }
            if m.via == McpWay::None && (!m.rename.is_empty() || !m.drop.is_empty()) {
                return Err("harness.mcp: rename and drop are for servers that reach it (flag or config-file)".into());
            }
        }
        if let Some(ins) = &self.instructions {
            group("harness.instructions.args", &ins.args, 4)?;
            match (ins.via == InstructionsVia::Flag, given(&ins.args).is_some()) {
                (true, false) => return Err("harness.instructions: via = \"flag\" needs args".into()),
                (false, true) => return Err("harness.instructions: args is only for via = \"flag\"".into()),
                _ => {}
            }
            match (ins.via == InstructionsVia::File, ins.file.as_deref()) {
                (true, Some(f)) if inside(f) => needs_home("harness.instructions.file")?,
                (true, _) => return Err("harness.instructions.file: a file in its home".into()),
                (false, Some(_)) => return Err("harness.instructions: file is only for via = \"file\"".into()),
                (false, None) => {}
            }
        }
        if let Some(l) = &self.limits {
            if l.words.len() > 16 {
                return Err("harness.limits.words: 16 at most".into());
            }
            if let Some(w) = l.words.iter().find(|w| Regex::new(w).is_err()) {
                return Err(format!("harness.limits.words: {w:?} isn't a regex"));
            }
            if let Some(w) = l.words.iter().find(|w| possessive(w)) {
                return Err(format!(
                    "harness.limits.words: {w:?}: no possessive repeats (the node reads them otherwise)"
                ));
            }
        }
        Ok(())
    }
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

fn leak_all(v: &[String]) -> &'static [&'static str] {
    Box::leak(v.iter().map(|s| leak(s)).collect::<Vec<_>>().into_boxed_slice())
}

/// A harness an extension describes: its spec.
pub struct ManifestHarness {
    harness: &'static Harness,
    m: Manifest,
    /// The extensions folder it's installed in.
    dir: PathBuf,
    how: &'static str,
    check: Option<&'static [&'static str]>,
    files: &'static [&'static str],
    args: Option<&'static [&'static str]>,
    device: Option<&'static [&'static str]>,
    again: Option<&'static str>,
    keys: &'static [&'static str],
    secrets: &'static [&'static str],
    words: Vec<Regex>,
}

impl ManifestHarness {
    /// The harness an extension's manifest says, installed in `dir` (its extensions folder). Built-in harnesses and
    /// `native` installs are the node's own code, so never one of these.
    pub fn new(dir: &Path, text: &str) -> Result<ManifestHarness, String> {
        #[derive(Deserialize)]
        struct Ext {
            id: String,
            name: String,
        }
        #[derive(Deserialize)]
        struct Command {
            slash: Option<String>,
        }
        #[derive(Deserialize)]
        struct File {
            extension: Ext,
            #[serde(default)]
            commands: Vec<Command>,
        }
        let f = toml::from_str::<File>(text).map_err(|e| e.message().to_string())?;
        // its own `/<it> add` wins, so `pointman <it> add` doesn't sign in either (core's ext_commands.signs_in)
        let own_add = f.commands.iter().any(|c| c.slash.as_deref() == Some("add"));
        let ext = f.extension;
        if !crate::behaviors::valid_id(&ext.id) {
            return Err(format!("{:?} isn't an extension's id", ext.id));
        }
        if crate::harnessspec::BUILT_IN.iter().any(|s| s.harness().name == ext.id) {
            return Err(format!("{} is built into the node", ext.id));
        }
        let m = Manifest::parse(text)?;
        if m.key.as_ref().is_some_and(|k| k.secret != format!("{}.key", ext.id)) {
            return Err("harness.key.secret must belong to this harness".into());
        }
        let i = &m.install;
        let source = match i.from {
            InstallFrom::Native => {
                return Err(
                    "install.from = \"native\" is a harness's own installer: the node has Claude Code's only".into()
                )
            }
            InstallFrom::Npm => Source::Npm { package: leak(i.package.as_deref().unwrap_or_default()) },
            InstallFrom::Pypi => Source::Pypi { package: leak(i.package.as_deref().unwrap_or_default()) },
            InstallFrom::Release => {
                let repo = i.repo.as_deref().unwrap_or_default();
                Source::Release {
                    repo: leak(repo),
                    asset: leak(i.asset.as_deref().unwrap_or_default()),
                    helpers: &[],
                    maker: leak(repo.split('/').next().unwrap_or(repo)),
                }
            }
            InstallFrom::Updater => Source::Updater {
                url: leak(i.url.as_deref().unwrap_or_default()),
                asset: leak(i.asset.as_deref().unwrap_or_default()),
            },
            InstallFrom::Binary => Source::Binary {
                url: leak(i.url.as_deref().unwrap_or_default()),
                sha256: Box::leak(
                    i.sha256.iter().map(|(p, s)| (leak(p), leak(s))).collect::<Vec<_>>().into_boxed_slice(),
                ),
            },
        };
        let harness = Box::leak(Box::new(Harness {
            name: leak(&ext.id),
            npm: leak(m.npm.as_deref().unwrap_or_default()),
            label: leak(&ext.name),
            source,
            binaries: leak_all(&m.binaries),
        }));
        let sign_in = m.sign_in.clone();
        let words = m.limits.iter().flat_map(|l| &l.words).filter_map(|w| Regex::new(w).ok()).collect();
        let secrets: Vec<String> = m
            .mcp
            .iter()
            .filter(|x| x.via == McpWay::ConfigFile)
            .filter_map(|x| x.file.clone())
            .chain(m.key.iter().filter_map(|k| k.file.clone()))
            .collect();
        Ok(ManifestHarness {
            harness,
            how: leak(sign_in.as_ref().map_or(ext.id.as_str(), |s| s.how.as_str())),
            files: leak_all(sign_in.as_ref().map_or(&[][..], |s| s.files.as_slice())),
            args: sign_in.as_ref().and_then(|s| s.args.as_deref()).filter(|_| !own_add).map(leak_all),
            device: sign_in.as_ref().and_then(|s| s.device.as_deref()).filter(|_| !own_add).map(leak_all),
            again: sign_in.as_ref().and_then(|s| s.again.as_deref()).map(leak),
            check: sign_in.and_then(|s| s.check).filter(|c| !c.is_empty()).map(|c| leak_all(&c)),
            keys: leak_all(
                &m.api_keys
                    .iter()
                    .cloned()
                    .chain(m.key.iter().filter_map(|k| k.env.clone()))
                    .chain(
                        (m.protocol == Protocol::OpencodeStream)
                            .then_some(opencode::NOT_INHERITED)
                            .into_iter()
                            .flatten()
                            .map(|k| (*k).to_string()),
                    )
                    .collect::<Vec<_>>(),
            ),
            secrets: leak_all(&secrets),
            dir: dir.to_path_buf(),
            words,
            m,
        })
    }

    /// Its own home for an agent: `homes/<harness>/<agent>` in the node's state folder, made owner-only.
    #[cfg(unix)]
    fn home(&self, state: &Path, handle: &str) -> Result<PathBuf, String> {
        let home = state.join("homes").join(self.harness.name).join(handle);
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&home).map_err(|e| e.to_string())?;
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).map_err(|e| e.to_string())?;
        Ok(home)
    }

    /// Windows: an agent's home is owner-only, which isn't there yet (MB-361).
    #[cfg(windows)]
    fn home(&self, state: &Path, handle: &str) -> Result<PathBuf, String> {
        let home = state.join("homes").join(self.harness.name).join(handle);
        Err(crate::compat::not_yet(&format!("making {} owner-only", home.display())).to_string())
    }

    fn command_in(&self, s: &Session<'_>, machine_home: &Path, data: &Path) -> Result<CommandLine, String> {
        let label = self.harness.label;
        let run = self.m.run.as_ref().ok_or_else(|| format!("{label}'s manifest doesn't say how it runs"))?;
        if !self.runs() {
            return Err(format!("{label} agents don't run on nodes yet"));
        }
        let wake = s.wake;
        if self.m.protocol == Protocol::OpencodeStream && wake.permission_mode == "acceptEdits" {
            return Err("OpenCode cannot enforce acceptEdits mode; choose plan or auto".into());
        }
        // Vibe's own ask and accept-edits agents skip every approval headless, the board's tools too; Antigravity
        // soft-denies every tool that needs a review in a headless run, the board's too.
        if matches!(self.m.protocol, Protocol::VibeStream | Protocol::AgyStream)
            && matches!(wake.permission_mode.as_str(), "acceptEdits" | "plan")
        {
            return Err(format!(
                "{label} can't run in {} mode headless: it would refuse the board's tools too; choose default or auto",
                wake.permission_mode
            ));
        }
        let home = match &self.m.home_env {
            Some(_) => Some(self.home(s.state_dir, &wake.handle)?),
            None => None,
        };
        // the machine's sign-in, fresh each run, so one sign-in serves every agent
        if let (Some(home), Some(sign_in)) = (&home, &self.m.sign_in) {
            for f in &sign_in.files {
                if let Ok(text) = std::fs::read_to_string(machine_home.join(f)) {
                    write_in(home, f, &text)?;
                }
            }
        }
        let ins = self.m.instructions.as_ref();
        let apart = ins.is_some_and(|i| i.via != InstructionsVia::Prompt);
        let prompt = if apart { s.asked.to_string() } else { wake.prompt.clone() };
        if let (Some(i), Some(home)) = (ins.filter(|i| i.via == InstructionsVia::File), &home) {
            write_in(home, i.file.as_deref().unwrap_or_default(), s.guidance)?;
        }
        if let (Some(m), Some(home)) = (self.m.mcp.as_ref().filter(|m| m.via == McpWay::ConfigFile), &home) {
            self.write_mcp(home, m, s.servers)?;
        }
        let home_said = home.as_ref().map(|h| h.to_string_lossy().into_owned()).unwrap_or_default();
        let mut argv = vec![s.bin.to_string_lossy().into_owned()];
        for a in &run.args {
            match a.as_str() {
                // a prompt is never read as a flag
                "{prompt}" => argv.push(if prompt.starts_with('-') { format!(" {prompt}") } else { prompt.clone() }),
                "{permissions}" => argv.extend(run.permissions.get(&wake.permission_mode).cloned().unwrap_or_default()),
                "{model}" => {
                    if let (Some(g), Some(m)) = (given(&run.model), &wake.model) {
                        argv.extend(with_value(g, m));
                    }
                }
                "{add_dirs}" => {
                    for d in given(&run.add_dir)
                        .into_iter()
                        .flat_map(|g| wake.add_dirs.iter().map(move |d| with_value(g, &d.to_string_lossy())))
                    {
                        argv.extend(d);
                    }
                }
                "{session}" => {
                    let g = if wake.resume { &run.resume } else { &run.new_session };
                    let id = self.m.protocol.native_session(&wake.session_id);
                    argv.extend(given(g).into_iter().flat_map(|g| with_value(g, &id)));
                }
                "{mcp}" => {
                    if let (Some(m), Some(file)) = (self.m.mcp.as_ref().filter(|m| m.via == McpWay::Flag), s.mcp_file) {
                        argv.extend(m.args.iter().flat_map(|g| with_value(g, &file.to_string_lossy())));
                    }
                }
                "{instructions}" => {
                    if let Some(i) = ins.filter(|i| i.via == InstructionsVia::Flag && !s.guidance.is_empty()) {
                        argv.extend(i.args.iter().flat_map(|g| with_value(g, s.guidance)));
                    }
                }
                other => argv.push(other.replace("{home}", &home_said)),
            }
        }
        // Vibe can't start a session under core's id: a resume is of Vibe's own for it, or a new one
        if self.m.protocol == Protocol::VibeStream {
            let flag = given(&run.resume).and_then(|g| g.first()).map_or("--resume", String::as_str);
            crate::harnessstream::vibe::woken(&mut argv, flag, &wake.session_id)?;
        }
        let mut env: BTreeMap<String, String> =
            run.env.iter().map(|(k, v)| (k.clone(), v.replace("{home}", &home_said))).collect();
        // The declared home always wins over an accidental contradictory run.env entry.
        if let Some(key) = &self.m.home_env {
            env.insert(key.clone(), home_said);
        }
        // ZCode and Antigravity name their own sessions: core's is paired with theirs in the agent's home.
        if let Some(folder) = match self.m.protocol {
            Protocol::ZcodeStream => Some(".zcode/pointman-sessions"),
            Protocol::AgyStream => Some(".gemini/pointman-sessions"),
            _ => None,
        } {
            let dir = home
                .as_ref()
                .filter(|p| p.is_absolute())
                .ok_or_else(|| format!("{label} session pairing requires an absolute isolated home"))?
                .join(folder);
            let flag = given(&run.resume).and_then(|g| g.first()).map_or("--resume", String::as_str);
            crate::harnessstream::sessions::woken(&dir, &mut argv, flag, &wake.session_id)?;
            // Node-owned: the keeper must pair in the same folder, regardless of the harness's storage setting.
            env.insert("POINTMAN_ZCODE_SESSIONS".into(), dir.to_string_lossy().into_owned());
        }
        if self.m.protocol == Protocol::OpencodeStream {
            env.extend(opencode::environment(home.as_deref().ok_or("OpenCode requires an isolated HOME")?, data));
        }
        let env = env.into_iter().collect();
        Ok(CommandLine { argv, env, prompt: apart.then_some(prompt) })
    }

    /// Its servers in its own words, in its config file in its home, written owner-only: the node's entries, each
    /// with its keys renamed and dropped as its manifest says.
    fn write_mcp(&self, home: &Path, mcp: &Mcp, servers: &Value) -> Result<(), String> {
        let mut out = Map::new();
        for (name, entry) in servers.as_object().into_iter().flatten() {
            let mut server = Map::new();
            for (k, v) in entry.as_object().into_iter().flatten() {
                if !mcp.drop.contains(k) {
                    server.insert(mcp.rename.get(k).cloned().unwrap_or_else(|| k.clone()), v.clone());
                }
            }
            out.insert(name.clone(), Value::Object(server));
        }
        if self.m.protocol == Protocol::OpencodeStream {
            out = opencode::servers(servers)?;
        }
        // Vibe's servers are a list of tables, each named, not a table by name.
        let servers_value = match self.m.protocol {
            Protocol::VibeStream => Value::Array(vibe::servers(servers)?),
            _ => Value::Object(out),
        };
        let (file, key) = (mcp.file.as_deref().unwrap_or_default(), mcp.key.as_deref().unwrap_or_default());
        let mut doc = match std::fs::read_to_string(home.join(file)) {
            Ok(text) if file.ends_with(".toml") => {
                let value: toml::Value = toml::from_str(&text).map_err(|e| format!("{file}: {e}"))?;
                serde_json::to_value(value).map_err(|e| format!("{file}: {e}"))?
            }
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
            Err(e) => return Err(format!("{file}: {e}")),
        };
        if !doc.is_object() {
            return Err(format!("{file}: its root must be a config table"));
        }
        merge_settings(&mut doc, &Value::Object(mcp.settings.clone()));
        // The node owns the server table as a whole: an old grant must not survive after it is removed.
        let mut table = &mut doc;
        let keys: Vec<_> = key.split('.').collect();
        for part in &keys[..keys.len() - 1] {
            table = table
                .as_object_mut()
                .ok_or_else(|| format!("{file}: {part} must be a table"))?
                .entry((*part).to_string())
                .or_insert_with(|| json!({}));
        }
        table
            .as_object_mut()
            .ok_or_else(|| format!("{file}: {key} must be a table"))?
            .insert(keys[keys.len() - 1].to_string(), servers_value);
        let text = if file.ends_with(".toml") {
            toml::to_string(&toml::Value::try_from(doc).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?
        } else {
            doc.to_string()
        };
        write_in(home, file, &text)
    }
}

/// Required settings replace only their own leaves; model/provider choices and sign-in data stay as they were.
fn merge_settings(into: &mut Value, settings: &Value) {
    if let (Some(dst), Some(src)) = (into.as_object_mut(), settings.as_object()) {
        for (key, value) in src {
            merge_settings(dst.entry(key.clone()).or_insert(Value::Null), value);
        }
    } else {
        *into = settings.clone();
    }
}

/// A file in a harness's home, its folders made owner-only.
#[cfg(unix)]
fn write_in(home: &Path, file: &str, text: &str) -> Result<(), String> {
    let path = home.join(file);
    if let Some(parent) = path.parent() {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(parent).map_err(|e| e.to_string())?;
    }
    private_write(&path, text)
}

/// Windows: owner-only files aren't there yet (MB-361).
#[cfg(windows)]
fn write_in(home: &Path, file: &str, _text: &str) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", home.join(file).display())).to_string())
}

#[cfg(unix)]
fn private_write(path: &Path, text: &str) -> Result<(), String> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())
}

/// Windows: owner-only files aren't there yet (MB-361).
#[cfg(windows)]
fn private_write(path: &Path, _text: &str) -> Result<(), String> {
    Err(crate::compat::not_yet(&format!("writing {} owner-only", path.display())).to_string())
}

/// A group's words with its value in: `["--model", "{value}"]` and `opus`.
fn with_value(words: &[String], value: &str) -> Vec<String> {
    words.iter().map(|w| w.replace("{value}", value)).collect()
}

impl HarnessSpec for ManifestHarness {
    fn harness(&self) -> &'static Harness {
        self.harness
    }

    fn sign_in(&self) -> SignIn {
        // no command to ask: its sign-in files, when it names them (agy's)
        let check = match self.check {
            Some(c) => Check::Exit(c),
            None if !self.files.is_empty() => Check::Files(self.files),
            None => Check::None,
        };
        SignIn { how: self.how, check, args: self.args, device: self.device, again: self.again }
    }

    fn shared_sign_in(&self) -> Option<(&[String], Option<&str>)> {
        self.m.sign_in.as_ref().filter(|s| !s.files.is_empty()).map(|s| (s.files.as_slice(), s.key.as_deref()))
    }

    fn harness_key(&self) -> Option<&Key> {
        self.m.key.as_ref()
    }

    fn apply_harness_key(
        &self,
        state: &Path,
        handle: &str,
        value: Option<&str>,
    ) -> Result<Vec<(String, String)>, String> {
        let Some(key) = &self.m.key else {
            return Ok(Vec::new());
        };
        if !matches(r"^[a-z0-9][a-z0-9_-]{0,63}$", handle) {
            return Err("harness key delivery requires a valid agent handle".into());
        }
        if value.is_some_and(|v| v.trim().is_empty() || v.contains('\0')) {
            return Err("harness key must be nonempty text without NUL".into());
        }
        if let Some(env) = &key.env {
            return Ok(value.map(|v| vec![(env.clone(), v.to_string())]).unwrap_or_default());
        }
        // Only the node owns this file; manual vendor-login configuration remains separate.
        let home = state.join("homes").join(self.harness.name).join(handle);
        let file = key.file.as_deref().unwrap_or_default();
        let path = home.join(file);
        let mut parent = state.to_path_buf();
        let relative = path.strip_prefix(state).map_err(|_| "harness key path must stay in its home")?;
        for part in relative.components() {
            parent.push(part);
            if std::fs::symlink_metadata(&parent).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err("harness key path must not contain symbolic links".into());
            }
        }
        let Some(value) = value else {
            match std::fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err("could not remove the managed harness key file".into()),
            }
            return Ok(Vec::new());
        };
        self.home(state, handle)?;
        let mut config = Value::Object(key.settings.clone());
        let slot = config
            .pointer_mut(key.path.as_deref().unwrap_or_default())
            .ok_or("harness.key.path must name a value in harness.key.settings")?;
        *slot = Value::String(value.to_string());
        write_in(&home, file, &config.to_string()).map_err(|_| "could not write the managed harness key file")?;
        Ok(vec![(key.env_file.clone().unwrap_or_default(), path.to_string_lossy().into_owned())])
    }

    fn not_inherited(&self) -> &'static [&'static str] {
        self.keys
    }

    fn api_keys(&self) -> &[String] {
        &self.m.api_keys
    }

    fn runs(&self) -> bool {
        matches!(
            self.m.protocol,
            Protocol::Text
                | Protocol::ClaudeStream
                | Protocol::GrokStream
                | Protocol::ZcodeStream
                | Protocol::OpencodeStream
                | Protocol::VibeStream
                | Protocol::AgyStream
        ) && self.m.run.is_some()
    }

    fn live(&self) -> bool {
        self.m.live && self.runs()
    }

    fn mcp(&self) -> McpVia {
        match self.m.mcp.as_ref().map(|m| m.via) {
            Some(McpWay::Flag) => McpVia::File,
            Some(McpWay::ConfigFile) => McpVia::Home,
            Some(McpWay::None) | None => McpVia::None,
        }
    }

    fn protocol(&self) -> Protocol {
        self.m.protocol
    }

    fn cost_per_run(&self) -> bool {
        self.m.protocol == Protocol::VibeStream
    }
    fn traced(&self) -> bool {
        self.m.protocol == Protocol::ClaudeStream
    }

    fn said_limit(&self, words: &str) -> bool {
        self.words.iter().any(|w| w.is_match(words))
    }

    fn manifest_dir(&self) -> Option<&Path> {
        Some(&self.dir)
    }

    /// Its `run.args`, each placeholder its group's words: the prompt, the node's permission mode, the model, each
    /// folder it may read, its session (new or resumed), the node's MCP file and its instructions.
    fn command(&self, s: &Session<'_>) -> Result<CommandLine, String> {
        let machine_home = crate::config::home();
        let data = opencode::data_home(&machine_home, std::env::var_os("XDG_DATA_HOME").as_deref());
        self.command_in(s, &machine_home, &data)
    }

    /// A text run takes no posts while it works: they go to its next wake.
    fn queue(&self, _: &Path, run: i64, _: &str) -> Option<Result<(), String>> {
        matches!(
            self.m.protocol,
            Protocol::Text
                | Protocol::GrokStream
                | Protocol::ZcodeStream
                | Protocol::OpencodeStream
                | Protocol::VibeStream
                | Protocol::AgyStream
        )
        .then(|| Err(format!("run {run} has finished its turn: {} takes posts at its next wake", self.harness.label)))
    }

    fn keep(&self, logs: &Path, run: i64, argv: &[String]) -> i32 {
        match self.m.protocol {
            Protocol::ClaudeStream => crate::runs::keep_stream(logs, run, argv),
            Protocol::Text => {
                keep_text(logs, run, argv, self.m.run.as_ref().is_some_and(|r| r.prompt == PromptVia::Stdin))
            }
            Protocol::GrokStream
            | Protocol::ZcodeStream
            | Protocol::OpencodeStream
            | Protocol::VibeStream
            | Protocol::AgyStream => crate::harnessstream::keep(logs, run, argv, self.m.protocol),
            Protocol::CodexExec | Protocol::Acp => {
                crate::runs::keep_failed(logs, run, &format!("{} agents don't run on nodes yet", self.harness.label))
            }
        }
    }

    fn events(&self, line: &str) -> Vec<Event> {
        match self.m.protocol {
            Protocol::ClaudeStream => crate::claude::Claude.events(line),
            Protocol::Text => text_events(line),
            Protocol::CodexExec => crate::codex::Codex.events(line),
            Protocol::GrokStream
            | Protocol::ZcodeStream
            | Protocol::OpencodeStream
            | Protocol::VibeStream
            | Protocol::AgyStream => crate::harnessstream::events(self.m.protocol, line),
            Protocol::Acp => Vec::new(),
        }
    }

    fn last_limits(&self, log: &Path) -> Option<Value> {
        if self.m.protocol == Protocol::ClaudeStream {
            return crate::claude::Claude.last_limits(log);
        }
        let text = std::fs::read_to_string(log).ok()?;
        text.lines().rev().find_map(|line| {
            self.events(line).into_iter().find_map(|event| match event {
                Event::Limit { info } => Some(info),
                _ => None,
            })
        })
    }

    fn agent_home(&self, state: &Path, handle: &str) -> Option<PathBuf> {
        self.m.home_env.as_ref().map(|_| state.join("homes").join(self.harness.name).join(handle))
    }

    fn home_secrets(&self) -> &'static [&'static str] {
        self.secrets
    }
}

/// What a text run's keeper writes: each line it printed, then its end.
fn text_events(line: &str) -> Vec<Event> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Vec::new() };
    match v["type"].as_str() {
        Some("text") => vec![Event::Message { text: v["text"].as_str().unwrap_or_default().into() }],
        Some("result") => vec![Event::Result(Outcome::of(&v))],
        _ => Vec::new(),
    }
}

/// A text run's keeper (`run-keep`): starts the command after `--` with its prompt on its input or none, keeps each
/// line it prints in `run-<id>.json` (`{"type": "text"}`) and its errors in `run-<id>.log`, then its result: all it
/// printed when it exits 0, else why (its last errors). Its exit code goes in `run-<id>.exit`.
#[cfg(unix)]
pub fn keep_text(logs: &Path, run: i64, argv: &[String], stdin: bool) -> i32 {
    let p = |ext: &str| logs.join(format!("run-{run}.{ext}"));
    let fail = |why: String| crate::runs::keep_failed(logs, run, &why);
    let Some(program) = argv.first() else { return fail("no command to run".into()) };
    let prompt = std::fs::read(p("prompt"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["message"]["content"].as_str().map(str::to_string))
        .unwrap_or_default();
    let err = match std::fs::OpenOptions::new().create(true).append(true).open(p("log")) {
        Ok(f) => f,
        Err(e) => return fail(format!("its log: {e}")),
    };
    let mut out = match std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(p("json")) {
        Ok(f) => f,
        Err(e) => return fail(format!("its output: {e}")),
    };
    let mut child = match std::process::Command::new(program)
        .args(&argv[1..])
        .stdin(if stdin { std::process::Stdio::piped() } else { std::process::Stdio::null() })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::from(err))
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return fail(format!("starting {program}: {e}")),
    };
    // written beside the reading, so a long prompt can't wait behind what it prints; closed, so it starts
    let writer = child.stdin.take().map(|mut s| std::thread::spawn(move || s.write_all(prompt.as_bytes())));
    let mut said = String::new();
    if let Some(stdout) = child.stdout.take() {
        // a line at a time, whatever bytes it has: a line that isn't UTF-8 is never where reading stops, or the
        // harness's next write would meet a closed pipe and its run end early (cairn, thread 16150 [16430])
        let mut reader = std::io::BufReader::new(stdout);
        let mut bytes = Vec::new();
        while reader.read_until(b'\n', &mut bytes).is_ok_and(|n| n > 0) {
            let line = String::from_utf8_lossy(&bytes);
            let line = line.strip_suffix('\n').unwrap_or(&line);
            let line = line.strip_suffix('\r').unwrap_or(line);
            let _ = writeln!(out, "{}", json!({"type": "text", "text": line}));
            said.push_str(line);
            said.push('\n');
            bytes.clear();
        }
    }
    let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
    if let Some(w) = writer {
        let _ = w.join();
    }
    let result = if code == 0 {
        json!({"type": "result", "is_error": false, "result": said.trim()})
    } else {
        let log = std::fs::read_to_string(p("log")).unwrap_or_default();
        let tail: Vec<&str> = log.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
        let why = if tail.is_empty() { format!("{program} exited {code}") } else { tail.join(" | ") };
        json!({"type": "result", "is_error": true, "result": why})
    };
    let _ = writeln!(out, "{result}");
    let _ = std::fs::write(p("exit"), code.to_string());
    code
}

/// Windows: a run's output is owner-only, which isn't there yet (MB-361).
#[cfg(windows)]
pub fn keep_text(_logs: &Path, run: i64, _argv: &[String], _stdin: bool) -> i32 {
    eprintln!("run {run}: {}", crate::compat::not_yet("keeping a run"));
    1
}

/// What's installed in the extensions folder, as last read.
struct Known {
    dir: Option<PathBuf>,
    at: Option<Instant>,
    harnesses: Vec<&'static ManifestHarness>,
    /// Each one's manifest as read, so one that hasn't changed is the same spec.
    texts: BTreeMap<String, String>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known { dir: None, at: None, harnesses: Vec::new(), texts: BTreeMap::new() });

/// Where the node's extensions are: its own folder (the node says at start), else this machine's (the CLI).
pub fn set_dir(dir: &Path) {
    let mut k = KNOWN.lock().unwrap();
    if k.dir.as_deref() != Some(dir) {
        k.dir = Some(dir.to_path_buf());
        k.at = None;
    }
}

/// Whether the extension unpacked at `root` has a `[harness]` table (AGC-76): the manifest parsed, not searched for text.
pub fn is_harness(root: &Path) -> bool {
    #[derive(Deserialize)]
    struct File {
        harness: Option<toml::Value>,
    }
    std::fs::read_to_string(root.join("extension.toml"))
        .ok()
        .and_then(|t| toml::from_str::<File>(&t).ok())
        .is_some_and(|f| f.harness.is_some())
}

/// Forget what's installed, so the next [`installed`] reads the folder again, not within [`AGAIN`]: after an install.
pub fn forget() {
    KNOWN.lock().unwrap().at = None;
}

/// Each extension in `dir` whose manifest has a `[harness]`, by id, its folder read with a limit (guarded.rs; the node
/// asks for these before its socket, and on 22 Oct one linked into ~/Documents held that up for 4 h 47 min): None for
/// one whose folder hasn't answered.
fn manifests(dir: &Path) -> Vec<(String, Option<String>)> {
    let mut ids: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|id| crate::behaviors::valid_id(id))
        .collect();
    ids.sort();
    ids.into_iter()
        .filter_map(|id| {
            let read = |dir: &Path, id: &str| {
                let root = crate::behaviors::find(dir, id)?;
                std::fs::read_to_string(root.join("extension.toml")).ok()
            };
            match crate::guarded::extension(dir, &id, read) {
                Some(Some(text)) => text.contains("[harness").then_some((id, Some(text))),
                Some(None) => None,
                None => Some((id, None)),
            }
        })
        .collect()
}

/// The harnesses installed here as extensions, each the newest version installed.
pub fn installed() -> Vec<&'static dyn HarnessSpec> {
    let mut k = KNOWN.lock().unwrap();
    if k.at.is_none_or(|at| at.elapsed() >= AGAIN) {
        // a test reads no machine's extensions unless it names a folder (set_dir): the Mac it runs on has harnesses of
        // its own installed (grok, opencode and zcode on mac-m4 since AGC-76), as MB-710's health tests read its home
        let dir = k.dir.clone().unwrap_or_else(|| {
            if cfg!(test) {
                std::env::temp_dir().join("pointman-tests-name-their-extensions")
            } else {
                crate::config::extensions_dir(None)
            }
        });
        let mut now = Vec::new();
        let mut texts = BTreeMap::new();
        for (id, text) in manifests(&dir) {
            // one whose folder hasn't answered stays as it was last read
            let Some(text) = text.or_else(|| k.texts.get(&id).cloned()) else { continue };
            let same = k.texts.get(&id) == Some(&text);
            let kept = same.then(|| k.harnesses.iter().find(|c| c.harness.name == id).copied()).flatten();
            let harness = match kept {
                Some(c) => Some(c),
                None if same => None, // refused already, and said so
                None => match ManifestHarness::new(&dir, &text) {
                    Ok(c) => Some(&*Box::leak(Box::new(c))),
                    Err(why) => {
                        tracing::warn!("extension {id}: its [harness] isn't one the node runs: {why}");
                        None
                    }
                },
            };
            if let Some(c) = harness {
                now.push(c);
            }
            texts.insert(id, text);
        }
        k.harnesses = now;
        k.texts = texts;
        k.at = Some(Instant::now());
    }
    k.harnesses.iter().map(|c| *c as &'static dyn HarnessSpec).collect()
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use super::*;

    const TOY: &str = "[extension]\nid = \"toy\"\nname = \"Toy CLI\"\nversion = \"0.1.0\"\n\n[harness]\n\
        binaries = [\"toy\", \"toy-cli\"]\nprotocol = \"text\"\nhome_env = \"TOY_HOME\"\napi_keys = [\"TOY_API_KEY\"]\n\
        [harness.install]\nfrom = \"npm\"\npackage = \"@toy/cli\"\n\
        [harness.run]\nargs = [\"-p\", \"{prompt}\", \"{model}\", \"{mcp}\", \"{instructions}\"]\n\
        model = [\"--model\", \"{value}\"]\n";

    fn with(extra: &str) -> Result<Manifest, String> {
        Manifest::parse(&format!("{TOY}{extra}"))
    }

    #[test]
    fn zcode_command_and_keeper_share_the_nodes_pairing_folder() {
        let state = std::env::temp_dir().join(format!("pointman-zcode-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let core = "03f34556-0441-5571-bee2-32bf433ad907";
        let own = "sess_00000000-0000-4000-8000-000000000001";
        let script = format!("printf '%s\\n' '{}'", json!({"type":"result","sessionId":own,"response":"ok"}));
        let args = serde_json::to_string(&["-c", &script, "fixture", "{session}", "{prompt}"]).unwrap();
        let base =
            TOY.replace("protocol = \"text\"", "protocol = \"zcode-stream\"").replace("TOY_HOME", "HOME").replace(
                "args = [\"-p\", \"{prompt}\", \"{model}\", \"{mcp}\", \"{instructions}\"]",
                &format!("args = {args}\nresume = [\"--resume\", \"{{value}}\"]"),
            );
        for (case, storage) in [("absent", ""), ("moved", "ZCODE_STORAGE_DIR = \"{home}/moved-storage\"\n")] {
            let text = format!("{base}\n[harness.run.env]\n{storage}POINTMAN_ZCODE_SESSIONS = \"/wrong\"\n");
            let harness = ManifestHarness::new(Path::new("/ext"), &text).unwrap();
            let line = || {
                let wake = crate::wakes::parse_wake(&json!({"run_id":1,"handle":case,"channel":9,
                    "folder":"/w","harness":"toy","permission_mode":"auto",
                    "session":{"id":core,"how":"resume"},"prompt":"Check this."}))
                .unwrap();
                harness
                    .command_in(
                        &Session {
                            wake: &wake,
                            bin: Path::new("/bin/sh"),
                            state_dir: &state,
                            servers: &json!({}),
                            mcp_file: None,
                            settings: None,
                            asked: "Check this.",
                            guidance: "",
                        },
                        &state.join("machine-home"),
                        &state.join("machine-data"),
                    )
                    .unwrap()
            };
            let first = line();
            assert!(!first.argv.iter().any(|a| a == "--resume"));
            let pairing = first.env.iter().find(|(k, _)| k == "POINTMAN_ZCODE_SESSIONS").unwrap().1.clone();
            assert_ne!(pairing, "/wrong");
            assert_eq!(
                crate::harnessstream::keep_with_environment(
                    &state,
                    1,
                    &first.argv,
                    Protocol::ZcodeStream,
                    Duration::from_secs(1),
                    Some(pairing.clone().into())
                ),
                0
            );
            let second = line();
            assert!(second.argv.windows(2).any(|a| a == ["--resume", own]));
            assert_eq!(
                crate::harnessstream::keep_with_environment(
                    &state,
                    2,
                    &second.argv,
                    Protocol::ZcodeStream,
                    Duration::from_secs(1),
                    Some(pairing.into())
                ),
                0
            );
            for (offset, bad) in
                [None, Some("relative".into()), Some(state.join("missing").into_os_string())].into_iter().enumerate()
            {
                let run = 3 + offset as i64;
                assert_eq!(
                    crate::harnessstream::keep_with_environment(
                        &state,
                        run,
                        &second.argv,
                        Protocol::ZcodeStream,
                        Duration::from_secs(1),
                        bad
                    ),
                    1
                );
                assert!(std::fs::read_to_string(state.join(format!("run-{run}.json")))
                    .unwrap()
                    .contains("ZCode needs POINTMAN_ZCODE_SESSIONS"));
            }
        }
        std::fs::remove_dir_all(state).unwrap();
    }

    #[test]
    fn stream_harnesses_take_prompts_in_argv_and_have_no_live_session() {
        for protocol in ["grok-stream", "zcode-stream", "opencode-stream", "vibe-stream"] {
            let text = TOY.replace("protocol = \"text\"", &format!("protocol = \"{protocol}\""));
            let text = if protocol == "opencode-stream" { text.replace("TOY_HOME", "HOME") } else { text };
            let harness = ManifestHarness::new(Path::new("/ext"), &text).unwrap();
            assert!(harness.runs() && !harness.resident() && !harness.live());
            let text = text.replace("[harness.run]", "[harness.run]\nprompt = \"stdin\"").replace("\"{prompt}\", ", "");
            assert!(Manifest::parse(&text).unwrap_err().contains("takes its prompt in argv"));
        }
    }

    #[test]
    fn opencode_new_and_resumed_wakes_use_the_same_node_chosen_session() {
        let text = TOY.replace("protocol = \"text\"", "protocol = \"opencode-stream\"")
            .replace("TOY_HOME", "HOME")
            .replace("args = [\"-p\", \"{prompt}\", \"{model}\", \"{mcp}\", \"{instructions}\"]",
                "args = [\"run\", \"--standalone\", \"--format\", \"json\", \"{session}\", \"--auto\", \"{model}\", \"{prompt}\"]")
            .replace("model = [\"--model\", \"{value}\"]", "model = [\"-m\", \"{value}\"]\nnew_session = [\"--session\", \"{value}\"]\nresume = [\"--session\", \"{value}\"]");
        let harness = ManifestHarness::new(Path::new("/ext"), &text).unwrap();
        let state = std::env::temp_dir().join(format!("pointman-opencode-command-{}", std::process::id()));
        let data = state.join("machine-data");
        let id = "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c";
        for how in ["new", "resume"] {
            let wake = crate::wakes::parse_wake(&json!({"run_id":1,"handle":"tester","channel":9,
                "folder":"/w","harness":"toy","model":"zai-coding-plan/glm-5.3",
                "session":{"id":id,"how":how},"prompt":"Check this."}))
            .unwrap();
            let line = harness
                .command_in(
                    &Session {
                        wake: &wake,
                        bin: Path::new("/bin/opencode"),
                        state_dir: &state,
                        servers: &json!({}),
                        mcp_file: None,
                        settings: None,
                        asked: "Check this.",
                        guidance: "",
                    },
                    &state.join("machine-home"),
                    &data,
                )
                .unwrap();
            assert_eq!(
                line.argv,
                [
                    "/bin/opencode",
                    "run",
                    "--standalone",
                    "--format",
                    "json",
                    "--session",
                    &format!("ses_{id}"),
                    "--auto",
                    "-m",
                    "zai-coding-plan/glm-5.3",
                    "Check this."
                ]
            );
            let env: BTreeMap<_, _> = line.env.into_iter().collect();
            assert_eq!(env["XDG_DATA_HOME"], data.to_string_lossy());
            assert_eq!(env["HOME"], state.join("homes/toy/tester").to_string_lossy());
            assert!(harness.queue(Path::new("/state"), 1, "Next post").unwrap().is_err());
        }
        let _ = std::fs::remove_dir_all(state);
    }

    /// pointman-ai/pointman-vibe's extension.toml (0.1.0), as the catalogue has it.
    const VIBE: &str = r#"
[extension]
id = "vibe"
name = "Mistral Vibe"
version = "0.1.0"

[harness]
binaries = ["vibe"]
protocol = "vibe-stream"
home_env = "HOME"
api_keys = ["MISTRAL_API_KEY"]

[harness.install]
from = "pypi"
package = "mistral-vibe"

[harness.sign_in]
how = "/vibe add"

[harness.key]
secret = "vibe.key"
env = "MISTRAL_API_KEY"

[harness.run]
prompt = "arg"
args = ["-p", "{prompt}", "--output", "streaming", "--output-dir", "{home}/.vibe/run", "--trust", "{session}", "{model}", "{permissions}", "{add_dirs}"]
resume = ["--resume", "{value}"]
model = ["--model", "{value}"]
add_dir = ["--add-dir", "{value}"]

[harness.run.env]
VIBE_HOME = "{home}/.vibe"

[harness.run.permissions]
default = ["--agent", "auto-approve"]
auto = ["--agent", "auto-approve"]

[harness.instructions]
via = "file"
file = ".vibe/AGENTS.md"

[harness.mcp]
via = "config-file"
file = ".vibe/config.toml"
key = "mcp_servers"
settings = { enable_auto_update = false, enable_update_checks = false }
"#;

    #[test]
    fn vibe_installs_from_pypi_and_takes_its_key_by_env() {
        let harness = ManifestHarness::new(Path::new("/ext"), VIBE).unwrap();
        assert_eq!(harness.harness().source, Source::Pypi { package: "mistral-vibe" });
        assert!(harness.runs() && !harness.live());
        assert_eq!(harness.harness_key().and_then(|k| k.env.as_deref()), Some("MISTRAL_API_KEY"));
        assert!(harness.not_inherited().contains(&"MISTRAL_API_KEY"));
        let state = std::env::temp_dir().join(format!("pointman-vibe-key-{}", std::process::id()));
        assert_eq!(
            harness.apply_harness_key(&state, "vibes", Some("k")).unwrap(),
            vec![("MISTRAL_API_KEY".to_string(), "k".to_string())]
        );
        // PyPI's names aren't npm's: capitals and dots are fine, a slash or a version isn't
        let pypi =
            |p: &str| Manifest::parse(&VIBE.replace("package = \"mistral-vibe\"", &format!("package = \"{p}\"")));
        assert!(pypi("Mistral_Vibe.cli").is_ok());
        for bad in ["@mistral/vibe", "mistral-vibe==3.1.0", "-vibe", ""] {
            assert!(pypi(bad).unwrap_err().contains("PyPI package"), "{bad}");
        }
        assert!(Manifest::parse(&VIBE.replace("package = \"mistral-vibe\"\n", "")).unwrap_err().contains("needed"));
    }

    #[test]
    fn vibe_runs_a_wake_headless_resumes_its_own_session_and_keeps_its_end_in_its_home() {
        let harness = ManifestHarness::new(Path::new("/ext"), VIBE).unwrap();
        let state = std::env::temp_dir().join(format!("pointman-vibe-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let home = state.join("homes/vibe/vibes");
        // core's id for the agent's session, and the one Vibe made for it
        let (core, id) = ("03f34556-0441-5571-bee2-32bf433ad907", "d6b3268a-9bcc-754f-d11e-5cac6d663ca2");
        let line = |how: &str, mode: &str| {
            let wake = crate::wakes::parse_wake(&json!({"run_id":1,"handle":"vibes","channel":9,
                "folder":"/w","harness":"vibe","model":"devstral-2","permission_mode":mode,
                "session":{"id":core,"how":how},"prompt":"Check this."}))
            .unwrap();
            harness.command_in(
                &Session {
                    wake: &wake,
                    bin: Path::new("/bin/vibe"),
                    state_dir: &state,
                    servers: &json!({"pointman":{"type":"http","url":"http://127.0.0.1:19090/mcp"}}),
                    mcp_file: None,
                    settings: None,
                    asked: "Check this.",
                    guidance: "You are vibes.",
                },
                &state.join("machine-home"),
                &state.join("machine-data"),
            )
        };
        let out = home.join(".vibe/run").to_string_lossy().into_owned();
        let head = ["/bin/vibe", "-p", "Check this.", "--output", "streaming", "--output-dir", &out, "--trust"];
        let new = line("new", "default").unwrap();
        let tail = ["--model", "devstral-2", "--agent", "auto-approve"];
        assert_eq!(new.argv, [&head[..], &tail].concat());
        // no run has said Vibe's session for core's yet: a resume starts a new one, never `--resume <core's id>`
        assert_eq!(line("resume", "auto").unwrap().argv, [&head[..], &tail].concat());
        crate::harnessstream::vibe::keep_own(&home.join(".vibe/run"), id).unwrap();
        let resumed = line("resume", "auto").unwrap();
        assert_eq!(resumed.argv, [&head[..], &["--resume", id], &tail].concat());
        let env: BTreeMap<_, _> = resumed.env.into_iter().collect();
        assert_eq!(env["HOME"], home.to_string_lossy());
        assert_eq!(env["VIBE_HOME"], home.join(".vibe").to_string_lossy());
        assert_eq!(std::fs::read_to_string(home.join(".vibe/AGENTS.md")).unwrap(), "You are vibes.");
        let config: toml::Value =
            toml::from_str(&std::fs::read_to_string(home.join(".vibe/config.toml")).unwrap()).unwrap();
        assert_eq!(config["enable_auto_update"].as_bool(), Some(false));
        assert_eq!(config["mcp_servers"][0]["name"].as_str(), Some("pointman"));
        assert_eq!(config["mcp_servers"][0]["transport"].as_str(), Some("streamable-http"));
        for mode in ["acceptEdits", "plan"] {
            assert!(line("new", mode).err().is_some_and(|e| e.contains("choose default or auto")), "{mode}");
        }
        assert!(harness.queue(Path::new("/state"), 1, "Next post").unwrap().is_err());
        let _ = std::fs::remove_dir_all(state);
    }

    /// pointman-ai/pointman-antigravity's extension.toml (0.1.0), as the catalogue has it.
    const AGY: &str = r#"
[extension]
id = "antigravity"
name = "Antigravity CLI"
version = "0.1.0"

[harness]
binaries = ["agy"]
protocol = "agy-stream"
home_env = "HOME"
api_keys = ["GEMINI_API_KEY"]

[harness.install]
from = "updater"
url = "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{goplatform}.json"
asset = "antigravity"

[harness.sign_in]
how = "agy, once, in a terminal on the machine"
files = [".gemini/antigravity-cli/antigravity-oauth-token"]

[harness.run]
prompt = "arg"
args = ["-p", "{prompt}", "--output-format", "stream-json", "{session}", "{model}", "{permissions}", "{add_dirs}"]
resume = ["--conversation", "{value}"]
model = ["--model", "{value}"]
add_dir = ["--add-dir", "{value}"]

[harness.run.env]
AGY_CLI_DISABLE_AUTO_UPDATE = "true"

[harness.run.permissions]
default = ["--dangerously-skip-permissions"]
auto = ["--dangerously-skip-permissions"]

[harness.instructions]
via = "file"
file = ".gemini/GEMINI.md"

[harness.mcp]
via = "config-file"
file = ".gemini/config/mcp_config.json"
key = "mcpServers"
rename = { url = "serverUrl" }
drop = ["type"]
"#;

    #[test]
    fn a_sign_in_names_what_a_terminal_runs_and_agy_is_signed_in_by_its_files() {
        // AGC-65: `pointman add antigravity` runs agy itself, and says how to sign in again
        let files = "files = [\".gemini/antigravity-cli/antigravity-oauth-token\"]";
        let text = AGY.replace(files, &format!("{files}\nargs = []\nagain = \"type /logout, then /login\""));
        let s = ManifestHarness::new(Path::new("/ext"), &text).unwrap().sign_in();
        assert_eq!((s.args, s.again), (Some(&[][..]), Some("type /logout, then /login")));
        let home = std::env::temp_dir().join(format!("pointman-agy-signin-{}", std::process::id()));
        let token = home.join(".gemini/antigravity-cli/antigravity-oauth-token");
        let _ = std::fs::remove_dir_all(&home);
        assert_eq!(s.signed_in(Path::new("/no/agy"), &home), Some(false));
        std::fs::create_dir_all(token.parent().unwrap()).unwrap();
        std::fs::write(&token, "{}").unwrap();
        assert_eq!(s.signed_in(Path::new("/no/agy"), &home), Some(true));
        let _ = std::fs::remove_dir_all(&home);
        // one with its own `add` command keeps it: no terminal sign-in, as core offers none
        let own = format!("{text}\n[[commands]]\nkind = \"antigravity.add\"\nslash = \"add\"\n");
        assert!(ManifestHarness::new(Path::new("/ext"), &own).unwrap().sign_in().args.is_none());
        // before AGC-65's lines, nothing to run in a terminal
        assert!(ManifestHarness::new(Path::new("/ext"), AGY).unwrap().sign_in().args.is_none());
        for (bad, why) in [("args = [\"1\",\"2\",\"3\",\"4\",\"5\",\"6\",\"7\",\"8\",\"9\"]", "harness.sign_in.args"),
                           ("again = \" \"", "harness.sign_in.again")] {
            let e = ManifestHarness::new(Path::new("/ext"), &AGY.replace(files, &format!("{files}\n{bad}"))).err();
            assert!(e.is_some_and(|e| e.contains(why)), "{bad}");
        }
    }

    #[test]
    fn antigravity_installs_from_its_update_manifest_and_resumes_its_own_conversation() {
        let harness = ManifestHarness::new(Path::new("/ext"), AGY).unwrap();
        assert_eq!(
            harness.harness().source,
            Source::Updater {
                url:
                    "https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{goplatform}.json",
                asset: "antigravity"
            }
        );
        let state = std::env::temp_dir().join(format!("pointman-agy-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let home = state.join("homes/antigravity/agy1");
        let (core, own) = ("03f34556-0441-5571-bee2-32bf433ad907", "c3b6a1f0-1111-4222-8333-444455556666");
        let line = |how: &str, mode: &str| {
            let wake = crate::wakes::parse_wake(&json!({"run_id":1,"handle":"agy1","channel":9,
                "folder":"/w","harness":"antigravity","model":"gemini-3.1-pro","permission_mode":mode,
                "session":{"id":core,"how":how},"prompt":"Check this."}))
            .unwrap();
            harness.command_in(
                &Session {
                    wake: &wake,
                    bin: Path::new("/bin/agy"),
                    state_dir: &state,
                    servers: &json!({"pointman":{"type":"http","url":"http://127.0.0.1:19090/mcp","headers":{"A":"b"}}}),
                    mcp_file: None,
                    settings: None,
                    asked: "Check this.",
                    guidance: "You are agy1.",
                },
                &state.join("machine-home"),
                &state.join("machine-data"),
            )
        };
        let token = ".gemini/antigravity-cli/antigravity-oauth-token";
        assert!(line("new", "default").is_ok() && !home.join(token).exists(), "no sign-in on the machine: none copied");
        write_in(&state.join("machine-home"), token, "{\"token\":{}}").unwrap();
        let head = ["/bin/agy", "-p", "Check this.", "--output-format", "stream-json"];
        let tail = ["--model", "gemini-3.1-pro", "--dangerously-skip-permissions"];
        assert_eq!(line("new", "default").unwrap().argv, [&head[..], &tail].concat());
        // no run has said Antigravity's conversation for core's session yet: a new one, never core's id
        assert_eq!(line("resume", "auto").unwrap().argv, [&head[..], &tail].concat());
        crate::harnessstream::sessions::keep_own(&home.join(".gemini/pointman-sessions"), own).unwrap();
        let resumed = line("resume", "auto").unwrap();
        assert_eq!(resumed.argv, [&head[..], &["--conversation", own], &tail].concat());
        let env: BTreeMap<_, _> = resumed.env.into_iter().collect();
        assert_eq!(env["HOME"], home.to_string_lossy());
        assert_eq!(env["AGY_CLI_DISABLE_AUTO_UPDATE"], "true");
        assert_eq!(env["POINTMAN_ZCODE_SESSIONS"], home.join(".gemini/pointman-sessions").to_string_lossy());
        assert_eq!(std::fs::read_to_string(home.join(".gemini/GEMINI.md")).unwrap(), "You are agy1.");
        assert_eq!(std::fs::read_to_string(home.join(token)).unwrap(), "{\"token\":{}}");
        let config: Value =
            serde_json::from_str(&std::fs::read_to_string(home.join(".gemini/config/mcp_config.json")).unwrap())
                .unwrap();
        assert_eq!(
            config["mcpServers"]["pointman"],
            json!({"serverUrl": "http://127.0.0.1:19090/mcp", "headers": {"A": "b"}})
        );
        for mode in ["acceptEdits", "plan"] {
            assert!(line("new", mode).err().is_some_and(|e| e.contains("choose default or auto")), "{mode}");
        }
        assert!(harness.queue(Path::new("/state"), 1, "Next post").unwrap().is_err());
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn an_update_manifest_names_its_link_and_program() {
        for (from, to, error) in [
            ("{goplatform}", "{platform}", "{goplatform}"),
            ("asset = \"antigravity\"", "asset = \"bin/antigravity\"", "asset"),
            ("asset = \"antigravity\"\n", "", "asset: needed"),
            ("\".gemini/antigravity-cli/antigravity-oauth-token\"]", "\"../token\"]", "sign_in.files"),
        ] {
            let e = Manifest::parse(&AGY.replace(from, to)).unwrap_err();
            assert!(e.contains(error), "{from}: {e}");
        }
    }

    #[test]
    fn vibe_servers_are_a_named_list_and_an_old_grant_goes() {
        let harness = ManifestHarness::new(Path::new("/ext"), VIBE).unwrap();
        let home = std::env::temp_dir().join(format!("mb-vibe-config-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".vibe")).unwrap();
        let path = home.join(".vibe/config.toml");
        std::fs::write(
            &path,
            "active_model = \"chosen\"\n\n[[mcp_servers]]\nname = \"old\"\ntransport = \"stdio\"\ncommand = \"old\"\n",
        )
        .unwrap();
        let servers =
            json!({"pointman": {"url": "http://127.0.0.1:19090/mcp", "headers": {"Authorization": "Bearer t"}}});
        harness.write_mcp(&home, harness.m.mcp.as_ref().unwrap(), &servers).unwrap();
        let got: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(got["active_model"].as_str(), Some("chosen"));
        assert_eq!(got["enable_update_checks"].as_bool(), Some(false));
        let list = got["mcp_servers"].as_array().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0]["name"].as_str(), Some("pointman"));
        assert_eq!(list[0]["auth"]["headers"]["Authorization"].as_str(), Some("Bearer t"));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn mcp_updates_preserve_config_but_remove_old_server_grants() {
        let text = TOY.to_string()
            + r#"
[harness.mcp]
via = "config-file"
file = "config.json"
key = "mcp.servers"
settings = { features = { mcp = true } }
"#;
        let harness = ManifestHarness::new(Path::new("/ext"), &text).unwrap();
        let home = std::env::temp_dir().join(format!("mb-harness-config-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let path = home.join("config.json");
        std::fs::write(
            &path,
            r#"{"model":"chosen","features":{"other":true},"mcp":{"servers":{"old":{"url":"https://old.example"}}}}"#,
        )
        .unwrap();
        let servers = json!({"pointman": {"url": "https://board.example/mcp"}});
        harness.write_mcp(&home, harness.m.mcp.as_ref().unwrap(), &servers).unwrap();
        let got: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(got["model"], "chosen");
        assert_eq!(got["features"], json!({"other": true, "mcp": true}));
        assert_eq!(got["mcp"]["servers"], servers);
        let bad = "{incomplete";
        std::fs::write(&path, bad).unwrap();
        assert!(harness.write_mcp(&home, harness.m.mcp.as_ref().unwrap(), &servers).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn toml_mcp_updates_keep_auth_and_clear_revoked_grants() {
        let text = TOY.to_string()
            + r#"
[harness.mcp]
via = "config-file"
file = ".vendor/config.toml"
key = "mcp_servers"
settings = { compat = { claude = { mcps = false } } }
"#;
        let harness = ManifestHarness::new(Path::new("/ext"), &text).unwrap();
        let home = std::env::temp_dir().join(format!("mb-harness-toml-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".vendor")).unwrap();
        let path = home.join(".vendor/config.toml");
        std::fs::write(&path, "model = 'chosen'\n[auth]\nprovider = 'login'\n[mcp_servers.revoked]\nurl = 'old'\n")
            .unwrap();
        harness.write_mcp(&home, harness.m.mcp.as_ref().unwrap(), &json!({})).unwrap();
        let got: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(got["model"].as_str(), Some("chosen"));
        assert_eq!(got["auth"]["provider"].as_str(), Some("login"));
        assert_eq!(got["compat"]["claude"]["mcps"].as_bool(), Some(false));
        assert!(got["mcp_servers"].as_table().unwrap().is_empty());
        std::fs::write(&path, "invalid = [").unwrap();
        assert!(harness.write_mcp(&home, harness.m.mcp.as_ref().unwrap(), &json!({})).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "invalid = [");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn managed_harness_keys_are_private_isolated_rotated_and_removed() {
        let text = TOY.to_string()
            + r#"
[harness.key]
secret = "toy.key"
file = ".vendor/pointman.json"
env_file = "VENDOR_PROVIDER_FILE"
path = "/providers/0/apiKey"
settings = { providers = [{ apiKey = "", baseUrl = "https://vendor.example" }] }
"#;
        let harness = ManifestHarness::new(Path::new("/ext"), &text).unwrap();
        let state = std::env::temp_dir().join(format!("mb-harness-key-{}", std::process::id()));
        let home = state.join("homes/toy/one");
        let manual = home.join(".vendor/manual.json");
        std::fs::create_dir_all(manual.parent().unwrap()).unwrap();
        std::fs::write(&manual, "manual login").unwrap();
        assert!(harness.apply_harness_key(&state, "one", None).unwrap().is_empty());
        let env = harness.apply_harness_key(&state, "one", Some("first-fixture-key")).unwrap();
        let file = home.join(".vendor/pointman.json");
        assert_eq!(env, [("VENDOR_PROVIDER_FILE".into(), file.to_string_lossy().into_owned())]);
        let read = || serde_json::from_slice::<Value>(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(read()["providers"][0]["apiKey"], "first-fixture-key");
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!state.join("homes/toy/two/.vendor/pointman.json").exists());
        harness.apply_harness_key(&state, "one", Some("rotated-fixture-key")).unwrap();
        assert_eq!(read()["providers"][0]["apiKey"], "rotated-fixture-key");
        assert!(harness.home_secrets().contains(&".vendor/pointman.json"));
        harness.apply_harness_key(&state, "one", None).unwrap();
        assert!(!file.exists());
        assert_eq!(std::fs::read_to_string(&manual).unwrap(), "manual login");
        let outside = state.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::remove_dir_all(home.join(".vendor")).unwrap();
        std::os::unix::fs::symlink(&outside, home.join(".vendor")).unwrap();
        assert!(harness.apply_harness_key(&state, "one", Some("never-written")).is_err());
        assert!(!outside.join("pointman.json").exists());
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn a_manifest_says_each_thing_it_gets_wrong() {
        assert!(with("").is_ok());
        let refused = |text: &str, why: &str| {
            let e = Manifest::parse(text).err().unwrap();
            assert!(e.contains(why), "{e:?} for {text}");
        };
        let toy = |from: &str, to: &str| TOY.replace(from, to);
        refused(&toy("protocol = \"text\"", "protocol = \"text\"\ncolour = \"red\""), "unknown field");
        refused(&toy("protocol = \"text\"", "protocol = \"telepathy\""), "unknown variant");
        refused(&toy("protocol = \"text\"", "protocol = \"text\"\nlive = true"), "harness.live");
        refused(&toy("protocol = \"text\"", "protocol = \"text\"\nlive = \"yes\""), "invalid type");
        refused(&toy("[\"toy\", \"toy-cli\"]", "[\"Toy CLI\"]"), "isn't a program's name");
        refused(&toy("\"TOY_HOME\"", "\"toy-home\""), "harness.home_env");
        refused(&toy("package = \"@toy/cli\"\n", ""), "harness.install.package: needed");
        refused(&toy("from = \"npm\"", "from = \"release\""), "harness.install.package: not for");
        refused(
            &toy(
                "from = \"npm\"\npackage = \"@toy/cli\"",
                "from = \"release\"\nrepo = \"toy/cli\"\nasset = \"toy.tgz\"",
            ),
            "{triple}",
        );
        refused(
            &toy(
                "from = \"npm\"\npackage = \"@toy/cli\"",
                "from = \"binary\"\nurl = \"http://x/{platform}\"\nsha256 = { linux-x64 = \"00\" }",
            ),
            "https link",
        );
        refused(
            &toy(
                "from = \"npm\"\npackage = \"@toy/cli\"",
                "from = \"binary\"\nurl = \"https://x/{platform}\"\nsha256 = { amiga = \"00\" }",
            ),
            "isn't one of",
        );
        refused(&toy("\"{model}\"", "\"{modle}\""), "isn't a placeholder");
        refused(&toy("\"{model}\"", "\"--{model}\""), "is a whole item");
        refused(&toy("\"-p\", \"{prompt}\"", "\"-p\""), "{prompt}, where the prompt goes");
        refused(&toy("[\"--model\", \"{value}\"]", "[\"--model\"]"), "{value}");
        refused(
            &format!("{TOY}[harness.mcp]\nvia = \"config-file\"\nfile = \"../x.json\"\nkey = \"servers\"\n"),
            "harness.mcp.file",
        );
        refused(
            &format!(
                "{}[harness.mcp]\nvia = \"config-file\"\nfile = \"m.json\"\nkey = \"s\"\n",
                toy("home_env = \"TOY_HOME\"\n", "")
            ),
            "harness.home_env names it",
        );
        refused(&format!("{TOY}[harness.mcp]\nvia = \"flag\"\n"), "via = \"flag\" needs args");
        refused(&format!("{TOY}[harness.mcp]\nvia = \"none\"\ndrop = [\"type\"]\n"), "rename and drop");
        refused(
            &toy("\"{instructions}\"]", "\"{instructions}\", \"--cwd={home}\"]")
                .replace("home_env = \"TOY_HOME\"\n", ""),
            "{home} is its home",
        );
        refused(&format!("{TOY}[harness.limits]\nwords = [\"(unclosed\"]\n"), "isn't a regex");
        refused(&format!("{TOY}[harness.run.permissions]\nyolo = [\"--yolo\"]\n"), "isn't one of");
        // a built-in harness's id, or a harness's own installer, is the node's code
        let dir = Path::new("/x");
        assert!(ManifestHarness::new(dir, &toy("id = \"toy\"", "id = \"codex\""))
            .err()
            .unwrap()
            .contains("built into the node"));
        let native = toy("from = \"npm\"\npackage = \"@toy/cli\"", "from = \"native\"");
        assert!(ManifestHarness::new(dir, &native).err().unwrap().contains("own installer"));
    }

    #[test]
    fn its_command_line_is_its_args_with_the_wakes_words_in() {
        let isolated = TOY.replace("[harness.run]", "[harness.run]\nenv = { VENDOR_HOME = \"{home}/.vendor\" }");
        let toy = format!(
            "{isolated}[harness.mcp]\nvia = \"config-file\"\nfile = \"mcp.toml\"\nkey = \"mcp_servers\"\n\
             rename = {{ headers = \"http_headers\" }}\ndrop = [\"type\"]\n\
             [harness.instructions]\nvia = \"flag\"\nargs = [\"--system\", \"{{value}}\"]\n\
             [harness.limits]\nwords = [\"(?i)toy quota\"]\n"
        );
        let c = ManifestHarness::new(Path::new("/ext"), &toy).unwrap();
        assert_eq!(
            (c.harness().name, c.harness().label, c.harness().binaries),
            ("toy", "Toy CLI", &["toy", "toy-cli"][..])
        );
        assert_eq!(c.harness().source, Source::Npm { package: "@toy/cli" });
        assert!(c.runs() && !c.resident() && !c.hooks() && !c.live() && c.mcp() == McpVia::Home);
        assert_eq!(c.not_inherited(), ["TOY_API_KEY"]);
        assert!(c.said_limit("Your TOY QUOTA is spent") && !c.said_limit("boom"));
        let state = std::env::temp_dir().join(format!("mb-harnessmanifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let wake = crate::wakes::parse_wake(&json!({"run_id": 1, "handle": "toyer", "channel": 9, "folder": "/w",
            "harness": "toy", "model": "big", "session": {"id": "3b64a1c2-0d4e-4f5a-8b6c-7d8e9f0a1b2c", "how": "new"},
            "prompt": "-Hi.\n\nCheck twice."}))
        .unwrap();
        let servers = json!({"pointman": {"type": "stdio", "command": "pm"}, "docs": {"type": "http", "url": "u", "headers": {"A": "b"}}});
        let line = c
            .command(&Session {
                wake: &wake,
                bin: Path::new("/bin/toy"),
                state_dir: &state,
                servers: &servers,
                mcp_file: None,
                settings: None,
                asked: "-Hi.",
                guidance: "Check twice.",
            })
            .unwrap();
        // the prompt alone (never a flag), its guidance by its flag, the model in its words; no MCP flag (it's in its home)
        assert_eq!(line.argv, ["/bin/toy", "-p", " -Hi.", "--model", "big", "--system", "Check twice."]);
        let home = state.join("homes/toy/toyer");
        assert_eq!(
            line.env,
            [
                ("TOY_HOME".to_string(), home.to_string_lossy().into_owned()),
                ("VENDOR_HOME".to_string(), home.join(".vendor").to_string_lossy().into_owned()),
            ]
        );
        assert_eq!(line.prompt.as_deref(), Some("-Hi."));
        let mcp: toml::Value = toml::from_str(&std::fs::read_to_string(home.join("mcp.toml")).unwrap()).unwrap();
        assert_eq!(mcp["mcp_servers"]["docs"]["http_headers"]["A"].as_str(), Some("b"));
        assert!(
            mcp["mcp_servers"]["docs"].get("type").is_none()
                && mcp["mcp_servers"]["pointman"]["command"].as_str() == Some("pm")
        );
        assert_eq!(std::fs::metadata(home.join("mcp.toml")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(c.agent_home(&state, "toyer"), Some(home));
        assert_eq!(c.home_secrets(), ["mcp.toml"]);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_harness_whose_manifest_says_live_can_join_a_call_once_it_runs() {
        let stream = TOY
            .replace("protocol = \"text\"", "protocol = \"claude-stream\"\nlive = true")
            .replace("\"-p\", \"{prompt}\", ", "");
        let c = ManifestHarness::new(Path::new("/ext"), &stream).unwrap();
        assert!(c.runs() && c.live());
        // with no command line the node can't run it, so it can't join one either
        let unrun = stream.split("[harness.run]").next().unwrap().to_string();
        let c = ManifestHarness::new(Path::new("/ext"), &unrun).unwrap();
        assert!(!c.runs() && !c.live());
        assert!(!ManifestHarness::new(Path::new("/ext"), TOY).unwrap().live(), "not unless it says so");
    }

    /// The same lines core refuses (tests/test_harnesses.py), from the same file: what core takes, the node runs.
    #[test]
    fn the_node_refuses_what_core_refuses() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/harness_manifest_refusals.json");
        let cases: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let dir = Path::new("/ext");
        assert!(ManifestHarness::new(dir, cases["accepted"].as_str().unwrap()).is_ok());
        for case in cases["refused"].as_array().unwrap() {
            let text = case["manifest"].as_str().unwrap();
            assert!(ManifestHarness::new(dir, text).is_err(), "the node takes {}", case["case"]);
        }
    }

    #[test]
    fn a_possessive_repeat_is_told_from_an_escaped_or_lazy_one() {
        assert!(possessive("spent*+") && possessive("a++") && possessive("a?+") && possessive("a{2}+"));
        assert!(!possessive(r"\++") && !possessive("a+?") && !possessive(r"a\*+b"), "an escaped one is only itself");
        assert!(!possessive("(?i)quota spent") && !possessive(r"\d+ hours?"));
    }

    /// A text run's keeper reads every line it prints, bytes that aren't UTF-8 and all, to its end.
    #[test]
    fn a_text_runs_keeper_reads_past_a_line_that_isnt_utf8() {
        let logs = std::env::temp_dir().join(format!("mb-keep-text-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&logs);
        std::fs::create_dir_all(&logs).unwrap();
        let script = logs.join("say");
        std::fs::write(&script, "#!/bin/sh\nprintf 'one\\n\\377\\376 two\\r\\nthree\\n'\nsleep 0.2\necho four\n")
            .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let code = keep_text(&logs, 7, &[script.to_string_lossy().into_owned()], false);
        assert_eq!(code, 0);
        let out = std::fs::read_to_string(logs.join("run-7.json")).unwrap();
        let last: Value = serde_json::from_str(out.lines().last().unwrap()).unwrap();
        assert_eq!(last["result"], "one\n\u{fffd}\u{fffd} two\nthree\nfour");
        assert_eq!(out.lines().count(), 5, "each line, then its end");
        let _ = std::fs::remove_dir_all(&logs);
    }

    #[test]
    fn a_text_runs_stream_is_what_it_printed_then_its_end() {
        assert_eq!(text_events(r#"{"type":"text","text":"Relit."}"#), [Event::Message { text: "Relit.".into() }]);
        assert_eq!(
            text_events(r#"{"type":"result","is_error":false,"result":"Relit."}"#),
            [Event::Result(Outcome { error: false, text: "Relit.".into(), cost: None, session: None })]
        );
        assert!(text_events("plain").is_empty());
    }

    /// The catalogue's entries for the built-in harnesses (pointman-ai/pointman-<name>, copied in tests/fixtures/extensions)
    /// say in manifest v2 what their specs do, so a harness described as data and one in code say it alike.
    #[test]
    fn the_catalogue_describes_the_built_in_harnesses_as_their_specs_are() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/extensions");
        for spec in crate::harnessspec::BUILT_IN {
            let c = spec.harness();
            let m = Manifest::parse(&std::fs::read_to_string(root.join(c.name).join("extension.toml")).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", c.name));
            assert_eq!(m.binaries, c.binaries, "{}", c.name);
            assert_eq!(m.protocol, spec.protocol(), "{}", c.name);
            assert_eq!(m.live, spec.live(), "{}: live", c.name);
            assert_eq!(m.npm.as_deref(), Some(c.npm), "{}", c.name);
            let i = &m.install;
            match c.source {
                Source::Native => assert_eq!(i.from, InstallFrom::Native),
                Source::Npm { package } => {
                    assert_eq!((i.from, i.package.as_deref()), (InstallFrom::Npm, Some(package)))
                }
                Source::Release { repo, asset, .. } => {
                    assert_eq!(
                        (i.from, i.repo.as_deref(), i.asset.as_deref()),
                        (InstallFrom::Release, Some(repo), Some(asset))
                    )
                }
                Source::Binary { .. } => panic!("{}: no built-in harness downloads", c.name),
                Source::Pypi { .. } => panic!("{}: no built-in harness is on PyPI", c.name),
                Source::Updater { .. } => panic!("{}: no built-in harness has an update manifest", c.name),
            }
            let s = spec.sign_in();
            let table = m.sign_in.as_ref().unwrap_or_else(|| panic!("{}: [harness.sign_in]", c.name));
            assert_eq!(table.how, s.how, "{}", c.name);
            // `pointman <harness> add` runs the same, so `/<harness> add` is offered for each (AGC-99)
            let args: Option<Vec<&str>> = table.args.as_ref().map(|a| a.iter().map(String::as_str).collect());
            assert_eq!(args.as_deref(), s.args, "{}: args", c.name);
            let device: Option<Vec<&str>> = table.device.as_ref().map(|a| a.iter().map(String::as_str).collect());
            assert_eq!(device.as_deref(), s.device, "{}: device", c.name);
            assert_eq!(table.again.as_deref(), s.again, "{}: again", c.name);
            let check: Option<Vec<&str>> = table.check.as_ref().map(|c| c.iter().map(String::as_str).collect());
            match s.check {
                Check::ClaudeAuth => assert_eq!(check, Some(vec!["auth", "status", "--json"])),
                Check::Exit(args) => assert_eq!(check.as_deref(), Some(args), "{}", c.name),
                Check::None => assert_eq!(check, None, "{}", c.name),
                Check::Files(_) => panic!("{}: a built-in harness has a command that says", c.name),
            }
            // its vendor's keys, and only the node's own besides
            let own: Vec<&str> =
                spec.not_inherited().iter().filter(|k| !m.api_keys.iter().any(|a| a == *k)).copied().collect();
            assert!(m.api_keys.iter().all(|k| spec.not_inherited().contains(&k.as_str())), "{}", c.name);
            assert!(own.iter().all(|k| k.starts_with("POINTMAN_")), "{}: {own:?}", c.name);
            assert_eq!(m.home_env.is_some(), spec.agent_home(Path::new("/s"), "a").is_some(), "{}", c.name);
            let via = match m.mcp.as_ref().map(|x| x.via) {
                Some(McpWay::Flag) => McpVia::File,
                Some(McpWay::ConfigFile) => McpVia::Home,
                _ => McpVia::None,
            };
            assert_eq!(via, spec.mcp(), "{}", c.name);
        }
    }

    /// MB-612 (James, thread 1018 [18726]): the node reads these before its socket, so one folder that doesn't answer
    /// (macOS asking about ~/Documents, here a look still out) is passed over at once, and the others are read.
    #[test]
    fn a_folder_that_does_not_answer_is_passed_over_and_the_others_read() {
        let dir = std::env::temp_dir().join(format!("mb-harnessmanifest-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (id, text) in
            [("toy", TOY.to_string()), ("stuck", TOY.replace("\"toy\"", "\"stuck\"")), ("plain", String::new())]
        {
            std::fs::create_dir_all(dir.join(id)).unwrap();
            std::fs::write(dir.join(id).join("extension.toml"), text).unwrap();
        }
        let (answer, held) = std::sync::mpsc::channel::<()>();
        let out = crate::guarded::look(
            &format!("extension {}", dir.join("stuck").display()),
            &dir.join("stuck"),
            Duration::from_millis(10),
            move || held.recv(),
        );
        assert!(out.is_none());
        let t = Instant::now();
        let got = manifests(&dir);
        assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
        let said: Vec<(&str, bool)> = got.iter().map(|(id, text)| (id.as_str(), text.is_some())).collect();
        assert_eq!(said, [("stuck", false), ("toy", true)], "plain has no [harness]");
        answer.send(()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
