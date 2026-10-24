//! A person's app settings as a file (MB-366, epic MB-364; James, thread 4841 [5609], [5610], [5626]).
//! Core keeps each person's `app.*` keys, and every app (Mac, iPhone, iPad) follows them; the file
//! `~/.config/pointman/app.toml` is a copy kept in step, to read and edit like Ghostty's or Neovim's.
//! Keys are dotted (`app.panes.terminal.on_exit`); in the file, `app.` is left off and the rest are TOML
//! tables (`[panes.terminal]` `on_exit = "retry"`).
//!
//! Core keeps the values as they come, without a list (James, thread 649 [7053]): the list of every setting,
//! settings/app.toml and keys/keys.toml, is built in here, and everything is checked here before it's sent
//! (its type and values, the keys' form, a clash between keys, a theme there's no file for).
//!
//! The file shows every key: the ones the person set as values, the others commented out with their
//! defaults, each with its doc from the list. Uncommenting a line sets it; taking a line out puts the
//! key back to its default.
//!
//! Keeping it in step is a three-way merge: what the file says now, what was last written to it (kept
//! beside the node's state as `app.toml.synced`), and core. What changed in the file since it was last
//! written goes to core (only those keys, so a change made in the app meanwhile stays); then the file is
//! written again from core. A file with no record of being written (made by hand) sends only the keys it
//! sets that differ from core, never takes one back to its default.
//!
//! A setting can differ by device (James, thread 7945 [8125], [8128], [8129]; docs/dev/config.md, "Per device
//! and per group"): core keeps each value on a layer, and the node writes each layer's file beside app.toml,
//! `app.<on>.toml` for a built-in group (`mobile`, `desktop`), one of yours (app.toml's `[groups]`) or a
//! device, holding only the keys set on it. Each is kept in step as app.toml is, and an edit of one goes to
//! core with its `on`. A device reads app.toml, its kind's group, the groups that hold it in their order, then
//! its own file; a later one wins, key by key.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

use crate::config;
use crate::stream::Stream;
use crate::themes;

/// Every app key starts with this; the file leaves it off.
pub const SCOPE: &str = "app.";
/// The apps' keys' settings, `app.keys.<id>` (keys/keys.toml).
pub const KEYS_SCOPE: &str = "app.keys.";

/// Every `app.*` setting but the keys: its type, default and doc (settings/app.toml).
pub const LIST: &str = include_str!("../../settings/app.toml");
/// Every action of the apps' you can bind, and its keys by default (keys/keys.toml).
pub const KEYS: &str = include_str!("../../keys/keys.toml");

/// What `[groups]` is kept as in core: the setting `groups`, a list of `{name, devices}` in app.toml's order.
pub const GROUPS: &str = "groups";
/// The groups every device is in, by its kind.
pub const BUILT_IN: [&str; 2] = ["mobile", "desktop"];

/// The settings files' folder: `$XDG_CONFIG_HOME/pointman`, else `~/.config/pointman`.
pub fn folder() -> PathBuf {
    config::config_dir()
}

/// A layer's file: app.toml for every device (`None`), else `app.<on>.toml`, a group's or a device's.
pub fn file_name(on: Option<&str>) -> String {
    on.map_or_else(|| "app.toml".to_string(), |on| format!("app.{on}.toml"))
}

/// What was last written to a layer's file, kept with the node's state: the merge's base.
pub fn synced_file(state_dir: &Path, on: Option<&str>) -> PathBuf {
    state_dir.join(format!("{}.synced", file_name(on)))
}

/// One setting of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub key: String,
    pub kind: String,
    pub values: Vec<String>,
    pub default: Value,
    pub doc: String,
    /// a number's least and most
    pub min: Option<f64>,
    pub max: Option<f64>,
}

#[derive(Deserialize)]
struct List {
    setting: Vec<Setting>,
}

#[derive(Deserialize)]
struct Setting {
    key: String,
    #[serde(rename = "type")]
    kind: String,
    default: toml::Value,
    doc: String,
    #[serde(default)]
    values: Vec<String>,
    min: Option<f64>,
    max: Option<f64>,
}

/// An action of keys/keys.toml.
#[derive(Debug, Deserialize)]
pub struct Action {
    pub id: String,
    pub name: String,
    pub keys: Vec<String>,
    pub doc: String,
    #[serde(default)]
    pub several: bool,
}

#[derive(Deserialize)]
struct Actions {
    action: Vec<Action>,
}

/// keys/keys.toml's actions, in its order (a clash is said in it).
pub fn actions() -> &'static [Action] {
    static ACTIONS: OnceLock<Vec<Action>> = OnceLock::new();
    ACTIONS.get_or_init(|| toml::from_str::<Actions>(KEYS).expect("keys/keys.toml, built in, parses").action)
}

/// Every setting, sorted: settings/app.toml's, and `app.keys.<id>` for each action of keys/keys.toml.
pub fn all() -> &'static [Key] {
    static ALL: OnceLock<Vec<Key>> = OnceLock::new();
    ALL.get_or_init(|| {
        let list: List = toml::from_str(LIST).expect("settings/app.toml, built in, parses");
        let mut out: Vec<Key> = list
            .setting
            .into_iter()
            .map(|s| Key {
                default: serde_json::to_value(&s.default).unwrap_or(Value::Null),
                key: s.key,
                kind: s.kind,
                values: s.values,
                doc: s.doc,
                min: s.min,
                max: s.max,
            })
            .collect();
        out.extend(actions().iter().map(|a| Key {
            key: format!("{KEYS_SCOPE}{}", a.id),
            kind: "keys".into(),
            values: vec![],
            default: json!(a.keys),
            doc: format!("{}: {}.", a.name, a.doc),
            min: None,
            max: None,
        }));
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    })
}

/// A key's value in core's config: what's set, else its default (core no longer fills those in).
pub fn value<'a>(config: &'a Value, k: &'a Key) -> &'a Value {
    match config["values"].get(&k.key) {
        Some(v) if is_set(config, &k.key) => v,
        _ => &k.default,
    }
}

/// Whether the person set `key` (core's `set`; else whether `values` has it).
pub fn is_set(config: &Value, key: &str) -> bool {
    match config["set"].as_array() {
        Some(set) => set.iter().any(|s| s == key),
        None => config["values"].get(key).is_some_and(|v| !v.is_null()),
    }
}

/// A key typed on the command line: `app.panes.terminal.on_exit`, or the same without `app.`.
pub fn find<'a>(keys: &'a [Key], typed: &str) -> Result<&'a Key, String> {
    let typed = typed.trim();
    if let Some(k) = keys.iter().find(|k| k.key == typed || k.key.strip_prefix(SCOPE) == Some(typed)) {
        return Ok(k);
    }
    if typed.starts_with("node.") {
        // node.extensions.<id>.* are this machine's files (cli/settings.rs routes them before this)
        return Err(format!("{typed} is a node setting: those go in each machine's node.toml (MB-368), not here yet"));
    }
    let last = typed.rsplit('.').next().unwrap_or(typed);
    let near: Vec<&str> = keys.iter().map(|k| k.key.as_str()).filter(|k| k.rsplit('.').next() == Some(last)).collect();
    Err(match near.as_slice() {
        [] => format!("no setting {typed}: `pointman config list --docs` lists them"),
        _ => format!("no setting {typed}; did you mean {}?", near.join(" or ")),
    })
}

/// A value typed on the command line, as the key's type takes it: an enum's or a string's as it is,
/// true/false (yes/no, on/off) for a bool, a number for a number; else JSON if it parses. Then [`check`]ed.
pub fn coerce(key: &Key, typed: &str) -> Result<Value, String> {
    check(key, &typed_value(key, typed)?)
}

fn typed_value(key: &Key, typed: &str) -> Result<Value, String> {
    let t = typed.trim();
    match key.kind.as_str() {
        "enum" => {
            if key.values.is_empty() || key.values.iter().any(|v| v == t) {
                Ok(json!(t))
            } else {
                Err(format!("{}: one of {}", key.key, key.values.join(", ")))
            }
        }
        "string" | "str" => Ok(json!(typed)),
        // agents' handles: "loupe,cairn", "@loupe @cairn", a JSON list, or "" / "none" for none
        "handles" => {
            if t.starts_with('[') {
                return serde_json::from_str::<Vec<String>>(t)
                    .map(|v| json!(v.iter().map(|h| h.trim_start_matches('@')).collect::<Vec<_>>()))
                    .map_err(|_| format!("{}: handles, like loupe,cairn", key.key));
            }
            if t.is_empty() || t == "none" {
                return Ok(json!([]));
            }
            let handles: Vec<&str> = t
                .split(|c: char| c == ',' || c.is_whitespace())
                .map(|h| h.trim_start_matches('@'))
                .filter(|h| !h.is_empty())
                .collect();
            if handles.iter().all(|h| h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) {
                Ok(json!(handles))
            } else {
                Err(format!("{}: handles, like loupe,cairn", key.key))
            }
        }
        "bool" | "boolean" => match t.to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Ok(json!(true)),
            "false" | "no" | "off" | "0" => Ok(json!(false)),
            _ => Err(format!("{}: true or false", key.key)),
        },
        "int" | "integer" => t.parse::<i64>().map(|n| json!(n)).map_err(|_| format!("{}: a whole number", key.key)),
        "number" | "float" => {
            let range = match (key.min, key.max) {
                (Some(lo), Some(hi)) => format!(" from {lo} to {hi}"),
                _ => String::new(),
            };
            let n = t.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(|| format!("{}: a number{range}", key.key))?;
            if key.min.is_some_and(|lo| n < lo) || key.max.is_some_and(|hi| n > hi) {
                return Err(format!("{}: a number{range}, not {t}", key.key));
            }
            Ok(json!(n))
        }
        // Today's sections in order: "rings,todos,ext:rota/accounts", a JSON list, or "" / "none" for none; an
        // `enums`' values the same way ("projects,channels")
        "sections" | "enums" => {
            if t.starts_with('[') {
                let like = match key.kind.as_str() {
                    "sections" => "sections, like rings,needs_you,todos".to_string(),
                    _ => format!("any of {}, like {}", key.values.join(", "), key.values.join(",")),
                };
                return serde_json::from_str::<Vec<String>>(t)
                    .map(|v| json!(v))
                    .map_err(|_| format!("{}: {like}", key.key));
            }
            if t.is_empty() || t == "none" {
                return Ok(json!([]));
            }
            Ok(json!(t.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).collect::<Vec<_>>()))
        }
        // an action's keys (keys/keys.toml): "cmd+d", "cmd+d,opt+cmd+d", a JSON list, or "" / "none" for none
        "keys" => {
            let typed: Vec<String> = if t.starts_with('[') {
                serde_json::from_str(t).map_err(|_| format!("{}: keys, like cmd+d", key.key))?
            } else if t.is_empty() || t == "none" {
                vec![]
            } else {
                t.split(|c: char| c == ',' || c.is_whitespace()).filter(|k| !k.is_empty()).map(String::from).collect()
            };
            Ok(json!(typed))
        }
        // `auto`, or a theme's id ([`check`] says whether there's one by that name)
        "theme" => {
            let id = t.to_ascii_lowercase();
            let ok = id == "auto"
                || (id.len() >= 2
                    && id.len() <= 32
                    && id.starts_with(|c: char| c.is_ascii_lowercase())
                    && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'));
            if ok { Ok(json!(id)) } else { Err(format!("{}: auto, or a theme's id like miami", key.key)) }
        }
        // the sidebar's groups of channels: JSON only
        "channel_groups" => serde_json::from_str(t).map_err(|_| {
            format!("{}: JSON, like [{{\"name\": \"Work\", \"channels\": [3, 5]}}] ([] for none)", key.key)
        }),
        _ => Ok(serde_json::from_str(t).unwrap_or_else(|_| json!(typed))),
    }
}

/// What core keeps of a value (James, thread 649 [7053]): a list of at most this many strings, …
const MOST_ITEMS: usize = 64;
/// … each of at most this many characters; a string of at most [`LONGEST`].
const LONGEST_ITEM: usize = 200;
const LONGEST: usize = 2000;
/// Or a list of at most [`MOST_ITEMS`] tables (thread 649 [11146]), each of at most this many keys …
const MOST_FIELDS: usize = 16;
/// … each shaped like a part of a setting's name, of at most this many characters ([`field_name`]).
const LONGEST_FIELD: usize = 32;
/// A sidebar group's name, once trimmed: at most this many characters.
const LONGEST_GROUP: usize = 64;

