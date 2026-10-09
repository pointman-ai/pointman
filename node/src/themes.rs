//! Theme files (docs/dev/themes.md; James, thread 5827 [6198]; MB-382). Each theme is one TOML file,
//! checked against themes/schema.toml, the one list of keys the apps, core and this share. The built-in ones
//! are the repo's themes/*.toml, built into this binary; a person's own live in core and in
//! `~/.config/pointman/themes/<id>.toml` on each machine they approved, which the node keeps in step both
//! ways, as it does app.toml (appconfig.rs).
//!
//! Keeping the folder in step is a three-way merge for each theme: what the folder says now, what it said
//! when it last agreed with core (kept beside the node's state in `themes.synced/`), and core. A file that
//! changed since then goes to core (added, edited, or taken out: deleted); one that didn't follows core. A
//! file that isn't a theme stays as it is and isn't sent, and the node says why once.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

use crate::appconfig;
use crate::config;
use crate::stream::Stream;

/// themes/schema.toml, as this build has it.
pub const SCHEMA: &str = include_str!("../../themes/schema.toml");
// `BUILTIN`: every themes/<id>.toml as (id, file), by id (build.rs)
include!(concat!(env!("OUT_DIR"), "/builtin_themes.rs"));

/// The most one file may be (core's too).
pub const MAX_BYTES: usize = 64 * 1024;

/// `$XDG_CONFIG_HOME/pointman/themes`, else `~/.config/pointman/themes`.
pub fn folder() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| config::home().join(".config"));
    base.join("pointman/themes")
}

/// Each theme as it was when the folder last agreed with core, kept with the node's state: the merge's base.
pub fn synced_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("themes.synced")
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).unwrap())
}

/// A theme's id: `^[a-z][a-z0-9-]{1,31}$`, its file's name.
pub fn is_id(s: &str) -> bool {
    static ID: OnceLock<Regex> = OnceLock::new();
    re(&ID, r"^[a-z][a-z0-9-]{1,31}$").is_match(s)
}

/// The built-in theme called `id`.
pub fn builtin(id: &str) -> Option<&'static str> {
    BUILTIN.iter().find(|(i, _)| *i == id).map(|(_, t)| *t)
}

// ------------------------------------------------------------------------------------------------ checks

/// One thing wrong with a file: its key (`hues.accent`, `scene.layer[2].size`; empty for the file) and line.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub path: String,
    pub message: String,
    pub line: Option<usize>,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(n) = self.line {
            write!(f, "line {n}: ")?;
        }
        if self.path.is_empty() {
            write!(f, "{}", self.message)
        } else {
            write!(f, "{}: {}", self.path, self.message)
        }
    }
}

fn problem(path: impl Into<String>, message: impl Into<String>, line: Option<usize>) -> Problem {
    Problem { path: path.into(), message: message.into(), line }
}

/// A TOML file as JSON, its tables' keys in the file's order (a date, or a float JSON can't hold, as
/// `{"$toml": "…"}`, which no key takes).
pub fn parse(text: &str) -> Result<Map<String, Value>, Problem> {
    let doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
        let line = e.span().map(|s| text[..s.start.min(text.len())].matches('\n').count() + 1);
        problem("", format!("isn't TOML: {}", e.message().trim()), line)
    })?;
    Ok(table(doc.as_table()))
}

fn table(t: &toml_edit::Table) -> Map<String, Value> {
    t.iter()
        .filter_map(|(k, item)| {
            let v = match item {
                toml_edit::Item::None => return None,
                toml_edit::Item::Value(v) => value(v),
                toml_edit::Item::Table(t) => Value::Object(table(t)),
                toml_edit::Item::ArrayOfTables(a) => Value::Array(a.iter().map(|t| Value::Object(table(t))).collect()),
            };
            Some((k.to_string(), v))
        })
        .collect()
}

fn value(v: &toml_edit::Value) -> Value {
    use toml_edit::Value as V;
    match v {
        V::String(s) => json!(s.value()),
        V::Integer(i) => json!(*i.value()),
        V::Float(f) => serde_json::Number::from_f64(*f.value())
            .map(Value::Number)
            .unwrap_or_else(|| json!({"$toml": f.value().to_string()})),
        V::Boolean(b) => json!(*b.value()),
        V::Datetime(d) => json!({"$toml": d.value().to_string()}),
        V::Array(a) => Value::Array(a.iter().map(value).collect()),
        V::InlineTable(t) => Value::Object(t.iter().map(|(k, v)| (k.to_string(), value(v))).collect()),
    }
}

/// themes/schema.toml, read: every key a theme file takes.
pub struct Schema {
    root: Map<String, Value>,
}

impl Schema {
    pub fn parse(text: &str) -> Result<Schema, String> {
        parse(text).map(|root| Schema { root }).map_err(|p| format!("schema.toml: {p}"))
    }

    /// This build's.
    pub fn builtin() -> &'static Schema {
        static S: OnceLock<Schema> = OnceLock::new();
        S.get_or_init(|| Schema::parse(SCHEMA).expect("themes/schema.toml is TOML"))
    }

    fn file(&self) -> Map<String, Value> {
        self.root.get("file").and_then(Value::as_object).cloned().unwrap_or_default()
    }

    fn sections(&self) -> Vec<(&String, &Map<String, Value>)> {
        self.root
            .iter()
            .filter(|(k, _)| *k != "file" && *k != "layer")
            .filter_map(|(k, v)| v.as_object().map(|o| (k, o)))
            .collect()
    }

    fn kinds(&self) -> Map<String, Value> {
        self.root.get("layer").and_then(Value::as_object).cloned().unwrap_or_default()
    }

    fn system(&self) -> BTreeSet<String> {
        self.root["system_colors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect()
    }
}

/// Where each table and key is in the file: the line a problem names (as core's themes.Lines finds it).
struct Lines {
    tables: BTreeMap<(String, Option<usize>), usize>,
    keys: BTreeMap<(String, Option<usize>, String), usize>,
}

impl Lines {
    fn new(text: &str) -> Lines {
        static HEADER: OnceLock<Regex> = OnceLock::new();
        static KEY: OnceLock<Regex> = OnceLock::new();
        let header = re(&HEADER, r"^\[(\[?)\s*([A-Za-z0-9_.-]+)\s*\]\]?\s*(#.*)?$");
        let key = re(&KEY, r#"^([A-Za-z0-9_-]+|"[^"]*")\s*="#);
        let (mut tables, mut keys) = (BTreeMap::new(), BTreeMap::new());
        let (mut table, mut index, mut seen) = (String::new(), None, BTreeMap::<String, usize>::new());
        for (n, raw) in text.lines().enumerate() {
            let s = raw.trim();
            if let Some(m) = header.captures(s) {
                table = m[2].to_string();
                index = if m[1].is_empty() {
                    None
                } else {
                    let i = seen.get(&table).map_or(0, |i| i + 1);
                    seen.insert(table.clone(), i);
                    Some(i)
                };
                tables.entry((table.clone(), index)).or_insert(n + 1);
            } else if let Some(m) = key.captures(s) {
                keys.entry((table.clone(), index, m[1].trim_matches('"').to_string())).or_insert(n + 1);
            }
        }
        Lines { tables, keys }
    }

    fn table(&self, table: &str, index: Option<usize>) -> Option<usize> {
        self.tables.get(&(table.to_string(), index)).copied()
    }

    fn key(&self, table: &str, index: Option<usize>, key: &str) -> Option<usize> {
        self.keys.get(&(table.to_string(), index, key.to_string())).copied()
    }
}

/// The file as JSON and every problem with it (none: it's a theme), each with its key and line.
pub fn check(text: &str, schema: &Schema) -> (Option<Map<String, Value>>, Vec<Problem>) {
    match parse(text) {
        Err(p) => (None, vec![p]),
        Ok(doc) => {
            let mut c = Checker {
                schema,
                lines: Lines::new(text),
                system: schema.system(),
                kinds: schema.kinds(),
                problems: vec![],
            };
            c.file(&doc);
            (Some(doc), c.problems)
        }
    }
}

/// Every problem with `text` as the theme of someone's called `id` (its file's name): a theme, whose
/// `[theme] id` is `id`, and not a built-in's.
pub fn check_theme(id: &str, text: &str, schema: &Schema) -> Vec<Problem> {
    if !is_id(id) {
        return vec![problem(
            "theme.id",
            format!("'{id}' isn't an id: a-z, 0-9 and -, 2 to 32, starting with a letter"),
            None,
        )];
    }
    if text.len() > MAX_BYTES {
        return vec![problem("", format!("a theme is at most {} KB", MAX_BYTES / 1024), None)];
    }
    let (doc, problems) = check(text, schema);
    let Some(doc) = doc.filter(|_| problems.is_empty()) else { return problems };
    let line = Lines::new(text).key("theme", None, "id");
    let said = doc["theme"]["id"].as_str().unwrap_or_default();
    if said != id {
        return vec![problem(
            "theme.id",
            format!("is '{said}', but this is '{id}': a theme's id is its file's name"),
            line,
        )];
    }
    if builtin(id).is_some() {
        return vec![problem(
            "theme.id",
            format!("{id} is a built-in theme's: yours need their own, like `pointman themes new my-{id} --from {id}`"),
            line,
        )];
    }
    vec![]
}

struct Checker<'a> {
    schema: &'a Schema,
    lines: Lines,
    system: BTreeSet<String>,
    kinds: Map<String, Value>,
    problems: Vec<Problem>,
}

