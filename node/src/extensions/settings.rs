//! Each extension's settings in a folder of its own (MB-383; James, thread 5827 [6198]; docs/dev/config.md,
//! "Extension settings: a folder each"): `~/.config/pointman/extensions/<id>/config.toml`, or under
//! `$XDG_CONFIG_HOME/pointman/` when that's set.
//!
//! - **Its keys** are the properties of the manifest's `[settings]` (a JSON Schema), with no prefix in the
//!   file. On the command line they're `node.extensions.<id>.<key>` (cli/settings.rs).
//! - **Every key is in the file.** The node writes it when the extension is added or first starts here, each
//!   setting commented out with its default and doc (as app.toml), the ones set as values. It's written
//!   again for a new version, whose keys may differ: its `# extension <id> <version>` line says which
//!   version it was written for.
//! - **Checked when it starts**, against the schema: a value it doesn't take or an unknown key keeps it
//!   stopped, and node health names the key and what's wrong.
//! - **A version move takes out what only the old version had** (MB-539): a key the version the file was
//!   written for declared and the new one doesn't goes from the file as it's written for the new one, and
//!   the node logs it. A key no version declared (a typo) still keeps it stopped.
//! - **An edit starts it again:** the node looks every 2 s (mod.rs).
//! - **The folder is the extension's:** `initialize` passes it as `config_dir`.
//! - **agent.toml's `[extension_settings.<id>]` moved once** ([`move_from_agent_toml`]); a table there
//!   afterwards is an error, not read.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};

use super::manifest::Manifest;
use crate::appconfig::{self, toml_key, Key};

/// Every extension's key starts with this on the command line; its file leaves it off.
pub const SCOPE: &str = "node.extensions.";

/// How often the node looks for an edit to an extension's file.
pub const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Kept in the node's extensions state once agent.toml's tables have moved: from then on a table there
/// is an error.
pub const MOVED: &str = "settings-moved.json";

/// `$XDG_CONFIG_HOME/pointman/extensions`, else `~/.config/pointman/extensions`: a folder for each.
pub fn default_root() -> PathBuf {
    crate::config::config_dir().join("extensions")
}

/// `<root>/<id>/config.toml`.
pub fn file(root: &Path, id: &str) -> PathBuf {
    root.join(id).join("config.toml")
}

/// `node.extensions.<id>`, and the key after it if there's one: `node.extensions.dailies.stable_seconds`
/// is (`dailies`, `stable_seconds`). None for any other key.
pub fn split(typed: &str) -> Option<(&str, Option<&str>)> {
    let rest = typed.trim().strip_prefix(SCOPE).or_else(|| (typed.trim() == "node.extensions").then_some(""))?;
    Some(match rest.split_once('.') {
        Some((id, key)) => (id, Some(key)),
        None => (rest, None),
    })
}

/// The manifest's settings, by name, sorted: each property's schema.
pub fn properties(m: &Manifest) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = m
        .settings_schema()
        .get("properties")
        .and_then(Value::as_object)
        .map(|p| p.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// What a property takes, in a few words: `number, at least 0`, `list of strings`, `bool`.
fn takes(s: &Value) -> String {
    let types = types(s);
    let mut out = match types.as_slice() {
        [] => "value".to_string(),
        ts => ts.iter().map(|t| kind(t, s)).collect::<Vec<_>>().join(" or "),
    };
    for (field, words) in [
        ("minimum", "at least"),
        ("exclusiveMinimum", "more than"),
        ("maximum", "at most"),
        ("exclusiveMaximum", "less than"),
    ] {
        if let Some(n) = s.get(field).filter(|n| n.is_number()) {
            out.push_str(&format!(", {words} {n}"));
        }
    }
    out
}

fn kind(t: &str, s: &Value) -> String {
    match t {
        "integer" => "whole number".into(),
        "boolean" => "bool".into(),
        "object" => "table".into(),
        "array" => match s.pointer("/items/type").and_then(Value::as_str) {
            Some(item) => format!("list of {}s", kind(item, &Value::Null)),
            None => "list".into(),
        },
        other => other.into(),
    }
}

fn types(s: &Value) -> Vec<&str> {
    match s.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    }
}

/// A value as a message shows it: TOML's way (`"auto"`, `720`, `["a"]`).
fn shown(v: &Value) -> String {
    appconfig::toml_value(v)
}

/// The keys as `pointman config` lists them (`node.extensions.<id>.<key>`), each with its doc, what it
/// takes and its default.
pub fn keys(m: &Manifest) -> Vec<Key> {
    properties(m)
        .into_iter()
        .map(|(name, s)| {
            let values: Vec<String> = s
                .get("enum")
                .and_then(Value::as_array)
                .map(|e| e.iter().map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())).collect())
                .unwrap_or_default();
            Key {
                key: format!("{SCOPE}{}.{name}", m.id()),
                kind: if values.is_empty() { takes(&s) } else { "enum".into() },
                values,
                default: s.get("default").cloned().unwrap_or(Value::Null),
                doc: doc(&s),
                // the schema itself checks an extension's numbers (minimum/maximum)
                min: None,
                max: None,
            }
        })
        .collect()
}

/// A property's title and description, a line each.
fn doc(s: &Value) -> String {
    ["title", "description"].iter().filter_map(|f| s.get(*f).and_then(Value::as_str)).collect::<Vec<_>>().join("\n")
}

/// What stands in for a key with no default, commented out: an empty value of its type.
fn blank(s: &Value) -> Value {
    match types(s).first().copied() {
        Some("integer") | Some("number") => Value::from(0),
        Some("boolean") => Value::Bool(false),
        Some("array") => Value::Array(vec![]),
        Some("object") => Value::Object(Map::new()),
        _ => Value::String(String::new()),
    }
}

/// The line that says which version the file was written for.
fn version_line(id: &str, version: &str) -> String {
    format!("# extension {id} {version} (the node's: leave this line)")
}

/// The version a file says it was written for.
fn written_for(text: &str) -> Option<&str> {
    text.lines().find_map(|l| l.strip_prefix("# extension ")).and_then(|rest| rest.split_whitespace().nth(1))
}

/// The file for `m` with `values` set: every key, set ones as values, the rest commented out with their
/// defaults, each with its doc. Values the manifest has no key for stay, under a line saying they keep
/// it stopped. With no manifest (it isn't installed here yet), the values alone, and the node writes it
/// whole when it first starts it.
pub fn render(id: &str, m: Option<&Manifest>, values: &Map<String, Value>) -> String {
    let name = m.map(|m| m.extension.name.as_str()).filter(|n| !n.is_empty()).unwrap_or(id);
    let mut out = format!(
        "# Settings for {name} on this machine. Uncomment a line to set it, take it out to go back to the\n\
         # default. The node checks them when {name} starts, and starts it again when you save. From a shell:\n\
         # pointman config set {SCOPE}{id}.<key> <value>. Every key: pointman config list --docs\n\
         {}\n",
        version_line(id, m.map(Manifest::version).unwrap_or("-"))
    );
    let props = m.map(properties).unwrap_or_default();
    for (key, s) in &props {
        let mut about = match s.get("default") {
            Some(d) => format!("default {}", shown(d)),
            None => "no default".to_string(),
        };
        let choices = keys_values(s);
        about = format!("{} · {about}", if choices.is_empty() { format!("a {}", takes(s)) } else { choices });
        out.push('\n');
        let default = s.get("default").cloned().unwrap_or_else(|| blank(s));
        appconfig::render_key(&mut out, &doc(s), &about, &toml_key(key), values.get(key), &default);
    }
    let others: Vec<(&String, &Value)> = values.iter().filter(|(k, _)| !props.iter().any(|(p, _)| p == *k)).collect();
    if !others.is_empty() {
        out.push('\n');
        if m.is_some() {
            out.push_str(&format!("# Not settings of {name}: it won't start until they're gone\n"));
        }
        for (k, v) in others {
            out.push_str(&format!("{} = {}\n", toml_key(k), shown(v)));
        }
    }
    out
}

