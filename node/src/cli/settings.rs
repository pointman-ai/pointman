//! `pointman config edit | set | unset` (MB-366, epic MB-364; James, thread 4841 [5626]): `edit` opens your app
//! settings, which core keeps and every app follows, as `~/.config/pointman/app.toml`, the copy kept in step
//! (appconfig.rs), and sends what you change; with `--on <device|group>` (thread 7945; config.md, "Per device and per
//! group"), that layer's file (app.<on>.toml). One key at a time, they're `pointman config get|update`, the commands
//! from the .proto files (typed.rs).
//!
//! `set` and `unset` are for this machine's own settings, which core doesn't keep: `node.extensions.<id>.<key>`, each
//! extension's settings, in `~/.config/pointman/extensions/<id>/config.toml` (MB-383, extensions/settings.rs), checked
//! against its schema and written here, and the node starts the extension again when its file changes (`edit`
//! opens one); and `node.keep_awake`, in `~/.config/pointman/node.toml` (MB-577, awake.rs), which the node looks at
//! every 2 s.

use std::future::Future;
use std::process::Command;

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Map, Value};

use super::api::Core;
use super::typed;
use crate::appconfig::{self, Layers, Put, Store, Synced};
use crate::config;
use crate::extensions::settings as ext;

#[derive(Args)]
#[command(after_help = "Your app settings follow you to every device: `pointman config get` shows them and \
                        `pointman config update` changes them; ~/.config/pointman/app.toml is a copy you can edit, \
                        and app.<on>.toml each group's and device's (--on). node.keep_awake is this machine's, in \
                        ~/.config/pointman/node.toml, and node.extensions.<id>.<key> too, in \
                        ~/.config/pointman/extensions/<id>/config.toml: set and unset change those.")]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub cmd: ConfigCmd,
}

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Open app.toml (with --on, app.<on>.toml) in $VISUAL or $EDITOR, and send what you change when you close
    /// it; or an extension's file here (node.extensions.<id>), checked when you close it
    Edit {
        key: Option<String>,
        /// An app token of yours (default $POINTMAN_TOKEN; else this machine's own, as the person who approved it)
        #[arg(long)]
        token: Option<String>,
        /// A group's or a device's settings (app.<on>.toml): mobile, desktop, a group of yours (app.toml's [groups])
        /// or a device's name (as in pane addresses); left out, every device's (app.toml)
        #[arg(long, value_name = "DEVICE|GROUP")]
        on: Option<String>,
    },
    /// Set one of this machine's settings, checked: node.keep_awake, or an extension's (node.extensions.<id>.<key>)
    Set { key: String, value: String },
    /// Put one of this machine's settings back to its default
    Unset { key: String },
}

/// Core's settings for you: ConfigService's calls with an app token of yours, else `/v1/node/config` with this
/// machine's own token, as the person who approved its key (the same person the node keeps app.toml for).
struct Me {
    core: Core,
    /// An app token's: GetConfig and UpdateConfig, not /v1/node/config.
    typed: bool,
}

const NODE_CONFIG: &str = "/v1/node/config";

impl Store for Me {
    async fn get(&self, query: Option<(&str, &str)>) -> Result<Value, String> {
        if self.typed {
            let req = match query {
                Some(("layers", _)) => json!({"layers": true}),
                Some((k, v)) => json!({k: v}),
                None => json!({}),
            };
            let out = typed::call(&self.core, "ConfigService.GetConfig", req).map_err(|e| format!("{e:#}"))?;
            return Ok(as_node(&out["config"]));
        }
        let path = match query {
            Some((k, v)) => format!("{NODE_CONFIG}?{k}={v}"),
            None => NODE_CONFIG.to_string(),
        };
        self.core.get(&path).map_err(|e| format!("{e:#}"))
    }