/// A value for `k` (null: back to its default), checked as core checked it while it kept the list
/// (person_config.check, its words), and as core kept it: handles lowercase and sorted, a number a float,
/// keys as core's keybindings writes them. A theme is `auto`, a built-in one or one in your themes folder.
pub fn check(k: &Key, v: &Value) -> Result<Value, String> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let key = &k.key;
    let out = match k.kind.as_str() {
        "bool" => v.as_bool().map(Value::Bool).ok_or_else(|| format!("{key} is true or false, not {v}"))?,
        "enum" => match v.as_str() {
            Some(s) if k.values.iter().any(|x| x == s) => v.clone(),
            _ => return Err(format!("{key} is one of {}, not {v}", k.values.join(", "))),
        },
        "handles" => {
            let Some(list) = strings(v) else { return Err(format!("{key} is a list of handles, like [\"scene\"]")) };
            let mut out: Vec<String> = list
                .iter()
                .map(|h| h.trim().trim_start_matches('@').to_lowercase())
                .filter(|h| !h.is_empty())
                .collect();
            out.sort();
            out.dedup();
            json!(out)
        }
        "number" => {
            let (lo, hi) = (k.min.unwrap_or(f64::MIN), k.max.unwrap_or(f64::MAX));
            match v.as_f64().filter(|n| n.is_finite() && (lo..=hi).contains(n)) {
                Some(n) => json!(n),
                None => return Err(format!("{key} is a number from {lo} to {hi}, not {v}")),
            }
        }
        "theme" => match v.as_str().filter(|s| *s == "auto" || themes::is_id(s)) {
            Some("auto") => v.clone(),
            Some(id) if known_theme(id) => v.clone(),
            Some(id) => return Err(format!("{key}: there's no theme called {id} (`pointman themes list` has them)")),
            None => return Err(format!("{key} is auto or a theme's id, like \"miami\", not {v}")),
        },
        // in the order given (never sorted), each once
        "sections" => {
            let Some(list) = strings(v) else {
                return Err(format!("{key}: a list of Today's sections, like [\"rings\", \"todos\"] ([] for none)"));
            };
            let mut out: Vec<&str> = vec![];
            for s in list {
                if !today_section(s) {
                    return Err(format!(
                        "{key}: {s:?} isn't one of Today's sections: {}, or ext:<extension>/<id>",
                        TODAY_SECTIONS.join(", ")
                    ));
                }
                if !out.contains(&s) {
                    out.push(s);
                }
            }
            json!(out)
        }
        // some of the list's values (the sidebar's folded sections), in the order given, each once
        "enums" => {
            let Some(list) = strings(v) else {
                return Err(format!("{key}: a list of any of {} ([] for none)", k.values.join(", ")));
            };
            let mut out: Vec<&str> = vec![];
            for s in list {
                if !k.values.iter().any(|x| x == s) {
                    return Err(format!("{key}: {s:?} isn't one of {}", k.values.join(", ")));
                }
                if !out.contains(&s) {
                    out.push(s);
                }
            }
            json!(out)
        }
        "channel_groups" => channel_groups(key, v)?,
        "keys" => {
            let Some(list) = strings(v) else {
                return Err(format!("{key}: a list of keys, like [\"cmd+d\"] ([] for none)"));
            };
            if list.len() > MOST_KEYS {
                return Err(format!("{key}: at most {MOST_KEYS} keys"));
            }
            let mut out: Vec<String> = vec![];
            for t in list {
                let n = normalize_key(t, alone(key)).map_err(|e| format!("{key}: {e}"))?;
                if !out.contains(&n) {
                    out.push(n);
                }
            }
            json!(out)
        }
        _ => v.clone(),
    };
    storable(key, &out)?;
    Ok(out)
}

/// Core's own sections of Today (docs/dev/today.md); an extension's is `ext:<extension>/<id>`.
pub const TODAY_SECTIONS: [&str; 4] = ["rings", "needs_you", "todos", "done"];

/// One of core's sections of Today, or an extension's: `ext:` then its id and the `[[today]]` id, as
/// manifest.py has them.
fn today_section(s: &str) -> bool {
    if TODAY_SECTIONS.contains(&s) {
        return true;
    }
    let Some((ext, id)) = s.strip_prefix("ext:").and_then(|r| r.split_once('/')) else { return false };
    let ext_ok = (2..=32).contains(&ext.len())
        && ext.starts_with(|c: char| c.is_ascii_lowercase())
        && ext.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    let id_ok = (1..=64).contains(&id.len())
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
    ext_ok && id_ok
}

/// A JSON list of strings.
fn strings(v: &Value) -> Option<Vec<&str>> {
    v.as_array()?.iter().map(Value::as_str).collect()
}

/// The sidebar's groups of channels (James, thread 649 [11146]), in order: at most 64, each a table of its
/// `name` (1 to 64 characters once trimmed, no two the same in any case), its `channels` (their ids, at most
/// 64, each in one group only, once) and whether it's `folded` (left out: not), and nothing else. As kept:
/// each name trimmed, its keys in that order.
fn channel_groups(key: &str, v: &Value) -> Result<Value, String> {
    let Some(list) = v.as_array() else {
        return Err(format!(
            "{key}: a list of groups, like [{{\"name\": \"Work\", \"channels\": [3, 5]}}] ([] for none)"
        ));
    };
    if list.len() > MOST_ITEMS {
        return Err(format!("{key}: at most {MOST_ITEMS} groups"));
    }
    let mut out = vec![];
    // each channel's group, by its id
    let mut placed: BTreeMap<u64, String> = BTreeMap::new();
    for g in list {
        let Some(g) = g.as_object() else {
            return Err(format!("{key}: each group is a table of its name, channels and folded, not {g}"));
        };
        if let Some(other) = g.keys().find(|k| !["name", "channels", "folded"].contains(&k.as_str())) {
            return Err(format!("{key}: a group has a name, its channels and whether it's folded, not {other:?}"));
        }
        let name = match g.get("name").and_then(Value::as_str).map(str::trim) {
            Some(n) if (1..=LONGEST_GROUP).contains(&n.chars().count()) => n,
            _ => {
                return Err(format!(
                    "{key}: a group's name is 1 to {LONGEST_GROUP} characters, not {}",
                    g.get("name").unwrap_or(&Value::Null)
                ))
            }
        };
        if let Some(same) =
            out.iter().filter_map(|o: &Value| o["name"].as_str()).find(|n| n.to_lowercase() == name.to_lowercase())
        {
            return Err(format!("{key}: {same:?} and {name:?} are one name: give each group its own"));
        }
        let Some(channels) = g.get("channels").and_then(Value::as_array) else {
            return Err(format!("{key}: {name}'s channels are a list of their ids, like [3, 5]"));
        };
        if channels.len() > MOST_ITEMS {
            return Err(format!("{key}: {name} has more than {MOST_ITEMS} channels"));
        }
        for c in channels {
            let Some(id) = c.as_u64().filter(|id| *id > 0) else {
                return Err(format!("{key}: {name}'s channels are their ids, whole numbers like 3, not {c}"));
            };
            if let Some(was) = placed.insert(id, name.to_string()) {
                return Err(match was == name {
                    true => format!("{key}: channel {id} is in {name} twice"),
                    false => format!("{key}: channel {id} is in {was} and {name}: a channel is in one group only"),
                });
            }
        }
        let mut kept = Map::from_iter([("name".to_string(), json!(name)), ("channels".to_string(), json!(channels))]);
        match g.get("folded") {
            None => {}
            Some(Value::Bool(f)) => {
                kept.insert("folded".into(), json!(f));
            }
            Some(f) => return Err(format!("{key}: {name}'s folded is true or false, not {f}")),
        }
        out.push(Value::Object(kept));
    }
    Ok(Value::Array(out))
}

/// Whether core takes the value at all (person_config.check): true or false, a finite number, a string of at
/// most 2000 characters, a list of at most 64 strings of at most 200 characters each, or a list of at most 64
/// tables ([`table`]).
fn storable(key: &str, v: &Value) -> Result<(), String> {
    let ok = match v {
        Value::Null | Value::Bool(_) => true,
        Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
        Value::String(s) => s.chars().count() <= LONGEST,
        Value::Array(items) => {
            let short = |i: &Value| i.as_str().is_some_and(|s| s.chars().count() <= LONGEST_ITEM);
            items.len() <= MOST_ITEMS && (items.iter().all(short) || items.iter().all(table))
        }
        Value::Object(_) => false,
    };
    if ok {
        return Ok(());
    }
    Err(format!(
        "{key}: core keeps true or false, a number, a string of at most {LONGEST} characters, or a list of at most \
         {MOST_ITEMS} strings of at most {LONGEST_ITEM} characters each or of at most {MOST_ITEMS} tables (their keys \
         lowercase, like a setting name's parts)"
    ))
}

/// One table of a list of them, as core keeps it: at most 16 keys ([`field_name`]), each true or false, a finite
/// number, a string of at most 200 characters, or a list of at most 64 of those; never a table in it.
fn table(v: &Value) -> bool {
    fn scalar(x: &Value) -> bool {
        match x {
            Value::Bool(_) => true,
            Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
            Value::String(s) => s.chars().count() <= LONGEST_ITEM,
            _ => false,
        }
    }
    let field = |x: &Value| scalar(x) || x.as_array().is_some_and(|l| l.len() <= MOST_ITEMS && l.iter().all(scalar));
    v.as_object().is_some_and(|t| {
        t.len() <= MOST_FIELDS && t.iter().all(|(k, x)| field_name(k) && field(x))
    })
}

/// A table's key as core takes it (shipwright, thread 649 [11364]): shaped like a part of a setting's name,
/// `[a-z][a-z0-9_]{0,31}`, so app.toml writes it bare.
fn field_name(k: &str) -> bool {
    (1..=LONGEST_FIELD).contains(&k.len())
        && k.starts_with(|c: char| c.is_ascii_lowercase())
        && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// A theme you can wear: a built-in one, or one in your themes folder (~/.config/pointman/themes/<id>.toml,
/// which the node keeps in step with your themes in core).
pub fn known_theme(id: &str) -> bool {
    themes::builtin(id).is_some() || themes::folder().join(format!("{id}.toml")).is_file()
}

/// Every change to the layer `on` checked before any goes to core: each key is on the list and its value one
/// it takes ([`check`]), `[groups]`' names ([`group_name`], app.toml only), and with these changes no two of
/// the apps' keys clash ([`clash`]) on app.toml's view or any group's or device's the layer reaches (on all of
/// them when the groups change). The changes as core keeps them, by their full keys.
pub fn checked(edits: &Map<String, Value>, layers: &Layers, on: Option<&str>) -> Result<Map<String, Value>, String> {
    let all = all();
    let mut out = Map::new();
    let mut regrouped = None;
    for (typed, v) in edits {
        if typed == GROUPS {
            if on.is_some() {
                return Err("[groups] goes in app.toml only".into());
            }
            let (value, groups) = checked_groups(v, layers)?;
            out.insert(GROUPS.into(), value);
            regrouped = Some(Layers { groups, ..layers.clone() });
            continue;
        }
        let k = find(all, typed)?;
        out.insert(k.key.clone(), check(k, v)?);
    }
    if regrouped.is_some() || out.keys().any(|k| k.starts_with(KEYS_SCOPE)) {
        // one key does one thing: what these say together with the ones kept, wherever they land
        let views = match &regrouped {
            Some(after) => after.readers(None),
            None => layers.readers(on),
        };
        let layers = regrouped.as_ref().unwrap_or(layers);
        for view in views {
            let mut bound: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (key, v) in layers.resolve(view, on, &out).iter().filter(|(k, _)| k.starts_with(KEYS_SCOPE)) {
                if let Some(keys) = strings(v) {
                    bound.insert(key[KEYS_SCOPE.len()..].to_string(), keys.into_iter().map(String::from).collect());
                }
            }
            if let Some(problem) = clash(&bound) {
                return Err(match view {
                    None => problem,
                    Some(v) => format!("on {v}: {problem}"),
                });
            }
        }
    }
    Ok(out)
}

/// Where an action's keys are taken, if only in one place: the thread list, a selected post, the sidebar, a
/// file open full size (core's keybindings.place).
pub fn key_place(action_id: &str) -> Option<&str> {
    const PLACES: [&str; 12] = [
        "list",
        "needs",
        "post",
        "sidebar",
        "files",
        "extensions",
        "trace",
        "workflows",
        "instructions",
        "voice",
        "pinned",
        "call",
    ];
    let first = action_id.split('.').next().unwrap_or_default();
    PLACES.contains(&first).then_some(first)
}

/// Whether an `app.keys.<id>`'s first key may be one on its own: a place's.
fn alone(key: &str) -> bool {
    key.strip_prefix(KEYS_SCOPE).and_then(key_place).is_some()
}

/// What's wrong with these keys (an action's id: its keys, for those you set; the rest have keys.toml's),
/// if two actions have one key, or one's key starts another's ("g" and "g>g": the second could never be
/// pressed): but for one of the `several` ones (they act only with two or more panels open) and one that
/// isn't, and for two that act in different places. Core's keybindings.clash, in its words.
pub fn clash(bound: &BTreeMap<String, Vec<String>>) -> Option<String> {
    fn kind(a: &Action) -> &str {
        if a.several { "several" } else { key_place(&a.id).unwrap_or("anywhere") }
    }
    fn share(x: &str, y: &str) -> bool {
        let place = |p: &str| key_place(p) == Some(p);
        matches!((x, y), ("several", "anywhere") | ("anywhere", "several")) || (x != y && place(x) && place(y))
    }
    fn overlap(k: &str, j: &str) -> bool {
        let (a, b): (Vec<&str>, Vec<&str>) = (k.split('>').collect(), j.split('>').collect());
        let n = a.len().min(b.len());
        a[..n] == b[..n]
    }
    let mut seen: Vec<(&str, &Action)> = vec![];
    for a in actions() {
        for k in bound.get(&a.id).unwrap_or(&a.keys) {
            for (j, other) in &seen {
                if other.id != a.id && !share(kind(a), kind(other)) && overlap(k, j) {
                    if k == j {
                        return Some(format!(
                            "{k} would be the key of both {} and {}: a key does one thing, so give one of them another \
                             (both can change at once)",
                            other.id, a.id
                        ));
                    }
                    return Some(format!(
                        "{j} for {} and {k} for {} would overlap: one starts the other, so the longer could never be \
                         pressed; give one of them another (both can change at once)",
                        other.id, a.id
                    ));
                }
            }
            seen.push((k, a));
        }
    }
    None
}

const MODIFIERS: [&str; 4] = ["ctrl", "opt", "shift", "cmd"];
const MOST_KEYS: usize = 4;

/// A key or a sequence as core keeps it (core's keybindings.normalize, the same messages): each key's
/// modifiers in the order ctrl, opt, shift, cmd, then the key (a lowercase letter, a digit, a punctuation key
/// or a name); a sequence's keys joined by ">" ("ctrl+w>h"), at most 3. The first starts with ctrl, opt or
/// cmd or is f1 to f12, so it never takes what's typed, unless it's a place's (`alone`).
pub fn normalize_key(trigger: &str, alone: bool) -> Result<String, String> {
    let t = trigger.trim();
    if t.is_empty() {
        return Err("a key, like cmd+d".into());
    }
    let steps: Vec<&str> = t.split('>').collect();
    if steps.len() > 3 {
        return Err(format!("{t}: at most 3 keys one after the other"));
    }
    let mut out = vec![];
    for (i, step) in steps.iter().enumerate() {
        out.push(key_step(t, step, alone || i > 0)?);
    }
    Ok(out.join(">"))
}

fn key_step(t: &str, step: &str, alone: bool) -> Result<String, String> {
    const NAMED: [&str; 13] = ["up", "down", "left", "right", "enter", "escape", "tab", "space", "delete", "home", "end", "pageup", "pagedown"];
    const PUNCTUATION: &str = "`-=[]\\;',./";
    if step.is_empty() {
        return Err(format!("{t}: > joins the keys of a sequence, with a key on each side"));
    }
    if step.ends_with('+') {
        return Err(format!("{t}: + joins a key's parts; for the key + is on, write shift and ="));
    }
    let mut parts: Vec<&str> = step.split('+').collect();
    let key = parts.pop().unwrap_or_default();
    let mut seen: Vec<&str> = vec![];
    for m in parts {
        if !MODIFIERS.contains(&m) {
            return Err(format!("{t}: {} isn't a modifier (ctrl, opt, shift or cmd)", if m.is_empty() { "nothing" } else { m }));
        }
        if seen.contains(&m) {
            return Err(format!("{t}: {m} is there twice"));
        }
        seen.push(m);
    }
    let one = (key.chars().count() == 1).then(|| key.chars().next().unwrap());
    let function = key.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n) && key == format!("f{n}"));
    let ok = NAMED.contains(&key)
        || function
        || one.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || PUNCTUATION.contains(c));
    if !ok {
        if one.is_some_and(|c| c.is_uppercase()) {
            return Err(format!("{t}: a letter is lowercase; add shift for a capital"));
        }
        let what = if key.is_empty() { "nothing" } else { key };
        return Err(format!("{t}: {what} isn't a key (a letter, a digit, one of {PUNCTUATION} or a name like up, enter, escape, f1)"));
    }
    if !alone && !function && !seen.iter().any(|m| ["ctrl", "opt", "cmd"].contains(m)) {
        return Err(format!(
            "{t}: a key starts with ctrl, opt or cmd (or is f1 to f12), so it never takes what you type (only the keys of the thread list, a post, the sidebar or a file can be one on its own)"
        ));
    }
    let mut out: Vec<&str> = MODIFIERS.iter().copied().filter(|m| seen.contains(m)).collect();
    out.push(key);
    Ok(out.join("+"))
}