/// An enum's values as the file shows them: `480 | 720 | 1080`.
fn keys_values(s: &Value) -> String {
    s.get("enum")
        .and_then(Value::as_array)
        .map(|e| e.iter().map(shown).collect::<Vec<_>>().join(" | "))
        .unwrap_or_default()
}

/// The keys a file sets and their values (a table set as a value is the value).
pub fn parse(text: &str) -> Result<Map<String, Value>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| {
        let line = e.span().map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
        let what = e.message().trim().to_string();
        match line {
            Some(n) => format!("isn't valid TOML (line {n}: {what})"),
            None => format!("isn't valid TOML ({what})"),
        }
    })?;
    Ok(table.into_iter().map(|(k, v)| (k, serde_json::to_value(v).unwrap_or(Value::Null))).collect())
}

/// What's wrong with `values` for `m`, a line each: a key it hasn't got, or a value its schema refuses.
pub fn check(m: &Manifest, values: &Map<String, Value>) -> Vec<String> {
    let props = properties(m);
    let mut out = vec![];
    let mut values: Vec<(&String, &Value)> = values.iter().collect();
    values.sort_by(|a, b| a.0.cmp(b.0));
    for (k, v) in values {
        match props.iter().find(|(p, _)| p == k) {
            None if props.is_empty() => out.push(format!("{k} isn't a setting: {} has none", m.id())),
            None => out.push(format!(
                "{k} isn't one of {}'s settings ({})",
                m.id(),
                props.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>().join(", ")
            )),
            Some((_, s)) => {
                if let Some(p) = problem(v, s) {
                    out.push(format!("{k} {p}"));
                }
            }
        }
    }
    out
}

/// What a schema refuses in a value, if anything: its type, enum, const, limits, lengths, pattern, and
/// the same for each item of a list and each property of a table.
pub fn problem(v: &Value, s: &Value) -> Option<String> {
    if let Some(choices) = s.get("enum").and_then(Value::as_array) {
        if !choices.contains(v) {
            let all: Vec<String> = choices.iter().map(shown).collect();
            return Some(format!("must be one of {} (it's {})", all.join(", "), shown(v)));
        }
    }
    if let Some(c) = s.get("const").filter(|c| *c != v) {
        return Some(format!("must be {} (it's {})", shown(c), shown(v)));
    }
    let ts = types(s);
    if !ts.is_empty() && !ts.iter().any(|t| is_type(v, t)) {
        let want: Vec<String> = ts.iter().map(|t| a(&kind(t, s))).collect();
        return Some(format!("must be {} (it's {})", want.join(" or "), shown(v)));
    }
    let count = |f: &str| s.get(f).and_then(Value::as_u64);
    match v {
        Value::Number(n) => {
            let x = n.as_f64()?;
            let limits = [
                ("minimum", "at least"),
                ("exclusiveMinimum", "more than"),
                ("maximum", "at most"),
                ("exclusiveMaximum", "less than"),
            ];
            limits.iter().find_map(|(field, words)| {
                let l = s.get(*field)?;
                let ok = match *field {
                    "minimum" => x >= l.as_f64()?,
                    "exclusiveMinimum" => x > l.as_f64()?,
                    "maximum" => x <= l.as_f64()?,
                    _ => x < l.as_f64()?,
                };
                (!ok).then(|| format!("must be {words} {l} (it's {n})"))
            })
        }
        Value::String(t) => {
            let len = t.chars().count() as u64;
            if let Some(l) = count("minLength").filter(|l| len < *l) {
                return Some(format!("must be at least {l} characters"));
            }
            if let Some(l) = count("maxLength").filter(|l| len > *l) {
                return Some(format!("must be at most {l} characters"));
            }
            let pattern = s.get("pattern").and_then(Value::as_str)?;
            match regex::Regex::new(pattern) {
                Ok(re) if !re.is_match(t) => Some(format!("must match {pattern} (it's {})", shown(v))),
                _ => None,
            }
        }
        Value::Array(items) => {
            if let Some(l) = count("minItems").filter(|l| (items.len() as u64) < *l) {
                return Some(format!("must have at least {l} items"));
            }
            if let Some(l) = count("maxItems").filter(|l| (items.len() as u64) > *l) {
                return Some(format!("must have at most {l} items"));
            }
            let each = s.get("items").filter(|i| i.is_object())?;
            items.iter().enumerate().find_map(|(i, item)| problem(item, each).map(|p| format!("item {}: {p}", i + 1)))
        }
        Value::Object(o) => {
            let props = s.get("properties").and_then(Value::as_object);
            for r in s.get("required").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default() {
                if let Some(r) = r.as_str().filter(|r| !o.contains_key(*r)) {
                    return Some(format!("needs {r}"));
                }
            }
            for (k, x) in o {
                match props.and_then(|p| p.get(k)) {
                    Some(ps) => {
                        if let Some(p) = problem(x, ps) {
                            return Some(format!("{k}: {p}"));
                        }
                    }
                    None if s.get("additionalProperties") == Some(&Value::Bool(false)) => {
                        return Some(format!("has {k}, which it doesn't take"));
                    }
                    None => {}
                }
            }
            None
        }
        _ => None,
    }
}

fn a(words: &str) -> String {
    let article = if words.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" };
    format!("{article} {words}")
}

fn is_type(v: &Value, t: &str) -> bool {
    match t {
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

/// A value typed on the command line, as the property's schema takes it: a whole number, a number,
/// true/false (yes/no, on/off), a string as it is, a list or table in TOML or JSON. Checked against
/// the schema too.
pub fn coerce(s: &Value, typed: &str) -> Result<Value, String> {
    let t = typed.trim();
    let mut ts = types(s);
    if ts.is_empty() {
        // an enum with no type: whichever of its values was typed
        if let Some(v) = s.get("enum").and_then(Value::as_array).and_then(|e| {
            e.iter().find(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()) == t).cloned()
        }) {
            return Ok(v);
        }
        ts = vec!["integer", "number", "boolean", "array", "object", "string"];
    }
    let tried = ts.iter().find_map(|kind| -> Option<Value> {
        match *kind {
            "integer" => t.parse::<i64>().ok().map(Value::from),
            "number" => t.parse::<i64>().ok().map(Value::from).or_else(|| t.parse::<f64>().ok().map(Value::from)),
            "boolean" => match t.to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" => Some(Value::Bool(true)),
                "false" | "no" | "off" => Some(Value::Bool(false)),
                _ => None,
            },
            "array" | "object" => {
                let v = serde_json::from_str::<Value>(t).ok().or_else(|| {
                    toml::from_str::<toml::Table>(&format!("v = {t}"))
                        .ok()
                        .and_then(|mut x| x.remove("v"))
                        .and_then(|v| serde_json::to_value(v).ok())
                })?;
                is_type(&v, kind).then_some(v)
            }
            "null" => (t == "null").then_some(Value::Null),
            _ => Some(Value::String(typed.to_string())),
        }
    });
    let v = tried.ok_or_else(|| {
        let want: Vec<String> = ts.iter().map(|k| a(&kind(k, s))).collect();
        format!("must be {}", want.join(" or "))
    })?;
    match problem(&v, s) {
        Some(p) => Err(p),
        None => Ok(v),
    }
}

