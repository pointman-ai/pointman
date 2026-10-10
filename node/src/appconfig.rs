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

/// `$XDG_CONFIG_HOME/pointman/app.toml`, else `~/.config/pointman/app.toml`.
pub fn app_file() -> PathBuf {
    config::config_dir().join("app.toml")
}

/// What was last written to `file`, kept with the node's state: the merge's base.
pub fn synced_file(state_dir: &Path) -> PathBuf {
    state_dir.join("app.toml.synced")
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
        [] => format!("no setting {typed}: `pointman config list --defaults` lists them"),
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
        _ => Ok(serde_json::from_str(t).unwrap_or_else(|_| json!(typed))),
    }
}

/// What core keeps of a value (James, thread 649 [7053]): a list of at most this many strings, …
const MOST_ITEMS: usize = 64;
/// … each of at most this many characters; a string of at most [`LONGEST`].
const LONGEST_ITEM: usize = 200;
const LONGEST: usize = 2000;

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

/// A JSON list of strings.
fn strings(v: &Value) -> Option<Vec<&str>> {
    v.as_array()?.iter().map(Value::as_str).collect()
}

/// Whether core takes the value at all: true or false, a finite number, a string of at most 2000 characters,
/// or a list of at most 64 strings of at most 200 characters each.
fn storable(key: &str, v: &Value) -> Result<(), String> {
    let ok = match v {
        Value::Null | Value::Bool(_) => true,
        Value::Number(n) => n.as_f64().is_some_and(f64::is_finite),
        Value::String(s) => s.chars().count() <= LONGEST,
        Value::Array(items) => {
            let short = |i: &Value| i.as_str().is_some_and(|s| s.chars().count() <= LONGEST_ITEM);
            items.len() <= MOST_ITEMS && items.iter().all(short)
        }
        Value::Object(_) => false,
    };
    if ok {
        return Ok(());
    }
    Err(format!(
        "{key}: core keeps true or false, a number, a string of at most {LONGEST} characters, or a list of at most \
         {MOST_ITEMS} strings of at most {LONGEST_ITEM} characters each"
    ))
}

/// A theme you can wear: a built-in one, or one in your themes folder (~/.config/pointman/themes/<id>.toml,
/// which the node keeps in step with your themes in core).
pub fn known_theme(id: &str) -> bool {
    themes::builtin(id).is_some() || themes::folder().join(format!("{id}.toml")).is_file()
}

/// Every change checked before any goes to core: each key is on the list and its value one it takes
/// ([`check`]), and with these changes no two of the apps' keys clash ([`clash`]). The changes as core
/// keeps them, by their full keys.
pub fn checked(edits: &Map<String, Value>, config: &Value) -> Result<Map<String, Value>, String> {
    let all = all();
    let mut out = Map::new();
    for (typed, v) in edits {
        let k = find(all, typed)?;
        out.insert(k.key.clone(), check(k, v)?);
    }
    if out.keys().any(|k| k.starts_with(KEYS_SCOPE)) {
        // one key does one thing: what these say together with the ones kept
        let mut bound: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for k in all.iter().filter(|k| k.key.starts_with(KEYS_SCOPE)) {
            let v = match out.get(&k.key) {
                Some(v) => v,
                None if is_set(config, &k.key) => &config["values"][&k.key],
                None => continue,
            };
            if let Some(keys) = strings(v) {
                bound.insert(k.key[KEYS_SCOPE.len()..].to_string(), keys.into_iter().map(String::from).collect());
            }
        }
        if let Some(problem) = clash(&bound) {
            return Err(problem);
        }
    }
    Ok(out)
}

/// Where an action's keys are taken, if only in one place: the thread list, a selected post, the sidebar, a
/// file open full size (core's keybindings.place).
pub fn key_place(action_id: &str) -> Option<&str> {
    const PLACES: [&str; 4] = ["list", "post", "sidebar", "files"];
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
         # sends what you change, and so does the node when you save. Every key: pointman config list --defaults\n\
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
            if !k.values.is_empty() {
                about = format!("{} · {about}", k.values.join(" | "));
            } else if let (Some(lo), Some(hi)) = (k.min, k.max) {
                about = format!("{lo} to {hi} · {about}");
            } else if k.kind == "theme" {
                about = format!("auto, or a theme's id · {about}");
            } else if k.kind == "keys" {
                about = format!("keys, like cmd+d or ctrl+w>h; [] for none · {about}");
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

/// The keys a file sets (dotted, with `app.`), and their values. A value that is itself a table is taken
/// whole when its key is one of `known` (an object-valued setting); otherwise its keys are read as
/// deeper settings.
pub fn parse(text: &str, known: &[Key]) -> Result<Map<String, Value>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| format!("app.toml isn't valid TOML: {e}"))?;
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
    Ok(out)
}

