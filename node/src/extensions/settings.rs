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
//! - **An edit starts it again:** the node looks every 2 s (mod.rs).
//! - **The folder is the extension's:** `initialize` passes it as `config_dir`.
//! - **agent.toml's `[extension_settings.<id>]` moved once** ([`move_from_agent_toml`]); a table there
//!   afterwards is an error, not read.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value};

use super::manifest::Manifest;
use crate::appconfig::{self, Key};

/// Every extension's key starts with this on the command line; its file leaves it off.
pub const SCOPE: &str = "node.extensions.";

/// How often the node looks for an edit to an extension's file.
pub const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Kept in the node's extensions state once agent.toml's tables have moved: from then on a table there
/// is an error.
pub const MOVED: &str = "settings-moved.json";

/// `$XDG_CONFIG_HOME/pointman/extensions`, else `~/.config/pointman/extensions`: a folder for each.
pub fn default_root() -> PathBuf {
    appconfig::config_home().join("extensions")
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

/// A file key: bare when TOML lets it be, else quoted.
fn toml_key(name: &str) -> String {
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        name.to_string()
    } else {
        Value::String(name.to_string()).to_string()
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
         # pointman config set {SCOPE}{id}.<key> <value>. Every key: pointman config show --defaults\n\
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

/// The file as the node starts the extension (`root` is the folder of every extension's): written whole
/// when it isn't there, or when it was written for another version and its values still fit; then read
/// and checked. Its settings, or what's wrong (the file named, each key and its problem). One with no
/// settings gets its folder, and a file only if someone makes one.
pub fn prepare(root: &Path, m: &Manifest) -> Result<Map<String, Value>, String> {
    let path = file(root, m.id());
    let Some(text) = read(&path)? else {
        if properties(m).is_empty() {
            let dir = root.join(m.id());
            std::fs::create_dir_all(&dir).map_err(|e| format!("making {}: {e}", tilde(&dir)))?;
        } else {
            appconfig::write(&path, &render(m.id(), Some(m), &Map::new()))?;
        }
        return Ok(Map::new());
    };
    let values = parse(&text).map_err(|e| format!("{} {e}", tilde(&path)))?;
    let wrong = check(m, &values);
    if !wrong.is_empty() {
        return Err(format!("{}: {}", tilde(&path), wrong.join("; ")));
    }
    if written_for(&text) != Some(m.version()) {
        let fresh = render(m.id(), Some(m), &values);
        if fresh != text {
            appconfig::write(&path, &fresh)?;
        }
    }
    Ok(values)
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

/// What node health says of a table left in agent.toml after the move.
pub fn left_behind(id: &str, root: &Path) -> String {
    format!(
        "agent.toml's [extension_settings.{id}] isn't read any more: {id}'s settings are in {} (pointman config set \
         {SCOPE}{id}.<key> <value>). Take the table out of agent.toml",
        tilde(&file(root, id))
    )
}

/// agent.toml's `[extension_settings.<id>]` tables, moved once (the node's first start after MB-383): each
/// to its extension's config.toml (over what that file set), then out of agent.toml, which is kept first
/// as `agent.toml.bak-extconf-<today>`. `moved` records that it's done, so a table there afterwards is an
/// error rather than moved again. Nothing changes when something can't be (a table that isn't one, a
/// config.toml that isn't TOML). The extensions moved.
pub fn move_from_agent_toml(
    agent_toml: &Path,
    root: &Path,
    moved: &Path,
    today: &str,
    manifest: &dyn Fn(&str) -> Option<Manifest>,
) -> Result<Vec<String>, String> {
    if moved.exists() {
        return Ok(vec![]);
    }
    let mut ids = vec![];
    if let Some(text) = read(agent_toml)? {
        let plain: toml::Table = text.parse().map_err(|e| format!("{} isn't valid TOML: {e}", tilde(agent_toml)))?;
        if let Some(tables) = plain.get("extension_settings") {
            let tables =
                tables.as_table().ok_or_else(|| format!("{}'s extension_settings isn't a table", tilde(agent_toml)))?;
            // everything checked before anything changes
            let mut files = vec![];
            for (id, table) in tables {
                let table = table.as_table().filter(|_| crate::behaviors::valid_id(id)).ok_or_else(|| {
                    format!("{}'s extension_settings.{id} isn't an extension's table", tilde(agent_toml))
                })?;
                let mut now = values(root, id)?;
                for (k, v) in table {
                    now.insert(k.clone(), serde_json::to_value(v).map_err(|e| e.to_string())?);
                }
                files.push((id.clone(), render(id, manifest(id).as_ref(), &now)));
            }
            let mut doc: toml_edit::DocumentMut =
                text.parse().map_err(|e| format!("{} isn't valid TOML: {e}", tilde(agent_toml)))?;
            doc.remove("extension_settings");
            let backup = backup_path(agent_toml, today);
            std::fs::copy(agent_toml, &backup).map_err(|e| format!("keeping {}: {e}", tilde(&backup)))?;
            for (id, text) in files {
                appconfig::write(&file(root, &id), &text)?;
                ids.push(id);
            }
            write_keeping_mode(agent_toml, &doc.to_string())?;
        }
    }
    appconfig::write(moved, &serde_json::json!({"on": today, "moved": ids}).to_string())?;
    Ok(ids)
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
        // first start: written with every key, nothing set
        assert_eq!(prepare(&root, &m).unwrap(), Map::new());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# settle = 20\n"), "{text}");
        // a line uncommented and changed
        std::fs::write(&path, text.replace("# settle = 20", "settle = 5")).unwrap();
        assert_eq!(Value::Object(prepare(&root, &m).unwrap()), json!({"settle": 5}));
        // a bad value and an unknown key keep it from starting, each named
        std::fs::write(&path, text.replace("# settle = 20", "settle = -5\nspeed = 2")).unwrap();
        let why = prepare(&root, &m).unwrap_err();
        assert!(why.contains("/demo/config.toml: settle must be at least 0 (it's -5); speed isn't one of"), "{why}");
        // not TOML
        std::fs::write(&path, "settle = = 1\n").unwrap();
        assert!(prepare(&root, &m).unwrap_err().contains("config.toml isn't valid TOML (line 1"));
        // a new version with a new key: written again, what was set kept
        std::fs::write(&path, text.replace("# settle = 20", "settle = 5")).unwrap();
        let newer = manifest("0.3.0", "\n[settings.properties.speed]\ntype = \"integer\"\ndefault = 1\n");
        assert_eq!(Value::Object(prepare(&root, &newer).unwrap()), json!({"settle": 5}));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# extension demo 0.3.0 ") && text.contains("# speed = 1\n"), "{text}");
        assert!(text.contains("\nsettle = 5\n"), "{text}");
        // one with no settings: its folder, no file; a file someone made is checked all the same
        let bare: Manifest = toml::from_str(&MANIFEST[..MANIFEST.find("[settings]").unwrap()].replace("demo", "bare")).unwrap();
        assert_eq!(prepare(&root, &bare).unwrap(), Map::new());
        assert!(root.join("bare").is_dir() && !file(&root, "bare").exists());
        std::fs::write(file(&root, "bare"), "x = 1\n").unwrap();
        assert!(prepare(&root, &bare).unwrap_err().ends_with("x isn't a setting: bare has none"));
        // set and unset, from the command line
        set(&root, &newer, "speed", Some(json!(3))).unwrap();
        set(&root, &newer, "settle", None).unwrap();
        assert_eq!(Value::Object(values(&root, "demo").unwrap()), json!({"speed": 3}));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn agent_toml_tables_move_once() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("move");
        let (agent, root, moved) = (d.join("agent.toml"), d.join("config"), d.join("state/settings-moved.json"));
        let original = "# the node's\nname = \"studio\"\ntoken = \"t0k\"\nextensions = [\"demo\", \"other\"]\n\n\
                        [extension_settings.demo]\nsettle = 7\n\n[extension_settings.other]\nspeed = 2\n\n\
                        [rules]\nquiet = true\n";
        std::fs::write(&agent, original).unwrap();
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o600)).unwrap();
        // other's file already sets something: the table's values go over it
        std::fs::create_dir_all(root.join("other")).unwrap();
        std::fs::write(file(&root, "other"), "speed = 1\nkeep = true\n").unwrap();
        let m = manifest("0.2.0", "");
        let find = |id: &str| (id == "demo").then(|| m.clone());
        let ids = move_from_agent_toml(&agent, &root, &moved, "2026-10-09", &find).unwrap();
        assert_eq!(ids, ["demo", "other"]);
        // each to its file, demo's written whole from its manifest
        let demo = std::fs::read_to_string(file(&root, "demo")).unwrap();
        assert!(demo.contains("\nsettle = 7\n") && demo.contains("# extension demo 0.2.0 "), "{demo}");
        assert_eq!(Value::Object(values(&root, "other").unwrap()), json!({"keep": true, "speed": 2}));
        // out of agent.toml, the rest as it was, its mode kept; the old file kept beside it
        let now = std::fs::read_to_string(&agent).unwrap();
        assert!(!now.contains("extension_settings") && !now.contains("settle"), "{now}");
        assert!(
            now.starts_with("# the node's\nname = \"studio\"\ntoken = \"t0k\"\n")
                && now.contains("[rules]\nquiet = true")
        );
        assert_eq!(std::fs::metadata(&agent).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(d.join("agent.toml.bak-extconf-2026-10-09")).unwrap(), original);
        // once: a table put back afterwards isn't moved (it's an error the node reports)
        std::fs::write(&agent, format!("{now}\n[extension_settings.demo]\nsettle = 9\n")).unwrap();
        assert!(move_from_agent_toml(&agent, &root, &moved, "2026-10-10", &find).unwrap().is_empty());
        assert!(std::fs::read_to_string(&agent).unwrap().contains("settle = 9"));
        let table: toml::Table = std::fs::read_to_string(&agent).unwrap().parse().unwrap();
        assert!(left_in_agent_toml(&table, "demo") && !left_in_agent_toml(&table, "other"));
        assert!(left_behind("demo", &root).contains("isn't read any more"));
        // a table that isn't one: nothing changes, and it isn't marked done
        let d2 = tmp("move-bad");
        let (agent2, moved2) = (d2.join("agent.toml"), d2.join("moved.json"));
        std::fs::write(&agent2, "extension_settings = 3\n").unwrap();
        assert!(move_from_agent_toml(&agent2, &root, &moved2, "2026-10-09", &find)
            .unwrap_err()
            .contains("isn't a table"));
        assert!(!moved2.exists() && std::fs::read_to_string(&agent2).unwrap() == "extension_settings = 3\n");
        // a node with no agent.toml table: marked done, nothing written
        let d3 = tmp("move-none");
        std::fs::write(d3.join("agent.toml"), "name = \"x\"\n").unwrap();
        let none = move_from_agent_toml(&d3.join("agent.toml"), &root, &d3.join("m.json"), "2026-10-09", &find);
        assert!(none.unwrap().is_empty() && d3.join("m.json").exists());
        assert!(!d3.join("agent.toml.bak-extconf-2026-10-09").exists());
        for x in [d, d2, d3] {
            let _ = std::fs::remove_dir_all(x);
        }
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