/// `~/x` for a path in the home folder, for messages.
pub fn tilde(p: &Path) -> String {
    match p.strip_prefix(crate::config::home()) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// The file's text, None when it isn't there.
fn read(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("reading {}: {e}", tilde(path))),
    }
}

/// A file's modification time and size: what the node compares every 2 s before reading it again.
pub type Stamp = (SystemTime, u64);

/// `path`'s [`Stamp`], None when it isn't there.
pub fn stamp(path: &Path) -> Option<Stamp> {
    std::fs::metadata(path).ok().map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len()))
}

/// What the node starts an extension with: its settings, or what's wrong; and its file's text as that came
/// from (None: there's none), with the file's stamp from before it was read. The stamp is None when the
/// node wrote the file itself, so its next look reads it again. And the keys a version move took out of
/// the file, a line each for the node's log (MB-539).
#[derive(Debug)]
pub struct Prepared {
    pub values: Result<Map<String, Value>, String>,
    pub text: Option<String>,
    pub stamp: Option<Stamp>,
    pub taken_out: Vec<String>,
}

/// The file's text and its stamp from before it was read: for an extension kept stopped for something
/// else, so an edit is still seen.
pub fn snapshot(root: &Path, id: &str) -> (Option<String>, Option<Stamp>) {
    let path = file(root, id);
    let stamp = stamp(&path);
    (read(&path).ok().flatten(), stamp)
}

/// The file as the node starts the extension (`root` is the folder of every extension's): written whole
/// when it isn't there, or when it was written for another version and its values still fit; then read
/// and checked. Its settings, or what's wrong (the file named, each key and its problem). One with no
/// settings gets its folder, and a file only if someone makes one.
///
/// Written for another version (MB-539), the keys `was` (the manifest of the version the file names, when
/// that's still installed here) declared and `m` doesn't go: the file's written for `m` without them, each
/// said in [`Prepared::taken_out`]. Only when the rest fit, so an older version that goes on keeps them.
pub fn prepare(root: &Path, m: &Manifest, was: &dyn Fn(&str) -> Option<Manifest>) -> Prepared {
    let path = file(root, m.id());
    let stamp = stamp(&path);
    let failed = |e: String, text: Option<String>, stamp: Option<Stamp>| Prepared {
        values: Err(e),
        text,
        stamp,
        taken_out: vec![],
    };
    let text = match read(&path) {
        Ok(t) => t,
        Err(e) => return failed(e, None, None),
    };
    let Some(text) = text else {
        if properties(m).is_empty() {
            let dir = root.join(m.id());
            return match std::fs::create_dir_all(&dir) {
                Ok(()) => Prepared { values: Ok(Map::new()), text: None, stamp: None, taken_out: vec![] },
                Err(e) => failed(format!("making {}: {e}", tilde(&dir)), None, None),
            };
        }
        let fresh = render(m.id(), Some(m), &Map::new());
        return match appconfig::write(&path, &fresh) {
            Ok(()) => Prepared { values: Ok(Map::new()), text: Some(fresh), stamp: None, taken_out: vec![] },
            Err(e) => failed(e, None, None),
        };
    };
    let mut values = match parse(&text) {
        Ok(v) => v,
        Err(e) => return failed(format!("{} {e}", tilde(&path)), Some(text), stamp),
    };
    // a version move: what the version it was written for had and this one hasn't
    let before = written_for(&text).filter(|v| *v != m.version()).and_then(was).filter(|b| b.id() == m.id());
    let mut taken_out = vec![];
    if let Some(before) = &before {
        let (had, has) = (properties(before), properties(m));
        let gone: Vec<String> = values
            .keys()
            .filter(|k| had.iter().any(|(p, _)| p == *k) && !has.iter().any(|(p, _)| p == *k))
            .cloned()
            .collect();
        for k in gone {
            values.remove(&k);
            taken_out.push(format!(
                "{} {} has no setting {k} any more: taken out of {}",
                m.id(),
                m.version(),
                tilde(&path)
            ));
        }
    }
    let wrong = check(m, &values);
    if !wrong.is_empty() {
        return failed(format!("{}: {}", tilde(&path), wrong.join("; ")), Some(text), stamp);
    }
    if written_for(&text) != Some(m.version()) {
        let fresh = render(m.id(), Some(m), &values);
        if fresh != text {
            return match appconfig::write(&path, &fresh) {
                Ok(()) => Prepared { values: Ok(values), text: Some(fresh), stamp: None, taken_out },
                Err(e) => failed(e, Some(text), stamp),
            };
        }
    }
    Prepared { values: Ok(values), text: Some(text), stamp, taken_out: vec![] }
}

/// The file there, written with every key when it isn't (`pointman add`, `pointman config edit`).
pub fn ensure(root: &Path, m: &Manifest) -> Result<PathBuf, String> {
    let path = file(root, m.id());
    if read(&path)?.is_none() {
        appconfig::write(&path, &render(m.id(), Some(m), &Map::new()))?;
    }
    Ok(path)
}

/// What the file sets now: nothing when it isn't there.
pub fn values(root: &Path, id: &str) -> Result<Map<String, Value>, String> {
    let path = file(root, id);
    match read(&path)? {
        Some(text) => parse(&text).map_err(|e| format!("{} {e}", tilde(&path))),
        None => Ok(Map::new()),
    }
}

/// One key set (or, with None, back to its default), and the file written again with every key.
pub fn set(root: &Path, m: &Manifest, key: &str, value: Option<Value>) -> Result<Map<String, Value>, String> {
    let mut now =
        values(root, m.id()).map_err(|e| format!("{e}: fix it with `pointman config edit {SCOPE}{}`", m.id()))?;
    match value {
        Some(v) => now.insert(key.to_string(), v),
        None => now.remove(key),
    };
    appconfig::write(&file(root, m.id()), &render(m.id(), Some(m), &now))?;
    Ok(now)
}

/// Whether agent.toml (as a table) still has `[extension_settings.<id>]`.
pub fn left_in_agent_toml(agent_toml: &toml::Table, id: &str) -> bool {
    agent_toml.get("extension_settings").and_then(|s| s.get(id)).is_some()
}

/// What node health says of a table in agent.toml once the move is done: it isn't read, and what it
/// sets belongs in the extension's file.
pub fn left_behind(id: &str, root: &Path) -> String {
    format!(
        "agent.toml's [extension_settings.{id}] isn't read: {id}'s settings are in {}. Put what the table sets \
         there (pointman config set {SCOPE}{id}.<key> <value>), then take it out of agent.toml",
        tilde(&file(root, id))
    )
}