    async fn put(&self, version: i64, values: &Map<String, Value>, on: Option<&str>) -> Result<Put, String> {
        let mut body = json!({"version": version, "values": values});
        if let Some(on) = on {
            body["on"] = json!(on);
        }
        let sent = match self.typed {
            true => typed::send(&self.core, "ConfigService.UpdateConfig", body),
            false => self.core.request("PUT", NODE_CONFIG, Some(&body), &[]),
        };
        let (status, v) = sent.map_err(|e| format!("{e:#}"))?;
        let said = || v["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("core answered {status}"));
        match status {
            200..=299 => Ok(Put::Done),
            409 => Ok(Put::Stale(match v.get("current").filter(|c| c.is_object()) {
                Some(c) if self.typed => as_node(c),
                Some(c) => c.clone(),
                None => self.get(None).await?,
            })),
            400 => Ok(Put::Refused(said())),
            _ => Err(said()),
        }
    }
}

/// A Config (ConfigService's) as /v1/node/config gives it, which is what appconfig reads: a device's kind without
/// its prefix (KIND_MOBILE: mobile), and what standard JSON leaves out (a 0, an empty list or map) put back.
fn as_node(config: &Value) -> Value {
    let or = |k: &str, none: Value| config.get(k).filter(|v| !v.is_null()).cloned().unwrap_or(none);
    let devices: Vec<Value> = config["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            let kind = d["kind"].as_str().unwrap_or_default().trim_start_matches("KIND_").to_lowercase();
            json!({"name": d["name"], "kind": kind})
        })
        .collect();
    json!({"version": config["version"].as_i64().unwrap_or(0), "values": or("values", json!({})),
           "groups": or("groups", json!([])), "layers": or("layers", json!([])), "devices": devices})
}

/// Runs one of [`Store`]'s calls here, where nothing else is waiting (`Me`'s calls block).
fn block<T>(f: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread().build().expect("a runtime for the call").block_on(f)
}

/// An app token given (`--token`, `$POINTMAN_TOKEN`) is yours; with none, this machine's own (agent.toml's
/// `token`). agent.toml's projects_token reaches only the project files, so it isn't used.
fn connect(token: Option<&str>) -> Result<Me> {
    let board = super::board()?;
    let given = token
        .map(str::to_string)
        .filter(|t| !t.is_empty())
        .or_else(|| config::env("TOKEN").map(|v| v.to_string_lossy().into_owned()).filter(|t| !t.is_empty()));
    Ok(match given {
        Some(t) => Me { core: Core::new(&board.server, &t)?, typed: true },
        None => Me { core: board.core(None)?, typed: false },
    })
}

fn state_dir() -> std::path::PathBuf {
    config::default_socket().parent().map(std::path::PathBuf::from).unwrap_or_else(config::home)
}

/// `--on`'s flag for a file's layer (app.mobile.toml: ` --on mobile`; app.toml: none).
fn flag(file: &str) -> String {
    file.strip_prefix("app.").and_then(|f| f.strip_suffix(".toml")).map(|on| format!(" --on {on}")).unwrap_or_default()
}

/// Brings every file in step (app.toml and each group's and device's): with `send`, what you changed in them
/// goes to core first. What it did is said on stderr.
fn sync(me: &Me, send: bool) -> Result<(Layers, Synced)> {
    let dir = appconfig::folder();
    let (layers, did) = block(appconfig::sync(me, &dir, &state_dir(), send)).map_err(anyhow::Error::msg)?;
    for (file, sent) in &did.sent {
        for (k, v) in sent {
            let shown = match v {
                Value::Null if file == "app.toml" => "back to its default".to_string(),
                Value::Null => "back to what's under it".to_string(),
                _ => appconfig::toml_value(v),
            };
            eprintln!("sent from {}: {k} = {shown}", dir.join(file).display());
        }
    }
    for file in &did.kept {
        let path = dir.join(file);
        eprintln!("{} has changes not sent yet: `pointman config edit{}` sends them", path.display(), flag(file));
    }
    for (_, why) in &did.refused {
        eprintln!("{why}: not sent, so it's as you saved it");
    }
    Ok((layers, did))
}

/// `--on`'s name, if it's a group or a device of yours.
fn known(layers: &Layers, on: &str) -> Result<()> {
    if !layers.known(on) {
        bail!(
            "there's no group or device called {on} (yours: {}); a group of your own is named in app.toml's [groups]",
            layers.names()
        );
    }
    Ok(())
}

