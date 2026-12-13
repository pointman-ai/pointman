//! The coding harnesses' parts (health.py's `harness_parts` and `_fix_harness`): claude, codex and gemini,
//! each `harness/<name>`, with its version, the newest out, and whether it's signed in.
//!
//! - **Version:** an npm-installed harness's from its package.json (Gemini takes ~30 s to start), else
//!   its `--version` line.
//! - **Newest:** from where it was installed (a Homebrew cask or formula, npm); Claude's own installer
//!   and anything else from npm; nothing for nix.
//! - **Signed in:** `claude auth status --json`, `codex login status`; gemini has no way to ask.
//! - **Fixes:** update the way it was installed (the node's own copy from `pm add` where it is, harnesses.rs); auth
//!   only says where to sign in; restart puts away claude's idle resident sessions, since each run starts its own
//!   harness.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};

use super::accounts::Login;
use super::common::{argv, newer, short, version_in, Env, Fixed, Part, RunError};
use crate::harnessspec::Check;

/// How long a harness has to say its version or whether it's signed in.
const ASK: Duration = Duration::from_secs(30);
/// How long an update may take.
const UPDATE: Duration = Duration::from_secs(900);

/// How each signs in, run on its machine (health.py's SIGN_IN; its spec says).
fn sign_in(name: &str) -> &str {
    crate::harnessspec::named(name).map_or(name, |s| s.sign_in().how)
}

/// Where a program really is, its links followed (os.path.realpath).
fn real(path: &Path) -> String {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().into_owned()
}

/// How a harness was installed, from where its program really is: ("cask", token), ("formula", name),
/// ("npm", package), ("native", None) for Claude's own installer, ("nix", None) or ("other", None).
pub fn installed_how(path: &Path) -> (&'static str, Option<String>) {
    static RE: OnceLock<[Regex; 3]> = OnceLock::new();
    let [cask, formula, npm] = RE.get_or_init(|| {
        [r"/Caskroom/([^/]+)/", r"/Cellar/([^/]+)/", r"/node_modules/((?:@[^/]+/)?[^/]+)/"]
            .map(|p| Regex::new(p).expect("a valid pattern"))
    });
    let real = real(path);
    for (how, re) in [("cask", cask), ("formula", formula), ("npm", npm)] {
        if let Some(c) = re.captures(&real) {
            return (how, Some(c[1].to_string()));
        }
    }
    if real.starts_with("/nix/store/") {
        ("nix", None)
    } else if real.contains("/.local/share/claude/") || real.contains("/.claude/local/") {
        ("native", None)
    } else {
        ("other", None)
    }
}

/// An npm-installed harness's version, from its package.json, without starting it.
pub fn npm_version(path: &Path, pkg: &str) -> Option<String> {
    let real = real(path);
    let dir = format!("/node_modules/{pkg}/");
    let i = real.find(&dir).filter(|_| !pkg.is_empty())?;
    let text = std::fs::read_to_string(Path::new(&real[..i + dir.len()]).join("package.json")).ok()?;
    short(&serde_json::from_str::<Value>(&text).ok()?["version"], 64)
}

/// What checking a harness finds, before asking whether it's signed in.
struct Seen {
    path: PathBuf,
    version: Option<String>,
    latest: Option<String>,
    state: &'static str,
    why: Vec<String>,
}

/// A harness's program here, when there is one.
fn installed(env: &Env, name: &str) -> Option<PathBuf> {
    env.find(name).filter(|p| p.exists())
}