/// What a move did (MB-383): the extensions whose tables went to their files this time, each table that
/// couldn't, by its name under `[extension_settings]`, with why (for node health), and whether it's done.
#[derive(Debug, Default, PartialEq)]
pub struct Moved {
    pub moved: Vec<String>,
    pub stuck: BTreeMap<String, String>,
    /// nothing's left to move: from now on a table there is an error, not moved
    pub done: bool,
}

/// agent.toml's `[extension_settings.<id>]` tables moved to their extensions' files (the node's first
/// start after MB-383), each as far as it can go:
///
/// - **Each valid table** goes to its config.toml (over what that file set), and `record` says so, with the
///   table as it was: a later run never writes that file again, so `pointman config set` changes stay.
/// - **Out of agent.toml** go only those tables' own lines ([`without`]); comments above and below them
///   and every other byte stay. agent.toml is kept first as `agent.toml.bak-extconf-<today>`, once, and
///   only when it can be written (a Nix one can't: then nothing's made).
/// - **A table that can't move** (an id that isn't one, a value that isn't a table, a config.toml that
///   isn't TOML) stays where it is, and [`Moved::stuck`] says why and that it's the only copy. The rest go.
/// - **Done** once nothing's stuck: `record` says so, and from then on a table there is an error.
pub fn move_from_agent_toml(
    agent_toml: &Path,
    root: &Path,
    record: &Path,
    today: &str,
    manifest: &dyn Fn(&str) -> Option<Manifest>,
) -> Result<Moved, String> {
    let mut rec: Map<String, Value> = read(record)?
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    let mut out = Moved::default();
    if rec.get("done") == Some(&Value::Bool(true)) {
        out.done = true;
        return Ok(out);
    }
    let text = read(agent_toml)?.unwrap_or_default();
    let plain: toml::Table = text.parse().map_err(|e| format!("{} isn't valid TOML: {e}", tilde(agent_toml)))?;
    let Some(tables) = plain.get("extension_settings") else {
        out.done = true;
        rec.insert("done".into(), Value::Bool(true));
        appconfig::write(record, &Value::Object(rec).to_string())?;
        return Ok(out);
    };
    let only_copy = "agent.toml's table is still the only copy of these settings";
    let Some(tables) = tables.as_table() else {
        out.stuck.insert(
            "extension_settings".into(),
            format!(
                "agent.toml's extension_settings isn't a table of extensions' tables, so none of it moved; {only_copy}"
            ),
        );
        return Ok(out);
    };
    let mut take = vec![];
    for (id, table) in tables {
        let to = tilde(&file(root, id));
        if !crate::behaviors::valid_id(id) {
            out.stuck.insert(
                id.clone(),
                format!(
                    "agent.toml's [extension_settings.{id}] can't move: {id:?} isn't an extension's id (lowercase \
                     letters, digits and _, as its manifest has it). {only_copy}: name it as the extension is named"
                ),
            );
            continue;
        }
        let Some(t) = table.as_table() else {
            out.stuck.insert(
                id.clone(),
                format!("agent.toml's extension_settings.{id} can't move: it isn't a table. {only_copy}"),
            );
            continue;
        };
        let as_moved = serde_json::to_value(t).map_err(|e| e.to_string())?;
        match rec.get("moved").and_then(|m| m.get(id)) {
            // moved before, when agent.toml couldn't be changed: only its table goes now
            Some(before) if *before == as_moved => take.push(id.clone()),
            Some(_) => {
                out.stuck.insert(id.clone(), left_behind(id, root));
            }
            None => {
                let mut now = match values(root, id) {
                    Ok(v) => v,
                    Err(e) => {
                        out.stuck.insert(
                            id.clone(),
                            format!(
                                "agent.toml's [extension_settings.{id}] can't move: {e}. Fix that file and the node \
                                 moves the table within 10 s; {only_copy}"
                            ),
                        );
                        continue;
                    }
                };
                for (k, v) in &as_moved.as_object().cloned().unwrap_or_default() {
                    now.insert(k.clone(), v.clone());
                }
                if let Err(e) = appconfig::write(&file(root, id), &render(id, manifest(id).as_ref(), &now)) {
                    out.stuck.insert(
                        id.clone(),
                        format!("agent.toml's [extension_settings.{id}] can't move to {to}: {e}. {only_copy}"),
                    );
                    continue;
                }
                let moved = rec.entry("moved").or_insert_with(|| Value::Object(Map::new()));
                if let Some(m) = moved.as_object_mut() {
                    m.insert(id.clone(), as_moved);
                }
                appconfig::write(record, &Value::Object(rec.clone()).to_string())?;
                out.moved.push(id.clone());
                take.push(id.clone());
            }
        }
    }
    if !take.is_empty() {
        let kept = |why: &str, out: &mut Moved| {
            for id in &take {
                out.stuck.insert(
                    id.clone(),
                    format!(
                        "{id}'s settings moved to {}, but {why}, so agent.toml's [extension_settings.{id}] is still \
                         there, and isn't read. Take it out of agent.toml (or wherever agent.toml is made)",
                        tilde(&file(root, id))
                    ),
                );
            }
        };
        match without(&text, &take) {
            Err(e) => kept(&format!("its table couldn't be taken out of agent.toml ({e})"), &mut out),
            Ok(left) => match writable(agent_toml) {
                Err(e) => kept(&format!("agent.toml can't be written ({e})"), &mut out),
                Ok(()) => {
                    let mut ready = true;
                    if !rec.get("backup").is_some_and(Value::is_string) {
                        let backup = backup_path(agent_toml, today);
                        match std::fs::copy(agent_toml, &backup) {
                            Ok(_) => {
                                rec.insert("backup".into(), Value::String(backup.display().to_string()));
                                appconfig::write(record, &Value::Object(rec.clone()).to_string())?;
                            }
                            Err(e) => {
                                kept(
                                    &format!("agent.toml couldn't be kept as {} first ({e})", tilde(&backup)),
                                    &mut out,
                                );
                                ready = false;
                            }
                        }
                    }
                    if ready {
                        if let Err(e) = write_keeping_mode(agent_toml, &left) {
                            kept(&format!("agent.toml can't be written ({e})"), &mut out);
                        }
                    }
                }
            },
        }
    }
    out.done = out.stuck.is_empty();
    rec.insert("done".into(), Value::Bool(out.done));
    rec.entry("on").or_insert_with(|| Value::String(today.to_string()));
    appconfig::write(record, &Value::Object(rec).to_string())?;
    Ok(out)
}