/// What to send core for a file: each key whose value changed since `base` (what was last written), and
/// `null` for each key the file stopped setting. With no base (a file made by hand), the keys it sets
/// whose value isn't core's (or the default, for one not set), and nothing put back to its default.
pub fn changes(now: &Map<String, Value>, base: Option<&Map<String, Value>>, core: &Value) -> Map<String, Value> {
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
                let known = all().iter().find(|x| &x.key == k);
                let current = known.map(|x| value(core, x)).or_else(|| core["values"].get(k));
                if current != Some(v) {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
    }
    out
}

/// Where a person's config is kept: core, as the CLI or the node reaches it.
pub trait Store {
    fn get(&self) -> Result<Value, String>;
    /// `PUT` the changed keys at a version: the new config, or a conflict with core's current one.
    fn put(&self, version: i64, values: &Map<String, Value>) -> Result<Put, String>;
}

pub enum Put {
    Done(Value),
    Stale(Value),
}

/// Sends `values` at core's version, again once at the current one when another change got there first.
pub fn put(store: &dyn Store, config: &Value, values: &Map<String, Value>) -> Result<Value, String> {
    match store.put(version(config), values)? {
        Put::Done(c) => Ok(c),
        Put::Stale(current) => match store.put(version(&current), values)? {
            Put::Done(c) => Ok(c),
            Put::Stale(_) => Err("core's config kept changing while this was sent: try again".into()),
        },
    }
}

/// What a sync did.
#[derive(Debug, Default, PartialEq)]
pub struct Synced {
    /// The keys sent from the file, and what to.
    pub sent: Map<String, Value>,
    /// Whether the file was (re)written from core.
    pub wrote: bool,
    /// Whether the file has changes that weren't sent (`send` false), so it was left as it is.
    pub kept: bool,
}

/// What the file says against core's config: the changes to send, and the file and its record as they are.
pub struct Plan {
    pub edits: Map<String, Value>,
    text: Option<String>,
    base_text: Option<String>,
}

/// Reads the file and what was last written to it, and works out what changed in it (no calls).
pub fn plan(config: &Value, file: &Path, synced: &Path) -> Result<Plan, String> {
    let text = std::fs::read_to_string(file).ok();
    let base_text = std::fs::read_to_string(synced).ok();
    let mut edits = Map::new();
    if let Some(text) = &text {
        let now = parse(text, all())?;
        let base = match &base_text {
            Some(b) => Some(parse(b, all())?),
            None => None,
        };
        edits = changes(&now, base.as_ref(), config);
    }
    Ok(Plan { edits, text, base_text })
}

