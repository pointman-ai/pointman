//! Adding and removing extensions from the apps (MB-351; the Python node's `NodeExtensions.manage`): an
//! owner asks core (`extension.install`, `extension.remove`) and this machine's node does it, if its own
//! allowlist names the extension. Core's package is fetched, checked and unpacked as `pointman add` does
//! (cli/extensions.rs), turned on in `extensions/enabled.json`, and started here: a version already running
//! goes on until the new one is. Removing stops it and turns it off. Also what this machine could add, for
//! the heartbeat's `detected` (the apps' "could add").

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tracing::{info, warn};

use super::host::Host;
use super::{strings, Extensions, START_WAIT};
use crate::cli::extensions::{detect_table, install_for_node, turn_off, when_it_runs};
use crate::jobs::Outcome;
use crate::proto::Command;

/// The apps' kinds for adding an extension to this machine and taking it off.
pub const KINDS: &[&str] = &["extension.install", "extension.remove"];

/// How often core's detect paths are asked for (once an hour, as the Python node), and again after a try
/// that didn't get them.
const DETECT_EVERY: Duration = Duration::from_secs(3600);
const DETECT_RETRY: Duration = Duration::from_secs(60);

impl Extensions {
    /// Core's URL and the node's token, for core's packages: their bytes come over HTTPS, never the stream.
    pub fn set_core(&self, server: String, token: String) {
        *self.core.lock().unwrap() = Some((server, token));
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
        let id = cmd.params.get("id").and_then(Value::as_str).unwrap_or("");
        let out = if cmd.kind == "extension.remove" {
            self.remove(id).await
        } else {
            self.install(id, cmd.params.get("want").and_then(Value::as_str)).await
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
        // the node has the last word: whatever core or an owner's token asks, nothing is fetched or run
        // unless this machine's own allowlist names it
        if !self.allowed().iter().any(|e| e == id) {
            return Err(format!(
                "not allowed on this machine: add {id} to extensions in {}",
                self.opts.allow_file.display()
            ));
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
        let base = dest.parent().unwrap_or(&dest);
        let note = if base.join("extension.toml").exists() {
            format!(" (a development copy at {} is used instead)", base.display())
        } else {
            String::new()
        };
        info!("{name} {version} installed from core in {}", dest.display());
        if id == "resolve" || got.mcp.is_some() || got.behavior.is_some() {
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

    /// Extensions this machine could run, by their manifests' detect paths (core's catalogue, asked for
    /// once an hour), that its allowlist lets core install: what the apps offer to add (the heartbeat's
    /// `detected`). Never waits on core.
    pub fn detected(&self) -> Vec<String> {
        let table = self.detect.lock().unwrap().1.clone();
        let ok = self.allowed();
        let mut out: Vec<String> = table
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, d)| {
                ok.contains(id) && strings(d.get(std::env::consts::OS)).iter().any(|p| Path::new(p).exists())
            })
            .map(|(id, _)| id.clone())
            .collect();
        out.sort();
        out
    }

    /// Keeps core's detect paths, for [`Extensions::detected`].
    pub(super) fn watch_detect(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                me.refresh_detect().await;
                tokio::time::sleep(DETECT_RETRY).await;
            }
        });
    }

    /// Asks core for its detect paths when they're an hour old (a minute, after a try that failed).
    pub(super) async fn refresh_detect(&self) {
        let due = match self.detect.lock().unwrap().0 {
            None => true,
            Some((at, ok)) => at.elapsed() >= if ok { DETECT_EVERY } else { DETECT_RETRY },
        };
        let Some((server, token)) = self.core.lock().unwrap().clone().filter(|_| due) else { return };
        let got = tokio::task::spawn_blocking(move || detect_table(&server, &token)).await;
        let mut detect = self.detect.lock().unwrap();
        match got {
            Ok(Ok(table)) if table.is_object() => *detect = (Some((Instant::now(), true)), table),
            Ok(Ok(_)) => detect.0 = Some((Instant::now(), false)),
            Ok(Err(e)) => {
                info!("core's detect paths: {e:#}");
                detect.0 = Some((Instant::now(), false));
            }
            Err(_) => detect.0 = Some((Instant::now(), false)),
        }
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
