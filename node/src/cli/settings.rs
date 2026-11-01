//! `pointman config list | edit | set | unset` (MB-366, epic MB-364; James, thread 4841 [5626]): `edit` opens your
//! app settings, which core keeps and every app follows, as `~/.config/pointman/app.toml`, the copy kept in step
//! (appconfig.rs), and sends what you change; with `--on <device|group>` (thread 7945; config.md, "Per device and per
//! group"), that layer's file (app.<on>.toml). One key at a time, they're `pointman config get|update`, the commands
//! from the .proto files (typed.rs).
//!
//! `list` is every setting there is, from the list built in (settings/app.toml, keys/keys.toml), node.toml's and the
//! extensions' here, each with your value or its default (TYPES-21; James, thread 21282 [21287]): core gives only the
//! keys set, read as `edit` reads them (`Me`), so no card goes to your device. Like Ghostty's `+show-config --default --docs`: `--docs` puts what each key does and the values it
//! takes above it (thread 5827 [15122]), `--default` shows the defaults instead of your values, with no core.
//!
//! `set` and `unset` are for this machine's own settings, which core doesn't keep: `node.extensions.<id>.<key>`, each
//! extension's settings, in `~/.config/pointman/extensions/<id>/config.toml` (MB-383, extensions/settings.rs), checked
//! against its schema and written here, and the node starts the extension again when its file changes (`edit`
//! opens one); and node.toml's, in `~/.config/pointman/node.toml` (nodetoml.rs): `node.keep_awake.*` (MB-577,
//! MB-781: `node.keep_awake.mode` and the rest), which the node looks at every 2 s, and `node.disk_warn_gb` and
//! `node.disk_fail_gb` (MB-746), at each disk reading.

use std::future::Future;
use std::process::Command;

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Map, Value};

use super::api::Core;
use super::typed;
use crate::appconfig::{self, Key, Layers, Put, Store, Synced, SCOPE};
use crate::config;
use crate::extensions::manifest::Manifest;
use crate::extensions::settings as ext;

#[derive(Args)]
#[command(after_help = "Your app settings follow you to every device: `pointman config list` shows every one, \
                        `pointman config get` those you set, `pointman config update` changes them; \
                        ~/.config/pointman/app.toml is a copy you can edit, \
                        and app.<on>.toml each group's and device's (--on). node.keep_awake.*, node.disk_warn_gb and \
                        node.disk_fail_gb are this machine's, in ~/.config/pointman/node.toml, and node.extensions.<id>.<key> too, in \
                        ~/.config/pointman/extensions/<id>/config.toml: set and unset change those.")]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub cmd: ConfigCmd,
}

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Every setting and its value, yours or its default; --docs: what each does and the values it takes;
    /// --default: the defaults, no core needed
    List {
        /// Only those under a path: app, app.panes, node, node.extensions.dailies, or one key (node.keep_awake.mode)
        key: Option<String>,
        /// Each key with what it does and the values it takes above it (Ghostty's --docs)
        #[arg(long)]
        docs: bool,
        /// Each key's default instead of your value (Ghostty's --default)
        #[arg(long)]
        default: bool,
        /// As core has it, in JSON
        #[arg(long, conflicts_with_all = ["default", "docs"])]
        json: bool,
        /// An app token of yours (default $POINTMAN_TOKEN; else this machine's own, as the person who approved it)
        #[arg(long)]
        token: Option<String>,
        /// What a group or a device ends up with, each value with the file it comes from: mobile, desktop, a group
        /// of yours (app.toml's [groups]) or a device's name (as in pane addresses)
        #[arg(long, value_name = "DEVICE|GROUP")]
        on: Option<String>,
    },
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
    /// Set one of this machine's settings, checked: node.keep_awake.*, node.disk_warn_gb, node.disk_fail_gb, or an
    /// extension's (node.extensions.<id>.<key>)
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