/// A value as TOML writes it (`"close"`, `true`, `3`), always on one line: a string with a newline in it
/// is a basic string with `\n`, never a `"""` block, so a commented-out default stays one comment (MB-383).
pub fn toml_value(v: &Value) -> String {
    match v {
        // JSON's escapes are TOML's, but for DEL, which TOML wants escaped too
        Value::String(s) => serde_json::to_string(s).unwrap_or_default().replace('\u{7f}', "\\u007F"),
        Value::Array(items) => format!("[{}]", items.iter().map(toml_value).collect::<Vec<_>>().join(", ")),
        Value::Object(o) if o.is_empty() => "{}".into(),
        Value::Object(o) => {
            format!(
                "{{ {} }}",
                o.iter().map(|(k, v)| format!("{} = {}", toml_key(k), toml_value(v))).collect::<Vec<_>>().join(", ")
            )
        }
        _ => v.to_string(),
    }
}

/// A key as TOML writes it: bare when it may be, else quoted.
pub fn toml_key(name: &str) -> String {
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        name.to_string()
    } else {
        toml_value(&Value::String(name.to_string()))
    }
}

/// The table a key sits in, and its name there: `app.panes.terminal.on_exit` is (`panes.terminal`,
/// `on_exit`); `app.theme` is (``, `theme`).
fn place(key: &str) -> (&str, &str) {
    let rest = key.strip_prefix(SCOPE).unwrap_or(key);
    match rest.rsplit_once('.') {
        Some((table, leaf)) => (table, leaf),
        None => ("", rest),
    }
}

/// The file for core's config (`GET /v1/me/config`): every key of the list, set ones as values, the rest
/// commented out with their defaults (from the list: core gives only what's set), each with its doc.
pub fn render(keys: &[Key], config: &Value) -> String {
    let mut out = format!(
        "# Your Pointman app settings. Core keeps them and every app follows them; this file is a copy kept\n\
         # in step. Uncomment a line to set it, take it out to go back to the default. `pointman config edit`\n\
         # sends what you change, and so does the node when you save. Every key: pointman config list --docs\n\
         # version {} (core's: leave this line)\n",
        config["version"].as_i64().unwrap_or(0)
    );
    let mut tables: BTreeMap<&str, Vec<&Key>> = BTreeMap::new();
    for k in keys.iter().filter(|k| k.key.starts_with(SCOPE)) {
        tables.entry(place(&k.key).0).or_default().push(k);
    }
    for (table, ks) in tables {
        out.push('\n');
        if !table.is_empty() {
            out.push_str(&format!("[{table}]\n"));
        }
        for k in ks {
            let mut about = format!("default {}", toml_value(&k.default));
            if k.kind == "enums" {
                about = format!("any of {}, in order; [] for none · {about}", k.values.join(" | "));
            } else if k.kind == "channel_groups" {
                about = format!("groups in order, each {{ name, channels = [their ids], folded }} · {about}");
            } else if !k.values.is_empty() {
                about = format!("{} · {about}", k.values.join(" | "));
            } else if let (Some(lo), Some(hi)) = (k.min, k.max) {
                about = format!("{lo} to {hi} · {about}");
            } else if k.kind == "theme" {
                about = format!("auto, or a theme's id · {about}");
            } else if k.kind == "keys" {
                about = format!("keys, like cmd+d or ctrl+w>h; [] for none · {about}");
            } else if k.kind == "sections" {
                about = format!("in order: {}, or ext:<extension>/<id> · {about}", TODAY_SECTIONS.join(", "));
            }
            let value = is_set(config, &k.key).then(|| &config["values"][&k.key]);
            render_key(&mut out, &k.doc, &about, place(&k.key).1, value, &k.default);
        }
    }
    out
}

/// One key in a settings file (app.toml, an extension's config.toml): its doc, `# (about)`, then the
/// line itself, as `value` when it's set, else commented out with `shown` (its default).
pub fn render_key(out: &mut String, doc: &str, about: &str, leaf: &str, value: Option<&Value>, shown: &Value) {
    for line in doc.lines().filter(|l| !l.trim().is_empty()) {
        out.push_str(&format!("# {}\n", line.trim()));
    }
    out.push_str(&format!("# ({about})\n"));
    match value {
        Some(v) => out.push_str(&format!("{leaf} = {}\n", toml_value(v))),
        None => out.push_str(&format!("# {leaf} = {}\n", toml_value(shown))),
    }
}

/// app.toml's `[groups]`: each group's name and its devices, in order.
pub type Groups = Vec<(String, Vec<String>)>;

/// Your settings as core keeps them, layer by layer (`GET …/config?layers=1`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layers {
    pub version: i64,
    /// Each layer's own values: app.toml's (`None`) first, then the groups' and devices' that have any.
    pub layers: Vec<(Option<String>, Map<String, Value>)>,
    /// app.toml's `[groups]`, in its order (a later group wins).
    pub groups: Groups,
    /// Your devices, each with its kind (`mobile` or `desktop`).
    pub devices: Vec<(String, String)>,
}

impl Layers {
    /// From core's answer to `?layers=1`.
    pub fn of(config: &Value) -> Result<Layers, String> {
        let Some(list) = config["layers"].as_array() else {
            return Err("core's settings came without their layers (`?layers=1`): core is older than this node".into());
        };
        let mut layers = vec![(None, Map::new())];
        for l in list {
            let values = l["values"].as_object().cloned().unwrap_or_default();
            match l["on"].as_str() {
                None => layers[0].1 = values,
                Some(on) => layers.push((Some(on.to_string()), values)),
            }
        }
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let name = |v: &Value| v["name"].as_str().map(String::from);
        let names = |v: &Value| list(v).iter().filter_map(Value::as_str).map(String::from).collect();
        Ok(Layers {
            version: version(config),
            layers,
            groups: list(&config[GROUPS]).iter().filter_map(|g| Some((name(g)?, names(&g["devices"])))).collect(),
            devices: list(&config["devices"])
                .iter()
                .filter_map(|d| Some((name(d)?, d["kind"].as_str().unwrap_or("desktop").to_string())))
                .collect(),
        })
    }

    /// A layer's own values, if it has any (app.toml's always).
    pub fn layer(&self, on: Option<&str>) -> Option<&Map<String, Value>> {
        self.layers.iter().find(|(o, v)| o.as_deref() == on && (on.is_none() || !v.is_empty())).map(|(_, v)| v)
    }

    /// `groups` as core keeps it.
    pub fn groups_value(&self) -> Value {
        Value::Array(self.groups.iter().map(|(name, devices)| json!({"name": name, "devices": devices})).collect())
    }

    fn kind(&self, device: &str) -> Option<&str> {
        self.devices.iter().find(|(d, _)| d == device).map(|(_, k)| k.as_str())
    }

    /// Whether `on` is a layer you can set: a built-in group, one of yours, or one of your devices.
    pub fn known(&self, on: &str) -> bool {
        BUILT_IN.contains(&on) || self.groups.iter().any(|(g, _)| g == on) || self.kind(on).is_some()
    }

    /// Every name `on` can be, for a message: the built-in groups, yours, then your devices.
    pub fn names(&self) -> String {
        let groups = BUILT_IN.iter().map(|g| g.to_string()).chain(self.groups.iter().map(|(g, _)| g.clone()));
        groups.chain(self.devices.iter().map(|(d, _)| d.clone())).collect::<Vec<_>>().join(", ")
    }

    /// The layers a device or a group reads, first to last (core's person_config.chain): app.toml, then for a
    /// device its kind's group, the groups that hold it in their order and its own; for a group, that group.
    pub fn chain<'a>(&'a self, view: Option<&'a str>) -> Vec<Option<&'a str>> {
        let Some(v) = view else { return vec![None] };
        let Some(kind) = self.kind(v) else { return vec![None, Some(v)] };
        let mut out = vec![None, Some(kind)];
        out.extend(self.groups.iter().filter(|(_, ds)| ds.iter().any(|d| d == v)).map(|(g, _)| Some(g.as_str())));
        out.push(Some(v));
        out
    }

    /// Every view a change on the layer `on` lands in: app.toml's, a group's or a device's that reads it.
    pub fn readers<'a>(&'a self, on: Option<&'a str>) -> Vec<Option<&'a str>> {
        let mut views: Vec<Option<&str>> = vec![None];
        views.extend(BUILT_IN.iter().map(|g| Some(*g)));
        views.extend(self.groups.iter().map(|(g, _)| Some(g.as_str())));
        views.extend(self.devices.iter().map(|(d, _)| Some(d.as_str())));
        views.into_iter().filter(|v| self.chain(*v).contains(&on)).collect()
    }

    /// What `view` ends up with, key by key, once `edits` are made on the layer `on` (null takes a key off it).
    pub fn resolve(&self, view: Option<&str>, on: Option<&str>, edits: &Map<String, Value>) -> Map<String, Value> {
        let mut out = Map::new();
        for layer in self.chain(view) {
            let mut own = self.layer(layer).cloned().unwrap_or_default();
            if layer == on {
                for (k, v) in edits.iter().filter(|(k, _)| k.starts_with(SCOPE)) {
                    if v.is_null() {
                        own.remove(k);
                    } else {
                        own.insert(k.clone(), v.clone());
                    }
                }
            }
            out.extend(own);
        }
        out
    }
}

/// A group's name of yours: 1 to 32 lowercase letters, digits and `-`, and not a built-in group's or a device's.
pub fn group_name(name: &str, layers: &Layers) -> Result<(), String> {
    if !a_name(name) {
        return Err(format!("[groups]: {name:?} isn't a group's name: 1 to 32 lowercase letters, digits and -"));
    }
    if BUILT_IN.contains(&name) {
        return Err(format!("[groups]: {name} is built in (your {}): give your group another name", kinds(name)));
    }
    if layers.kind(name).is_some() {
        return Err(format!("[groups]: {name} is one of your devices: give the group another name"));
    }
    Ok(())
}

/// A group's or a device's name as core takes it: 1 to 32 lowercase letters, digits and `-`.
fn a_name(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn kinds(group: &str) -> &'static str {
    if group == "mobile" { "iPhones and iPads" } else { "Macs and Linux machines" }
}

/// `[groups]` as core keeps it (null: none), each name checked ([`group_name`]); and the groups it makes.
fn checked_groups(v: &Value, layers: &Layers) -> Result<(Value, Groups), String> {
    let mut out = vec![];
    for g in v.as_array().into_iter().flatten() {
        let name = g["name"].as_str().unwrap_or_default();
        group_name(name, layers)?;
        let devices: Option<Vec<String>> =
            g["devices"].as_array().and_then(|ds| ds.iter().map(|d| d.as_str().map(String::from)).collect());
        let Some(devices) = devices else { return Err(not_devices(name)) };
        if let Some(bad) = devices.iter().find(|d| !a_name(d)) {
            return Err(format!("[groups]: {bad:?} in {name} isn't a device's name (as in pane addresses: macbook-pro-3)"));
        }
        out.push((name.to_string(), devices));
    }
    let value = match out.is_empty() {
        true => Value::Null,
        false => Layers { groups: out.clone(), ..Layers::default() }.groups_value(),
    };
    Ok((value, out))
}

