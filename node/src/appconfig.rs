//! A person's app settings as a file (MB-366, epic MB-364; James, thread 4841 [5609], [5610], [5626]).
//! Core keeps each person's `app.*` keys, and every app (Mac, iPhone, iPad) follows them; the file
//! `~/.config/pointman/app.toml` is a copy kept in step, to read and edit like Ghostty's or Neovim's.
//! Keys are dotted (`app.panes.terminal.on_exit`); in the file, `app.` is left off and the rest are TOML
//! tables (`[panes.terminal]` `on_exit = "retry"`).
//!
//! The file shows every key: the ones the person set as values, the others commented out with their
//! defaults, each with its doc from core's schema. Uncommenting a line sets it; taking a line out puts the
//! key back to its default.
//!
//! Keeping it in step is a three-way merge: what the file says now, what was last written to it (kept
//! beside the node's state as `app.toml.synced`), and core. What changed in the file since it was last
//! written goes to core (only those keys, so a change made in the app meanwhile stays); then the file is
//! written again from core. A file with no record of being written (made by hand) sends only the keys it
//! sets that differ from core, never takes one back to its default.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde_json::{json, Map, Value};
use tokio::sync::{mpsc, watch};
use tracing::{debug, info, warn};

use crate::config;
use crate::stream::Stream;

/// Every app key starts with this; the file leaves it off.
pub const SCOPE: &str = "app.";

/// `$XDG_CONFIG_HOME/pointman/app.toml`, else `~/.config/pointman/app.toml`.
pub fn app_file() -> PathBuf {
    config::config_dir().join("app.toml")
}

/// What was last written to `file`, kept with the node's state: the merge's base.
pub fn synced_file(state_dir: &Path) -> PathBuf {
    state_dir.join("app.toml.synced")
}

/// One key of core's schema (`GET /v1/config/schema`).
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