/// agent.toml's text less these extensions' `[extension_settings.<id>]` tables: only their own lines go
/// (a table's header through its last value, comments among them included; a dotted or inline one's
/// lines), and `[extension_settings]`'s own header once nothing's left under it. Comments above or below
/// a table, and every other byte, stay as they were. Checked: the result parses as the same file less
/// those tables, or nothing's given.
pub fn without(text: &str, ids: &[String]) -> Result<String, String> {
    use toml_edit::Item;
    let doc = toml_edit::Document::parse(text).map_err(|e| format!("it isn't valid TOML: {e}"))?;
    let item = doc.as_table().get("extension_settings").ok_or("it has no extension_settings")?;
    let tables = item.as_table_like().ok_or("its extension_settings isn't a table")?;
    let all = tables.iter().all(|(k, _)| ids.iter().any(|i| i == k));
    let mut cut: Vec<std::ops::Range<usize>> = vec![];
    match item {
        Item::Value(v) => {
            // `extension_settings = { … }`: its whole line, when everything in it goes
            if !all {
                return Err("its extension_settings is one inline table, and some of it can't move".into());
            }
            let span = v.span().ok_or("extension_settings has no place in it")?;
            let key = doc.as_table().key("extension_settings").and_then(|k| k.span());
            cut.push(key.map_or(span.start, |k| k.start)..span.end);
        }
        Item::Table(t) => {
            for id in ids {
                let (key, child) = t.get_key_value(id).ok_or_else(|| format!("it has no extension_settings.{id}"))?;
                cover(key, child, &mut cut)?;
            }
            if all && !t.is_implicit() && !t.is_dotted() {
                let head = t.span().ok_or("[extension_settings] has no place in it")?;
                cut.push(head.start..reach(t, head.end));
            }
        }
        _ => return Err("its extension_settings isn't a table".into()),
    }
    // whole lines, each once
    let mut lines: Vec<std::ops::Range<usize>> = cut
        .into_iter()
        .map(|r| {
            let start = text[..r.start].rfind('\n').map_or(0, |i| i + 1);
            let end = text[r.end..].find('\n').map_or(text.len(), |i| r.end + i + 1);
            start..end
        })
        .collect();
    lines.sort_by_key(|r| r.start);
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for r in lines {
        if r.start > at {
            out.push_str(&text[at..r.start]);
        }
        at = at.max(r.end);
    }
    out.push_str(&text[at..]);
    let mut want: toml::Table = text.parse().map_err(|e| format!("it isn't valid TOML: {e}"))?;
    if all {
        want.remove("extension_settings");
    } else if let Some(es) = want.get_mut("extension_settings").and_then(toml::Value::as_table_mut) {
        for id in ids {
            es.remove(id);
        }
    }
    let got: toml::Table = out.parse().map_err(|e| format!("taking the tables out would break it ({e})"))?;
    if got != want {
        return Err("taking the tables out would change more than them".into());
    }
    Ok(out)
}

/// The places in agent.toml of one table under `[extension_settings]` (and of what's in it): a table's
/// header through its last value, nested tables each the same, a value from its key to its end.
fn cover(key: &toml_edit::Key, item: &toml_edit::Item, cut: &mut Vec<std::ops::Range<usize>>) -> Result<(), String> {
    use toml_edit::Item;
    let lost = || format!("{} has no place in it", key.get());
    let table = |t: &toml_edit::Table, cut: &mut Vec<std::ops::Range<usize>>| -> Result<(), String> {
        if !t.is_implicit() && !t.is_dotted() {
            let head = t.span().ok_or_else(lost)?;
            cut.push(head.start..reach(t, head.end));
        }
        for (k, child) in t.iter() {
            cover(t.key(k).ok_or_else(lost)?, child, cut)?;
        }
        Ok(())
    };
    match item {
        Item::Value(v) => {
            let span = v.span().ok_or_else(lost)?;
            cut.push(key.span().map_or(span.start, |k| k.start)..span.end);
        }
        Item::Table(t) => table(t, cut)?,
        Item::ArrayOfTables(a) => {
            for t in a.iter() {
                table(t, cut)?;
            }
        }
        Item::None => {}
    }
    Ok(())
}

/// The furthest a table's own values reach from `end` (its header's): through dotted keys, not into the
/// tables after it with headers of their own. Comments among its values are inside that.
fn reach(t: &toml_edit::Table, end: usize) -> usize {
    t.iter().fold(end, |end, (_, item)| match item {
        toml_edit::Item::Value(v) => end.max(v.span().map_or(0, |s| s.end)),
        toml_edit::Item::Table(inner) if inner.is_dotted() => reach(inner, end),
        _ => end,
    })
}

/// Whether agent.toml (where it points, through a symlink) and its folder can be written.
fn writable(path: &Path) -> Result<(), String> {
    let real = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    std::fs::OpenOptions::new().append(true).open(&real).map_err(|e| e.to_string())?;
    let dir = real.parent().ok_or("it has no folder")?;
    let probe = dir.join(format!(".pointman-extconf-probe.{}", std::process::id()));
    std::fs::write(&probe, "").map_err(|e| format!("its folder: {e}"))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// `agent.toml.bak-extconf-<today>`, or `…-2`, `…-3` when that's taken.
fn backup_path(agent_toml: &Path, today: &str) -> PathBuf {
    let name = agent_toml.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "agent.toml".into());
    let first = agent_toml.with_file_name(format!("{name}.bak-extconf-{today}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| agent_toml.with_file_name(format!("{name}.bak-extconf-{today}-{n}")))
        .find(|p| !p.exists())
        .expect("a free name")
}

/// Written whole and renamed over, with the file's own permissions (agent.toml holds the node's token).
fn write_keeping_mode(path: &Path, text: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    // through a symlink, to where it points (a read-only one fails, and nothing's lost)
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = real.as_path();
    let mode = std::fs::metadata(path).map(|m| m.permissions().mode() & 0o7777).unwrap_or(0o600);
    let tmp = path.with_file_name(format!(
        ".{}.{}.tmp",
        path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        std::process::id()
    ));
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode)))
        .and_then(|_| std::fs::rename(&tmp, path))
        .map_err(|e| format!("writing {}: {e}", tilde(path)))
}

/// Today's date in UTC, `2026-10-09`.
pub fn today() -> String {
    let days = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0);
    // Howard Hinnant's civil_from_days
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const MANIFEST: &str = r#"
[extension]
id = "demo"
name = "Demo"
version = "0.2.0"

[run]
command = ["python", "demo.py"]
runtime = "python3.12"

[settings]
type = "object"

[settings.properties.height]
type = "integer"
title = "Preview height"
description = "Previews are rendered at this height."
enum = [480, 720, 1080]
default = 720

[settings.properties.settle]
type = "number"
title = "Settle for"
minimum = 0
default = 20

[settings.properties.markers]
type = "boolean"
default = true

[settings.properties.ignore]
type = "array"
items = { type = "string" }
default = [".*"]