fn not_devices(group: &str) -> String {
    format!("[groups]: {group} is a list of your devices' names, like [\"macbook-pro-3\", \"nixos\"]")
}

/// app.toml: the layer for every device, as [`render`] writes it, then your groups.
pub fn render_app(layers: &Layers) -> String {
    let own = layers.layer(None).cloned().unwrap_or_default();
    let set: Vec<&String> = own.keys().collect();
    let mut out = render(all(), &json!({"version": layers.version, "values": own, "set": set}));
    out.push_str(
        "\n# Your own groups of devices: each one's file, app.<group>.toml, is read after app.mobile.toml or\n\
         # app.desktop.toml and before a device's own, a later group winning. A name is 1 to 32 lowercase letters,\n\
         # digits and -.\n",
    );
    if !layers.devices.is_empty() {
        let devices: Vec<String> = layers.devices.iter().map(|(d, kind)| format!("{d} ({kind})")).collect();
        out.push_str(&format!("# Your devices: {}\n", devices.join(", ")));
    }
    out.push_str("[groups]\n");
    if layers.groups.is_empty() {
        out.push_str("# work = [\"macbook-pro-3\", \"nixos\"]\n");
    }
    for (name, devices) in &layers.groups {
        out.push_str(&format!("{} = {}\n", toml_key(name), toml_value(&json!(devices))));
    }
    out
}

/// A group's or a device's file: only the keys its layer sets (of the list), under a short header.
pub fn render_layer(layers: &Layers, on: &str) -> String {
    let who = match on {
        "mobile" | "desktop" => format!("your {} ({on})", kinds(on)),
        _ => match layers.groups.iter().find(|(g, _)| g == on) {
            Some((_, devices)) => format!("your group {on} ({})", devices.join(", ")),
            None if layers.kind(on).is_some() => format!("your device {on}"),
            None => on.to_string(),
        },
    };
    let mut out = format!(
        "# Your Pointman app settings for {who}, read on top of app.toml (config.md, \"Per device and per\n\
         # group\"). Only the keys set here: take a line out to go back to what's under it. `pointman config\n\
         # list --on {on}` shows what it ends up with. Every key: pointman config list --docs\n\
         # version {} (core's: leave this line)\n",
        layers.version
    );
    let mut tables: BTreeMap<&str, Vec<(&str, &Value)>> = BTreeMap::new();
    for (k, v) in layers.layer(Some(on)).into_iter().flatten().filter(|(k, _)| all().iter().any(|x| &x.key == *k)) {
        let (table, leaf) = place(k);
        tables.entry(table).or_default().push((leaf, v));
    }
    for (table, keys) in tables {
        out.push('\n');
        if !table.is_empty() {
            out.push_str(&format!("[{table}]\n"));
        }
        for (leaf, v) in keys {
            out.push_str(&format!("{leaf} = {}\n", toml_value(v)));
        }
    }
    out
}

/// What a layer's file sets: its keys (dotted, with `app.`) and, in app.toml, `[groups]` as core keeps it
/// ([`GROUPS`], in the order it's written); `[groups]` anywhere else is a mistake. A value that is itself a
/// table is taken whole when its key is one of `known` (an object-valued setting); otherwise its keys are read
/// as deeper settings.
pub fn parse(text: &str, known: &[Key], on: Option<&str>) -> Result<Map<String, Value>, String> {
    let mut table: toml::Table = toml::from_str(text).map_err(|e| format!("isn't valid TOML: {e}"))?;
    let groups = table.remove(GROUPS);
    let mut out = Map::new();
    fn walk(prefix: &str, t: &toml::Table, known: &[Key], out: &mut Map<String, Value>) {
        for (k, v) in t {
            let key = format!("{prefix}{k}");
            match v {
                toml::Value::Table(inner) if !known.iter().any(|x| x.key == key) => {
                    walk(&format!("{key}."), inner, known, out);
                }
                _ => {
                    out.insert(key, serde_json::to_value(v).unwrap_or(Value::Null));
                }
            }
        }
    }
    walk(SCOPE, &table, known, &mut out);
    if groups.is_some() {
        if on.is_some() {
            return Err("[groups] goes in app.toml only".into());
        }
        out.insert(GROUPS.into(), groups_written(text)?);
    }
    Ok(out)
}

/// app.toml's `[groups]` in the order it's written (toml's tables are sorted; toml_edit's keep their order).
fn groups_written(text: &str) -> Result<Value, String> {
    let doc: toml_edit::DocumentMut =
        text.parse().map_err(|e: toml_edit::TomlError| format!("isn't valid TOML: {e}"))?;
    let Some(table) = doc.get(GROUPS).and_then(toml_edit::Item::as_table_like) else {
        return Err("[groups] is a table: each group's name = its devices, like work = [\"nixos\"]".into());
    };
    let mut out = vec![];
    for (name, item) in table.iter() {
        let devices: Option<Vec<&str>> = item.as_array().and_then(|a| a.iter().map(toml_edit::Value::as_str).collect());
        let Some(devices) = devices else { return Err(not_devices(name)) };
        out.push(json!({"name": name, "devices": devices}));
    }
    Ok(Value::Array(out))
}

/// What to send core for a layer's file: each key whose value changed since `base` (what was last written),
/// and `null` for each key the file stopped setting. With no base (a file made by hand), the keys it sets
/// whose value isn't the layer's (or, with `defaults`, app.toml's, the default for one not set), and nothing
/// taken off.
pub fn changes(
    now: &Map<String, Value>,
    base: Option<&Map<String, Value>>,
    layer: &Map<String, Value>,
    defaults: bool,
) -> Map<String, Value> {
    let mut out = Map::new();
    match base {
        Some(base) => {
            for (k, v) in now {
                if base.get(k) != Some(v) {
                    out.insert(k.clone(), v.clone());
                }
            }
            for k in base.keys() {
                if !now.contains_key(k) {
                    out.insert(k.clone(), Value::Null);
                }
            }
        }
        None => {
            for (k, v) in now {
                let current = match all().iter().find(|x| &x.key == k) {
                    Some(x) if defaults => Some(layer.get(k).unwrap_or(&x.default)),
                    _ => layer.get(k),
                };
                if current != Some(v) {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
    }
    out
}

/// Where a person's config is kept: core, as the CLI or the node reaches it.
pub(crate) trait Store {
    /// `GET` the config: app.toml's view, or with a query (`layers=1`, `on=<device or group>`).
    async fn get(&self, query: Option<(&str, &str)>) -> Result<Value, String>;
    /// `PUT` the changed keys on the layer `on` at a version.
    async fn put(&self, version: i64, values: &Map<String, Value>, on: Option<&str>) -> Result<Put, String>;
}

pub enum Put {
    Done,
    /// Another change got there first: core's config now.
    Stale(Value),
    /// Core's 400, in its words (a name that's no group or device of yours, …).
    Refused(String),
}

/// Core's layers, each as it's kept.
pub(crate) async fn layers(store: &impl Store) -> Result<Layers, String> {
    Layers::of(&store.get(Some(("layers", "1"))).await?)
}

/// Sends `values` on the layer `on` at `version`, again once at the current one when another change got there
/// first.
pub(crate) async fn put(
    store: &impl Store,
    version: i64,
    values: &Map<String, Value>,
    on: Option<&str>,
) -> Result<Put, String> {
    match store.put(version, values, on).await? {
        Put::Stale(current) => match store.put(self::version(&current), values, on).await? {
            Put::Stale(_) => Err("core's config kept changing while this was sent: try again".into()),
            done => Ok(done),
        },
        done => Ok(done),
    }
}

/// What a sync did, file by file (each by its name: app.toml, app.mobile.toml, …).
#[derive(Debug, Default, PartialEq)]
pub struct Synced {
    /// The keys sent from each file, and what to.
    pub sent: Vec<(String, Map<String, Value>)>,
    /// The files (re)written from core.
    pub wrote: Vec<String>,
    /// The files taken away, their layer gone from core.
    pub removed: Vec<String>,
    /// The files with changes that weren't sent (`send` false), left as they are.
    pub kept: Vec<String>,
    /// The files whose changes were refused, here or by core, left as they are: and why.
    pub refused: Vec<(String, String)>,
}

/// The layers to keep a file for, app.toml's first: every one core has, and every one with a file (or a record
/// of one), so a file made by hand is sent and one whose layer has gone is taken away. The built-in groups,
/// yours and your devices in that order, then any others.
pub fn ons(layers: &Layers, dir: &Path, state: &Path) -> Vec<Option<String>> {
    fn named(dir: &Path, suffix: &str) -> Vec<String> {
        let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
        entries
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let on = name.strip_prefix("app.")?.strip_suffix(suffix)?;
                (!on.is_empty()).then(|| on.to_string())
            })
            .collect()
    }
    let mut found: std::collections::BTreeSet<String> =
        layers.layers.iter().filter_map(|(on, _)| on.clone()).collect();
    found.extend(named(dir, ".toml"));
    found.extend(named(state, ".toml.synced"));
    let order = BUILT_IN.iter().copied().chain(layers.groups.iter().map(|(g, _)| g.as_str()));
    let order: Vec<String> = order.chain(layers.devices.iter().map(|(d, _)| d.as_str())).map(String::from).collect();
    let mut out = vec![None];
    out.extend(order.into_iter().filter(|on| found.remove(on)).map(Some));
    out.extend(found.into_iter().map(Some));
    out
}

/// One layer's file against core: the changes to send, and the file and its record as they are.
pub struct Plan {
    pub on: Option<String>,
    pub file: PathBuf,
    synced: PathBuf,
    pub edits: Map<String, Value>,
    text: Option<String>,
    base_text: Option<String>,
}

/// What [`Plan::finish`] did to the file.
#[derive(Debug, PartialEq)]
pub enum Finished {
    Same,
    Wrote,
    Removed,
}

/// Reads a layer's file and what was last written to it, and works out what changed in it (no calls).
pub fn plan(layers: &Layers, dir: &Path, state: &Path, on: Option<&str>) -> Result<Plan, String> {
    let (file, synced) = (dir.join(file_name(on)), synced_file(state, on));
    let text = std::fs::read_to_string(&file).ok();
    let base_text = std::fs::read_to_string(&synced).ok();
    let mut edits = Map::new();
    if let Some(text) = &text {
        let now = parse(text, all(), on).map_err(|e| format!("{}: {e}", file.display()))?;
        // a record that doesn't parse is as good as none
        let base = base_text.as_deref().and_then(|b| parse(b, all(), on).ok());
        let mut current = layers.layer(on).cloned().unwrap_or_default();
        if on.is_none() {
            current.insert(GROUPS.into(), layers.groups_value());
        }
        edits = changes(&now, base.as_ref(), &current, on.is_none());
    }
    Ok(Plan { on: on.map(String::from), file, synced, edits, text, base_text })
}

impl Plan {
    /// What the file changed, [`checked`] before anything is sent (core keeps what it's given), its name a
    /// group's or a device's: the changes to send.
    pub fn check(&self, layers: &Layers) -> Result<Map<String, Value>, String> {
        let on = self.on.as_deref();
        if let Some(on) = on.filter(|on| !layers.known(on)) {
            return Err(format!(
                "{}: there's no group or device called {on} (yours: {}); a group is named in app.toml's [groups]",
                self.file.display(),
                layers.names()
            ));
        }
        checked(&self.edits, layers, on).map_err(|e| format!("{}: {e}", self.file.display()))
    }

    /// The file and its record written from core's layers, unless `keep` (changes not sent stay in it). A
    /// group's or a device's file whose layer core no longer has is taken away with its record, if it was
    /// written here (one made by hand stays).
    pub fn finish(&self, layers: &Layers, keep: bool) -> Result<Finished, String> {
        if keep {
            return Ok(Finished::Same);
        }
        let fresh = match self.on.as_deref() {
            None => render_app(layers),
            Some(on) if layers.layer(Some(on)).is_some() => render_layer(layers, on),
            Some(_) if self.base_text.is_none() => return Ok(Finished::Same),
            Some(_) => {
                remove(&self.synced)?;
                if self.text.is_none() {
                    return Ok(Finished::Same);
                }
                remove(&self.file)?;
                return Ok(Finished::Removed);
            }
        };
        let wrote = self.text.as_deref() != Some(fresh.as_str());
        if wrote {
            write(&self.file, &fresh)?;
        }
        if self.base_text.as_deref() != Some(fresh.as_str()) {
            write(&self.synced, &fresh)?;
        }
        Ok(if wrote { Finished::Wrote } else { Finished::Same })
    }
}

fn remove(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("removing {}: {e}", path.display())),
        _ => Ok(()),
    }
}

fn version(config: &Value) -> i64 {
    config["version"].as_i64().unwrap_or(0)
}