/// A Config (ConfigService's) as /v1/node/config gives it, which is what appconfig reads: each key's file (`sources`)
/// as `from`, a device's kind without its prefix (KIND_MOBILE: mobile), a group's devices by their names (DeviceRefs:
/// TYPES-20), and what standard JSON leaves out (a 0, an empty list or map) put back.
fn as_node(config: &Value) -> Value {
    let or = |k: &str, none: Value| config.get(k).filter(|v| !v.is_null()).cloned().unwrap_or(none);
    let groups: Vec<Value> = config["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| {
            let devices: Vec<&Value> = g["devices"].as_array().into_iter().flatten().map(|d| &d["name"]).collect();
            json!({"name": g["name"], "devices": devices})
        })
        .collect();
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
           "from": or("sources", json!({})), "groups": groups, "layers": or("layers", json!([])), "devices": devices})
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
        ConfigCmd::List { key, .. } | ConfigCmd::Edit { key, .. } => key.as_deref(),
        ConfigCmd::Set { key, .. } | ConfigCmd::Unset { key } => Some(key.as_str()),
    };
    let on = match &a.cmd {
        ConfigCmd::List { on, .. } => on.as_deref().map(str::trim).filter(|o| !o.is_empty()).map(str::to_string),
        _ => None,
    };
    // `node` is this machine's settings: node.toml's (node.keep_awake.*, node.disk_*) and its extensions'
    // (node.extensions); a table of node.toml (node.keep_awake) is its keys
    let whole = key.is_some_and(|k| k.trim().trim_end_matches('.') == "node");
    if whole || key.is_some_and(|k| node_key(k).is_some() || node_table(k)) {
        if on.is_some() {
            bail!("--on is for your app settings: node.* are this machine's own");
        }
        return node_toml(&a.cmd, key.map(str::trim).filter(|_| !whole));
    }
    if let Some((id, k)) = key.and_then(ext::split) {
        if on.is_some() {
            bail!("--on is for your app settings: node.extensions.* are this machine's own");
        }
        return local(&a.cmd, id, k);
    }
    match a.cmd {
        ConfigCmd::List { key, docs, default, json, token, .. } => {
            list(key.as_deref(), docs, default, json, token.as_deref(), on.as_deref())
        }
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
            node_keys().iter().map(|k| k.key.as_str()).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// `list` of your app settings (none named, every setting): the list built in, each key with your value (core's, read
/// as `edit` reads them) or its default, then this machine's; with `default`, the defaults alone, and core isn't
/// asked.
fn list(key: Option<&str>, docs: bool, default: bool, json: bool, token: Option<&str>, on: Option<&str>) -> Result<()> {
    if default {
        if on.is_some() {
            bail!("a key's default is the same on every device: list --default takes no --on");
        }
        let mut all = appconfig::all().to_vec();
        all.extend(node_keys());
        all.extend(installed().iter().flat_map(ext::keys));
        print!("{}", found(defaults(&only(all, key), docs), key)?);
        return Ok(());
    }
    let keys = only(appconfig::all().to_vec(), key);
    if keys.is_empty() && !json {
        // a path nothing is under says so before core is asked
        found(String::new(), key)?;
    }
    let cfg = block(connect(token)?.get(on.map(|on| ("on", on)))).map_err(anyhow::Error::msg)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&cfg)?);
        return Ok(());
    }
    let app = values(&keys, &cfg, on.is_some());
    print!("{}", if docs { with_notes(&keys, &app) } else { app });
    if key.is_none() && on.is_none() {
        // a node.toml that can't be read says so, and the rest goes on (as an extension's file)
        match node_values(docs, None) {
            Ok(lines) => print!("{lines}"),
            Err(e) => eprintln!("node: {e:#}"),
        }
        every_local_value(docs);
    }
    Ok(())
}

