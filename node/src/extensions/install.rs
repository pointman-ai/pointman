//! Adding and removing extensions from the apps and `pointman add` (MB-351; the Python node's
//! `NodeExtensions.manage`): core sends `extension.install` or `extension.remove` and this machine's node does
//! it, with no allowlist (James, thread 649 [12181]). Core's package is fetched, checked and unpacked as
//! `pointman add` does (cli/extensions.rs), turned on in `extensions/enabled.json`, and started here: a version
//! already running goes on until the new one is. Removing stops it and turns it off. What this machine could add
//! (the heartbeat's `detected`) is reports.rs's.
//!
//! A coding harness (kind `harness`: claude, codex, gemini) is installed and removed here too, from its maker (harnesses.rs),
//! never from core's packages and with no allowlist; core hears at once. Its own `[[commands]]` (`/claude update`) run
//! here too, as `harness.command` (AGC-99): it has no process of its own.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tracing::{info, warn};

use super::host::Host;
use super::{Extensions, START_WAIT};
use crate::cli::extensions::{install_for_node, turn_off, when_it_runs};
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::types::pointman::v1::{
    ExtensionInstallParams, ExtensionRemoveParams, HarnessCommandParams, HarnessCommandResult,
};

/// The apps' kinds for adding an extension to this machine and taking it off.
pub const KINDS: &[&str] = &["extension.install", "extension.remove"];

/// One of a harness's own `[[commands]]`: its program run here with the command's `args` ([`harness_command`]).
pub const HARNESS_COMMAND: &str = "harness.command";

/// How long a harness's command may take (`claude update` downloads a build), and how much of what it printed the
/// answer keeps: its end.
const HARNESS_COMMAND_WAIT: Duration = Duration::from_secs(600);
const HARNESS_OUTPUT: usize = 4000;
/// How long a sign-in by a device code may wait for the person: Codex's code lasts 15 min.
const DEVICE_WAIT: Duration = Duration::from_secs(16 * 60);