fn look(env: &Env, name: &str) -> Option<Seen> {
    let path = installed(env, name)?;
    let (how, pkg) = installed_how(&path);
    let (mut state, mut why) = ("ok", vec![]);
    let mut version = match (how, &pkg) {
        ("npm", Some(p)) => npm_version(&path, p),
        _ => None,
    };
    if version.is_none() {
        match env.run(&argv(&path, &["--version"]), None, ASK) {
            Ok(r) => version = version_in(&r.stdout),
            Err(RunError::TimedOut) => why.push(format!("didn't say its version in {} s", ASK.as_secs())),
            // health.py left the part out; it's there, so say it doesn't run
            Err(RunError::Failed(e)) => {
                state = "failing";
                why.push(format!("can't run {}: {e}", env.tilde(&path)));
            }
        }
    }
    if version.is_none() && state == "ok" {
        state = "unknown";
    }
    let npm = crate::harnesses::named(name).map_or("", |c| c.npm);
    let latest = match how {
        "native" | "other" => env.registry.latest("npm", npm),
        "nix" => None,
        _ => env.registry.latest(how, pkg.as_deref().unwrap_or("")),
    };
    Some(Seen { path, version, latest, state, why })
}

/// The machine's own Claude login (`claude auth status --json`), which accounts.rs reads too; None when it
/// can't say.
fn claude_login(env: &Env, path: &Path) -> Option<Login> {
    let r = env.run(&argv(path, &["auth", "status", "--json"]), None, ASK).ok()?;
    Login::parse(&r.stdout)
}

/// Where it came from (loupe, thread 1018 [14114]: health says which runtime each came from): the node's own copy's
/// vendor, or how the person installed theirs.
fn from(env: &Env, name: &str, path: &Path) -> String {
    let how = installed_how(path).0;
    match crate::harnesses::named(name) {
        // a copy `pm add` made with npm before the node had its own Node.js
        Some(c) if env.harnesses.is_ours(path) && how == "npm" && !matches!(c.source, crate::harnesses::Source::Npm { .. }) => {
            "from npm, installed by the node".into()
        }
        Some(c) if env.harnesses.is_ours(path) => format!("from {}", crate::harnesses::source_said(c)),
        _ if how == "other" => "installed by hand".into(),
        _ => format!("from {}", crate::harnesses::how_said(how)),
    }
}

/// None when it can't say (and gemini never can), as its spec checks.
fn signed_in(env: &Env, name: &str, path: &Path, login: &mut Option<Login>) -> Option<bool> {
    match crate::harnessspec::named(name)?.sign_in().check {
        Check::ClaudeAuth => {
            *login = claude_login(env, path);
            login.as_ref().map(|l| l.logged_in)
        }
        Check::Exit(args) => env.run(&argv(path, args), None, ASK).ok().map(|r| r.ok()),
        Check::Files(files) => Some(files.iter().all(|f| env.home.join(f).exists())),
        Check::None => None,
    }
}

fn part(env: &Env, name: &str, login: &mut Option<Login>) -> Option<Part> {
    let Seen { path, version, latest, state, mut why } = look(env, name)?;
    let mut needs = vec![];
    if let Some(l) = latest.as_deref().filter(|l| newer(Some(l), version.as_deref())) {
        needs.push("update");
        why.push(format!("{l} is out"));
    }
    if signed_in(env, name, &path, login) == Some(false) {
        needs.push("auth");
        why.push(format!("not signed in: run `{}` on {}", sign_in(name), env.machine));
    }
    why.push(from(env, name, &path));
    Some(
        Part::new(format!("harness/{name}"), "harness")
            .name(name)
            .version(version)
            .latest(latest)
            .state(state)
            .needs(&needs)
            .why(Some(why.join("; "))),
    )
}

/// `harness/claude`, `harness/codex`, `harness/gemini`: each one installed here.
#[cfg(test)]
pub fn parts(env: &Env) -> Vec<Part> {
    parts_and_login(env).0
}

/// [`parts`], and the machine's own Claude login as claude said it while it was asked whether it's signed in
/// (None without claude, or when it couldn't say), for accounts.rs.
pub fn parts_and_login(env: &Env) -> (Vec<Part>, Option<Login>) {
    let mut login = None;
    let parts = crate::harnesses::all().filter_map(|c| part(env, c.name, &mut login)).collect();
    (parts, login)
}

fn sessions(n: usize) -> String {
    format!("{n} open session{}", if n == 1 { "" } else { "s" })
}