/// What a list shows, or, for a path nothing is under, an error that says so and names the paths there are (James,
/// thread 4555 [23621]: `config list keymap`, whose bindings are under app.keys).
fn found(text: String, key: Option<&str>) -> Result<String> {
    match key {
        Some(k) if text.is_empty() => {
            let tops: std::collections::BTreeSet<String> =
                appconfig::all().iter().map(|x| x.key.split('.').take(2).collect::<Vec<_>>().join(".")).collect();
            bail!(
                "no setting under {k}: they're under {} and node; `pointman config list` lists them all",
                tops.into_iter().collect::<Vec<_>>().join(", ")
            )
        }
        _ => Ok(text),
    }
}

/// The lines of a list whose key is `path` or under it (`node.extensions.dailies.ignore`), or all of them.
fn under(lines: &str, path: Option<&str>) -> String {
    let Some(p) = path else { return lines.to_string() };
    lines
        .lines()
        .filter(|l| l.split([' ', '=']).next().is_some_and(|k| k == p || k.starts_with(&format!("{p}."))))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The keys that are `key` or start with it (`app.panes`), or all of them.
fn only(keys: Vec<Key>, key: Option<&str>) -> Vec<Key> {
    let Some(k) = key.map(str::trim).filter(|k| !k.is_empty()) else { return keys };
    let with_scope = if k.starts_with(SCOPE) { k.to_string() } else { format!("{SCOPE}{k}") };
    keys.into_iter()
        .filter(|x| [k, with_scope.as_str()].iter().any(|p| x.key == *p || x.key.starts_with(&format!("{p}."))))
        .collect()
}

/// A table of node.toml (nodetoml.rs) by its name here: `node.keep_awake`, `node.keep_awake.session`.
fn node_table(k: &str) -> bool {
    k.trim().strip_prefix("node.").is_some_and(|n| crate::nodetoml::tables().iter().any(|t| t.name == n))
}

/// One of node.toml's keys (nodetoml.rs) by its name here: `node.keep_awake.mode`, `node.disk_warn_gb`.
fn node_key(k: &str) -> Option<&'static crate::nodetoml::Key> {
    k.trim().strip_prefix("node.").and_then(crate::nodetoml::key)
}

/// node.toml's keys (NodeSettings's, nodetoml.rs), as `list` shows them: each one set on its own (a list's items'
/// fields go with it: `node.keep_awake.windows`).
fn node_keys() -> Vec<Key> {
    crate::nodetoml::keys()
        .iter()
        .filter(|k| !k.item)
        .map(|k| Key {
            key: format!("node.{}", k.name),
            kind: k.kind.into(),
            values: k.values.clone(),
            default: match (k.default_value(), k.kind) {
                (Some(d), _) => crate::nodetoml::json(&d),
                (None, "list") => Value::Array(vec![]),
                (None, _) => Value::Null,
            },
            doc: k.notes.join(" "),
            min: k.min,
            max: k.max,
        })
        .collect()
}

/// A key's value as node.toml has it, or its default: as JSON.
fn node_value(t: &crate::nodetoml::NodeToml, k: &Key) -> Value {
    t.json(&k.key["node.".len()..]).unwrap_or_else(|| k.default.clone())
}

/// `list` for node.toml (`key`: one of its keys, or all): each and its value, those left at their default saying so.
fn node_values(docs: bool, key: Option<&str>) -> Result<String> {
    let t = crate::nodetoml::read(&crate::nodetoml::path()).map_err(anyhow::Error::msg)?;
    let keys = only(node_keys(), key);
    let lines: String = keys
        .iter()
        .map(|k| match (t.json(&k.key["node.".len()..]), &k.default) {
            (Some(v), _) => format!("{} = {}\n", k.key, appconfig::toml_value(&v)),
            (None, Value::Null) => format!("{}  (not set)\n", k.key),
            (None, d) => format!("{} = {}  (default)\n", k.key, appconfig::toml_value(d)),
        })
        .collect();
    Ok(if docs { with_notes(&keys, &lines) } else { lines })
}