/// Keeps every layer's file in `dir` in step with core: what changed in each since it was last written is
/// checked and goes to core with its `on` (app.toml's first, as it names the groups), then each is written
/// again from core, and a group's or a device's whose layer has gone is taken away. A file whose changes are
/// refused (a mistake in it, a name that's no group or device of yours) is left as it is, and the rest go on.
/// With `send` false, a file's changes stay in it, and it's rewritten only if it has none. Returns core's
/// layers, and what happened.
pub(crate) async fn sync(
    store: &impl Store,
    dir: &Path,
    state: &Path,
    send: bool,
) -> Result<(Layers, Synced), String> {
    let mut now = layers(store).await?;
    let mut did = Synced::default();
    let mut plans = vec![];
    for on in ons(&now, dir, state) {
        let name = file_name(on.as_deref());
        let p = match plan(&now, dir, state, on.as_deref()) {
            Ok(p) => p,
            Err(e) => {
                did.refused.push((name, e));
                continue;
            }
        };
        let keep = if p.edits.is_empty() {
            false
        } else if !send {
            did.kept.push(name);
            true
        } else {
            match p.check(&now) {
                Err(e) => {
                    did.refused.push((name, e));
                    true
                }
                Ok(edits) => match put(store, now.version, &edits, on.as_deref()).await? {
                    Put::Refused(e) => {
                        did.refused.push((name, format!("{}: {e}", p.file.display())));
                        true
                    }
                    _ => {
                        now = layers(store).await?;
                        did.sent.push((name, edits));
                        false
                    }
                },
            }
        };
        plans.push((p, keep));
    }
    for (p, keep) in plans {
        match p.finish(&now, keep)? {
            Finished::Wrote => did.wrote.push(file_name(p.on.as_deref())),
            Finished::Removed => did.removed.push(file_name(p.on.as_deref())),
            Finished::Same => {}
        }
    }
    Ok((now, did))
}

// ------------------------------------------------------------------------------- the node's half

const NODE_CONFIG: &str = "/v1/node/config";

/// Core as the node reaches it, over its stream: `/v1/node/config` is the config of the person who
/// approved this machine (404 until someone has). Async all through, so nothing of it outlives the node.
pub(crate) struct Node {
    pub(crate) stream: Arc<Stream>,
}

impl Node {
    pub(crate) async fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        self.call_with(method, path, &Map::new(), body).await
    }

    async fn call_with(
        &self,
        method: &str,
        path: &str,
        query: &Map<String, Value>,
        body: Option<&Value>,
    ) -> Result<(u16, Value), String> {
        let raw = body.map(serde_json::value::to_raw_value).transpose().map_err(|e| e.to_string())?;
        let reply = self
            .stream
            .call(method, path, query, &BTreeMap::new(), raw.as_deref())
            .await
            .map_err(|e| format!("{method} {path}: {e}"))?;
        let v: Value = reply.body.as_deref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        Ok((reply.status, v))
    }
}

impl Store for Node {
    async fn get(&self, query: Option<(&str, &str)>) -> Result<Value, String> {
        let query: Map<String, Value> = query.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        match self.call_with("GET", NODE_CONFIG, &query, None).await? {
            (200..=299, v) => Ok(v),
            (status, v) => Err(format!("GET {NODE_CONFIG}: {status} {}", message(&v))),
        }
    }

    async fn put(&self, version: i64, values: &Map<String, Value>, on: Option<&str>) -> Result<Put, String> {
        let mut body = json!({"version": version, "values": values});
        if let Some(on) = on {
            body["on"] = json!(on);
        }
        match self.call("PUT", NODE_CONFIG, Some(&body)).await? {
            (200..=299, _) => Ok(Put::Done),
            (409, v) => match v.pointer("/error/current").or_else(|| v.get("current")).filter(|c| c.is_object()) {
                Some(c) => Ok(Put::Stale(c.clone())),
                None => Ok(Put::Stale(self.get(None).await?)),
            },
            (400, v) => Ok(Put::Refused(message(&v))),
            (status, v) => Err(format!("PUT {NODE_CONFIG}: {status} {}", message(&v))),
        }
    }
}

/// /v1's error message, whichever way it came.
pub(crate) fn message(v: &Value) -> String {
    v.pointer("/error/message").or_else(|| v.get("message")).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// How often the node looks at the files for an edit, and the first wait after a sync that failed.
pub const LOOK_EVERY: Duration = Duration::from_secs(2);
/// The longest wait between syncs that fail (doubling from [`LOOK_EVERY`]), and the wait while core has
/// no person for this machine (404).
pub const BACK_OFF_MAX: Duration = Duration::from_secs(60);

/// Each layer's file in `dir` as it is now (its name, when it was saved, its size): one saved, made or taken
/// away changes it.
fn stamps(dir: &Path) -> Vec<(String, SystemTime, u64)> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut out: Vec<_> = entries
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let layer = name == "app.toml" || name.strip_prefix("app.").is_some_and(|n| n.ends_with(".toml"));
            let m = e.metadata().ok().filter(|_| layer)?;
            Some((name, m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
        })
        .collect();
    out.sort();
    out
}