impl Plan {
    /// What the file changed, [`checked`] before anything is sent (core keeps what it's given): the
    /// changes to send.
    pub fn check(&self, file: &Path, config: &Value) -> Result<Map<String, Value>, String> {
        checked(&self.edits, config).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// The file and its record written from core's config, unless `keep` (changes not sent stay in
    /// it). Whether the file was written.
    pub fn finish(&self, config: &Value, file: &Path, synced: &Path, keep: bool) -> Result<bool, String> {
        if keep {
            return Ok(false);
        }
        let fresh = render(all(), config);
        let wrote = self.text.as_deref() != Some(fresh.as_str());
        if wrote {
            write(file, &fresh)?;
        }
        if self.base_text.as_deref() != Some(fresh.as_str()) {
            write(synced, &fresh)?;
        }
        Ok(wrote)
    }
}

fn version(config: &Value) -> i64 {
    config["version"].as_i64().unwrap_or(0)
}

/// Keeps `file` in step with core: what changed in it since it was last written is checked and goes to
/// core first, then it's written again from core's config. Returns core's config, and what happened. With
/// `send` false, the file's changes stay in it and it's rewritten only if it has none.
pub fn sync(store: &dyn Store, file: &Path, synced: &Path, send: bool) -> Result<(Value, Synced), String> {
    let mut config = store.get()?;
    let p = plan(&config, file, synced)?;
    let mut did = Synced::default();
    if !p.edits.is_empty() {
        if send {
            let edits = p.check(file, &config)?;
            config = put(store, &config, &edits)?;
            did.sent = edits;
        } else {
            did.kept = true;
        }
    }
    did.wrote = p.finish(&config, file, synced, did.kept)?;
    Ok((config, did))
}

// ------------------------------------------------------------------------------- the node's half

/// Core as the node reaches it, over its stream: `/v1/node/config` is the config of the person who
/// approved this machine (404 until someone has). Async all through, so nothing of it outlives the node.
pub(crate) struct Node {
    pub(crate) stream: Arc<Stream>,
}

impl Node {
    pub(crate) async fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value), String> {
        let raw = body.map(serde_json::value::to_raw_value).transpose().map_err(|e| e.to_string())?;
        let reply = self
            .stream
            .call(method, path, &Map::new(), &BTreeMap::new(), raw.as_deref())
            .await
            .map_err(|e| format!("{method} {path}: {e}"))?;
        let v: Value = reply.body.as_deref().and_then(|b| serde_json::from_str(b.get()).ok()).unwrap_or(Value::Null);
        Ok((reply.status, v))
    }

    async fn get(&self, path: &str) -> Result<Value, String> {
        match self.call("GET", path, None).await? {
            (200..=299, v) => Ok(v),
            (status, v) => Err(format!("GET {path}: {status} {}", message(&v))),
        }
    }

    async fn put(&self, version: i64, values: &Map<String, Value>) -> Result<Put, String> {
        match self.call("PUT", "/v1/node/config", Some(&json!({"version": version, "values": values}))).await? {
            (200..=299, v) if v.is_object() => Ok(Put::Done(v)),
            (200..=299, _) => Ok(Put::Done(self.get("/v1/node/config").await?)),
            (409, v) => match v.pointer("/error/current").or_else(|| v.get("current")).filter(|c| c.is_object()) {
                Some(c) => Ok(Put::Stale(c.clone())),
                None => Ok(Put::Stale(self.get("/v1/node/config").await?)),
            },
            (status, v) => Err(format!("PUT /v1/node/config: {status} {}", message(&v))),
        }
    }

    /// [`sync`], as the node does it: what was saved in the file is checked and goes to core, then the
    /// file follows core.
    async fn sync(&self, file: &Path, synced: &Path) -> Result<(Value, Synced), String> {
        let mut config = self.get("/v1/node/config").await?;
        let p = plan(&config, file, synced)?;
        let mut did = Synced::default();
        if !p.edits.is_empty() {
            let edits = p.check(file, &config)?;
            config = match self.put(version(&config), &edits).await? {
                Put::Done(c) => c,
                Put::Stale(current) => match self.put(version(&current), &edits).await? {
                    Put::Done(c) => c,
                    Put::Stale(_) => return Err("core's config kept changing while app.toml was sent".into()),
                },
            };
            did.sent = edits;
        }
        did.wrote = p.finish(&config, file, synced, false)?;
        Ok((config, did))
    }
}

