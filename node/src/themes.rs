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
                    hi.filter(|h| n as f64 > *h).map(|h| format!("is at most {h} characters, not {n}"))
                }
            },
            "id" => (!v.as_str().is_some_and(is_id))
                .then(|| format!("is an id (a-z, 0-9 and -, 2 to 32, starting with a letter), not {}", shown(v))),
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
                Some(list) if list.len() < 2 => {
                    Some(format!("is a colour, or a list of 2 or more, not a list of {}", list.len()))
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
        Value::String(s) => format!("\"{s}\""),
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

/// A folder of theme files: each `<id>.toml` by id. Other files (and names that aren't ids) are left be.
pub fn read_folder(dir: &Path) -> BTreeMap<String, String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return BTreeMap::new() };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.strip_suffix(".toml").filter(|id| is_id(id))?.to_string();
            let text = std::fs::read_to_string(e.path()).ok()?;
            Some((id, text))
        })
        .collect()
}

/// The `.toml` files in a folder whose names aren't ids, so aren't themes (`My Theme.toml`).
pub fn misnamed(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.starts_with('.') && n.strip_suffix(".toml").is_some_and(|id| !is_id(id)))
        .collect();
    out.sort();
    out
}

/// What to do about one theme.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Send the file to core: added or changed in the folder.
    Put(String, String),
    /// Delete it in core: taken out of the folder.
    Delete(String),
    /// Leave the file as it is and send nothing: it changed, but isn't a theme (why).
    Keep(String, String),
}