/// The schema's `app.*` keys (or all of them), sorted.
pub fn keys(schema: &Value, scope: Option<&str>) -> Vec<Key> {
    let mut out: Vec<Key> = schema["keys"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|k| {
            let key = k["key"].as_str()?.to_string();
            Some(Key {
                kind: k["type"].as_str().unwrap_or("string").to_string(),
                values: k["values"]
                    .as_array()
                    .map(|v| v.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                    .unwrap_or_default(),
                default: k.get("default").cloned().unwrap_or(Value::Null),
                doc: k["doc"].as_str().unwrap_or_default().to_string(),
                min: k["min"].as_f64(),
                max: k["max"].as_f64(),
                key,
            })
        })
        .filter(|k| scope.is_none_or(|s| k.key.starts_with(s)))
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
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
/// true/false (yes/no, on/off) for a bool, a number for a number; else JSON if it parses.
pub fn coerce(key: &Key, typed: &str) -> Result<Value, String> {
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
            // the thread list's, a post's and a file's keys are taken only there, so may be one on its own
            let alone = ["list.", "post.", "sidebar.", "files."].iter().any(|p| key.key.strip_prefix("app.keys.").is_some_and(|id| id.starts_with(p)));
            let mut out: Vec<String> = vec![];
            for k in &typed {
                let n = normalize_key(k, alone).map_err(|e| format!("{}: {e}", key.key))?;
                if !out.contains(&n) {
                    out.push(n);
                }
            }
            if out.len() > MOST_KEYS {
                return Err(format!("{}: at most {MOST_KEYS} keys", key.key));
            }
            Ok(json!(out))
        }
        // `auto`, or a theme's id: core says whether there's one by that name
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

/// The file for core's config (`GET /v1/me/config`): every app key, set ones as values, the rest
/// commented out with their defaults, each with its doc.
pub fn render(keys: &[Key], config: &Value) -> String {
    let set: Vec<&str> =
        config["set"].as_array().map(Vec::as_slice).unwrap_or_default().iter().filter_map(Value::as_str).collect();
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
            let value = set.contains(&k.key.as_str()).then(|| &config["values"][&k.key]);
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
/// whose value isn't core's, and nothing put back to its default.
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
                if core["values"].get(k) != Some(v) {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
    }
    out
}

/// Where a person's config is kept: core, as the CLI or the node reaches it.
pub trait Store {
    fn schema(&self) -> Result<Value, String>;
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
    all: Vec<Key>,
    pub edits: Map<String, Value>,
    text: Option<String>,
    base_text: Option<String>,
}

/// Reads the file and what was last written to it, and works out what changed in it (no calls).
pub fn plan(schema: &Value, config: &Value, file: &Path, synced: &Path) -> Result<Plan, String> {
    let all = keys(schema, Some(SCOPE));
    let text = std::fs::read_to_string(file).ok();
    let base_text = std::fs::read_to_string(synced).ok();
    let mut edits = Map::new();
    if let Some(text) = &text {
        let now = parse(text, &all)?;
        let base = match &base_text {
            Some(b) => Some(parse(b, &all)?),
            None => None,
        };
        edits = changes(&now, base.as_ref(), config);
    }
    Ok(Plan { all, edits, text, base_text })
}

impl Plan {
    /// Every key the file changed is one core has, checked before anything is sent.
    pub fn check(&self, file: &Path) -> Result<(), String> {
        for k in self.edits.keys() {
            find(&self.all, k).map_err(|e| format!("{}: {e}", file.display()))?;
        }
        Ok(())
    }

    /// The file and its record written from core's config, unless `keep` (changes not sent stay in
    /// it). Whether the file was written.
    pub fn finish(&self, config: &Value, file: &Path, synced: &Path, keep: bool) -> Result<bool, String> {
        if keep {
            return Ok(false);
        }
        let fresh = render(&self.all, config);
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

/// Keeps `file` in step with core: what changed in it since it was last written goes to core first,
/// then it's written again from core's config. Returns core's schema and config, and what happened. With
/// `send` false, the file's changes stay in it and it's rewritten only if it has none.
pub fn sync(store: &dyn Store, file: &Path, synced: &Path, send: bool) -> Result<(Value, Value, Synced), String> {
    // the config first: a machine nobody approved stops at one call
    let mut config = store.get()?;
    let schema = store.schema()?;
    let p = plan(&schema, &config, file, synced)?;
    let mut did = Synced::default();
    if !p.edits.is_empty() {
        if send {
            p.check(file)?;
            config = put(store, &config, &p.edits)?;
            did.sent = p.edits.clone();
        } else {
            did.kept = true;
        }
    }
    did.wrote = p.finish(&config, file, synced, did.kept)?;
    Ok((schema, config, did))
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

    /// [`sync`], as the node does it: what was saved in the file goes to core, then the file follows core.
    async fn sync(&self, file: &Path, synced: &Path) -> Result<(Value, Synced), String> {
        let mut config = self.get("/v1/node/config").await?;
        let schema = self.get("/v1/config/schema").await?;
        let p = plan(&schema, &config, file, synced)?;
        let mut did = Synced::default();
        if !p.edits.is_empty() {
            p.check(file)?;
            config = match self.put(version(&config), &p.edits).await? {
                Put::Done(c) => c,
                Put::Stale(current) => match self.put(version(&current), &p.edits).await? {
                    Put::Done(c) => c,
                    Put::Stale(_) => return Err("core's config kept changing while app.toml was sent".into()),
                },
            };
            did.sent = p.edits.clone();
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

    pub fn schema() -> Value {
        json!({"keys": [
            {"key": "app.panes.terminal.on_exit", "type": "enum", "values": ["close", "retry"], "default": "retry",
             "doc": "What a terminal pane does when its shell ends: close the pane, or go back to Open a terminal."},
            {"key": "app.panes.agents", "type": "bool", "default": true, "doc": "Whether agents may arrange your panes."},
            {"key": "app.panes.blocked", "type": "handles", "default": [], "doc": "Agents that may not, even so."},
            {"key": "node.terminal.default", "type": "string", "default": "ghostty", "doc": "a node's"},
        ]})
    }

    /// A core in memory, as /v1/me/config answers.
    pub struct Fake {
        pub config: RefCell<Value>,
        pub puts: RefCell<Vec<Map<String, Value>>>,
        /// a change made elsewhere just before the next PUT
        pub race: RefCell<Option<(String, Value)>>,
    }

    impl Fake {
        pub fn new() -> Fake {
            Fake {
                config: RefCell::new(json!({"version": 1, "values": {"app.panes.terminal.on_exit": "retry",
                                                                     "app.panes.agents": true}, "set": []})),
                puts: RefCell::default(),
                race: RefCell::default(),
            }
        }

        fn apply(&self, values: &Map<String, Value>) {
            let mut c = self.config.borrow_mut();
            let defaults = keys(&schema(), None);
            for (k, v) in values {
                let mut set: Vec<String> =
                    c["set"].as_array().unwrap().iter().map(|x| x.as_str().unwrap().to_string()).collect();
                set.retain(|s| s != k);
                if v.is_null() {
                    c["values"][k] = defaults.iter().find(|d| &d.key == k).unwrap().default.clone();
                } else {
                    c["values"][k] = v.clone();
                    set.push(k.clone());
                }
                c["set"] = json!(set);
            }
            c["version"] = json!(c["version"].as_i64().unwrap() + 1);
        }
    }

    impl Store for Fake {
        fn schema(&self) -> Result<Value, String> {
            Ok(schema())
        }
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

    #[test]
    fn renders_every_key_and_reads_back_only_the_set_ones() {
        let all = keys(&schema(), Some(SCOPE));
        assert_eq!(all.len(), 3, "app keys only");
        let config = json!({"version": 3, "values": {"app.panes.terminal.on_exit": "close", "app.panes.agents": true},
                            "set": ["app.panes.terminal.on_exit"]});
        let text = render(&all, &config);
        assert!(text.contains("[panes]\n"), "{text}");
        assert!(text.contains("[panes.terminal]\n# What a terminal pane does"), "{text}");
        assert!(text.contains("# (close | retry · default \"retry\")\non_exit = \"close\"\n"), "{text}");
        assert!(text.contains("# agents = true\n"), "{text}");
        assert!(text.contains("# version 3 "), "{text}");
        let back = parse(&text, &all).unwrap();
        assert_eq!(Value::Object(back), json!({"app.panes.terminal.on_exit": "close"}));
    }

    #[test]
    fn finds_and_coerces_keys_as_typed() {
        let all = keys(&schema(), None);
        assert_eq!(find(&all, "panes.terminal.on_exit").unwrap().key, "app.panes.terminal.on_exit");
        assert!(find(&all, "app.panes.terminal.on_exits").unwrap_err().contains("list --defaults"));
        assert!(find(&all, "app.terminal.on_exit").unwrap_err().contains("did you mean app.panes.terminal.on_exit"));
        let on_exit = find(&all, "app.panes.terminal.on_exit").unwrap();
        assert_eq!(coerce(on_exit, "close").unwrap(), json!("close"));
        assert!(coerce(on_exit, "quit").unwrap_err().contains("close, retry"));
        let agents = find(&all, "app.panes.agents").unwrap();
        assert_eq!(coerce(agents, "off").unwrap(), json!(false));
        assert!(coerce(agents, "maybe").is_err());
        let blocked = find(&all, "app.panes.blocked").unwrap();
        assert_eq!(coerce(blocked, "loupe, @cairn").unwrap(), json!(["loupe", "cairn"]));
        assert_eq!(coerce(blocked, r#"["@scene"]"#).unwrap(), json!(["scene"]));
        assert_eq!(coerce(blocked, "none").unwrap(), json!([]));
        assert!(coerce(blocked, "lou pe!").is_err());
    }

    #[test]
    fn numbers_keep_to_their_range_and_a_theme_is_auto_or_an_id() {
        // James, thread 5827 [6494]: the panes' opacity and the terminal's theme
        let all = keys(&json!({"keys": [
            {"key": "app.panes.terminal.opacity", "type": "number", "default": 1.0, "doc": "How solid.", "min": 0.1, "max": 1.0},
            {"key": "app.panes.terminal.theme", "type": "theme", "default": "auto", "doc": "Whose colours."}]}), None);
        let opacity = find(&all, "app.panes.terminal.opacity").unwrap();
        assert_eq!(coerce(opacity, "0.6").unwrap(), json!(0.6));
        assert_eq!(coerce(opacity, "1").unwrap(), json!(1.0));
        assert!(coerce(opacity, "0.05").unwrap_err().contains("from 0.1 to 1"));
        assert!(coerce(opacity, "NaN").is_err());
        let theme = find(&all, "app.panes.terminal.theme").unwrap();
        assert_eq!(coerce(theme, "Miami").unwrap(), json!("miami"));
        assert_eq!(coerce(theme, "auto").unwrap(), json!("auto"));
        assert!(coerce(theme, "miami!").is_err());
        let text = render(&all, &json!({"version": 1, "values": {}, "set": []}));
        assert!(text.contains("(0.1 to 1 · default 1.0)"), "{text}");
        assert!(text.contains("(auto, or a theme's id · default \"auto\")"), "{text}");
    }

    #[test]
    fn keys_are_kept_as_core_keeps_them() {
        // James, thread 5827 [6735]: every app key a setting (keys/keys.toml), each as core's keybindings writes it
        let all = keys(&json!({"keys": [
            {"key": "app.keys.panels.split_right", "type": "keys", "default": ["cmd+d"], "doc": "Split Right: a panel to the right."},
            {"key": "app.keys.list.next", "type": "keys", "default": ["j"], "doc": "Next in the List: the thread below."}]}), None);
        let list = find(&all, "app.keys.list.next").unwrap();
        assert_eq!(coerce(list, "n,shift+/").unwrap(), json!(["n", "shift+/"]));   // a place's key on its own
        let k = find(&all, "app.keys.panels.split_right").unwrap();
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
        let text = render(&all, &json!({"version": 1, "values": {}, "set": []}));
        assert!(text.contains("(keys, like cmd+d or ctrl+w>h; [] for none · default [\"cmd+d\"])"), "{text}");
    }

    #[test]
    fn an_edit_goes_to_core_and_a_change_elsewhere_stays() {
        let d = tmp("sync");
        let (file, synced) = (d.join("pointman/app.toml"), d.join("state/app.toml.synced"));
        let core = Fake::new();
        // first sync: the file is made from core
        let (_, _, did) = sync(&core, &file, &synced, true).unwrap();
        assert!(did.wrote && did.sent.is_empty());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("# on_exit = \"retry\""));
        // the person uncomments and changes a line; meanwhile the app turns agents off
        std::fs::write(&file, text.replace("# on_exit = \"retry\"", "on_exit = \"close\"")).unwrap();
        *core.race.borrow_mut() = Some(("app.panes.agents".into(), json!(false)));
        let (_, config, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(Value::Object(did.sent), json!({"app.panes.terminal.on_exit": "close"}));
        assert_eq!(config["values"], json!({"app.panes.terminal.on_exit": "close", "app.panes.agents": false}));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("\non_exit = \"close\"\n") && text.contains("\nagents = false\n"), "{text}");
        // taking the line out puts it back to its default
        std::fs::write(&file, text.replace("\non_exit = \"close\"\n", "\n")).unwrap();
        let (_, config, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(Value::Object(did.sent), json!({"app.panes.terminal.on_exit": null}));
        assert_eq!(config["values"]["app.panes.terminal.on_exit"], json!("retry"));
        // nothing changed: nothing sent, nothing written
        let (_, _, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(did, Synced::default());
    }

    #[test]
    fn a_file_made_by_hand_sets_only_what_it_says() {
        let d = tmp("hand");
        let (file, synced) = (d.join("app.toml"), d.join("app.toml.synced"));
        let core = Fake::new();
        core.apply(&Map::from_iter([("app.panes.agents".to_string(), json!(false))]));
        std::fs::write(&file, "[panes.terminal]\non_exit = \"close\"\n").unwrap();
        let (_, config, did) = sync(&core, &file, &synced, true).unwrap();
        assert_eq!(Value::Object(did.sent), json!({"app.panes.terminal.on_exit": "close"}));
        assert_eq!(config["values"]["app.panes.agents"], json!(false), "not put back to its default");
    }

    #[test]
    fn a_read_leaves_unsent_edits_alone_and_bad_ones_are_refused() {
        let d = tmp("read");
        let (file, synced) = (d.join("app.toml"), d.join("app.toml.synced"));
        let core = Fake::new();
        sync(&core, &file, &synced, true).unwrap();
        let edited = std::fs::read_to_string(&file).unwrap().replace("# on_exit = \"retry\"", "on_exit = \"close\"");
        std::fs::write(&file, &edited).unwrap();
        let (_, _, did) = sync(&core, &file, &synced, false).unwrap();
        assert!(!did.wrote && did.sent.is_empty() && did.kept);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited, "the edit is still there");
        assert!(core.puts.borrow().is_empty());
        std::fs::write(&file, edited.replace("[panes.terminal]", "[panes.terminal]\nbogus = 1")).unwrap();
        assert!(sync(&core, &file, &synced, true).unwrap_err().contains("no setting app.panes.terminal.bogus"));
        std::fs::write(&file, "on_exit = ").unwrap();
        assert!(sync(&core, &file, &synced, true).unwrap_err().contains("isn't valid TOML"));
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
