//! `pointman config list | get | set | unset | edit` (MB-366, epic MB-364; James, thread 4841 [5626]): your
//! app settings, which core keeps and every app follows, and `~/.config/pointman/app.toml`, the copy kept
//! in step (appconfig.rs). Like Ghostty's `+show-config --default --docs`: `--docs` puts what each key does
//! and the values it takes above it (James, thread 5827 [15122]), `--default` shows the defaults instead of
//! your values, `set` checks the key and value, and an unknown key is an error. The list is built in (settings/
//! app.toml, keys/keys.toml) and everything is checked here: core keeps what it's sent (thread 649 [7053]).
//!
//! `--on <device|group>` (thread 7945; config.md, "Per device and per group"): `set` and `unset` change that
//! layer (app.<on>.toml), `get` and `list` show what that device or group ends up with and the file each value
//! comes from, and `edit` opens its file.
//!
//! `node.extensions.<id>.<key>` are this machine's: each extension's settings, in
//! `~/.config/pointman/extensions/<id>/config.toml` (MB-383, extensions/settings.rs). They're read and
//! written here, without core, and the node starts the extension again when its file changes.
//!
//! `node.keep_awake` is this machine's too, in `~/.config/pointman/node.toml` (MB-577, awake.rs): the node
//! looks at the file every 2 s.

use std::future::Future;
use std::process::Command;

use anyhow::{anyhow, bail, Result};
use clap::{Args, Subcommand};
use serde_json::{json, Map, Value};

use super::api::Core;
use crate::appconfig::{self, Key, Layers, Put, Store, Synced, SCOPE};
use crate::config;
use crate::extensions::manifest::Manifest;
use crate::extensions::settings as ext;

#[derive(Args)]
#[command(after_help = "Settings are dotted keys: app.panes.terminal.on_exit. Your app settings follow you to every \
                        device; ~/.config/pointman/app.toml is a copy you can edit, and app.<on>.toml each group's \
                        and device's (--on). node.keep_awake is this machine's, in ~/.config/pointman/node.toml, \
                        and node.extensions.<id>.<key> too, in ~/.config/pointman/extensions/<id>/config.toml.")]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub cmd: Option<ConfigCmd>,
    /// An app token of yours (default $POINTMAN_TOKEN; else this machine's own, as the person who approved it)
    #[arg(long, global = true)]
    pub token: Option<String>,
    /// A group's or a device's settings (app.<on>.toml): mobile, desktop, a group of yours (app.toml's [groups])
    /// or a device's name (as in pane addresses); left out, every device's (app.toml)
    #[arg(long, global = true, value_name = "DEVICE|GROUP")]
    pub on: Option<String>,
}

#[derive(Subcommand)]
pub enum ConfigCmd {
    /// Every setting and its value (bare `pointman config` too); --docs: what each does and the values it takes;
    /// --default: the defaults instead of yours
    List {
        /// Only those under a path: app, app.panes, node, node.extensions.dailies, or one key (node.keep_awake)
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
    },
    /// One setting's value (with --on, and the file it comes from)
    Get {
        key: String,
        /// What it does and the values it takes, above it
        #[arg(long)]
        docs: bool,
    },
    /// Set one: the key and its value are checked
    Set { key: String, value: String },
    /// Put one back to its default (with --on, to what's under that layer)
    Unset { key: String },
    /// Open app.toml (with --on, app.<on>.toml) in $VISUAL or $EDITOR, and send what you change when you close
    /// it; or an extension's file here (node.extensions.<id>), checked when you close it
    Edit { key: Option<String> },
}

/// Core's settings for you: `/v1/me/config` with an app token of yours, else `/v1/node/config` with this
/// machine's own token, as the person who approved its key (the same person the node keeps app.toml for).
struct Me {
    core: Core,
    path: &'static str,
}

impl Store for Me {
    async fn get(&self, query: Option<(&str, &str)>) -> Result<Value, String> {
        let path = match query {
            Some((k, v)) => format!("{}?{k}={v}", self.path),
            None => self.path.to_string(),
        };
        self.core.get(&path).map_err(|e| format!("{e:#}"))
    }