/// node.toml's keys (or `node`, every one of this machine's settings): read and written here.
fn node_toml(cmd: &ConfigCmd, key: Option<&str>) -> Result<()> {
    let file = crate::nodetoml::path();
    match (cmd, key) {
        (ConfigCmd::List { default: true, docs, .. }, _) => {
            print!("{}", defaults(&only(node_keys(), key), *docs));
            if key.is_none() {
                return local(cmd, "", None);
            }
        }
        (ConfigCmd::List { json: true, .. }, _) => {
            let t = crate::nodetoml::read(&file).map_err(anyhow::Error::msg)?;
            let all: serde_json::Map<String, Value> =
                only(node_keys(), key).iter().map(|k| (k.key.clone(), node_value(&t, k))).collect();
            println!("{}", serde_json::to_string_pretty(&all)?);
        }
        (ConfigCmd::List { docs, .. }, _) => {
            print!("{}", node_values(*docs, key)?);
            if key.is_none() {
                return local(cmd, "", None);
            }
        }
        (ConfigCmd::Set { value, .. }, Some(k)) => {
            let name = &k["node.".len()..];
            let t = crate::nodetoml::put(&file, name, Some(value.as_str())).map_err(anyhow::Error::msg)?;
            println!("{k} = {}", t.get(name).unwrap_or_default());
            let awake = name.starts_with(&format!("{}.", crate::awake::KEY));
            if awake && !cfg!(any(target_os = "macos", target_os = "linux")) {
                eprintln!("(only a Mac's or a Linux machine's node keeps it awake: on this one it does nothing)");
            }
        }
        (ConfigCmd::Unset { .. }, Some(k)) => {
            let name = &k["node.".len()..];
            crate::nodetoml::put(&file, name, None).map_err(anyhow::Error::msg)?;
            match node_key(k).map(|x| x.default.as_str()).filter(|d| !d.is_empty()) {
                Some(d) => println!("{k} = {d} (the default)"),
                None => println!("{k}: unset"),
            }
        }
        (ConfigCmd::Edit { .. }, Some(k)) => {
            let example = node_key(k)
                .map(|x| match x.kind {
                    "bool" => "true",
                    "enum" => x.values.last().map_or("", String::as_str),
                    _ => x.default.as_str(),
                })
                .unwrap_or_default();
            bail!(
                "edit takes node.extensions.<id>; {k} is a line in {}: `pointman config set {k} {example}`",
                file.display()
            )
        }
        // `set node …`: as before, an extension's setting is what's missing
        (_, None) => return local(cmd, "", None),
    }
    Ok(())
}

/// Every extension installed here that has settings.
fn installed() -> Vec<Manifest> {
    super::extensions::installed_ids()
        .into_iter()
        .filter_map(|id| super::extensions::installed_manifest(&id).ok())
        .filter(|m| !ext::properties(m).is_empty())
        .collect()
}

/// `node.extensions.<id>[.<key>]`: this machine's file for the extension, read and written here.
fn local(cmd: &ConfigCmd, id: &str, key: Option<&str>) -> Result<()> {
    let root = ext::default_root();
    // `list node.extensions` (or `node`): every one installed here
    if id.is_empty() {
        return match cmd {
            ConfigCmd::List { default: true, docs, .. } => {
                print!("{}", defaults(&installed().iter().flat_map(ext::keys).collect::<Vec<_>>(), *docs));
                Ok(())
            }
            ConfigCmd::List { docs, .. } => {
                every_local_value(*docs);
                Ok(())
            }
            _ => bail!("which extension: node.extensions.<id>.<key>"),
        };
    }
    let m = super::extensions::installed_manifest(id)
        .map_err(|e| anyhow!("{e:#}: node.extensions.{id}.* are the settings of an extension installed here"))?;
    let full = |k: &str| format!("{}{id}.{k}", ext::SCOPE);
    if let ConfigCmd::List { default: all, docs, json, .. } = cmd {
        let keys = only(ext::keys(&m), key.map(full).as_deref());
        let text = if *json {
            let now = ext::values(&root, id).map_err(anyhow::Error::msg)?;
            format!("{}\n", serde_json::to_string_pretty(&Value::Object(now))?)
        } else if *all {
            defaults(&keys, *docs)
        } else if *docs {
            with_notes(&keys, &local_values(&m)?)
        } else {
            under(&local_values(&m)?, key.map(full).as_deref())
        };
        print!("{}", found(text, Some(&key.map(full).unwrap_or_else(|| format!("{}{id}", ext::SCOPE))))?);
        return Ok(());
    }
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
        _ => bail!("which setting: {}{id}.<key> (`pointman config list {}{id}` lists them)", ext::SCOPE, ext::SCOPE),
    }
    Ok(())
}