fn keys_of(spec: &Value) -> Map<String, Value> {
    spec.get("keys").and_then(Value::as_object).cloned().unwrap_or_default()
}

fn joined(m: &Map<String, Value>) -> String {
    m.keys().cloned().collect::<Vec<_>>().join(", ")
}

impl Checker<'_> {
    fn say(&mut self, path: impl Into<String>, message: impl Into<String>, line: Option<usize>) {
        self.problems.push(problem(path, message, line));
    }

    fn file(&mut self, doc: &Map<String, Value>) {
        let top = self.schema.file();
        let sections: Vec<(String, Map<String, Value>)> =
            self.schema.sections().into_iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (key, value) in doc {
            if let Some(spec) = top.get(key) {
                let line = self.lines.key("", None, key);
                self.value(key, value, spec, line);
            } else if let Some((_, sec)) = sections.iter().find(|(n, _)| n == key) {
                match value.as_object() {
                    Some(t) if !t.contains_key("$toml") => {
                        self.table(key, None, t, &keys_of(&Value::Object(sec.clone())), None, None)
                    }
                    _ => {
                        let line = self.lines.key("", None, key);
                        self.say(key, format!("is a table: [{key}]"), line);
                    }
                }
            } else {
                let all: Vec<&str> =
                    top.keys().map(String::as_str).chain(sections.iter().map(|(n, _)| n.as_str())).collect();
                let line = self.lines.table(key, None).or_else(|| self.lines.key("", None, key));
                self.say(key, format!("isn't part of a theme: it has {}", all.join(", ")), line);
            }
        }
        for (key, spec) in &top {
            if spec["required"] == json!(true) && !doc.contains_key(key) {
                self.say(key, "is missing", None);
            }
        }
        for (name, sec) in &sections {
            if sec.get("required") == Some(&json!(true)) && !doc.contains_key(name) {
                self.say(name, format!("is missing: every theme has [{name}]"), None);
            }
        }
    }

    /// A table's keys against the schema's; `name` is how a problem calls it (a layer: scene.layer[i]).
    fn table(
        &mut self,
        table: &str,
        index: Option<usize>,
        value: &Map<String, Value>,
        keys: &Map<String, Value>,
        name: Option<&str>,
        called: Option<&str>,
    ) {
        let name = name.unwrap_or(table).to_string();
        for (k, v) in value {
            let line = self.lines.key(table, index, k);
            match keys.get(k) {
                Some(spec) => self.value(&format!("{name}.{k}"), v, spec, line),
                None => {
                    let called = called.map(str::to_string).unwrap_or_else(|| format!("[{name}]"));
                    self.say(
                        format!("{name}.{k}"),
                        format!("isn't a key of {called}: it takes {}", joined(keys)),
                        line,
                    );
                }
            }
        }
        for (k, spec) in keys {
            if spec["required"] == json!(true) && !value.contains_key(k) {
                let line = self.lines.table(table, index);
                self.say(format!("{name}.{k}"), "is missing", line);
            }
        }
    }

    fn value(&mut self, path: &str, v: &Value, spec: &Value, line: Option<usize>) {
        if let Some(bad) = self.wrong(v, spec, path) {
            self.say(path, bad, line);
        }
    }

    /// What's wrong with `v` as `spec`'s type, if anything.
    fn wrong(&mut self, v: &Value, spec: &Value, path: &str) -> Option<String> {
        let t = spec["type"].as_str().unwrap_or_default();
        let (lo, hi) = (spec["min"].as_f64(), spec["max"].as_f64());
        match t {
            "int" => {
                let Some(n) = v.as_i64().filter(|_| v.is_i64() || v.is_u64()) else {
                    return Some(format!("is a whole number, not {}", shown(v)));
                };
                if let Some(values) = spec["values"].as_array() {
                    if !values.contains(&json!(n)) {
                        let said: Vec<String> = values.iter().map(Value::to_string).collect();
                        return Some(format!("is {}, not {n}", said.join(" or ")));
                    }
                }
                in_range(n as f64, &n.to_string(), lo, hi)
            }
            "number" => match v.as_f64().filter(|_| v.is_number()) {
                Some(n) => in_range(n, &shown(v), lo, hi),
                None => Some(format!("is a number, not {}", shown(v))),
            },
            "bool" => (!v.is_boolean()).then(|| format!("is true or false, not {}", shown(v))),
            "string" => match v.as_str() {
                None => Some(format!("is text, not {}", shown(v))),
                Some(s) => {
                    let n = s.chars().count();
                    (lo.is_some_and(|l| (n as f64) < l) || hi.is_some_and(|h| n as f64 > h))
                        .then(|| format!("is {} characters, not {n}", count(lo, hi)))
                }
            },
            "id" => match v.as_str().filter(|s| is_id(s)) {
                None => Some(format!("is an id (a-z, 0-9 and -, 2 to 32, starting with a letter), not {}", shown(v))),
                // `reserved`: ids the apps use themselves (the look `automatic`)
                Some(id) => spec["reserved"]
                    .as_array()
                    .is_some_and(|r| r.iter().any(|x| x == id))
                    .then(|| format!("can't be {id}: the apps use that id themselves")),
            },
            "enum" => {
                let values = spec["values"].as_array().cloned().unwrap_or_default();
                (!values.contains(v)).then(|| {
                    let said: Vec<&str> = values.iter().filter_map(Value::as_str).collect();
                    format!("is one of {}, not {}", said.join(", "), shown(v))
                })
            }
            "unlock" => {
                static UNLOCK: OnceLock<Regex> = OnceLock::new();
                let ok = re(&UNLOCK, r"^(days_in_a_row|days_on_board|decisions_answered):[0-9]+$");
                (!v.as_str().is_some_and(|s| s.is_empty() || ok.is_match(s)))
                    .then(|| format!("is days_in_a_row:N, days_on_board:N or decisions_answered:N, not {}", shown(v)))
            }
            "color" => {
                let none = v == &json!("") && spec["default"] == json!("");
                (!self.color(v) && !none).then(|| not_color(v))
            }
            "colors" => {
                let Some(list) = v.as_array() else { return Some(format!("is a list of colours, not {}", shown(v))) };
                let n = list.len() as f64;
                if lo.is_some_and(|l| n < l) || hi.is_some_and(|h| n > h) {
                    return Some(format!("is {} colours, not {}", count(lo, hi), list.len()));
                }
                self.items(list)
            }
            "color_or_colors" => match v.as_array() {
                // min/max count a list's colours (2 at least); a single one isn't counted
                Some(list)
                    if (list.len() as f64) < lo.unwrap_or(2.0).max(2.0)
                        || hi.is_some_and(|h| list.len() as f64 > h) =>
                {
                    let least = Some(lo.unwrap_or(2.0).max(2.0));
                    Some(format!("is a colour, or a list of {}, not a list of {}", count(least, hi), list.len()))
                }
                Some(list) => self.items(list),
                None => (!self.color(v)).then(|| not_color(v)),
            },
            "stops" | "glows" => {
                let want: &[&str] = if t == "stops" { &["color", "at"] } else { &["color", "x", "y"] };
                let list = v.as_array().filter(|l| t != "stops" || !l.is_empty());
                let Some(list) = list else {
                    return Some(format!("is a list of {{{}}}, not {}", want.join(", "), shown(v)));
                };
                for (i, item) in list.iter().enumerate() {
                    let i = i + 1;
                    let Some(o) = item.as_object() else {
                        return Some(format!("item {i} is {{{}}}, not {}", want.join(", "), shown(item)));
                    };
                    let has: BTreeSet<&str> = o.keys().map(String::as_str).collect();
                    if has != want.iter().copied().collect() {
                        let said: Vec<&str> = o.keys().map(String::as_str).collect();
                        let said = if said.is_empty() { "nothing".to_string() } else { said.join(", ") };
                        return Some(format!("item {i} has {said}: it takes {}", want.join(", ")));
                    }
                    if !self.color(&o["color"]) {
                        return Some(format!("item {i}'s color {}", not_color(&o["color"])));
                    }
                    for k in &want[1..] {
                        let n = &o[*k];
                        if !n.as_f64().filter(|_| n.is_number()).is_some_and(|x| (0.0..=1.0).contains(&x)) {
                            return Some(format!("item {i}'s {k} is a number from 0 to 1, not {}", shown(n)));
                        }
                    }
                }
                None
            }
            "layers" => {
                let Some(list) = v.as_array().filter(|l| l.iter().all(Value::is_object)) else {
                    return Some(format!("is [[{path}]] tables, not {}", shown(v)));
                };
                let n = list.len() as f64;
                if lo.is_some_and(|l| n < l) || hi.is_some_and(|h| n > h) {
                    // the first one over, as core says it
                    let over = hi.filter(|h| n > *h).and_then(|h| self.lines.table(path, Some(h as usize)));
                    self.say(path, format!("is {} layers, not {}", count(lo, hi), list.len()), over);
                    return None;
                }
                let kinds = self.kinds.clone();
                let names: Vec<&str> = kinds.keys().map(String::as_str).collect();
                for (i, layer) in list.iter().enumerate() {
                    let layer = layer.as_object().unwrap();
                    let name = format!("{path}[{i}]");
                    match layer.get("kind") {
                        None => {
                            let line = self.lines.table(path, Some(i));
                            self.say(format!("{name}.kind"), format!("is missing: one of {}", names.join(", ")), line);
                        }
                        Some(kind) => match kind.as_str().and_then(|k| kinds.get(k).map(|s| (k, s))) {
                            None => {
                                let line = self.lines.key(path, Some(i), "kind");
                                self.say(
                                    format!("{name}.kind"),
                                    format!("is one of {}, not {}", names.join(", "), shown(kind)),
                                    line,
                                );
                            }
                            Some((k, spec)) => {
                                let rest: Map<String, Value> = layer
                                    .iter()
                                    .filter(|(k, _)| *k != "kind")
                                    .map(|(k, v)| (k.clone(), v.clone()))
                                    .collect();
                                self.table(
                                    path,
                                    Some(i),
                                    &rest,
                                    &keys_of(spec),
                                    Some(&name),
                                    Some(&format!("a {k} layer")),
                                );
                            }
                        },
                    }
                }
                None
            }
            other => Some(format!("has a type themes/schema.toml says ({other}) that this doesn't know")),
        }
    }

    fn items(&self, list: &[Value]) -> Option<String> {
        list.iter().enumerate().find(|(_, c)| !self.color(c)).map(|(i, c)| format!("item {} {}", i + 1, not_color(c)))
    }

    fn color(&self, v: &Value) -> bool {
        static COLOR: OnceLock<Regex> = OnceLock::new();
        match v.as_str() {
            Some(s) => match s.strip_prefix("system.") {
                Some(name) => self.system.contains(name),
                None => re(&COLOR, r"^#[0-9A-Fa-f]{6}([0-9A-Fa-f]{2})?$").is_match(s),
            },
            None => false,
        }
    }
}