pub fn run(a: ConfigArgs) -> Result<()> {
    let key = match &a.cmd {
        ConfigCmd::Edit { key, .. } => key.as_deref(),
        ConfigCmd::Set { key, .. } | ConfigCmd::Unset { key } => Some(key.as_str()),
    };
    // `node` is this machine's settings: node.toml's (node.keep_awake) and its extensions' (node.extensions)
    let whole = key.is_some_and(|k| k.trim().trim_end_matches('.') == "node");
    if whole || key.is_some_and(|k| k.trim() == keep_awake()) {
        return node_toml(&a.cmd, key.map(str::trim).filter(|_| !whole));
    }
    if let Some((id, k)) = key.and_then(ext::split) {
        return local(&a.cmd, id, k);
    }
    match a.cmd {
        ConfigCmd::Edit { key: None, token, on } => {
            let on = on.as_deref().map(str::trim).filter(|o| !o.is_empty());
            edit(&connect(token.as_deref())?, on)
        }
        ConfigCmd::Edit { key: Some(k), .. } => {
            bail!("edit takes node.extensions.<id> (this machine's), or nothing for your app settings, not {k}")
        }
        ConfigCmd::Set { key, .. } | ConfigCmd::Unset { key } => bail!(
            "{key} isn't one of this machine's settings: set and unset take {} and node.extensions.<id>.<key>. Your \
             app settings are core's: `pointman config update` changes them, `pointman config get` shows them",
            keep_awake()
        ),
    }
}

/// node.toml's one key (awake.rs): this machine's own, read and written here.
fn keep_awake() -> String {
    format!("node.{}", crate::awake::KEY)
}

/// `node.keep_awake` (or `node`, every one of this machine's settings): node.toml, read and written here.
fn node_toml(cmd: &ConfigCmd, key: Option<&str>) -> Result<()> {
    let file = crate::awake::path();
    match (cmd, key) {
        (ConfigCmd::Set { value, .. }, Some(k)) => {
            let on = match value.trim().to_ascii_lowercase().as_str() {
                "true" | "on" | "yes" | "1" => true,
                "false" | "off" | "no" | "0" => false,
                _ => bail!("{k} takes true or false, not {value:?}"),
            };
            crate::awake::write(&file, Some(on)).map_err(anyhow::Error::msg)?;
            println!("{k} = {on}");
            if on && !cfg!(target_os = "macos") {
                eprintln!("(only a Mac's node keeps its machine awake: on this one it does nothing)");
            }
        }
        (ConfigCmd::Unset { .. }, Some(k)) => {
            crate::awake::write(&file, None).map_err(anyhow::Error::msg)?;
            println!("{k} = false (the default)");
        }
        (ConfigCmd::Edit { .. }, Some(k)) => {
            bail!(
                "edit takes node.extensions.<id>; {k} is a line in {}: `pointman config set {k} true`",
                file.display()
            )
        }
        // `set node …`: as before, an extension's setting is what's missing
        (_, None) => return local(cmd, "", None),
    }
    Ok(())
}

/// `node.extensions.<id>[.<key>]`: this machine's file for the extension, read and written here.
fn local(cmd: &ConfigCmd, id: &str, key: Option<&str>) -> Result<()> {
    let root = ext::default_root();
    if id.is_empty() {
        bail!("which extension: node.extensions.<id>.<key>");
    }
    let m = super::extensions::installed_manifest(id)
        .map_err(|e| anyhow!("{e:#}: node.extensions.{id}.* are the settings of an extension installed here"))?;
    let full = |k: &str| format!("{}{id}.{k}", ext::SCOPE);
    let props = ext::properties(&m);
    // a key the file still sets that this version hasn't (an older one's, MB-539): unset takes it out all
    // the same; set still needs the schema
    if let (ConfigCmd::Unset { .. }, Some(k)) = (cmd, key) {
        if !props.iter().any(|(p, _)| p == k) && ext::values(&root, id).is_ok_and(|now| now.contains_key(k)) {
            ext::set(&root, &m, k, None).map_err(anyhow::Error::msg)?;
            println!("{} taken out: {id} {} has no such setting", full(k), m.version());
            return Ok(());
        }
    }
    // the key's schema, when one is named
    let prop = match key {
        Some(k) => Some(props.iter().find(|(p, _)| p == k).map(|(_, s)| s).ok_or_else(|| {
            let all: Vec<&str> = props.iter().map(|(p, _)| p.as_str()).collect();
            match all.as_slice() {
                [] => anyhow!("{} has no settings", m.id()),
                _ => anyhow!("no setting {}{id}.{k}: {id}'s are {}", ext::SCOPE, all.join(", ")),
            }
        })?),
        None => None,
    };
    match (cmd, key, prop) {
        (ConfigCmd::Set { value, .. }, Some(k), Some(s)) => {
            let v = ext::coerce(s, value).map_err(|e| anyhow!("{}: {e}", full(k)))?;
            ext::set(&root, &m, k, Some(v.clone())).map_err(anyhow::Error::msg)?;
            println!("{} = {}", full(k), appconfig::toml_value(&v));
        }
        (ConfigCmd::Unset { .. }, Some(k), Some(s)) => {
            ext::set(&root, &m, k, None).map_err(anyhow::Error::msg)?;
            match s.get("default") {
                Some(d) => println!("{} = {} (the default)", full(k), appconfig::toml_value(d)),
                None => println!("{} isn't set (it has no default)", full(k)),
            }
        }
        (ConfigCmd::Edit { .. }, None, _) => {
            let file = ext::ensure(&root, &m).map_err(anyhow::Error::msg)?;
            open_in_editor(&file)?;
            let wrong = match ext::values(&root, id) {
                Ok(now) => ext::check(&m, &now),
                Err(e) => vec![e],
            };
            if !wrong.is_empty() {
                bail!(
                    "{}
{id} won't start until that's fixed; {} is as you saved it. `pointman config edit {}{id}` \
                     again to fix it.",
                    wrong.join("\n"),
                    ext::tilde(&file),
                    ext::SCOPE
                );
            }
        }
        (ConfigCmd::Edit { .. }, Some(_), _) => {
            bail!("edit takes the extension: pointman config edit {}{id}", ext::SCOPE)
        }
        _ => bail!(
            "which setting: {}{id}.<key> (`pointman config edit {}{id}` opens its file, which lists them)",
            ext::SCOPE,
            ext::SCOPE
        ),
    }
    Ok(())
}