/// `list` for every extension here (with `docs`, what each key does above it); one whose file can't be read
/// says so and the rest go on.
fn every_local_value(docs: bool) {
    for m in installed() {
        match local_values(&m) {
            Ok(lines) if docs => print!("{}", with_notes(&ext::keys(&m), &lines)),
            Ok(lines) => print!("{lines}"),
            Err(e) => eprintln!("{}{}: {e:#}", ext::SCOPE, m.id()),
        }
    }
}

/// `list` for one extension here: each key and its value, those left at their default saying so.
fn local_values(m: &Manifest) -> Result<String> {
    let now = ext::values(&ext::default_root(), m.id()).map_err(anyhow::Error::msg)?;
    Ok(ext::properties(m)
        .iter()
        .map(|(k, s)| {
            let key = format!("{}{}.{k}", ext::SCOPE, m.id());
            match (now.get(k), s.get("default")) {
                (Some(v), _) => format!("{key} = {}\n", appconfig::toml_value(v)),
                (None, Some(d)) => format!("{key} = {}  (default)\n", appconfig::toml_value(d)),
                (None, None) => format!("{key}  (not set)\n"),
            }
        })
        .collect())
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

/// `list`: each key and its value, those left at their default saying so (core's `values` are only the keys set);
/// with `from` (`--on`), the set ones with the file they come from.
fn values(keys: &[Key], config: &Value, from: bool) -> String {
    keys.iter()
        .map(|k| {
            let set = config["values"].get(&k.key).filter(|v| !v.is_null());
            let line = format!("{} = {}", k.key, appconfig::toml_value(set.unwrap_or(&k.default)));
            match (set, config["from"][&k.key].as_str()) {
                (Some(_), Some(file)) if from => format!("{line}  ({file})\n"),
                (Some(_), _) => format!("{line}\n"),
                (None, _) => format!("{line}  (default)\n"),
            }
        })
        .collect()
}

/// Notes are wrapped to this many columns, as Ghostty's docs are.
const WIDTH: usize = 80;

/// `--docs` (James, thread 5827 [15122], [15127]): what a key does, wrapped, then what it takes and, with
/// `default`, its default, as comments above it, so they can go into app.toml as they are.
fn notes(k: &Key, default: bool) -> String {
    let mut out: String = k.doc.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| wrap(l, "# ", "# ")).collect();
    if !out.is_empty() {
        out.push_str("#\n");
    }
    out.push_str(&wrap(&takes(k), "#   takes:   ", "#            "));
    if default && !k.default.is_null() {
        out.push_str(&wrap(&appconfig::toml_value(&k.default), "#   default: ", "#            "));
    }
    out
}