fn not_color(v: &Value) -> String {
    format!("is a colour (\"#RRGGBB\", \"#RRGGBBAA\" or \"system.<name>\"), not {}", shown(v))
}

fn shown(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::String(_) => v.to_string(), // quoted, a newline as \n
        Value::Object(o) => {
            o.get("$toml").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| "a table".into())
        }
        Value::Array(_) => "a list".into(),
        Value::Number(n) => n.to_string(),
        Value::Null => "nothing".into(),
    }
}

fn in_range(n: f64, said: &str, lo: Option<f64>, hi: Option<f64>) -> Option<String> {
    (lo.is_some_and(|l| n < l) || hi.is_some_and(|h| n > h)).then(|| format!("is {}, not {said}", count(lo, hi)))
}

fn count(lo: Option<f64>, hi: Option<f64>) -> String {
    match (lo, hi) {
        (Some(l), Some(h)) if l == h => format!("{l}"),
        (Some(l), Some(h)) => format!("{l} to {h}"),
        (Some(l), None) => format!("at least {l}"),
        (None, Some(h)) => format!("at most {h}"),
        (None, None) => String::new(),
    }
}

// ------------------------------------------------------------------------------------------------ the folder

/// A folder of theme files as the node reads it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Folder {
    /// Each `<id>.toml` it could read, by id.
    pub files: BTreeMap<String, String>,
    /// Each `<id>.toml` it couldn't (not UTF-8, no permission, a folder, a symlink), and why. They're left
    /// be: never sent, deleted in core, written or taken out (MB-382's review: one counted as deleted).
    pub unreadable: BTreeMap<String, String>,
}

/// Reads a folder of theme files. No folder at all is an empty one; one that's there but can't be listed
/// is an error, so nothing is sent or written for it.
pub fn read_folder(dir: &Path) -> Result<Folder, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Folder::default()),
        Err(e) => return Err(format!("can't list {}: {e}", dir.display())),
    };
    let mut out = Folder::default();
    for entry in entries {
        let entry = entry.map_err(|e| format!("can't list {}: {e}", dir.display()))?;
        let name = entry.file_name();
        let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".toml")).filter(|id| is_id(id)) else {
            continue;
        };
        match plain(&entry.path()) {
            Plain::Text(text) => {
                out.files.insert(id.to_string(), text);
            }
            Plain::Missing => {} // gone since it was listed
            Plain::Other(why) => {
                out.unreadable.insert(id.to_string(), why);
            }
        }
    }
    Ok(out)
}

/// One `<id>.toml` as the node may read and write it.
#[derive(Debug, PartialEq)]
enum Plain {
    Missing,
    Text(String),
    /// Anything else (a symlink, a folder, not UTF-8, unreadable), and why.
    Other(String),
}

fn plain(file: &Path) -> Plain {
    let meta = match std::fs::symlink_metadata(file) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Plain::Missing,
        Err(e) => return Plain::Other(format!("can't be read: {e}")),
    };
    if meta.file_type().is_symlink() {
        return Plain::Other("is a symlink: the node keeps plain files only".into());
    }
    if !meta.is_file() {
        return Plain::Other("isn't a file".into());
    }
    match std::fs::read(file) {
        Ok(bytes) => {
            String::from_utf8(bytes).map(Plain::Text).unwrap_or_else(|_| Plain::Other("isn't UTF-8 text".into()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Plain::Missing,
        Err(e) => Plain::Other(format!("can't be read: {e}")),
    }
}

/// `name` in `dir`, written whole and renamed over: over a symlink there, never through it.
fn put_file(dir: &Path, name: &str, text: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, dir.join(name)))
        .map_err(|e| format!("writing {}: {e}", dir.join(name).display()))
}