/// The node keeps every layer's file in `dir` in step (MB-366; thread 7945): when core says the person's
/// settings changed (a `config` frame), when the stream comes up, and when a file is saved, whose changes
/// then go to core. It ends when `stop` turns true (the node's shutdown), and waits longer after each sync
/// that fails. A file whose changes are refused is said once, and left as it is until it's fixed.
pub fn follow(stream: Arc<Stream>, dir: PathBuf, state: PathBuf, mut stop: watch::Receiver<bool>) {
    let (tx, mut frames) = mpsc::unbounded_channel();
    stream.take_config_frames(tx);
    tokio::spawn(async move {
        let node = Node { stream: stream.clone() };
        // seen as a change, so a stream that's up already (connected before this started) syncs at once
        let mut up = stream.watch_up();
        up.mark_changed();
        let mut tick = tokio::time::interval(LOOK_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut seen = stamps(&dir);
        let mut said: Option<String> = None;
        // each file's refusal, said once
        let mut refused: BTreeMap<String, String> = BTreeMap::new();
        let mut wait = Duration::ZERO;
        // after a sync that failed and its wait: try again at once, not only on the next frame, connection or
        // save (a 403 just after a new token sent its key would wait for one) (MB-382's review, [6400])
        let mut again = false;
        loop {
            let why = if again {
                again = false;
                "trying again"
            } else {
                tokio::select! {
                    _ = stop.wait_for(|s| *s) => break,
                    Some(_) = frames.recv() => "core changed it",
                    Ok(()) = up.changed() => {
                        if !*up.borrow() {
                            continue;
                        }
                        "connected"
                    }
                    _ = tick.tick() => {
                        let now = stamps(&dir);
                        if now == seen {
                            continue;
                        }
                        seen = now;
                        "saved"
                    }
                }
            };
            if !stream.is_up() {
                continue;
            }
            let done = tokio::select! {
                _ = stop.wait_for(|s| *s) => break,
                done = sync(&node, &dir, &state, true) => done,
            };
            seen = stamps(&dir);
            match done {
                Ok((now, did)) => {
                    said = None;
                    wait = Duration::ZERO;
                    for (file, sent) in &did.sent {
                        info!("{file}: sent {} change(s) to core ({why})", sent.len());
                    }
                    for file in &did.wrote {
                        info!("{file}: written for version {} ({why})", now.version);
                    }
                    for file in &did.removed {
                        info!("{file}: taken away, as core has no settings on it now ({why})");
                    }
                    refused.retain(|file, _| did.refused.iter().any(|(f, _)| f == file));
                    for (file, e) in did.refused {
                        if refused.get(&file) != Some(&e) {
                            warn!("{e} (left as it is until it's fixed)");
                            refused.insert(file, e);
                        }
                    }
                }
                Err(e) => {
                    let nobody = e.contains(" 404 ");
                    wait = if nobody { BACK_OFF_MAX } else { (wait * 2).clamp(LOOK_EVERY, BACK_OFF_MAX) };
                    // said once, not on every try
                    if said.as_deref() != Some(e.as_str()) {
                        if nobody {
                            debug!("app.toml: core has no settings for this machine's person yet ({e})");
                        } else {
                            warn!("app.toml: {e} (trying again in {} s)", wait.as_secs());
                        }
                        said = Some(e);
                    }
                    tokio::select! {
                        _ = stop.wait_for(|s| *s) => break,
                        _ = tokio::time::sleep(wait) => {}
                    }
                    again = true;
                }
            }
        }
        debug!("app.toml: stopped following");
    });
}

/// Written whole and renamed over (through a symlink, to where it points).
pub fn write(path: &Path, text: &str) -> Result<(), String> {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = real.parent().ok_or_else(|| format!("{} has no folder", real.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, &real))
        .map_err(|e| format!("writing {}: {e}", real.display()))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::RefCell;

    /// A core in memory, as /v1/node/config answers since it keeps each value on its layer (thread 7945;
    /// core's person_config): `values` only what's set, null takes a key off its layer, an empty layer is left
    /// out, and `on` is a built-in group, one of yours or a device, else a 400.
    type Sent = (Option<String>, Map<String, Value>);

    pub struct Fake {
        pub layers: RefCell<Layers>,
        /// each PUT's `on` and values
        pub puts: RefCell<Vec<Sent>>,
        /// a change made elsewhere just before the next PUT
        pub race: RefCell<Option<(String, Value)>>,
    }

    impl Fake {
        pub fn new() -> Fake {
            Fake {
                layers: RefCell::new(Layers { version: 1, layers: vec![(None, Map::new())], ..Layers::default() }),
                puts: RefCell::default(),
                race: RefCell::default(),
            }
        }

        fn devices(self, devices: &[(&str, &str)]) -> Fake {
            self.layers.borrow_mut().devices = devices.iter().map(|(d, k)| (d.to_string(), k.to_string())).collect();
            self
        }

        fn apply(&self, on: Option<&str>, values: &Map<String, Value>) {
            let mut l = self.layers.borrow_mut();
            if let Some(g) = values.get(GROUPS) {
                l.groups = Layers::of(&json!({"layers": [], GROUPS: g})).unwrap().groups;
            }
            if !l.layers.iter().any(|(o, _)| o.as_deref() == on) {
                l.layers.push((on.map(String::from), Map::new()));
            }
            let own = &mut l.layers.iter_mut().find(|(o, _)| o.as_deref() == on).unwrap().1;
            for (k, v) in values.iter().filter(|(k, _)| k.starts_with(SCOPE)) {
                if v.is_null() {
                    own.remove(k);
                } else {
                    own.insert(k.clone(), v.clone());
                }
            }
            l.layers.retain(|(o, v)| o.is_none() || !v.is_empty());
            l.version += 1;
        }

        /// What `GET …?layers=1` answers.
        fn answer(&self) -> Value {
            let l = self.layers.borrow();
            let layers: Vec<Value> = l.layers.iter().map(|(on, v)| json!({"on": on, "values": v})).collect();
            let devices: Vec<Value> = l.devices.iter().map(|(d, k)| json!({"name": d, "kind": k})).collect();
            json!({"version": l.version, "values": l.layer(None), GROUPS: l.groups_value(), "layers": layers, "devices": devices})
        }

        fn values(&self, on: Option<&str>) -> Value {
            json!(self.layers.borrow().layer(on))
        }
    }

    impl Store for Fake {
        async fn get(&self, _query: Option<(&str, &str)>) -> Result<Value, String> {
            Ok(self.answer())
        }
        async fn put(&self, version: i64, values: &Map<String, Value>, on: Option<&str>) -> Result<Put, String> {
            if let Some((k, v)) = self.race.borrow_mut().take() {
                self.apply(None, &Map::from_iter([(k, v)]));
            }
            if version != self.layers.borrow().version {
                return Ok(Put::Stale(self.answer()));
            }
            if on.is_some_and(|on| !self.layers.borrow().known(on)) {
                return Ok(Put::Refused(format!("on: there's no group or device called {on:?}")));
            }
            self.puts.borrow_mut().push((on.map(String::from), values.clone()));
            self.apply(on, values);
            Ok(Put::Done)
        }
    }

    /// [`sync`], run here.
    fn sync_now(core: &Fake, dir: &Path, state: &Path, send: bool) -> Result<(Layers, Synced), String> {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(sync(core, dir, state, send))
    }

    /// Layers with only app.toml's, from a config as `GET` answers it.
    fn flat(config: &Value) -> Layers {
        Layers::of(&json!({"version": config["version"], "layers": [{"on": null, "values": config["values"]}]})).unwrap()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-appconfig-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn key(name: &str) -> &'static Key {
        find(all(), name).unwrap()
    }

    #[test]
    fn the_list_and_keys_toml_parse() {
        let all = all();
        let shape = regex::Regex::new(r"^app(\.[a-z][a-z0-9_]{0,31}){1,6}$").unwrap();
        let settings = LIST.matches("[[setting]]").count();
        assert!(settings >= 8, "{settings}");
        assert_eq!(all.len(), settings + actions().len(), "every setting once, and one per action");
        assert_eq!(actions().len(), KEYS.matches("[[action]]").count());
        let mut seen = std::collections::HashSet::new();
        for k in all {
            assert!(seen.insert(&k.key), "{} twice", k.key);
            // core takes any key of this shape (James, thread 649 [7053])
            assert!(shape.is_match(&k.key) && k.key.len() <= 128, "{} isn't a key core takes", k.key);
            assert!(
                ["enum", "enums", "bool", "number", "handles", "theme", "keys", "sections", "channel_groups"]
                    .contains(&k.kind.as_str()),
                "{}",
                k.key
            );
            assert!(!k.doc.trim().is_empty(), "{} has no doc", k.key);
            // each default is a value of its own, as core keeps it
            assert_eq!(check(k, &k.default).as_ref(), Ok(&k.default), "{}'s default", k.key);
            match k.kind.as_str() {
                "enum" | "enums" => assert!(!k.values.is_empty(), "{}", k.key),
                "number" => assert!(k.min.is_some() && k.max.is_some(), "{}", k.key),
                _ => {}
            }
        }
        assert_eq!(key("app.panes.terminal.on_exit").default, json!("close"));
        assert_eq!(key("app.keys.panels.new").default, json!(["cmd+d"]));
        assert!(key("app.keys.panels.new").doc.starts_with("New Panel: "));
        assert_eq!(key("app.keys.panels.split_right").default, json!(["ctrl+w>v"]));
        let folded = key("app.sidebar.folded");
        assert_eq!((folded.kind.as_str(), &folded.values[..], &folded.default), ("enums", &["projects".to_string(), "board".to_string()][..], &json!([])));
        assert_eq!((key("app.sidebar.groups").kind.as_str(), &key("app.sidebar.groups").default), ("channel_groups", &json!([])));
        // keys.toml's own keys don't clash
        assert_eq!(clash(&BTreeMap::new()), None);
    }

    #[test]
    fn renders_every_key_and_reads_back_only_the_set_ones() {
        let config = json!({"version": 3, "values": {"app.panes.terminal.on_exit": "retry"},
                            "set": ["app.panes.terminal.on_exit"]});
        let text = render(all(), &config);
        assert!(text.contains("[panes]\n"), "{text}");
        assert!(text.contains("[panes.terminal]\n"), "{text}");
        assert!(text.contains("# What a terminal pane does when its session ends"), "{text}");
        assert!(text.contains("# (close | retry · default \"close\")\non_exit = \"retry\"\n"), "{text}");
        // core gives only what's set: the rest are the list's defaults
        assert!(text.contains("# agents = true\n") && text.contains("# opacity = 1.0\n"), "{text}");
        assert!(text.contains("[keys.panels]\n") && text.contains("# split_right = [\"ctrl+w>v\"]\n"), "{text}");
        assert!(text.contains("# version 3 "), "{text}");
        let back = parse(&text, all(), None).unwrap();
        assert_eq!(Value::Object(back), json!({"app.panes.terminal.on_exit": "retry"}));
        assert_eq!(value(&config, key("app.panes.terminal.on_exit")), &json!("retry"));
        assert_eq!(value(&config, key("app.panes.agents")), &json!(true));
    }

    #[test]
    fn finds_and_coerces_keys_as_typed() {
        let all = all();
        assert_eq!(find(all, "panes.terminal.on_exit").unwrap().key, "app.panes.terminal.on_exit");
        assert!(find(all, "app.panes.terminal.on_exits").unwrap_err().contains("list --docs"));
        assert!(find(all, "app.terminal.on_exit").unwrap_err().contains("did you mean app.panes.terminal.on_exit"));
        let on_exit = key("app.panes.terminal.on_exit");
        assert_eq!(coerce(on_exit, "retry").unwrap(), json!("retry"));
        assert!(coerce(on_exit, "quit").unwrap_err().contains("close, retry"));
        let agents = key("app.panes.agents");
        assert_eq!(coerce(agents, "off").unwrap(), json!(false));
        assert!(coerce(agents, "maybe").is_err());
        // handles as core kept them: no @, lowercase, sorted, once each
        let blocked = key("app.panes.blocked");
        assert_eq!(coerce(blocked, "loupe, @cairn,Loupe").unwrap(), json!(["cairn", "loupe"]));
        assert_eq!(coerce(blocked, r#"["@scene"]"#).unwrap(), json!(["scene"]));
        assert_eq!(coerce(blocked, "none").unwrap(), json!([]));
        assert!(coerce(blocked, "lou pe!").is_err());
        let many: Vec<String> = (0..65).map(|n| format!("a{n}")).collect();
        assert!(coerce(blocked, &many.join(",")).unwrap_err().contains("at most 64 strings"));
    }

    #[test]
    fn numbers_keep_to_their_range_and_a_theme_is_auto_or_one_there_is() {
        // James, thread 5827 [6494]: the panes' opacity and the terminal's theme
        let opacity = key("app.panes.terminal.opacity");
        assert_eq!(coerce(opacity, "0.6").unwrap(), json!(0.6));
        assert_eq!(coerce(opacity, "1").unwrap(), json!(1.0));
        assert!(coerce(opacity, "0.05").unwrap_err().contains("from 0.1 to 1"));
        assert!(coerce(opacity, "NaN").is_err());
        assert_eq!(check(opacity, &json!(1)).unwrap(), json!(1.0), "a whole number in app.toml is a float");
        assert!(check(opacity, &json!(true)).unwrap_err().contains("is a number from 0.1 to 1, not true"));
        let theme = key("app.panes.terminal.theme");
        assert_eq!(coerce(theme, "Miami").unwrap(), json!("miami"));
        assert_eq!(coerce(theme, "auto").unwrap(), json!("auto"));
        assert!(coerce(theme, "miami!").is_err());
        assert_eq!(
            coerce(theme, "nosuch-theme").unwrap_err(),
            "app.panes.terminal.theme: there's no theme called nosuch-theme (`pointman themes list` has them)"
        );
        let text = render(all(), &json!({"version": 1, "values": {}, "set": []}));
        assert!(text.contains("(0.1 to 1 · default 1.0)"), "{text}");
        assert!(text.contains("(auto, or a theme's id · default \"auto\")"), "{text}");
    }

    #[test]
    fn todays_sections_keep_their_order_once_each() {
        // todaycore, thread 7945 [7969]: app.today.sections, core's sections and extensions'
        let k = Key {
            key: "app.today.sections".into(),
            kind: "sections".into(),
            values: vec![],
            default: json!(["rings", "needs_you", "todos", "done"]),
            doc: "Today's sections, in order.".into(),
            min: None,
            max: None,
        };
        assert_eq!(check(&k, &k.default).unwrap(), k.default);
        assert_eq!(
            coerce(&k, "todos, ext:rota/accounts rings,todos").unwrap(),
            json!(["todos", "ext:rota/accounts", "rings"]),
            "never sorted"
        );
        assert_eq!(
            coerce(&k, r#"["done", "ext:github/pr-reviews"]"#).unwrap(),
            json!(["done", "ext:github/pr-reviews"])
        );
        assert_eq!(coerce(&k, "none").unwrap(), json!([]));
        for bad in ["working", "ext:rota", "ext:Rota/accounts", "ext:rota/", "ext:r/accounts", "ext:rota/Accounts"] {
            assert!(coerce(&k, bad).unwrap_err().contains("isn't one of Today's sections"), "{bad}");
        }
        assert!(check(&k, &json!("rings")).unwrap_err().contains("a list of Today's sections"));
        let text = render(std::slice::from_ref(&k), &json!({"version": 1, "values": {}, "set": []}));
        assert!(text.contains("(in order: rings, needs_you, todos, done, or ext:<extension>/<id> · default"), "{text}");
    }

    /// James, thread 649 [11146]: the sidebar's folded sections (an `enums`) and its groups of channels (a
    /// `channel_groups`), as the CLI types them and as they're checked.
    #[test]
    fn the_sidebar_s_folds_and_groups_are_checked() {
        let folded = key("app.sidebar.folded");
        assert_eq!(coerce(folded, "board, projects,board").unwrap(), json!(["board", "projects"]), "in order, once each");
        assert_eq!(coerce(folded, r#"["projects"]"#).unwrap(), json!(["projects"]));
        assert_eq!(coerce(folded, "none").unwrap(), json!([]));
        assert_eq!(coerce(folded, "").unwrap(), json!([]));
        assert_eq!(coerce(folded, "agents").unwrap_err(), "app.sidebar.folded: \"agents\" isn't one of projects, board");
        assert!(coerce(folded, "[1]").unwrap_err().contains("any of projects, board, like projects,board"));
        assert!(check(folded, &json!("projects")).unwrap_err().contains("a list of any of projects, board"));

        // the sidebar's items keep the order written: it's the order they're shown in (James, thread 9921 [12920])
        let items = key("app.sidebar.items");
        assert_eq!(items.default, json!(["today", "needs_you", "extensions", "pinned", "board"]));
        assert_eq!(coerce(items, "board, today,board").unwrap(), json!(["board", "today"]));
        assert_eq!(coerce(items, "channels").unwrap_err(),
                   "app.sidebar.items: \"channels\" isn't one of today, needs_you, inbox, extensions, board, projects, usage, machines, workflows, pinned");

        let groups = key("app.sidebar.groups");
        let typed = r#"[{"name": " Work ", "folded": true, "channels": [3, 5]}, {"name": "Later", "channels": []}]"#;
        assert_eq!(
            coerce(groups, typed).unwrap(),
            json!([{"name": "Work", "channels": [3, 5], "folded": true}, {"name": "Later", "channels": []}]),
            "names trimmed; folded only when given"
        );
        assert_eq!(coerce(groups, "[]").unwrap(), json!([]));
        assert!(coerce(groups, "Work").unwrap_err().contains("JSON, like [{\"name\": \"Work\", \"channels\": [3, 5]}]"));
        for (bad, says) in [
            (r#"[{"name": "Work", "channels": [3]}, {"name": "work", "channels": [4]}]"#, "\"Work\" and \"work\" are one name"),
            (r#"[{"name": "Work", "channels": [3]}, {"name": "Later", "channels": [5, 3]}]"#, "channel 3 is in Work and Later: a channel is in one group only"),
            (r#"[{"name": "Work", "channels": [3, 3]}]"#, "channel 3 is in Work twice"),
            (r#"[{"name": "Work", "channels": [3], "colour": "red"}]"#, "not \"colour\""),
            (r#"[{"name": "  ", "channels": []}]"#, "a group's name is 1 to 64 characters"),
            (r#"[{"channels": []}]"#, "a group's name is 1 to 64 characters, not null"),
            (r#"[{"name": "Work"}]"#, "Work's channels are a list of their ids"),
            (r#"[{"name": "Work", "channels": [0]}]"#, "whole numbers like 3, not 0"),
            (r#"[{"name": "Work", "channels": [3.5]}]"#, "not 3.5"),
            (r#"[{"name": "Work", "channels": ["general"]}]"#, "not \"general\""),
            (r#"[{"name": "Work", "channels": [], "folded": "yes"}]"#, "Work's folded is true or false"),
            (r#"["Work"]"#, "each group is a table"),
        ] {
            assert!(coerce(groups, bad).unwrap_err().contains(says), "{bad}: {:?}", coerce(groups, bad));
        }
        let name = |n: usize| json!([{"name": "x".repeat(n), "channels": []}]);
        assert!(check(groups, &name(64)).is_ok() && check(groups, &name(65)).is_err());
        let many = |n: u64| json!([{"name": "Work", "channels": (1..=n).collect::<Vec<_>>()}]);
        assert!(check(groups, &many(64)).is_ok() && check(groups, &many(65)).unwrap_err().contains("more than 64 channels"));
        let lots = |n: usize| Value::Array((0..n).map(|i| json!({"name": format!("g{i}"), "channels": []})).collect());
        assert!(check(groups, &lots(64)).is_ok() && check(groups, &lots(65)).unwrap_err().contains("at most 64 groups"));
    }

    /// Core's rule for what it keeps (person_config.check): a list of strings, or of tables whose keys are shaped
    /// like a setting name's parts (so app.toml writes them bare, [11364]) and whose values are true or false,
    /// numbers, short strings or lists of those; never a table in a table.
    #[test]
    fn core_keeps_lists_of_strings_or_of_small_tables() {
        assert!(storable("app.x", &json!([{"name": "Work", "channels": [3, 5], "folded": true, "tags": ["a", 1, false]}])).is_ok());
        assert!(storable("app.x", &json!([{"k".repeat(32): 1, "a_2": 1}])).is_ok());
        let fields = |n: usize| Value::Object((0..n).map(|i| (format!("k{i}"), json!(i))).collect());
        assert!(storable("app.x", &json!([fields(16)])).is_ok());
        for bad in [
            json!([{"name": "Work", "inner": {"a": 1}}]),
            json!([{"channels": [[3]]}]),
            json!([{"name": "s".repeat(201)}]),
            json!([{"k".repeat(33): 1}]),
            json!([{"": 1}]),
            json!([{"a b": 1}]),
            json!([{"a\"b": 1}]),
            json!([{"Name": 1}]),
            json!([{"1st": 1}]),
            json!([{"a-b": 1}]),
            json!([{"é": 1}]),
            json!([fields(17)]),
            json!([{"channels": (0..65).collect::<Vec<_>>()}]),
            Value::Array(vec![json!({"name": "Work"}); 65]),
            json!([{"name": "Work"}, "Work"]),
            json!([1]),
            json!({"name": "Work"}),
        ] {
            assert!(storable("app.x", &bad).unwrap_err().contains("or of at most 64 tables"), "{bad}");
        }
    }

    /// The sidebar's settings through app.toml: the node writes them on one line each (inline tables), and they
    /// read back as they were; `[[sidebar.groups]]` written by hand is app.sidebar.groups too.
    #[test]
    fn the_sidebar_s_groups_go_through_app_toml_and_back() {
        let groups = json!([{"name": "Work \"now\"", "channels": [3, 5], "folded": true}, {"name": "Later", "channels": []}]);
        let config = json!({"version": 4, "values": {"app.sidebar.groups": groups, "app.sidebar.folded": ["board"]},
                            "set": ["app.sidebar.folded", "app.sidebar.groups"]});
        let text = render(all(), &config);
        assert!(text.contains("\n[sidebar]\n"), "{text}");
        assert!(text.contains("# (any of projects | board, in order; [] for none · default [])\nfolded = [\"board\"]\n"), "{text}");
        assert!(
            text.contains(
                "# (groups in order, each { name, channels = [their ids], folded } · default [])\n\
                 groups = [{ name = \"Work \\\"now\\\"\", channels = [3, 5], folded = true }, { name = \"Later\", channels = [] }]\n"
            ),
            "{text}"
        );
        let back = parse(&text, all(), None).unwrap();
        assert_eq!(Value::Object(back.clone()), config["values"]);
        assert_eq!(check(key("app.sidebar.groups"), &back["app.sidebar.groups"]).unwrap(), groups, "as it was");
        // unset: both commented out with their defaults
        let text = render(all(), &json!({"version": 1, "values": {}, "set": []}));
        assert!(text.contains("\n# folded = []\n") && text.contains("\n# groups = []\n"), "{text}");

        let hand = "[sidebar]\nfolded = [\"projects\"]\n\n[[sidebar.groups]]\nname = \"Work\"\nchannels = [3, 5]\n\n\
                    [[sidebar.groups]]\nname = \"Later\"\nchannels = [7]\nfolded = true\n";
        assert_eq!(
            Value::Object(parse(hand, all(), None).unwrap()),
            json!({"app.sidebar.folded": ["projects"],
                   "app.sidebar.groups": [{"name": "Work", "channels": [3, 5]}, {"name": "Later", "channels": [7], "folded": true}]})
        );
    }

    /// `[[sidebar.groups]]` added to app.toml by hand: sent once, checked; the file written back from core reads
    /// as core has it, so the next sync sends nothing; a channel in two groups is refused with nothing sent.
    #[test]
    fn sidebar_groups_written_by_hand_sync_once() {
        let d = tmp("sidebar");
        let file = d.join("app.toml");
        let core = Fake::new();
        sync_now(&core, &d, &d, true).unwrap();
        let fresh = std::fs::read_to_string(&file).unwrap();
        let added = "\n[[sidebar.groups]]\nname = \" Work \"\nchannels = [3, 5]\n\n[[sidebar.groups]]\nname = \"Later\"\nchannels = [7]\nfolded = true\n";
        std::fs::write(&file, format!("{fresh}{added}")).unwrap();
        let (_, did) = sync_now(&core, &d, &d, true).unwrap();
        let kept = json!([{"name": "Work", "channels": [3, 5]}, {"name": "Later", "channels": [7], "folded": true}]);
        assert_eq!(Value::Object(did.sent[0].1.clone()), json!({"app.sidebar.groups": kept}), "{did:?}");
        assert_eq!(core.values(None), json!({"app.sidebar.groups": kept}));
        let written = std::fs::read_to_string(&file).unwrap();
        assert!(written.contains("\ngroups = [{ name = \"Work\", channels = [3, 5] }, { name = \"Later\", channels = [7], folded = true }]\n"), "{written}");
        assert!(!written.contains("\n[[sidebar.groups]]\n"), "written inline, not as the tables added: {written}");
        assert_eq!(sync_now(&core, &d, &d, true).unwrap().1, Synced::default(), "read back the same");

        let bad = written.replace("channels = [7]", "channels = [7, 3]");
        std::fs::write(&file, &bad).unwrap();
        let (_, did) = sync_now(&core, &d, &d, true).unwrap();
        assert!(did.refused[0].1.contains("channel 3 is in Work and Later: a channel is in one group only"), "{did:?}");
        assert_eq!(core.puts.borrow().len(), 1, "nothing more sent");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), bad, "left as it was saved");
    }

    #[test]
    fn keys_are_kept_as_core_keeps_them() {
        // James, thread 5827 [6735]: every app key a setting (keys/keys.toml), each as core's keybindings writes it
        let list = key("app.keys.list.next");
        assert_eq!(coerce(list, "n,shift+/").unwrap(), json!(["n", "shift+/"]));   // a place's key on its own
        let k = key("app.keys.panels.split_right");
        assert!(coerce(k, "n").unwrap_err().contains("only the keys of the thread list"));
        assert!(coerce(k, "ctrl+a>b>c>d").is_err());
        assert_eq!(coerce(k, "cmd+shift+e").unwrap(), json!(["shift+cmd+e"]));
        assert_eq!(coerce(k, "cmd+e, opt+cmd+e,cmd+e").unwrap(), json!(["cmd+e", "opt+cmd+e"]));
        assert_eq!(coerce(k, r#"["ctrl+cmd+="]"#).unwrap(), json!(["ctrl+cmd+="]));
        assert_eq!(coerce(k, "none").unwrap(), json!([]));
        assert_eq!(coerce(k, "cmd+/").unwrap(), json!(["cmd+/"]));
        assert_eq!(coerce(k, "ctrl+f12").unwrap(), json!(["ctrl+f12"]));
        assert_eq!(coerce(k, "ctrl+w>shift+V, f2").unwrap_err(), "app.keys.panels.split_right: ctrl+w>shift+V: a letter is lowercase; add shift for a capital");
        assert_eq!(coerce(k, "ctrl+w>v,f2").unwrap(), json!(["ctrl+w>v", "f2"]));   // Neovim's sequence; a function key alone
        assert_eq!(coerce(list, "g>g").unwrap(), json!(["g>g"]));
        for (bad, says) in [("shift+d", "ctrl, opt or cmd"), ("cmd+D", "lowercase"), ("super+d", "isn't a modifier"),
                            ("cmd++", "+ joins"), ("cmd+cmd+d", "twice"), ("cmd+f13", "isn't a key"), ("cmd+a,cmd+b,cmd+c,cmd+d,cmd+e", "at most 4"),
                            ("g>g", "starts with ctrl, opt or cmd"), ("ctrl+w>", "> joins"), ("ctrl+a>b>c>d", "at most 3")] {
            assert!(coerce(k, bad).unwrap_err().contains(says), "{bad}");
        }
        // from app.toml: a list, written as core writes it
        assert_eq!(check(k, &json!(["cmd+shift+e"])).unwrap(), json!(["shift+cmd+e"]));
        assert!(check(k, &json!("cmd+e")).unwrap_err().contains("a list of keys"));
        let text = render(all(), &json!({"version": 1, "values": {}, "set": []}));
        assert!(text.contains("(keys, like cmd+d or ctrl+w>h; [] for none · default [\"ctrl+w>v\"])"), "{text}");
    }

    #[test]
    fn a_clash_is_refused_in_core_s_words() {
        let none = flat(&json!({"version": 1, "values": {}}));
        let one = |k: &str, v: Value| Map::from_iter([(k.to_string(), v)]);
        // two actions, one key
        assert_eq!(
            checked(&one("app.keys.new.thread", json!(["shift+cmd+i"])), &none, None).unwrap_err(),
            "shift+cmd+i would be the key of both new.thread and go.inbox: a key does one thing, so give one of them \
             another (both can change at once)"
        );
        // one starts the other
        assert_eq!(
            checked(&one("app.keys.list.next", json!(["g"])), &none, None).unwrap_err(),
            "g for list.next and g>g for list.first would overlap: one starts the other, so the longer could never \
             be pressed; give one of them another (both can change at once)"
        );
        // a place's key and one that works anywhere
        assert!(checked(&one("app.keys.list.next", json!(["cmd+n"])), &none, None).unwrap_err().contains("both new.thread and list.next"));
        // two places, as e is Done in the list and Edit on a post; several panels and one, as ⌥⌘↑
        assert!(checked(&one("app.keys.sidebar.next", json!(["e"])), &none, None).is_ok());
        assert!(checked(&one("app.keys.panels.focus_down", json!(["opt+cmd+up", "ctrl+w>j"])), &none, None).is_err(), "focus_up's");
        assert!(checked(&one("app.keys.go.inbox", json!(["ctrl+w>k"])), &none, None).is_ok(), "focus_up's, with several panels");
        // both changed at once
        let swap = Map::from_iter([("app.keys.list.next".to_string(), json!(["n"])), ("app.keys.list.done".to_string(), json!(["j"]))]);
        assert_eq!(checked(&swap, &none, None).unwrap()["app.keys.list.next"], json!(["n"]));
        // with the keys kept: list.next is n, so list.done may be j, until list.next goes back to j
        let kept = flat(&json!({"version": 2, "values": {"app.keys.list.next": ["n"]}}));
        assert!(checked(&one("app.keys.list.done", json!(["j"])), &kept, None).is_ok());
        let both = flat(&json!({"version": 3, "values": {"app.keys.list.next": ["n"], "app.keys.list.done": ["j"]}}));
        assert!(checked(&one("app.keys.list.next", Value::Null), &both, None).unwrap_err().contains("j would be the key of both list.next and list.done"));
        // and none of it for other keys
        assert!(checked(&one("app.panes.agents", json!(false)), &both, None).is_ok());
    }

    #[test]
    fn an_edit_goes_to_core_and_a_change_elsewhere_stays() {
        let d = tmp("sync");
        let (dir, state) = (d.join("pointman"), d.join("state"));
        let file = dir.join("app.toml");
        let core = Fake::new();
        // first sync: the file is made from the list
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert!(did.wrote == ["app.toml"] && did.sent.is_empty(), "{did:?}");
        assert!(state.join("app.toml.synced").is_file());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("# on_exit = \"close\""));
        assert!(text.contains("\n[groups]\n# work = [\"macbook-pro-3\", \"nixos\"]\n"), "{text}");
        // the person uncomments and changes a line; meanwhile the app turns agents off
        std::fs::write(&file, text.replace("# on_exit = \"close\"", "on_exit = \"retry\"")).unwrap();
        *core.race.borrow_mut() = Some(("app.panes.agents".into(), json!(false)));
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(did.sent, vec![("app.toml".to_string(), Map::from_iter([("app.panes.terminal.on_exit".to_string(), json!("retry"))]))]);
        assert_eq!(core.values(None), json!({"app.panes.agents": false, "app.panes.terminal.on_exit": "retry"}));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\non_exit = \"retry\"\n") && text.contains("\nagents = false\n"), "{text}");
        // taking the line out puts it back to its default
        std::fs::write(&file, text.replace("\non_exit = \"retry\"\n", "\n")).unwrap();
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(Value::Object(did.sent[0].1.clone()), json!({"app.panes.terminal.on_exit": null}));
        assert_eq!(core.values(None), json!({"app.panes.agents": false}));
        assert!(std::fs::read_to_string(&file).unwrap().contains("\n# on_exit = \"close\"\n"));
        // nothing changed: nothing sent, nothing written
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(did, Synced::default());
        // a value written as core keeps it: sent so, and the file shows it so
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("# blocked = []", "blocked = [\"@Scene\"]")).unwrap();
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(Value::Object(did.sent[0].1.clone()), json!({"app.panes.blocked": ["scene"]}));
        assert!(std::fs::read_to_string(&file).unwrap().contains("\nblocked = [\"scene\"]\n"));
        assert!(core.puts.borrow().iter().all(|(on, _)| on.is_none()), "app.toml's go with no on");
    }

    #[test]
    fn a_file_made_by_hand_sets_only_what_it_says() {
        let d = tmp("hand");
        let core = Fake::new();
        core.apply(None, &Map::from_iter([("app.panes.agents".to_string(), json!(false))]));
        // on_exit at its default isn't sent: it's what core has, as nothing's set
        std::fs::write(d.join("app.toml"), "[panes]\nbar = \"always\"\n[panes.terminal]\non_exit = \"close\"\n").unwrap();
        let (_, did) = sync_now(&core, &d, &d, true).unwrap();
        assert_eq!(Value::Object(did.sent[0].1.clone()), json!({"app.panes.bar": "always"}));
        assert_eq!(core.values(None)["app.panes.agents"], json!(false), "not put back to its default");
    }

    #[test]
    fn a_read_leaves_unsent_edits_alone_and_bad_ones_are_refused_with_nothing_sent() {
        let d = tmp("read");
        let file = d.join("app.toml");
        let core = Fake::new();
        sync_now(&core, &d, &d, true).unwrap();
        let fresh = std::fs::read_to_string(&file).unwrap();
        let edited = fresh.replace("# on_exit = \"close\"", "on_exit = \"retry\"");
        std::fs::write(&file, &edited).unwrap();
        let (_, did) = sync_now(&core, &d, &d, false).unwrap();
        assert!(did.wrote.is_empty() && did.sent.is_empty() && did.kept == ["app.toml"], "{did:?}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited, "the edit is still there");
        for (from, to, says) in [
            ("[panes.terminal]", "[panes.terminal]\nbogus = 1", "no setting app.panes.terminal.bogus"),
            ("# agents = true", "agents = \"yes\"", "app.panes.agents is true or false, not \"yes\""),
            ("# opacity = 1.0", "opacity = 2", "is a number from 0.1 to 1, not 2"),
            ("# theme = \"auto\"", "theme = \"nosuch-theme\"", "there's no theme called nosuch-theme"),
            (
                "# thread = [\"cmd+n\"]",
                "thread = [\"shift+cmd+i\"]",
                "shift+cmd+i would be the key of both new.thread and go.inbox",
            ),
            ("# split_right = [\"ctrl+w>v\"]", "split_right = [\"d\"]", "starts with ctrl, opt or cmd"),
            ("# work = [\"macbook-pro-3\", \"nixos\"]", "Work = [\"nixos\"]", "\"Work\" isn't a group's name"),
            ("# work = [\"macbook-pro-3\", \"nixos\"]", "mobile = [\"nixos\"]", "mobile is built in"),
            ("# work = [\"macbook-pro-3\", \"nixos\"]", "work = \"nixos\"", "work is a list of your devices' names"),
        ] {
            assert!(edited.contains(from), "{from}");
            let bad = edited.replace(from, to);
            std::fs::write(&file, &bad).unwrap();
            let (_, did) = sync_now(&core, &d, &d, true).unwrap();
            let (name, e) = &did.refused[0];
            assert!(name == "app.toml" && e.contains(says) && e.contains(&file.display().to_string()), "{to}: {e}");
            assert!(core.puts.borrow().is_empty(), "{to}: nothing sent, not even the good edit");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), bad, "left as it was saved");
        }
        std::fs::write(&file, "on_exit = ").unwrap();
        assert!(sync_now(&core, &d, &d, true).unwrap().1.refused[0].1.contains("isn't valid TOML"));
        assert!(core.puts.borrow().is_empty());
    }

    /// thread 7945: a device reads app.toml, its kind's group, the groups that hold it in their order, then its
    /// own, a later one winning; a group reads app.toml then itself (core's person_config.chain).
    #[test]
    fn a_device_reads_its_layers_in_order() {
        let l = Layers::of(&json!({"version": 4, "layers": [
            {"on": null, "values": {"app.panes.bar": "hover", "app.compose.vim": true}},
            {"on": "mobile", "values": {"app.panes.bar": "always"}},
            {"on": "work", "values": {"app.panes.bar": "hidden", "app.panes.agents": false}},
            {"on": "studio", "values": {"app.panes.agents": true}},
            {"on": "ipad", "values": {"app.compose.vim": false}}],
            "groups": [{"name": "work", "devices": ["ipad", "nixos"]}, {"name": "studio", "devices": ["ipad"]}],
            "devices": [{"name": "iphone", "kind": "mobile"}, {"name": "ipad", "kind": "mobile"}, {"name": "nixos", "kind": "desktop"}]}))
        .unwrap();
        assert_eq!(l.chain(Some("ipad")), vec![None, Some("mobile"), Some("work"), Some("studio"), Some("ipad")]);
        assert_eq!(l.chain(Some("work")), vec![None, Some("work")]);
        let none = Map::new();
        assert_eq!(Value::Object(l.resolve(Some("ipad"), None, &none)), json!({"app.panes.bar": "hidden", "app.compose.vim": false, "app.panes.agents": true}));
        assert_eq!(Value::Object(l.resolve(Some("iphone"), None, &none)), json!({"app.panes.bar": "always", "app.compose.vim": true}));
        // an edit taking a key off a layer shows what's under it
        let off = Map::from_iter([("app.panes.bar".to_string(), Value::Null)]);
        assert_eq!(l.resolve(Some("ipad"), Some("work"), &off)["app.panes.bar"], json!("always"));
        assert_eq!(l.readers(Some("work")), vec![Some("work"), Some("ipad"), Some("nixos")]);
        assert_eq!(l.readers(Some("mobile")), vec![Some("mobile"), Some("iphone"), Some("ipad")]);
        assert_eq!(l.readers(None).len(), 1 + 2 + 2 + 3, "every view");
        assert!(l.known("studio") && l.known("desktop") && l.known("nixos") && !l.known("macbook"));
        assert_eq!(l.names(), "mobile, desktop, work, studio, iphone, ipad, nixos");
    }

    /// thread 7945: the node writes each layer's file (only its keys), sends an edit of one with its `on`, and
    /// takes one away when its layer has gone; a file named for no group or device is left alone.
    #[test]
    fn each_layer_has_its_file_and_an_edit_goes_back_on_it() {
        let d = tmp("layers");
        let (dir, state) = (d.join("pointman"), d.join("state"));
        let core = Fake::new().devices(&[("iphone", "mobile"), ("macbook-pro-3", "desktop"), ("nixos", "desktop")]);
        core.apply(Some("mobile"), &Map::from_iter([("app.panes.bar".to_string(), json!("always"))]));
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(did.wrote, ["app.toml", "app.mobile.toml"]);
        let mobile = std::fs::read_to_string(dir.join("app.mobile.toml")).unwrap();
        assert!(mobile.starts_with("# Your Pointman app settings for your iPhones and iPads (mobile), read on top of app.toml"), "{mobile}");
        assert!(mobile.ends_with("# version 2 (core's: leave this line)\n\n[panes]\nbar = \"always\"\n"), "{mobile}");
        let app = std::fs::read_to_string(dir.join("app.toml")).unwrap();
        assert!(app.contains("# bar = \"hover\""), "app.toml has app.toml's layer only");
        assert!(app.contains("# Your devices: iphone (mobile), macbook-pro-3 (desktop), nixos (desktop)\n[groups]\n"), "{app}");

        // an edit of the group's file goes on its layer; a key added by hand too
        std::fs::write(dir.join("app.mobile.toml"), mobile.replace("bar = \"always\"", "bar = \"hidden\"\nagents = false")).unwrap();
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(did.sent[0].0, "app.mobile.toml");
        assert_eq!(core.puts.borrow().last().unwrap().0.as_deref(), Some("mobile"));
        assert_eq!(core.values(Some("mobile")), json!({"app.panes.bar": "hidden", "app.panes.agents": false}));
        assert_eq!(core.values(None), json!({}), "app.toml's layer untouched");

        // groups in app.toml, in their order; then a file of the new group's, made by hand
        let app = std::fs::read_to_string(dir.join("app.toml")).unwrap();
        let grouped = app.replace("# work = [\"macbook-pro-3\", \"nixos\"]\n", "work = [\"macbook-pro-3\", \"nixos\"]\nstudio = [\"macbook-pro-3\"]\n");
        std::fs::write(dir.join("app.toml"), grouped).unwrap();
        std::fs::write(dir.join("app.work.toml"), "[panes]\nagents = false\n").unwrap();
        let (now, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(did.sent.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(), ["app.toml", "app.work.toml"]);
        assert_eq!(did.sent[0].1[GROUPS], json!([{"name": "work", "devices": ["macbook-pro-3", "nixos"]}, {"name": "studio", "devices": ["macbook-pro-3"]}]));
        assert_eq!(now.groups[0].0, "work", "in the order written, not sorted");
        assert!(std::fs::read_to_string(dir.join("app.toml")).unwrap().contains("[groups]\nwork = [\"macbook-pro-3\", \"nixos\"]\nstudio = [\"macbook-pro-3\"]\n"));
        assert!(std::fs::read_to_string(dir.join("app.work.toml")).unwrap().contains("for your group work (macbook-pro-3, nixos)"));

        // a file for no group or device: said, and left as it is; nothing sent
        std::fs::write(dir.join("app.home.toml"), "[compose]\nvim = false\n").unwrap();
        let puts = core.puts.borrow().len();
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(did.refused.len(), 1, "{did:?}");
        assert!(did.refused[0].1.contains("there's no group or device called home (yours: mobile, desktop, work, studio, iphone"), "{did:?}");
        assert_eq!(core.puts.borrow().len(), puts);
        assert_eq!(std::fs::read_to_string(dir.join("app.home.toml")).unwrap(), "[compose]\nvim = false\n");
        // [groups] only in app.toml
        std::fs::remove_file(dir.join("app.home.toml")).unwrap();
        std::fs::write(dir.join("app.iphone.toml"), "[groups]\nx = []\n").unwrap();
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert!(did.refused[0].1.contains("[groups] goes in app.toml only"), "{did:?}");
        std::fs::remove_file(dir.join("app.iphone.toml")).unwrap();

        // the layer emptied in an app: its file goes, and so does its record
        core.apply(Some("mobile"), &Map::from_iter([("app.panes.bar".to_string(), Value::Null), ("app.panes.agents".to_string(), Value::Null)]));
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(did.removed, ["app.mobile.toml"]);
        assert!(!dir.join("app.mobile.toml").exists() && !state.join("app.mobile.toml.synced").exists());
        // emptied in the file: sent, then the file goes
        let work = std::fs::read_to_string(dir.join("app.work.toml")).unwrap();
        std::fs::write(dir.join("app.work.toml"), work.replace("agents = false\n", "")).unwrap();
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert_eq!(Value::Object(did.sent[0].1.clone()), json!({"app.panes.agents": null}));
        assert_eq!(did.removed, ["app.work.toml"]);
        // a file of a device's that's taken away by hand is written again, as app.toml is
        core.apply(Some("iphone"), &Map::from_iter([("app.compose.vim".to_string(), json!(false))]));
        sync_now(&core, &dir, &state, true).unwrap();
        std::fs::remove_file(dir.join("app.iphone.toml")).unwrap();
        let (_, did) = sync_now(&core, &dir, &state, true).unwrap();
        assert!(did.wrote == ["app.iphone.toml"] && did.sent.is_empty(), "{did:?}");
    }

    /// thread 7945: keys are checked for a clash wherever a change lands: a group's keys against each device
    /// that reads it, with what that device's own file says.
    #[test]
    fn a_clash_is_checked_on_each_device_a_change_reaches() {
        let l = Layers::of(&json!({"version": 3, "layers": [
            {"on": null, "values": {}},
            {"on": "iphone", "values": {"app.keys.go.inbox": ["ctrl+opt+cmd+i"]}}],
            "groups": [{"name": "work", "devices": ["macbook-pro-3"]}],
            "devices": [{"name": "iphone", "kind": "mobile"}, {"name": "macbook-pro-3", "kind": "desktop"}]}))
        .unwrap();
        let one = |k: &str, v: Value| Map::from_iter([(k.to_string(), v)]);
        // ctrl+opt+cmd+i is go.inbox's on the iPhone only
        assert!(checked(&one("app.keys.new.thread", json!(["ctrl+opt+cmd+i"])), &l, Some("desktop")).is_ok());
        assert_eq!(
            checked(&one("app.keys.new.thread", json!(["ctrl+opt+cmd+i"])), &l, Some("mobile")).unwrap_err(),
            "on iphone: ctrl+opt+cmd+i would be the key of both new.thread and go.inbox: a key does one thing, so give one of \
             them another (both can change at once)"
        );
        assert!(checked(&one("app.keys.new.thread", json!(["ctrl+opt+cmd+i"])), &l, None).unwrap_err().starts_with("on iphone: "));
        assert!(checked(&one("app.keys.new.thread", json!(["cmd+0"])), &l, Some("work")).unwrap_err().starts_with("on work: "));
        // [groups]: names checked, and only in app.toml
        let groups = |g: Value| Map::from_iter([(GROUPS.to_string(), g)]);
        assert!(checked(&groups(json!([{"name": "iphone", "devices": []}])), &l, None).unwrap_err().contains("iphone is one of your devices"));
        assert!(checked(&groups(json!([{"name": "desktop", "devices": []}])), &l, None).unwrap_err().contains("desktop is built in"));
        assert!(checked(&groups(json!([{"name": "x".repeat(33), "devices": []}])), &l, None).unwrap_err().contains("isn't a group's name"));
        assert!(checked(&groups(json!([{"name": "home", "devices": ["iPad"]}])), &l, None).unwrap_err().contains("\"iPad\" in home isn't a device's name"));
        assert!(checked(&groups(json!([])), &l, Some("work")).unwrap_err().contains("app.toml only"));
        assert_eq!(checked(&groups(json!([])), &l, None).unwrap()[GROUPS], Value::Null, "no groups: the key taken off");
    }

    #[test]
    fn layers_come_from_core_or_its_too_old() {
        assert!(Layers::of(&json!({"version": 3, "values": {}})).unwrap_err().contains("core is older than this node"));
        let d = tmp("ons");
        for f in ["app.toml", "app.ipad.toml", "app.mobile.toml", "app.toml.bak", ".app.x.toml.1.tmp", "app.zed.toml"] {
            std::fs::write(d.join(f), "").unwrap();
        }
        std::fs::write(d.join("app.gone.toml.synced"), "").unwrap();
        let l = Layers::of(&json!({"version": 1, "layers": [{"on": null, "values": {}}, {"on": "nixos", "values": {"app.compose.vim": false}}],
                                   "devices": [{"name": "ipad", "kind": "mobile"}, {"name": "nixos", "kind": "desktop"}]}))
        .unwrap();
        let found = ons(&l, &d, &d);
        let found: Vec<Option<&str>> = found.iter().map(|o| o.as_deref()).collect();
        assert_eq!(found, vec![None, Some("mobile"), Some("ipad"), Some("nixos"), Some("gone"), Some("zed")]);
    }

    /// MB-382's review, 10: a stream that's up before the follower starts still gets a sync at once (it
    /// subscribed after the connection was made, so never saw it come up).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stream_up_before_the_follower_starts_syncs_at_once() {
        let d = tmp("up-first");
        let stream = Stream::new(crate::proto::Offer::default());
        let mut frames = stream.connect_for_test();
        let (_tx, stop) = watch::channel(false);
        follow(stream.clone(), d.clone(), d.clone(), stop);
        let call = tokio::time::timeout(Duration::from_millis(1500), async {
            loop {
                let f: Value = serde_json::from_str(&frames.recv().await.unwrap()).unwrap();
                if f["t"] == "call" {
                    return f;
                }
            }
        })
        .await
        .expect("no sync within 1.5 s of starting on a stream that was up");
        assert_eq!((call["method"].as_str(), call["path"].as_str()), (Some("GET"), Some("/v1/node/config")));
    }

    /// MB-382's review, [6400] 4: after a sync that failed, the follower waits (2 s, doubling) and tries again
    /// by itself, rather than only on the next frame, connection or save.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_sync_is_tried_again() {
        let d = tmp("again");
        let stream = Stream::new(crate::proto::Offer::default());
        let mut frames = stream.connect_for_test();
        let (_tx, stop) = watch::channel(false);
        follow(stream.clone(), d.clone(), d.clone(), stop);
        let mut gets = 0;
        let until = tokio::time::Instant::now() + Duration::from_secs(5);
        while gets < 2 {
            let frame =
                tokio::time::timeout_at(until, frames.recv()).await.expect("not tried again within 5 s").unwrap();
            let f: Value = serde_json::from_str(&frame).unwrap();
            if f["t"] == "call" && f["path"] == "/v1/node/config" {
                gets += 1;
                stream.answer_for_test(f["id"].as_u64().unwrap(), 500, &json!({"error": {"message": "down"}}));
            }
        }
    }
}