/// /v1's error message, whichever way it came.
pub(crate) fn message(v: &Value) -> String {
    v.pointer("/error/message").or_else(|| v.get("message")).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// How often the node looks at app.toml for an edit, and the first wait after a sync that failed.
pub const LOOK_EVERY: Duration = Duration::from_secs(2);
/// The longest wait between syncs that fail (doubling from [`LOOK_EVERY`]), and the wait while core has
/// no person for this machine (404).
pub const BACK_OFF_MAX: Duration = Duration::from_secs(60);

fn stamp(file: &Path) -> Option<(SystemTime, u64)> {
    std::fs::metadata(file).ok().map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
}

/// The node keeps `file` in step (MB-366): when core says the person's settings changed (a `config`
/// frame), when the stream comes up, and when the file is saved, whose changes then go to core. It ends
/// when `stop` turns true (the node's shutdown), and waits longer after each sync that fails.
pub fn follow(stream: Arc<Stream>, file: PathBuf, synced: PathBuf, mut stop: watch::Receiver<bool>) {
    let (tx, mut frames) = mpsc::unbounded_channel();
    stream.take_config_frames(tx);
    tokio::spawn(async move {
        let node = Node { stream: stream.clone() };
        // seen as a change, so a stream that's up already (connected before this started) syncs at once
        let mut up = stream.watch_up();
        up.mark_changed();
        let mut tick = tokio::time::interval(LOOK_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut seen = stamp(&file);
        let mut said: Option<String> = None;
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
                        let now = stamp(&file);
                        if now == seen || now.is_none() {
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
                done = node.sync(&file, &synced) => done,
            };
            seen = stamp(&file);
            match done {
                Ok((config, did)) => {
                    said = None;
                    wait = Duration::ZERO;
                    if !did.sent.is_empty() {
                        info!("app.toml: sent {} change(s) to core ({why})", did.sent.len());
                    }
                    if did.wrote {
                        info!("app.toml: written for version {} ({why})", config["version"]);
                    }
                }
                Err(e) => {
                    let nobody = e.contains(" 404 ");
                    wait = if nobody { BACK_OFF_MAX } else { (wait * 2).clamp(LOOK_EVERY, BACK_OFF_MAX) };
                    // said once, not on every try: a file with a mistake in it stays until it's fixed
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

    /// A core in memory, as /v1/me/config answers since it keeps the values as they come (thread 649
    /// [7053]): `values` only what's set, null takes a key out.
    pub struct Fake {
        pub config: RefCell<Value>,
        pub puts: RefCell<Vec<Map<String, Value>>>,
        /// a change made elsewhere just before the next PUT
        pub race: RefCell<Option<(String, Value)>>,
    }

    impl Fake {
        pub fn new() -> Fake {
            Fake {
                config: RefCell::new(json!({"version": 1, "values": {}, "set": []})),
                puts: RefCell::default(),
                race: RefCell::default(),
            }
        }

        fn apply(&self, values: &Map<String, Value>) {
            let mut c = self.config.borrow_mut();
            let own = c["values"].as_object_mut().unwrap();
            for (k, v) in values {
                if v.is_null() {
                    own.remove(k);
                } else {
                    own.insert(k.clone(), v.clone());
                }
            }
            let mut set: Vec<String> = own.keys().cloned().collect();
            set.sort();
            c["set"] = json!(set);
            c["version"] = json!(c["version"].as_i64().unwrap() + 1);
        }
    }

    impl Store for Fake {
        fn get(&self) -> Result<Value, String> {
            Ok(self.config.borrow().clone())
        }
        fn put(&self, version: i64, values: &Map<String, Value>) -> Result<Put, String> {
            if let Some((k, v)) = self.race.borrow_mut().take() {
                self.apply(&Map::from_iter([(k, v)]));
            }
            if version != self.config.borrow()["version"].as_i64().unwrap() {
                return Ok(Put::Stale(self.config.borrow().clone()));
            }
            self.puts.borrow_mut().push(values.clone());
            self.apply(values);
            Ok(Put::Done(self.config.borrow().clone()))
        }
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
            assert!(["enum", "bool", "number", "handles", "theme", "keys"].contains(&k.kind.as_str()), "{}", k.key);
            assert!(!k.doc.trim().is_empty(), "{} has no doc", k.key);
            // each default is a value of its own, as core keeps it
            assert_eq!(check(k, &k.default).as_ref(), Ok(&k.default), "{}'s default", k.key);
            match k.kind.as_str() {
                "enum" => assert!(!k.values.is_empty(), "{}", k.key),
                "number" => assert!(k.min.is_some() && k.max.is_some(), "{}", k.key),
                _ => {}
            }
        }
        assert_eq!(key("app.panes.terminal.on_exit").default, json!("close"));
        assert_eq!(key("app.keys.panels.split_right").default, json!(["cmd+d", "ctrl+w>v"]));
        assert!(key("app.keys.panels.split_right").doc.starts_with("Split Right: "));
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
        assert!(text.contains("[keys.panels]\n") && text.contains("# split_right = [\"cmd+d\", \"ctrl+w>v\"]\n"), "{text}");
        assert!(text.contains("# version 3 "), "{text}");
        let back = parse(&text, all()).unwrap();
        assert_eq!(Value::Object(back), json!({"app.panes.terminal.on_exit": "retry"}));
        assert_eq!(value(&config, key("app.panes.terminal.on_exit")), &json!("retry"));
        assert_eq!(value(&config, key("app.panes.agents")), &json!(true));
    }

    #[test]
    fn finds_and_coerces_keys_as_typed() {
        let all = all();
        assert_eq!(find(all, "panes.terminal.on_exit").unwrap().key, "app.panes.terminal.on_exit");
        assert!(find(all, "app.panes.terminal.on_exits").unwrap_err().contains("list --defaults"));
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
        assert!(text.contains("(keys, like cmd+d or ctrl+w>h; [] for none · default [\"cmd+d\", \"ctrl+w>v\"])"), "{text}");
    }

    #[test]
    fn a_clash_is_refused_in_core_s_words() {
        let none = json!({"version": 1, "values": {}, "set": []});
        let one = |k: &str, v: Value| Map::from_iter([(k.to_string(), v)]);
        // two actions, one key
        assert_eq!(
            checked(&one("app.keys.new.thread", json!(["cmd+0"])), &none).unwrap_err(),
            "cmd+0 would be the key of both new.thread and go.inbox: a key does one thing, so give one of them \
             another (both can change at once)"
        );
        // one starts the other
        assert_eq!(
            checked(&one("app.keys.list.next", json!(["g"])), &none).unwrap_err(),
            "g for list.next and g>g for list.first would overlap: one starts the other, so the longer could never \
             be pressed; give one of them another (both can change at once)"
        );
        // a place's key and one that works anywhere
        assert!(checked(&one("app.keys.list.next", json!(["cmd+n"])), &none).unwrap_err().contains("both new.thread and list.next"));
        // two places, as e is Done in the list and Edit on a post; several panels and one, as ⌥⌘↑
        assert!(checked(&one("app.keys.sidebar.next", json!(["e"])), &none).is_ok());
        assert!(checked(&one("app.keys.panels.focus_down", json!(["opt+cmd+up", "ctrl+w>j"])), &none).is_err(), "focus_up's");
        assert!(checked(&one("app.keys.go.inbox", json!(["ctrl+w>k"])), &none).is_ok(), "focus_up's, with several panels");
        // both changed at once
        let swap = Map::from_iter([("app.keys.list.next".to_string(), json!(["n"])), ("app.keys.list.done".to_string(), json!(["j"]))]);
        assert_eq!(checked(&swap, &none).unwrap()["app.keys.list.next"], json!(["n"]));
        // with the keys kept: list.next is n, so list.done may be j, until list.next goes back to j
        let kept = json!({"version": 2, "values": {"app.keys.list.next": ["n"]}, "set": ["app.keys.list.next"]});
        assert!(checked(&one("app.keys.list.done", json!(["j"])), &kept).is_ok());
        let both = json!({"version": 3, "values": {"app.keys.list.next": ["n"], "app.keys.list.done": ["j"]},
                          "set": ["app.keys.list.done", "app.keys.list.next"]});
        assert!(checked(&one("app.keys.list.next", Value::Null), &both).unwrap_err().contains("j would be the key of both list.next and list.done"));
        // and none of it for other keys
        assert!(checked(&one("app.panes.agents", json!(false)), &both).is_ok());
    }

    #[test]
    fn an_edit_goes_to_core_and_a_change_elsewhere_stays() {
        let d = tmp("sync");
        let (file, synced) = (d.join("pointman/app.toml"), d.join("state/app.toml.synced"));
        let core = Fake::new();
        // first sync: the file is made from the list
        let (_, did) = sync(&core, &file, &synced, true).unwrap();
        assert!(did.wrote && did.sent.is_empty());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("# on_exit = \"close\""));
        // the person uncomments and changes a line; meanwhile the app turns agents off
        std::fs::write(&file, text.replace("# on_exit = \"close\"", "on_exit = \"retry\"")).unwrap();
        *core.race.borrow_mut() = Some(("app.panes.agents".into(), json!(false)));
        let (config, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(Value::Object(did.sent), json!({"app.panes.terminal.on_exit": "retry"}));
        assert_eq!(config["values"], json!({"app.panes.agents": false, "app.panes.terminal.on_exit": "retry"}));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\non_exit = \"retry\"\n") && text.contains("\nagents = false\n"), "{text}");
        // taking the line out puts it back to its default
        std::fs::write(&file, text.replace("\non_exit = \"retry\"\n", "\n")).unwrap();
        let (config, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(Value::Object(did.sent), json!({"app.panes.terminal.on_exit": null}));
        assert_eq!(value(&config, key("app.panes.terminal.on_exit")), &json!("close"));
        assert!(std::fs::read_to_string(&file).unwrap().contains("\n# on_exit = \"close\"\n"));
        // nothing changed: nothing sent, nothing written
        let (_, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(did, Synced::default());
        // a value written as core keeps it: sent so, and the file shows it so
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace("# blocked = []", "blocked = [\"@Scene\"]")).unwrap();
        let (_, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(Value::Object(did.sent), json!({"app.panes.blocked": ["scene"]}));
        assert!(std::fs::read_to_string(&file).unwrap().contains("\nblocked = [\"scene\"]\n"));
    }

    #[test]
    fn a_file_made_by_hand_sets_only_what_it_says() {
        let d = tmp("hand");
        let (file, synced) = (d.join("app.toml"), d.join("app.toml.synced"));
        let core = Fake::new();
        core.apply(&Map::from_iter([("app.panes.agents".to_string(), json!(false))]));
        // on_exit at its default isn't sent: it's what core has, as nothing's set
        std::fs::write(&file, "[panes]\nbar = \"always\"\n[panes.terminal]\non_exit = \"close\"\n").unwrap();
        let (config, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(Value::Object(did.sent), json!({"app.panes.bar": "always"}));
        assert_eq!(config["values"]["app.panes.agents"], json!(false), "not put back to its default");
    }

    #[test]
    fn a_read_leaves_unsent_edits_alone_and_bad_ones_are_refused_with_nothing_sent() {
        let d = tmp("read");
        let (file, synced) = (d.join("app.toml"), d.join("app.toml.synced"));
        let core = Fake::new();
        sync(&core, &file, &synced, true).unwrap();
        let fresh = std::fs::read_to_string(&file).unwrap();
        let edited = fresh.replace("# on_exit = \"close\"", "on_exit = \"retry\"");
        std::fs::write(&file, &edited).unwrap();
        let (_, did) = sync(&core, &file, &synced, false).unwrap();
        assert!(!did.wrote && did.sent.is_empty() && did.kept);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited, "the edit is still there");
        for (from, to, says) in [
            ("[panes.terminal]", "[panes.terminal]\nbogus = 1", "no setting app.panes.terminal.bogus"),
            ("# agents = true", "agents = \"yes\"", "app.panes.agents is true or false, not \"yes\""),
            ("# opacity = 1.0", "opacity = 2", "is a number from 0.1 to 1, not 2"),
            ("# theme = \"auto\"", "theme = \"nosuch-theme\"", "there's no theme called nosuch-theme"),
            ("# thread = [\"cmd+n\"]", "thread = [\"cmd+0\"]", "cmd+0 would be the key of both new.thread and go.inbox"),
            ("# split_right = [\"cmd+d\", \"ctrl+w>v\"]", "split_right = [\"d\"]", "starts with ctrl, opt or cmd"),
        ] {
            assert!(edited.contains(from), "{from}");
            std::fs::write(&file, edited.replace(from, to)).unwrap();
            let e = sync(&core, &file, &synced, true).unwrap_err();
            assert!(e.contains(says) && e.contains(&file.display().to_string()), "{to}: {e}");
            assert!(core.puts.borrow().is_empty(), "{to}: nothing sent, not even the good edit");
        }
        std::fs::write(&file, "on_exit = ").unwrap();
        assert!(sync(&core, &file, &synced, true).unwrap_err().contains("isn't valid TOML"));
        assert!(core.puts.borrow().is_empty());
    }
    /// MB-382's review, 10: a stream that's up before the follower starts still gets a sync at once (it
    /// subscribed after the connection was made, so never saw it come up).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stream_up_before_the_follower_starts_syncs_at_once() {
        let d = tmp("up-first");
        let stream = Stream::new(crate::proto::Offer::default());
        let mut frames = stream.connect_for_test();
        let (_tx, stop) = watch::channel(false);
        follow(stream.clone(), d.join("app.toml"), d.join("app.toml.synced"), stop);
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
        follow(stream.clone(), d.join("app.toml"), d.join("app.toml.synced"), stop);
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