/// The `.toml` files in a folder whose names aren't ids, so aren't themes (`My Theme.toml`). The node's own
/// conflict copies (`<id>.conflict-<when>.toml`) aren't listed.
pub fn misnamed(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && !n.contains(".conflict-"))
        .filter(|n| n.strip_suffix(".toml").is_some_and(|id| !is_id(id)))
        .collect();
    out.sort();
    out
}

/// What to do about one theme.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Send the file to core: added or changed in the folder.
    Put(String, String),
    /// Send the file to core, which changed it too: its copy is kept beside it first, as
    /// `<id>.conflict-<when>.toml` (not synced). The file and core's text.
    Conflict(String, String, String),
    /// Delete it in core: taken out of the folder.
    Delete(String),
    /// Taken out of the folder, but changed elsewhere since: core's is written back instead of deleted.
    Restore(String),
    /// Leave the file as it is and send nothing: it isn't a theme, or can't be read (why).
    Keep(String, String),
}

/// What changed in the folder since it last agreed with core (`base`), to send. A file with no base (new,
/// or the first sync here) is sent only if core's differs, keeping core's beside it; one is deleted in core
/// only if core still has what the folder last agreed with, so a first sync never deletes anything.
pub fn changes(
    now: &Folder,
    base: &BTreeMap<String, String>,
    core: &BTreeMap<String, String>,
    schema: &Schema,
) -> Vec<Step> {
    let ids: BTreeSet<&String> = now.files.keys().chain(base.keys()).chain(now.unreadable.keys()).collect();
    let mut out = vec![];
    for id in ids {
        if let Some(why) = now.unreadable.get(id) {
            out.push(Step::Keep(id.clone(), format!("{id}.toml {why}")));
            continue;
        }
        let (n, b, c) = (now.files.get(id), base.get(id), core.get(id));
        if n == b {
            continue; // not changed here: it follows core
        }
        match (n, c) {
            (Some(text), c) if Some(text) == c => {} // core has it already
            (Some(text), c) => {
                let problems = check_theme(id, text, schema);
                if let Some(first) = problems.first() {
                    let more = match problems.len() {
                        1 => String::new(),
                        n => format!(" (and {} more)", n - 1),
                    };
                    out.push(Step::Keep(id.clone(), format!("{id}.toml: {first}{more}")));
                } else if let Some(theirs) = c.filter(|c| Some(*c) != b) {
                    out.push(Step::Conflict(id.clone(), text.clone(), theirs.clone()));
                } else {
                    out.push(Step::Put(id.clone(), text.clone()));
                }
            }
            (None, None) => {} // gone both sides
            (None, Some(c)) if Some(c) == b => out.push(Step::Delete(id.clone())),
            (None, Some(_)) => out.push(Step::Restore(id.clone())),
        }
    }
    out
}

/// What a sync did.
#[derive(Debug, Default, PartialEq)]
pub struct Synced {
    /// Sent to core.
    pub put: Vec<String>,
    pub deleted: Vec<String>,
    /// Written in the folder from core, and taken out of it (deleted in core).
    pub wrote: Vec<String>,
    pub removed: Vec<String>,
    /// Files left as they are, and why: they aren't themes, or can't be read.
    pub kept: Vec<String>,
    /// Changed here and in core: core's copy, kept beside the file (its name).
    pub conflicts: Vec<String>,
    /// Taken out here but changed elsewhere: written back.
    pub restored: Vec<String>,
    /// The folder as it was when this sync read it: anything saved since is the next sync's (and so is
    /// what this one wrote there, which finds nothing to do).
    pub seen: Vec<(String, SystemTime, u64)>,
}

/// After sending: the folder as core has it, but the files kept (the next sync's three-way, against their
/// old base) and any saved again meanwhile (never overwritten). The base always follows core, for every
/// theme not kept, so a save during the sync (a revert, a rename) is then a change against core's.
pub fn finish(
    dir: &Path,
    synced: &Path,
    read: &Folder,
    core: &BTreeMap<String, String>,
    kept: &BTreeSet<String>,
    did: &mut Synced,
) -> Result<(), String> {
    let base = read_folder(synced)?.files;
    let ids: BTreeSet<&String> = read.files.keys().chain(core.keys()).chain(base.keys()).collect();
    for id in ids {
        if kept.contains(id) || read.unreadable.contains_key(id) {
            continue;
        }
        let name = format!("{id}.toml");
        let file = dir.join(&name);
        let now = plain(&file);
        let unchanged = match &now {
            Plain::Missing => !read.files.contains_key(id),
            Plain::Text(t) => read.files.get(id) == Some(t),
            Plain::Other(_) => false,
        };
        if unchanged {
            match core.get(id) {
                Some(text) if now != Plain::Text(text.clone()) => {
                    put_file(dir, &name, text)?;
                    did.wrote.push(id.clone());
                }
                None if now != Plain::Missing => {
                    std::fs::remove_file(&file).map_err(|e| format!("removing {}: {e}", file.display()))?;
                    did.removed.push(id.clone());
                }
                _ => {}
            }
        }
        match core.get(id) {
            Some(text) if base.get(id) != Some(text) => put_file(synced, &name, text)?,
            None if base.contains_key(id) => {
                let _ = std::fs::remove_file(synced.join(&name));
            }
            _ => {}
        }
    }
    Ok(())
}