/// A harness's command (AGC-99): its program here, as a wake finds it, run with the words its manifest gives (core's
/// job carries them), never through a shell. What it printed is the answer; an exit with an error fails the job with
/// it. Only a harness this node knows: any other name isn't a program to look for. Its sign-in by a device code
/// ([`device_sign_in`]) says what it prints as it goes (`said`).
pub async fn harness_command(
    search: &crate::harnesses::Search,
    params: &Value,
    machine: &str,
    said: impl Fn(String),
) -> Outcome {
    let failed = |message: String| Outcome { status: "failed", message, result: None };
    let p = match jobparams::params::<HarnessCommandParams>(params) {
        Ok(p) => p,
        Err(e) => return failed(e),
    };
    let id = p.harness.id.as_str();
    let Some(program) = crate::harnesses::named(id).and_then(|_| search.find(id)) else {
        return failed(format!(
            "{} isn't installed on {machine}: {}",
            crate::harnesses::label(id),
            crate::harnesses::add_hint(id, machine)
        ));
    };
    let sign_in = crate::harnessspec::named(id).map(|s| s.sign_in());
    if let Some(s) =
        sign_in.filter(|s| s.device.is_some_and(|d| d.iter().copied().eq(p.args.iter().map(String::as_str))))
    {
        return device_sign_in(&program, s, search, id, machine, said).await;
    }
    let line = format!("{id} {}", p.args.join(" "));
    let run = tokio::process::Command::new(&program).args(&p.args).stdin(Stdio::null()).kill_on_drop(true).output();
    let out = match tokio::time::timeout(HARNESS_COMMAND_WAIT, run).await {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return failed(format!("`{line}`: {e}")),
        Err(_) => return failed(format!("`{line}` took over {} min: stopped", HARNESS_COMMAND_WAIT.as_secs() / 60)),
    };
    let printed: Vec<String> = [&out.stdout, &out.stderr]
        .into_iter()
        .map(|b| String::from_utf8_lossy(b).trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    let printed = printed.join("\n");
    let end: String = printed.chars().skip(printed.chars().count().saturating_sub(HARNESS_OUTPUT)).collect();
    if !out.status.success() {
        return failed(if end.is_empty() { format!("`{line}` ended with {}", out.status) } else { end });
    }
    let text = if end.is_empty() { format!("`{line}` printed nothing") } else { format!("```\n{end}\n```") };
    Outcome {
        status: "done",
        message: format!("`{line}` done"),
        result: Some(jobparams::value(&HarnessCommandResult { text, ..Default::default() })),
    }
}

/// A harness's sign-in by a device code (AGC-104: `/codex add` runs `codex login --device-auth` here, no terminal):
/// what it prints, its link and one-time code, is `said` while it waits for the person (the job's message, which the
/// command's post shows). Once it ends, the answer is whether it's signed in, as its `check` says.
async fn device_sign_in(
    program: &std::path::Path,
    s: crate::harnessspec::SignIn,
    search: &crate::harnesses::Search,
    id: &str,
    machine: &str,
    said: impl Fn(String),
) -> Outcome {
    use tokio::io::AsyncReadExt;
    let failed = |message: String| Outcome { status: "failed", message, result: None };
    let args = s.device.unwrap_or_default();
    let (label, line) = (crate::harnesses::label(id), format!("{id} {}", args.join(" ")));
    let mut spawned = tokio::process::Command::new(program);
    spawned.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = match spawned.spawn() {
        Ok(child) => child,
        Err(e) => return failed(format!("`{line}`: {e}")),
    };
    let (mut out, mut err) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let (mut printed, mut errors) = (Vec::new(), Vec::new());
    let run = async {
        let read = async {
            let mut buf = [0u8; 4096];
            while let Ok(n @ 1..) = out.read(&mut buf).await {
                printed.extend_from_slice(&buf[..n]);
                said(plain(&printed));
            }
        };
        let _ = tokio::join!(read, err.read_to_end(&mut errors));
        child.wait().await
    };
    let ran = match tokio::time::timeout(DEVICE_WAIT, run).await {
        Ok(Ok(ran)) => ran,
        Ok(Err(e)) => return failed(format!("`{line}`: {e}")),
        Err(_) => return failed(format!("`{line}` took over {} min: stopped", DEVICE_WAIT.as_secs() / 60)),
    };
    let (bin, home) = (program.to_path_buf(), search.home.clone());
    let signed_in = tokio::task::spawn_blocking(move || s.signed_in(&bin, &home)).await.ok().flatten();
    let why = || match plain(&errors) {
        e if e.is_empty() => format!("`{line}` ended with {ran}"),
        e => e,
    };
    let text = match signed_in {
        Some(true) => format!("{label} is signed in on {machine}"),
        None if ran.success() => format!("{label}'s sign-in finished on {machine}"),
        _ => {
            return failed(format!("{label} isn't signed in on {machine}: {}. /{id} add {machine} tries again", why()))
        }
    };
    let result = HarnessCommandResult { text: text.clone(), ..Default::default() };
    Outcome { status: "done", message: text, result: Some(jobparams::value(&result)) }
}

/// What a program printed, as a post's words: no colours, each line trimmed.
fn plain(printed: &[u8]) -> String {
    let ansi = regex::Regex::new("\x1b\\[[0-9;]*[A-Za-z]").expect("a regex");
    let text = ansi.replace_all(&String::from_utf8_lossy(printed), "").into_owned();
    text.lines().map(str::trim).collect::<Vec<_>>().join("\n").trim().to_string()
}

/// What one of [`KINDS`] is given, read through its message: the extension (or harness), and for an install the
/// range to keep it to.
fn manage_params(kind: &str, params: &Value) -> Result<(String, Option<String>), String> {
    if kind == "extension.remove" {
        jobparams::params::<ExtensionRemoveParams>(params).map(|p| (p.extension.id.clone(), None))
    } else {
        jobparams::params::<ExtensionInstallParams>(params).map(|p| (p.extension.id.clone(), p.want))
    }
}

impl Extensions {
    /// Core's URL and the node's token, for core's packages: their bytes come over HTTPS, never the stream.
    pub fn set_core(&self, server: String, token: String) {
        *self.core.lock().unwrap() = Some((server, token));
    }

    /// Where harnesses are looked for, as the node reports them (the claude it was given, if any).
    pub fn set_harnesses(&self, search: crate::harnesses::Search) {
        *self.harnesses.lock().unwrap() = Some(search);
    }

    pub(super) fn harness_search(&self) -> crate::harnesses::Search {
        self.harnesses.lock().unwrap().clone().unwrap_or_else(|| crate::harnesses::Search::here(None))
    }

    /// A harness's install or removal (harnesses.rs), off the runtime's threads; then core hears what's here, and
    /// node health reports again. What to say.
    async fn harness_job(&self, id: &str, remove: bool, want: Option<&str>) -> Result<String, String> {
        if want.is_some_and(|w| !w.is_empty()) {
            return Err(format!("a harness is installed at its newest: `pm add {id}`, with no version"));
        }
        let (search, id_, machine) = (self.harness_search(), id.to_string(), self.opts.machine.clone());
        let s = search.clone();
        let out = tokio::task::spawn_blocking(move || {
            if remove {
                crate::harnesses::remove(&s, &id_, &machine)
            } else {
                crate::harnesses::install(&s, &id_, &machine)
            }
        })
        .await
        .unwrap_or_else(|e| Err(format!("{id}: {e}")));
        if crate::harnesses::refresh(&self.stream, &search).await {
            self.changed.notify_one();
        }
        out
    }

    /// [`harness_command`] with where this node looks for harnesses. What a sign-in by a device code prints goes to core as the job's message, in order, as it comes (AGC-104).
    pub(super) async fn harness_command(&self, cmd: &Command) -> Outcome {
        if let Some(makes) = jobparams::params::<HarnessCommandParams>(&cmd.params).ok().and_then(|p| p.makes) {
            return self.harness_makes(cmd, &makes).await;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let (stream, path) = (self.stream.clone(), format!("/v1/node/requests/{}", cmd.id));
        let reporter = tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                let body =
                    serde_json::value::to_raw_value(&serde_json::json!({ "message": message })).expect("encodes");
                let (query, headers) = (Default::default(), Default::default());
                if let Err(e) = stream.call("PATCH", &path, &query, &headers, Some(&body)).await {
                    warn!("PATCH {path}: {e:?}");
                }
            }
        });
        let said = move |message: String| drop(tx.send(message));
        let out = harness_command(&self.harness_search(), &cmd.params, &self.opts.machine, said).await;
        let _ = reporter.await;
        out
    }

    /// Whether this node takes the apps' adds and removes: beside the Python node, only once agent.toml's
    /// `moved` has "extensions" (daemon.py takes them until then), as [`Extensions::wanted`] runs them.
    pub fn manages(&self) -> bool {
        match self.agent_toml().get("moved").and_then(|m| m.as_array()) {
            None => true,
            Some(moved) => moved.iter().any(|m| m.as_str() == Some("extensions")),
        }
    }

    /// One of [`KINDS`], reported as the Python node's are.
    pub(super) async fn manage(self: &Arc<Self>, cmd: &Command) -> Outcome {
        let (id, want) = match manage_params(&cmd.kind, &cmd.params) {
            Ok(p) => p,
            Err(message) => {
                warn!("{} failed: {message}", cmd.kind);
                return Outcome { status: "failed", message, result: None };
            }
        };
        let (id, want) = (id.as_str(), want.as_deref());
        let remove = cmd.kind == "extension.remove";
        // a harness an extension adds goes through install(), which fetches core's newest package and then its
        // program: by harness_job alone, its manifest would stay the version first installed (AGC-86)
        let out = if crate::harnesses::built_in(id) || (remove && crate::harnesses::named(id).is_some()) {
            self.harness_job(id, remove, want).await
        } else if remove {
            self.remove(id).await
        } else {
            self.install(id, want).await
        };
        match out {
            Ok(message) => Outcome { status: "done", message, result: None },
            Err(message) => {
                warn!("{} {id} failed: {message}", cmd.kind);
                Outcome { status: "failed", message, result: None }
            }
        }
    }

    /// The apps' install: core's package, the newest within `want` (which this node keeps to from then
    /// on; None: the range it kept to before), fetched, checked, unpacked, turned on and started. A version
    /// already running goes on until the new one is running, and stays if it doesn't start. What to say.
    pub async fn install(self: &Arc<Self>, id: &str, want: Option<&str>) -> Result<String, String> {
        if !crate::behaviors::valid_id(id) {
            return Err(format!("no extension '{id}'"));
        }
        let Some((server, token)) = self.core.lock().unwrap().clone() else {
            return Err("this node can't fetch packages from core".into());
        };
        // follow() waits its turn: it would start the new version itself
        let _moving = self.moving.lock().await;
        let (dir, state) = (self.opts.extensions_dir.clone(), self.opts.state_dir.clone());
        let (ext, want) = (id.to_string(), want.map(str::to_string));
        let fetched =
            tokio::task::spawn_blocking(move || install_for_node(&server, &token, &ext, want.as_deref(), &dir, &state))
                .await;
        let (got, dest) = match fetched {
            Ok(Ok(got)) => got,
            Ok(Err(e)) => return Err(format!("{e:#}")),
            Err(e) => return Err(format!("installing {id} stopped: {e}")),
        };
        let name = if got.extension.name.is_empty() { id } else { got.extension.name.as_str() };
        let (version, machine) = (got.version(), &self.opts.machine);
        if crate::harnessmanifest::is_harness(&dest) {
            crate::harnessmanifest::forget();
            // a harness that isn't built in (AGC-76): its manifest is in, so it's known here; now its program, from its maker
            let program = self.harness_job(id, false, None).await?;
            return Ok(format!("{name} {version} installed on {machine}; {program}"));
        }
        let base = dest.parent().unwrap_or(&dest);
        let note = if base.join("extension.toml").exists() {
            format!(" (a development copy at {} is used instead)", base.display())
        } else {
            String::new()
        };
        info!("{name} {version} installed from core in {}", dest.display());
        if id == "resolve" || got.mcp.is_some() || got.guidance_only() || got.configuration() || got.agent.is_some() {
            return Ok(format!("{name} {version} installed on {machine}{note}; {}", when_it_runs(&got, false)));
        }
        if !self.wanted().iter().any(|e| e == id) {
            // agent.toml's `moved` leaves it to the Python node, from the same folder
            return Ok(format!("{name} {version} installed on {machine}{note}; the Python node runs it"));
        }
        let new = self.root_for(id).and_then(|root| {
            self.tried.lock().unwrap().insert(id.to_string(), root.clone());
            self.make(id, &root)
        });
        let Some(new) = new else { return Err(format!("{name} installed but can't start; see the node's log")) };
        let old = self.hosts.lock().unwrap().get(id).cloned();
        new.start();
        match old {
            None => {
                self.hosts.lock().unwrap().insert(id.to_string(), new.clone());
                if !new.wait_ready(START_WAIT).await {
                    let why = new.error().unwrap_or_else(|| "no answer".into());
                    return Err(format!("{name} installed but didn't start: {why}"));
                }
            }
            Some(old) => {
                // a job cancelled while it starts mustn't leave it running beside the old one
                let mut beside = StopUnlessKept(Some(new.clone()));
                if new.started(START_WAIT).await {
                    self.hosts.lock().unwrap().insert(id.to_string(), new.clone());
                    beside.0 = None;
                    old.stop();
                } else {
                    let why = new.error().unwrap_or_else(|| format!("no answer in {} s", START_WAIT.as_secs()));
                    let (was, version) = (old.manifest.version(), new.manifest.version());
                    new.stop();
                    self.mark_failed(id, version, &why);
                    warn!("extension {id} {version} didn't start ({why}): {was} goes on");
                    return Err(format!("{name} {version} installed but didn't start ({why}); {was} goes on"));
                }
            }
        }
        self.offer();
        Ok(format!("{name} {version} is running on {machine}{note}"))
    }

    /// The apps' remove: stopped, and turned off here (extensions/enabled.json), so it doesn't start again
    /// until it's installed again. Its files stay.
    pub async fn remove(self: &Arc<Self>, id: &str) -> Result<String, String> {
        if !crate::behaviors::valid_id(id) {
            return Err(format!("no extension '{id}'"));
        }
        let _moving = self.moving.lock().await;
        let host = self.hosts.lock().unwrap().remove(id);
        if let Some(host) = host {
            host.stop();
        }
        self.tried.lock().unwrap().remove(id); // stopped, not broken: turned on again, it starts again
        turn_off(&self.opts.state_dir, id).map_err(|e| format!("{e:#}"))?;
        self.offer();
        Ok(format!("{id} is off on {}", self.opts.machine))
    }
}