/// The values a key takes, each named once.
fn takes(k: &Key) -> String {
    let like = |vs: &[&str]| vs.iter().take(2).copied().collect::<Vec<_>>().join(",");
    let values: Vec<&str> = k.values.iter().map(String::as_str).collect();
    match k.kind.as_str() {
        "enums" => format!("any of {}, in order; like {} on the command line, [] for none", values.join(", "), like(&values)),
        "sections" => format!(
            "Today's sections in order, of {} or ext:<extension>/<id>; like rings,todos on the command line, [] for none",
            appconfig::TODAY_SECTIONS.join(", ")
        ),
        "channel_groups" => "groups in order, each { name, channels = [their ids], folded = true|false }; JSON on the command line".into(),
        "keys" => "keys, like cmd+d, shift+cmd+d or ctrl+w>h (ctrl, opt, shift, cmd and a key; > between keys pressed one after the other); [] for none".into(),
        "theme" => "auto, or a theme's id (`pointman themes new --help` names the built-in ones, `pointman themes list` yours)".into(),
        "bool" | "boolean" => "true or false".into(),
        // node.toml's (nodetoml.rs)
        "duration" => "a time: 90s, 10m, 1h30m".into(),
        "datetime" => "a date and time: 2026-11-01T09:00:00Z".into(),
        "handle" => "a handle: james".into(),
        "list" => "TOML's inline tables, like [{ days = [\"mon\"], from = \"08:00\", to = \"23:00\" }]; [] for none".into(),
        "handles" => "agents' handles, like loupe,cairn; [] for none".into(),
        _ if !values.is_empty() => values.join(" | "),
        _ => match (k.min, k.max) {
            (Some(lo), Some(hi)) => format!("a number from {lo} to {hi}"),
            _ => format!("a {}", k.kind),
        },
    }
}

/// `text` in lines of at most [`WIDTH`], the first after `first`, the rest after `rest`; a word longer than a
/// line has one to itself.
fn wrap(text: &str, first: &str, rest: &str) -> String {
    let (mut out, mut line, mut empty) = (String::new(), first.to_string(), true);
    for word in text.split_whitespace() {
        if !empty && line.chars().count() + 1 + word.chars().count() > WIDTH {
            out.push_str(&format!("{line}\n"));
            (line, empty) = (rest.to_string(), true);
        }
        if !empty {
            line.push(' ');
        }
        line.push_str(word);
        empty = false;
    }
    format!("{out}{line}\n")
}

/// A list's lines (`key = value …`), each key's `notes` above its line and a blank line after; the default
/// among them when the line's value isn't it.
fn with_notes(keys: &[Key], lines: &str) -> String {
    keys.iter()
        .filter_map(|k| {
            let line = lines.lines().find(|l| l.split([' ', '=']).next() == Some(k.key.as_str()))?;
            let default = format!("{} = {}", k.key, appconfig::toml_value(&k.default));
            let other = line.split("  (").next() != Some(default.as_str()) && !line.ends_with("(not set)");
            Some(format!("{}{line}\n\n", notes(k, other)))
        })
        .collect()
}

