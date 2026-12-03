//! Adding and removing extensions from the apps and `pointman add` (MB-351; the Python node's
//! `NodeExtensions.manage`): core sends `extension.install` or `extension.remove` and this machine's node does
//! it, with no allowlist (James, thread 649 [12181]). Core's package is fetched, checked and unpacked as
//! `pointman add` does (cli/extensions.rs), turned on in `extensions/enabled.json`, and started here: a version
//! already running goes on until the new one is. Removing stops it and turns it off. What this machine could add
//! (the heartbeat's `detected`) is reports.rs's.
//!
//! A coding harness (kind `harness`: claude, codex, gemini) is installed and removed here too, from its maker (harnesses.rs),
//! never from core's packages and with no allowlist; core hears at once.

use std::sync::Arc;

use serde_json::Value;
use tracing::{info, warn};

use super::host::Host;
use super::{Extensions, START_WAIT};
use crate::cli::extensions::{install_for_node, turn_off, when_it_runs};
use crate::jobparams;
use crate::jobs::Outcome;
use crate::proto::Command;
use crate::types::pointman::v1::{ExtensionInstallParams, ExtensionRemoveParams};

/// The apps' kinds for adding an extension to this machine and taking it off.
pub const KINDS: &[&str] = &["extension.install", "extension.remove"];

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

    fn harness_search(&self) -> crate::harnesses::Search {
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
}