/// Stops a new version started beside the running one when it's dropped still holding it.
struct StopUnlessKept(Option<Arc<Host>>);

impl Drop for StopUnlessKept {
    fn drop(&mut self) {
        if let Some(host) = self.0.take() {
            host.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_fixtures_jobs() {
        let install = manage_params("extension.install", &crate::jobs::fixture_params("extension.install")).unwrap();
        assert_eq!(install, ("elevenlabs".to_string(), Some(String::new())), "\"\": the newest");
        let remove = manage_params("extension.remove", &crate::jobs::fixture_params("extension.remove")).unwrap();
        assert_eq!(remove, ("elevenlabs".to_string(), None));
        // no want: the range it kept to before
        let rota = crate::jobs::wire("extension.install", &json!({"id": "rota", "want": null}));
        assert_eq!(manage_params("extension.install", &rota).unwrap().1, None);
        let e = manage_params("extension.install", &json!({"extension": {"id": ["rota"]}})).unwrap_err();
        assert!(e.starts_with("ExtensionInstallParams: "), "{e}");
    }

    /// AGC-99: `/codex version` runs codex here with its manifest's args; what it printed is the answer, an error's
    /// output the failure; a name that isn't a harness is never looked for as a program.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_harness_command_runs_its_program_with_its_args() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("mbn-harness-command-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let codex = dir.join("codex");
        std::fs::write(
            &codex,
            "#!/bin/sh\necho \"codex-cli 0.9.0 ($*)\"\n[ \"$1\" = bad ] && echo nope >&2 && exit 3\nexit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::copy(&codex, dir.join("sh")).unwrap();
        let search = crate::harnesses::Search::only(dir.clone(), None);
        let job = |id: &str, args: &[&str]| {
            crate::jobs::wire(HARNESS_COMMAND, &json!({"harness": id, "command": format!("{id}.x"), "args": args}))
        };
        let fixture = crate::jobs::fixture_params(HARNESS_COMMAND);
        assert_eq!(jobparams::params::<HarnessCommandParams>(&fixture).unwrap().args, ["update"]);
        let out = harness_command(&search, &job("codex", &["--version"]), "studio", |_| {}).await;
        assert_eq!((out.status, out.result), ("done", Some(json!({"text": "```\ncodex-cli 0.9.0 (--version)\n```"}))));
        let out = harness_command(&search, &job("codex", &["bad"]), "studio", |_| {}).await;
        assert_eq!((out.status, out.message.as_str()), ("failed", "codex-cli 0.9.0 (bad)\nnope"));
        let out = harness_command(&search, &job("sh", &["-c", "id"]), "studio", |_| {}).await;
        assert_eq!(out.status, "failed", "sh isn't a harness: {}", out.message);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// AGC-104: `/codex add` runs `codex login --device-auth`: its link and code are said as it prints them, without
    /// colours, and its answer is whether `codex login status` says it's signed in once it ends.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_device_sign_in_says_its_link_and_code_then_whether_it_signed_in() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("mbn-device-sign-in-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let codex = dir.join("codex");
        let script = "#!/bin/sh\ncase \"$*\" in\n\"login --device-auth\") printf '1. Open\\n   \\033[94mhttps://auth.example/device\\033[0m\\n   ABCD-1234\\n'\n  [ -f \"$0.expire\" ] && echo 'device code expired' >&2 && exit 1\n  touch \"$0.in\";;\n\"login status\") [ -f \"$0.in\" ];;\nesac\n";
        std::fs::write(&codex, script).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let search = crate::harnesses::Search::only(dir.clone(), None);
        let job = crate::jobs::wire(
            HARNESS_COMMAND,
            &json!({"harness": "codex", "command": "codex.add", "args": ["login", "--device-auth"]}),
        );
        let said = std::sync::Mutex::new(Vec::new());
        let out = harness_command(&search, &job, "studio", |m| said.lock().unwrap().push(m)).await;
        assert_eq!(said.lock().unwrap().last().unwrap(), "1. Open\nhttps://auth.example/device\nABCD-1234");
        assert_eq!((out.status, out.result), ("done", Some(json!({"text": "Codex CLI is signed in on studio"}))));
        std::fs::remove_file(dir.join("codex.in")).unwrap();
        std::fs::write(dir.join("codex.expire"), "").unwrap();
        let out = harness_command(&search, &job, "studio", |_| {}).await;
        assert_eq!(
            (out.status, out.message.as_str()),
            ("failed", "Codex CLI isn't signed in on studio: device code expired. /codex add studio tries again")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