/// `list --default`: each key's default (Ghostty's `--default`); with `docs`, what it does and takes above it.
fn defaults(keys: &[Key], docs: bool) -> String {
    let lines: String = keys
        .iter()
        .map(|k| match &k.default {
            Value::Null => format!("{}  (not set)\n", k.key),
            d => format!("{} = {}\n", k.key, appconfig::toml_value(d)),
        })
        .collect();
    if docs {
        with_notes(keys, &lines)
    } else {
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_values_and_defaults() {
        // a Config's values are only what's set (thread 649 [7053]): the rest are the list's defaults
        let config = json!({"version": 2, "values": {"app.panes.terminal.on_exit": "retry", "app.panes.blocked": ["scene"]},
                            "from": {"app.panes.blocked": "app.toml", "app.panes.terminal.on_exit": "app.mobile.toml"}});
        let panes = values(&only(appconfig::all().to_vec(), Some("app.panes")), &config, false);
        assert!(
            panes.starts_with("app.panes.agents = true  (default)\napp.panes.bar = \"hover\"  (default)\napp.panes.blocked = [\"scene\"]\n"),
            "{panes}"
        );
        assert!(panes.contains("\napp.panes.terminal.on_exit = \"retry\"\n"), "{panes}");
        // --on: the set ones with their file
        let on = values(&only(appconfig::all().to_vec(), Some("panes.terminal.on_exit")), &config, true);
        assert_eq!(on, "app.panes.terminal.on_exit = \"retry\"  (app.mobile.toml)\n");
        // --docs: each key's notes above your value (James, thread 5827 [15122])
        let documented = with_notes(&only(appconfig::all().to_vec(), Some("app.panes")), &panes);
        assert!(
            documented.contains(
                "#\n#   takes:   close | retry\n#   default: \"close\"\napp.panes.terminal.on_exit = \"retry\"\n\n"
            ),
            "{documented}"
        );
        assert!(
            documented.contains("#   takes:   true or false\napp.panes.agents = true  (default)\n\n"),
            "{documented}"
        );
        for line in documented.lines() {
            assert!(!line.starts_with('#') || line.chars().count() <= WIDTH, "{line}");
        }
        // --default alone: the defaults and nothing else
        let bare = defaults(appconfig::all(), false);
        assert!(bare.contains("\napp.panes.terminal.on_exit = \"close\"\n"), "{bare}");
        assert!(!bare.contains('#'), "{bare}");
        let every = defaults(appconfig::all(), true);
        assert!(every.contains("#   takes:   close | retry\napp.panes.terminal.on_exit = \"close\"\n"), "{every}");
        assert!(!every.contains("default: "), "{every}");
        assert!(every.contains("\napp.keys.new.thread = [\"cmd+n\"]\n"), "{every}");
        assert!(
            every.contains("#   takes:   any of projects, board, in order; like projects,board on the\n#            command line, [] for none\napp.sidebar.folded = []\n"),
            "{every}"
        );
        assert!(every.contains("; JSON on the command line\napp.sidebar.groups = []\n"), "{every}");
        assert!(every.contains("#   takes:   Today's sections in order, of rings, needs_you, todos, done"), "{every}");
        assert!(!every.contains("# a sections"), "{every}");
        assert_eq!(wrap("one two three", "# ", "# "), "# one two three\n");
        assert_eq!(
            wrap(&"word ".repeat(30), "# ", "#   "),
            format!("# {w}word\n#   {w}word\n", w = "word ".repeat(14))
        );
        // a path is whole parts of a key; `app.` may be left off
        assert!(only(appconfig::all().to_vec(), Some("app.pan")).is_empty());
        assert_eq!(only(appconfig::all().to_vec(), Some("panes.bar"))[0].key, "app.panes.bar");
    }

    /// A Config in standard JSON, which leaves out a 0 and what's empty, read as /v1/node/config gives it.
    #[test]
    fn a_typed_config_as_the_node_reads_it() {
        let typed = json!({"version": 4, "values": {"app.panes.bar": "hover"}, "sources": {"app.panes.bar": "app.toml"},
            "layers": [{"values": {"app.panes.bar": "hover"}}, {"on": "mobile", "values": {"app.panes.bar": "always"}}],
            "groups": [{"name": "work", "devices": [{"id": "dev_3", "name": "ipad"}]}],
            "devices": [{"name": "ipad", "kind": "KIND_MOBILE"}, {"name": "nixos", "kind": "KIND_DESKTOP"}]});
        let node = as_node(&typed);
        assert_eq!(node["from"], json!({"app.panes.bar": "app.toml"}), "each key's file, as `from`");
        assert_eq!(node["devices"], json!([{"name": "ipad", "kind": "mobile"}, {"name": "nixos", "kind": "desktop"}]));
        let layers = Layers::of(&node).unwrap();
        assert_eq!(layers.version, 4);
        assert_eq!(layers.layer(Some("mobile")).unwrap()["app.panes.bar"], json!("always"));
        assert_eq!(layers.groups, vec![("work".to_string(), vec!["ipad".to_string()])]);
        // nothing set yet: version 0, no values, no layers
        let none = as_node(&json!({}));
        assert_eq!(none, json!({"version": 0, "values": {}, "from": {}, "groups": [], "layers": [], "devices": []}));
        assert!(Layers::of(&none).is_ok(), "an empty list isn't an older core's");
    }
}