/// `health.fix` for `harness/<name>` (or `<name>`): update, auth or restart. `renew` puts away the open
/// resident sessions (to resume on a new claude) and says how many.
pub fn fix(env: &Env, name: &str, action: &str, renew: &dyn Fn() -> usize) -> Fixed {
    let name = name.strip_prefix("harness/").unwrap_or(name);
    let m = &env.machine;
    if crate::harnesses::named(name).is_none() {
        return Err(format!("{m} has no part \"harness/{name}\""));
    }
    let path = installed(env, name).ok_or_else(|| format!("{name} isn't installed on {m}"))?;
    match action {
        "auth" => Ok((format!("Sign in on {m}: run `{}` there", sign_in(name)), Some(json!({"on_machine": m})))),
        "restart" => {
            // its resident sessions, put away to resume on the new one
            let n = if crate::harnessspec::named(name).is_some_and(|s| s.resident()) { renew() } else { 0 };
            if n == 0 {
                return Err(format!(
                    "{name} has nothing running to restart: each run starts its own, so an update counts from the next run"
                ));
            }
            Ok((format!("{} put away on {m}: the next post resumes each", sessions(n)), None))
        }
        "update" => update(env, name, &path, renew),
        other => Err(format!("no action {other:?}: update, auth or restart")),
    }
}

/// The way it was installed: brew, npm or Claude's own `claude update`; the node's own copy as the node installed it.
fn update(env: &Env, name: &str, path: &Path, renew: &dyn Fn() -> usize) -> Fixed {
    let m = &env.machine;
    let (how, pkg) = installed_how(path);
    let pkg = pkg.unwrap_or_default();
    let before = look(env, name).ok_or_else(|| format!("{name} isn't installed on {m}"))?;
    // the node's own copy (`pm add`, harnesses.rs) from its vendor again, where it is: never with the machine's npm or
    // brew, nor into npm's global folder
    if Path::new(&real(path)).starts_with(real(&env.harnesses.dir)) {
        let mine = crate::harnesses::Search { path: vec![], usual: vec![], claude: None, ..env.harnesses.clone() };
        crate::harnesses::upgrade(&mine, name, m)?;
        return updated(env, name, before.version, renew);
    }
    let cmd = match how {
        "cask" => env.find("brew").map(|b| argv(&b, &["upgrade", "--cask", &pkg])),
        "formula" => env.find("brew").map(|b| argv(&b, &["upgrade", &pkg])),
        "npm" => env
            .find("npm")
            .map(|n| argv(&n, &["install", "-g", &format!("{pkg}@{}", before.latest.as_deref().unwrap_or("latest"))])),
        "native" => Some(argv(path, &["update"])),
        _ => None,
    };
    let Some(cmd) = cmd else {
        let it = if how == "nix" { "managed by nix".into() } else { format!("installed at {}", real(path)) };
        return Err(format!("update {name} by hand on {m}: it's {it}"));
    };
    let words = cmd[1..cmd.len().min(3)].join(" ");
    let r = env.run(&cmd, None, UPDATE).map_err(|e| format!("`{words}` failed: {e}"))?;
    if !r.ok() {
        return Err(format!("`{words}` failed: {}", r.tail(300)));
    }
    updated(env, name, before.version, renew)
}