/// What changed in the folder since it last agreed with core (`base`), to send. A file with no base (new,
/// or the first sync on this machine) goes only if core's differs; a file is deleted in core only if it
/// was there before, so a first sync never deletes anything.
pub fn changes(
    now: &BTreeMap<String, String>,
    base: &BTreeMap<String, String>,
    core: &BTreeMap<String, String>,
    schema: &Schema,
) -> Vec<Step> {
    let ids: BTreeSet<&String> = now.keys().chain(base.keys()).collect();
    let mut out = vec![];
    for id in ids {
        let (n, b, c) = (now.get(id), base.get(id), core.get(id));
        if n == b {
            continue;
        }
        match n {
            Some(text) if Some(text) != c => {
                let problems = check_theme(id, text, schema);
                match problems.first() {
                    None => out.push(Step::Put(id.clone(), text.clone())),
                    Some(first) => {
                        let more = if problems.len() > 1 {
                            format!(" (and {} more)", problems.len() - 1)
                        } else {
                            String::new()
                        };
                        out.push(Step::Keep(id.clone(), format!("{id}.toml: {first}{more}")));
                    }
                }
            }
            Some(_) => {}
            None if c.is_some() => out.push(Step::Delete(id.clone())),
            None => {}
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
    /// Files left as they are, and why: they aren't themes.
    pub kept: Vec<String>,
    /// The folder as it was when this sync read it: anything saved since is the next sync's (and so is
    /// what this one wrote there, which finds nothing to do).
    pub seen: Vec<(String, SystemTime, u64)>,
}

/// After sending: the folder as core has it (but the files kept, and any saved again meanwhile: they're
/// the next sync's), and the base as what they now agree on.
pub fn finish(
    dir: &Path,
    synced: &Path,
    read: &BTreeMap<String, String>,
    core: &BTreeMap<String, String>,
    kept: &BTreeSet<String>,
    did: &mut Synced,
) -> Result<(), String> {
    let base = read_folder(synced);
    let ids: BTreeSet<&String> = read.keys().chain(core.keys()).chain(base.keys()).collect();
    for id in ids {
        if kept.contains(id) {
            continue;
        }
        let file = dir.join(format!("{id}.toml"));
        let now = std::fs::read_to_string(&file).ok();
        if now.as_ref() != read.get(id) {
            continue; // saved again since it was read: the next sync sends it
        }
        match core.get(id) {
            Some(text) => {
                if now.as_ref() != Some(text) {
                    appconfig::write(&file, text)?;
                    did.wrote.push(id.clone());
                }
                if base.get(id) != Some(text) {
                    appconfig::write(&synced.join(format!("{id}.toml")), text)?;
                }
            }
            None => {
                if now.is_some() {
                    std::fs::remove_file(&file).map_err(|e| format!("removing {}: {e}", file.display()))?;
                    did.removed.push(id.clone());
                }
                let _ = std::fs::remove_file(synced.join(format!("{id}.toml")));
            }
        }
    }
    Ok(())
}

/// Core's list (`GET /v1/node/themes`, or a PUT's answer) as id → file.
pub fn listed(v: &Value) -> BTreeMap<String, String> {
    v["themes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Some((t["id"].as_str()?.to_string(), t["toml"].as_str()?.to_string())))
        .collect()
}

fn version(v: &Value) -> i64 {
    v["version"].as_i64().unwrap_or(0)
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
            Step::Put(id, text) => ("PUT", id, json!({"version": at, "toml": text})),
            Step::Delete(id) => ("DELETE", id, json!({"version": at})),
            Step::Keep(..) => unreachable!(),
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
    /// core's list (at most 3 times) when another change gets there first.
    async fn sync(&self, dir: &Path, synced: &Path) -> Result<Synced, String> {
        for _ in 0..3 {
            let mut list = self.get().await?;
            // no folder at all (never made, or XDG_CONFIG_HOME pointing elsewhere now) is a first sync: it
            // deletes nothing in core, where a folder emptied by hand deletes what was in it
            let (seen, read, base) = crate::runs::off_runtime(|| {
                (stamp(dir), read_folder(dir), if dir.is_dir() { read_folder(synced) } else { BTreeMap::new() })
            });
            let mut steps = changes(&read, &base, &listed(&list), Schema::builtin());
            {
                let refused = self.refused.lock().unwrap();
                for step in &mut steps {
                    if let Step::Put(id, text) = step {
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
                if let Step::Keep(id, why) = step {
                    kept.insert(id.clone());
                    did.kept.push(why.clone());
                    continue;
                }
                match self.send(step, version(&list)).await? {
                    Sent::Done(v) => {
                        list = v;
                        match step {
                            Step::Put(id, _) => {
                                self.refused.lock().unwrap().remove(id);
                                did.put.push(id.clone());
                            }
                            Step::Delete(id) => did.deleted.push(id.clone()),
                            Step::Keep(..) => {}
                        }
                    }
                    Sent::Refused(why) => {
                        if let Step::Put(id, text) = step {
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
            crate::runs::off_runtime(|| finish(dir, synced, &read, &core, &kept, &mut did))?;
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
        let mut up = stream.watch_up();
        let mut tick = tokio::time::interval(LOOK_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let look = |d: &Path| crate::runs::off_runtime(|| stamp(d));
        let mut seen = look(&dir);
        let mut said: Option<String> = None;
        let mut kept_said: Vec<String> = vec![];
        let mut misnamed_said: Vec<String> = vec![];
        let mut wait = Duration::ZERO;
        loop {
            let why = tokio::select! {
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

    fn theme(id: &str, name: &str) -> String {
        MINE.replace("id = \"mine\"", &format!("id = \"{id}\""))
            .replace("name = \"Mine\"", &format!("name = \"{name}\""))
    }

    #[test]
    fn what_changed_in_the_folder_goes_and_what_didnt_follows_core() {
        let s = Schema::builtin();
        let (a1, a2, b1) = (theme("aa", "A"), theme("aa", "A two"), theme("bb", "B"));
        // first sync on a machine: what's here and differs goes; nothing is deleted
        let steps = changes(&files(&[("aa", &a1)]), &files(&[]), &files(&[("bb", &b1)]), s);
        assert_eq!(steps, vec![Step::Put("aa".into(), a1.clone())]);
        // the same as core's: nothing to send
        assert!(changes(&files(&[("aa", &a1)]), &files(&[]), &files(&[("aa", &a1)]), s).is_empty());
        // edited here: sent; taken out here: deleted in core; changed in core only: nothing to send
        let steps = changes(
            &files(&[("aa", &a2)]),
            &files(&[("aa", &a1), ("bb", &b1)]),
            &files(&[("aa", &a1), ("bb", &b1)]),
            s,
        );
        assert_eq!(steps, vec![Step::Put("aa".into(), a2.clone()), Step::Delete("bb".into())]);
        assert!(changes(&files(&[("aa", &a1)]), &files(&[("aa", &a1)]), &files(&[("aa", &a2)]), s).is_empty());
        // taken out here and in core already: nothing
        assert!(changes(&files(&[]), &files(&[("bb", &b1)]), &files(&[]), s).is_empty());
        // not a theme: kept, with why
        let bad = a1.replace("scheme = \"dark\"", "scheme = \"dim\"");
        let steps = changes(&files(&[("aa", &bad)]), &files(&[("aa", &a1)]), &files(&[("aa", &a1)]), s);
        assert!(
            matches!(&steps[..], [Step::Keep(id, why)] if id == "aa" && why.contains("aa.toml: line 8: theme.scheme")),
            "{steps:?}"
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
        let read = read_folder(&dir);
        std::fs::write(dir.join("bb.toml"), theme("bb", "B again")).unwrap(); // saved meanwhile
        let core = files(&[("aa", &a2), ("cc", &c1)]);
        let mut did = Synced::default();
        finish(&dir, &synced, &read, &core, &BTreeSet::from(["dd".to_string()]), &mut did).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("aa.toml")).unwrap(), a2, "core's");
        assert_eq!(std::fs::read_to_string(dir.join("cc.toml")).unwrap(), c1, "core's new one");
        assert!(std::fs::read_to_string(dir.join("bb.toml")).unwrap().contains("B again"), "the save meanwhile stays");
        assert_eq!(std::fs::read_to_string(dir.join("dd.toml")).unwrap(), "not a theme", "kept");
        assert_eq!(read_folder(&synced), files(&[("aa", &a2), ("cc", &c1)]));
        assert_eq!((did.wrote, did.removed), (vec!["aa".to_string(), "cc".to_string()], vec![]));
        // core deleted aa: it's taken out here too (bb and dd are the next sync's)
        let read = read_folder(&dir);
        let mut did = Synced::default();
        let kept = BTreeSet::from(["bb".to_string(), "dd".to_string()]);
        finish(&dir, &synced, &read, &files(&[("cc", &c1)]), &kept, &mut did).unwrap();
        assert!(!dir.join("aa.toml").exists() && !synced.join("aa.toml").exists());
        assert_eq!(did.removed, vec!["aa".to_string()]);
    }

    #[test]
    fn only_files_named_for_ids_are_themes() {
        let d = tmp("names");
        for name in ["good-one.toml", "My Theme.toml", ".good.toml.123.tmp", "notes.md", "x.toml"] {
            std::fs::write(d.join(name), "").unwrap();
        }
        assert_eq!(read_folder(&d).keys().collect::<Vec<_>>(), vec!["good-one"]);
        assert_eq!(misnamed(&d), vec!["My Theme.toml".to_string(), "x.toml".to_string()]);
    }
}