/// `edit`: the files in step, then app.toml (or app.<on>.toml) in your editor, then what you changed goes to
/// core.
fn edit(me: &Me, on: Option<&str>) -> Result<()> {
    let (layers, _) = sync(me, true)?;
    let name = appconfig::file_name(on);
    let file = appconfig::folder().join(&name);
    // a group or a device with nothing set yet: its file, to fill in (taken away again if it's left so)
    let blank = match on {
        Some(on) if !file.exists() => {
            known(&layers, on)?;
            let blank = appconfig::render_layer(&layers, on);
            appconfig::write(&file, &blank).map_err(anyhow::Error::msg)?;
            Some(blank)
        }
        _ => None,
    };
    open_in_editor(&file)?;
    if blank.is_some() && std::fs::read_to_string(&file).ok() == blank {
        let _ = std::fs::remove_file(&file);
        return Ok(());
    }
    let (_, did) = sync(me, true)?;
    if did.refused.iter().any(|(f, _)| *f == name) {
        bail!(
            "Nothing was sent from {}: it's as you saved it. `pointman config edit{}` again to fix it.",
            file.display(),
            flag(&name)
        );
    }
    Ok(())
}

/// `file` in $VISUAL or $EDITOR (else vi), until it's closed.
pub(crate) fn open_in_editor(file: &std::path::Path) -> Result<()> {
    let editor = ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| "vi".into());
    // the editor as the shell would run it ("code --wait" included), the file its last argument
    let status = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("sh")
        .arg(file)
        .status()
        .map_err(|e| anyhow!("running {editor}: {e}"))?;
    if !status.success() {
        bail!("{editor} exited with {status}: nothing done (your changes, if any, stay in {})", file.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Config in standard JSON, which leaves out a 0 and what's empty, read as /v1/node/config gives it.
    #[test]
    fn a_typed_config_as_the_node_reads_it() {
        let typed = json!({"version": 4, "values": {"app.panes.bar": "hover"},
            "layers": [{"values": {"app.panes.bar": "hover"}}, {"on": "mobile", "values": {"app.panes.bar": "always"}}],
            "groups": [{"name": "work", "devices": ["ipad"]}],
            "devices": [{"name": "ipad", "kind": "KIND_MOBILE"}, {"name": "nixos", "kind": "KIND_DESKTOP"}]});
        let node = as_node(&typed);
        assert_eq!(node["devices"], json!([{"name": "ipad", "kind": "mobile"}, {"name": "nixos", "kind": "desktop"}]));
        let layers = Layers::of(&node).unwrap();
        assert_eq!(layers.version, 4);
        assert_eq!(layers.layer(Some("mobile")).unwrap()["app.panes.bar"], json!("always"));
        assert_eq!(layers.groups, vec![("work".to_string(), vec!["ipad".to_string()])]);
        // nothing set yet: version 0, no values, no layers
        let none = as_node(&json!({}));
        assert_eq!(none, json!({"version": 0, "values": {}, "groups": [], "layers": [], "devices": []}));
        assert!(Layers::of(&none).is_ok(), "an empty list isn't an older core's");
    }
}