/// Core's list (`GET /v1/node/themes`, or a PUT's answer) as id → file. Only ids: a name core sends that
/// isn't one (`../x`) is never a path here.
pub fn listed(v: &Value) -> BTreeMap<String, String> {
    v["themes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Some((t["id"].as_str().filter(|id| is_id(id))?.to_string(), t["toml"].as_str()?.to_string())))
        .collect()
}

fn version(v: &Value) -> i64 {
    v["version"].as_i64().unwrap_or(0)
}

/// Where the base for this person's themes in `dir` is kept: one folder each under `root`, so another
/// person (the machine approved again) or another folder (XDG_CONFIG_HOME) starts as a first sync.
pub fn base_for(root: &Path, person: &str, dir: &Path) -> PathBuf {
    // the path as given, never canonicalised: that changes once the folder exists, and the base with it
    let key = format!("{:x}", Sha256::digest(format!("{person}\n{}", dir.display()).as_bytes()));
    root.join(&key[..16])
}

/// `<id>.conflict-<UTC time>.toml`: a name that isn't an id, so it's never synced.
fn conflict_name(id: &str) -> String {
    let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // days since 1970 to a civil date (Howard Hinnant's algorithm)
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{id}.conflict-{y:04}{m:02}{d:02}-{:02}{:02}{:02}.toml", rest / 3600, rest % 3600 / 60, rest % 60)
}

// ------------------------------------------------------------------------------------------------ the node's half

/// How a send went.
enum Sent {
    Done(Value),
    /// Another change got there first: start again from core's list.
    Stale,
    /// Core says the file isn't a theme (its schema newer than this node's): kept, with why.
    Refused(String),
}

struct Node {
    core: appconfig::Node,
    /// Files core refused (a newer schema than this node's), by id: the file and why. Not sent again
    /// until they change.
    refused: std::sync::Mutex<BTreeMap<String, (String, String)>>,
}

impl Node {
    async fn get(&self) -> Result<Value, String> {
        match self.core.call("GET", "/v1/node/themes", None).await? {
            (200..=299, v) => Ok(v),
            (status, v) => Err(format!("GET /v1/node/themes: {status} {}", appconfig::message(&v))),
        }
    }

    async fn send(&self, step: &Step, at: i64) -> Result<Sent, String> {
        let (method, id, body) = match step {
            Step::Put(id, text) | Step::Conflict(id, text, _) => ("PUT", id, json!({"version": at, "toml": text})),
            Step::Delete(id) => ("DELETE", id, json!({"version": at})),
            Step::Keep(..) | Step::Restore(_) => unreachable!(),
        };
        let path = format!("/v1/node/themes/{id}");
        match self.core.call(method, &path, Some(&body)).await? {
            (200..=299, v) => Ok(Sent::Done(v)),
            (409, _) => Ok(Sent::Stale),
            (404, _) if method == "DELETE" => Ok(Sent::Done(self.get().await?)), // gone already
            (400, v) => Ok(Sent::Refused(format!("{id}.toml: {}", appconfig::message(&v)))),
            (status, v) => Err(format!("{method} {path}: {status} {}", appconfig::message(&v))),
        }
    }

    /// One sync: what changed in the folder goes to core, then the folder follows core. Starts again from
    /// core's list (at most 3 times) when another change gets there first. The base is kept under
    /// `bases`, one for each person and folder.
    async fn sync(&self, dir: &Path, bases: &Path) -> Result<Synced, String> {
        for _ in 0..3 {
            let mut list = self.get().await?;
            let person = list["person"].as_str().filter(|p| !p.is_empty()).map(str::to_string);
            let Some(person) = person else { return Err("core didn't say whose themes these are".into()) };
            let synced = base_for(bases, &person, dir);
            // no folder at all (never made, or XDG_CONFIG_HOME pointing elsewhere now) is a first sync: it
            // deletes nothing in core, where a folder emptied by hand deletes what was in it
            let (seen, read, base) = crate::runs::off_runtime(|| -> Result<_, String> {
                let base = if dir.is_dir() { read_folder(&synced)?.files } else { BTreeMap::new() };
                Ok((stamp(dir), read_folder(dir)?, base))
            })?;
            let mut steps = changes(&read, &base, &listed(&list), Schema::builtin());
            {
                let refused = self.refused.lock().unwrap();
                for step in &mut steps {
                    if let Step::Put(id, text) | Step::Conflict(id, text, _) = step {
                        if let Some((_, why)) = refused.get(id).filter(|(was, _)| was == text) {
                            *step = Step::Keep(id.clone(), why.clone());
                        }
                    }
                }
            }
            let mut did = Synced { seen, ..Synced::default() };
            let mut kept = BTreeSet::new();
            let mut stale = false;
            for step in &steps {
                match step {
                    Step::Keep(id, why) => {
                        kept.insert(id.clone());
                        did.kept.push(why.clone());
                        continue;
                    }
                    Step::Restore(id) => {
                        did.restored.push(id.clone());
                        continue;
                    }
                    Step::Put(..) | Step::Conflict(..) | Step::Delete(_) => {}
                }
                match self.send(step, version(&list)).await? {
                    Sent::Done(v) => {
                        list = v;
                        match step {
                            Step::Put(id, _) => {
                                self.refused.lock().unwrap().remove(id);
                                did.put.push(id.clone());
                            }
                            // core took the folder's: its own copy goes beside the file, never synced. Only now,
                            // so a 409 or a failure leaves no stray copy (MB-382's review, [6400])
                            Step::Conflict(id, _, theirs) => {
                                self.refused.lock().unwrap().remove(id);
                                did.put.push(id.clone());
                                let name = conflict_name(id);
                                crate::runs::off_runtime(|| put_file(dir, &name, theirs))?;
                                did.conflicts.push(name);
                            }
                            Step::Delete(id) => did.deleted.push(id.clone()),
                            Step::Keep(..) | Step::Restore(_) => {}
                        }
                    }
                    Sent::Refused(why) => {
                        if let Step::Put(id, text) | Step::Conflict(id, text, _) = step {
                            kept.insert(id.clone());
                            self.refused.lock().unwrap().insert(id.clone(), (text.clone(), why.clone()));
                        }
                        did.kept.push(why);
                    }
                    Sent::Stale => {
                        stale = true;
                        break;
                    }
                }
            }
            if stale {
                continue;
            }
            let core = listed(&list);
            crate::runs::off_runtime(|| finish(dir, &synced, &read, &core, &kept, &mut did))?;
            return Ok(did);
        }
        Err("core's themes kept changing while the folder was sent: trying again".into())
    }
}

/// How often the node looks at the folder for a change.
pub const LOOK_EVERY: Duration = appconfig::LOOK_EVERY;

/// The folder's files' names, times and sizes: a change in any is a save.
fn stamp(dir: &Path) -> Vec<(String, SystemTime, u64)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<(String, SystemTime, u64)> = entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".toml"))
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((
                e.file_name().to_string_lossy().into_owned(),
                m.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                m.len(),
            ))
        })
        .collect();
    out.sort();
    out
}

