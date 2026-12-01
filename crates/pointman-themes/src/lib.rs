//! Theme files' checks (docs/dev/themes.md; MB-382): a theme is one TOML file, checked against themes/schema.toml, the
//! one list of keys the apps, core and the node share. The node (node/src/themes.rs) and the Rust core
//! (crates/pointman-core) check a file with this, as Python's core does (src/messageboard/server/themes.py): the same
//! problems, keys and lines.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Map, Value};

/// The most one file may be (core's too).
pub const MAX_BYTES: usize = 64 * 1024;

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).unwrap())
}

/// A theme's id: `^[a-z][a-z0-9-]{1,31}$`, its file's name.
pub fn is_id(s: &str) -> bool {
    static ID: OnceLock<Regex> = OnceLock::new();
    re(&ID, r"^[a-z][a-z0-9-]{1,31}$").is_match(s)
}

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
        if e.message().contains("max recursion depth") {
            return problem("", "isn't a theme: its arrays or tables are nested too deep", None);
        }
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
/// `[theme] id` is `id`, and not a built-in's (`builtin`).
pub fn check_theme(id: &str, text: &str, schema: &Schema, builtin: impl Fn(&str) -> bool) -> Vec<Problem> {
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
    if builtin(id) {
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

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMA: &str = include_str!("../../../themes/schema.toml");
    const MINE: &str = include_str!("../../../tests/fixtures/themes/mine.toml");
    const CHECKS: &str = include_str!("../../../tests/fixtures/themes/checks.json");

    fn schema() -> Schema {
        Schema::parse(SCHEMA).unwrap()
    }

    /// The cases core's tests/test_themes.py checks too: the same problems, by key and line, from both.
    #[test]
    fn checks_a_file_as_core_does() {
        let cases: Value = serde_json::from_str(CHECKS).unwrap();
        let mut wrong = vec![];
        for case in cases["cases"].as_array().unwrap() {
            let (from, to) = (case["from"].as_str().unwrap(), case["to"].as_str().unwrap());
            assert!(MINE.contains(from), "{}", case["name"]);
            let text = if from.is_empty() { MINE.to_string() } else { MINE.replacen(from, to, 1) };
            let (_, problems) = check(&text, &schema());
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

    /// MB-382's review, 6 and [6372]: deep nesting is a problem, not a crash; the schema's bounds, the cap on
    /// layers and reserved ids hold, as in core.
    #[test]
    fn deep_nesting_bounds_and_reserved_ids() {
        let deep = MINE.replace("\nx = 0.5", &format!("\nx = {}{}", "[".repeat(5000), "]".repeat(5000)));
        let (_, problems) = check(&deep, &schema());
        assert_eq!(problems[0].to_string(), "isn't a theme: its arrays or tables are nested too deep");
        // tighter bounds than schema.toml's own (which already reserves "automatic"), each checked to apply
        let tighten = |text: String, from: &str, to: &str| {
            assert!(text.contains(from), "schema.toml no longer has {from}");
            text.replacen(from, to, 1)
        };
        let text = tighten(
            SCHEMA.to_string(),
            "keys.layer = { type = \"layers\", default = [], max = 24",
            "keys.layer = { type = \"layers\", default = [], max = 2",
        );
        let text = tighten(
            text,
            "keys.size = { type = \"number\", required = true, min = 0, max = 1, doc = \"Its radius\" }",
            "keys.size = { type = \"number\", required = true, min = 0.01, max = 0.5 }",
        );
        let text = tighten(
            text,
            "keys.name = { type = \"string\", required = true, max = 24",
            "keys.name = { type = \"string\", required = true, min = 2, max = 24",
        );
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
}