    async fn put(&self, version: i64, values: &Map<String, Value>, on: Option<&str>) -> Result<Put, String> {
        let mut body = json!({"version": version, "values": values});
        if let Some(on) = on {
            body["on"] = json!(on);
        }
        let (status, v) = self.core.request("PUT", self.path, Some(&body), &[]).map_err(|e| format!("{e:#}"))?;
        let said = || v["message"].as_str().map(str::to_string).unwrap_or_else(|| format!("core answered {status}"));
        match status {
            200..=299 => Ok(Put::Done),
            409 => Ok(Put::Stale(match v.get("current").filter(|c| c.is_object()) {
                Some(c) => c.clone(),
                None => self.get(None).await?,
            })),
            400 => Ok(Put::Refused(said())),
            _ => Err(said()),
        }
    }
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
        Some(t) => Me { core: Core::new(&board.server, &t)?, path: "/v1/me/config" },
        None => Me { core: board.core(None)?, path: "/v1/node/config" },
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

/// What a device or a group ends up with (`?on=`), each key with the file it comes from; with none, this
/// token's own (app.toml's, for the CLI's and a node's).
fn view(me: &Me, layers: &Layers, on: Option<&str>) -> Result<Value> {
    if let Some(on) = on {
        known(layers, on)?;
    }
    block(me.get(on.map(|on| ("on", on)))).map_err(anyhow::Error::msg)
}

pub fn run(a: ConfigArgs) -> Result<()> {
    let cmd = a.cmd.unwrap_or(ConfigCmd::List { key: None, docs: false, default: false, json: false });
    let on = a.on.as_deref().map(str::trim).filter(|o| !o.is_empty());
    // this machine's extensions' keys: their files, not core
    let typed = match &cmd {
        ConfigCmd::List { key, .. } | ConfigCmd::Edit { key } => key.as_deref(),
        ConfigCmd::Get { key, .. } | ConfigCmd::Set { key, .. } | ConfigCmd::Unset { key } => Some(key.as_str()),
    };
    // `node` is this machine's settings: node.toml's (node.keep_awake) and its extensions' (node.extensions)
    let whole = typed.is_some_and(|t| t.trim().trim_end_matches('.') == "node");
    if whole || typed.is_some_and(|t| node_keys().iter().any(|k| k.key == t.trim())) {
        if on.is_some() {
            bail!("--on is for your app settings: node.* are this machine's own");
        }
        return node_toml(&cmd, typed.map(str::trim).filter(|_| !whole));
    }
    if let Some((id, key)) = typed.and_then(ext::split) {
        if on.is_some() {
            bail!("--on is for your app settings: node.extensions.* are this machine's own");
        }
        return local(&cmd, id, key);
    }
    // every key and its default: the list built in, no core
    if let ConfigCmd::List { default: true, docs, key, .. } = &cmd {
        if on.is_some() {
            bail!("a key's default is the same on every device: list --default takes no --on");
        }
        let mut all = appconfig::all().to_vec();
        all.extend(node_keys());
        all.extend(installed().iter().flat_map(ext::keys));
        print!("{}", found(defaults(&only(all, key.as_deref()), *docs), key.as_deref())?);
        return Ok(());
    }
    let me = connect(a.token.as_deref())?;
    match cmd {
        ConfigCmd::List { json: true, .. } => {
            let (layers, _) = sync(&me, false)?;
            println!("{}", serde_json::to_string_pretty(&view(&me, &layers, on)?)?);
        }
        ConfigCmd::List { key, docs, .. } => {
            let (layers, _) = sync(&me, false)?;
            let cfg = view(&me, &layers, on)?;
            let keys = only(appconfig::all().to_vec(), key.as_deref());
            let app = values(&keys, &cfg, on.is_some());
            print!("{}", found(if docs { with_notes(&keys, &app) } else { app }, key.as_deref())?);
            if key.is_none() && on.is_none() {
                // a node.toml that can't be read says so, and the rest goes on (as an extension's file)
                match node_values(docs) {
                    Ok(lines) => print!("{lines}"),
                    Err(e) => eprintln!("node.{}: {e:#}", crate::awake::KEY),
                }
                every_local_value(docs);
            }
        }
        ConfigCmd::Get { key, docs } => {
            let k = appconfig::find(appconfig::all(), &key).map_err(anyhow::Error::msg)?;
            let (layers, _) = sync(&me, false)?;
            let cfg = view(&me, &layers, on)?;
            if docs {
                print!("{}", notes(k, appconfig::value(&cfg, k) != &k.default));
            }
            match on {
                Some(_) => println!("{}  ({})", plain(appconfig::value(&cfg, k)), from(&cfg, k)),
                None => println!("{}", plain(appconfig::value(&cfg, k))),
            }
        }
        ConfigCmd::Set { key, value } => change(&me, &key, Some(&value), on)?,
        ConfigCmd::Unset { key } => change(&me, &key, None, on)?,
        ConfigCmd::Edit { key: None } => edit(&me, on)?,
        ConfigCmd::Edit { key: Some(k) } => {
            bail!("edit takes node.extensions.<id> (this machine's), or nothing for your app settings, not {k}")
        }
    }
    Ok(())
}

/// The file a key's value comes from in a view (`app.mobile.toml`), or `default`.
fn from(cfg: &Value, k: &Key) -> String {
    match cfg["from"][&k.key].as_str() {
        Some(file) if appconfig::is_set(cfg, &k.key) => file.to_string(),
        _ => "default".to_string(),
    }
}

/// What a list shows, or, for a path nothing is under, an error that says so.
fn found(text: String, key: Option<&str>) -> Result<String> {
    match key {
        Some(k) if text.is_empty() => bail!("no setting under {k}: `pointman config list` lists them all"),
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

/// node.toml's keys (awake.rs): this machine's own, read and written here.
fn node_keys() -> Vec<Key> {
    vec![Key {
        key: format!("node.{}", crate::awake::KEY),
        kind: "bool".into(),
        values: vec![],
        default: Value::Bool(false),
        doc: "Keep this Mac from sleeping while it's idle, as `caffeinate -i` does, for as long as the node runs, so \
              its jobs don't wait for it to wake. The display still sleeps; closing the lid still does. Only a Mac's \
              node does it."
            .into(),
        min: None,
        max: None,
    }]
}

/// `list` for node.toml: each key and its value, those left at their default saying so.
fn node_values(docs: bool) -> Result<String> {
    let file = crate::awake::path();
    let on = crate::awake::read(&file).map_err(anyhow::Error::msg)?;
    // set: a line of its own, not the commented-out default
    let set = std::fs::read_to_string(&file).is_ok_and(|t| t.lines().any(|l| l.starts_with(crate::awake::KEY)));
    let keys = node_keys();
    let lines = format!("{} = {on}{}\n", keys[0].key, if set { "" } else { "  (default)" });
    Ok(if docs { with_notes(&keys, &lines) } else { lines })
}

/// `node.keep_awake` (or `node`, every one of this machine's settings): node.toml, read and written here.
fn node_toml(cmd: &ConfigCmd, key: Option<&str>) -> Result<()> {
    let file = crate::awake::path();
    let keys = node_keys();
    match (cmd, key) {
        (ConfigCmd::List { default: true, docs, .. }, _) => {
            print!("{}", defaults(&only(keys, key), *docs));
            if key.is_none() {
                return local(cmd, "", None);
            }
        }
        (ConfigCmd::List { json: true, .. }, _) => {
            let on = crate::awake::read(&file).map_err(anyhow::Error::msg)?;
            println!("{}", serde_json::to_string_pretty(&json!({ format!("node.{}", crate::awake::KEY): on }))?);
        }
        (ConfigCmd::List { docs, .. }, _) => {
            print!("{}", node_values(*docs)?);
            if key.is_none() {
                return local(cmd, "", None);
            }
        }
        (ConfigCmd::Get { docs, .. }, Some(_)) => {
            let on = crate::awake::read(&file).map_err(anyhow::Error::msg)?;
            if *docs {
                print!("{}", notes(&keys[0], on));
            }
            println!("{on}");
        }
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
        // `get node`, `set node …`: as before, an extension's setting is what's missing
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
    // the same; get and set still need the schema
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
        (ConfigCmd::Get { docs, .. }, Some(k), Some(s)) => {
            let now = ext::values(&root, id).map_err(anyhow::Error::msg)?;
            if *docs {
                if let Some(x) = ext::keys(&m).iter().find(|x| x.key == full(k)) {
                    print!("{}", notes(x, now.get(k).is_some_and(|v| v != &x.default)));
                }
            }
            match now.get(k).or_else(|| s.get("default")) {
                Some(v) => println!("{}", plain(v)),
                None => bail!("{} isn't set, and has no default", full(k)),
            }
        }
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

/// `set` or `unset` on the layer `on` (none: every device's): anything waiting in the files goes first, then
/// this key, checked (with the keys kept wherever the change lands, for a clash); the files follow.
fn change(me: &Me, key: &str, value: Option<&str>, on: Option<&str>) -> Result<()> {
    let k = appconfig::find(appconfig::all(), key).map_err(anyhow::Error::msg)?;
    let v = match value {
        Some(t) => appconfig::coerce(k, t).map_err(anyhow::Error::msg)?,
        None => Value::Null,
    };
    let (layers, _) = sync(me, true)?;
    if let Some(on) = on {
        known(&layers, on)?;
    }
    let edits = appconfig::checked(&Map::from_iter([(k.key.clone(), v)]), &layers, on).map_err(anyhow::Error::msg)?;
    if let Put::Refused(e) = block(appconfig::put(me, layers.version, &edits, on)).map_err(anyhow::Error::msg)? {
        bail!("{e}");
    }
    let (layers, _) = sync(me, false)?;
    let cfg = view(me, &layers, on)?;
    let now = appconfig::toml_value(appconfig::value(&cfg, k));
    match (value, on) {
        (_, Some(_)) => println!("{} = {now}  ({})", k.key, from(&cfg, k)),
        (Some(_), None) => println!("{} = {now}", k.key),
        (None, None) => println!("{} = {now} (the default)", k.key),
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

/// `list`: each key and its value, those left at their default saying so (core gives only what's set); with
/// `from` (`--on`), the others with the file they come from.
fn values(keys: &[Key], cfg: &Value, from: bool) -> String {
    keys.iter()
        .map(|k| {
            let line = format!("{} = {}", k.key, appconfig::toml_value(appconfig::value(cfg, k)));
            match appconfig::is_set(cfg, &k.key) {
                true if from => format!("{line}  ({})\n", self::from(cfg, k)),
                true => format!("{line}\n"),
                false => format!("{line}  (default)\n"),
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
        "theme" => "auto, or a theme's id (pointman themes list)".into(),
        "bool" | "boolean" => "true or false".into(),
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
    let lines: String = keys.iter().map(|k| format!("{} = {}\n", k.key, appconfig::toml_value(&k.default))).collect();
    if docs { with_notes(keys, &lines) } else { lines }
}

/// A value as a script wants it: a string bare, anything else as JSON.
fn plain(v: &Value) -> String {
    v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_values_and_defaults() {
        // core gives only what's set (thread 649 [7053]): the rest are the list's defaults
        let cfg = json!({"version": 2, "values": {"app.panes.terminal.on_exit": "retry", "app.panes.blocked": ["scene"]},
                         "set": ["app.panes.blocked", "app.panes.terminal.on_exit"]});
        let panes = values(&only(appconfig::all().to_vec(), Some("app.panes")), &cfg, false);
        assert!(
            panes.starts_with("app.panes.agents = true  (default)\napp.panes.bar = \"hover\"  (default)\napp.panes.blocked = [\"scene\"]\n"),
            "{panes}"
        );
        assert!(panes.contains("\napp.panes.terminal.on_exit = \"retry\"\n"), "{panes}");
        // --docs: each key's notes above your value (James, thread 5827 [15122])
        let documented = with_notes(&only(appconfig::all().to_vec(), Some("app.panes")), &panes);
        assert!(
            documented.contains("#\n#   takes:   close | retry\n#   default: \"close\"\napp.panes.terminal.on_exit = \"retry\"\n\n"),
            "{documented}"
        );
        assert!(documented.contains("#   takes:   true or false\napp.panes.agents = true  (default)\n\n"), "{documented}");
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
        assert_eq!(wrap(&"word ".repeat(30), "# ", "#   "), format!("# {w}word\n#   {w}word\n", w = "word ".repeat(14)));
        assert_eq!(plain(&json!("close")), "close");
        assert_eq!(plain(&json!(false)), "false");
    }
}