/// The node keeps `dir` in step with the themes of the person who approved its machine (MB-382): when
/// core says they changed (a `themes` frame), when the stream comes up, and when a file in it is saved,
/// added or taken out. It ends when `stop` turns true (the node's shutdown), and waits longer after each
/// sync that fails, as app.toml's follower does (ab762f30).
pub fn follow(stream: Arc<Stream>, dir: PathBuf, synced: PathBuf, mut stop: watch::Receiver<bool>) {
    let (tx, mut frames) = mpsc::unbounded_channel();
    stream.take_theme_frames(tx);
    tokio::spawn(async move {
        let node = Node { core: appconfig::Node { stream: stream.clone() }, refused: Default::default() };
        // seen as a change, so a stream that's up already (connected before this started) syncs at once
        let mut up = stream.watch_up();
        up.mark_changed();
        let mut tick = tokio::time::interval(LOOK_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let look = |d: &Path| crate::runs::off_runtime(|| stamp(d));
        let mut seen = look(&dir);
        let mut said: Option<String> = None;
        let mut kept_said: Vec<String> = vec![];
        let mut misnamed_said: Vec<String> = vec![];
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
                    Some(_) = frames.recv() => "core changed them",
                    Ok(()) = up.changed() => {
                        if !*up.borrow() {
                            continue;
                        }
                        "connected"
                    }
                    _ = tick.tick() => {
                        let now = look(&dir);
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
                done = node.sync(&dir, &synced) => done,
            };
            match done {
                Ok(did) => {
                    seen = did.seen;
                    said = None;
                    wait = Duration::ZERO;
                    if !did.put.is_empty() || !did.deleted.is_empty() {
                        info!(
                            "themes: sent {} and deleted {} in core ({why})",
                            did.put.join(", "),
                            did.deleted.join(", ")
                        );
                    }
                    if !did.wrote.is_empty() || !did.removed.is_empty() {
                        info!(
                            "themes: wrote {} and took out {} from core ({why})",
                            did.wrote.join(", "),
                            did.removed.join(", ")
                        );
                    }
                    for name in &did.conflicts {
                        let id = name.split('.').next().unwrap_or_default();
                        warn!("themes: {id}.toml changed here and in core: yours went to core, core's is beside it as {name}");
                    }
                    if !did.restored.is_empty() {
                        info!(
                            "themes: put back {}: taken out here, but changed elsewhere since",
                            did.restored.join(", ")
                        );
                    }
                    // said once each, not on every look: a file with a mistake in it stays until it's fixed
                    for k in did.kept.iter().filter(|k| !kept_said.contains(k)) {
                        warn!("themes: not sent, {k}");
                    }
                    kept_said = did.kept;
                    let odd = crate::runs::off_runtime(|| misnamed(&dir));
                    for name in odd.iter().filter(|n| !misnamed_said.contains(n)) {
                        warn!("themes: {name} isn't a theme's name (a-z, 0-9 and -, starting with a letter), so it's left be");
                    }
                    misnamed_said = odd;
                }
                Err(e) => {
                    seen = look(&dir);
                    let nobody = e.contains(" 404 ");
                    wait = if nobody {
                        appconfig::BACK_OFF_MAX
                    } else {
                        (wait * 2).clamp(LOOK_EVERY, appconfig::BACK_OFF_MAX)
                    };
                    if said.as_deref() != Some(e.as_str()) {
                        if nobody {
                            debug!("themes: core has no themes for this machine's person yet ({e})");
                        } else {
                            warn!("themes: {e} (trying again in {} s)", wait.as_secs());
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
        debug!("themes: stopped following");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINE: &str = include_str!("../../tests/fixtures/themes/mine.toml");
    const CHECKS: &str = include_str!("../../tests/fixtures/themes/checks.json");

    /// The cases core's tests/test_themes.py checks too: the same problems, by key and line, from both.
    #[test]
    fn checks_a_file_as_core_does() {
        let cases: Value = serde_json::from_str(CHECKS).unwrap();
        let mut wrong = vec![];
        for case in cases["cases"].as_array().unwrap() {
            let (from, to) = (case["from"].as_str().unwrap(), case["to"].as_str().unwrap());
            assert!(MINE.contains(from), "{}", case["name"]);
            let text = if from.is_empty() { MINE.to_string() } else { MINE.replacen(from, to, 1) };
            let (_, problems) = check(&text, Schema::builtin());
            let mut got: Vec<(String, Option<usize>)> = problems.iter().map(|p| (p.path.clone(), p.line)).collect();
            let mut want: Vec<(String, Option<usize>)> = case["problems"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p["path"].as_str().unwrap().to_string(), p["line"].as_u64().map(|n| n as usize)))
                .collect();
            got.sort();
            want.sort();
            if got != want {
                wrong.push(format!(
                    "{}: got {:?}, want {want:?}",
                    case["name"],
                    problems.iter().map(|p| p.to_string()).collect::<Vec<_>>()
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn every_built_in_theme_is_one() {
        for (id, text) in BUILTIN {
            let (doc, problems) = check(text, Schema::builtin());
            assert!(problems.is_empty(), "{id}: {problems:?}");
            assert_eq!(doc.unwrap()["theme"]["id"], json!(id));
        }
    }

    #[test]
    fn a_theme_of_yours_is_named_for_its_id_and_not_a_built_ins() {
        assert!(check_theme("mine", MINE, Schema::builtin()).is_empty());
        let p = check_theme("yours", MINE, Schema::builtin());
        assert_eq!((p[0].path.as_str(), p[0].line), ("theme.id", Some(5)), "{p:?}");
        assert!(p[0].message.contains("is 'mine', but this is 'yours'"));
        assert!(check_theme("Mine", MINE, Schema::builtin())[0].message.contains("isn't an id"));
        let big = format!("{MINE}\n# {}", "x".repeat(MAX_BYTES));
        assert!(check_theme("mine", &big, Schema::builtin())[0].message.contains("at most 64 KB"));
        if let Some((id, text)) = BUILTIN.first() {
            assert!(check_theme(id, text, Schema::builtin())[0].message.contains("is a built-in theme's"));
        }
    }

    fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn folder(pairs: &[(&str, &str)]) -> Folder {
        Folder { files: files(pairs), unreadable: BTreeMap::new() }
    }

    fn theme(id: &str, name: &str) -> String {
        MINE.replace("id = \"mine\"", &format!("id = \"{id}\""))
            .replace("name = \"Mine\"", &format!("name = \"{name}\""))
    }

    #[test]
    fn what_changed_in_the_folder_goes_and_what_didnt_follows_core() {
        let s = Schema::builtin();
        let (a1, a2, b1) = (theme("aa", "A"), theme("aa", "A two"), theme("bb", "B"));
        // first sync on a machine: what's here goes; nothing is deleted
        let steps = changes(&folder(&[("aa", &a1)]), &files(&[]), &files(&[("bb", &b1)]), s);
        assert_eq!(steps, vec![Step::Put("aa".into(), a1.clone())]);
        // the same as core's: nothing to send
        assert!(changes(&folder(&[("aa", &a1)]), &files(&[]), &files(&[("aa", &a1)]), s).is_empty());
        // edited here: sent; taken out here: deleted in core; changed in core only: nothing to send
        let steps = changes(
            &folder(&[("aa", &a2)]),
            &files(&[("aa", &a1), ("bb", &b1)]),
            &files(&[("aa", &a1), ("bb", &b1)]),
            s,
        );
        assert_eq!(steps, vec![Step::Put("aa".into(), a2.clone()), Step::Delete("bb".into())]);
        assert!(changes(&folder(&[("aa", &a1)]), &files(&[("aa", &a1)]), &files(&[("aa", &a2)]), s).is_empty());
        // taken out here and in core already: nothing
        assert!(changes(&folder(&[]), &files(&[("bb", &b1)]), &files(&[]), s).is_empty());
        // not a theme: kept, with why
        let bad = a1.replace("scheme = \"dark\"", "scheme = \"dim\"");
        let steps = changes(&folder(&[("aa", &bad)]), &files(&[("aa", &a1)]), &files(&[("aa", &a1)]), s);
        assert!(
            matches!(&steps[..], [Step::Keep(id, why)] if id == "aa" && why.contains("aa.toml: line 8: theme.scheme")),
            "{steps:?}"
        );
    }

    /// MB-382's review, 5: changed both sides, the folder's goes to core and core's is kept beside it; taken
    /// out here but changed elsewhere, it comes back.
    #[test]
    fn changed_on_both_sides_keeps_both_and_a_delete_of_a_change_elsewhere_restores_it() {
        let s = Schema::builtin();
        let (a1, a2, a3) = (theme("aa", "A"), theme("aa", "A two"), theme("aa", "A three"));
        let steps = changes(&folder(&[("aa", &a2)]), &files(&[("aa", &a1)]), &files(&[("aa", &a3)]), s);
        assert_eq!(steps, vec![Step::Conflict("aa".into(), a2.clone(), a3.clone())]);
        // a first sync with core's different counts as both
        let steps = changes(&folder(&[("aa", &a2)]), &files(&[]), &files(&[("aa", &a3)]), s);
        assert_eq!(steps, vec![Step::Conflict("aa".into(), a2.clone(), a3.clone())]);
        let steps = changes(&folder(&[]), &files(&[("aa", &a1)]), &files(&[("aa", &a3)]), s);
        assert_eq!(steps, vec![Step::Restore("aa".into())]);
        let name = conflict_name("aa");
        let re = Regex::new(r"^aa\.conflict-\d{8}-\d{6}\.toml$").unwrap();
        assert!(re.is_match(&name), "{name}");
        let d = tmp("conflict");
        std::fs::write(d.join(&name), &a3).unwrap();
        assert!(
            read_folder(&d).unwrap().files.is_empty() && misnamed(&d).is_empty(),
            "never synced, never warned about"
        );
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pm-themes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn finishing_makes_the_folder_core_s_but_leaves_kept_and_resaved_files() {
        let d = tmp("finish");
        let (dir, synced) = (d.join("themes"), d.join("state/themes.synced"));
        std::fs::create_dir_all(&dir).unwrap();
        let (a1, a2, b1, c1) = (theme("aa", "A"), theme("aa", "A two"), theme("bb", "B"), theme("cc", "C"));
        std::fs::write(dir.join("aa.toml"), &a1).unwrap();
        std::fs::write(dir.join("bb.toml"), &b1).unwrap();
        std::fs::write(dir.join("dd.toml"), "not a theme").unwrap();
        let read = read_folder(&dir).unwrap();
        std::fs::write(dir.join("bb.toml"), theme("bb", "B again")).unwrap(); // saved meanwhile
        let core = files(&[("aa", &a2), ("cc", &c1)]);
        let mut did = Synced::default();
        finish(&dir, &synced, &read, &core, &BTreeSet::from(["dd".to_string()]), &mut did).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("aa.toml")).unwrap(), a2, "core's");
        assert_eq!(std::fs::read_to_string(dir.join("cc.toml")).unwrap(), c1, "core's new one");
        assert!(std::fs::read_to_string(dir.join("bb.toml")).unwrap().contains("B again"), "the save meanwhile stays");
        assert_eq!(std::fs::read_to_string(dir.join("dd.toml")).unwrap(), "not a theme", "kept");
        assert_eq!(read_folder(&synced).unwrap().files, files(&[("aa", &a2), ("cc", &c1)]));
        assert_eq!((did.wrote, did.removed), (vec!["aa".to_string(), "cc".to_string()], vec![]));
        // core deleted aa: it's taken out here too (bb and dd are the next sync's)
        let read = read_folder(&dir).unwrap();
        let mut did = Synced::default();
        let kept = BTreeSet::from(["bb".to_string(), "dd".to_string()]);
        finish(&dir, &synced, &read, &files(&[("cc", &c1)]), &kept, &mut did).unwrap();
        assert!(!dir.join("aa.toml").exists() && !synced.join("aa.toml").exists());
        assert_eq!(did.removed, vec!["aa".to_string()]);
    }

    /// MB-382's review, 4: the base follows core even where a save during the sync kept the folder's file,
    /// so a revert, or a file put back, is then a change of its own, not taken back or deleted.
    #[test]
    fn a_revert_or_a_file_put_back_during_a_sync_isnt_lost() {
        let s = Schema::builtin();
        let d = tmp("revert");
        let (dir, synced) = (d.join("themes"), d.join("synced"));
        std::fs::create_dir_all(&dir).unwrap();
        let (a1, a2) = (theme("aa", "A"), theme("aa", "A two"));
        put_file(&synced, "aa.toml", &a1).unwrap();
        // A2 was read and sent (core has it); meanwhile the file went back to A1
        std::fs::write(dir.join("aa.toml"), &a2).unwrap();
        let read = read_folder(&dir).unwrap();
        std::fs::write(dir.join("aa.toml"), &a1).unwrap();
        finish(&dir, &synced, &read, &files(&[("aa", &a2)]), &BTreeSet::new(), &mut Synced::default()).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("aa.toml")).unwrap(), a1, "the revert stays");
        let next =
            changes(&read_folder(&dir).unwrap(), &read_folder(&synced).unwrap().files, &files(&[("aa", &a2)]), s);
        assert_eq!(next, vec![Step::Put("aa".into(), a1.clone())], "and it's sent next");
        // taken out and deleted in core; meanwhile put back
        put_file(&synced, "aa.toml", &a1).unwrap();
        std::fs::remove_file(dir.join("aa.toml")).unwrap();
        let read = read_folder(&dir).unwrap();
        std::fs::write(dir.join("aa.toml"), &a1).unwrap();
        finish(&dir, &synced, &read, &files(&[]), &BTreeSet::new(), &mut Synced::default()).unwrap();
        assert!(dir.join("aa.toml").exists());
        let next = changes(&read_folder(&dir).unwrap(), &read_folder(&synced).unwrap().files, &files(&[]), s);
        assert_eq!(next, vec![Step::Put("aa".into(), a1)], "sent again, not deleted");
    }

    /// MB-382's review, 3: a file or folder the node can't read is never taken as deleted.
    #[test]
    fn what_cant_be_read_is_left_be_never_deleted() {
        use std::os::unix::fs::PermissionsExt;
        let s = Schema::builtin();
        let d = tmp("unreadable");
        let dir = d.join("themes");
        std::fs::create_dir_all(dir.join("dir-one.toml")).unwrap();
        std::fs::write(dir.join("latin.toml"), b"name = \"\xff\"").unwrap();
        std::fs::write(dir.join("locked.toml"), theme("locked", "L")).unwrap();
        std::fs::set_permissions(dir.join("locked.toml"), std::fs::Permissions::from_mode(0o000)).unwrap();
        let read = read_folder(&dir).unwrap();
        assert!(read.files.is_empty(), "{read:?}");
        assert_eq!(read.unreadable.keys().collect::<Vec<_>>(), ["dir-one", "latin", "locked"]);
        assert_eq!(read.unreadable["latin"], "isn't UTF-8 text");
        let base = files(&[("dir-one", "x"), ("latin", "x"), ("locked", "x")]);
        let steps = changes(&read, &base, &base, s);
        assert!(steps.iter().all(|s| matches!(s, Step::Keep(..))) && steps.len() == 3, "{steps:?}");
        std::fs::set_permissions(dir.join("locked.toml"), std::fs::Permissions::from_mode(0o644)).unwrap();
        // a folder that's there but can't be listed: an error, so nothing is sent or written
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        let listed = read_folder(&dir);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(listed.unwrap_err().contains("can't list"));
        std::fs::write(d.join("not-a-folder"), "").unwrap();
        assert!(read_folder(&d.join("not-a-folder")).is_err());
        assert_eq!(read_folder(&d.join("missing")).unwrap(), Folder::default(), "none at all: a first sync");
    }

    /// MB-382's review, 2: an id from core is never a path, and a symlinked file is never written through.
    #[test]
    fn ids_from_core_are_ids_and_symlinks_are_never_written_through() {
        let list = json!({"person": "james", "version": 3, "themes": [
            {"id": "../../escape", "toml": "x"}, {"id": "a/b", "toml": "x"}, {"id": "fine", "toml": "y"}]});
        assert_eq!(listed(&list), files(&[("fine", "y")]));
        let d = tmp("symlink");
        let (dir, synced) = (d.join("themes"), d.join("synced"));
        std::fs::create_dir_all(&dir).unwrap();
        let outside = d.join("outside.toml");
        std::fs::write(&outside, "mine, not a theme").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("aa.toml")).unwrap();
        let read = read_folder(&dir).unwrap();
        assert!(read.unreadable["aa"].contains("symlink"));
        let core = files(&[("aa", &theme("aa", "A")), ("bb", &theme("bb", "B"))]);
        finish(&dir, &synced, &read, &core, &BTreeSet::new(), &mut Synced::default()).unwrap();
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine, not a theme");
        // one that turns into a symlink during a sync isn't written through either
        let read = read_folder(&dir).unwrap();
        std::fs::remove_file(dir.join("bb.toml")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("bb.toml")).unwrap();
        finish(
            &dir,
            &synced,
            &read,
            &files(&[("bb", &theme("bb", "B two"))]),
            &BTreeSet::new(),
            &mut Synced::default(),
        )
        .unwrap();
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "mine, not a theme");
    }

    /// MB-382's review, 7: the base is kept for each person and folder, so another person or folder starts
    /// as a first sync.
    #[test]
    fn the_base_is_each_persons_and_each_folders() {
        let root = tmp("bases");
        let (a, b) = (root.join("a"), root.join("b"));
        assert_eq!(base_for(&root, "james", &a), base_for(&root, "james", &a));
        assert_ne!(base_for(&root, "james", &a), base_for(&root, "olive", &a));
        assert_ne!(base_for(&root, "james", &a), base_for(&root, "james", &b));
        assert!(base_for(&root, "james", &a).starts_with(&root));
        // the same once the folder exists (a canonical path changed it: a false first sync, and conflicts)
        let before = base_for(&root, "james", &a);
        std::fs::create_dir_all(&a).unwrap();
        assert_eq!(base_for(&root, "james", &a), before);
    }

    #[test]
    fn only_files_named_for_ids_are_themes() {
        let d = tmp("names");
        for name in ["good-one.toml", "My Theme.toml", ".good.toml.123.tmp", "notes.md", "x.toml"] {
            std::fs::write(d.join(name), "").unwrap();
        }
        assert_eq!(read_folder(&d).unwrap().files.keys().collect::<Vec<_>>(), vec!["good-one"]);
        assert_eq!(misnamed(&d), vec!["My Theme.toml".to_string(), "x.toml".to_string()]);
    }

    /// MB-382's review, 6 and [6372]: deep nesting is a problem, not a crash; the schema's bounds, the cap on
    /// layers and reserved ids hold, as in core.
    #[test]
    fn deep_nesting_bounds_and_reserved_ids() {
        let deep = MINE.replace("\nx = 0.5", &format!("\nx = {}{}", "[".repeat(5000), "]".repeat(5000)));
        let (_, problems) = check(&deep, Schema::builtin());
        assert!(!problems.is_empty());
        // tighter bounds than schema.toml's own (which already reserves "automatic"), each checked to apply
        let tighten = |text: String, from: &str, to: &str| {
            assert!(text.contains(from), "schema.toml no longer has {from}");
            text.replacen(from, to, 1)
        };
        let text = tighten(SCHEMA.to_string(), "keys.layer = { type = \"layers\", default = [], max = 24",
                           "keys.layer = { type = \"layers\", default = [], max = 2");
        let text = tighten(text, "keys.size = { type = \"number\", required = true, min = 0, max = 1, doc = \"Its radius\" }",
                           "keys.size = { type = \"number\", required = true, min = 0.01, max = 0.5 }");
        let text = tighten(text, "keys.name = { type = \"string\", required = true, max = 24",
                           "keys.name = { type = \"string\", required = true, min = 2, max = 24");
        assert!(text.contains("reserved = [\"automatic\"]"));
        let schema = Schema::parse(&text).unwrap();
        let (_, problems) = check(MINE, &schema);
        assert_eq!(problems.iter().map(|p| (p.path.as_str(), p.line)).collect::<Vec<_>>(), [("scene.layer", Some(63))]);
        assert!(problems[0].message.contains("at most 2 layers, not 3"));
        let one = &MINE[..MINE.find("[[scene.layer]]\nkind = \"stars\"").unwrap()];
        for (from, to, path) in [
            ("size = 0.16", "size = 0.9", "scene.layer[0].size"),
            ("id = \"mine\"", "id = \"automatic\"", "theme.id"),
            ("name = \"Mine\"", "name = \"M\"", "theme.name"),
            ("disc = [\"#FFE66D\", \"#FF2E97\"]", "disc = [\"#FFE66D\"]", "scene.layer[0].disc"),
        ] {
            let (_, problems) = check(&one.replacen(from, to, 1), &schema);
            assert_eq!(problems.iter().map(|p| p.path.as_str()).collect::<Vec<_>>(), [path], "{problems:?}");
        }
        let (_, problems) = check(&one.replacen("\"mine\"", "\"automatic\"", 1), &schema);
        assert!(problems[0].message.contains("the apps use that id themselves"));
    }

    /// MB-382's review, 10: a stream that's up before the follower starts still gets a sync at once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_stream_up_before_the_follower_starts_syncs_at_once() {
        let d = tmp("up-first");
        let (dir, bases) = (d.join("themes"), d.join("themes.synced"));
        let stream = Stream::new(crate::proto::Offer::default());
        let mut frames = stream.connect_for_test();
        let (_tx, stop) = watch::channel(false);
        follow(stream.clone(), dir.clone(), bases, stop);
        let a1 = theme("aa", "A");
        let answer = json!({"person": "james", "version": 1, "themes": [{"id": "aa", "toml": a1, "updated_at": "x"}]});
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
        assert_eq!((call["method"].as_str(), call["path"].as_str()), (Some("GET"), Some("/v1/node/themes")));
        stream.answer_for_test(call["id"].as_u64().unwrap(), 200, &answer);
        let file = dir.join("aa.toml");
        for _ in 0..50 {
            if std::fs::read_to_string(&file).is_ok_and(|t| t == a1) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("aa.toml wasn't written");
    }

    type Calls = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

    /// Core over the stream, answering each call with the next of `answers` (500 once they run out), and
    /// noting each as "METHOD path".
    fn scripted_core(stream: &Arc<Stream>, answers: Vec<(u16, Value)>) -> Calls {
        let mut frames = stream.connect_for_test();
        let calls: Calls = Calls::default();
        let (s, seen) = (stream.clone(), calls.clone());
        tokio::spawn(async move {
            let mut answers = answers.into_iter();
            while let Some(frame) = frames.recv().await {
                let f: Value = serde_json::from_str(&frame).unwrap();
                if f["t"] != "call" {
                    continue;
                }
                seen.lock().unwrap().push(format!("{} {}", f["method"].as_str().unwrap(), f["path"].as_str().unwrap()));
                let (status, body) = answers.next().unwrap_or((500, json!({"error": {"message": "down"}})));
                s.answer_for_test(f["id"].as_u64().unwrap(), status, &body);
            }
        });
        calls
    }

    fn list(version: i64, pairs: &[(&str, &str)]) -> Value {
        let themes: Vec<Value> = pairs.iter().map(|(id, t)| json!({"id": id, "toml": t, "updated_at": "x"})).collect();
        json!({"person": "james", "version": version, "themes": themes})
    }

    /// MB-382's review, [6400] 5: core's copy goes beside the file only once core took the folder's, so a 409
    /// or a failure leaves no stray copy.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_conflict_copy_only_once_core_took_the_file() {
        let (a1, a2, a3) = (theme("aa", "A"), theme("aa", "A two"), theme("aa", "A three"));
        let d = tmp("conflict-copy");
        let (dir, bases) = (d.join("themes"), d.join("bases"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("aa.toml"), &a2).unwrap();
        put_file(&base_for(&bases, "james", &dir), "aa.toml", &a1).unwrap();
        let copies = || {
            std::fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().contains(".conflict-"))
                .count()
        };

        // a 409, then a failure: the sync fails, and no copy
        let stream = Stream::new(crate::proto::Offer::default());
        let calls = scripted_core(
            &stream,
            vec![(200, list(1, &[("aa", &a3)])), (409, json!({})), (200, list(1, &[("aa", &a3)]))],
        );
        let node = Node { core: appconfig::Node { stream: stream.clone() }, refused: Default::default() };
        assert!(node.sync(&dir, &bases).await.is_err());
        assert_eq!(
            *calls.lock().unwrap(),
            ["GET /v1/node/themes", "PUT /v1/node/themes/aa", "GET /v1/node/themes", "PUT /v1/node/themes/aa"]
        );
        assert_eq!(copies(), 0, "no stray copy");

        // core takes it: then core's copy is kept beside it
        let stream = Stream::new(crate::proto::Offer::default());
        scripted_core(&stream, vec![(200, list(1, &[("aa", &a3)])), (200, list(2, &[("aa", &a2)]))]);
        let node = Node { core: appconfig::Node { stream: stream.clone() }, refused: Default::default() };
        let did = node.sync(&dir, &bases).await.unwrap();
        assert_eq!((did.put.clone(), did.conflicts.len()), (vec!["aa".to_string()], 1));
        assert_eq!(std::fs::read_to_string(dir.join(&did.conflicts[0])).unwrap(), a3);
        assert_eq!(std::fs::read_to_string(dir.join("aa.toml")).unwrap(), a2);
    }

    /// MB-382's review, [6400] 4: after a sync that failed, the follower waits (2 s, doubling) and tries again
    /// by itself, rather than only on the next frame, connection or save.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_sync_is_tried_again() {
        let d = tmp("again");
        let (dir, bases) = (d.join("themes"), d.join("bases"));
        let a1 = theme("aa", "A");
        let stream = Stream::new(crate::proto::Offer::default());
        let calls = scripted_core(
            &stream,
            vec![(403, json!({"error": {"message": "not yet"}})), (200, list(1, &[("aa", &a1)]))],
        );
        let (_tx, stop) = watch::channel(false);
        follow(stream.clone(), dir.clone(), bases, stop);
        for _ in 0..100 {
            if std::fs::read_to_string(dir.join("aa.toml")).is_ok_and(|t| t == a1) {
                // (then maybe a third: the follower seeing the file it wrote, which finds nothing to do)
                assert_eq!(calls.lock().unwrap()[..2], ["GET /v1/node/themes", "GET /v1/node/themes"]);
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("not tried again within 5 s: {:?}", calls.lock().unwrap());
    }
}