[settings.properties.path]
type = "string"
description = "A built checkout."
"#;

    fn manifest(version: &str, extra: &str) -> Manifest {
        toml::from_str(&format!("{}{extra}", MANIFEST.replace("0.2.0", version))).unwrap()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-extsettings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn renders_every_key_and_reads_back_only_the_set_ones() {
        let m = manifest("0.2.0", "");
        let text = render("demo", Some(&m), &map(json!({"settle": 30, "ignore": [".*", "tmp"]})));
        assert!(text.starts_with("# Settings for Demo on this machine."), "{text}");
        assert!(text.contains("pointman config set node.extensions.demo.<key> <value>"), "{text}");
        assert!(text.contains("\n# extension demo 0.2.0 (the node's: leave this line)\n"), "{text}");
        assert!(
            text.contains(
                "# Preview height\n# Previews are rendered at this height.\n# (480 | 720 | 1080 · default 720)\n# height = 720\n"
            ),
            "{text}"
        );
        assert!(text.contains("# Settle for\n# (a number, at least 0 · default 20)\nsettle = 30\n"), "{text}");
        assert!(text.contains("# (a bool · default true)\n# markers = true\n"), "{text}");
        assert!(text.contains("# (a list of strings · default [\".*\"])\nignore = [\".*\", \"tmp\"]\n"), "{text}");
        assert!(text.contains("# A built checkout.\n# (a string · no default)\n# path = \"\"\n"), "{text}");
        assert_eq!(Value::Object(parse(&text).unwrap()), json!({"settle": 30, "ignore": [".*", "tmp"]}));
        // a value it has no key for stays in the file, saying it keeps it stopped
        let text = render("demo", Some(&m), &map(json!({"bogus": 1})));
        assert!(text.ends_with("\n# Not settings of Demo: it won't start until they're gone\nbogus = 1\n"), "{text}");
        // the keys `pointman config` lists
        let keys = keys(&m);
        let height = keys.iter().find(|k| k.key == "node.extensions.demo.height").unwrap();
        assert_eq!((height.kind.as_str(), height.values.join(",")), ("enum", "480,720,1080".into()));
        let settle = keys.iter().find(|k| k.key == "node.extensions.demo.settle").unwrap();
        assert_eq!((settle.kind.as_str(), &settle.default), ("number, at least 0", &json!(20)));
    }

    #[test]
    fn values_are_checked_against_the_schema() {
        let m = manifest("0.2.0", "");
        assert!(check(&m, &map(json!({"height": 1080, "settle": 0.5, "markers": false, "path": "~/od"}))).is_empty());
        let wrong = check(
            &m,
            &map(json!({"height": 600, "settle": -1, "markers": "yes", "ignore": ["a", 3], "colour": "red"})),
        );
        assert_eq!(
            wrong,
            [
                "colour isn't one of demo's settings (height, ignore, markers, path, settle)",
                "height must be one of 480, 720, 1080 (it's 600)",
                "ignore item 2: must be a string (it's 3)",
                "markers must be a bool (it's \"yes\")",
                "settle must be at least 0 (it's -1)",
            ]
        );
        assert_eq!(problem(&json!(2.5), &json!({"type": "integer"})).unwrap(), "must be a whole number (it's 2.5)");
        assert!(parse("height = ").unwrap_err().starts_with("isn't valid TOML (line 1: "));
    }

    #[test]
    fn typed_values_are_taken_as_their_type() {
        let m = manifest("0.2.0", "");
        let s = |k: &str| properties(&m).into_iter().find(|(p, _)| p == k).unwrap().1;
        assert_eq!(coerce(&s("height"), "1080").unwrap(), json!(1080));
        assert_eq!(coerce(&s("height"), "600").unwrap_err(), "must be one of 480, 720, 1080 (it's 600)");
        assert_eq!(coerce(&s("settle"), "2.5").unwrap(), json!(2.5));
        assert_eq!(coerce(&s("settle"), "30").unwrap(), json!(30));
        assert_eq!(coerce(&s("settle"), "-3").unwrap_err(), "must be at least 0 (it's -3)");
        assert_eq!(coerce(&s("settle"), "soon").unwrap_err(), "must be a number");
        assert_eq!(coerce(&s("markers"), "off").unwrap(), json!(false));
        assert_eq!(coerce(&s("ignore"), r#"[".*", "tmp"]"#).unwrap(), json!([".*", "tmp"]));
        assert_eq!(coerce(&s("ignore"), r#"['a']"#).unwrap(), json!(["a"]));
        assert_eq!(coerce(&s("path"), " ~/od ").unwrap(), json!(" ~/od "));
    }

    #[test]
    fn the_file_is_written_checked_and_written_again_for_a_new_version() {
        let root = tmp("prepare");
        let m = manifest("0.2.0", "");
        let path = file(&root, "demo");
        // first start: written with every key, nothing set; what was written is what it started with
        let first = prepare(&root, &m, &|_| None);
        assert_eq!(first.values.unwrap(), Map::new());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# settle = 20\n"), "{text}");
        assert_eq!((first.text.as_deref(), first.stamp), (Some(text.as_str()), None), "written: looked at again");
        // a line uncommented and changed: the text it read, with the stamp from before the read
        std::fs::write(&path, text.replace("# settle = 20", "settle = 5")).unwrap();
        let read = prepare(&root, &m, &|_| None);
        assert_eq!(Value::Object(read.values.unwrap()), json!({"settle": 5}));
        assert_eq!(read.text.as_deref(), Some(text.replace("# settle = 20", "settle = 5").as_str()));
        assert_eq!(read.stamp, stamp(&path));
        // a bad value and an unknown key keep it from starting, each named
        std::fs::write(&path, text.replace("# settle = 20", "settle = -5\nspeed = 2")).unwrap();
        let why = prepare(&root, &m, &|_| None).values.unwrap_err();
        assert!(why.contains("/demo/config.toml: settle must be at least 0 (it's -5); speed isn't one of"), "{why}");
        // not TOML
        std::fs::write(&path, "settle = = 1\n").unwrap();
        assert!(prepare(&root, &m, &|_| None).values.unwrap_err().contains("config.toml isn't valid TOML (line 1"));
        // a new version with a new key: written again, what was set kept
        std::fs::write(&path, text.replace("# settle = 20", "settle = 5")).unwrap();
        let newer = manifest("0.3.0", "\n[settings.properties.speed]\ntype = \"integer\"\ndefault = 1\n");
        assert_eq!(Value::Object(prepare(&root, &newer, &|_| None).values.unwrap()), json!({"settle": 5}));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# extension demo 0.3.0 ") && text.contains("# speed = 1\n"), "{text}");
        assert!(text.contains("\nsettle = 5\n"), "{text}");
        // a new version whose schema refuses what's set: not written for it, and it says why
        let mut narrower: Manifest = manifest("0.4.0", "");
        narrower.settings = Some(
            toml::Value::try_from(
                json!({"type": "object", "properties": {"settle": {"type": "number", "maximum": 3}}}),
            )
            .unwrap(),
        );
        assert!(prepare(&root, &narrower, &|_| None).values.unwrap_err().contains("settle must be at most 3 (it's 5)"));
        assert!(std::fs::read_to_string(&path).unwrap().contains("# extension demo 0.3.0 "), "left as it was");
        // one with no settings: its folder, no file; a file someone made is checked all the same
        let bare: Manifest =
            toml::from_str(&MANIFEST[..MANIFEST.find("[settings]").unwrap()].replace("demo", "bare")).unwrap();
        assert_eq!(prepare(&root, &bare, &|_| None).values.unwrap(), Map::new());
        assert!(root.join("bare").is_dir() && !file(&root, "bare").exists());
        std::fs::write(file(&root, "bare"), "x = 1\n").unwrap();
        assert!(prepare(&root, &bare, &|_| None).values.unwrap_err().ends_with("x isn't a setting: bare has none"));
        // set and unset, from the command line
        set(&root, &newer, "speed", Some(json!(3))).unwrap();
        set(&root, &newer, "settle", None).unwrap();
        assert_eq!(Value::Object(values(&root, "demo").unwrap()), json!({"speed": 3}));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// MB-539 (thread 6914 [16545]): spacesheep 0.4.0 dropped its `agents` setting, and the file it had
    /// written for 0.3.0 still set it. A version move takes out what only the old version had, says each,
    /// and keeps the rest; a key no version had (a typo) still keeps it stopped, and nothing's taken out
    /// while the rest don't fit, as the old version then goes on with them.
    #[test]
    fn a_version_move_takes_out_what_only_the_old_version_had() {
        let root = tmp("move-keys");
        let path = file(&root, "demo");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = manifest("0.2.0", "");
        let mut newer = manifest("0.3.0", "");
        newer.settings = Some(
            toml::Value::try_from(
                json!({"type": "object", "properties": {"settle": {"type": "number", "maximum": 6}}}),
            )
            .unwrap(),
        );
        let was = |v: &str| (v == "0.2.0").then(|| old.clone());
        let written = render("demo", Some(&old), &map(json!({"markers": false, "settle": 5})));
        let with = |extra: &str| written.replace("\nsettle = 5\n", &format!("\nsettle = 5\n{extra}"));

        // a typo no version had: refused as before, and nothing's taken out
        std::fs::write(&path, with("setle = 4\n")).unwrap();
        let typo = prepare(&root, &newer, &was);
        assert_eq!(typo.values.unwrap_err(), format!("{}: setle isn't one of demo's settings (settle)", tilde(&path)));
        assert!(typo.taken_out.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), with("setle = 4\n"), "left as it was");
        // the rest don't fit the new one: the old one goes on, so its key stays
        std::fs::write(&path, written.replace("\nsettle = 5\n", "\nsettle = 9\n")).unwrap();
        let narrow = prepare(&root, &newer, &was);
        assert!(narrow.values.unwrap_err().ends_with("config.toml: settle must be at most 6 (it's 9)"));
        assert!(narrow.taken_out.is_empty() && std::fs::read_to_string(&path).unwrap().contains("\nmarkers = false\n"));
        // the old version isn't installed here any more: nothing says markers was a setting, so it's refused
        std::fs::write(&path, &written).unwrap();
        let unknown = prepare(&root, &newer, &|_| None).values.unwrap_err();
        assert!(unknown.ends_with("markers isn't one of demo's settings (settle)"), "{unknown}");

        // the move: markers goes, said; settle stays; the file's written for 0.3.0
        let moved = prepare(&root, &newer, &was);
        assert_eq!(Value::Object(moved.values.unwrap()), json!({"settle": 5}));
        assert_eq!(
            moved.taken_out,
            [format!("demo 0.3.0 has no setting markers any more: taken out of {}", tilde(&path))]
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# Settings for Demo on this machine. "), "{text}");
        assert!(text.contains("\n# extension demo 0.3.0 ") && text.contains("\nsettle = 5\n"), "{text}");
        assert!(!text.contains("markers"), "{text}");
        assert_eq!(moved.text.as_deref(), Some(text.as_str()));
        // from then on it's 0.3.0's file: nothing more to take out, and a key put back is refused
        assert!(prepare(&root, &newer, &was).taken_out.is_empty());
        std::fs::write(&path, format!("{text}markers = true\n")).unwrap();
        let back = prepare(&root, &newer, &was).values.unwrap_err();
        assert!(back.ends_with("markers isn't one of demo's settings (settle)"), "{back}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_default_with_a_newline_stays_one_comment() {
        let m = manifest("0.2.0", "\n[settings.properties.banner]\ntype = \"string\"\ndefault = \"line one\\nline two \\\"quoted\\\" \\u007F\"\n");
        let text = render("demo", Some(&m), &map(json!({"path": "a\nb"})));
        assert!(text.contains("# banner = \"line one\\nline two \\\"quoted\\\" \\u007F\"\n"), "{text}");
        assert!(text.contains("\npath = \"a\\nb\"\n"), "{text}");
        assert!(!text.contains("\"\"\""), "{text}");
        assert_eq!(Value::Object(parse(&text).unwrap()), json!({"path": "a\nb"}));
        let open = text.replace("# banner = ", "banner = ");
        assert_eq!(parse(&open).unwrap()["banner"], json!("line one\nline two \"quoted\" \u{7f}"));
    }

    /// A Mac-like agent.toml: the node's keys, a commented-out block above the table, comments inside and
    /// after it, and another table after.
    const AGENT: &str = "# the node's\nname = \"studio\"\ntoken = \"t0k\"\nextensions = [\"demo\", \"other\"]\n\n\
                         # [[rules]]\n# match = \"*.mov\"\n# skip = true\n\n\
                         [extension_settings.demo]\n# its checkout\nsettle = 7 # seconds\nignore = [\n  \"tmp\",\n]\n\n\
                         # after demo's\n[extension_settings.other]\nspeed = 2\n\n[rules]\nquiet = true\n";

    #[test]
    fn only_the_tables_own_lines_leave_agent_toml() {
        let all = without(AGENT, &["demo".into(), "other".into()]).unwrap();
        assert_eq!(
            all,
            "# the node's\nname = \"studio\"\ntoken = \"t0k\"\nextensions = [\"demo\", \"other\"]\n\n\
             # [[rules]]\n# match = \"*.mov\"\n# skip = true\n\n\n# after demo's\n\n[rules]\nquiet = true\n"
        );
        let one = without(AGENT, &["demo".into()]).unwrap();
        assert!(one.contains("# skip = true\n\n\n# after demo's\n[extension_settings.other]\nspeed = 2\n"), "{one}");
        // a header of its own, dotted and inline ones
        let other =
            "[extension_settings]\n# kept? no: inside it\ndemo = { settle = 1 }\nother.speed = 2\n\n[rules]\nx = 1\n";
        assert_eq!(
            without(other, &["demo".into()]).unwrap(),
            "[extension_settings]\n# kept? no: inside it\nother.speed = 2\n\n[rules]\nx = 1\n"
        );
        assert_eq!(without(other, &["demo".into(), "other".into()]).unwrap(), "\n[rules]\nx = 1\n");
        let dotted = "a = 1\nextension_settings.demo.settle = 3\nb = 2\n";
        assert_eq!(without(dotted, &["demo".into()]).unwrap(), "a = 1\nb = 2\n");
        let inline = "a = 1\nextension_settings = { demo = { settle = 3 }, other = 1 }\n";
        assert!(without(inline, &["demo".into()]).unwrap_err().contains("inline"));
        assert_eq!(without(inline, &["demo".into(), "other".into()]).unwrap(), "a = 1\n");
        // a nested table moves with its extension's
        let nested =
            "[extension_settings.demo]\nsettle = 1\n[extension_settings.demo.video]\nheight = 720\n[rules]\nx = 1\n";
        assert_eq!(without(nested, &["demo".into()]).unwrap(), "[rules]\nx = 1\n");
    }

    fn record(path: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn agent_toml_tables_move_once() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("move");
        let (agent, root, rec) = (d.join("agent.toml"), d.join("config"), d.join("state/settings-moved.json"));
        std::fs::write(&agent, AGENT).unwrap();
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o600)).unwrap();
        // other's file already sets something: the table's values go over it
        std::fs::create_dir_all(root.join("other")).unwrap();
        std::fs::write(file(&root, "other"), "speed = 1\nkeep = true\n").unwrap();
        let m = manifest("0.2.0", "");
        let find = |id: &str| (id == "demo").then(|| m.clone());
        let moved = move_from_agent_toml(&agent, &root, &rec, "2026-10-09", &find).unwrap();
        assert_eq!(moved, Moved { moved: vec!["demo".into(), "other".into()], stuck: BTreeMap::new(), done: true });
        // each to its file, demo's written whole from its manifest
        let demo = std::fs::read_to_string(file(&root, "demo")).unwrap();
        assert!(demo.contains("\nsettle = 7\n") && demo.contains("# extension demo 0.2.0 "), "{demo}");
        assert_eq!(Value::Object(values(&root, "other").unwrap()), json!({"keep": true, "speed": 2}));
        // out of agent.toml, only the tables' lines; its mode kept; the old file kept beside it
        assert_eq!(std::fs::read_to_string(&agent).unwrap(), without(AGENT, &["demo".into(), "other".into()]).unwrap());
        assert!(std::fs::read_to_string(&agent).unwrap().contains("# [[rules]]\n# match = \"*.mov\"\n"));
        assert_eq!(std::fs::metadata(&agent).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(d.join("agent.toml.bak-extconf-2026-10-09")).unwrap(), AGENT);
        let r = record(&rec);
        assert_eq!(
            (r["done"].clone(), r["moved"]["demo"].clone()),
            (json!(true), json!({"settle": 7, "ignore": ["tmp"]}))
        );
        // done: a table put back afterwards isn't moved (it's an error the node reports)
        let now = std::fs::read_to_string(&agent).unwrap();
        std::fs::write(&agent, format!("{now}\n[extension_settings.demo]\nsettle = 9\n")).unwrap();
        assert!(move_from_agent_toml(&agent, &root, &rec, "2026-10-10", &find).unwrap().done);
        assert!(std::fs::read_to_string(&agent).unwrap().contains("settle = 9"));
        let table: toml::Table = std::fs::read_to_string(&agent).unwrap().parse().unwrap();
        assert!(left_in_agent_toml(&table, "demo") && !left_in_agent_toml(&table, "other"));
        assert!(left_behind("demo", &root).contains("isn't read: demo's settings are in"));
        // a node with no agent.toml table: done, nothing written
        let d3 = tmp("move-none");
        std::fs::write(d3.join("agent.toml"), "name = \"x\"\n").unwrap();
        let none = move_from_agent_toml(&d3.join("agent.toml"), &root, &d3.join("m.json"), "2026-10-09", &find);
        assert!(none.unwrap().done && record(&d3.join("m.json"))["done"] == json!(true));
        assert!(!d3.join("agent.toml.bak-extconf-2026-10-09").exists());
        for x in [d, d3] {
            let _ = std::fs::remove_dir_all(x);
        }
    }

    #[test]
    fn what_can_move_does_and_the_rest_says_why() {
        let d = tmp("move-some");
        let (agent, root, rec) = (d.join("agent.toml"), d.join("config"), d.join("moved.json"));
        let text =
            "name = \"x\"\n[extension_settings]\nnot_a_table = 3\n[extension_settings.open-design]\npath = \"a\"\n\
                    [extension_settings.demo]\nsettle = 1\n[extension_settings.broken]\nspeed = 2\n";
        std::fs::write(&agent, text).unwrap();
        std::fs::create_dir_all(root.join("broken")).unwrap();
        std::fs::write(file(&root, "broken"), "speed = = 1\n").unwrap();
        let moved = move_from_agent_toml(&agent, &root, &rec, "2026-10-09", &|_| None).unwrap();
        assert_eq!((moved.moved.clone(), moved.done), (vec!["demo".to_string()], false));
        let stuck = |k: &str| moved.stuck.get(k).cloned().unwrap_or_default();
        assert!(stuck("open-design").contains("\"open-design\" isn't an extension's id"), "{moved:?}");
        assert!(stuck("not_a_table").contains("it isn't a table"), "{moved:?}");
        assert!(stuck("broken").contains("isn't valid TOML") && stuck("broken").contains("Fix that file"), "{moved:?}");
        for k in ["open-design", "not_a_table", "broken"] {
            assert!(stuck(k).contains("still the only copy of these settings"), "{k}: {}", stuck(k));
        }
        // only demo's lines went
        assert_eq!(
            std::fs::read_to_string(&agent).unwrap(),
            "name = \"x\"\n[extension_settings]\nnot_a_table = 3\n[extension_settings.open-design]\npath = \"a\"\n\
             [extension_settings.broken]\nspeed = 2\n"
        );
        // broken's file fixed: it goes at the next try; demo's isn't written again, and no second backup
        std::fs::write(file(&root, "demo"), "settle = 4\n").unwrap();
        std::fs::write(file(&root, "broken"), "speed = 1\n").unwrap();
        let again = move_from_agent_toml(&agent, &root, &rec, "2026-10-09", &|_| None).unwrap();
        assert_eq!(again.moved, ["broken"]);
        assert_eq!(Value::Object(values(&root, "demo").unwrap()), json!({"settle": 4}), "a later change stays");
        assert_eq!(Value::Object(values(&root, "broken").unwrap()), json!({"speed": 2}));
        assert!(!d.join("agent.toml.bak-extconf-2026-10-09-2").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_read_only_agent_toml_moves_its_tables_once_and_keeps_no_copies() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("move-ro");
        let (real, agent, root, rec) =
            (d.join("nix/agent.toml"), d.join("agent.toml"), d.join("config"), d.join("moved.json"));
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "name = \"x\"\n[extension_settings.demo]\nsettle = 1\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o444)).unwrap();
        std::os::unix::fs::symlink(&real, &agent).unwrap();
        let first = move_from_agent_toml(&agent, &root, &rec, "2026-10-09", &|_| None).unwrap();
        assert_eq!((first.moved.clone(), first.done), (vec!["demo".to_string()], false));
        assert!(first.stuck["demo"].contains("agent.toml can't be written"), "{first:?}");
        assert!(first.stuck["demo"].contains("settings moved to"), "{first:?}");
        // a change made since stays; nothing's kept as a backup, now or on any later try
        std::fs::write(file(&root, "demo"), "settle = 5\n").unwrap();
        for _ in 0..2 {
            let again = move_from_agent_toml(&agent, &root, &rec, "2026-10-09", &|_| None).unwrap();
            assert!(again.moved.is_empty() && again.stuck.contains_key("demo"), "{again:?}");
        }
        assert_eq!(Value::Object(values(&root, "demo").unwrap()), json!({"settle": 5}));
        assert!(std::fs::read_dir(&d).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("bak-extconf")));
        assert!(std::fs::symlink_metadata(&agent).unwrap().file_type().is_symlink());
        // writable again: the table goes, through the symlink, kept once first; done
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o644)).unwrap();
        let last = move_from_agent_toml(&agent, &root, &rec, "2026-10-09", &|_| None).unwrap();
        assert!(last.done && last.moved.is_empty(), "{last:?}");
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "name = \"x\"\n");
        assert!(std::fs::symlink_metadata(&agent).unwrap().file_type().is_symlink());
        assert_eq!(Value::Object(values(&root, "demo").unwrap()), json!({"settle": 5}));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn keys_and_dates() {
        assert_eq!(split("node.extensions.dailies.stable_seconds"), Some(("dailies", Some("stable_seconds"))));
        assert_eq!(split("node.extensions.dailies"), Some(("dailies", None)));
        assert_eq!(split("node.extensions"), Some(("", None)));
        assert_eq!(split("node.terminal.default"), None);
        assert_eq!(split("app.panes.agents"), None);
        let t = today();
        assert!(t.len() == 10 && t.starts_with("20") && t.as_bytes()[4] == b'-', "{t}");
    }
}