/// What an update did: the version it's at now against `before`, and idle resident sessions of claude's put away.
fn updated(env: &Env, name: &str, before: Option<String>, renew: &dyn Fn() -> usize) -> Fixed {
    let m = &env.machine;
    let after = look(env, name).and_then(|s| s.version);
    let v = |v: &Option<String>| v.clone().unwrap_or_else(|| "?".into());
    if after == before {
        return Ok((format!("{name} stays at {}: nothing newer could be installed yet", v(&after)), None));
    }
    let mut said = format!("{name} {} → {} on {m}", v(&before), v(&after));
    // resident sessions keep the harness they started with: idle ones go, to resume on this one
    let n = if crate::harnessspec::named(name).is_some_and(|s| s.resident()) { renew() } else { 0 };
    if n > 0 {
        said += &format!("; {} put away, to resume on it", sessions(n));
    }
    Ok((said, Some(json!({"version": after}))))
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use super::super::common::{test_env, Fake, Ran, Runner};
    use super::*;

    fn latest() -> Value {
        json!({"https://formulae.brew.sh/api/cask/claude-code@latest.json": {"version": "2.1.289"},
               "https://formulae.brew.sh/api/cask/codex.json": {"version": "0.154.0,abc"},
               "https://registry.npmjs.org/@google/gemini-cli/latest": {"version": "0.62.0"},
               "https://registry.npmjs.org/@anthropic-ai/claude-code/latest": {"version": "2.1.290"}})
    }

    /// `real` (under home) made, and `bin/<name>` linked to it.
    fn link(env: &Env, real: &str, name: &str) -> PathBuf {
        let real = env.home.join(real);
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "").unwrap();
        let at = env.home.join("bin").join(name);
        std::os::unix::fs::symlink(&real, &at).unwrap();
        at
    }

    /// Like the Mac: claude and codex from Homebrew casks, gemini from npm, brew and npm on PATH.
    fn machine(tag: &str, runner: Arc<dyn Runner>) -> Env {
        let mut env = test_env(&format!("harnesses-{tag}"), runner, &["brew", "npm"], latest());
        env.claude = Some(link(&env, "opt/homebrew/Caskroom/claude-code@latest/2.1.284/claude", "claude"));
        link(&env, "opt/homebrew/Caskroom/codex/0.154.0/bin/codex", "codex");
        let pkg = env.home.join("opt/homebrew/lib/node_modules/@google/gemini-cli");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("package.json"), r#"{"version": "0.3.2"}"#).unwrap();
        link(&env, "opt/homebrew/lib/node_modules/@google/gemini-cli/dist/index.js", "gemini");
        env
    }

    const SIGNED_IN: [(&str, i32, &str); 4] = [
        ("claude --version", 0, "2.1.284 (Claude Code)\n"),
        ("claude auth status --json", 0, r#"{"loggedIn": true, "authMethod": "claude.ai"}"#),
        ("codex --version", 0, "codex-cli 0.154.0\n"),
        ("codex login status", 0, "Logged in using ChatGPT\n"),
    ];

    fn by_id(parts: Vec<Part>) -> HashMap<String, Part> {
        parts.into_iter().map(|p| (p.id.clone(), p)).collect()
    }

    #[test]
    fn how_a_harness_was_installed() {
        let env = test_env("harnesses-how", Arc::new(Fake::new(&[])), &[], json!({}));
        let at = |real: &str, name: &str| installed_how(&link(&env, real, name));
        let cask = at("opt/homebrew/Caskroom/claude-code@latest/2.1.284/claude", "a");
        assert_eq!(cask, ("cask", Some("claude-code@latest".into())));
        assert_eq!(at("opt/homebrew/Cellar/gemini-cli/0.3.2/bin/gemini", "b"), ("formula", Some("gemini-cli".into())));
        assert_eq!(at("lib/node_modules/@openai/codex/bin/codex.js", "c"), ("npm", Some("@openai/codex".into())));
        assert_eq!(at("lib/node_modules/some-cli/node_modules/x/cli.js", "d"), ("npm", Some("some-cli".into())));
        assert_eq!(at(".local/share/claude/versions/2.1.284", "e"), ("native", None));
        assert_eq!(at(".claude/local/claude", "f"), ("native", None));
        assert_eq!(at("usr/bin/codex", "g"), ("other", None));
        assert_eq!(installed_how(Path::new("/nix/store/abc-codex/bin/codex")), ("nix", None));

        let pkg = env.home.join("lib/node_modules/@openai/codex");
        std::fs::write(pkg.join("package.json"), r#"{"name": "@openai/codex", "version": "0.50.0"}"#).unwrap();
        let codex = env.home.join("bin/c");
        assert_eq!(npm_version(&codex, "@openai/codex").as_deref(), Some("0.50.0"));
        assert_eq!(npm_version(&codex, "@google/gemini-cli"), None);
        assert_eq!(npm_version(&codex, ""), None);
        assert_eq!(npm_version(&env.home.join("bin/d"), "some-cli"), None, "no package.json there");
    }

    #[test]
    fn a_check_says_each_harness_s_version_and_what_it_needs() {
        let fake = Arc::new(Fake::new(&SIGNED_IN));
        let env = machine("check", fake.clone());
        let got = by_id(parts(&env));
        assert_eq!(got.len(), 3);
        assert_eq!(
            got["harness/claude"].value(),
            json!({"id": "harness/claude", "kind": "harness", "name": "claude", "parent": null,
                   "version": "2.1.284", "latest": "2.1.289", "state": "ok", "needs": ["update"],
                   "why": "2.1.289 is out; from a Homebrew cask", "for": null})
        );
        // a cask's version, without its build suffix
        let codex = &got["harness/codex"];
        assert_eq!((codex.version.as_deref(), codex.latest.as_deref()), (Some("0.154.0"), Some("0.154.0")));
        assert_eq!((codex.needs.len(), codex.why.as_deref()), (0, Some("from a Homebrew cask")));
        let gemini = &got["harness/gemini"];
        assert_eq!((gemini.version.as_deref(), gemini.latest.as_deref()), (Some("0.3.2"), Some("0.62.0")));
        assert_eq!(gemini.needs, ["update"]);
        // npm's version without starting it, and gemini can't say whether it's signed in
        assert_eq!(
            fake.calls(),
            ["claude --version", "claude auth status --json", "codex --version", "codex login status"]
        );
    }

    #[test]
    fn only_installed_harnesses_are_parts() {
        let fake = Arc::new(Fake::new(&SIGNED_IN));
        let mut env = test_env("harnesses-none", fake.clone(), &["codex"], latest());
        assert_eq!(parts(&env).iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["harness/codex"]);
        assert_eq!(fake.calls(), ["codex --version", "codex login status"]);
        env.claude = Some(env.home.join("bin/gone"));
        assert_eq!(parts(&env).len(), 1, "a claude that isn't there isn't a part");
        assert_eq!(fix(&env, "gemini", "update", &|| 0).unwrap_err(), "gemini isn't installed on studio");
    }

    #[test]
    fn a_harness_signed_out_needs_a_sign_in_on_its_machine() {
        let fake = Arc::new(Fake::new(&[
            ("claude --version", 0, "2.1.284 (Claude Code)"),
            ("claude auth status --json", 1, r#"{"loggedIn": false}"#),
            ("codex --version", 0, "codex-cli 0.154.0"),
            ("codex login status", 1, "Not logged in"),
        ]));
        let env = machine("signed-out", fake);
        let got = by_id(parts(&env));
        let claude = &got["harness/claude"];
        assert_eq!(claude.needs, ["update", "auth"]);
        assert_eq!(
            claude.why.as_deref(),
            Some("2.1.289 is out; not signed in: run `claude auth login` on studio; from a Homebrew cask")
        );
        assert_eq!(got["harness/codex"].needs, ["auth"]);
        assert_eq!(
            got["harness/codex"].why.as_deref(),
            Some("not signed in: run `codex login --device-auth` on studio; from a Homebrew cask")
        );
        assert_eq!(got["harness/gemini"].needs, ["update"], "gemini can't say");

        let (msg, result) = fix(&env, "harness/claude", "auth", &|| 0).unwrap();
        assert_eq!(msg, "Sign in on studio: run `claude auth login` there");
        assert_eq!(result, Some(json!({"on_machine": "studio"})));
        assert_eq!(fix(&env, "codex", "auth", &|| 0).unwrap().0, "Sign in on studio: run `codex login --device-auth` there");
    }

    #[test]
    fn a_harness_that_doesnt_answer() {
        let mut fake = Fake::new(&[("claude auth status --json", 0, "not json"), ("codex login status", 0, "")]);
        fake.answers.push(("claude --version".into(), Err(RunError::TimedOut)));
        fake.answers.push(("codex --version".into(), Err(RunError::Failed("Permission denied".into()))));
        let env = machine("silent", Arc::new(fake));
        let got = by_id(parts(&env));
        // no version, so nothing to compare; and it can't tell whether it's signed in
        let claude = &got["harness/claude"];
        assert_eq!((claude.state.as_str(), claude.version.as_deref()), ("unknown", None));
        assert_eq!(
            (claude.needs.len(), claude.why.as_deref()),
            (0, Some("didn't say its version in 30 s; from a Homebrew cask"))
        );
        let codex = &got["harness/codex"];
        assert_eq!(
            (codex.state.as_str(), codex.why.as_deref()),
            ("failing", Some("can't run ~/bin/codex: Permission denied; from a Homebrew cask"))
        );
    }

    /// Fake, but claude says the newer version once brew has upgraded it.
    struct Upgrades {
        fake: Fake,
        done: Mutex<bool>,
    }

    impl Runner for Upgrades {
        fn run(&self, argv: &[String], cwd: Option<&Path>, timeout: Duration) -> Result<Ran, RunError> {
            let r = self.fake.run(argv, cwd, timeout);
            if argv.get(1).is_some_and(|a| a == "upgrade") {
                *self.done.lock().unwrap() = true;
            } else if *self.done.lock().unwrap() && argv[0].ends_with("/claude") && argv[1..] == ["--version"] {
                return Ok(Ran { code: Some(0), stdout: "2.1.289 (Claude Code)\n".into(), ..Ran::default() });
            }
            r
        }
    }

    fn upgrades(tag: &str) -> (Arc<Upgrades>, Env) {
        let mut answers = SIGNED_IN.to_vec();
        answers.push(("brew upgrade --cask claude-code@latest", 0, "==> Upgrading claude-code@latest"));
        let runner = Arc::new(Upgrades { fake: Fake::new(&answers), done: Mutex::new(false) });
        let env = machine(tag, runner.clone());
        (runner, env)
    }

    #[test]
    fn updating_a_harness_uses_how_it_was_installed() {
        let (runner, env) = upgrades("update");
        let (msg, result) = fix(&env, "harness/claude", "update", &|| 0).unwrap();
        assert_eq!(msg, "claude 2.1.284 → 2.1.289 on studio");
        assert_eq!(result, Some(json!({"version": "2.1.289"})));
        // its version before and after, and no sign-in check
        assert_eq!(
            runner.fake.calls(),
            ["claude --version", "brew upgrade --cask claude-code@latest", "claude --version"]
        );
        assert!(fix(&env, "harness/claude", "restart", &|| 0).unwrap_err().contains("nothing running to restart"));
    }

    #[test]
    fn open_sessions_resume_on_an_updated_claude() {
        // resident sessions keep the Claude Code they started with: the open ones go, to resume on the new one
        let (_, env) = upgrades("renew");
        let renewed = Mutex::new(0);
        let renew = || {
            *renewed.lock().unwrap() += 1;
            2
        };
        let (msg, _) = fix(&env, "claude", "update", &renew).unwrap();
        assert_eq!(msg, "claude 2.1.284 → 2.1.289 on studio; 2 open sessions put away, to resume on it");
        let said = |n: usize| fix(&env, "claude", "restart", &move || n).unwrap().0;
        assert_eq!(said(1), "1 open session put away on studio: the next post resumes each");
        assert_eq!(
            fix(&env, "claude", "restart", &renew).unwrap().0,
            "2 open sessions put away on studio: the next post resumes each"
        );
        assert!(fix(&env, "codex", "restart", &renew).unwrap_err().contains("codex has nothing running to restart"));
        assert_eq!(*renewed.lock().unwrap(), 2, "only claude's sessions are put away");
    }

    #[test]
    fn an_update_that_installs_nothing_newer_or_fails() {
        // npm: to the newest the registry says; its package.json stays, so its version does too
        let mut answers = SIGNED_IN.to_vec();
        answers.push(("npm install -g @google/gemini-cli@0.62.0", 0, "changed 1 package"));
        answers.push(("brew upgrade --cask codex", 1, "Error: codex: no such cask\n"));
        let fake = Arc::new(Fake::new(&answers));
        let env = machine("npm", fake.clone());
        let (msg, result) = fix(&env, "gemini", "update", &|| 9).unwrap();
        assert_eq!((msg.as_str(), result), ("gemini stays at 0.3.2: nothing newer could be installed yet", None));
        assert_eq!(fake.calls(), ["npm install -g @google/gemini-cli@0.62.0"]);
        assert_eq!(
            fix(&env, "codex", "update", &|| 0).unwrap_err(),
            "`upgrade --cask` failed: Error: codex: no such cask"
        );
    }

    #[test]
    fn the_node_s_own_copy_is_updated_from_its_vendor_never_with_the_machine_s_npm() {
        // `pm add gemini` put it in the node's folder (harnesses.rs): the node updates it there with its own Node.js
        // (here with nowhere to download that from), never with npm on this machine
        let fake = Arc::new(Fake::new(&SIGNED_IN));
        let env = test_env("harnesses-ours", fake.clone(), &["npm"], latest());
        let prefix = crate::harnesses::dir_in(&env.home).join("gemini");
        let pkg = prefix.join("lib/node_modules/@google/gemini-cli");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("package.json"), r#"{"version": "0.3.2"}"#).unwrap();
        std::fs::write(pkg.join("index.js"), "").unwrap();
        std::fs::create_dir_all(prefix.join("bin")).unwrap();
        std::os::unix::fs::symlink(pkg.join("index.js"), prefix.join("bin/gemini")).unwrap();
        std::os::unix::fs::symlink(prefix.join("bin/gemini"), env.home.join("bin/gemini")).unwrap();
        let gemini = by_id(parts(&env)).remove("harness/gemini").unwrap();
        assert_eq!(
            gemini.why.as_deref(),
            Some("0.62.0 is out; from npm on the node's own Node.js, installed by the node")
        );
        assert_eq!(
            fix(&env, "gemini", "update", &|| 0).unwrap_err(),
            "Gemini CLI needs Node.js, which the node brings, and it couldn't on studio: this node has nowhere to \
             download Node.js from"
        );
        assert!(fake.calls().iter().all(|c| !c.starts_with("npm")), "{:?}", fake.calls());
    }

    #[test]
    fn some_updates_are_by_hand() {
        let fake = Arc::new(Fake::new(&[
            ("codex --version", 0, "codex-cli 0.150.0"),
            ("claude --version", 0, "2.1.284 (Claude Code)"),
            ("claude update", 0, "Already up to date"),
        ]));
        let mut env = test_env("harnesses-by-hand", fake.clone(), &[], latest());
        let codex = link(&env, "usr/local/codex", "codex");
        let err = fix(&env, "codex", "update", &|| 0).unwrap_err();
        assert_eq!(err, format!("update codex by hand on studio: it's installed at {}", real(&codex)));
        // a cask, but no brew to upgrade it with
        std::fs::remove_file(&codex).unwrap();
        link(&env, "opt/homebrew/Caskroom/codex/0.150.0/codex", "codex");
        assert!(fix(&env, "codex", "update", &|| 0)
            .unwrap_err()
            .starts_with("update codex by hand on studio: it's installed at"));
        // Claude's own installer updates it, and its newest is npm's
        env.claude = Some(link(&env, ".local/share/claude/versions/2.1.284", "claude"));
        assert_eq!(by_id(parts(&env))["harness/claude"].latest.as_deref(), Some("2.1.290"));
        assert_eq!(
            fix(&env, "claude", "update", &|| 0).unwrap().0,
            "claude stays at 2.1.284: nothing newer could be installed yet"
        );
        assert!(fake.calls().contains(&"claude update".to_string()));
    }

    #[test]
    fn only_harnesses_and_actions_it_knows() {
        let env = machine("unknown", Arc::new(Fake::new(&SIGNED_IN)));
        assert_eq!(
            fix(&env, "claude", "rm -rf /", &|| 0).unwrap_err(),
            "no action \"rm -rf /\": update, auth or restart"
        );
        assert_eq!(fix(&env, "harness/aider", "update", &|| 0).unwrap_err(), "studio has no part \"harness/aider\"");
    }
}
